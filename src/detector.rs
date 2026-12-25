use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Engine {
    XP,
    VX,
    VXAce,
    MV,
    MZ,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UnityBackend {
    Mono,
    Il2Cpp,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EngineKind {
    RpgMaker(Engine),
    RenPy,
    Unity(UnityBackend),
    Unreal,
    /// `major` comes from the game's resource pack.
    Godot {
        major: u32,
        csharp: bool,
    },
    WolfRpg,
    GenericMemory,
    /// Any Cocos2d-x or Cocos Creator game, on Android only. It is compiled, so
    /// its memory is searched.
    Cocos,
    /// The one Cocos2d-x game whose values are known by name.
    ChronoTrigger,
}

impl EngineKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::RpgMaker(Engine::XP) => "RPG Maker XP",
            Self::RpgMaker(Engine::VX) => "RPG Maker VX",
            Self::RpgMaker(Engine::VXAce) => "RPG Maker VX Ace",
            Self::RpgMaker(Engine::MV) => "RPG Maker MV",
            Self::RpgMaker(Engine::MZ) => "RPG Maker MZ",
            Self::RenPy => "Ren'Py",
            Self::WolfRpg => "WOLF RPG Editor",
            Self::GenericMemory => "Generic / Memory Trainer",
            Self::Cocos => "Cocos2d-x",
            Self::ChronoTrigger => "Cocos2d-x (Chrono Trigger)",
            Self::Unity(UnityBackend::Mono) => "Unity Mono",
            Self::Unity(UnityBackend::Il2Cpp) => "Unity IL2CPP",
            Self::Unity(UnityBackend::Unknown) => "Unity (unknown backend)",
            Self::Unreal => "Unreal 4/5",
            Self::Godot {
                major: 3,
                csharp: false,
            } => "Godot 3",
            Self::Godot {
                major: 3,
                csharp: true,
            } => "Godot 3 C#",
            Self::Godot {
                major: 4,
                csharp: false,
            } => "Godot 4",
            Self::Godot {
                major: 4,
                csharp: true,
            } => "Godot 4 C#",
            Self::Godot { .. } => "Godot (unsupported version)",
        }
    }

    /// The name without version or backend. Games of one family share their
    /// kinds of values.
    pub fn family(self) -> &'static str {
        match self {
            Self::RpgMaker(_) => "RPG Maker",
            Self::RenPy => "Ren'Py",
            Self::Unity(_) => "Unity",
            Self::Unreal => "Unreal",
            Self::Godot { .. } => "Godot",
            Self::WolfRpg => "WOLF RPG",
            Self::GenericMemory => "Generic Memory",
            Self::Cocos => "Cocos2d-x",
            Self::ChronoTrigger => "Chrono Trigger",
        }
    }

    pub fn rpg_version(self) -> Option<Engine> {
        match self {
            Self::RpgMaker(version) => Some(version),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scripts {
    /// Nothing to install. Values are edited in the running game.
    Memory,
    Godot,
    Unreal,
    Unity,
    RenPy(PathBuf),
    Unavailable,
    Rgss(PathBuf),
    Packed(PathBuf),
    Html(PathBuf),
    Plugins {
        registry: PathBuf,
        directory: PathBuf,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub enum Runtime {
    Native,
    #[cfg(target_os = "linux")]
    WineOrProton {
        steam_library: bool,
    },
}

#[derive(Debug, Clone)]
pub struct Game {
    pub root: PathBuf,
    pub executable: Option<PathBuf>,
    pub engine: EngineKind,
    pub has_anticheat: bool,
    pub scripts: Scripts,
}

impl Game {
    /// Only trust the standard IL2CPP header belonging to the selected player.
    pub(crate) fn il2cpp_metadata_version(&self) -> Option<u32> {
        if self.engine != EngineKind::Unity(UnityBackend::Il2Cpp) {
            return None;
        }
        let stem = self.executable.as_ref()?.file_stem()?.to_str()?;
        let path = resolve(
            &self.root,
            &format!("{stem}_Data/il2cpp_data/Metadata/global-metadata.dat"),
        );
        if !path.is_file() || !path.canonicalize().ok()?.starts_with(&self.root) {
            return None;
        }
        let mut header = [0; 8];
        fs::File::open(path).ok()?.read_exact(&mut header).ok()?;
        (header[..4] == 0xfab11bafu32.to_le_bytes())
            .then(|| u32::from_le_bytes(header[4..].try_into().unwrap()))
    }

    pub fn runtime(&self) -> Option<Runtime> {
        let exe = self.executable.as_ref()?;
        #[cfg(target_os = "linux")]
        if windows_exe(exe) {
            return Some(Runtime::WineOrProton {
                steam_library: exe
                    .iter()
                    .any(|part| part.eq_ignore_ascii_case("steamapps")),
            });
        }
        #[cfg(not(target_os = "linux"))]
        let _ = exe;
        Some(Runtime::Native)
    }
}

fn windows_exe(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
}

// Preserve the actual spelling of Windows game assets on case-sensitive disks.
pub(crate) fn resolve(root: &Path, relative: &str) -> PathBuf {
    relative.split('/').fold(root.to_owned(), |base, name| {
        let exact = base.join(name);
        if exact.exists() {
            return exact;
        }
        fs::read_dir(base)
            .into_iter()
            .flatten()
            .flatten()
            .find(|e| e.file_name().eq_ignore_ascii_case(name))
            .map_or(exact, |e| e.path())
    })
}

fn executable_file(path: &Path) -> bool {
    if windows_exe(path) {
        return path.is_file();
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::PermissionsExt;
        path.metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(target_os = "linux"))]
    false
}

fn memory_executable(path: &Path) -> bool {
    if path.is_symlink() || !executable_file(path) {
        return false;
    }
    if windows_exe(path) {
        return true;
    }
    let mut magic = [0; 4];
    cfg!(target_os = "linux")
        && !path.to_string_lossy().contains(".so.")
        && !suffix(path, ".so")
        && fs::File::open(path)
            .and_then(|mut f| f.read_exact(&mut magic))
            .is_ok()
        && magic == *b"\x7fELF"
}

fn fallback(root: &Path, selected: Option<&PathBuf>) -> Result<PathBuf, &'static str> {
    if let Some(exe) = selected {
        return memory_executable(exe)
            .then(|| exe.clone())
            .ok_or("Select a Windows .exe or executable Linux ELF game.");
    }
    let mut files = entries(root).filter(|p| memory_executable(p));
    let first = files
        .next()
        .ok_or("No supported engine or game executable found.")?;
    if files.next().is_none() {
        return Ok(first);
    }
    let standard = resolve(root, "Game.exe");
    memory_executable(&standard)
        .then_some(standard)
        .ok_or("Multiple executables found. Select the game executable directly.")
}

fn find_executable(root: &Path) -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    for name in ["Game", "nw"] {
        let path = resolve(root, name);
        if executable_file(&path) {
            return Some(path);
        }
    }
    let standard = resolve(root, "Game.exe");
    if standard.is_file() {
        return Some(standard);
    }
    let mut files = fs::read_dir(root)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && windows_exe(p));
    let first = files.next()?;
    files.next().is_none().then_some(first)
}

