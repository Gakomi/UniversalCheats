use super::{
    Bridge, LaunchOptions, Session, mailbox,
    provision::{self, Asset, Runtime},
    session,
};
use crate::{detector::Game, state::SharedState};
use std::{
    io,
    path::{Path, PathBuf},
};

const SCRIPT: &[u8] = include_bytes!("../../bridges_src/unreal/Scripts/main.lua");
const ENABLED: &[u8] = include_bytes!("../../bridges_src/unreal/enabled.txt");
const NAME: &str = "UniversalCheatsUEBridge";
/// The proxies UE4SS releases have used, newest first.
#[cfg(target_os = "linux")]
const PROXIES: [&str; 2] = ["dwmapi", "xinput1_3"];

pub(super) struct Unreal;

impl Bridge for Unreal {
    fn connect(
        &self,
        game: &Game,
        state: SharedState,
        options: &LaunchOptions,
    ) -> io::Result<Session> {
        #[cfg(not(target_os = "android"))]
        if options.steam_id.is_some() {
            return Err(io::Error::other(
                "Use direct launch or Steam --wrap for Unreal.",
            ));
        }
        plan(game)?;
        #[cfg(not(target_os = "android"))]
        super::launcher::require_steam(game, options)?;
        session::launch_and_connect(game, state, options, session::Mode::Unreal)
    }
}

/// Keep only what our mod needs. Every other hook runs game code through
/// UE4SS, which costs time and is one more thing that can break a game.
const SETTINGS: &[(&str, &str)] = &[
    ("EnableHotReloadSystem", "0"),
    ("EnableAutoReloadingLuaMods", "0"),
    ("bUseUObjectArrayCache", "false"),
    ("LoadAllAssetsBeforeDumpingObjects", "0"),
    ("LoadAllAssetsBeforeGeneratingCXXHeaders", "0"),
    ("ConsoleEnabled", "0"),
    ("GuiConsoleEnabled", "0"),
    ("GuiConsoleVisible", "0"),
    ("HookProcessInternal", "0"),
    ("HookProcessLocalScriptFunction", "0"),
    ("HookInitGameState", "0"),
    ("HookLoadMap", "1"),
    ("HookCallFunctionByNameWithArguments", "0"),
    ("HookBeginPlay", "0"),
    ("HookEndPlay", "0"),
    ("HookLocalPlayerExec", "0"),
    ("HookAActorTick", "0"),
    ("HookEngineTick", "1"),
    ("HookGameViewportClientTick", "0"),
    ("HookUObjectProcessEvent", "0"),
    ("HookProcessConsoleExec", "0"),
    ("HookUStructLink", "0"),
];

fn configure(ini: &[u8]) -> Vec<u8> {
    let text = String::from_utf8_lossy(ini);
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        let key = line.split('=').next().unwrap_or_default().trim();
        match SETTINGS.iter().find(|(name, _)| *name == key) {
            Some((name, value)) => out.push_str(&format!("{name} = {value}")),
            None => out.push_str(line),
        }
        out.push('\n');
    }
    out.into_bytes()
}

/// Folder of the shipping executable, where UE4SS is loaded from.
fn binaries(game: &Game) -> io::Result<&Path> {
    let exe = game
        .executable
        .as_ref()
        .filter(|p| {
            p.is_file()
                && p.to_string_lossy()
                    .to_ascii_lowercase()
                    .ends_with("-win64-shipping.exe")
        })
        .ok_or_else(|| io::Error::other("Select the game's *-Win64-Shipping.exe."))?;
    if exe.canonicalize()? != *exe || !exe.starts_with(&game.root) {
        return Err(io::Error::other(
            "Expected a shipping executable inside the game.",
        ));
    }
    Ok(exe.parent().unwrap())
}

/// A path relative to the game root, as used in the manifest.
pub(super) fn relative(game: &Game, path: &Path) -> io::Result<String> {
    path.strip_prefix(&game.root)
        .ok()
        .and_then(Path::to_str)
        .map(|s| s.replace('\\', "/"))
        .ok_or_else(|| io::Error::other("Expected a UTF-8 path inside the game."))
}

/// The game's own UE4SS folder, if it has one.
fn existing(game: &Game) -> io::Result<Option<PathBuf>> {
    let bin = binaries(game)?;
    for base in [bin.join("ue4ss"), bin.join("UE4SS"), bin.to_owned()] {
        let library = base.join("UE4SS.dll");
        if !library.is_file() || provision::owns(game, &relative(game, &library)?) {
            continue;
        }
        let mods = base.join("Mods");
        if base.is_symlink()
            || mods.is_symlink()
            || !mods.is_dir()
            || !mods.canonicalize()?.starts_with(&game.root)
        {
            return Err(io::Error::other(
                "Expected UE4SS and its Mods folder inside the selected game.",
            ));
        }
        return Ok(Some(base));
    }
    Ok(None)
}

/// The runtime to install for this game, or `None` to use its own UE4SS.
pub fn plan(game: &Game) -> io::Result<Option<&'static Runtime>> {
    if cfg!(target_os = "android") {
        return Err(io::Error::other("Unreal requires desktop UE4SS."));
    }
    match existing(game)? {
        Some(_) => Ok(None),
        None => Runtime::for_game(game).map(Some),
    }
}

pub(super) struct Installation {
    pub(super) files: provision::Installation,
    pub ipc: PathBuf,
}

