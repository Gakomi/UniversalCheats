//! Temporary BepInEx, UE4SS and Godot files: download, install, remove.
//!
//! A manifest in the game root lists every file before the first one is
//! written, so an interrupted session can always be cleaned up later.
use super::godot::{OVERRIDE, without_autoload};
use crate::{
    detector::{EngineKind, Game, UnityBackend},
    files::{self, hash},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs,
    io::{self, Cursor, Read},
    path::{Component, Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::Duration,
};

const UNITY_MANIFEST: &str = ".universalcheats-unity-manifest.json";
const UNREAL_MANIFEST: &str = ".universalcheats-unreal-manifest.json";
const GODOT_MANIFEST: &str = ".universalcheats-godot-manifest.json";
const GENOME_MANIFEST: &str = ".universalcheats-genome-manifest.json";
const SIMS4_MANIFEST: &str = ".universalcheats-sims4-manifest.json";
/// Added to the name of a game file while ours takes its place.
const BACKUP: &str = ".universalcheats-backup";
#[cfg(unix)]
pub(super) const DOORSTOP_SCRIPT: &str = "run_bepinex.sh";

/// Files a loader writes while the game runs, relative to its own folder.
/// Anything else that appears there is treated as the user's and kept.
const BEPINEX_OUTPUT: &[&str] = &[
    "cache",
    "config",
    "interop",
    "unity-libs",
    "DumpedAssemblies",
    "LogOutput*",
    "ErrorLog*",
];
const UE4SS_OUTPUT: &[&str] = &["cache", "UE4SS.log", "imgui.ini", "crash_*"];
/// Shipped settings which the loader may rewrite itself.
const REWRITTEN: &[&str] = &["UE4SS-settings.ini", "mods.txt", "mods.json", "BepInEx.cfg"];
/// Files that may exist already. The original comes back after the session.
const REPLACED: &[&str] = &[OVERRIDE, super::unity::CONFIG];

static CLEANUP: Mutex<()> = Mutex::new(());

/// An unchanged release archive of a loader. Desktop builds contain it.
#[derive(Debug, PartialEq)]
pub struct Runtime {
    label: &'static str,
    file: &'static str,
    bytes: u64,
}

/// The archives by name. Empty where the app was built without them.
const EMBEDDED: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/loaders.rs"));

macro_rules! runtimes {
    ($($name:ident: $label:literal, $file:literal, $bytes:literal;)*) => {
        $(static $name: Runtime = Runtime { label: $label, file: $file, bytes: $bytes };)*
    };
}

runtimes! {
    MONO_WIN64: "BepInEx (Mono)", "BepInEx_win_x64_5.4.23.6.zip", 642076;
    MONO_WIN32: "BepInEx (Mono)", "BepInEx_win_x86_5.4.23.6.zip", 641457;
    MONO_LINUX64: "BepInEx (Mono)", "BepInEx_linux_x64_5.4.23.6.zip", 646739;
    MONO_LINUX32: "BepInEx (Mono)", "BepInEx_linux_x86_5.4.23.6.zip", 646721;
    IL2CPP_WIN64: "BepInEx (IL2CPP)", "BepInEx-Unity.IL2CPP-win-x64-6.0.0-be.794.zip", 40460870;
    IL2CPP_WIN32: "BepInEx (IL2CPP)", "BepInEx-Unity.IL2CPP-win-x86-6.0.0-be.794.zip", 37564750;
    IL2CPP_LINUX64: "BepInEx (IL2CPP)", "BepInEx-Unity.IL2CPP-linux-x64-6.0.0-be.794.zip", 39257723;
    UE4SS: "UE4SS", "UE4SS_v4.0.0.zip", 8758673;
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Binary {
    Windows64,
    Windows32,
    Linux64,
    Linux32,
}

fn binary(path: &Path) -> io::Result<Binary> {
    let mut head = Vec::new();
    fs::File::open(path)?.take(4096).read_to_end(&mut head)?;
    let word = |at: usize| Some(u16::from_le_bytes(head.get(at..at + 2)?.try_into().ok()?));
    let kind = if head.starts_with(b"MZ") {
        let pe = word(0x3c).unwrap_or_default() as usize;
        match word(pe + 4) {
            Some(0x8664) if head[pe..].starts_with(b"PE\0\0") => Some(Binary::Windows64),
            Some(0x014c) if head[pe..].starts_with(b"PE\0\0") => Some(Binary::Windows32),
            _ => None,
        }
    } else if head.starts_with(b"\x7fELF") {
        match word(18) {
            Some(0x3e) => Some(Binary::Linux64),
            Some(0x03) => Some(Binary::Linux32),
            _ => None,
        }
    } else {
        None
    };
    kind.ok_or_else(|| {
        io::Error::other(format!(
            "Cannot provision a loader: {} is not an x86 or x86_64 program.",
            path.display()
        ))
    })
}

fn runtimes() -> io::Result<PathBuf> {
    #[cfg(not(target_os = "android"))]
    let base = dirs::config_dir();
    #[cfg(target_os = "android")]
    let base: Option<PathBuf> = None;
    Ok(base
        .ok_or_else(|| io::Error::other("No config directory."))?
        .join("UniversalCheats/runtimes"))
}

impl Runtime {
    pub(super) fn for_game(game: &Game) -> io::Result<&'static Self> {
        if game.engine == EngineKind::Unreal {
            return Ok(&UE4SS);
        }
        let exe = game
            .executable
            .as_ref()
            .ok_or_else(|| io::Error::other("Choose the game executable."))?;
        match (game.engine, binary(exe)?) {
            (EngineKind::Unity(UnityBackend::Mono), kind) => Ok(match kind {
                Binary::Windows64 => &MONO_WIN64,
                Binary::Windows32 => &MONO_WIN32,
                Binary::Linux64 => &MONO_LINUX64,
                Binary::Linux32 => &MONO_LINUX32,
            }),
            (EngineKind::Unity(UnityBackend::Il2Cpp), Binary::Windows64) => Ok(&IL2CPP_WIN64),
            (EngineKind::Unity(UnityBackend::Il2Cpp), Binary::Windows32) => Ok(&IL2CPP_WIN32),
            (EngineKind::Unity(UnityBackend::Il2Cpp), Binary::Linux64) => Ok(&IL2CPP_LINUX64),
            _ => Err(io::Error::other(
                "No official BepInEx build exists for this game's platform.",
            )),
        }
    }

    pub fn notice(&self) -> String {
        let source = if self.ready() {
            "no download needed".into()
        } else {
            format!("{:.1} MB download, once", self.bytes as f64 / 1e6)
        };
        format!("Will auto-provision temporary {} · {source}", self.label)
    }

    pub(super) fn generates_wrappers(&self) -> bool {
        self.slow_start()
    }

    pub fn slow_start(&self) -> bool {
        self.label.contains("IL2CPP")
    }

    fn embedded(&self) -> Option<&'static [u8]> {
        let mut archives = EMBEDDED.iter().filter(|(_, bytes)| !bytes.is_empty());
        archives.find(|(name, _)| *name == self.file).map(|a| a.1)
    }

    fn path(&self) -> io::Result<PathBuf> {
        Ok(runtimes()?.join(self.file))
    }

    fn cached(&self) -> Option<PathBuf> {
        let path = self.path().ok()?;
        (path.metadata().ok()?.len() == self.bytes).then_some(path)
    }

    /// Whether it can be installed without a download.
    pub fn ready(&self) -> bool {
        self.embedded().is_some() || self.cached().is_some()
    }

    /// The verified archive, downloaded first if needed.
    pub(super) fn archive(&self) -> io::Result<Vec<u8>> {
        let own = self.embedded().map(<[u8]>::to_vec);
        let own = own.or_else(|| fs::read(self.cached()?).ok());
        if let Some(bytes) = own
            && files::genuine(self.file, &bytes)
        {
            return Ok(bytes);
        }
        self.fetch(&AtomicU64::new(0))
    }

    fn fetch(&self, progress: &AtomicU64) -> io::Result<Vec<u8>> {
        let path = self.path()?;
        let dir = path.parent().unwrap();
        fs::create_dir_all(dir)?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(files::download(self.file, file.as_file_mut(), |done, _| {
                progress.store(done, Ordering::Relaxed);
            }))
            .map_err(|e| io::Error::other(format!("Could not download {}: {e}", self.label)))?;
        file.persist(&path)?;
        fs::read(path)
    }
}

