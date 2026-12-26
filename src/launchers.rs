//! Installed games of all launchers: Steam, Epic Games on Windows, and Heroic
//! (Epic, GOG, Amazon and added games) on Linux. Only their files are read.
use crate::{
    detector::{self, EngineKind},
    steam,
};
use serde_json::Value;
use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    Steam(u32),
    /// The address that makes the Epic Games Launcher start the game.
    #[cfg_attr(not(windows), allow(dead_code))]
    Epic(String),
    #[cfg(target_os = "linux")]
    Heroic(heroic::Entry),
}

#[derive(Debug)]
pub struct App {
    pub engine: EngineKind,
    pub has_anticheat: bool,
    pub title: String,
    pub root: PathBuf,
    /// What to select: the folder, or the program if the folder is not clear.
    pub path: PathBuf,
    pub source: Source,
}

impl App {
    /// `program` is what the launcher starts. It decides if the folder alone
    /// does not tell which game this is.
    fn detect(
        title: &str,
        folder: &Path,
        program: Option<PathBuf>,
        source: Source,
    ) -> Option<Self> {
        let whole = detector::detect(folder).ok();
        let clear = whole
            .as_ref()
            .is_some_and(|g| g.executable.is_some() && g.engine != EngineKind::GenericMemory);
        // The program can lie deeper than an anti-cheat that belongs to it.
        let mut has_anticheat = match &whole {
            Some(game) => game.has_anticheat,
            None => detector::scan_anticheat(folder).ok()?,
        };
        let named = program
            .filter(|_| !clear)
            .and_then(|exe| Some((detector::detect(&exe).ok()?, exe)));
        let (game, path) = match (named, whole) {
            (Some(found), _) => found,
            (None, game) => (game?, folder.to_owned()),
        };
        has_anticheat |= game.has_anticheat;
        Some(Self {
            engine: game.engine,
            has_anticheat,
            title: title.trim().to_owned(),
            root: game.root,
            path,
            source,
        })
    }

    /// One game of every launcher, which are not really there.
    #[cfg(test)]
    pub fn samples(title: &str) -> Vec<Self> {
        let sources = [
            Source::Steam(1_234_560),
            Source::Epic(format!("{EPIC}Game?action=launch&silent=true")),
            #[cfg(target_os = "linux")]
            Source::Heroic(heroic::Entry::sample()),
        ];
        let engines = [
            EngineKind::Unity(detector::UnityBackend::Mono),
            EngineKind::Unreal,
            EngineKind::RenPy,
        ];
        let games = (1..).zip(sources.into_iter().zip(engines));
        games
            .map(|(n, (source, engine))| {
                let root = PathBuf::from(format!("/games/{title} {n}"));
                Self {
                    engine,
                    has_anticheat: n == 2,
                    title: format!("{title} {n}"),
                    path: root.clone(),
                    root,
                    source,
                }
            })
            .collect()
    }

    pub fn steam_id(&self) -> Option<u32> {
        match self.source {
            Source::Steam(id) => Some(id),
            _ => None,
        }
    }

    pub fn epic_url(&self) -> Option<&str> {
        match &self.source {
            Source::Epic(url) => Some(url),
            _ => None,
        }
    }

    #[cfg(target_os = "linux")]
    pub fn heroic(&self) -> Option<&heroic::Entry> {
        match &self.source {
            Source::Heroic(entry) => Some(entry),
            _ => None,
        }
    }

