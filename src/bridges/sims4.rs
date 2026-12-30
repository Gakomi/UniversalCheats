//! The Sims 4 loads our script as one of its own script mods, from the folder
//! with the player's settings and saves.
use super::{Bridge, LaunchOptions, Session, mailbox, provision, session, unreal};
use crate::{
    detector::{EngineKind, Game},
    state::SharedState,
};
use provision::Asset;
use std::{
    borrow::Cow,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

const SCRIPT: &str = include_str!("../../bridges_src/sims4/universalcheats_bridge.py");
const MODULE: &str = "universalcheats_bridge";
const MOD: &str = "Mods/UniversalCheats.ts4script";
/// The script looks for its session there.
const FOLDER: &str = "UniversalCheats/ipc";

pub(super) struct Sims4;

impl Bridge for Sims4 {
    fn connect(
        &self,
        game: &Game,
        state: SharedState,
        options: &LaunchOptions,
    ) -> io::Result<Session> {
        super::launcher::require_steam(game, options)?;
        if provision::running(game) {
            return Err(io::Error::other(
                "The Sims 4 is already running. It only loads scripts when it starts, so close it first.",
            ));
        }
        let mut options = options.clone();
        // Its program starts the EA app, which needs Steam to know the player.
        if options.wrapped.is_empty() && options.epic.is_none() {
            options.steam_id = crate::steam::installed(&game.root).map(|(id, _)| id);
        }
        session::launch_and_connect(game, state, &options, session::Mode::Sims4)
    }
}

/// The same game, with the folder that takes the files of this session.
/// Unchanged if there is none, or for another engine.
pub(super) fn located(game: &Game) -> Cow<'_, Game> {
    if game.engine != EngineKind::Sims4 {
        return Cow::Borrowed(game);
    }
    user_folder(game).map_or(Cow::Borrowed(game), |root| {
        Cow::Owned(Game {
            root,
            ..game.clone()
        })
    })
}

/// Its name depends on the language of the game.
fn user_folder(game: &Game) -> Option<PathBuf> {
    let folders = documents(game)
        .into_iter()
        .filter_map(|path| fs::read_dir(path.join("Electronic Arts")).ok())
        .flat_map(|entries| entries.flatten())
        .map(|entry| entry.path())
        .filter(|path| path.join("GameVersion.txt").is_file());
    // Another language leaves an older one behind.
    let folder = folders.max_by_key(|path| {
        let settings = path.join("Options.ini").metadata();
        settings.and_then(|m| m.modified()).ok()
    })?;
    folder.canonicalize().ok()
}

#[cfg(not(target_os = "linux"))]
fn documents(_: &Game) -> Vec<PathBuf> {
    #[cfg(windows)]
    return dirs::document_dir().into_iter().collect();
    #[cfg(not(windows))]
    Vec::new()
}

/// In the Wine prefix of the game.
#[cfg(target_os = "linux")]
fn documents(game: &Game) -> Vec<PathBuf> {
    let variable = |name| std::env::var_os(name).map(PathBuf::from);
    let prefix = match crate::steam::installed(&game.root) {
        Some((id, apps)) => Some(apps.join(format!("compatdata/{id}/pfx"))),
        None => variable("STEAM_COMPAT_DATA_PATH")
            .map(|path| path.join("pfx"))
            .or_else(|| variable("WINEPREFIX"))
            .or_else(|| dirs::home_dir().map(|home| home.join(".wine"))),
    };
    let users = prefix.and_then(|path| fs::read_dir(path.join("drive_c/users")).ok());
    users
        .into_iter()
        .flatten()
        .flatten()
        .map(|user| user.path().join("Documents"))
        .collect()
}

/// Why the game would not load the script.
fn blocked(options: &str) -> Option<&'static str> {
    let value = |name: &str| {
        let mut lines = options.lines().filter_map(|line| line.split_once('='));
        lines
            .find(|(key, _)| key.trim().eq_ignore_ascii_case(name))
            .map(|(_, value)| value.trim().to_owned())
    };
    (value("modsdisabled").as_deref() == Some("1")
        || value("scriptmodsenabled").as_deref() != Some("1"))
    .then_some("The game does not load script mods yet. In its Game Options → Other, turn on Enable Custom Content and Mods and Script Mods Allowed, apply, and close the game. An update of the game turns them off again.")
}

/// The game only looks for compiled modules in the archive. Python cannot use
/// this empty one and takes the source beside it, whatever its version is.
fn archive() -> io::Result<Vec<u8>> {
    let mut zip = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    for (end, bytes) in [("pyc", [0; 16].as_slice()), ("py", SCRIPT.as_bytes())] {
        zip.start_file(format!("{MODULE}.{end}"), options)?;
        zip.write_all(bytes)?;
    }
    Ok(zip.finish()?.into_inner())
}

