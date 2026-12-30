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
    /// Unreal Engine 3. There is no adapter for it, so its memory is searched.
    Unreal3,
    /// 64-bit games have a bridge. The memory of the others is searched.
    Genome {
        bridge: bool,
    },
    /// `major` comes from the game's resource pack.
    Godot {
        major: u32,
        csharp: bool,
    },
    WolfRpg,
    /// Its own Python loads our script as a mod.
    Sims4,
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
            Self::Sims4 => "The Sims 4",
            Self::GenericMemory => "Generic / Memory Trainer",
            Self::Cocos => "Cocos2d-x",
            Self::ChronoTrigger => "Cocos2d-x (Chrono Trigger)",
            Self::Unity(UnityBackend::Mono) => "Unity Mono",
            Self::Unity(UnityBackend::Il2Cpp) => "Unity IL2CPP",
            Self::Unity(UnityBackend::Unknown) => "Unity (unknown backend)",
            Self::Unreal => "Unreal 4/5",
            Self::Unreal3 => "Unreal Engine 3",
            Self::Genome { .. } => "Genome Engine",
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
            Self::Unreal3 => "Unreal Engine 3",
            Self::Genome { .. } => "Genome",
            Self::Godot { .. } => "Godot",
            Self::WolfRpg => "WOLF RPG",
            Self::Sims4 => "The Sims 4",
            Self::GenericMemory => "Generic Memory",
            Self::Cocos => "Cocos2d-x",
            Self::ChronoTrigger => "Chrono Trigger",
        }
    }

    /// No script access at all: values are found in the process memory, and a
    /// running game can be attached to.
    pub fn memory_only(self) -> bool {
        matches!(
            self,
            Self::GenericMemory | Self::Unreal3 | Self::Genome { bridge: false }
        )
    }

    /// The memory can be searched too, in a session beside the bridge.
    pub fn memory_beside(self) -> bool {
        matches!(
            self,
            Self::Unreal | Self::Sims4 | Self::Genome { bridge: true }
        )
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
    Genome,
    Sims4,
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
    let first = files.next();
    if let Some(first) = &first
        && files.next().is_none()
        && !helper(first)
    {
        return Ok(first.clone());
    }
    let standard = resolve(root, "Game.exe");
    if memory_executable(&standard) {
        return Ok(standard);
    }
    if let Some(game) = guess(root) {
        return Ok(game);
    }
    // A lone program is taken, whatever its name.
    match first {
        Some(first) if entries(root).filter(|p| memory_executable(p)).count() == 1 => Ok(first),
        Some(_) => Err("Multiple executables found. Select the game executable directly."),
        None => Err("No supported engine or game executable found."),
    }
}

/// Programs which come with games but are not the game.
fn helper(path: &Path) -> bool {
    let name = path
        .file_stem()
        .map(|n| n.to_string_lossy().to_ascii_lowercase());
    name.is_some_and(|name| {
        [
            "unins", "setup", "install", "redist", "dxsetup", "directx", "dotnet", "prereq",
            "crash", "report", "helper", "handler", "update", "launcher", "browser", "config",
        ]
        .iter()
        .any(|word| name.contains(word))
    })
}