    pub fn badge(&self) -> &'static str {
        match self.source {
            Source::Steam(_) => "Steam",
            Source::Epic(_) => "Epic Games",
            #[cfg(target_os = "linux")]
            Source::Heroic(_) => "Heroic",
        }
    }

    /// Whether each word of the search is in the title or in the name of the
    /// engine. Signs do not count, so that "renpy" finds Ren'Py.
    pub fn matches(&self, search: &str) -> bool {
        let plain = |text: &str| -> String {
            let letters = text.chars().filter(|c| c.is_alphanumeric());
            letters.flat_map(char::to_lowercase).collect()
        };
        // "Unreal 4/5" is also found as "Unreal Engine".
        let places = [plain(&self.title), plain(self.engine.label()) + "engine"];
        let mut words = search.split_whitespace().map(plain);
        words.all(|word| places.iter().any(|place| place.contains(&word)))
    }

    /// The title, and where the game is from if the badge does not tell.
    pub fn label(&self) -> String {
        match &self.source {
            Source::Steam(id) => format!("{}  ·  {id}", self.title),
            Source::Epic(_) => self.title.clone(),
            #[cfg(target_os = "linux")]
            Source::Heroic(entry) => format!("{}  ·  {}", self.title, entry.store),
        }
    }
}

#[test]
fn games_are_found_by_name_and_engine() {
    use EngineKind::*;
    let mut app = App::samples("Love & Sex: Second Base").remove(0);
    let mut found = |engine, search: &str| {
        app.engine = engine;
        app.matches(search)
    };
    for search in [
        "", "  ", "second", "SEX base", "love&sex", "renpy", "Ren'Py", "base ren",
    ] {
        assert!(found(RenPy, search), "{search}");
    }
    for search in ["unity", "second unity", "basement", "steam"] {
        assert!(!found(RenPy, search), "{search}");
    }
    for engine in [Unreal, Unreal3] {
        assert!(found(engine, "unreal engine") && !found(engine, "unity engine"));
    }
    assert!(found(Unreal, "4/5") && !found(Unreal3, "4/5"));
    let maker = RpgMaker(detector::Engine::MZ);
    assert!(found(maker, "rpgmaker") && found(maker, "rpg mz") && !found(maker, "mv"));
}

pub fn scan() -> Vec<App> {
    let mut apps = steam::scan();
    #[cfg(windows)]
    apps.extend(epic::scan());
    #[cfg(target_os = "linux")]
    apps.extend(heroic::scan());
    // The same folder can be known to several launchers. Steam comes first.
    let mut seen = HashSet::new();
    apps.retain(|app| seen.insert(app.root.clone()));
    apps.sort_by_cached_key(|app| app.title.to_lowercase());
    apps
}

/// Reads JSON in any encoding that Windows programs use.
fn json(path: &Path) -> Option<Value> {
    serde_json::from_str(&text(path)?).ok()
}

fn text(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    // Follows a byte order mark, if there is one.
    Some(encoding_rs::UTF_8.decode(&bytes).0.into_owned())
}

fn string<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

/// The name of the folder, for games whose title is not recorded.
fn folder_name(folder: &Path) -> String {
    let name = folder.file_name().unwrap_or(folder.as_os_str());
    name.to_string_lossy().into_owned()
}

const EPIC: &str = "com.epicgames.launcher://apps/";

/// Makes the Epic Games Launcher start a game, which gives it a login ticket.
pub fn open_epic(url: &str) -> io::Result<Command> {
    let plain = |c: char| c.is_ascii_alphanumeric() || "%?=&_.-".contains(c);
    if !url
        .strip_prefix(EPIC)
        .is_some_and(|rest| !rest.is_empty() && rest.chars().all(plain))
    {
        return Err(io::Error::other(
            "This is not an Epic Games launch address.",
        ));
    }
    if cfg!(not(windows)) {
        return Err(io::Error::other(
            "The Epic Games Launcher needs Windows. Use Heroic on Linux.",
        ));
    }
    // Not through cmd.exe, which gives % and & a meaning of their own.
    let mut cmd = Command::new("rundll32.exe");
    cmd.arg("url.dll,FileProtocolHandler").arg(url);
    Ok(cmd)
}

#[cfg_attr(not(windows), allow(dead_code))]
mod epic {
    use super::*;

    struct Install {
        title: String,
        folder: PathBuf,
        program: String,
        url: String,
    }