fn identify(root: &Path) -> Option<(Engine, Scripts)> {
    for base in ["js", "www/js"] {
        let js = resolve(root, base);
        if !js.is_dir() {
            continue;
        }
        for (engine, core) in [(Engine::MZ, "rmmz_core.js"), (Engine::MV, "rpg_core.js")] {
            if resolve(&js, core).is_file() {
                let registry = resolve(&js, "plugins.js");
                let index = resolve(js.parent()?, "index.html");
                if !registry.exists() && index.is_file() {
                    return Some((engine, Scripts::Html(index)));
                }
                return Some((
                    engine,
                    Scripts::Plugins {
                        registry,
                        directory: resolve(&js, "plugins"),
                    },
                ));
            }
        }
    }
    let ini = fs::read(resolve(root, "Game.ini")).unwrap_or_default();
    let settings = String::from_utf8_lossy(&ini).replace('\0', "");
    let configured = settings
        .lines()
        .filter_map(|line| line.split_once('='))
        .find(|(key, _)| key.trim().eq_ignore_ascii_case("scripts"))
        .map(|(_, value)| value.trim().trim_matches('"').replace('\\', "/"));
    for (engine, ext, archive, library) in [
        (Engine::VXAce, "rvdata2", "Game.rgss3a", "rgss3"),
        (Engine::VX, "rvdata", "Game.rgss2a", "rgss2"),
        (Engine::XP, "rxdata", "Game.rgssad", "rgss1"),
    ] {
        let custom = configured
            .as_ref()
            .filter(|p| p.to_ascii_lowercase().ends_with(&format!(".{ext}")));
        let default = format!("Data/Scripts.{ext}");
        let path = resolve(root, custom.map_or(default.as_str(), String::as_str));
        if path.is_file() {
            return Some((engine, Scripts::Rgss(path)));
        }
        let packed = resolve(root, archive);
        if packed.is_file() {
            return Some((engine, Scripts::Packed(packed)));
        }
        if custom.is_some() || settings.to_ascii_lowercase().contains(library) {
            return Some((engine, Scripts::Rgss(path)));
        }
    }
    None
}