impl Installation {
    pub(super) fn restore(&mut self) -> io::Result<()> {
        // Ends the mod's session at once, even if the game keeps running.
        mailbox::clear(&self.ipc);
        self.files.restore()
    }
}

pub(super) fn install(game: &Game, token: &str) -> io::Result<Installation> {
    provision::recover(game)?;
    let archive = plan(game)?.map(Runtime::archive).transpose()?;
    deploy(game, archive.as_deref(), token)
}

fn deploy(game: &Game, archive: Option<&[u8]>, token: &str) -> io::Result<Installation> {
    let bin = binaries(game)?;
    let mut prefix = relative(game, bin)?;
    if !prefix.is_empty() {
        prefix.push('/');
    }
    let (base, mut assets) = match archive {
        // Leave out the bundled mods: they add consoles and hotkeys.
        Some(bytes) => (
            bin.join("ue4ss"),
            provision::unpack(bytes, &prefix, |name| {
                !name.starts_with("ue4ss/Mods/")
                    || name.starts_with("ue4ss/Mods/shared/")
                    || name == "ue4ss/Mods/mods.txt"
            })?,
        ),
        None => (
            existing(game)?.ok_or_else(|| io::Error::other("UE4SS disappeared."))?,
            Vec::new(),
        ),
    };
    for asset in &mut assets {
        if asset.path.ends_with("/Mods/mods.txt") {
            asset.bytes = b"; Temporary UE4SS installed by UniversalCheats\n".to_vec();
        } else if asset.path.ends_with("/UE4SS-settings.ini") {
            asset.bytes = configure(&asset.bytes);
        }
    }
    let folder = base.join("Mods").join(NAME);
    let target = relative(game, &folder)?;
    for (name, bytes) in [("Scripts/main.lua", SCRIPT), ("enabled.txt", ENABLED)] {
        assets.push(Asset {
            path: format!("{target}/{name}"),
            bytes: bytes.to_vec(),
        });
    }
    let files = provision::Installation::install(
        game,
        assets,
        &[format!("{target}/ipc")],
        archive.is_some(),
    )?;
    let ipc = folder.join("ipc");
    mailbox::open(&ipc, token)?;
    Ok(Installation { files, ipc })
}

/// Make Wine load the UE4SS proxy beside the game instead of its own DLL.
#[cfg(target_os = "linux")]
pub(super) fn prepare(
    game: &Game,
    mut command: std::process::Command,
) -> io::Result<std::process::Command> {
    let bin = binaries(game)?;
    for proxy in PROXIES {
        if bin.join(format!("{proxy}.dll")).is_file() {
            super::launcher::override_dll(&mut command, proxy);
        }
    }
    Ok(command)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Write};

    #[test]
    fn settings_are_conservative() {
        let ini = b"; HookBeginPlay = 1\r\n[Hooks]\r\nHookBeginPlay  = 1\r\nHookEngineTick = 1\r\nOther = 5\r\n";
        assert_eq!(
            String::from_utf8(configure(ini)).unwrap(),
            "; HookBeginPlay = 1\n[Hooks]\nHookBeginPlay = 0\nHookEngineTick = 1\nOther = 5\n"
        );
    }

    #[test]
    fn existing_and_temporary_ue4ss() {
        let temp = tempfile::tempdir().unwrap();
        let bin = temp.path().join("Example/Binaries/Win64");
        fs::create_dir_all(temp.path().join("Engine/Binaries")).unwrap();
        fs::create_dir_all(&bin).unwrap();
        fs::write(bin.join("Example-Win64-Shipping.exe"), "").unwrap();
        let game = crate::detector::detect(temp.path()).unwrap();
        assert!(plan(&game).unwrap().is_some());

        let mut zip = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
        for file in [
            "dwmapi.dll",
            "ue4ss/UE4SS.dll",
            "ue4ss/Mods/mods.txt",
            "ue4ss/Mods/Keybinds/Scripts/main.lua",
        ] {
            zip.start_file(file, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(b"Keybinds : 1").unwrap();
        }
        let zip = zip.finish().unwrap().into_inner();
        let mut files = deploy(&game, Some(&zip), "/token").unwrap();
        assert!(bin.join("dwmapi.dll").is_file() && !bin.join("ue4ss/Mods/Keybinds").exists());
        assert_eq!(fs::read(files.ipc.join("session")).unwrap(), b"/token");
        // A leftover copy is replaced on the next launch, not adopted.
        assert!(plan(&game).unwrap().is_some());
        fs::write(bin.join("ue4ss/UE4SS.log"), "").unwrap();
        fs::write(bin.join("ue4ss/UE4SS-settings.ini"), "").unwrap();
        fs::write(files.ipc.join("game.msg"), "").unwrap();
        fs::remove_file(bin.join("ue4ss/UE4SS-settings.ini")).unwrap();
        files.restore().unwrap();
        assert_eq!(fs::read_dir(&bin).unwrap().count(), 1);

        fs::create_dir_all(bin.join("ue4ss/Mods")).unwrap();
        fs::write(bin.join("ue4ss/UE4SS.dll"), "original").unwrap();
        assert!(plan(&game).unwrap().is_none());
        let mut files = deploy(&game, None, "/token").unwrap();
        let script = bin.join("ue4ss/Mods").join(NAME).join("Scripts/main.lua");
        fs::write(&script, "changed").unwrap();
        assert!(files.restore().is_err());
        assert_eq!(fs::read(&script).unwrap(), b"changed");
        assert_eq!(fs::read(bin.join("ue4ss/UE4SS.dll")).unwrap(), b"original");
    }
}