    fn url(namespace: &str, item: &str, app: &str) -> Option<String> {
        let plain = |text: &str| {
            text.chars()
                .all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
        };
        if app.is_empty() || ![namespace, item, app].into_iter().all(plain) {
            return None;
        }
        // Very old installations are only known by their app name.
        let game = if namespace.is_empty() || item.is_empty() {
            app.to_owned()
        } else {
            format!("{namespace}%3A{item}%3A{app}")
        };
        Some(format!("{EPIC}{game}?action=launch&silent=true"))
    }

    /// One `.item` manifest of the launcher.
    fn item(value: &Value) -> Option<Install> {
        let app = string(value, "AppName");
        let main = string(value, "MainGameAppName");
        let kinds = value["AppCategories"].as_array();
        let other = kinds.is_some_and(|kinds| {
            kinds
                .iter()
                .any(|kind| ["engines", "plugins", "addons"].contains(&kind.as_str().unwrap_or("")))
        });
        // Extras share the folder of their game.
        if value["bIsIncompleteInstall"] == true || other || !main.is_empty() && main != app {
            return None;
        }
        install(
            string(value, "DisplayName"),
            string(value, "InstallLocation").into(),
            string(value, "LaunchExecutable"),
            [
                string(value, "CatalogNamespace"),
                string(value, "CatalogItemId"),
                app,
            ],
        )
    }

    fn install(
        title: &str,
        folder: PathBuf,
        program: &str,
        [namespace, item, app]: [&str; 3],
    ) -> Option<Install> {
        // The launcher lists the Unreal Engine itself too.
        if !folder.is_absolute() || app.starts_with("UE_") {
            return None;
        }
        Some(Install {
            title: if title.trim().is_empty() {
                folder_name(&folder)
            } else {
                title.into()
            },
            program: program.replace('\\', "/"),
            url: url(namespace, item, app)?,
            folder,
        })
    }

    /// Reads the manifests, then the shared list of installations, then the
    /// folder for new games, whose games have a manifest of their own.
    fn installs(manifests: &Path, list: &Path, settings: &Path) -> Vec<Install> {
        let files = |dir: &Path, extension: &str| {
            let files = fs::read_dir(dir).into_iter().flatten().flatten();
            let mut files: Vec<_> = files
                .map(|entry| entry.path())
                .filter(|path| path.extension().is_some_and(|e| e == extension))
                .collect();
            files.sort();
            files
        };
        let mut found: Vec<_> = files(manifests, "item")
            .iter()
            .filter_map(|path| item(&json(path)?))
            .collect();
        let list = json(list).unwrap_or_default();
        for value in list["InstallationList"].as_array().into_iter().flatten() {
            found.extend(install(
                "",
                string(value, "InstallLocation").into(),
                "",
                [
                    string(value, "NamespaceId"),
                    string(value, "ItemId"),
                    string(value, "AppName"),
                ],
            ));
        }
        let library = text(settings).and_then(|text| {
            text.lines()
                .filter_map(|line| line.split_once('='))
                .find(|(key, _)| key.trim() == "DefaultAppInstallLocation")
                .map(|(_, folder)| PathBuf::from(folder.trim().trim_matches('"')))
        });
        let folders = library
            .filter(|folder| folder.is_absolute())
            .and_then(|folder| fs::read_dir(folder).ok());
        for folder in folders.into_iter().flatten().flatten() {
            let folder = folder.path();
            for path in files(&folder.join(".egstore"), "mancpn") {
                let Some(value) = json(&path) else { continue };
                let ids =
                    ["CatalogNamespace", "CatalogItemId", "AppName"].map(|key| string(&value, key));
                found.extend(install("", folder.clone(), "", ids));
            }
        }
        found
    }

    fn apps(installs: Vec<Install>) -> Vec<App> {
        let mut seen = HashSet::new();
        installs
            .into_iter()
            .filter_map(|game| {
                let folder = game.folder.canonicalize().ok()?;
                // Checking a large game takes a while, so do it once.
                if !seen.insert(folder.clone()) {
                    return None;
                }
                let program = (!game.program.is_empty())
                    .then(|| detector::resolve(&folder, game.program.trim_start_matches('/')));
                App::detect(&game.title, &folder, program, Source::Epic(game.url))
            })
            .collect()
    }