fn entries(dir: &Path) -> impl Iterator<Item = PathBuf> + use<> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
}

fn suffix(path: &Path, ending: &str) -> bool {
    path.file_name()
        .is_some_and(|s| s.to_string_lossy().to_ascii_lowercase().ends_with(ending))
}

fn identify_other(root: &Path) -> Option<EngineKind> {
    if resolve(root, "renpy").is_dir()
        && entries(&resolve(root, "game"))
            .any(|p| (suffix(&p, ".rpy") || suffix(&p, ".rpyc")) && p.is_file())
    {
        return Some(EngineKind::RenPy);
    }
    if ["UnityPlayer.dll", "UnityPlayer.so", "libUnityPlayer.so"]
        .iter()
        .any(|name| resolve(root, name).is_file())
    {
        let mut data = entries(root)
            .filter(|p| suffix(p, "_data") && p.is_dir())
            .peekable();
        if data.peek().is_some() {
            let backend = if ["GameAssembly.dll", "GameAssembly.so"]
                .iter()
                .any(|name| resolve(root, name).is_file())
            {
                UnityBackend::Il2Cpp
            } else if data.any(|dir| resolve(&dir, "Managed/Assembly-CSharp.dll").is_file()) {
                UnityBackend::Mono
            } else {
                UnityBackend::Unknown
            };
            return Some(EngineKind::Unity(backend));
        }
    }
    if resolve(root, "Engine/Binaries").is_dir()
        && entries(root).any(|p| {
            if p.is_file() {
                return suffix(&p, "-win64-shipping.exe");
            }
            entries(&resolve(&p, "Content/Paks")).any(|f| suffix(&f, ".pak") && f.is_file())
                || entries(&resolve(&p, "Binaries/Win64"))
                    .any(|f| suffix(&f, "-win64-shipping.exe") && f.is_file())
        })
    {
        return Some(EngineKind::Unreal);
    }
    wolf(root).then_some(EngineKind::WolfRpg)
}

pub(crate) fn wolf_basic_data(root: &Path) -> PathBuf {
    resolve(root, "Data/BasicData")
}

/// WOLF RPG Editor games are Windows programs with a `Data` folder, either
/// loose, packed into `Data.wolf`, or with each subfolder packed.
fn wolf(root: &Path) -> bool {
    if !entries(root).any(|p| windows_exe(&p) && p.is_file()) {
        return false;
    }
    let packed = |p: &Path| (suffix(p, ".wolf") || suffix(p, ".wolfx")) && p.is_file();
    if packed(&resolve(root, "Data.wolf")) || entries(&resolve(root, "Data")).any(|p| packed(&p)) {
        return true;
    }
    let basic = wolf_basic_data(root);
    if resolve(root, "Data/MapData").is_dir()
        && ["CommonEvent.dat", "Game.dat", "SysDatabase.project"]
            .iter()
            .any(|name| resolve(&basic, name).is_file())
    {
        return true;
    }
    // Other engines use this name too. WOLF archives start with "DX".
    let mut magic = [0; 2];
    wolf_executable(root).is_some()
        && fs::File::open(resolve(root, "Data.pak"))
            .and_then(|mut f| f.read_exact(&mut magic))
            .is_ok()
        && magic == *b"DX"
}

/// `GamePro.exe` comes from the Pro edition.
fn wolf_executable(root: &Path) -> Option<PathBuf> {
    ["Game.exe", "GamePro.exe"]
        .iter()
        .map(|name| resolve(root, name))
        .find(|p| p.is_file())
}

