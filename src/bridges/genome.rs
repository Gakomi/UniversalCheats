//! Games of the Genome Engine: Risen 1 to 3, ELEX and ELEX II. Our library
//! takes the place of version.dll, which the game loads from its own folder first.
use super::{Bridge, LaunchOptions, Session, mailbox, provision, session, unreal};
use crate::{
    detector::{Game, windows_bits},
    state::SharedState,
};
use provision::Asset;
use std::{io, path::Path};

/// For 64 and 32 bits. Empty if the app was built without it.
const LIBRARIES: [&[u8]; 2] = [
    include_bytes!(concat!(env!("OUT_DIR"), "/genome64.dll")),
    include_bytes!(concat!(env!("OUT_DIR"), "/genome32.dll")),
];
const NAME: &str = "version.dll";
/// Beside the library, which looks for its session there.
const FOLDER: &str = "UniversalCheatsGenome/ipc";

pub(super) struct Genome;

impl Bridge for Genome {
    fn connect(
        &self,
        game: &Game,
        state: SharedState,
        options: &LaunchOptions,
    ) -> io::Result<Session> {
        #[cfg(target_os = "linux")]
        if options.steam_id.is_some() {
            return Err(io::Error::other(
                "Use direct launch or Steam --wrap for this game.",
            ));
        }
        super::launcher::require_steam(game, options)?;
        // Its Steam version closes at once when anything else starts it.
        #[cfg(target_os = "linux")]
        if options.wrapped.is_empty()
            && game.executable.as_deref().and_then(windows_bits) == Some(32)
            && crate::steam::installed(&game.root).is_some()
        {
            return Err(io::Error::other(
                "Steam itself must start this game. Choose Copy Steam launch option, paste it into the game's Properties → Launch Options in Steam and press Play there.",
            ));
        }
        session::launch_and_connect(game, state, options, session::Mode::Genome)
    }
}

pub(super) fn install(game: &Game, token: &str) -> io::Result<unreal::Installation> {
    provision::recover(game)?;
    // Risen 2 is the only one that is still a 32-bit program.
    let wide = game.executable.as_deref().and_then(windows_bits) != Some(32);
    let library = LIBRARIES[usize::from(!wide)];
    if library.is_empty() {
        return Err(io::Error::other(
            "This build of UniversalCheats has no Genome bridge. Build bridges_src/genome first.",
        ));
    }
    deploy(game, library, token)
}