    #[cfg(windows)]
    pub(super) fn scan() -> Vec<App> {
        let folder = |key: &str| PathBuf::from(std::env::var_os(key).unwrap_or_default());
        let shared = folder("PROGRAMDATA").join("Epic");
        apps(installs(
            &shared.join("EpicGamesLauncher/Data/Manifests"),
            &shared.join("UnrealEngineLauncher/LauncherInstalled.dat"),
            &folder("LOCALAPPDATA")
                .join("EpicGamesLauncher/Saved/Config/Windows/GameUserSettings.ini"),
        ))
    }

    #[test]
    fn manifests_the_shared_list_and_the_library_folder() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let game = |name: &str, files: &[&str]| {
            for file in files {
                let path = root.join(name).join(file);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, "MZ").unwrap();
            }
            root.join(name)
        };
        let unity = game("Unity Game", &["UnityPlayer.dll", "Play.exe"]);
        fs::create_dir_all(unity.join("Play_Data/Managed")).unwrap();
        fs::write(unity.join("Play_Data/Managed/Assembly-CSharp.dll"), "").unwrap();
        // The folder has two programs, and the anti-cheat is not beside them.
        let nested = game("Nested", &["bin/x64/Run.exe", "bin/x64/Setup.exe"]);
        fs::create_dir(nested.join("EasyAntiCheat")).unwrap();
        let listed = game("Listed 夏", &["Only.exe"]);
        let lost = game("Library/Lost", &["Lost.exe"]);
        fs::create_dir(lost.join(".egstore")).unwrap();
        fs::write(
            lost.join(".egstore/A1.mancpn"),
            r#"{"AppName":"Lost1","CatalogItemId":"i3","CatalogNamespace":"n3"}"#,
        )
        .unwrap();

        let manifests = root.join("Manifests");
        fs::create_dir(&manifests).unwrap();
        let manifest = |file: &str, change: Value| {
            let mut value = serde_json::json!({
                "AppName": file, "CatalogNamespace": "n1", "CatalogItemId": "i1",
                "MainGameAppName": file, "AppCategories": ["public", "games", "applications"],
                "bIsIncompleteInstall": false,
            });
            for (key, new) in change.as_object().unwrap() {
                value[key] = new.clone();
            }
            // Written with a byte order mark, as Windows programs often do.
            let text = format!("\u{feff}{value}");
            fs::write(manifests.join(format!("{file}.item")), text).unwrap();
        };
        let place = |folder: &Path| folder.display().to_string();
        manifest(
            "Unity1",
            serde_json::json!({"DisplayName": "My Unity Game", "InstallLocation": place(&unity),
                "LaunchExecutable": "Play.exe"}),
        );
        manifest(
            "Nested1",
            serde_json::json!({"DisplayName": "Nested Game", "InstallLocation": place(&nested),
                "LaunchExecutable": "Bin\\x64\\Run.exe"}),
        );
        for (file, change) in [
            ("Extra", serde_json::json!({"MainGameAppName": "Unity1"})),
            ("Half", serde_json::json!({"bIsIncompleteInstall": true})),
            ("UE_5.3", serde_json::json!({"DisplayName": "Engine"})),
            ("Tool", serde_json::json!({"AppCategories": ["plugins"]})),
            ("Bad&calc", serde_json::json!({})),
        ] {
            let mut change = change;
            change["InstallLocation"] = place(&listed).into();
            manifest(file, change);
        }
        fs::write(manifests.join("broken.item"), "{").unwrap();
        let list = root.join("LauncherInstalled.dat");
        let entry = |folder: &Path, app: &str| {
            serde_json::json!({"InstallLocation": place(folder), "NamespaceId": "n2",
                "ItemId": "i2", "AppName": app})
        };
        let entries = [entry(&unity, "Unity1"), entry(&listed, "Listed1")];
        fs::write(
            &list,
            serde_json::json!({ "InstallationList": entries }).to_string(),
        )
        .unwrap();
        let settings = root.join("GameUserSettings.ini");
        let library = place(&root.join("Library"));
        let ini = format!("[Launcher]\r\nDefaultAppInstallLocation={library}\r\n");
        // Unreal writes its settings in UTF-16 if they need it.
        let mut bytes = vec![0xff, 0xfe];
        bytes.extend(ini.encode_utf16().flat_map(u16::to_le_bytes));
        fs::write(&settings, bytes).unwrap();

        let apps = apps(installs(&manifests, &list, &settings));
        let found: Vec<_> = apps
            .iter()
            .map(|app| (app.title.as_str(), app.epic_url().unwrap()))
            .collect();
        let url = |ids: &str| format!("{EPIC}{ids}?action=launch&silent=true");
        assert_eq!(
            found,
            [
                ("Nested Game", url("n1%3Ai1%3ANested1").as_str()),
                ("My Unity Game", url("n1%3Ai1%3AUnity1").as_str()),
                ("Listed 夏", url("n2%3Ai2%3AListed1").as_str()),
                ("Lost", url("n3%3Ai3%3ALost1").as_str()),
            ]
        );
        assert!(apps[0].has_anticheat);
        // Windows keeps the case of the manifest.
        let text = |path: &Path| path.components().collect::<PathBuf>().display().to_string();
        let run = text(&nested.join("bin/x64/Run.exe")).to_lowercase();
        assert_eq!(text(&apps[0].path).to_lowercase(), run);
        assert_eq!(
            (&apps[1].path, apps[1].has_anticheat, apps[1].badge()),
            (&unity, false, "Epic Games")
        );
        assert_eq!(
            apps[1].engine,
            EngineKind::Unity(detector::UnityBackend::Mono)
        );
        assert!(installs(&root.join("no"), &root.join("no"), &root.join("no")).is_empty());
    }
}