/// Major version in the header of a Godot resource pack at `offset`.
fn pack_version(file: &mut fs::File, offset: u64) -> Option<u32> {
    // Magic, pack format, then the engine's major, minor and patch version.
    let mut header = [0; 12];
    file.seek(SeekFrom::Start(offset)).ok()?;
    file.read_exact(&mut header).ok()?;
    (header[..4] == *b"GDPC").then(|| u32::from_le_bytes(header[8..].try_into().unwrap()))
}

/// Version of the pack inside an executable. Every Godot binary contains the
/// text `GDPC`, so follow the pointers the engine uses instead of searching.
fn embedded_version(exe: &Path) -> Option<u32> {
    let mut file = fs::File::open(exe).ok()?;
    // The pack is followed by its size and the magic again.
    let end = file.seek(SeekFrom::End(-12)).ok()?;
    let mut tail = [0; 12];
    file.read_exact(&mut tail).ok()?;
    if tail[8..] == *b"GDPC" {
        let size = u64::from_le_bytes(tail[..8].try_into().unwrap());
        return pack_version(&mut file, end.checked_sub(size)?);
    }
    // A signature may follow it on Windows. Use the section named "pck".
    let mut head = vec![0; 4096.min(usize::try_from(end).ok()?)];
    file.seek(SeekFrom::Start(0)).ok()?;
    file.read_exact(&mut head).ok()?;
    let int = |at: usize| {
        Some(u32::from_le_bytes(
            head.get(at..at + 4)?.try_into().unwrap(),
        ))
    };
    let pe = int(0x3c)? as usize;
    if !head.starts_with(b"MZ") || head.get(pe..pe + 4)? != b"PE\0\0" {
        return None;
    }
    let sections = (int(pe + 4)? >> 16) as usize;
    let table = pe + 24 + (int(pe + 20)? & 0xffff) as usize;
    (0..sections).find_map(|i| {
        let at = table + i * 40;
        (head.get(at..at + 8)? == b"pck\0\0\0\0\0")
            .then(|| int(at + 20))
            .flatten()
            .and_then(|offset| pack_version(&mut file, offset.into()))
    })
}

/// A Godot game and, if it is clear, the executable that runs it.
fn godot(root: &Path, selected: Option<&PathBuf>) -> Option<(EngineKind, Option<PathBuf>)> {
    let version = |path: PathBuf| pack_version(&mut fs::File::open(path).ok()?, 0);
    let runs = |exe: &PathBuf| {
        let mut full = exe.as_os_str().to_owned();
        full.push(".pck");
        embedded_version(exe)
            .or_else(|| version(exe.with_extension("pck")))
            .or_else(|| version(full.into()))
    };
    let candidates: Vec<_> = match selected {
        Some(exe) => vec![exe.clone()],
        None => entries(root)
            .filter(|p| executable_file(p) && !suffix(p, ".so"))
            .collect(),
    };
    let mut found: Vec<_> = candidates
        .into_iter()
        .filter_map(|exe| Some((runs(&exe)?, exe)))
        .collect();
    // Prefer a native build over the Windows one beside it.
    if found.iter().any(|(_, exe)| !windows_exe(exe)) {
        found.retain(|(_, exe)| !windows_exe(exe));
    }
    let major = match found.first() {
        Some((major, _)) => *major,
        None => entries(root)
            .filter(|p| suffix(p, ".pck"))
            .find_map(version)?,
    };
    let csharp = resolve(root, "GodotSharp").is_dir()
        || entries(root).any(|dir| {
            dir.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("data_"))
                && ["GodotSharp.dll", "Assemblies", "Mono"]
                    .iter()
                    .any(|name| resolve(&dir, name).exists())
        });
    let exe = (found.len() == 1).then(|| found.remove(0).1);
    Some((EngineKind::Godot { major, csharp }, exe))
}

fn shipping(root: &Path) -> Option<PathBuf> {
    let mut candidates = entries(root)
        .flat_map(|p| {
            let nested = resolve(&p, "Binaries/Win64");
            std::iter::once(p).chain(entries(&nested))
        })
        .filter(|p| suffix(p, "-win64-shipping.exe") && p.is_file());
    let exe = candidates.next()?;
    candidates.next().is_none().then_some(exe)
}

pub const BLOCKED: &str =
    "Launch blocked: anti-cheat detected. UniversalCheats will not install a bridge.";

