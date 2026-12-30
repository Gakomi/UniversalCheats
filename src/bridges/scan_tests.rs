//! First Scan, Next Scan and New Scan with the bridges for Unity and Unreal, which
//! run in stand-ins for the games.
use super::{tests::*, *};
use crate::{
    scan::{Report, request},
    state::{MATCH, UnityRow, UnityState},
};
use std::{
    path::Path,
    time::{Duration, Instant},
};

/// Sends scans to a game and waits for them.
pub(super) struct Scans<'a> {
    pub session: &'a Session,
    pub state: &'a SharedState,
}

impl Scans<'_> {
    pub fn wait(&self, what: &str, done: impl Fn(&UnityState) -> bool) {
        let start = Instant::now();
        while !(self.session.live() && done(&self.state.lock().unwrap().unity)) {
            if start.elapsed() > Duration::from_secs(60) || self.session.finished() {
                let data = &self.state.lock().unwrap().unity;
                let rows = serde_json::to_string(&data.rows[..data.rows.len().min(20)]).unwrap();
                panic!(
                    "{what}: {}, {} matches, {:?}, {:?}, {rows}",
                    self.session.status(),
                    data.matches,
                    data.message,
                    data.scan,
                );
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    pub fn send(&self, text: &str) {
        self.session.scan(&request(text)).unwrap();
    }

    fn generation(&self) -> u32 {
        self.report().generation
    }

    pub fn report(&self) -> Report {
        self.state.lock().unwrap().unity.scan.clone().unwrap()
    }

    /// Forgets the last scan.
    pub fn new_scan(&self) {
        self.send("new");
        self.wait("a new scan", |d| {
            d.matches == 0 && !d.searching && d.scan.as_ref().is_some_and(|s| s.generation == 0)
        });
    }

    /// Runs a scan and returns its results. A first one also forgets the last one.
    pub fn run(&self, text: &str) -> Vec<String> {
        if text.starts_with("first") {
            self.new_scan();
        }
        let next = self.generation() + 1;
        self.send(text);
        self.wait(text, |d| {
            !d.searching && d.scan.as_ref().is_some_and(|s| s.generation == next)
        });
        self.results()
    }

    fn undo_empty_scan(&self) {
        let before = self.results();
        let generation = self.generation();
        assert!(self.run("next increased").is_empty());
        assert!(self.state.lock().unwrap().unity.can_back);
        self.send("back");
        self.wait("back", |d| {
            !d.can_back && d.scan.as_ref().is_some_and(|s| s.generation == generation)
        });
        assert_eq!(self.results(), before);
    }

    pub fn rows(&self) -> Vec<UnityRow> {
        let data = &self.state.lock().unwrap().unity;
        let rows = data.rows.iter().filter(|r| r.group == MATCH);
        rows.cloned().collect()
    }

    /// Such as `Hero_1.Health 100 > 85`: the value at the last scan and now.
    pub fn results(&self) -> Vec<String> {
        let mut list: Vec<_> = self
            .rows()
            .iter()
            .map(|r| {
                let now = if r.gone { "gone" } else { &r.value };
                let last = r.previous.as_deref().unwrap_or("?");
                format!("{}.{} {last} > {now}", r.owner, r.name)
            })
            .collect();
        list.sort();
        list
    }

    /// Waits until the rows are these.
    pub fn show(&self, rows: &[&str]) {
        let start = Instant::now();
        while self.results() != rows {
            let late = start.elapsed() > Duration::from_secs(6);
            let problem = self.state.lock().unwrap().unity.message.clone();
            assert!(!late, "{:?} instead of {rows:?} {problem}", self.results());
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Runs commands such as `first exact 100; wait 5; next decreased class=Hero;
    /// set hp 70; new` and shows the first results of each.
    pub fn follow(&self, commands: &str) {
        for command in commands.split(';').map(str::trim).filter(|c| !c.is_empty()) {
            eprintln!("> {command}");
            let words: Vec<_> = command.split(' ').collect();
            let begin = Instant::now();
            let send = |action, id: &str, kind: &str, value: &str| {
                let edit = unity_edit(action, id, kind, value);
                self.session.send(edit).unwrap();
            };
            match words[..] {
                ["wait", seconds] => {
                    std::thread::sleep(Duration::from_secs(seconds.parse().unwrap()))
                }
                ["view", name] => send("view", name, "", ""),
                ["new"] => self.new_scan(),
                ["set", name, value] => {
                    let row = self.rows().into_iter().find(|r| r.name.contains(name));
                    let row = row.expect(name);
                    send(MATCH, &row.id, &row.kind, value);
                    std::thread::sleep(Duration::from_secs(1));
                }
                _ => {
                    if words[0] == "first" {
                        self.new_scan();
                    }
                    let next = self.generation() + 1;
                    self.send(command);
                    self.wait(command, |d| {
                        let over = d.scan.as_ref().is_some_and(|s| s.generation == next);
                        // An old message stays until the command has arrived.
                        let refused = !d.message.is_empty() && begin.elapsed().as_secs() > 0;
                        !d.searching && over || refused
                    });
                }
            }
            let data = &self.state.lock().unwrap().unity;
            eprintln!(
                "  {:.2?}, {} values, {:?} {:?}",
                begin.elapsed(),
                data.matches,
                data.message,
                data.scan
            );
            for r in data.rows.iter().filter(|r| r.group == MATCH).take(12) {
                let now = if r.gone { "gone" } else { &r.value };
                let last = r.previous.as_deref().unwrap_or_default();
                eprintln!(
                    "  {} | {} | {} | {} | {last} > {now}",
                    r.owner, r.class_name, r.name, r.kind
                );
            }
        }
    }

    /// Refuses a request and keeps the results.
    pub fn refuse(&self, text: &str, problem: &str) {
        let before = self.report();
        self.send(text);
        self.wait(text, |d| d.message.contains(problem));
        assert_eq!(self.report(), before, "{text}");
    }
}

/// Lets something happen in the game and waits until it took place.
fn play(file: &Path, text: &str) {
    let temp = file.with_extension("new");
    std::fs::write(&temp, text).unwrap();
    std::fs::rename(&temp, file).unwrap();
    let start = Instant::now();
    while file.exists() {
        assert!(start.elapsed() < Duration::from_secs(5), "{text}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
#[ignore = "requires lua5.4"]
fn unreal_scans() {
    let _lock = PORT_LOCK.lock().unwrap();
    let temp = tempfile::tempdir().unwrap();
    let rules = Path::new("tests/scan_rules.txt").canonicalize().unwrap();
    let (game, options, _, restored) = unreal_mock(temp.path(), &["scan", rules.to_str().unwrap()]);
    let state = SharedState::default();
    let mut session = launch_and_connect(&game, state.clone(), &options).unwrap();
    let scans = Scans {
        session: &session,
        state: &state,
    };
    let play = |text: &str| {
        play(
            &restored.with_extension("do"),
            &format!("local w = ...; {text}"),
        )
    };
    scans.wait("connected", |d| d.scan.is_some());
    session.send(unity_edit("view", MATCH, "", "")).unwrap();
    scans.refuse("next exact 1", "Start with First Scan.");

    // 100, then 85, then 70: every scan compares with the one before.
    let found = scans.run("first exact 100 kind=Int");
    let all = [
        "Hero_1.Bag.Gold 100 > 100",
        "Hero_1.Health 100 > 100",
        "Hero_1.MaxHealth 100 > 100",
        "Wolf_1.Health 100 > 100",
        "Wolf_2.Health 100 > 100",
        "Wolf_3.Health 100 > 100",
    ];
    assert_eq!(found, all);
    let report = scans.report();
    assert_eq!((report.generation, report.objects, report.lost), (1, 4, 0));
    assert!(!report.run.is_empty() && report.time > 1_700_000_000);
    // Something new with this value is no candidate.
    play("w.hero.Health = 85; w.hero.Armor = 85; w.wolves[2].Health = 90");
    scans.show(&[
        all[0],
        "Hero_1.Health 100 > 85",
        all[2],
        all[3],
        "Wolf_2.Health 100 > 90",
        all[5],
    ]);
    scans.undo_empty_scan();
    assert_eq!(scans.run("next exact 85"), ["Hero_1.Health 85 > 85"]);
    play("w.hero.Health = 70; w.wolves[1].Health = 70");
    assert_eq!(scans.run("next decreased"), ["Hero_1.Health 70 > 70"]);
    assert_eq!(scans.report().generation, 3);
    play("w.hero.Health = 55");
    assert_eq!(scans.run("next decreased_by 15"), ["Hero_1.Health 55 > 55"]);
    play("w.hero.Health = 56");
    assert_eq!(scans.run("next increased_by 1"), ["Hero_1.Health 56 > 56"]);
    assert_eq!(scans.run("next unchanged"), ["Hero_1.Health 56 > 56"]);
    assert_eq!(scans.run("next greater 50"), ["Hero_1.Health 56 > 56"]);
    scans.refuse("next greater x", "Enter a number.");
    assert!(scans.run("next changed").is_empty());
    // Nothing is left, and nothing comes back.
    assert!(scans.run("next unknown").is_empty());
    scans.new_scan();
    scans.refuse("next exact 56", "Start with First Scan.");
    assert_eq!(scans.run("first exact 56"), ["Hero_1.Health 56 > 56"]);

    // Types and names
    assert_eq!(scans.run("first exact 3.5"), ["Hero_1.Speed 3.5 > 3.5"]);
    play("w.hero.Speed = 3.504");
    assert!(scans.run("next changed tolerance=0.01").is_empty());
    let flags = [
        "Hero_1.Alive true > true",
        "Wolf_1.Angry false > false",
        "Wolf_2.Angry false > false",
        "Wolf_3.Angry false > false",
    ];
    assert_eq!(scans.run("first unknown kind=Bool"), flags);
    play("w.wolves[2].Angry = true");
    assert_eq!(scans.run("next increased"), ["Wolf_2.Angry true > true"]);
    assert_eq!(
        scans.run("first exact walking"),
        ["Hero_1.Mode Walking > Walking"]
    );
    play("w.hero.Mode = 2");
    assert_eq!(scans.run("next changed"), ["Hero_1.Mode Running > Running"]);
    assert_eq!(
        scans.run("first exact knight"),
        ["Hero_1.Title Knight > Knight"]
    );
    let row = scans.rows().remove(0);
    let edit = unity_edit(MATCH, &row.id, &row.kind, "Ritter \"Ä\"");
    session.send(edit).unwrap();
    scans.show(&["Hero_1.Title Knight > Ritter \"Ä\""]);
    assert_eq!(scans.run("next changed").len(), 1);
    let names = scans.run("first unknown kind=Text object=hero");
    assert_eq!(names.len(), 2);
    assert_eq!(
        scans.run("next unknown field=tag"),
        ["Hero_1.Tag Player > Player"]
    );
    let row = scans.rows().remove(0);
    session
        .send(unity_edit(MATCH, &row.id, &row.kind, "Boss"))
        .unwrap();
    scans.show(&["Hero_1.Tag Player > Boss"]);
    // Parts of a vector of the game, and one of the engine if it is asked for.
    assert_eq!(
        scans.run("first exact 100 kind=Decimal"),
        ["Hero_1.Place.Z 100 > 100"]
    );
    assert_eq!(
        scans.run("first exact 100 kind=Decimal field=relative"),
        ["Mesh.RelativeLocation.X 100 > 100"]
    );
    assert_eq!(scans.run("first unknown kind=Int class=wolf").len(), 3);
    assert_eq!(scans.run("next unknown object=Wolf_2").len(), 1);

    // An object stays with all its values while one of them matches.
    let hero = scans.run("first exact 100 scope=object");
    assert!(hero.contains(&"Hero_1.MaxHealth 100 > 100".into()));
    play("w.hero.Bag.Gold = 12");
    assert_eq!(
        scans.run("next exact 12 scope=object"),
        ["Hero_1.Bag.Gold 12 > 12"]
    );
    assert_eq!(scans.report().objects, 1);
    assert!(state.lock().unwrap().unity.matches > 5);
    assert_eq!(
        scans.run("next exact 56 scope=object field=health"),
        ["Hero_1.Health 56 > 56"]
    );
    // Only the value itself is left after a scan of properties.
    assert_eq!(scans.run("next exact 56").len(), 1);
    assert_eq!(state.lock().unwrap().unity.matches, 1);

    // Destroyed, or replaced by something else in the same place
    assert_eq!(scans.run("first unknown kind=Int class=wolf").len(), 3);
    play("w.destroy(w.wolves[1]); w.rename(w.wolves[2], 'Wolf_9')");
    let left = format!("Wolf_3.Health 100 > {}", 100);
    scans.show(&["Wolf_1.Health 70 > gone", "Wolf_2.Health 90 > gone", &left]);
    assert_eq!(scans.run("next unchanged"), [&*left]);
    assert_eq!(scans.report().lost, 2);

    // A match beyond the old maximum and the visible rows survives Back.
    play("w.fill(500001)");
    assert_eq!(
        scans.run("first exact 7 limit=30000 class=Store").len(),
        2000
    );
    assert_eq!(state.lock().unwrap().unity.matches, 500001);
    assert!(!scans.report().cut);
    play("w.store.Items[500001].Count = 8");
    assert_eq!(
        scans.run("next increased"),
        ["Store_1.Items[500000].Count 8 > 8"]
    );
    scans.send("back");
    scans.wait("restore all records", |d| {
        !d.can_back && d.matches == 500001
    });
    // A scan that does not end keeps the last results.
    let before = scans.report();
    scans.send("next unknown");
    scans.send("stop");
    std::thread::sleep(Duration::from_millis(700));
    scans.wait("a stopped scan", |d| !d.searching && d.matches == 500001);
    assert!(scans.report().generation <= before.generation + 1);
    scans.new_scan();
    scans.send("first unknown limit=500000");
    scans.send("stop");
    scans.wait("nothing", |d| !d.searching && d.matches == 0);
    assert_eq!(scans.report().generation, 0);

    // Another level: its objects are gone, the results say so.
    play("w.destroy(w.store)");
    assert_eq!(scans.run("first exact 56"), ["Hero_1.Health 56 > 56"]);
    play("w.travel()");
    scans.show(&["Hero_1.Health 56 > gone"]);
    assert!(scans.run("next exact 56").is_empty());
    assert_eq!(scans.report().lost, 1);
    assert_eq!(scans.run("first exact 56"), ["Hero_1.Health 56 > 56"]);

    session.disconnect().unwrap();
    let start = Instant::now();
    while !restored.exists() {
        assert!(start.elapsed() < Duration::from_secs(5), "the mock failed");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
#[ignore = "requires dotnet build bridges_src/unity and dotnet build tests/unity"]
fn unity_scans() {
    let _lock = PORT_LOCK.lock().unwrap();
    let temp = tempfile::tempdir().unwrap();
    let game = unity_mock(temp.path());
    std::fs::copy("tests/scan_rules.txt", temp.path().join("rules.txt")).unwrap();
    let state = SharedState::default();
    let mut session = launch_and_connect(&game, state.clone(), &Default::default()).unwrap();
    let scans = Scans {
        session: &session,
        state: &state,
    };
    let play = |text: &str| play(&temp.path().join("do"), text);
    scans.wait("connected", |d| d.scan.is_some());
    session.send(unity_edit("view", MATCH, "", "")).unwrap();
    scans.refuse("next exact 1", "Start with First Scan.");

    // 100, then 85, then 70: every scan compares with the one before.
    let all = [
        "Hero.hp 100 > 100",
        "Hero.maxHp 100 > 100",
        "Hero.scores[2] 100 > 100",
        "Hero.settings.difficulty 100 > 100",
        "Hero.stats.items[0].cost.gold 100 > 100",
        "Hero.stats.items[1].count 100 > 100",
        "Hero.stats.mana 100 > 100",
        "Wolf 1.hp 100 > 100",
        "Wolf 2.hp 100 > 100",
        "Wolf 3.hp 100 > 100",
        "static.gold 100 > 100",
        "static.instance.karma 100 > 100",
    ];
    assert_eq!(scans.run("first exact 100 kind=Int"), all);
    let report = scans.report();
    assert_eq!((report.generation, report.objects, report.lost), (1, 6, 0));
    assert_eq!(report.engine, "Unity Mono");
    let run = report.run;
    play("hp 85\nwolf 2 90\ngold 85");
    scans.wait("new values", |d| d.rows.iter().any(|r| r.value == "90"));
    let results = scans.results();
    assert!(results.contains(&"Hero.hp 100 > 85".into()), "{results:?}");
    scans.undo_empty_scan();
    assert_eq!(
        scans.run("next exact 85"),
        ["Hero.hp 85 > 85", "static.gold 85 > 85"]
    );
    play("hp 70\nwolf 1 70\ngold 90");
    assert_eq!(scans.run("next decreased"), ["Hero.hp 70 > 70"]);
    play("hp 55");
    assert_eq!(scans.run("next decreased_by 15"), ["Hero.hp 55 > 55"]);
    play("hp 56");
    assert_eq!(scans.run("next increased_by 1"), ["Hero.hp 56 > 56"]);
    assert_eq!(scans.run("next unchanged"), ["Hero.hp 56 > 56"]);
    assert_eq!(scans.run("next less 57"), ["Hero.hp 56 > 56"]);
    assert_eq!(scans.report().generation, 7);
    scans.refuse("next less x", "Enter a number.");
    assert!(scans.run("next changed").is_empty());
    // Nothing is left, and nothing comes back.
    assert!(scans.run("next unknown").is_empty());
    scans.new_scan();
    scans.refuse("next exact 56", "Start with First Scan.");
    assert_eq!(scans.run("first exact 56"), ["Hero.hp 56 > 56"]);

    // Types and names
    assert_eq!(scans.run("first exact 3.5"), ["Hero.speed 3.5 > 3.5"]);
    play("speed 3.504");
    assert!(scans.run("next changed tolerance=0.01").is_empty());
    assert_eq!(
        scans.run("first exact 5000000000"),
        ["Hero.score 5000000000 > 5000000000"]
    );
    assert_eq!(
        scans.run("first exact 100 kind=Decimal"),
        ["Hero.place.z 100 > 100"]
    );
    let flags = scans.run("first unknown kind=Bool object=Wolf");
    assert_eq!(flags.len(), 3);
    play("angry 2");
    assert_eq!(scans.run("next increased"), ["Wolf 2.angry True > True"]);
    let edit = |new: &str| {
        let row = scans.rows().remove(0);
        session
            .send(unity_edit(MATCH, &row.id, &row.kind, new))
            .unwrap();
    };
    assert_eq!(
        scans.run("first exact walking"),
        ["Hero.mode Walking > Walking"]
    );
    play("mode Running");
    assert_eq!(scans.run("next changed"), ["Hero.mode Running > Running"]);
    edit("Walking");
    scans.show(&["Hero.mode Running > Walking"]);
    edit("Flying");
    scans.wait("a wrong name", |d| d.message.contains("does not exist"));
    assert_eq!(
        scans.run("first exact knight"),
        ["Hero.title Knight > Knight"]
    );
    edit("Ritter \"Ä\"");
    scans.show(&["Hero.title Knight > Ritter \"Ä\""]);
    assert_eq!(scans.run("next changed").len(), 1);
    assert_eq!(
        scans.run("first exact potion"),
        ["Hero.stats.items[0].label Potion > Potion"]
    );
    assert_eq!(
        scans.run("first exact 7 field=level"),
        ["Hero.<Level>k__BackingField 7 > 7"]
    );
    assert_eq!(scans.run("first unknown kind=Int class=Wolf").len(), 3);
    assert_eq!(scans.run("next unknown object=wolf").len(), 3);

    // Values inside structs and lists can be changed, and are found by their path.
    assert_eq!(
        scans.run("first exact 100 field=cost"),
        ["Hero.stats.items[0].cost.gold 100 > 100"]
    );
    edit("250");
    scans.show(&["Hero.stats.items[0].cost.gold 100 > 250"]);
    let path = "Hero/Hero.stats.items[0].cost.gold";
    session.send(unity_edit("track", path, "", "")).unwrap();
    let pinned = |value: &str| {
        scans.wait(value, |d| {
            let mut rows = d.rows.iter().filter(|r| r.group == "path");
            rows.any(|r| r.id == path && r.value == value)
        });
    };
    pinned("250");
    session
        .send(unity_edit("path", path, "Int", "260"))
        .unwrap();
    pinned("260");
    session.send(unity_edit("untrack", path, "", "")).unwrap();

    // An object stays with all its values while one of them matches.
    let hero = scans.run("first exact 260 scope=object");
    assert_eq!(hero, ["Hero.stats.items[0].cost.gold 260 > 260"]);
    assert_eq!(scans.report().objects, 1);
    assert!(state.lock().unwrap().unity.matches > 15);
    assert_eq!(
        scans.run("next exact 56 scope=object field=hp"),
        ["Hero.hp 56 > 56"]
    );
    assert_eq!(scans.run("next exact 56").len(), 1);
    assert_eq!(state.lock().unwrap().unity.matches, 1);

    // An item that moves in its list is still the same one. A new object is not,
    // even if the way to it has the same name.
    let rope = "Hero.stats.items[1].count 100 > 100";
    assert_eq!(scans.run("first exact 100 field=items class=Hero"), [rope]);
    play("sell 0");
    scans.show(&["Hero.stats.items[0].count 100 > 100"]);
    assert_eq!(scans.run("next exact 100").len(), 1);
    assert_eq!(
        scans.run("first exact 100 field=mana"),
        ["Hero.stats.mana 100 > 100"]
    );
    play("stats 100");
    scans.show(&["Hero.stats.mana 100 > gone"]);
    assert!(scans.run("next exact 100").is_empty());
    assert_eq!(scans.report().lost, 1);
    scans.run("first exact 100 field=difficulty");
    play("settings");
    scans.show(&["Hero.settings.difficulty 100 > gone"]);

    // Destroyed components
    assert_eq!(scans.run("first unknown kind=Int class=Wolf").len(), 3);
    play("kill 1\nkill 2");
    scans.show(&[
        "Wolf 1.hp 70 > gone",
        "Wolf 2.hp 90 > gone",
        "Wolf 3.hp 100 > 100",
    ]);
    assert_eq!(scans.run("next unchanged"), ["Wolf 3.hp 100 > 100"]);
    assert_eq!(scans.report().lost, 2);

    // A scan that does not end keeps the last results.
    play("fill");
    assert_eq!(scans.run("first exact 7 limit=30000").len(), 500);
    assert_eq!(state.lock().unwrap().unity.matches, 30000);
    assert!(scans.report().cut);
    let before = scans.report();
    scans.send("next exact 7");
    scans.send("stop");
    std::thread::sleep(Duration::from_millis(700));
    scans.wait("a stopped scan", |d| !d.searching && d.matches == 30000);
    assert!(scans.report().generation <= before.generation + 1);
    scans.new_scan();
    scans.send("first unknown");
    scans.send("stop");
    scans.wait("nothing", |d| !d.searching && d.matches == 0);
    assert_eq!(scans.report().generation, 0);

    // Another scene: its objects are gone, and the results say so.
    assert_eq!(scans.run("first exact 56"), ["Hero.hp 56 > 56"]);
    play("scene 44");
    scans.show(&["Hero.hp 56 > gone"]);
    assert!(scans.run("next exact 56").is_empty());
    assert_eq!(scans.report().lost, 1);
    assert_eq!(scans.run("first exact 44"), ["Hero.hp 44 > 44"]);

    // Nothing outlives the connection.
    assert!(!run.is_empty() && scans.report().run == run);
    session.disconnect().unwrap();
    assert!(session.scan(&request("next exact 44")).is_err());
    std::fs::write(temp.path().join("end"), "").unwrap();
}

/// Runs the scans in UNIVERSALCHEATS_SCANS, separated by semicolons, in a real game:
/// `first exact 100; wait 5; next decreased; set hp 85; view none`. The game stays
/// open. Use a copy of it, as this writes to its folder.
#[test]
#[ignore = "requires UNIVERSALCHEATS_GAME pointing to the executable of a copied game"]
fn scans_in_a_real_game() {
    let _lock = PORT_LOCK.lock().unwrap();
    let exe = std::path::PathBuf::from(std::env::var_os("UNIVERSALCHEATS_GAME").unwrap());
    let game = crate::detector::detect(&exe).unwrap();
    let options = LaunchOptions {
        text: std::env::var("UNIVERSALCHEATS_OPTIONS").unwrap_or_default(),
        #[cfg(target_os = "linux")]
        runner: std::env::var_os("UNIVERSALCHEATS_PROTON")
            .map(|script| super::Runner::Proton(script.into()))
            .unwrap_or_default(),
        ..Default::default()
    };
    let state = SharedState::default();
    let mut session = launch_and_connect(&game, state.clone(), &options).unwrap();
    let begin = Instant::now();
    while state.lock().unwrap().unity.scan.is_none() {
        assert!(!session.finished(), "{}", session.status());
        assert!(begin.elapsed() < Duration::from_secs(420), "no connection");
        std::thread::sleep(Duration::from_millis(100));
    }
    eprintln!("connected after {:.1?}", begin.elapsed());
    session.send(unity_edit("view", MATCH, "", "")).unwrap();
    let scans = Scans {
        session: &session,
        state: &state,
    };
    scans.follow(&std::env::var("UNIVERSALCHEATS_SCANS").unwrap());
    session.disconnect().unwrap();
}