#[test]
fn only_epic_addresses_are_opened() {
    let good = format!("{EPIC}a%3Ab%3AGame?action=launch&silent=true");
    match open_epic(&good) {
        Ok(cmd) => assert_eq!(cmd.get_args().last().unwrap(), good.as_str()),
        Err(e) => assert!(cfg!(not(windows)) && e.to_string().contains("Heroic")),
    }
    for bad in ["", EPIC, "https://example.com", &format!("{EPIC}a\" b")] {
        let error = open_epic(bad).unwrap_err().to_string();
        assert!(error.contains("not an Epic"), "{bad}: {error}");
    }
}

#[cfg(target_os = "linux")]
pub mod heroic {
    use super::*;
    use crate::bridges::Runner;
    use std::collections::BTreeMap;

    /// A game of Heroic, and the folder with its settings.
    #[derive(Debug, Clone, PartialEq)]
    pub struct Entry {
        pub store: &'static str,
        app: String,
        config: PathBuf,
    }

    /// What Heroic wrote about games. Some files only have titles, others only
    /// the places of installed games.
    const FILES: [(&str, &str); 10] = [
        ("Epic Games", "store_cache/legendary_library.json"),
        ("Epic Games", "legendaryConfig/legendary/installed.json"),
        // Shared with legendary by older versions.
        ("Epic Games", "../legendary/installed.json"),
        ("GOG", "store_cache/gog_library.json"),
        ("GOG", "gog_store/library.json"),
        ("GOG", "gog_store/installed.json"),
        ("Amazon Games", "store_cache/nile_library.json"),
        ("Amazon Games", "nile_store/library.json"),
        ("Amazon Games", "nile_config/nile/installed.json"),
        ("Added to Heroic", "sideload_apps/library.json"),
    ];

    #[derive(Default)]
    struct Record {
        title: String,
        folder: String,
        program: String,
        extra: bool,
    }

    /// The games in a file: a list, a list inside an object, or by name.
    fn games(value: &Value) -> Vec<&Value> {
        if let Some(list) = value.as_array() {
            return list.iter().collect();
        }
        let list = ["library", "games", "installed"]
            .iter()
            .find_map(|key| value[*key].as_array());
        match (list, value.as_object()) {
            (Some(list), _) => list.iter().collect(),
            (None, Some(games)) => games.values().filter(|v| v.is_object()).collect(),
            (None, None) => Vec::new(),
        }
    }