pub(crate) fn marker(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let stem = lower.split('.').next().unwrap_or_default();
    ["easyanticheat", "battleye", "vanguard", "anticheatexpert"]
        .iter()
        .any(|m| stem.contains(m))
        || [
            "ace",
            "eac",
            "beservice",
            "beservice_x64",
            "beclient",
            "beclient_x64",
            "vgc",
            "vgk",
            "start_protected_game",
        ]
        .contains(&stem)
        || stem.starts_with("ace-")
        || stem.starts_with("ace_")
        || stem.ends_with("_be") && lower.ends_with(".exe")
}

// Inspect names only; never descend through links into unrelated trees.
pub fn scan_anticheat(root: &Path) -> io::Result<bool> {
    if root
        .file_name()
        .is_some_and(|n| marker(&n.to_string_lossy()))
    {
        return Ok(true);
    }
    let mut pending = vec![root.to_owned()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            if marker(&entry.file_name().to_string_lossy()) {
                return Ok(true);
            }
            if entry.file_type()?.is_dir() {
                pending.push(entry.path());
            }
        }
    }
    Ok(false)
}

pub fn detect(selected: &Path) -> Result<Game, String> {
    let selected = selected.canonicalize().map_err(|e| e.to_string())?;
    let (mut root, mut executable) = if selected.is_dir() {
        (selected, None)
    } else if executable_file(&selected) {
        (
            selected
                .parent()
                .ok_or("Missing game directory.")?
                .to_owned(),
            Some(selected),
        )
    } else {
        return Err("Select a game folder or executable.".into());
    };
    if executable.is_none()
        && root
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("www"))
        && resolve(&root, "js").is_dir()
    {
        root.pop();
    }
    // Unreal shipping builds usually live in Project/Binaries/Win64.
    if executable
        .as_ref()
        .is_some_and(|p| suffix(p, "-win64-shipping.exe"))
        && let Some(parent) = root.ancestors().nth(3)
        && suffix(&root, "win64")
        && root.parent().is_some_and(|p| suffix(p, "binaries"))
        && resolve(parent, "Engine/Binaries").is_dir()
    {
        root = parent.to_owned();
    }
    let (engine, scripts) = if let Some((version, scripts)) = identify(&root) {
        (EngineKind::RpgMaker(version), scripts)
    } else {
        let engine = match identify_other(&root) {
            Some(engine) => engine,
            None => {
                if let Some((engine, exe)) = godot(&root, executable.as_ref()) {
                    executable = executable.or(exe);
                    engine
                } else {
                    executable = Some(fallback(&root, executable.as_ref())?);
                    EngineKind::GenericMemory
                }
            }
        };
        let scripts = if engine == EngineKind::RenPy {
            Scripts::RenPy(resolve(&root, "game"))
        } else if matches!(
            engine,
            EngineKind::Unity(UnityBackend::Mono | UnityBackend::Il2Cpp)
        ) {
            Scripts::Unity
        } else if matches!(engine, EngineKind::WolfRpg | EngineKind::GenericMemory) {
            // The editor and settings programs may sit beside the game.
            if engine == EngineKind::WolfRpg
                && executable.as_ref().is_none_or(|p| {
                    ["editor.exe", "editorpro.exe", "config.exe"]
                        .iter()
                        .any(|name| suffix(p, name))
                })
            {
                executable = wolf_executable(&root).or(executable);
            }
            if cfg!(target_os = "android") {
                Scripts::Unavailable
            } else {
                Scripts::Memory
            }
        } else if matches!(engine, EngineKind::Godot { major: 3 | 4, .. }) {
            Scripts::Godot
        } else if engine == EngineKind::Unreal {
            if !executable
                .as_ref()
                .is_some_and(|p| suffix(p, "-win64-shipping.exe"))
            {
                executable = shipping(&root);
            }
            Scripts::Unreal
        } else {
            Scripts::Unavailable
        };
        (engine, scripts)
    };
    let has_anticheat = scan_anticheat(&root)
        .map_err(|e| format!("Launch blocked: incomplete anti-cheat scan: {e}"))?;
    #[cfg(target_os = "linux")]
    if engine == EngineKind::RenPy && executable.is_none() {
        let mut scripts = entries(&root).filter(|p| suffix(p, ".sh") && executable_file(p));
        if let Some(script) = scripts.next()
            && scripts.next().is_none()
        {
            executable = Some(script);
        }
    }
    #[cfg(target_os = "linux")]
    if matches!(scripts, Scripts::Unity) && executable.is_none() {
        let runner = root.join("run_bepinex.sh");
        if executable_file(&runner) {
            executable = Some(runner);
        }
    }
    if matches!(scripts, Scripts::Unity) && executable.is_none() {
        let mut candidates = entries(&root).filter(|p| {
            executable_file(p)
                && !suffix(p, ".so")
                && p.file_stem().is_some_and(|stem| {
                    resolve(&root, &format!("{}_Data", stem.to_string_lossy())).is_dir()
                })
        });
        if let Some(exe) = candidates.next()
            && candidates.next().is_none()
        {
            executable = Some(exe);
        }
    }
    executable = executable.or_else(|| find_executable(&root));
    Ok(Game {
        root,
        executable,
        engine,
        has_anticheat,
        scripts,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generic_requires_an_executable_and_checks_nested_markers() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("Custom.exe");
        fs::write(&exe, "MZ").unwrap();
        for path in [dir.path(), exe.as_path()] {
            let game = detect(path).unwrap();
            assert_eq!(game.engine, EngineKind::GenericMemory);
            assert_eq!(game.scripts, Scripts::Memory);
            assert!(!game.has_anticheat);
        }
        fs::write(dir.path().join("Other.exe"), "MZ").unwrap();
        assert!(detect(dir.path()).is_err());
        let nested = dir.path().join("bin/tools");
        fs::create_dir_all(&nested).unwrap();
        for marker in [
            "EasyAntiCheat",
            "BattlEye",
            "ACE.dll",
            "Vanguard",
            "vgk.sys",
        ] {
            fs::write(nested.join(marker), "").unwrap();
            assert!(detect(&exe).unwrap().has_anticheat);
            fs::remove_file(nested.join(marker)).unwrap();
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn native_fallback_skips_scripts_and_shared_libraries() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        for (name, header) in [
            ("launch.sh", "#!/bin/sh"),
            ("lib.so", "\x7fELF"),
            ("Custom", "\x7fELF"),
        ] {
            let path = dir.path().join(name);
            fs::write(&path, header).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
            assert_eq!(detect(&path).is_ok(), name == "Custom");
        }
        let game = detect(dir.path()).unwrap();
        assert_eq!(game.engine, EngineKind::GenericMemory);
        assert_eq!(game.runtime(), Some(Runtime::Native));
    }

    #[test]
    fn other_engines_need_combined_signatures() {
        for (engine, dir, marker, extra) in [
            (EngineKind::RenPy, "renpy", "game/story.rpy", ""),
            (EngineKind::RenPy, "RenPy", "Game/story.RPYC", ""),
            (
                EngineKind::Unity(UnityBackend::Mono),
                "Title_Data",
                "UnityPlayer.so",
                "Title_Data/Managed/Assembly-CSharp.dll",
            ),
            (
                EngineKind::Unity(UnityBackend::Il2Cpp),
                "Title_Data",
                "UnityPlayer.dll",
                "GameAssembly.dll",
            ),
            (
                EngineKind::Unity(UnityBackend::Unknown),
                "Title_Data",
                "UnityPlayer.dll",
                "",
            ),
            (
                EngineKind::Unreal,
                "Engine/Binaries",
                "Title/Content/Paks/base.pak",
                "",
            ),
            (
                EngineKind::Unreal,
                "Engine/Binaries",
                "Title/Binaries/Win64/Title-Win64-Shipping.exe",
                "",
            ),
        ] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path();
            fs::create_dir_all(root.join(dir)).unwrap();
            assert!(detect(root).is_err());
            for name in [marker, extra, "Title.exe"]
                .into_iter()
                .filter(|s| !s.is_empty())
            {
                let path = root.join(name);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, "").unwrap();
            }
            let exe = root.join(if marker.ends_with(".exe") {
                marker
            } else {
                "Title.exe"
            });
            for path in [root, &exe] {
                let game = detect(path).unwrap();
                assert_eq!(game.engine, engine);
                if engine == EngineKind::RenPy {
                    assert!(matches!(game.scripts, Scripts::RenPy(ref dir) if dir.is_dir()));
                } else if matches!(
                    engine,
                    EngineKind::Unity(UnityBackend::Mono | UnityBackend::Il2Cpp)
                ) {
                    assert_eq!(game.scripts, Scripts::Unity);
                } else if engine == EngineKind::Unreal {
                    assert_eq!(game.scripts, Scripts::Unreal);
                    if marker.ends_with(".exe") {
                        assert_eq!(game.executable.as_ref(), Some(&exe));
                    }
                } else {
                    assert_eq!(game.scripts, Scripts::Unavailable);
                }
                assert!(!game.has_anticheat);
            }
        }
    }

    #[test]
    fn wolf_rpg_layouts() {
        for (files, found) in [
            (&["Data.wolf"][..], true),
            (&["data/basicdata.WOLF"], true),
            (
                &["Data/BasicData/CommonEvent.dat", "Data/MapData/a.mps"],
                true,
            ),
            (
                &["Data/BasicData/SysDatabase.project", "Data/MapData/a.mps"],
                true,
            ),
            // Either half alone is not enough.
            (&["Data/BasicData/Game.dat"], false),
            (&["Data/MapData/a.mps"], false),
            (&["Data.pak"], false),
        ] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().canonicalize().unwrap();
            for name in files {
                let path = root.join(name);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, "").unwrap();
            }
            // The engine is always a Windows program.
            assert!(detect(&root).is_err(), "{files:?}");
            let exe = root.join("Game.exe");
            fs::write(&exe, "").unwrap();
            fs::write(root.join("Config.exe"), "").unwrap();
            for path in [&root, &exe, &root.join("Config.exe")] {
                let game = detect(path).unwrap();
                assert_eq!(game.scripts, Scripts::Memory);
                if !found {
                    assert_eq!(game.engine, EngineKind::GenericMemory);
                } else {
                    assert_eq!(game.engine, EngineKind::WolfRpg);
                    assert_eq!(game.executable.as_ref(), Some(&exe));
                    #[cfg(target_os = "linux")]
                    assert!(matches!(game.runtime(), Some(Runtime::WineOrProton { .. })));
                }
            }
            if files == ["Data.pak"] {
                fs::write(root.join("Data.pak"), "DX\x06\0").unwrap();
                assert_eq!(detect(&root).unwrap().engine, EngineKind::WolfRpg);
            }
            fs::write(root.join("EasyAntiCheat.exe"), "").unwrap();
            assert!(detect(&root).map_or(true, |g| g.has_anticheat));
        }
    }

    fn pack(major: u32) -> Vec<u8> {
        let mut bytes = b"GDPC".to_vec();
        for number in [major - 2, major, 1, 0] {
            bytes.extend(number.to_le_bytes());
        }
        bytes.extend([7; 40]);
        bytes
    }

    #[test]
    fn godot_packs_beside_and_inside_executables() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let exe = root.join("Title.exe");
        // Every engine binary contains the magic somewhere.
        fs::write(&exe, b"MZ..GDPC............GDPC........").unwrap();
        assert_eq!(detect(&root).unwrap().engine, EngineKind::GenericMemory);
        // Wwise sound banks also use this extension.
        fs::write(root.join("Title.pck"), b"AKPK............").unwrap();
        assert_eq!(detect(&root).unwrap().engine, EngineKind::GenericMemory);
        let kind = |major, csharp| EngineKind::Godot { major, csharp };
        for major in [3, 4] {
            fs::write(root.join("Title.pck"), pack(major)).unwrap();
            for path in [&root, &exe] {
                let game = detect(path).unwrap();
                assert_eq!(game.engine, kind(major, false));
                assert_eq!(game.scripts, Scripts::Godot);
                assert_eq!(game.executable.as_ref(), Some(&exe));
            }
        }
        fs::write(root.join("Title.pck"), pack(5)).unwrap();
        assert_eq!(detect(&root).unwrap().scripts, Scripts::Unavailable);
        fs::remove_file(root.join("Title.pck")).unwrap();

        let mut bytes = b"MZ engine".to_vec();
        bytes.extend(pack(4));
        bytes.extend((pack(4).len() as u64).to_le_bytes());
        bytes.extend(b"GDPC");
        fs::write(&exe, bytes).unwrap();
        assert_eq!(detect(&root).unwrap().engine, kind(4, false));

        // Signed: only the section table points to the pack.
        let mut bytes = vec![0; 0x400];
        bytes[..2].copy_from_slice(b"MZ");
        bytes[0x3c] = 0x80;
        bytes[0x80..0x84].copy_from_slice(b"PE\0\0");
        bytes[0x86] = 2;
        bytes[0x94] = 0xf0;
        let table = 0x80 + 24 + 0xf0 + 40;
        bytes[table..table + 3].copy_from_slice(b"pck");
        bytes[table + 20..table + 24].copy_from_slice(&0x400u32.to_le_bytes());
        bytes.extend(pack(3));
        bytes.extend(b"certificate");
        fs::write(&exe, bytes).unwrap();
        assert_eq!(detect(&exe).unwrap().engine, kind(3, false));

        fs::create_dir_all(root.join("data_Title_x86_64")).unwrap();
        fs::write(root.join("data_Title_x86_64/GodotSharp.dll"), "").unwrap();
        assert_eq!(detect(&exe).unwrap().engine.label(), "Godot 3 C#");
        fs::write(root.join("EasyAntiCheat.dll"), "").unwrap();
        assert!(detect(&root).unwrap().has_anticheat);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn godot_prefers_the_native_build() {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        for name in ["Title.exe", "Title.x86_64", "libsteam_api.so"] {
            fs::write(root.join(name), "engine").unwrap();
            fs::set_permissions(root.join(name), fs::Permissions::from_mode(0o755)).unwrap();
        }
        fs::write(root.join("Title.pck"), pack(4)).unwrap();
        let game = detect(&root).unwrap();
        assert_eq!(game.executable, Some(root.join("Title.x86_64")));
        assert_eq!(game.runtime(), Some(Runtime::Native));
    }

    #[test]
    fn nested_markers_ignore_case_and_avoid_ace_substrings() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let nested = root.join("Space/Data");
        fs::create_dir_all(&nested).unwrap();
        fs::write(root.join("Game.rgss3a"), "").unwrap();
        assert!(!detect(root).unwrap().has_anticheat);
        for marker in [
            "EasyAntiCheat",
            "BATTLEYE",
            "ace",
            "Vanguard",
            "EasyAntiCheat_EOS_Setup.exe",
            "ACE-BASE.sys",
        ] {
            let path = nested.join(marker);
            fs::create_dir(&path).unwrap();
            assert!(detect(root).unwrap().has_anticheat, "{marker}");
            fs::remove_dir(path).unwrap();
        }
    }

    #[test]
    fn all_engines_from_folders_and_files() {
        for (engine, marker) in [
            (Engine::XP, "data/scripts.rxdata"),
            (Engine::VX, "Data/Scripts.rvdata"),
            (Engine::VXAce, "Data/Scripts.rvdata2"),
            (Engine::MV, "www/js/rpg_core.js"),
            (Engine::MZ, "js/rmmz_core.js"),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join(marker);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, "").unwrap();
            let exe = dir.path().join("Custom.EXE");
            fs::write(&exe, "").unwrap();
            for input in [dir.path(), exe.as_path()] {
                let game = detect(input).unwrap();
                assert_eq!(game.engine, EngineKind::RpgMaker(engine));
                assert_eq!(game.executable, Some(exe.canonicalize().unwrap()));
                if let Scripts::Plugins {
                    directory,
                    registry,
                } = game.scripts
                {
                    let js = file.canonicalize().unwrap().parent().unwrap().to_owned();
                    assert_eq!(directory, js.join("plugins"));
                    assert_eq!(registry, js.join("plugins.js"));
                } else {
                    assert_eq!(game.scripts, Scripts::Rgss(file.canonicalize().unwrap()));
                }
            }
        }
    }

    #[test]
    fn custom_ini_and_packed_game() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert!(detect(root).is_err());
        fs::write(
            root.join("Game.ini"),
            "[Game]\nScripts=Code\\Custom.rvdata2",
        )
        .unwrap();
        let game = detect(root).unwrap();
        assert_eq!(
            game.scripts,
            Scripts::Rgss(game.root.join("Code/Custom.rvdata2"))
        );
        assert_eq!(game.runtime(), None);
        fs::write(root.join("Game.rgss3a"), "").unwrap();
        assert!(matches!(detect(root).unwrap().scripts, Scripts::Packed(_)));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_runtime() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("steamapps/common/Test");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("Game.rgssad"), "").unwrap();
        fs::write(root.join("Game.EXE"), "").unwrap();
        assert_eq!(
            detect(&root).unwrap().runtime(),
            Some(Runtime::WineOrProton {
                steam_library: true
            })
        );
        fs::write(root.join("Game"), "").unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(root.join("Game"), fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(detect(&root).unwrap().runtime(), Some(Runtime::Native));
    }
}