#[cfg(not(target_os = "android"))]
/// A background download, so the window stays responsive.
pub struct Download {
    pub runtime: &'static Runtime,
    received: std::sync::Arc<AtomicU64>,
    worker: Option<thread::JoinHandle<io::Result<()>>>,
}

#[cfg(not(target_os = "android"))]
impl Download {
    pub fn start(runtime: &'static Runtime) -> Self {
        let received = std::sync::Arc::new(AtomicU64::new(0));
        let progress = received.clone();
        Self {
            runtime,
            received,
            worker: Some(thread::spawn(move || runtime.fetch(&progress).map(drop))),
        }
    }

    pub fn label(&self) -> String {
        format!("Downloading temporary {}…", self.runtime.label)
    }

    pub fn progress(&self) -> f32 {
        self.received.load(Ordering::Relaxed) as f32 / self.runtime.bytes as f32
    }

    pub fn finished(&mut self) -> Option<io::Result<()>> {
        self.worker.take_if(|w| w.is_finished()).map(|w| {
            w.join()
                .unwrap_or_else(|_| Err(io::Error::other("Download stopped unexpectedly.")))
        })
    }
}

#[derive(Serialize, Deserialize)]
struct Entry {
    path: String,
    sha256: String,
}

#[derive(Serialize, Deserialize)]
struct Manifest {
    session: String,
    files: Vec<Entry>,
    /// Directories which did not exist before, parents first.
    dirs: Vec<String>,
    /// Files of the game which were moved aside.
    #[serde(default)]
    backups: Vec<String>,
}