    fn records(config: &Path) -> BTreeMap<(&'static str, String), Record> {
        let mut records = BTreeMap::<_, Record>::new();
        for (store, file) in FILES {
            let value = json(&config.join(file)).unwrap_or_default();
            for game in games(&value) {
                let app = ["app_name", "appName", "id"]
                    .iter()
                    .map(|key| string(game, key))
                    .find(|app| !app.is_empty());
                let Some(app) = app else { continue };
                let record = records.entry((store, app.to_owned())).or_default();
                let mut keep = |field: fn(&mut Record) -> &mut String, value: &str| {
                    if field(record).is_empty() {
                        *field(record) = value.into();
                    }
                };
                keep(|r| &mut r.title, string(game, "title"));
                // Libraries put this into an object of its own.
                for place in [game, &game["install"]] {
                    keep(|r| &mut r.folder, string(place, "install_path"));
                    keep(|r| &mut r.folder, string(place, "path"));
                    keep(|r| &mut r.program, string(place, "executable"));
                }
                record.extra |= game["is_dlc"] == true || game["install"]["is_dlc"] == true;
            }
        }
        records
    }

    /// The program named by the files that GOG and Amazon put beside a game.
    fn described(folder: &Path, app: &str) -> Option<String> {
        if let Some(info) = json(&folder.join(format!("goggame-{app}.info"))) {
            let tasks = info["playTasks"].as_array()?;
            let task = tasks
                .iter()
                .find(|task| task["isPrimary"] == true)
                .or(tasks.first())?;
            return Some(string(task, "path").into());
        }
        let fuel = json(&folder.join("fuel.json"))?;
        Some(string(&fuel["Main"], "Command").into())
    }

    fn apps(config: &Path) -> Vec<App> {
        records(config)
            .into_iter()
            .filter_map(|((store, app), record)| {
                // The name becomes part of a path below.
                if record.extra || app.contains('/') {
                    return None;
                }
                let program = record.program.replace('\\', "/");
                let folder = if record.folder.is_empty() {
                    Path::new(&program).parent()?.to_owned()
                } else {
                    PathBuf::from(&record.folder)
                };
                if !folder.is_absolute() {
                    return None;
                }
                let folder = folder.canonicalize().ok()?;
                let program = Some(program)
                    .filter(|p| !p.is_empty())
                    .or_else(|| described(&folder, &app))
                    .map(|p| p.replace('\\', "/"))
                    .filter(|p| !p.is_empty())
                    .map(|p| {
                        if Path::new(&p).is_absolute() {
                            PathBuf::from(p)
                        } else {
                            detector::resolve(&folder, &p)
                        }
                    })
                    .filter(|p| p.is_file());
                let title = if record.title.trim().is_empty() {
                    folder_name(&folder)
                } else {
                    record.title
                };
                let source = Source::Heroic(Entry {
                    store,
                    app,
                    config: config.to_owned(),
                });
                // GOG's Linux installers put the game into a folder below.
                let inner = folder.join("game");
                App::detect(&title, &folder, program, source.clone())
                    .or_else(|| App::detect(&title, &inner, None, source))
            })
            .collect()
    }

    pub(super) fn scan() -> Vec<App> {
        let flatpak = dirs::home_dir()
            .map(|home| home.join(".var/app/com.heroicgameslauncher.hgl/config/heroic"));
        dirs::config_dir()
            .map(|config| config.join("heroic"))
            .into_iter()
            .chain(flatpak)
            .filter(|config| config.is_dir())
            .flat_map(|config| apps(&config))
            .collect()
    }

    impl Entry {
        #[cfg(test)]
        pub fn sample() -> Self {
            Self {
                store: "GOG",
                app: "1".into(),
                config: "/home/me/.var/app/com.heroicgameslauncher.hgl/config/heroic".into(),
            }
        }

        /// The Flatpak only sees a few folders of the user.
        pub fn is_flatpak(&self) -> bool {
            self.config.iter().any(|part| part == ".var")
        }

