use super::{Bridge, LaunchOptions, Session, session};
use crate::{
    detector::{Game, Scripts},
    state::SharedState,
};
use std::{
    fs,
    io::{self, Write},
    path::PathBuf,
};

pub(super) struct RenPy;

impl Bridge for RenPy {
    fn connect(
        &self,
        game: &Game,
        state: SharedState,
        options: &LaunchOptions,
    ) -> io::Result<Session> {
        session::launch_and_connect(game, state, options, session::Mode::RenPy)
    }
}

const SOURCE: &str = "00_universal_cheats_bridge.rpy";
const COMPILED: &str = "00_universal_cheats_bridge.rpyc";
const TEMPLATE: &str = include_str!("renpy.rpy");
/// Both run in a namespace of their own, so they travel as one line of text.
const VALUES: &str = include_str!("renpy/values.py");
const CHOICES: &str = include_str!("renpy/choices.py");

pub(super) fn script(token: &str, permanent: bool) -> String {
    let text = |code| format!("u{}", serde_json::to_string(code).expect("a text"));
    TEMPLATE
        .replace("__VALUES__", &text(VALUES))
        .replace("__CHOICES__", &text(CHOICES))
        .replace("__SESSION__", token)
        .replace("__PERMANENT__", if permanent { "True" } else { "False" })
}

// Keep originals outside game/ so the Ren'Py loader cannot execute the backups.
pub(super) struct Installation {
    directory: PathBuf,
    backup: PathBuf,
    original: Vec<&'static str>,
    source: String,
    installed: bool,
    active: bool,
}

impl Installation {
    pub(super) fn install(game: &Game, token: &str) -> io::Result<Self> {
        let Scripts::RenPy(dir) = &game.scripts else {
            return Err(io::Error::other("Missing Ren'Py game directory."));
        };
        if !dir.symlink_metadata()?.is_dir() || dir.canonicalize()?.parent() != Some(&game.root) {
            return Err(io::Error::other("Expected a local Ren'Py game directory."));
        }
        let backup = game.root.join(".universalcheats-renpy-backup");
        fs::create_dir(&backup).map_err(|e| {
            io::Error::other(format!(
                "Cannot reserve {}. Check for an interrupted session before continuing: {e}",
                backup.display()
            ))
        })?;
        let mut files = Self {
            directory: dir.clone(),
            backup,
            original: Vec::new(),
            source: script(token, false),
            installed: false,
            active: true,
        };
        for name in [SOURCE, COMPILED] {
            let path = dir.join(name);
            match path.symlink_metadata() {
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
                Ok(meta) if !meta.is_file() => {
                    return Err(io::Error::other("Unexpected Ren'Py bridge file type."));
                }
                Ok(_) => {}
            }
            fs::rename(path, files.backup.join(name))?;
            files.original.push(name);
        }
        let mut out = fs::File::create_new(dir.join(SOURCE))?;
        if let Err(e) = out.write_all(files.source.as_bytes()) {
            drop(out);
            fs::remove_file(dir.join(SOURCE))?;
            return Err(e);
        }
        files.installed = true;
        Ok(files)
    }

    pub(super) fn restore(&mut self) -> io::Result<()> {
        if !std::mem::take(&mut self.active) {
            return Ok(());
        }
        if self.installed {
            let source = self.directory.join(SOURCE);
            if source.try_exists()? && fs::read(&source)? != self.source.as_bytes() {
                return Err(io::Error::other(format!(
                    "Ren'Py bridge changed externally. Originals retained in {}",
                    self.backup.display()
                )));
            }
            for name in [COMPILED, SOURCE] {
                match fs::remove_file(self.directory.join(name)) {
                    Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                    _ => {}
                }
            }
        }
        for name in &self.original {
            let target = self.directory.join(name);
            if target.try_exists()? {
                return Err(io::Error::other(format!(
                    "Restore conflict at {}",
                    target.display()
                )));
            }
            fs::rename(self.backup.join(name), target)?;
        }
        fs::remove_dir(&self.backup)
    }
}