fn manifest_path(game: &Game) -> PathBuf {
    game.root.join(match game.engine {
        EngineKind::Unreal => UNREAL_MANIFEST,
        EngineKind::Godot { .. } => GODOT_MANIFEST,
        EngineKind::Genome { .. } => GENOME_MANIFEST,
        EngineKind::Sims4 => SIMS4_MANIFEST,
        _ => UNITY_MANIFEST,
    })
}

pub(super) fn pending(game: &Game) -> bool {
    matches!(
        game.engine,
        EngineKind::Unity(_)
            | EngineKind::Unreal
            | EngineKind::Godot { .. }
            | EngineKind::Genome { .. }
            | EngineKind::Sims4
    ) && manifest_path(game).is_file()
}

/// True when `relative` was installed by us and not yet cleaned up.
pub(super) fn owns(game: &Game, relative: &str) -> bool {
    fs::read(manifest_path(game))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Manifest>(&bytes).ok())
        .is_some_and(|m| {
            m.files.iter().any(|f| {
                // The same file on Windows, however it is spelled.
                f.path == relative || cfg!(windows) && f.path.eq_ignore_ascii_case(relative)
            })
        })
}

/// Join a manifest path, refusing anything that could leave the game folder.
fn inside(root: &Path, relative: &str) -> io::Result<PathBuf> {
    let mut path = root.to_owned();
    for part in Path::new(relative).components() {
        if path != root && path.is_symlink() || !matches!(part, Component::Normal(_)) {
            return Err(io::Error::other(format!(
                "Unsafe path in the runtime manifest: {relative}"
            )));
        }
        path.push(part);
    }
    Ok(path)
}

#[cfg(target_os = "android")]
pub(super) fn running(_: &Game) -> bool {
    false
}