/// The game among the programs of all folders: the one named like the game's
/// folder, else the largest. A launcher only if there is nothing else.
fn guess(root: &Path) -> Option<PathBuf> {
    let plain = |name: &std::ffi::OsStr| {
        name.to_string_lossy()
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect::<String>()
            .to_ascii_lowercase()
    };
    let wanted = root.file_name().map(plain).filter(|n| !n.is_empty());
    let mut pending = vec![(root.to_owned(), 0)];
    let mut programs = Vec::new();
    while let Some((dir, depth)) = pending.pop() {
        for path in entries(&dir) {
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.is_dir() {
                let name = path.file_name().map(plain).unwrap_or_default();
                if depth < 6 && !name.contains("redist") && name != "directx" {
                    pending.push((path, depth + 1));
                }
            } else if memory_executable(&path) {
                let game = !helper(&path);
                // Of the helpers only a launcher can stand in for the game.
                if game
                    || path
                        .file_stem()
                        .is_some_and(|n| plain(n).contains("launcher"))
                {
                    let named = path.file_stem().map(plain) == wanted;
                    programs.push(((game, named, meta.len()), path));
                }
            }
        }
    }
    programs.sort_by_key(|(rank, _)| std::cmp::Reverse(*rank));
    let (rank, _) = programs.first()?;
    // Nothing tells two alike apart.
    let tie = programs.get(1).is_some_and(|(next, _)| next == rank);
    (!tie).then(|| programs.swap_remove(0).1)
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
    let name = rgss_name(root);
    let (settings, configured) = rgss_settings(root, &name);
    for (engine, ext, archive, library) in [
        (Engine::VXAce, "rvdata2", "rgss3a", "rgss3"),
        (Engine::VX, "rvdata", "rgss2a", "rgss2"),
        (Engine::XP, "rxdata", "rgssad", "rgss1"),
    ] {
        let custom = configured
            .as_ref()
            .filter(|p| p.to_ascii_lowercase().ends_with(&format!(".{ext}")));
        let default = format!("Data/Scripts.{ext}");
        let path = resolve(root, custom.map_or(default.as_str(), String::as_str));
        if path.is_file() {
            return Some((engine, Scripts::Rgss(path)));
        }
        let packed = resolve(root, &format!("{name}.{archive}"));
        if packed.is_file() {
            return Some((engine, Scripts::Packed(packed)));
        }
        if custom.is_some() || settings.to_ascii_lowercase().contains(library) {
            return Some((engine, Scripts::Rgss(path)));
        }
    }
    None
}

/// RGSS games read `Game.ini` and `Game.rgssad`. Those which rename their
/// program name both after it.
fn rgss_name(root: &Path) -> String {
    if resolve(root, "Game.ini").is_file() {
        return "Game".into();
    }
    entries(root)
        .filter(|p| windows_exe(p))
        .find_map(|exe| {
            let name = exe.file_stem()?.to_str()?.to_owned();
            let (settings, _) = rgss_settings(root, &name);
            settings
                .to_ascii_lowercase()
                .contains("rgss")
                .then_some(name)
        })
        .unwrap_or_else(|| "Game".into())
}

/// The settings of an RGSS game, and the scripts file named in them.
fn rgss_settings(root: &Path, name: &str) -> (String, Option<String>) {
    let ini = fs::read(resolve(root, &format!("{name}.ini"))).unwrap_or_default();
    let settings = String::from_utf8_lossy(&ini).replace('\0', "");
    let configured = settings
        .lines()
        .filter_map(|line| line.split_once('='))
        .find(|(key, _)| key.trim().eq_ignore_ascii_case("scripts"))
        .map(|(_, value)| value.trim().trim_matches('"').replace('\\', "/"));
    (settings, configured)
}

/// The name of the scripts inside the archive of a packed RGSS game.
pub(crate) fn packed_scripts(root: &Path, version: Engine) -> String {
    let ext = match version {
        Engine::XP => "rxdata",
        Engine::VX => "rvdata",
        _ => "rvdata2",
    };
    rgss_settings(root, &rgss_name(root))
        .1
        .filter(|p| p.to_ascii_lowercase().ends_with(&format!(".{ext}")))
        .unwrap_or_else(|| format!("Data/Scripts.{ext}"))
}