        /// The runner and launch options that Heroic uses for this game.
        /// `windows` tells whether it needs Wine or Proton at all.
        pub fn launch(&self, windows: bool) -> (Runner, String) {
            let own = json(&self.config.join(format!("GamesConfig/{}.json", self.app)))
                .unwrap_or_default();
            let shared = json(&self.config.join("config.json")).unwrap_or_default();
            // Heroic only saves what differs from its default settings.
            let setting = |key: &str| {
                let own = &own[&self.app][key];
                if own.is_null() {
                    shared["defaultSettings"][key].clone()
                } else {
                    own.clone()
                }
            };
            let mut runner = Runner::Auto;
            let mut words = Vec::new();
            let mut set = |key: &str, value: &str| {
                if let Ok(value) = shlex::try_quote(value) {
                    words.push(format!("{key}={value}"));
                }
            };
            if windows {
                let version = setting("wineVersion");
                let bin = PathBuf::from(string(&version, "bin"));
                let proton = string(&version, "type") == "proton";
                // Its Flatpak can use programs which only exist inside.
                if steam::is_executable(&bin) {
                    runner = if proton {
                        Runner::Proton(bin)
                    } else {
                        Runner::Custom(bin)
                    };
                }
                let prefix = setting("winePrefix");
                if let Some(prefix) = prefix.as_str().filter(|p| Path::new(p).is_absolute()) {
                    set("WINEPREFIX", prefix);
                    if proton {
                        set("STEAM_COMPAT_DATA_PATH", prefix);
                    }
                }
            }
            for option in setting("enviromentOptions")
                .as_array()
                .into_iter()
                .flatten()
            {
                let key = string(option, "key");
                let valid = !key.is_empty()
                    && !key.starts_with(|c: char| c.is_ascii_digit())
                    && key.bytes().all(|b| b == b'_' || b.is_ascii_alphanumeric());
                if valid {
                    set(key, string(option, "value"));
                }
            }
            let arguments = setting("launcherArgs");
            let arguments = arguments.as_str().unwrap_or_default().trim();
            let usable = !arguments.contains("%command%") && shlex::split(arguments).is_some();
            let arguments = if usable { arguments } else { "" };
            if !words.is_empty() || !arguments.is_empty() {
                words.push("%command%".into());
            }
            if !arguments.is_empty() {
                words.push(arguments.into());
            }
            (runner, words.join(" "))
        }
    }

    /// Only reads. Shows what the list would hold.
    #[test]
    #[ignore = "requires Heroic with an installed game"]
    fn real_library() {
        let apps = scan();
        for app in &apps {
            let game = detector::detect(&app.path).unwrap();
            let windows = game.runtime() != Some(detector::Runtime::Native);
            let (runner, text) = app.heroic().unwrap().launch(windows);
            eprintln!(
                "{} · {} · anti-cheat: {}\n  {}\n  {runner:?}, exists: {}\n  {text}",
                app.label(),
                app.engine.label(),
                app.has_anticheat,
                app.path.display(),
                runner.exists(),
            );
        }
        assert!(!apps.is_empty());
    }