#[cfg(not(target_os = "android"))]
pub(super) fn running(game: &Game) -> bool {
    game.executable
        .as_ref()
        .is_some_and(|exe| crate::steam::running(&mut sysinfo::System::new(), exe))
}

/// Remove leftovers of an earlier session. The game must be closed.
pub(super) fn recover(game: &Game) -> io::Result<()> {
    if !pending(game) {
        return Ok(());
    }
    if running(game) {
        return Err(io::Error::other(
            "Temporary files from an earlier session are still installed. Close the running game first.",
        ));
    }
    clean(game, None)
}

/// What BepInEx generates for an IL2CPP game. It writes the hash file last
/// and compares it on start, so an updated game is generated again.
const GENERATED: [&str; 2] = ["unity-libs", "interop"];
const GENERATED_HASH: &str = "interop/assembly-hash.txt";

fn interop_cache(game: &Game) -> io::Result<PathBuf> {
    let id = hash(game.root.to_string_lossy().as_bytes());
    Ok(runtimes()?.join("interop-cache").join(&id[..32]))
}

/// Copy a folder, the hash file last so that a partial copy is not trusted.
fn copy_generated(from: &Path, to: &Path) -> io::Result<()> {
    for name in GENERATED {
        let source = from.join(name);
        if source.is_symlink() || !source.is_dir() {
            continue;
        }
        fs::create_dir(to.join(name))?;
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            let relative = Path::new(name).join(entry.file_name());
            if entry.file_type()?.is_file() && relative != Path::new(GENERATED_HASH) {
                fs::copy(entry.path(), to.join(relative))?;
            }
        }
    }
    fs::copy(from.join(GENERATED_HASH), to.join(GENERATED_HASH))?;
    Ok(())
}

fn save_generated(folder: &Path, cache: &Path) -> io::Result<()> {
    let Ok(current) = fs::read(folder.join(GENERATED_HASH)) else {
        return Ok(());
    };
    if fs::read(cache.join(GENERATED_HASH)).is_ok_and(|saved| saved == current) {
        return Ok(());
    }
    let parent = cache.parent().unwrap();
    fs::create_dir_all(parent)?;
    let staged = tempfile::tempdir_in(parent)?;
    copy_generated(folder, staged.path())?;
    if cache.exists() {
        fs::remove_dir_all(cache)?;
    }
    fs::rename(staged.path(), cache)
}

/// Put back the wrappers an earlier session generated for this game.
pub(super) fn restore_interop(game: &Game) -> io::Result<()> {
    let cache = interop_cache(game)?;
    if !cache.join(GENERATED_HASH).is_file() {
        return Ok(());
    }
    copy_generated(&cache, &game.root.join("BepInEx"))
}

