use std::{
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Engine {
    XP,
    VX,
    VXAce,
    MV,
    MZ,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnityBackend {
    Mono,
    Il2Cpp,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineKind {
    RpgMaker(Engine),
    RenPy,
    Unity(UnityBackend),
    Unreal,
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
            Self::Unity(UnityBackend::Mono) => "Unity Mono",
            Self::Unity(UnityBackend::Il2Cpp) => "Unity IL2CPP",
            Self::Unity(UnityBackend::Unknown) => "Unity (unknown backend)",
            Self::Unreal => "Unreal 4/5",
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
fn resolve(root: &Path, relative: &str) -> PathBuf {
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
    None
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

fn marker(name: &str) -> bool {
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
                .ok_or("Missing game directory")?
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
        let engine = identify_other(&root).ok_or("No supported engine found.")?;
        let scripts = if engine == EngineKind::RenPy {
            Scripts::RenPy(resolve(&root, "game"))
        } else if matches!(
            engine,
            EngineKind::Unity(UnityBackend::Mono | UnityBackend::Il2Cpp)
        ) {
            Scripts::Unity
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