/// The start script of a Ren'Py game for Linux. A copy made on Windows, or
/// installed for Proton, has it without the permission to run.
#[cfg(any(target_os = "linux", test))]
fn renpy_script(root: &Path) -> Option<PathBuf> {
    let native = entries(&resolve(root, "lib")).any(|dir| {
        dir.is_dir()
            && dir
                .file_name()
                .is_some_and(|n| n.to_string_lossy().contains("linux-"))
    });
    let scripts: Vec<_> = entries(root)
        .filter(|p| suffix(p, ".sh") && p.is_file())
        .collect();
    // Ren'Py names it like its Python file. Others may lie beside it.
    let mut own = scripts
        .iter()
        .filter(|p| native && p.with_extension("py").is_file());
    match (own.next(), own.next()) {
        (Some(script), None) => Some(script.clone()),
        _ => match scripts.as_slice() {
            [script] if executable_file(script) => Some(script.clone()),
            _ => None,
        },
    }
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

/// Whether a Windows program is for 64-bit or 32-bit processors.
pub(crate) fn windows_bits(exe: &Path) -> Option<u32> {
    let mut head = Vec::new();
    let file = fs::File::open(exe).ok()?;
    file.take(4096).read_to_end(&mut head).ok()?;
    let word = |at: usize| Some(u32::from_le_bytes(*head.get(at..)?.first_chunk()?) as usize);
    let pe = word(0x3c)?;
    if !head.starts_with(b"MZ") || word(pe)? != 0x4550 {
        return None;
    }
    match word(pe + 4)? & 0xffff {
        0x8664 => Some(64),
        0x14c => Some(32),
        _ => None,
    }
}

/// Whether the bridge knows this kind of the engine. Of the 32-bit games only
/// Risen 2 describes its classes like the later ones do; the first Risen before
/// its update and Gothic 3 do not.
fn genome_bridge(exe: &Path) -> bool {
    const CLASS: &[u8] = b".?AVbCRuntimeProperty@@";
    match windows_bits(exe) {
        Some(64) => true,
        Some(32) => fs::read(exe).is_ok_and(|b| b.windows(CLASS.len()).any(|w| w == CLASS)),
        _ => false,
    }
}

// The system directory also contains utility programs such as curl.exe.
fn genome(root: &Path) -> Option<PathBuf> {
    // Risen calls it "bin".
    let system = ["system", "bin"]
        .map(|name| resolve(root, name))
        .into_iter()
        .find(|p| p.is_dir())?;
    let exe = [
        "ELEX2.exe",
        "ELEX.exe",
        "Risen3.exe",
        "Risen2.exe",
        "Risen.exe",
        "Gothic3.exe",
    ]
    .into_iter()
    .map(|name| resolve(&system, name))
    .find(|p| p.is_file())?;
    let packed = resolve(root, "data/packed");
    let modern = resolve(root, "data/ini/ConfigDefault.xml").is_file()
        && (resolve(root, "data/ini/mount_packed.xml").is_file()
            && entries(&packed).any(|p| suffix(&p, ".pak") && p.is_file())
            // Risen 2
            || resolve(root, "data/ini/mountlist_packed.ini").is_file());
    let classic = resolve(&system, "Engine.dll").is_file()
        && resolve(&system, "Game.dll").is_file()
        && (resolve(root, "ini/ge3.ini").is_file()
            || resolve(root, "data/ini/ConfigDefault.xml").is_file());
    (modern || classic).then_some(exe)
}

fn sims4(root: &Path) -> Option<PathBuf> {
    let exe = resolve(root, "Game/Bin/TS4_x64.exe");
    (exe.is_file() && resolve(root, "Data/Simulation/Gameplay").is_dir()).then_some(exe)
}

fn identify_other(root: &Path) -> Option<EngineKind> {
    if resolve(root, "renpy").is_dir()
        && entries(&resolve(root, "game"))
            // Released games often keep their scripts in archives only.
            .any(|p| [".rpy", ".rpyc", ".rpa"].iter().any(|end| suffix(&p, end)) && p.is_file())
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
    if unreal3(root) {
        return Some(EngineKind::Unreal3);
    }
    wolf(root).then_some(EngineKind::WolfRpg)
}

/// Unreal Engine 1 to 3 keep programs in `Binaries`, and Unreal Engine 3 keeps
/// its cooked packages in `<Name>Game/CookedPC`, beside an `Engine` folder.
fn unreal3(root: &Path) -> bool {
    resolve(root, "Engine").is_dir()
        && ["Binaries/Win32", "Binaries/Win64"]
            .iter()
            .any(|dir| resolve(root, dir).is_dir())
        && entries(root).any(|game| {
            suffix(&game, "game")
                && entries(&game).any(|dir| {
                    dir.is_dir()
                        && dir.file_name().is_some_and(|n| {
                            n.to_string_lossy()
                                .to_ascii_lowercase()
                                .starts_with("cookedpc")
                        })
                })
        })
}

/// The one game program in `Binaries`, the 64-bit one if there are both.
fn unreal3_executable(root: &Path) -> Option<PathBuf> {
    for dir in ["Binaries/Win64", "Binaries/Win32"] {
        let mut programs = entries(&resolve(root, dir)).filter(|p| {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().to_ascii_lowercase());
            windows_exe(p)
                && p.is_file()
                && name.is_some_and(|n| {
                    ["launcher", "setup", "unins", "crash", "redist"]
                        .iter()
                        .all(|helper| !n.contains(helper))
                })
        });
        if let Some(first) = programs.next() {
            // Several: the user has to say which one is the game.
            // With the spelling of the disk, as the running process reports it.
            return (programs.next().is_none())
                .then(|| first.canonicalize().ok())
                .flatten();
        }
    }
    None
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

/// A Ren'Py start script which was selected without the permission to run.
fn linux_start_script(path: &Path) -> bool {
    #[cfg(target_os = "linux")]
    return path
        .parent()
        .is_some_and(|root| renpy_script(root).as_deref() == Some(path));
    #[cfg(not(target_os = "linux"))]
    {
        let _ = path;
        false
    }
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
    } else if executable_file(&selected) || linux_start_script(&selected) {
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
    // Keep an explicitly selected DX11 build in its own game directory.
    if root
        .file_name()
        .is_some_and(|s| s.eq_ignore_ascii_case("system") || s.eq_ignore_ascii_case("bin"))
        && let Some(parent) = root.parent()
        && let Some(exe) = genome(parent)
        && executable.as_ref().is_none_or(|selected| *selected == exe)
    {
        root = parent.to_owned();
    }
    if let Some(parent) = root.ancestors().nth(2)
        && sims4(parent).is_some()
    {
        root = parent.to_owned();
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
    // Unreal Engine 3 programs live in Binaries/Win32 or Win64.
    if executable.is_some()
        && (suffix(&root, "win32") || suffix(&root, "win64"))
        && root.parent().is_some_and(|p| suffix(p, "binaries"))
        && let Some(game) = root.ancestors().nth(2)
        && unreal3(game)
    {
        root = game.to_owned();
    }
    let (engine, scripts) = if let Some((version, scripts)) = identify(&root) {
        // Else the player named like its settings, also beside other programs.
        let player = resolve(&root, &format!("{}.exe", rgss_name(&root)));
        if matches!(scripts, Scripts::Rgss(_) | Scripts::Packed(_))
            && executable.is_none()
            && find_executable(&root).is_none()
            && player.is_file()
        {
            executable = Some(player);
        }
        (EngineKind::RpgMaker(version), scripts)
    } else {
        let engine = match identify_other(&root) {
            Some(engine) => engine,
            None => {
                if let Some(exe) = sims4(&root) {
                    // Its launcher and tools are beside it.
                    executable = Some(exe);
                    EngineKind::Sims4
                } else if let Some(exe) =
                    genome(&root).filter(|exe| executable.as_ref().is_none_or(|p| p == exe))
                {
                    let bridge = !cfg!(target_os = "android") && genome_bridge(&exe);
                    executable = Some(exe);
                    EngineKind::Genome { bridge }
                } else if let Some((engine, exe)) = godot(&root, executable.as_ref()) {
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
        } else if engine == EngineKind::WolfRpg || engine.memory_only() {
            if engine == EngineKind::Unreal3 {
                executable = executable.or_else(|| unreal3_executable(&root));
            }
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
        } else if matches!(engine, EngineKind::Genome { .. }) {
            Scripts::Genome
        } else if engine == EngineKind::Sims4 && !cfg!(target_os = "android") {
            Scripts::Sims4
        } else {
            Scripts::Unavailable
        };
        (engine, scripts)
    };
    let has_anticheat = scan_anticheat(&root)
        .map_err(|e| format!("Launch blocked: incomplete anti-cheat scan: {e}"))?;
    #[cfg(target_os = "linux")]
    if engine == EngineKind::RenPy && executable.is_none() {
        executable = renpy_script(&root);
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
    fn an_unknown_game_is_found_in_any_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Some Game");
        let program = |name: &str, size: usize| {
            let path = root.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, vec![0; size]).unwrap();
        };
        let found = || {
            let exe = detect(&root).unwrap().executable.unwrap();
            exe.file_name().unwrap().to_string_lossy().into_owned()
        };
        program("uninstall.exe", 900);
        // As before, a lone program is taken.
        assert_eq!(found(), "uninstall.exe");
        program("TheLauncher.exe", 500);
        assert_eq!(found(), "TheLauncher.exe");
        program("bin/x64/tool.exe", 10);
        program("bin/x64/Real.exe", 100);
        program("bin/x64/CrashReportClient.exe", 800);
        program("_CommonRedist/vc.exe", 999);
        assert_eq!(found(), "Real.exe");
        program("bin/SomeGame.exe", 5);
        assert_eq!(found(), "SomeGame.exe");
    }

    #[test]
    fn renpy_games_with_archives_only_are_renpy() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for folder in ["renpy", "game", "lib/py3-linux-x86_64"] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        for file in [
            "game/archive.rpa",
            "Name.exe",
            "Name.py",
            "Name.sh",
            "other.sh",
        ] {
            fs::write(root.join(file), "").unwrap();
        }
        let game = detect(root).unwrap();
        assert_eq!(game.engine, EngineKind::RenPy);
        assert_eq!(renpy_script(root), Some(root.join("Name.sh")));
        // Linux takes the native script, Windows the program.
        let expected = if cfg!(target_os = "linux") {
            "Name.sh"
        } else {
            "Name.exe"
        };
        assert_eq!(game.executable.unwrap().file_name().unwrap(), expected);
        fs::remove_dir(root.join("lib/py3-linux-x86_64")).unwrap();
        assert_eq!(renpy_script(root), None);
    }

    #[test]
    fn rgss_games_named_after_their_program_are_rpg_maker() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let files = [
            ("My - Game.exe", "MZ"),
            (
                "My - Game.ini",
                "[Game]\r\nLibrary=RGSS104E.dll\r\nScripts=Data\\Scripts.rxdata\r\n",
            ),
            ("My - Game.rgssad", ""),
            ("Other.exe", "MZ"),
            ("Other.ini", "[Game]\r\n"),
        ];
        for (name, contents) in files {
            fs::write(root.join(name), contents).unwrap();
        }
        let game = detect(root).unwrap();
        assert_eq!(game.engine, EngineKind::RpgMaker(Engine::XP));
        assert!(matches!(game.scripts, Scripts::Packed(_)));
        assert_eq!(
            game.executable.unwrap().file_name().unwrap(),
            "My - Game.exe"
        );
        assert_eq!(packed_scripts(root, Engine::XP), "Data/Scripts.rxdata");
    }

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

    fn program(machine: u16) -> Vec<u8> {
        let mut bytes = b"MZ".to_vec();
        bytes.resize(0x3c, 0);
        bytes.extend(0x40u32.to_le_bytes());
        bytes.extend(b"PE\0\0");
        bytes.extend(machine.to_le_bytes());
        bytes.extend([0; 32]);
        bytes
    }

    #[test]
    fn risen_keeps_its_program_in_bin() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        for name in [
            "bin/Engine.dll",
            "bin/Game.dll",
            "data/ini/ConfigDefault.xml",
        ] {
            let path = root.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "").unwrap();
        }
        let exe = root.join("bin/Risen.exe");
        fs::write(&exe, program(0x8664)).unwrap();
        for path in [&root, &exe] {
            let game = detect(path).unwrap();
            assert_eq!(game.engine, EngineKind::Genome { bridge: true });
            assert_eq!((&game.root, game.executable.as_ref()), (&root, Some(&exe)));
        }

        // A 32-bit one must also describe its classes in the known way.
        let mut old = program(0x14c);
        fs::write(&exe, &old).unwrap();
        let bridge = |exe| detect(exe).unwrap().engine;
        assert_eq!(bridge(&exe), EngineKind::Genome { bridge: false });
        old.extend(b".?AVbCRuntimeProperty@@\0");
        fs::write(&exe, &old).unwrap();
        assert_eq!(bridge(&exe), EngineKind::Genome { bridge: true });
        assert_eq!(windows_bits(&exe), Some(32));
    }

    #[test]
    fn genome_chooses_the_game_and_preserves_dx11() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        for root in [base.clone(), base.join("ELEX2DX11"), base.join("ELEX")] {
            let exe = root.join(if root.ends_with("ELEX") {
                "System/ELEX.exe"
            } else {
                "System/ELEX2.exe"
            });
            fs::create_dir_all(exe.parent().unwrap()).unwrap();
            // The engine is the same, but this program does not describe
            // its classes in the way the bridge knows.
            let machine = if root.ends_with("ELEX") {
                0x14cu16
            } else {
                0x8664
            };
            fs::write(&exe, program(machine)).unwrap();
            assert!(!matches!(
                detect(&exe).unwrap().engine,
                EngineKind::Genome { .. }
            ));
            for name in [
                "System/curl.exe",
                "Data/ini/configdefault.xml",
                "Data/ini/Mount_Packed.xml",
                "Data/Packed/c_0_na.pak",
            ] {
                let path = root.join(name);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, "").unwrap();
            }
            for path in [&root, &exe, exe.parent().unwrap()] {
                let g = detect(path).unwrap();
                let bridge = exe.ends_with("ELEX2.exe");
                assert_eq!(g.engine, EngineKind::Genome { bridge });
                assert_eq!(g.root, root);
                assert_eq!(g.executable.as_ref(), Some(&exe));
                assert_eq!(g.engine.memory_only(), !bridge);
                assert_eq!(g.scripts == Scripts::Genome, bridge);
            }
        }
        assert_eq!(
            detect(&base).unwrap().executable,
            Some(base.join("System/ELEX2.exe"))
        );
    }

    #[test]
    fn unreal_engine_3_is_its_own_engine() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp
            .path()
            .canonicalize()
            .unwrap()
            .join("Alice: a game".replace(':', " -"));
        let exe = root.join("binaries/WIN32/TitleReturns.exe");
        for file in [
            "Engine/Config/BaseEngine.ini",
            "binaries/WIN32/TitleReturns.exe",
            "binaries/WIN32/Core/activation.exe",
            "binaries/WIN32/TitleLauncher.exe",
            "TitleGame/cookedpc/Core.u",
            "Redistributable/vcredist_x86.exe",
        ] {
            let path = root.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "MZ").unwrap();
        }
        for path in [&root, &exe] {
            let game = detect(path).unwrap();
            assert_eq!(game.engine, EngineKind::Unreal3);
            assert_eq!(game.engine.label(), "Unreal Engine 3");
            assert_eq!(game.scripts, Scripts::Memory);
            assert_eq!(game.root, root);
            assert_eq!(game.executable.as_ref(), Some(&exe));
        }
        // Two programs which could be the game: listed, but the user chooses.
        fs::write(root.join("binaries/WIN32/Other.exe"), "MZ").unwrap();
        let game = detect(&root).unwrap();
        assert_eq!((game.engine, game.executable), (EngineKind::Unreal3, None));
        // Without cooked packages it is not taken for an Unreal game.
        fs::remove_dir_all(root.join("TitleGame")).unwrap();
        assert!(detect(&root).is_err());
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