fn clean(game: &Game, session: Option<&str>) -> io::Result<()> {
    let _guard = CLEANUP.lock().unwrap();
    let path = manifest_path(game);
    if !path.try_exists()? {
        return Ok(());
    }
    let manifest: Manifest = serde_json::from_slice(&fs::read(&path)?)
        .map_err(|e| io::Error::other(format!("Unreadable {}: {e}", path.display())))?;
    if session.is_some_and(|id| id != manifest.session) {
        return Ok(());
    }
    let root = &game.root;
    let mut kept = Vec::new();
    let mut locked = None;
    for entry in &manifest.files {
        let file = inside(root, &entry.path)?;
        if file.symlink_metadata().is_err() {
            continue;
        }
        let rewritten = file
            .file_name()
            .is_some_and(|n| REWRITTEN.iter().any(|r| n == *r));
        if file.is_symlink() {
            kept.push(entry.path.clone());
        } else if !rewritten && hash(&fs::read(&file)?) != entry.sha256 {
            if entry.path == OVERRIDE {
                // The game saved newer settings. Keep them, without our entry.
                match without_autoload(&String::from_utf8_lossy(&fs::read(&file)?)) {
                    Some(text) => fs::write(&file, text)?,
                    None => fs::remove_file(&file)?,
                }
            } else {
                kept.push(entry.path.clone());
            }
        } else if let Err(e) = fs::remove_file(&file) {
            locked = Some(e);
        }
    }
    for path in &manifest.backups {
        let backup = inside(root, &format!("{path}{BACKUP}"))?;
        if backup.symlink_metadata().is_err() {
            continue;
        }
        let target = inside(root, path)?;
        // A file that is still there is a newer version written by the game.
        if target.symlink_metadata().is_ok() {
            fs::remove_file(backup)?;
        } else {
            fs::rename(backup, target)?;
        }
    }
    if manifest.dirs.iter().any(|dir| dir == "BepInEx")
        && let Err(e) =
            interop_cache(game).and_then(|cache| save_generated(&inside(root, "BepInEx")?, &cache))
    {
        eprintln!("IL2CPP wrappers were not cached: {e}");
    }
    for dir in &manifest.dirs {
        let output = match Path::new(dir).file_name().and_then(|n| n.to_str()) {
            Some("BepInEx") => BEPINEX_OUTPUT,
            Some("ue4ss") => UE4SS_OUTPUT,
            _ => continue,
        };
        for entry in fs::read_dir(inside(root, dir)?)
            .into_iter()
            .flatten()
            .flatten()
        {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !output
                .iter()
                .any(|pattern| match pattern.strip_suffix('*') {
                    Some(prefix) => name.starts_with(prefix),
                    None => name == *pattern,
                })
            {
                continue;
            }
            let removed = if entry.file_type()?.is_dir() {
                fs::remove_dir_all(entry.path())
            } else {
                fs::remove_file(entry.path())
            };
            locked = locked.or(removed.err());
        }
    }
    // Mailbox messages may be left behind when the game exits mid-write.
    for dir in manifest.dirs.iter().rev() {
        let dir = inside(root, dir)?;
        if dir.ends_with("ipc") {
            super::mailbox::clear(&dir);
        }
        // Fails when the user added files, which must stay.
        let _ = fs::remove_dir(dir);
    }
    if let Some(e) = locked {
        return Err(io::Error::other(format!(
            "Some temporary loader files are in use ({e}). Close the game; the next launch or Restore Clean Backup removes them."
        )));
    }
    fs::remove_file(path)?;
    if !kept.is_empty() {
        return Err(io::Error::other(format!(
            "Kept files that changed since launch: {}",
            kept.join(", ")
        )));
    }
    Ok(())
}

/// A file to install, relative to the game root.
pub(super) struct Asset {
    pub path: String,
    pub bytes: Vec<u8>,
}

/// Read a release archive, with paths placed below `base`.
pub(super) fn unpack(
    archive: &[u8],
    base: &str,
    keep: impl Fn(&str) -> bool,
) -> io::Result<Vec<Asset>> {
    let mut zip = zip::ZipArchive::new(Cursor::new(archive)).map_err(io::Error::other)?;
    let mut assets = Vec::new();
    for index in 0..zip.len() {
        let mut file = zip.by_index(index).map_err(io::Error::other)?;
        let name = file.name().replace('\\', "/");
        if file.is_dir() || name.ends_with('/') || !keep(&name) {
            continue;
        }
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        assets.push(Asset {
            path: format!("{base}{name}"),
            bytes,
        });
    }
    Ok(assets)
}

pub(super) struct Installation {
    game: Game,
    session: String,
    /// The loader itself is temporary, not only our plugin.
    loader: bool,
    active: bool,
}