pub(super) fn install(game: &Game, token: &str) -> io::Result<unreal::Installation> {
    let Cow::Owned(game) = located(game) else {
        return Err(io::Error::other(
            "The folder with the game's settings was not found. Start the game once without UniversalCheats, then close it.",
        ));
    };
    provision::recover(&game)?;
    deploy(&game, token)
}

/// `game` is one from `located`.
fn deploy(game: &Game, token: &str) -> io::Result<unreal::Installation> {
    let options = fs::read(game.root.join("Options.ini")).unwrap_or_default();
    if let Some(reason) = blocked(&String::from_utf8_lossy(&options)) {
        return Err(io::Error::other(reason));
    }
    let files = provision::Installation::install(
        game,
        vec![Asset {
            path: MOD.into(),
            bytes: archive()?,
        }],
        &[FOLDER.into()],
        true,
    )?;
    let ipc = game.root.join(Path::new(FOLDER));
    mailbox::open(&ipc, token)?;
    Ok(unreal::Installation { files, ipc })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENABLED: &str = "[options]\r\nscriptmodsenabled = 1\r\nmodsdisabled = 0\r\n";

    #[cfg(target_os = "linux")]
    #[test]
    fn the_script_works_with_a_stand_in_for_the_game() {
        let output = std::process::Command::new("python3")
            .args(["-B", "bridges_src/sims4/test_bridge.py"])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .expect("python3 is needed for this test");
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{errors}");
    }

    #[test]
    fn script_mods_must_be_on() {
        assert_eq!(blocked(ENABLED), None);
        for (from, to) in [
            ("scriptmodsenabled = 1", "scriptmodsenabled = 0"),
            ("modsdisabled = 0", "modsdisabled = 1"),
            ("scriptmodsenabled = 1", ""),
        ] {
            assert!(blocked(&ENABLED.replace(from, to)).is_some(), "{to}");
        }
    }

    /// A Steam library with the game and its Proton prefix.
    #[cfg(target_os = "linux")]
    #[test]
    fn files_come_and_go() {
        let temp = tempfile::tempdir().unwrap();
        let apps = temp.path().canonicalize().unwrap().join("steamapps");
        let root = apps.join("common/The Sims 4");
        fs::create_dir_all(root.join("Game/Bin")).unwrap();
        fs::create_dir_all(root.join("Data/Simulation/Gameplay")).unwrap();
        fs::write(root.join("Game/Bin/TS4_x64.exe"), "MZ").unwrap();
        fs::write(
            apps.join("appmanifest_1222670.acf"),
            r#""AppState" { "appid" "1222670" "name" "The Sims 4" "installdir" "The Sims 4" }"#,
        )
        .unwrap();
        let game = crate::detector::detect(&root).unwrap();
        assert_eq!(game.engine, EngineKind::Sims4);
        assert!(install(&game, "/token").is_err());

        let arts =
            apps.join("compatdata/1222670/pfx/drive_c/users/steamuser/Documents/Electronic Arts");
        let user = arts.join("Die Sims 4");
        fs::create_dir_all(user.join("Mods")).unwrap();
        fs::create_dir_all(arts.join("The Sims 3")).unwrap();
        fs::write(user.join("GameVersion.txt"), "1").unwrap();
        fs::write(user.join("Options.ini"), "").unwrap();
        fs::write(user.join("Mods/mine.ts4script"), "mine").unwrap();
        assert!(install(&game, "/token").is_err());
        assert!(!super::super::has_backup(&game));

        fs::write(user.join("Options.ini"), ENABLED).unwrap();
        let mut files = install(&game, "/token").unwrap();
        assert!(super::super::has_backup(&game));
        assert_eq!(files.ipc, user.join(FOLDER));
        assert_eq!(fs::read(files.ipc.join("session")).unwrap(), b"/token");
        let names = zip::ZipArchive::new(fs::File::open(user.join(MOD)).unwrap()).unwrap();
        assert_eq!(names.len(), 2);
        files.restore().unwrap();
        assert!(!super::super::has_backup(&game) && !user.join("UniversalCheats").exists());
        let mods = fs::read_dir(user.join("Mods")).unwrap().flatten();
        let mods: Vec<_> = mods.map(|entry| entry.file_name()).collect();
        assert_eq!(mods, ["mine.ts4script"]);

        // After a crash of the trainer.
        std::mem::forget(install(&game, "/token").unwrap());
        provision::recover(&located(&game)).unwrap();
        assert!(!user.join(MOD).exists() && !user.join("UniversalCheats").exists());
    }

    /// `UC_SIMS4` is the folder of the game. Back up the saves, load a household
    /// made for this test, wait for the result, then close the game.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "starts the real game and needs someone to load a household"]
    fn live_values_change_and_return() {
        use crate::bridges::Edit;
        use std::{
            thread::sleep,
            time::{Duration, Instant},
        };
        const MONEY: &str = "Household.Simoleons";
        let folder = std::env::var_os("UC_SIMS4").unwrap();
        let game = crate::detector::detect(Path::new(&folder)).unwrap();
        let state = SharedState::default();
        let mut session =
            crate::bridges::launch_and_connect(&game, state.clone(), &LaunchOptions::default())
                .unwrap();
        let edit = |action: &str, id: &str, value: &str| Edit::Unity {
            action: action.into(),
            id: id.into(),
            kind: "Int".into(),
            value: value.into(),
        };
        let listed = |group: &str| -> Vec<(String, String)> {
            let state = state.lock().unwrap();
            let rows = state.unity.rows.iter().filter(|r| r.group == group);
            rows.map(|r| (r.id.clone(), r.value.clone())).collect()
        };
        let value = |group: &str, id: &str| {
            let mut rows = listed(group).into_iter();
            rows.find(|(name, _)| name == id).map(|(_, value)| value)
        };
        let until = |what: &str, seconds: u64, done: &dyn Fn() -> bool| {
            let start = Instant::now();
            while !done() {
                let text = state.lock().unwrap().unity.message.clone();
                let wait = start.elapsed().as_secs() < seconds;
                assert!(wait && !session.finished(), "{what}: {text}");
                sleep(Duration::from_millis(50));
            }
            println!("{what}: {:.1} s", start.elapsed().as_secs_f32());
        };
        until("household loaded", 1500, &|| {
            value("global", MONEY).is_some()
        });
        sleep(Duration::from_secs(2));
        println!("household: {:#?}", listed("global"));
        session.send(edit("view", "field", "")).unwrap();
        until("all listed", 10, &|| !listed("field").is_empty());
        println!("all: {:?}", listed("field"));
        session.send(edit("view", "global", "")).unwrap();
        until("household again", 10, &|| value("global", MONEY).is_some());

        // Every value of the first page goes to another one and back.
        for (id, before) in listed("global") {
            // A change of job has effects that do not go back.
            if id.contains(" Job ") {
                continue;
            }
            let number: f64 = before.parse().unwrap();
            let goal = if number > 5. {
                number - 3.
            } else {
                number + 2.
            };
            let near = |goal: f64| {
                let now = value("global", &id).and_then(|v| v.parse::<f64>().ok());
                now.is_some_and(|now| (now - goal).abs() < 1.)
            };
            session
                .send(edit("global", &id, &(goal.round()).to_string()))
                .unwrap();
            until(&format!("{id} {before} to {goal}"), 10, &|| {
                near(goal.round())
            });
            session.send(edit("global", &id, &before)).unwrap();
            until("  and back", 10, &|| near(number));
        }

        let before = value("global", MONEY).unwrap();
        let locked = (before.parse::<i64>().unwrap() + 7).to_string();
        let lock = edit("path", MONEY, &locked);
        let key = lock.key();
        state.lock().unwrap().held.locks.insert(key.clone(), lock);
        let is = |goal: &str| value("global", MONEY).as_deref() == Some(goal);
        until("locked", 10, &|| is(&locked));
        session.send(edit("global", MONEY, &before)).unwrap();
        sleep(Duration::from_secs(2));
        assert!(is(&locked), "the lock did not hold");
        state.lock().unwrap().held.locks.remove(&key);
        sleep(Duration::from_secs(2));
        session.send(edit("global", MONEY, &before)).unwrap();
        until("released", 10, &|| is(&before));

        session.send(edit("view", "match", "")).unwrap();
        session.send(edit("find", "", &before)).unwrap();
        until("found by value", 10, &|| value("match", MONEY).is_some());

        println!("Done. Close the game now.");
        let start = Instant::now();
        while !session.finished() {
            assert!(start.elapsed().as_secs() < 7200);
            sleep(Duration::from_millis(500));
        }
        println!("{:?}", session.disconnect());
        sleep(Duration::from_secs(3));
        let user = user_folder(&game).unwrap();
        assert!(!user.join(MOD).exists() && !user.join("UniversalCheats").exists());
    }
}