impl Drop for Installation {
    fn drop(&mut self) {
        if let Err(e) = self.restore() {
            eprintln!("Ren'Py cleanup incomplete: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detector::detect;

    #[cfg(target_os = "linux")]
    const FIXTURE: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/bridges/renpy/values_test.py"
    );

    #[cfg(target_os = "linux")]
    #[test]
    fn variables_are_found_and_changed_in_python() {
        let rules = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/scan_rules.txt");
        let output = std::process::Command::new("python3")
            .args(["-B", FIXTURE, rules])
            .output()
            .expect("python3 is needed for this test");
        let text = String::from_utf8_lossy(&output.stdout);
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{text}{errors}");
    }

    /// The commands of the trainer, and what it reads from the answers.
    #[cfg(target_os = "linux")]
    #[test]
    fn python_and_rust_understand_each_other() {
        use crate::{
            bridges::Edit,
            scan::{Mode, Request, Step},
            state::GameState,
            variables::{Ask, Leaf, Reach, Within},
        };
        use std::{
            io::{BufRead, BufReader},
            process::{Command, Stdio},
        };
        let mut python = Command::new("python3")
            .args(["-B", FIXTURE])
            .env("PYTHONIOENCODING", "utf-8")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("python3 is needed for this test");
        let mut to = python.stdin.take().unwrap();
        let mut from = BufReader::new(python.stdout.take().unwrap());
        let mut say = |command: String| -> (GameState, Vec<String>) {
            writeln!(to, "{command}").unwrap();
            let mut line = String::new();
            from.read_line(&mut line).unwrap();
            let mut answer: serde_json::Value = serde_json::from_str(&line).unwrap();
            let problems = serde_json::from_value(answer["problems"].take()).unwrap();
            let state = serde_json::from_value(answer["state"].take()).unwrap();
            (state, problems)
        };
        let view = |open: &[&str]| Ask::View {
            tab: "tree",
            open: open.iter().map(|path| (path.to_string(), 0)).collect(),
            from: 0,
            engine: false,
            hidden: false,
            choices: false,
        };
        let json = |ask: &Ask| serde_json::to_string(ask).unwrap();

        let (state, _) = say(json(&view(&["", "hero", "store.nothing"])));
        assert_eq!(state.store["day"], 1);
        assert!(state.unity.scan.is_some(), "it can search");
        let tree = state.tree.unwrap();
        assert!(tree.runtime.contains("Python") && !tree.trusted && !tree.full);
        let stores: Vec<_> = tree
            .stores
            .iter()
            .map(|place| place.path.as_str())
            .collect();
        assert_eq!(stores, ["", "store.gui", "persistent", "@screens"]);
        assert!(tree.open[0].hidden > 0 && tree.open[2].gone);
        let leaf = |path: &str| -> &Leaf {
            let mut rows = tree.open.iter().flat_map(|branch| &branch.rows);
            rows.find(|leaf| leaf.path == path).unwrap()
        };
        let hero = leaf("hero");
        assert_eq!(
            (&*hero.kind, &*hero.class, &*hero.text),
            ("object", "Thing", "夏")
        );
        assert_eq!(leaf("hero.hp").value, Some(72.5.into()));
        assert!(leaf("hero.friend").around && leaf("hero.friend").same.as_deref() == Some("hero"));
        // Pinned and locked values always come. Persistent data needs a permission.
        let paths = ["hero.hp", "persistent.best"].map(String::from).to_vec();
        let (state, _) = say(json(&Ask::Follow { paths }));
        assert_eq!(state.deep["hero.hp"], 72.5);
        assert!(state.tree.is_none(), "it has not changed");
        let edit = |key: &str, value: serde_json::Value| {
            let key = key.into();
            serde_json::to_string(&Edit::Store { key, value }).unwrap()
        };
        let (state, problems) = say(edit("persistent.best", 1.into()));
        assert!(state.deep["persistent.best"] == 900 && problems[0].contains("All Variables"));
        say(json(&Ask::Trust { on: true }));
        let (state, problems) = say(edit("persistent.best", 1.into()));
        assert!(state.deep["persistent.best"] == 1 && problems.is_empty());

        let find = |text: Option<&str>| Ask::Find {
            text: text.map(String::from),
            stop: false,
            within: Within::Value,
            editable: false,
            limit: 100,
            reach: Reach::default(),
        };
        let found = say(json(&find(Some("key")))).0.tree.unwrap().found.unwrap();
        assert_eq!((found.total, found.running, &*found.cut), (1, false, ""));
        assert_eq!(found.rows[0].path, "hero.bag[0]");
        assert_eq!((found.searches, &*found.rows[0].previous), (1, ""));
        say(edit("hero.bag[0]", "map".into()));
        let again = |mode, value: &str| {
            Ask::Again(Request {
                step: Step::Next,
                mode,
                value: value.into(),
                ..Default::default()
            })
        };
        let state = say(json(&again(Mode::Exact, "MAP"))).0;
        let found = state.tree.unwrap().found.unwrap();
        assert_eq!((found.total, found.searches, found.visited), (1, 2, 1));
        assert_eq!(found.rows[0].previous, "key");
        let state = say(json(&again(Mode::Changed, ""))).0;
        let found = state.tree.unwrap().found.unwrap();
        assert_eq!((found.total, found.searches), (0, 3));
        assert!(say(json(&find(None))).0.tree.unwrap().found.is_none());

        let scan = |step, value: &str, reach| {
            let value = value.into();
            let request = Request {
                step,
                value,
                reach,
                ..Default::default()
            };
            let mut command = serde_json::to_value(&request).unwrap();
            command["cmd"] = "scan".into();
            command.to_string()
        };
        say(json(&Ask::View {
            tab: "scan",
            open: vec![],
            from: 0,
            engine: false,
            hidden: false,
            choices: false,
        }));
        let state = say(scan(Step::First, "72.5", Some(Reach::default()))).0;
        assert_eq!(state.unity.matches, 1);
        say(edit("hero.hp", 80.5.into()));
        let state = say(scan(Step::Next, "80.5", None)).0;
        let (row, report) = (&state.unity.rows[0], state.unity.scan.unwrap());
        assert_eq!(
            (&*row.id, &*row.owner, &*row.class_name, &*row.name),
            ("hero.hp", "hero", "Thing", "hp")
        );
        assert_eq!((&*row.kind, &*row.value), ("Double", "80.5"));
        assert_eq!(
            (row.previous.as_deref(), report.generation),
            (Some("72.5"), 2)
        );
        assert!(state.unity.can_back);
        let restored = say(scan(Step::Back, "", None)).0.unity;
        assert!(!restored.can_back);
        assert_eq!(restored.scan.unwrap().generation, 1);
        assert_eq!(restored.rows[0].value, "80.5");
        drop(to);
        assert!(python.wait().unwrap().success());
    }

    #[test]
    fn restores_original_source_and_bytecode_on_drop() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("game");
        fs::create_dir(&dir).unwrap();
        fs::create_dir(temp.path().join("renpy")).unwrap();
        fs::write(dir.join(SOURCE), "original").unwrap();
        fs::write(dir.join(COMPILED), [0, 1, 255]).unwrap();
        let game = detect(temp.path()).unwrap();
        let installation = Installation::install(&game, "/test").unwrap();
        assert!(
            fs::read_to_string(dir.join(SOURCE))
                .unwrap()
                .contains("/test")
        );
        assert!(!dir.join(COMPILED).exists());
        assert!(Installation::install(&game, "/other").is_err());
        fs::write(dir.join(COMPILED), "fresh").unwrap();
        drop(installation);
        assert_eq!(fs::read_to_string(dir.join(SOURCE)).unwrap(), "original");
        assert_eq!(fs::read(dir.join(COMPILED)).unwrap(), [0, 1, 255]);
        fs::remove_file(dir.join(COMPILED)).unwrap();
        fs::create_dir(dir.join(COMPILED)).unwrap();
        assert!(Installation::install(&game, "/test").is_err());
        assert_eq!(fs::read_to_string(dir.join(SOURCE)).unwrap(), "original");
    }

    #[test]
    fn disconnect_removes_temporary_files() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("game");
        fs::create_dir(&dir).unwrap();
        fs::create_dir(temp.path().join("renpy")).unwrap();
        fs::write(dir.join("story.rpy"), "").unwrap();
        let game = detect(temp.path()).unwrap();
        let mut files = Installation::install(&game, "/test").unwrap();
        fs::write(dir.join(COMPILED), "generated").unwrap();
        files.restore().unwrap();
        files.restore().unwrap();
        assert!(!dir.join(COMPILED).exists() && !dir.join(SOURCE).exists());
        assert!(!files.backup.exists());
    }
}