impl Installation {
    pub(super) fn install(
        game: &Game,
        assets: Vec<Asset>,
        empty: &[String],
        loader: bool,
    ) -> io::Result<Self> {
        let root = &game.root;
        let manifest = manifest_path(game);
        let mut parents = BTreeSet::new();
        for path in assets
            .iter()
            .map(|a| Path::new(&a.path).parent().unwrap())
            .chain(empty.iter().map(Path::new))
        {
            parents.extend(path.ancestors().filter(|p| !p.as_os_str().is_empty()));
        }
        let mut dirs = Vec::new();
        // BTreeSet order puts parents before their children.
        for dir in parents {
            let relative = dir.to_str().unwrap().replace('\\', "/");
            let target = inside(root, &relative)?;
            if !target.exists() {
                dirs.push(relative);
            } else if target.is_symlink() || !target.is_dir() {
                return Err(io::Error::other(format!(
                    "Expected a regular directory: {}",
                    target.display()
                )));
            }
        }
        let mut backups = Vec::new();
        for asset in &assets {
            let target = inside(root, &asset.path)?;
            if REPLACED.contains(&asset.path.as_str()) && target.is_file() {
                let name = &asset.path;
                if inside(root, &format!("{name}{BACKUP}"))?
                    .symlink_metadata()
                    .is_ok()
                {
                    return Err(io::Error::other(format!(
                        "Found {name}{BACKUP} without its manifest. Compare it with {name}, then remove or rename it."
                    )));
                }
                backups.push(asset.path.clone());
            } else if target.symlink_metadata().is_ok() {
                return Err(io::Error::other(format!(
                    "Will not overwrite {}. Another mod or an incomplete loader is installed. Remove it, or complete its installation.",
                    target.display()
                )));
            }
        }
        let mut id = [0u8; 12];
        getrandom::fill(&mut id).map_err(|e| io::Error::other(e.to_string()))?;
        let session = hash(&id);
        let record = Manifest {
            session: session.clone(),
            files: assets
                .iter()
                .map(|a| Entry {
                    path: a.path.clone(),
                    sha256: hash(&a.bytes),
                })
                .collect(),
            dirs,
            backups,
        };
        super::injector::publish_new(
            super::injector::stage(&manifest, &serde_json::to_vec_pretty(&record)?)?,
            &manifest,
        )?;
        // From here on, dropping `files` undoes a partial installation.
        let files = Self {
            game: game.clone(),
            session,
            loader,
            active: true,
        };
        for dir in &record.dirs {
            fs::create_dir(inside(root, dir)?)?;
        }
        for path in &record.backups {
            fs::rename(
                inside(root, path)?,
                inside(root, &format!("{path}{BACKUP}"))?,
            )?;
        }
        for asset in &assets {
            let target = inside(root, &asset.path)?;
            let mut file = fs::File::create_new(&target)?;
            io::Write::write_all(&mut file, &asset.bytes)?;
            #[cfg(unix)]
            if asset.path.ends_with(DOORSTOP_SCRIPT) {
                use std::os::unix::fs::PermissionsExt;
                file.set_permissions(fs::Permissions::from_mode(0o755))?;
            }
        }
        Ok(files)
    }

    /// Remove our files. A temporary loader stays until the game closes,
    /// because the game loads libraries from it on demand.
    pub(super) fn restore(&mut self) -> io::Result<()> {
        if !std::mem::take(&mut self.active) {
            return Ok(());
        }
        if !self.loader || !running(&self.game) {
            let result = clean(&self.game, Some(&self.session));
            // Windows locks a loaded plugin, so try again after the game exits.
            if result.is_ok() || !pending(&self.game) || !running(&self.game) {
                return result;
            }
        }
        let (game, session) = (self.game.clone(), self.session.clone());
        eprintln!("Temporary files will be removed when the game closes.");
        thread::spawn(move || {
            while running(&game) {
                thread::sleep(Duration::from_secs(2));
            }
            if let Err(e) = clean(&game, Some(&session)) {
                eprintln!("Runtime cleanup: {e}");
            }
        });
        Ok(())
    }
}