fn deploy(game: &Game, library: &[u8], token: &str) -> io::Result<unreal::Installation> {
    let folder = game
        .executable
        .as_deref()
        .and_then(Path::parent)
        .ok_or_else(|| io::Error::other("Choose the game executable."))?;
    let base = unreal::relative(game, folder)?;
    let files = provision::Installation::install(
        game,
        vec![Asset {
            path: format!("{base}/{NAME}"),
            bytes: library.to_vec(),
        }],
        &[format!("{base}/{FOLDER}")],
        true,
    )?;
    let ipc = folder.join(FOLDER);
    mailbox::open(&ipc, token)?;
    Ok(unreal::Installation { files, ipc })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn files_come_and_go() {
        let temp = tempfile::tempdir().unwrap();
        // Only the parts of a program that say it is for 64 bits.
        let mut program = b"MZ".to_vec();
        program.resize(0x3c, 0);
        program.extend(*b"\x40\0\0\0PE\0\0\x64\x86\0\0\0\0\0\0");
        fs::create_dir_all(temp.path().join("system")).unwrap();
        fs::write(temp.path().join("system/ELEX2.exe"), program).unwrap();
        for name in [
            "data/ini/ConfigDefault.xml",
            "data/ini/mount_packed.xml",
            "data/packed/c_0_na.pak",
        ] {
            let path = temp.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "").unwrap();
        }
        let game = crate::detector::detect(temp.path()).unwrap();
        let system = game.root.join("system");
        let mut files = deploy(&game, b"MZ", "/token").unwrap();
        assert!(provision::pending(&game));
        assert_eq!(fs::read(system.join(NAME)).unwrap(), b"MZ");
        assert_eq!(fs::read(files.ipc.join("session")).unwrap(), b"/token");
        fs::write(files.ipc.join("game.msg"), "").unwrap();
        files.restore().unwrap();
        assert!(!provision::pending(&game));
        assert_eq!(fs::read_dir(&system).unwrap().count(), 1);

        // Another mod may use the same way in.
        fs::write(system.join(NAME), "mod").unwrap();
        assert!(deploy(&game, b"MZ", "/token").is_err());
        assert_eq!(fs::read(system.join(NAME)).unwrap(), b"mod");
        assert_eq!(fs::read_dir(&system).unwrap().count(), 2);
    }

    /// `UC_GENOME_EXE` is the program of a copy, `UC_GENOME_PROTON` the script
    /// that starts it, with everything else in the environment. Load a save in
    /// it, wait for the result, then close the game.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "needs a copy of the game and someone to load a save"]
    fn live_values_change_and_return() {
        use crate::bridges::Edit;
        use std::{
            env::var_os,
            thread::sleep,
            time::{Duration, Instant},
        };
        /// Something to spend, of which each game has one.
        const POINTS: [&str; 5] = [
            "gCSkillsPlayer_PS.AttributePoints",
            "gCSkillsPlayer_PS.LearnPoints",
            "gCSkillsPlayer_PS.Glory",
            "gCSkillsPlayer_PS.XP",
            "gCSkills_PS.LP",
        ];
        let exe = var_os("UC_GENOME_EXE").unwrap();
        let game = crate::detector::detect(Path::new(&exe)).unwrap();
        let state = SharedState::default();
        let options = LaunchOptions {
            // Risen closes when it starts in another folder than its own.
            wrapped: vec![
                "env".into(),
                "-C".into(),
                Path::new(&exe).parent().unwrap().into(),
                var_os("UC_GENOME_PROTON").unwrap(),
                "run".into(),
                exe,
            ],
            ..Default::default()
        };
        let mut session =
            crate::bridges::launch_and_connect(&game, state.clone(), &options).unwrap();
        let edit = |action: &str, id: &str, value: &str| Edit::Unity {
            action: action.into(),
            id: id.into(),
            kind: "Int".into(),
            value: value.into(),
        };
        let value = |group: &str, id: &str| {
            let state = state.lock().unwrap();
            let mut rows = state.unity.rows.iter();
            let row = rows.find(|r| r.group == group && r.id == id)?;
            Some(row.value.clone())
        };
        let until = |what: &str, seconds: u64, done: &dyn Fn() -> bool| {
            let start = Instant::now();
            let mut last = String::new();
            while !done() {
                let text = state.lock().unwrap().unity.message.clone();
                if text != last {
                    println!("  says: {text}");
                    last.clone_from(&text);
                }
                assert!(
                    what == "game closed" || !session.finished(),
                    "{what}: closed"
                );
                assert!(start.elapsed().as_secs() < seconds, "{what}: {text}");
                sleep(Duration::from_millis(50));
            }
            println!("{what}: {:.1} s", start.elapsed().as_secs_f32());
        };
        until("connected", 120, &|| session.live());
        let listed = |group: &str| {
            let state = state.lock().unwrap();
            let rows = state.unity.rows.iter().filter(|r| r.group == group);
            rows.map(|r| format!("{}={}", r.id, r.value))
                .collect::<Vec<_>>()
        };
        until("save loaded", 1500, &|| !listed("global").is_empty());
        sleep(Duration::from_secs(2));
        println!("character: {}", listed("global").join(" "));
        session.send(edit("view", "field", "")).unwrap();
        until("all listed", 10, &|| !listed("field").is_empty());
        println!("all: {}", listed("field").join(" "));
        session.send(edit("view", "global", "")).unwrap();
        until("character again", 10, &|| !listed("global").is_empty());
        let points = POINTS
            .into_iter()
            .find(|id| value("global", id).is_some())
            .unwrap();
        let before = value("global", points).unwrap();
        let number: i32 = before.parse().unwrap();
        println!("editing {points}, now {before}");
        let is = |goal: i32| move |now: Option<String>| now == Some(goal.to_string());

        session
            .send(edit("global", points, &(number + 1).to_string()))
            .unwrap();
        until("edited", 10, &|| is(number + 1)(value("global", points)));

        let lock = edit("path", points, &(number + 2).to_string());
        let key = lock.key();
        state.lock().unwrap().held.locks.insert(key.clone(), lock);
        until("locked", 10, &|| is(number + 2)(value("global", points)));
        session.send(edit("global", points, &before)).unwrap();
        sleep(Duration::from_secs(2));
        assert!(
            is(number + 2)(value("global", points)),
            "the lock did not hold"
        );
        state.lock().unwrap().held.locks.remove(&key);
        sleep(Duration::from_secs(2));

        session.send(edit("global", points, &before)).unwrap();
        until("restored", 10, &|| is(number)(value("global", points)));
        sleep(Duration::from_secs(2));
        assert!(
            is(number)(value("global", points)),
            "the lock was not released"
        );

        session.send(edit("view", "match", "")).unwrap();
        session.send(edit("find", "", &before)).unwrap();
        until("found by value", 10, &|| value("match", points).is_some());
        println!("matches: {}", state.lock().unwrap().unity.matches);

        println!("Done. Close the game now.");
        until("game closed", 7200, &|| session.finished());
        println!("{:?}", session.disconnect());
        let left = game.root.join("system");
        let start = Instant::now();
        while provision::pending(&game) {
            assert!(start.elapsed().as_secs() < 30, "the files are still there");
            sleep(Duration::from_millis(50));
        }
        assert!(!left.join(NAME).exists() && !left.join("UniversalCheatsGenome").exists());
    }
}