    #[test]
    fn games_of_all_stores_with_their_runner_and_prefix() {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let config = root.join(".config/heroic");
        let write = |path: PathBuf, value: Value| {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, value.to_string()).unwrap();
        };
        let game = |name: &str, program: &str| {
            let path = root.join("Games").join(name).join(program);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "MZ").unwrap();
            root.join("Games").join(name)
        };
        let epic = game("Epic 夏", "bin/Play.exe");
        fs::write(epic.join("bin/Setup.exe"), "MZ").unwrap();
        let (gog, amazon) = (game("Gog", "Gog.exe"), game("Amazon", "A.exe"));
        fs::write(gog.join("Other.exe"), "MZ").unwrap();
        let added = game("Added", "Mine.exe");
        write(
            config.join("store_cache/legendary_library.json"),
            serde_json::json!({"library": [
                {"app_name": "Epic1", "title": "Epic Game", "is_installed": true,
                 "install": {"install_path": epic, "executable": "bin/Play.exe", "is_dlc": false}},
                {"app_name": "Epic2", "title": "Not Installed", "is_installed": false, "install": {}},
            ]}),
        );
        write(
            config.join("legendaryConfig/legendary/installed.json"),
            serde_json::json!({
                "Epic1": {"app_name": "Epic1", "title": "epic", "install_path": epic,
                          "executable": "bin/Play.exe", "is_dlc": false},
                "Dlc": {"app_name": "Dlc", "title": "Extra", "install_path": epic, "is_dlc": true},
            }),
        );
        write(
            config.join("store_cache/gog_library.json"),
            serde_json::json!({"games": [{"app_name": "123", "title": "GOG Game", "install": {}}]}),
        );
        write(
            config.join("gog_store/installed.json"),
            serde_json::json!({"installed": [
                {"appName": "123", "install_path": gog, "executable": "", "platform": "windows"}]}),
        );
        write(
            gog.join("goggame-123.info"),
            serde_json::json!({"playTasks": [{"path": "Other.exe"}, {"isPrimary": true, "path": "Gog.exe"}]}),
        );
        write(
            config.join("nile_config/nile/installed.json"),
            serde_json::json!([{"id": "amzn1.x", "path": amazon, "version": "1", "size": 5}]),
        );
        write(
            config.join("sideload_apps/library.json"),
            serde_json::json!({"games": [{"runner": "sideload", "app_name": "own", "title": "My Game",
                "install": {"executable": added.join("Mine.exe"), "platform": "Windows"}}]}),
        );

        let apps = apps(&config);
        let found: Vec<_> = apps
            .iter()
            .map(|app| (app.label(), app.path.clone(), app.badge()))
            .collect();
        let expected = |label: &str, path: PathBuf| (label.to_owned(), path, "Heroic");
        assert_eq!(
            found,
            [
                expected("My Game  ·  Added to Heroic", added.join("Mine.exe")),
                expected("Amazon  ·  Amazon Games", amazon),
                expected("Epic Game  ·  Epic Games", epic.join("bin/Play.exe")),
                expected("GOG Game  ·  GOG", gog.join("Gog.exe")),
            ]
        );

        // Proton from the game's own settings, the rest from the defaults.
        let tool = root.join("tools/GE Proton/proton");
        let wine = root.join("tools/Wine-GE/bin/wine");
        for path in [&tool, &wine] {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "").unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        write(
            config.join("config.json"),
            serde_json::json!({"defaultSettings": {
                "winePrefix": root.join("shared"), "launcherArgs": "-windowed",
                "wineVersion": {"bin": wine, "name": "Wine-GE", "type": "wine"}}}),
        );
        write(
            config.join("GamesConfig/Epic1.json"),
            serde_json::json!({"version": "v0", "Epic1": {
                "winePrefix": root.join("My Prefix"),
                "wineVersion": {"bin": tool, "name": "GE", "type": "proton"},
                "enviromentOptions": [{"key": "DXVK_HUD", "value": "a b"}, {"key": "1 bad", "value": "x"}]}}),
        );
        let place = |name: &str| root.join(name).display().to_string();
        let prefix = place("My Prefix");
        assert_eq!(
            apps[2].heroic().unwrap().launch(true),
            (
                Runner::Proton(tool),
                format!(
                    "WINEPREFIX='{prefix}' STEAM_COMPAT_DATA_PATH='{prefix}' DXVK_HUD='a b' %command% -windowed"
                )
            )
        );
        let entry = apps[0].heroic().unwrap();
        let shared = place("shared");
        assert_eq!(
            entry.launch(true),
            (
                Runner::Custom(wine),
                format!("WINEPREFIX={shared} %command% -windowed")
            )
        );
        assert_eq!(
            entry.launch(false),
            (Runner::Auto, "%command% -windowed".into())
        );
        assert!(!entry.is_flatpak());
        // Nothing to read is no error.
        assert!(super::heroic::apps(&root).is_empty());
    }
}