impl Drop for Installation {
    fn drop(&mut self) {
        if let Err(e) = self.restore() {
            eprintln!("Runtime cleanup: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asset(path: &str, bytes: &str) -> Asset {
        Asset {
            path: path.into(),
            bytes: bytes.into(),
        }
    }

    fn game() -> (tempfile::TempDir, Game) {
        let temp = tempfile::tempdir().unwrap();
        fs::create_dir_all(temp.path().join("Test_Data/Managed")).unwrap();
        for file in [
            "Test_Data/Managed/Assembly-CSharp.dll",
            "UnityPlayer.dll",
            "Test.exe",
        ] {
            fs::write(temp.path().join(file), "game").unwrap();
        }
        let game = crate::detector::detect(temp.path()).unwrap();
        (temp, game)
    }

    fn tree(root: &Path) -> Vec<PathBuf> {
        let mut found = Vec::new();
        let mut open = vec![root.to_owned()];
        while let Some(dir) = open.pop() {
            for entry in fs::read_dir(dir).unwrap().flatten() {
                if entry.file_type().unwrap().is_dir() {
                    open.push(entry.path());
                }
                found.push(entry.path());
            }
        }
        found.sort();
        found
    }

    fn install(game: &Game) -> io::Result<Installation> {
        Installation::install(
            game,
            vec![
                asset("winhttp.dll", "proxy"),
                asset("BepInEx/core/BepInEx.dll", "core"),
            ],
            &["BepInEx/plugins".into()],
            true,
        )
    }

    #[test]
    fn removes_everything_it_created() {
        let (_temp, game) = game();
        let before = tree(&game.root);
        let files = install(&game).unwrap();
        assert!(pending(&game) && game.root.join("BepInEx/plugins").is_dir());
        for output in ["interop", "config"] {
            fs::create_dir(game.root.join("BepInEx").join(output)).unwrap();
            fs::write(game.root.join("BepInEx").join(output).join("x"), "").unwrap();
        }
        fs::write(game.root.join("BepInEx/LogOutput.log.1"), "").unwrap();
        drop(files);
        assert_eq!(tree(&game.root), before);
    }

    #[test]
    fn recovers_after_a_crash_and_keeps_user_files() {
        let (_temp, game) = game();
        std::mem::forget(install(&game).unwrap());
        let extra = game.root.join("BepInEx/plugins/Mine.dll");
        fs::write(&extra, "mine").unwrap();
        // Interrupted sessions may have written only some of the files.
        fs::remove_file(game.root.join("BepInEx/core/BepInEx.dll")).unwrap();
        recover(&game).unwrap();
        assert!(!pending(&game) && !game.root.join("winhttp.dll").exists());
        assert!(!game.root.join("BepInEx/core").exists());
        assert_eq!(fs::read(extra).unwrap(), b"mine");
    }

    #[test]
    fn never_overwrites_or_deletes_foreign_files() {
        let (_temp, game) = game();
        let proxy = game.root.join("winhttp.dll");
        fs::write(&proxy, "other mod").unwrap();
        let before = tree(&game.root);
        assert!(install(&game).is_err());
        assert_eq!(tree(&game.root), before);
        fs::remove_file(&proxy).unwrap();
        let mut files = install(&game).unwrap();
        fs::write(&proxy, "replaced").unwrap();
        assert!(files.restore().unwrap_err().to_string().contains("winhttp"));
        assert_eq!(fs::read(&proxy).unwrap(), b"replaced");
        assert!(!game.root.join("BepInEx").exists() && !pending(&game));
    }

    #[test]
    fn generated_wrappers_are_reused_until_the_game_changes() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("BepInEx");
        let cache = temp.path().join("cache/game");
        fs::create_dir_all(folder.join("interop")).unwrap();
        fs::create_dir_all(folder.join("unity-libs")).unwrap();
        fs::write(folder.join("interop/Game.dll"), "one").unwrap();
        // Generation was interrupted: there is no hash yet.
        save_generated(&folder, &cache).unwrap();
        assert!(!cache.exists());
        for version in ["one", "two"] {
            fs::write(folder.join("interop/Game.dll"), version).unwrap();
            fs::write(folder.join(GENERATED_HASH), version).unwrap();
            save_generated(&folder, &cache).unwrap();
            let next = tempfile::tempdir().unwrap();
            copy_generated(&cache, next.path()).unwrap();
            let read = |file| fs::read_to_string(next.path().join(file)).unwrap();
            assert_eq!(read("interop/Game.dll"), version);
            assert_eq!(read(GENERATED_HASH), version);
            assert!(next.path().join("unity-libs").is_dir());
        }
        assert_eq!(fs::read_dir(temp.path().join("cache")).unwrap().count(), 1);
    }

    #[test]
    fn an_old_cleanup_cannot_remove_a_new_session() {
        let (_temp, game) = game();
        let files = install(&game).unwrap();
        clean(&game, Some("older")).unwrap();
        assert!(game.root.join("winhttp.dll").exists());
        drop(files);
    }

    #[test]
    fn hostile_manifests_stay_inside_the_game() {
        let (temp, game) = game();
        let outside = tempfile::tempdir().unwrap();
        let victim = outside.path().join("victim");
        fs::write(&victim, "x").unwrap();
        for path in ["../victim", victim.to_str().unwrap()] {
            let manifest = Manifest {
                session: String::new(),
                files: vec![Entry {
                    path: path.into(),
                    sha256: hash(b"x"),
                }],
                dirs: Vec::new(),
                backups: Vec::new(),
            };
            fs::write(manifest_path(&game), serde_json::to_vec(&manifest).unwrap()).unwrap();
            assert!(recover(&game).is_err());
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(outside.path(), temp.path().join("link")).unwrap();
            assert!(inside(&game.root, "link/victim").is_err());
        }
        assert!(victim.exists());
        drop(temp);
    }

    #[test]
    fn picks_the_archive_for_the_executable() {
        let (_temp, mut game) = game();
        let exe = game.executable.clone().unwrap();
        assert!(Runtime::for_game(&game).is_err());
        let mut pe = vec![0; 0x100];
        pe[..2].copy_from_slice(b"MZ");
        pe[0x3c] = 0x80;
        pe[0x80..0x84].copy_from_slice(b"PE\0\0");
        let mut elf = b"\x7fELF".to_vec();
        elf.resize(64, 0);
        for (machine, mono, il2cpp) in [
            (0x8664u16, &MONO_WIN64, Some(&IL2CPP_WIN64)),
            (0x014c, &MONO_WIN32, Some(&IL2CPP_WIN32)),
            (0x3e, &MONO_LINUX64, Some(&IL2CPP_LINUX64)),
            (0x03, &MONO_LINUX32, None),
        ] {
            let (image, at) = if matches!(machine, 0x3e | 0x03) {
                (&mut elf, 18)
            } else {
                (&mut pe, 0x84)
            };
            image[at..at + 2].copy_from_slice(&machine.to_le_bytes());
            fs::write(&exe, image).unwrap();
            game.engine = EngineKind::Unity(UnityBackend::Mono);
            assert_eq!(Runtime::for_game(&game).unwrap(), mono);
            game.engine = EngineKind::Unity(UnityBackend::Il2Cpp);
            assert_eq!(Runtime::for_game(&game).ok(), il2cpp);
        }
    }

    /// Builds without the archives download them.
    #[test]
    fn loaders_are_part_of_the_app() {
        for runtime in [
            &MONO_WIN64,
            &MONO_WIN32,
            &MONO_LINUX64,
            &MONO_LINUX32,
            &IL2CPP_WIN64,
            &IL2CPP_WIN32,
            &IL2CPP_LINUX64,
            &UE4SS,
        ] {
            let Some(bytes) = runtime.embedded() else {
                continue;
            };
            assert_eq!(bytes.len() as u64, runtime.bytes);
            assert!(files::genuine(runtime.file, bytes) && runtime.ready());
            assert!(!unpack(bytes, "", |_| true).unwrap().is_empty());
        }
    }

    #[test]
    #[ignore = "downloads a loader from our release into the user's cache"]
    fn a_missing_loader_is_downloaded() {
        let bytes = UE4SS.fetch(&AtomicU64::new(0)).unwrap();
        assert_eq!(bytes.len() as u64, UE4SS.bytes);
        assert!(UE4SS.cached().is_some());
    }
}
