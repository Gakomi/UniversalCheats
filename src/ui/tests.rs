//! Draws whole screens and clicks through them.
use super::*;
use crate::{
    detector::{Engine, UnityBackend},
    launchers::App,
    state::{Access, Actor, Method, Named, Opened, Part, UnityRow, World},
};

/// Draws the trainer on a Steam Deck. Returns every visible text with its
/// place, after checking that nothing sticks out on the right.
pub(super) fn deck_frame(
    ctx: &egui::Context,
    trainer: &mut Trainer,
    click: Option<egui::Pos2>,
) -> Vec<(String, egui::Rect)> {
    let size = egui::vec2(1280., 800.) / DECK_ZOOM;
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
    let mut texts = Vec::new();
    // Move, press, release, and one frame to show the result. A press where the
    // pointer has not been yet would drag the list there.
    for step in 0..4 {
        let mut input = egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        };
        if let Some(pos) = click.filter(|_| step < 3) {
            input.events = vec![egui::Event::PointerMoved(pos)];
            if step > 0 {
                input.events.push(egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: step == 1,
                    modifiers: Default::default(),
                });
            }
        }
        texts.clear();
        for egui::epaint::ClippedShape { clip_rect, shape } in
            ctx.run(input, |ctx| trainer.render(ctx)).shapes
        {
            let (rect, text) = match shape {
                egui::Shape::Text(text) => (
                    text.galley.rect.translate(text.pos.to_vec2()),
                    text.galley.text().to_owned(),
                ),
                egui::Shape::Rect(shape) => (shape.rect, String::new()),
                _ => continue,
            };
            if !clip_rect.intersects(rect) || !rect.is_finite() {
                continue;
            }
            // Text fields scroll their content, so only the field must fit.
            let field = clip_rect.width() < 400.;
            let right = if field {
                clip_rect.right()
            } else {
                rect.right()
            };
            let limit = if field {
                screen
            } else {
                clip_rect.intersect(screen)
            }
            .right()
                + 1.;
            assert!(right <= limit, "{text:?} {rect:?} past {limit}");
            if !text.is_empty() {
                texts.push((text, rect));
            }
        }
    }
    texts
}

#[test]
fn deck_launcher_and_settings_fit() {
    let ctx = egui::Context::default();
    let mut trainer = Trainer::new(None);
    trainer.install_style(&ctx);
    trainer.show_settings = true;
    trainer.scanning = None;
    trainer.library = App::samples(&"A very long name that does not fit ".repeat(5));
    let texts = deck_frame(&ctx, &mut trainer, None);
    assert!(trainer.compact);
    let version = concat!("v", env!("CARGO_PKG_VERSION"));
    let screen = ctx.screen_rect();
    assert!(texts.iter().any(|(text, rect)| {
        text == version
            && screen.contains_rect(*rect)
            && screen.right() - rect.right() <= 20.
            && screen.bottom() - rect.bottom() <= 10.
    }));
    let badges: &[&str] = if cfg!(target_os = "linux") {
        &["Steam", "Epic Games", "Heroic"]
    } else {
        &["Steam", "Epic Games"]
    };
    for badge in badges {
        assert!(texts.iter().any(|(text, _)| text == badge), "no {badge}");
    }
    assert!(texts.iter().any(|(text, _)| text.contains("Speed Toggle")));
    assert!(
        texts
            .iter()
            .any(|(text, _)| text.contains("Press Controller Button"))
    );
}

#[test]
fn the_library_shows_the_games_that_were_searched() {
    let ctx = egui::Context::default();
    let mut trainer = Trainer::new(None);
    trainer.install_style(&ctx);
    trainer.scanning = None;
    let hint = "Search by name or engine";
    let frame = |trainer: &mut Trainer, click| {
        let texts = deck_frame(&ctx, trainer, click);
        let names = texts.iter().filter(|(text, _)| text.starts_with("Voyage"));
        let names: Vec<_> = names.map(|(text, _)| text[..8].to_owned()).collect();
        (texts, names)
    };
    // There is nothing to search yet.
    let (texts, _) = frame(&mut trainer, None);
    assert!(!texts.iter().any(|(text, _)| text == hint));

    trainer.library = App::samples("Voyage");
    let all = trainer.library.len();
    let (texts, names) = frame(&mut trainer, None);
    assert!(texts.iter().any(|(text, _)| text == hint) && names.len() == all);
    trainer.library_search = "unreal".into();
    let (texts, names) = frame(&mut trainer, None);
    assert_eq!(names, ["Voyage 2"]);
    // The cross shows them all again.
    let cross = texts.iter().find(|(text, _)| text == "×").unwrap().1;
    let (_, names) = frame(&mut trainer, Some(cross.center()));
    assert!(trainer.library_search.is_empty() && names.len() == all);
    trainer.library_search = "voyage 9".into();
    let (texts, names) = frame(&mut trainer, None);
    let none = |(text, _): &(String, _)| text.starts_with("No installed game");
    assert!(names.is_empty() && texts.iter().any(none));
}

/// A single frame. Returns every text that is not cut off with its place and
/// the smallest box around it, and how often the frame was laid out.
fn boxes(
    ctx: &egui::Context,
    trainer: &mut Trainer,
    size: [f32; 2],
) -> (Vec<(String, egui::Rect, egui::Rect)>, usize) {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size.into())),
        ..Default::default()
    };
    let output = ctx.run(input, |ctx| trainer.render(ctx));
    let (mut texts, mut boxes) = (Vec::new(), Vec::new());
    for egui::epaint::ClippedShape { clip_rect, shape } in output.shapes {
        match shape {
            egui::Shape::Text(text) => {
                let place = text.galley.rect.translate(text.pos.to_vec2());
                if clip_rect.contains_rect(place) {
                    texts.push((text.galley.text().to_owned(), place));
                }
            }
            egui::Shape::Rect(shape) => boxes.push(shape.rect),
            _ => (),
        }
    }
    let texts = texts.into_iter().map(|(text, place)| {
        let around = boxes.iter().filter(|b| b.contains_rect(place));
        let around = around.min_by(|a, b| a.area().total_cmp(&b.area()));
        (text, place, *around.unwrap_or(&place))
    });
    (texts.collect(), output.platform_output.num_completed_passes)
}

/// The Genome Engine shows the character by name, and has no speed to change.
#[test]
fn genome_tabs() {
    let ctx = egui::Context::default();
    let engine = EngineKind::Genome { bridge: true };
    let mut trainer = demo(engine, "Star Voyage", Scripts::Genome);
    trainer.install_style(&ctx);
    trainer.quick.open = false;
    trainer.state.lock().unwrap().unity.rows = serde_json::from_value(serde_json::json!([{
        "id": "gCSkillsPlayer_PS.Strength", "group": "global", "owner": "Player",
        "className": "gCSkillsPlayer_PS", "instance": 0, "name": "Strength",
        "kind": "Int", "value": "100",
    }]))
    .unwrap();
    boxes(&ctx, &mut trainer, [1280., 800.]);
    let (texts, _) = boxes(&ctx, &mut trainer, [1280., 800.]);
    let has = |title: &str| texts.iter().any(|(text, ..)| text == title);
    for title in ["Character", "All Player Values", "Search by Value"] {
        assert!(has(title), "{title}: {texts:?}");
    }
    assert!(has("Strength · gCSkillsPlayer_PS"), "{texts:?}");
    assert!(!has("Speed & TimeScale") && !has("PlayerPrefs"));
}

/// The licenses open from the settings and close again.
#[test]
fn licenses_can_be_read() {
    let ctx = egui::Context::default();
    let mut trainer = demo(GODOT, "Star Voyage", Scripts::Godot);
    trainer.install_style(&ctx);
    trainer.show_settings = true;
    let mut press = |title: &str| {
        let texts = deck_frame(&ctx, &mut trainer, None);
        let place = texts.iter().find(|(text, _)| text == title).unwrap().1;
        deck_frame(&ctx, &mut trainer, Some(place.center()));
        deck_frame(&ctx, &mut trainer, None)
    };
    let shown = |texts: &[(String, egui::Rect)]| {
        let mut texts = texts.iter().map(|(text, _)| text);
        texts.any(|text| text.contains("BepInEx 5.4.23.6: MIT"))
    };
    assert!(shown(&press("Licenses")));
    assert!(!shown(&press("Close")));
}

/// The Sims 4 shows whose value it is.
#[test]
fn sims_tabs() {
    let ctx = egui::Context::default();
    let mut trainer = demo(EngineKind::Sims4, "Star Voyage", Scripts::Sims4);
    trainer.install_style(&ctx);
    trainer.quick.open = false;
    trainer.state.lock().unwrap().unity.rows = serde_json::from_value(serde_json::json!([{
        "id": "Bella Goth.Hunger", "group": "global", "owner": "Bella Goth",
        "className": "Bella Goth", "instance": 0, "name": "Hunger",
        "kind": "Float", "value": "20",
    }]))
    .unwrap();
    boxes(&ctx, &mut trainer, [1280., 800.]);
    let (texts, _) = boxes(&ctx, &mut trainer, [1280., 800.]);
    let has = |title: &str| texts.iter().any(|(text, ..)| text == title);
    for title in ["Household", "All Sim Values", "Hunger · Bella Goth"] {
        assert!(has(title), "{title}: {texts:?}");
    }
    assert!(!has("Speed & TimeScale") && !has("PlayerPrefs"));
}

/// **Select Game** and **Select Folder** end level with the details of the
/// selected game, or with the window if there is none. The list of games fills
/// the height above them.
#[test]
fn the_installed_games_fill_the_launcher() {
    let ctx = egui::Context::default();
    let mut trainer = demo(GODOT, "Star Voyage", Scripts::Godot);
    trainer.install_style(&ctx);
    trainer.session = None;
    trainer.library = many_games();
    let game = trainer.game.take();
    // The buttons, how many games are above them, and the end of another text.
    let look = |trainer: &mut Trainer, size: [f32; 2], other: &str| {
        // Nobody sees another height first, so one frame has to be enough.
        let (texts, _) = boxes(&ctx, trainer, size);
        let find = |title: &str| texts.iter().find(|(text, ..)| text.starts_with(title));
        let (.., select) = find("Select Game").unwrap_or_else(|| panic!("{size:?} {texts:?}"));
        let games = texts.iter().filter(|t| t.0.starts_with("Star Voyage "));
        let games: Vec<_> = games.map(|(_, place, _)| place.bottom()).collect();
        if let Some(last) = games.last() {
            // Less than another game and the part of one that is cut off.
            let space = select.top() - last;
            assert!((0. ..50.).contains(&space), "{size:?}: {space}");
        }
        // Nothing changes any more, so nothing is laid out twice.
        assert_eq!(boxes(&ctx, trainer, size), (texts.clone(), 1));
        let other = find(other).map(|(.., around)| around.bottom());
        (*select, games.len(), other.unwrap_or_default())
    };

    // Allow 20 points for the version, plus the card's bottom margin.
    // Narrow windows have the other column below.
    let hint = "Choose a game executable";
    let mut most = 0;
    for (size, margin) in [
        ([1066., 666.], 29.),
        ([1280., 860.], 29.),
        ([1920., 1040.], 35.),
        ([1920., 560.], 35.),
    ] {
        let (select, games, _) = look(&mut trainer, size, hint);
        let space = size[1] - margin - select.bottom();
        assert!((0. ..2.).contains(&space), "{size:?}: {space}");
        assert!(games >= 5, "{size:?}: {games}");
        most = most.max(games);
    }
    assert!(most > 15, "{most}");
    let (texts, _) = boxes(&ctx, &mut trainer, [700., 900.]);
    let (_, last, _) = texts.iter().find(|t| t.0.starts_with(hint)).unwrap();
    assert!((868. ..871.).contains(&last.bottom()), "{last:?}");

    // The buttons stay there without games, and after a look at the phones.
    let wide = [1920., 1040.];
    let (select, ..) = look(&mut trainer, wide, hint);
    trainer.phone_tab = true;
    for _ in 0..3 {
        let (texts, _) = boxes(&ctx, &mut trainer, wide);
        assert!(!texts.iter().any(|(text, ..)| text == "Select Game"));
    }
    trainer.phone_tab = false;
    assert_eq!(look(&mut trainer, wide, hint).0, select);
    let games = std::mem::take(&mut trainer.library);
    assert_eq!(look(&mut trainer, wide, hint).0, select);

    // With a game, they follow everything that is said about it. That is less
    // on Windows, where fewer lines would end above the shortest list.
    trainer.library = games;
    trainer.game = game;
    let mut counts = Vec::new();
    for lines in [8, 16, 12] {
        trainer.message = ["Game exited"; 16][..lines].join("\n");
        let (select, games, end) = look(&mut trainer, wide, "Game exited");
        assert!((select.bottom() - end).abs() < 1., "{select:?} {end}");
        counts.push(games);
    }
    assert!(counts[0] < counts[2] && counts[2] < counts[1], "{counts:?}");
    // The list never gets smaller than this, whatever the window looks like.
    for size in [[700., 900.], [1920., 420.]] {
        trainer.message.clear();
        let (texts, _) = boxes(&ctx, &mut trainer, size);
        let games = texts.iter().filter(|t| t.0.starts_with("Star Voyage "));
        assert_eq!(games.count(), 4, "{size:?}");
    }
}

/// The details of a game make the list shorter, which must not hide its row.
#[test]
fn a_game_stays_in_sight_after_it_was_clicked() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(temp.path().join("Game.exe"), "").unwrap();
    let ctx = egui::Context::default();
    let mut trainer = Trainer::new(None);
    trainer.install_style(&ctx);
    trainer.scanning = None;
    trainer.library = many_games();
    let mut steam = trainer.library.iter_mut();
    let app = steam.rfind(|app| app.title == "Star Voyage 6: 1").unwrap();
    app.root = temp.path().canonicalize().unwrap();
    app.path = app.root.clone();
    let label = app.label();
    let size = [1920., 1040.];
    let place = |texts: &[(String, egui::Rect, egui::Rect)], title: &str| {
        let text = texts.iter().find(|(text, ..)| text == title);
        text.map(|(_, place, _)| *place)
    };
    let before = boxes(&ctx, &mut trainer, size).0;
    let before = place(&before, &label).unwrap();
    shapes(&ctx, &mut trainer, size.into(), 1., &[&label]);
    assert!(trainer.game.is_some(), "{}", trainer.message);
    // The list moves there within a few frames.
    let mut texts = Vec::new();
    for _ in 0..40 {
        texts = boxes(&ctx, &mut trainer, size).0;
    }
    let buttons = place(&texts, "Select Game").unwrap();
    assert!(buttons.bottom() < before.top(), "the list is not shorter");
    let after = place(&texts, &label).unwrap_or_else(|| panic!("no {label} in {texts:?}"));
    assert!(after.bottom() < buttons.top());
}

#[test]
fn deck_game_panels_fit() {
    let long = "とても長い名前 A very long name that does not fit into one line ".repeat(4);
    let row = |group: &str, kind: &str, value: &str| UnityRow {
        id: format!("{group}{kind}"),
        group: group.into(),
        owner: if group == "match" { group } else { &long }.into(),
        class_name: long.clone(),
        instance: 123_456,
        name: if group == "match" { "0012F4A8" } else { &long }.into(),
        kind: kind.into(),
        value: value.into(),
        previous: (group == "match").then(|| value.into()),
        gone: false,
        fixed: String::new(),
        widget: false,
    };
    let rpg = &[
        "Party & Gold",
        "Items",
        "Switches",
        "Variables",
        "Search by Value",
    ][..];
    let unity = &[
        "Speed & TimeScale",
        "PlayerPrefs",
        "Class & Object Inspector",
    ][..];
    for (engine, scripts, tabs) in [
        (EngineKind::RpgMaker(Engine::MV), Scripts::Unavailable, rpg),
        (
            EngineKind::RenPy,
            Scripts::Unavailable,
            &[
                "Store Variables",
                "Flags (Booleans)",
                "All Variables",
                "Search by Value",
            ],
        ),
        (EngineKind::Unity(UnityBackend::Mono), Scripts::Unity, unity),
        (
            EngineKind::Unreal,
            Scripts::Unreal,
            &["Speed & TimeScale", "Globals", "Search by Value"],
        ),
        (
            EngineKind::Godot {
                major: 4,
                csharp: false,
            },
            Scripts::Godot,
            &[
                "Speed & TimeScale",
                "Autoloads & Globals",
                "Search by Value",
            ],
        ),
        (EngineKind::WolfRpg, Scripts::Memory, &["Search by Value"]),
        (
            EngineKind::GenericMemory,
            Scripts::Memory,
            &["Search by Value"],
        ),
        (EngineKind::Cocos, Scripts::Memory, &["Search by Value"]),
        (
            EngineKind::ChronoTrigger,
            Scripts::Unavailable,
            &["Party & Gold", "Items", "Story", "Search by Value"],
        ),
    ] {
        let ctx = egui::Context::default();
        let mut trainer = Trainer::new(None);
        trainer.install_style(&ctx);
        trainer.scanning = None;
        let memory = scripts == Scripts::Memory;
        let game = Game {
            root: long.trim().into(),
            executable: Some(PathBuf::from(long.trim())),
            engine,
            has_anticheat: false,
            scripts,
        };
        trainer.quick = Quick::new(&game, String::new());
        trainer.game = Some(game);
        // The launcher with this game selected, then the connected game.
        deck_frame(&ctx, &mut trainer, None);
        trainer.session = Some(Session::test());
        {
            let mut state = trainer.state.lock().unwrap();
            state.gold = 99_999_999;
            state.unity.scale = 1.;
            state.unity.speed_available =
                !matches!(engine, EngineKind::WolfRpg | EngineKind::GenericMemory);
            state.unity.matches = 123_456;
            state.unity.message = long.clone();
            state.unity.searching = true;
            state.unity.scan = Some(crate::scan::Report {
                generation: 12,
                objects: 45_678,
                lost: 1_234,
                cut: true,
                ..Default::default()
            });
            for group in ["pref", "field", "global", "match"] {
                for (kind, value) in [
                    ("Int", "-2147483648"),
                    ("Bool", "true"),
                    ("String", long.as_str()),
                ] {
                    state.unity.rows.push(row(group, kind, value));
                }
            }
            for id in 1..4 {
                state.actors.insert(
                    id,
                    Actor {
                        name: long.clone(),
                        level: 99,
                        hp: 999_999,
                        mp: 999_999,
                        exp: 999_999_999,
                        sp: Some(4),
                        stats: vec![999_999; 9],
                    },
                );
                let name = || long.clone();
                state.items.insert(
                    id,
                    Named {
                        name: name(),
                        value: 99,
                        read_only: true,
                    },
                );
                state.switches.insert(
                    id,
                    Named {
                        name: name(),
                        value: true,
                        read_only: false,
                    },
                );
                let value = serde_json::json!({ "text": long });
                state.variables.insert(
                    id,
                    Named {
                        name: name(),
                        value,
                        read_only: false,
                    },
                );
                let value: [serde_json::Value; 3] = [long.as_str().into(), true.into(), 5.into()];
                let value = value[id as usize - 1].clone();
                state.store.insert(format!("{id} {long}"), value);
            }
            if engine == EngineKind::RenPy {
                let state = &mut *state;
                let mut tree = renpy::samples::tree(false);
                for leaf in &mut tree.open[0].rows {
                    leaf.path = format!("hero[\"{} {long}\"]", leaf.name);
                    leaf.name = long.clone();
                    if let Some(serde_json::Value::Number(_)) = leaf.value {
                        leaf.value = Some(long.as_str().into());
                        state.deep.insert(leaf.path.clone(), long.as_str().into());
                    }
                }
                state.tree = Some(tree);
                for row in &mut state.unity.rows {
                    row.id = format!("hero.{}", row.kind);
                    state.deep.insert(row.id.clone(), long.as_str().into());
                }
            }
        }
        let click = |trainer: &mut Trainer, title: &str| {
            let texts = deck_frame(&ctx, trainer, None);
            // "🔒" is not "🔒 Lock All Shown".
            let place = texts
                .iter()
                .find(|(text, _)| text == title)
                .or_else(|| texts.iter().find(|(text, _)| text.starts_with(title)));
            let (_, place) = place.unwrap_or_else(|| panic!("no {title} in {texts:?}"));
            deck_frame(&ctx, trainer, Some(place.center()))
        };
        for tab in tabs {
            let mut texts = click(&mut trainer, tab);
            if tab == &tabs[0] && engine != EngineKind::GenericMemory {
                for label in ["Speed Hack", "1×", "1.5×", "2×", "3×", "5×", "10×"] {
                    assert!(
                        texts.iter().any(|(text, _)| text == label),
                        "{engine:?}: {label}"
                    );
                }
            }
            let bridge = matches!(
                engine,
                EngineKind::Unity(_) | EngineKind::Unreal | EngineKind::RenPy
            );
            let snapshot = !bridge && !matches!(engine, EngineKind::Godot { .. }) && !memory;
            if *tab == "Search by Value" && snapshot {
                texts = click(&mut trainer, "Unknown Initial Value");
            }
            let rows = texts.iter().any(|(text, _)| text.contains("とても長い"));
            assert!(rows, "{engine:?} {tab} is empty");
            if texts.iter().any(|(text, _)| text == "☆") {
                click(&mut trainer, "☆");
            }
        }
        for path in trainer.quick.paths() {
            // The game now sends the pinned values under their paths.
            let mut row = row("path", "String", &long);
            row.id = path;
            trainer.state.lock().unwrap().unity.rows.push(row);
        }
        // One value from each tab, with the longest name and a lock.
        let texts = click(&mut trainer, "★ Quick (");
        let rows = texts.iter().filter(|(text, _)| text == "★").count();
        assert!((1..=tabs.len()).contains(&rows), "{engine:?} {texts:?}");
        assert!(!texts.iter().any(|(text, _)| text.contains("right now")));
        click(&mut trainer, "🔒");
        assert_eq!(trainer.state.lock().unwrap().held.locks.len(), 1);
        click(&mut trainer, "Add");
        trainer.disconnect();
        let texts = click(&mut trainer, "★ Quick (");
        // Even below the details of a game with a long path, a value is in full
        // view without scrolling.
        let star = texts.iter().find(|(text, _)| text == "★");
        let (_, star) = star.unwrap_or_else(|| panic!("{engine:?} {texts:?}"));
        assert!(
            star.bottom() < 800. / DECK_ZOOM - 20.,
            "{engine:?} {star:?}"
        );
    }
}

/// The game's bridge refuses to change some values, so nothing offers it.
#[test]
fn read_only_values_have_no_editor() {
    let ctx = egui::Context::default();
    let mut trainer = demo(
        EngineKind::ChronoTrigger,
        "Chrono Trigger",
        Scripts::Unavailable,
    );
    trainer.install_style(&ctx);
    let snapshot = r##"{"speed":1,"gold":500,"actors":{"1":{"name":"Crono","level":5,"hp":90,"mp":20,"exp":400,
        "stats":[120,20,8,9,12,6,9,8,3]}},"items":{"260":{"name":"Tonic","value":3},
        "1300":{"name":"Gate Key","value":1,"read_only":true}},"switches":{},
        "variables":{"0":{"name":"Story progress","value":12,"read_only":true}},"store":{}}"##;
    let state = trainer.state.clone();
    state
        .lock()
        .unwrap()
        .replace(serde_json::from_str(snapshot).unwrap());
    let click = |trainer: &mut Trainer, title: &str| {
        let texts = deck_frame(&ctx, trainer, None);
        let place = texts.iter().find(|(text, _)| text.starts_with(title));
        let (_, place) = place.unwrap_or_else(|| panic!("no {title} in {texts:?}"));
        deck_frame(&ctx, trainer, Some(place.center()))
    };
    let count = |texts: &[(String, egui::Rect)], label: &str| {
        texts.iter().filter(|(text, _)| text == label).count()
    };
    let party = click(&mut trainer, "Party & Gold");
    for label in ["Magic 6", "Evade 8", "M.Def 3"] {
        assert_eq!(count(&party, label), 1, "{party:?}");
    }
    assert_eq!(count(&party, "Switches"), 0);
    // Both have a value, but only one has the buttons to change it.
    let items = click(&mut trainer, "Items");
    assert_eq!(count(&items, "Gate Key"), 1);
    assert_eq!(count(&items, "Tonic"), 1);
    assert_eq!(count(&items, "+10"), 1, "{items:?}");
    // Locking everything leaves out what cannot be changed.
    click(&mut trainer, "🔒 Lock All");
    let locks = |state: &SharedState| {
        let state = state.lock().unwrap();
        state.held.locks.keys().cloned().collect::<Vec<_>>()
    };
    assert_eq!(locks(&state), [LockKey::Item(260)]);
    let story = click(&mut trainer, "Story");
    assert_eq!(count(&story, "Story progress"), 1);
    assert_eq!(count(&story, "+10"), 0, "{story:?}");
}

#[test]
fn glyphs_of_buttons_have_a_font() {
    let ctx = egui::Context::default();
    crate::fonts::install(&ctx);
    let mut found = false;
    let _ = ctx.run(Default::default(), |ctx| {
        let font = egui::TextStyle::Button.resolve(&ctx.style());
        found = ctx.fonts(|f| f.has_glyphs(&font, "⤳●✖★🔒🔓★☆↑↓≠↺−×●…⌨±"));
    });
    assert!(found);
}

/// Paints triangles the way a graphics card would.
fn paint(
    primitives: &[egui::ClippedPrimitive],
    textures: &std::collections::HashMap<egui::TextureId, egui::ColorImage>,
    size: [usize; 2],
    scale: f32,
) -> egui::ColorImage {
    let mut out = egui::ColorImage::filled(size, Color32::BLACK);
    for primitive in primitives {
        let egui::epaint::Primitive::Mesh(mesh) = &primitive.primitive else {
            continue;
        };
        let texture = &textures[&mesh.texture_id];
        let clip = primitive.clip_rect * scale;
        for corners in mesh.indices.chunks(3) {
            let [a, b, c] = [0, 1, 2].map(|i| mesh.vertices[corners[i] as usize]);
            let [pa, pb, pc] = [a, b, c].map(|v| v.pos.to_vec2() * scale);
            let cross = |u: egui::Vec2, v: egui::Vec2| u.x * v.y - u.y * v.x;
            let area = cross(pb - pa, pc - pa);
            if area == 0. {
                continue;
            }
            let bounds = egui::Rect::from_points(&[pa, pb, pc].map(|p| p.to_pos2()))
                .intersect(clip)
                .intersect(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(size[0] as f32, size[1] as f32),
                ));
            if !bounds.is_positive() {
                continue;
            }
            for y in bounds.top() as usize..bounds.bottom().ceil() as usize {
                for x in bounds.left() as usize..bounds.right().ceil() as usize {
                    let p = egui::vec2(x as f32 + 0.5, y as f32 + 0.5);
                    let parts = [
                        cross(pb - p, pc - p) / area,
                        cross(pc - p, pa - p) / area,
                        cross(pa - p, pb - p) / area,
                    ];
                    if parts.iter().any(|w| *w < 0.) || !clip.contains(p.to_pos2()) {
                        continue;
                    }
                    let mix = |of: &dyn Fn(&egui::epaint::Vertex) -> f32| {
                        of(&a) * parts[0] + of(&b) * parts[1] + of(&c) * parts[2]
                    };
                    let texel = sample(texture, mix(&|v| v.uv.x), mix(&|v| v.uv.y));
                    let pixel = &mut out.pixels[y * size[0] + x];
                    let source: [f32; 4] = std::array::from_fn(|i| {
                        mix(&|v| v.color.to_array()[i].into()) * texel[i] / 255.
                    });
                    let back = pixel.to_array();
                    let [r, g, b, a] = std::array::from_fn(|i| {
                        (source[i] + f32::from(back[i]) * (1. - source[3] / 255.)).round() as u8
                    });
                    *pixel = Color32::from_rgba_premultiplied(r, g, b, a);
                }
            }
        }
    }
    out
}

fn sample(texture: &egui::ColorImage, u: f32, v: f32) -> [f32; 4] {
    let [w, h] = texture.size;
    let (x, y) = (u * w as f32 - 0.5, v * h as f32 - 0.5);
    let mut out = [0.; 4];
    for (dx, dy) in [(0., 0.), (1., 0.), (0., 1.), (1., 1.)] {
        let weight = (1. - (x - x.floor() - dx).abs()) * (1. - (y - y.floor() - dy).abs());
        let at = |v: f32, most: usize| (v.max(0.) as usize).min(most - 1);
        let texel = texture.pixels[at(y.floor() + dy, h) * w + at(x.floor() + dx, w)];
        for (sum, part) in out.iter_mut().zip(texel.to_array()) {
            *sum += weight * f32::from(part);
        }
    }
    out
}

/// A connected game with the values of a usual save.
pub(super) fn demo(engine: EngineKind, title: &str, scripts: Scripts) -> Trainer {
    let mut trainer = Trainer::new(None);
    trainer.scanning = None;
    let game = Game {
        root: PathBuf::from("/games").join(title),
        executable: Some(PathBuf::from("/games").join(title).join("Game.exe")),
        engine,
        has_anticheat: false,
        scripts,
    };
    trainer.quick = Quick::new(&game, title.into());
    trainer.game = Some(game);
    trainer.session = Some(Session::test());
    if engine.memory_beside() {
        trainer.ram = ram::Ram::test();
    }
    let mut state = trainer.state.lock().unwrap();
    state.gold = 48_250;
    for (id, name, level) in [(1, "Reid", 24), (2, "Priscilla", 22), (3, "Gale", 23)] {
        let actor = Actor {
            name: name.into(),
            level,
            hp: 1_240,
            mp: 312,
            exp: 48_210,
            sp: None,
            stats: vec![1_400, 350, 88, 74, 91, 66, 52, 40],
        };
        state.actors.insert(id, actor);
    }
    let items = "Potion,High Potion,Elixir,Antidote,Iron Key,Bomb,Phoenix Feather,Tent";
    for (id, name) in (1..).zip(items.split(',')) {
        let item = Named {
            name: name.into(),
            value: id * 3 % 17,
            read_only: false,
        };
        state.items.insert(id, item);
    }
    let variables = [
        ("Chapter", serde_json::json!(4)),
        ("Priscilla Affection", serde_json::json!(35)),
        ("Reputation", serde_json::json!(1_200)),
        ("Player Name", serde_json::json!("Reid")),
        ("Party Order", serde_json::json!([1, 3, 2])),
        ("Playtime", serde_json::json!(512.5)),
        ("Door Open", serde_json::json!(true)),
    ];
    for (id, (name, value)) in (1..).zip(variables) {
        if !value.is_array() {
            let key = name.to_lowercase().replace(' ', "_");
            state.store.insert(key, value.clone());
        }
        state.variables.insert(
            id,
            Named {
                name: name.into(),
                value,
                read_only: false,
            },
        );
    }
    for (id, name, kind, value) in [
        (1, "gold", "Int", "48250"),
        (2, "health", "Float", "86.5"),
        (3, "affection", "Int", "35"),
        (4, "isInvincible", "Bool", "false"),
        (5, "playerName", "String", "Reid"),
        (6, "stamina", "Byte", "100"),
    ] {
        for group in ["global", "field", "match"] {
            state.unity.rows.push(UnityRow {
                id: format!("{id}"),
                group: group.into(),
                owner: "Player".into(),
                class_name: "PlayerStats".into(),
                instance: 1,
                name: name.into(),
                kind: kind.into(),
                value: value.into(),
                previous: Some("40".into()),
                gone: false,
                fixed: String::new(),
                widget: false,
            });
        }
    }
    state.unity.scale = 1.;
    state.unity.speed_available = true;
    state.unity.matches = 6;
    if matches!(engine, EngineKind::Unity(_) | EngineKind::Unreal) {
        state.unity.scan = Some(crate::scan::Report {
            engine: "Unity Mono".into(),
            run: "4f1c".into(),
            generation: 2,
            time: 1_760_000_000,
            objects: 1,
            ..Default::default()
        });
    }
    drop(state);
    trainer
}

type Textures = std::collections::HashMap<egui::TextureId, egui::ColorImage>;

/// Clicks a text and draws the result, `size` in points.
fn shot(
    ctx: &egui::Context,
    trainer: &mut Trainer,
    size: egui::Vec2,
    scale: f32,
    clicks: &[&str],
) -> egui::ColorImage {
    let (shapes, textures) = shapes(ctx, trainer, size, scale, clicks);
    let pixels = [(size.x * scale) as usize, (size.y * scale) as usize];
    paint(&ctx.tessellate(shapes, scale), &textures, pixels, scale)
}

fn shapes(
    ctx: &egui::Context,
    trainer: &mut Trainer,
    size: egui::Vec2,
    scale: f32,
    clicks: &[&str],
) -> (Vec<egui::epaint::ClippedShape>, Textures) {
    let mut textures = Textures::new();
    let mut events = Vec::new();
    let mut clicks = clicks.iter();
    ctx.set_pixels_per_point(scale);
    // The first frames only measure, and the last ones have no pointer.
    let mut last = 0;
    for step in 0.. {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events: std::mem::take(&mut events),
            ..Default::default()
        };
        let output = ctx.run(input, |ctx| trainer.render(ctx));
        for (id, delta) in output.textures_delta.set {
            let egui::ImageData::Color(part) = delta.image;
            let Some([left, top]) = delta.pos else {
                textures.insert(id, (*part).clone());
                continue;
            };
            // Sent to an earlier call.
            let Some(whole) = textures.get_mut(&id) else {
                continue;
            };
            for (y, row) in part.pixels.chunks(part.size[0]).enumerate() {
                let start = (top + y) * whole.size[0] + left;
                whole.pixels[start..start + row.len()].copy_from_slice(row);
            }
        }
        // What a click opens is drawn one frame later.
        if step < 2 || step % 2 == 1 || last > 0 && step < last {
            continue;
        }
        let next = clicks.next();
        if next.is_none() && last == 0 {
            events.push(egui::Event::PointerGone);
            last = step + 2;
            continue;
        }
        let Some(title) = next else {
            return (output.shapes, textures);
        };
        let place = output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text)
                if text.galley.text() == *title
                    || title.ends_with('(') && text.galley.text().starts_with(title) =>
            {
                Some(text.galley.rect.translate(text.pos.to_vec2()).center())
            }
            _ => None,
        });
        let pos = place.unwrap_or_else(|| panic!("no {title}"));
        for pressed in [true, false] {
            events.push(egui::Event::PointerMoved(pos));
            events.push(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            });
        }
    }
    unreachable!()
}

const GODOT: EngineKind = EngineKind::Godot {
    major: 4,
    csharp: false,
};

const RAM: &str = "Process RAM (Deep Scan)";

/// The properties and the memory of an Unreal game are searched, pinned and
/// locked apart from each other, and share the Quick tab.
#[test]
fn unreal_games_have_two_searches() {
    let ctx = egui::Context::default();
    let mut trainer = demo(EngineKind::Unreal, "Star Voyage", Scripts::Unreal);
    trainer.install_style(&ctx);
    let click = |trainer: &mut Trainer, title: &str| {
        let texts = deck_frame(&ctx, trainer, None);
        let place = texts
            .iter()
            .find(|(text, _)| text == title)
            .or_else(|| texts.iter().find(|(text, _)| text.starts_with(title)));
        let place = place.unwrap_or_else(|| panic!("no {title} in {texts:?}")).1;
        let texts = deck_frame(&ctx, trainer, Some(place.center()));
        texts.into_iter().map(|(text, _)| text).collect::<Vec<_>>()
    };
    let has = |texts: &[String], text: &str| texts.iter().any(|t| t.contains(text));
    let texts = click(&mut trainer, "Search by Value");
    assert!(has(&texts, "PlayerStats") && has(&texts, "gold") && !has(&texts, "7FF61234ABC0"));
    click(&mut trainer, "☆");
    click(&mut trainer, "🔒");
    let texts = click(&mut trainer, RAM);
    assert!(has(&texts, "7FF61234ABC0") && !has(&texts, "PlayerStats"));
    assert!(has(&texts, "All (i32 + i64 + f32 + f64)"));
    click(&mut trainer, "☆");
    let texts = click(&mut trainer, "🔒");
    assert!(has(&texts, "Unlock All (2)"));
    assert_eq!(trainer.state.lock().unwrap().held.locks.len(), 1);
    {
        let held = &trainer.ram.state.lock().unwrap().held;
        assert_eq!((held.locks.len(), held.outbox.len()), (1, 1));
        assert!(held.followed.is_empty());
    }
    // One entry by name and one by address, which the end of the process frees.
    let texts = click(&mut trainer, "★ Quick (2)");
    assert!(has(&texts, "PlayerStats.gold") && has(&texts, "7FF61234ABC0 · i32"));
    assert!(has(&texts, "Unbind"));
    let texts = click(&mut trainer, "🔓 Unlock All (2)");
    assert!(!has(&texts, "Unlock All ("));
    trainer.ram.close();
    trainer.quick.unbind();
    let texts = click(&mut trainer, "★ Quick (2)");
    assert!(has(&texts, "Saved name") && has(&texts, "Not bound yet"));

    // Without the bridge, the memory can still be chosen.
    let mut trainer = demo(EngineKind::Unreal, "Star Voyage", Scripts::Unreal);
    trainer.session = Some(Session::waiting());
    let texts = click(&mut trainer, "Search by Value");
    assert!(has(&texts, "Connect to an Unreal game"));
    assert!(has(&click(&mut trainer, RAM), "7FF61234ABC0"));
    trainer.disconnect();
    let texts = click(&mut trainer, "Search by Value");
    assert!(!has(&texts, RAM) && !has(&texts, "7FF61234ABC0"));
}

/// The results of a scan: a table if there is room, and what became of a value.
#[test]
fn results_show_what_changed_and_what_is_gone() {
    let unity = EngineKind::Unity(UnityBackend::Il2Cpp);
    let ctx = egui::Context::default();
    let mut trainer = demo(unity, "Star Voyage", Scripts::Unity);
    trainer.install_style(&ctx);
    let texts = |trainer: &mut Trainer, width: f32, clicks: &[&str]| {
        let size = egui::vec2(width, 860.);
        let (shapes, _) = shapes(&ctx, trainer, size, 1., clicks);
        let texts = shapes.into_iter().filter_map(|s| match s.shape {
            egui::Shape::Text(text) if s.clip_rect.is_positive() => {
                Some((text.galley.text().to_owned(), text.pos))
            }
            _ => None,
        });
        texts.collect::<Vec<_>>()
    };
    let wide = texts(&mut trainer, 1280., &["Search by Value"]);
    let place = |title: &str| {
        // "Field" is also the hint of a text field above the table.
        let mut found = wide.iter().filter(|(text, _)| text == title);
        let last = if title == "Field" {
            found.nth(1)
        } else {
            found.next()
        };
        last.unwrap_or_else(|| panic!("no {title} in {wide:?}")).1
    };
    let titles = ["Object", "Class", "Field", "Type", "Previous", "Current"];
    let cells = ["Player #1", "PlayerStats", "gold", "Int", "40", "48250"];
    for (title, cell) in titles.into_iter().zip(cells) {
        let (title, cell) = (place(title), place(cell));
        // The number is behind the button that lowers it.
        let shift = cell.x - title.x;
        assert!((0. ..50.).contains(&shift) && title.y < cell.y, "{wide:?}");
    }
    assert!(titles.is_sorted_by(|a, b| place(a).x < place(b).x));

    // The object of the money was destroyed.
    let locks = |texts: &[(String, egui::Pos2)]| texts.iter().filter(|t| t.0 == "🔒").count();
    let before = locks(&wide);
    for row in &mut trainer.state.lock().unwrap().unity.rows {
        row.gone = row.name == "gold" && row.group == "match";
    }
    for width in [1280., 700., 411.] {
        let texts = texts(&mut trainer, width, &[]);
        let has = |text: &str| texts.iter().any(|t| t.0 == text);
        let previous = if width > 1000. { "40" } else { "Previous: 40" };
        assert!(has("Gone") && has(previous) && !has("48250"), "{texts:?}");
        assert_eq!(has("Previous"), width > 1000.);
        if width > 1000. {
            assert_eq!(locks(&texts), before - 1);
        }
    }
}

/// A pinned address turns into the path by which it is found again, with its
/// lock, and is opened by itself in the next session.
#[test]
fn pinned_addresses_become_lasting_paths() {
    use crate::state::{LockKey, MATCH, PATH, RouteState};
    const PATHS: &str = "memory:Int:7|8520>100*ac0>[3:1/60]8>10";
    let ctx = egui::Context::default();
    let mut trainer = demo(EngineKind::Unreal, "Star Voyage", Scripts::Unreal);
    trainer.install_style(&ctx);
    let has = |texts: &[(String, egui::Rect)], text: &str| texts.iter().any(|t| t.0.contains(text));
    let click = |trainer: &mut Trainer, title: &str| {
        let texts = deck_frame(&ctx, trainer, None);
        let place = texts.iter().find(|(text, _)| text.starts_with(title));
        let place = place.unwrap_or_else(|| panic!("no {title} in {texts:?}")).1;
        deck_frame(&ctx, trainer, Some(place.center()))
    };
    click(&mut trainer, "Search by Value");
    click(&mut trainer, RAM);
    click(&mut trainer, "☆");
    click(&mut trainer, "🔒");
    let row = trainer.ram.state.lock().unwrap().unity.rows[0].clone();
    let route = |trainer: &Trainer, state: RouteState| {
        let data = &mut trainer.ram.state.lock().unwrap().unity;
        data.routes.insert(row.id.clone(), state);
    };
    route(&trainer, RouteState::Searching(40));
    let texts = click(&mut trainer, "★ Quick (1)");
    assert!(has(&texts, "finding a lasting path… 40%") && !has(&texts, "↻"));
    route(&trainer, RouteState::Missing);
    let texts = deck_frame(&ctx, &mut trainer, None);
    assert!(has(&texts, "only until the game closes"));
    trainer.ram.state.lock().unwrap().held.outbox.clear();
    click(&mut trainer, "↻");
    {
        let held = &trainer.ram.state.lock().unwrap().held;
        let sent = serde_json::to_value(&held.outbox).unwrap();
        assert_eq!(
            (&sent[0]["action"], &sent[0]["id"]),
            (&"route".into(), &row.id.clone().into())
        );
    }

    route(&trainer, RouteState::Found(PATHS.into()));
    trainer.ram.state.lock().unwrap().held.outbox.clear();
    deck_frame(&ctx, &mut trainer, None);
    assert_eq!(trainer.quick.paths(), [PATHS]);
    let own = LockKey::Unity(PATH.into(), PATHS.into());
    {
        let state = &mut *trainer.ram.state.lock().unwrap();
        assert!(state.held.followed[PATHS].pinned && state.held.locks.contains_key(&own));
        let old = LockKey::Unity(MATCH.into(), row.id.clone());
        assert!(!state.held.locks.contains_key(&old));
        let sent = serde_json::to_value(&state.held.outbox).unwrap();
        assert_eq!(
            (&sent[0]["action"], &sent[0]["value"]),
            (&"pin".into(), &"false".into())
        );
        // The answer of the engine.
        state.unity.routes.clear();
        state.unity.rows.push(UnityRow {
            id: PATHS.into(),
            group: PATH.into(),
            ..row.clone()
        });
    }
    let texts = deck_frame(&ctx, &mut trainer, None);
    assert!(
        has(&texts, "7FF61234ABC0 · i32 · lasting path"),
        "{texts:?}"
    );
    // The buttons fit beside the larger amounts for money as well.
    trainer.quick.name_first("Gold");
    let texts = deck_frame(&ctx, &mut trainer, None);
    assert!(has(&texts, "+10,000"));
    let unbind = texts.iter().find(|(text, _)| text == "Unbind").unwrap().1;
    assert!(unbind.right() < 1280. / DECK_ZOOM - 8., "{unbind:?}");
    // The result of the scan is the same value: pinned and locked.
    let texts = click(&mut trainer, "Search by Value");
    assert!(has(&texts, "7FF61234ABC0") && has(&texts, "Unlock All (1)"));
    assert!(!has(&texts, "☆"));
    click(&mut trainer, "🔓 Unlock All (1)");
    assert!(trainer.ram.state.lock().unwrap().held.locks.is_empty());

    // The game ends and starts again. Only what has a path is still there, and
    // it is not locked before the user has seen it.
    trainer.disconnect();
    assert_eq!(trainer.quick.paths(), [PATHS]);
    let texts = click(&mut trainer, "★ Quick (1)");
    assert!(has(&texts, "Memory · i32 · lasting path"));
    trainer.ram = ram::Ram::test();
    trainer.session = Some(Session::test());
    trainer.quick.restore(&trainer.state, false);
    assert!(trainer.state.lock().unwrap().held.followed.is_empty());
    trainer.quick.restore(&trainer.ram.state, true);
    {
        let state = &mut *trainer.ram.state.lock().unwrap();
        assert!(state.held.followed[PATHS].pinned && state.held.locks.is_empty());
        state
            .unity
            .routes
            .insert(PATHS.into(), RouteState::Outdated);
    }
    let texts = deck_frame(&ctx, &mut trainer, None);
    assert!(has(&texts, "The game was updated"));
    let texts = click(&mut trainer, "Unbind");
    assert!(has(&texts, "Saved name") && trainer.quick.paths().is_empty());
    assert!(trainer.ram.state.lock().unwrap().held.followed.is_empty());
}

/// A name, the game, and what to click to get there.
type Screen = (&'static str, EngineKind, Scripts, &'static [&'static str]);

fn screens() -> Vec<Screen> {
    let mv = EngineKind::RpgMaker(Engine::MV);
    let unity = EngineKind::Unity(UnityBackend::Mono);
    let godot = GODOT;
    let plugins = Scripts::Plugins {
        registry: "/games/Star Voyage/www/js/plugins.js".into(),
        directory: "/games/Star Voyage/www/js/plugins".into(),
    };
    vec![
        ("party", mv, Scripts::Unavailable, &["Party & Gold", "🔒"]),
        (
            "variables",
            mv,
            Scripts::Unavailable,
            &["Variables", "🔒", "☆"],
        ),
        (
            "scan",
            mv,
            Scripts::Unavailable,
            &["Search by Value", "Unknown Initial Value"],
        ),
        (
            "renpy",
            EngineKind::RenPy,
            Scripts::Unavailable,
            &["Store Variables", "🔒"],
        ),
        (
            "renpy-all",
            EngineKind::RenPy,
            Scripts::Unavailable,
            &["All Variables", "hero"],
        ),
        (
            "renpy-found",
            EngineKind::RenPy,
            Scripts::Unavailable,
            &["All Variables", "🔒"],
        ),
        (
            "renpy-scan",
            EngineKind::RenPy,
            Scripts::Unavailable,
            &["Search by Value", "☆"],
        ),
        (
            "unity",
            unity,
            Scripts::Unity,
            &["Class & Object Inspector", "🔒"],
        ),
        ("unity-scan", unity, Scripts::Unity, &["Search by Value"]),
        ("unity-speed", unity, Scripts::Unity, &["Speed & TimeScale"]),
        (
            "unreal-scan",
            EngineKind::Unreal,
            Scripts::Unreal,
            &["Search by Value"],
        ),
        (
            "unreal-ram",
            EngineKind::Unreal,
            Scripts::Unreal,
            &["Search by Value", RAM, "☆"],
        ),
        ("godot", godot, Scripts::Godot, &["Autoloads & Globals"]),
        (
            "world",
            EngineKind::Unreal,
            Scripts::Unavailable,
            &["World"],
        ),
        (
            "world-actor",
            EngineKind::Unreal,
            Scripts::Unavailable,
            &["World"],
        ),
        (
            "world-functions",
            EngineKind::Unreal,
            Scripts::Unavailable,
            &["World", "Functions (3) · experimental", "Choose"],
        ),
        ("devices", mv, Scripts::Unavailable, &[]),
        (
            "devices-game",
            mv,
            Scripts::Unavailable,
            &["Ways to connect"],
        ),
        ("devices-patch", mv, Scripts::Unavailable, &[]),
        (
            "memory",
            EngineKind::GenericMemory,
            Scripts::Memory,
            &["Search by Value"],
        ),
        (
            "quick",
            mv,
            Scripts::Unavailable,
            &[
                "Party & Gold",
                "☆",
                "Variables",
                "☆",
                "☆",
                "☆",
                "★ Quick (",
                "🔒",
            ],
        ),
        (
            "quick-drawer",
            mv,
            Scripts::Unavailable,
            &[
                "Party & Gold",
                "☆",
                "Variables",
                "☆",
                "☆",
                "★ Quick (",
                "⌨",
                "Press Key…",
            ],
        ),
        ("quick-groups", mv, Scripts::Unavailable, &[]),
        ("quick-groups-menu", mv, Scripts::Unavailable, &["…"]),
        ("quick-groups-drawer", mv, Scripts::Unavailable, &["⌨"]),
        (
            "pointers",
            EngineKind::GenericMemory,
            Scripts::Memory,
            &["Pointer Scan", "Options"],
        ),
        ("lua", EngineKind::GenericMemory, Scripts::Memory, &["Lua"]),
        ("home", mv, plugins, &[]),
        ("home-start", mv, Scripts::Unavailable, &[]),
        ("settings", mv, Scripts::Unavailable, &["Settings"]),
    ]
}

/// More installed games than a list can show.
fn many_games() -> Vec<App> {
    let parts = (1..=20).map(|n| format!("Star Voyage {n}:"));
    parts.flat_map(|title| App::samples(&title)).collect()
}

/// What a screen needs beside the usual values.
fn prepare(name: &str, trainer: &mut Trainer) {
    if name.starts_with("devices") {
        trainer.session = None;
        trainer.game = None;
        trainer.phone_tab = true;
        trainer.phones = phone::Phones::test(name);
    }
    if name.starts_with("quick-groups") {
        trainer
            .quick
            .sort_sample(&mut trainer.state.lock().unwrap());
    }
    if name == "pointers" {
        trainer.wolf.tools.pointers = tools::Pointers::filled();
    }
    if name.starts_with("renpy") {
        let mut state = trainer.state.lock().unwrap();
        state.unity.scan = Some(crate::scan::Report {
            generation: 2,
            objects: 3,
            ..Default::default()
        });
        state.unity.matches = 3;
        state.unity.rows = renpy::samples::rows();
        state.tree = Some(renpy::samples::tree(name == "renpy-found"));
    }
    if !name.starts_with("world") {
        return;
    }
    let part = |number: i64, name: &str, class: &str| Part {
        number,
        name: name.into(),
        class: class.into(),
        level: "PersistentLevel".into(),
    };
    let method = |name: &str, inputs: &[(&str, &str)], problem: &str| Method {
        name: name.into(),
        class: "BP_ThirdPersonCharacter_C".into(),
        inputs: inputs
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect(),
        outputs: vec![("ReturnValue".into(), "Bool".into())],
        problem: problem.into(),
    };
    let actor = part(
        7,
        "BP_ThirdPersonCharacter_C_0",
        "BP_ThirdPersonCharacter_C",
    );
    let mut world = World {
        name: "ThirdPersonExampleMap".into(),
        levels: vec!["PersistentLevel".into()],
        actors: 512,
        matching: 512,
        parts: vec![actor.clone(); 200],
        open: None,
        objects: 61_204,
        access: Access::Calls,
    };
    if name != "world" {
        world.open = Some(Opened {
            part: actor.clone(),
            bases: [
                "BP_ThirdPersonCharacter_C",
                "Character",
                "Pawn",
                "Actor",
                "Object",
            ]
            .map(String::from)
            .into(),
            outer: Some(part(3, "PersistentLevel", "Level")),
            components: (0..7)
                .map(|i| {
                    part(
                        20 + i,
                        "CharacterMovementComponent",
                        "CharacterMovementComponent",
                    )
                })
                .collect(),
            functions: vec![
                method(
                    "K2_SetActorLocation",
                    &[("X", "Double"), ("bSweep", "Bool"), ("Target", "List")],
                    "",
                ),
                method(
                    "ServerMove",
                    &[("X", "Float")],
                    "It belongs to online play.",
                ),
                method("Jump", &[], ""),
            ],
        });
    }
    let mut state = trainer.state.lock().unwrap();
    state.unity.world = Some(world);
    let mut rows = Vec::new();
    for (id, name, kind, value) in [
        ("a", "Health", "Float", "86.5"),
        ("b", "CharacterMovement", "Object", "CharMoveComp"),
        ("c", "RelativeLocation.X", "Double", "-1210.25"),
        ("d", "MovementMode", "Enum", "MOVE_Walking"),
        ("e", "Tag", "Name", "Player"),
        (
            "f",
            "Title",
            "Text",
            "The hero of a rather long story that does not end",
        ),
    ] {
        rows.push(UnityRow {
            id: id.into(),
            group: "world".into(),
            owner: actor.name.clone(),
            class_name: actor.class.clone(),
            instance: 7,
            name: name.into(),
            kind: kind.into(),
            value: value.into(),
            previous: None,
            gone: false,
            fixed: String::new(),
            widget: false,
        });
    }
    state.unity.rows.extend(rows);
}

/// The window above a game on a small and a usual phone, held either way.
#[test]
fn everything_fits_above_a_game() {
    let mut wide = Vec::new();
    for (name, engine, scripts, clicks) in screens() {
        // Android has other settings, and no access to the memory of a game.
        if ["settings", "unreal-ram"].contains(&name) {
            continue;
        }
        for size in [[340., 480.], [370., 685.], [480., 324.], [685., 370.]] {
            let ctx = egui::Context::default();
            let mut trainer = demo(engine, "Star Voyage", scripts.clone());
            prepare(name, &mut trainer);
            trainer.install_style(&ctx);
            shapes(&ctx, &mut trainer, egui::vec2(411., 860.), 2., clicks);
            let (shapes, _) = shapes(&ctx, &mut trainer, size.into(), 2., &[]);
            for shape in shapes {
                let egui::Shape::Rect(rect) = shape.shape else {
                    continue;
                };
                let right = shape.clip_rect.right().min(size[0]);
                let place = rect.rect;
                if place.intersects(shape.clip_rect) && place.right() > right + 1. {
                    wide.push(format!("{name} at {size:?}: {place:?} past {right}"));
                }
            }
        }
    }
    assert!(wide.is_empty(), "{}", wide.join("\n"));
}

#[test]
#[ignore = "draws the screens into the folder UNIVERSALCHEATS_SHOTS, to look at them"]
fn draw_screens() {
    use eframe::icon_data::IconDataExt;
    let folder = PathBuf::from(std::env::var_os("UNIVERSALCHEATS_SHOTS").unwrap());
    let desktop = (egui::vec2(1280., 860.), 1.25, "desktop");
    let deck = (egui::vec2(1280., 800.) / DECK_ZOOM, DECK_ZOOM, "deck");
    let phone = (egui::vec2(411., 860.), 2., "phone");
    let mv = EngineKind::RpgMaker(Engine::MV);
    let unity = EngineKind::Unity(UnityBackend::Mono);
    let godot = GODOT;
    let only = std::env::var("UNIVERSALCHEATS_SHOT").unwrap_or_default();
    for (size, scale, device) in [desktop, deck, phone] {
        for (name, engine, scripts, clicks) in screens() {
            let file = format!("{device}-{name}");
            if !file.contains(&only) {
                continue;
            }
            let ctx = egui::Context::default();
            let mut trainer = demo(engine, "Star Voyage", scripts);
            prepare(name, &mut trainer);
            trainer.install_style(&ctx);
            if name.starts_with("home") || name == "settings" {
                trainer.session = None;
                trainer.library = many_games();
                if name == "home-start" {
                    trainer.game = None;
                } else {
                    trainer.message = "Game exited (exit status: 0).\nLaunch: /games/Star Voyage/Game\nWorking directory: /games/Star Voyage\nExecutable: /games/Star Voyage/Game".into();
                }
                trainer.recent.games = [
                    (mv, "Star Voyage", 2.),
                    (EngineKind::RenPy, "Summer Letters", 1.),
                    (unity, "Hollow Depths", 1.5),
                    (EngineKind::Unreal, "Dragon Sword", 1.),
                    (godot, "Pixel Farm", 3.),
                    (EngineKind::WolfRpg, "Mad Father", 1.),
                    (EngineKind::GenericMemory, "Old Quest", 1.),
                ]
                .map(|(engine, title, speed)| {
                    let path = format!("/games/{title}");
                    let game = serde_json::json!({"path": path, "engine": engine, "title": title, "speed": speed});
                    serde_json::from_value(game).unwrap()
                })
                .into();
            }
            let image = shot(&ctx, &mut trainer, size, scale, clicks);
            let data = egui::IconData {
                width: image.size[0] as u32,
                height: image.size[1] as u32,
                rgba: image.as_raw().to_vec(),
            };
            let file = folder.join(file + ".png");
            std::fs::write(file, data.to_png_bytes().unwrap()).unwrap();
        }
    }
}

/// Beside a game in split screen, or on a phone held sideways.
#[test]
fn low_screens_scroll_to_the_values_and_back() {
    let ctx = egui::Context::default();
    let unity = EngineKind::Unity(UnityBackend::Mono);
    let mut trainer = demo(unity, "Star Voyage", Scripts::Unity);
    trainer.install_style(&ctx);
    let size = egui::vec2(411., 560.);
    shot(&ctx, &mut trainer, size, 1., &["Class & Object Inspector"]);
    let mut texts = |from: [f32; 2], wheel: f32| {
        let mut texts = Vec::new();
        for step in 0..20 {
            let delta = egui::vec2(0., if step == 1 { wheel } else { 0. });
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                events: vec![
                    egui::Event::PointerMoved(from.into()),
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta,
                        modifiers: Default::default(),
                    },
                ],
                ..Default::default()
            };
            let shapes = ctx.run(input, |ctx| trainer.render(ctx)).shapes;
            texts = shapes
                .into_iter()
                .filter_map(|shape| match shape.shape {
                    egui::Shape::Text(text) => {
                        let place = text.galley.rect.translate(text.pos.to_vec2());
                        let seen = shape.clip_rect.contains(place.center());
                        seen.then(|| (text.galley.text().to_owned(), place))
                    }
                    _ => None,
                })
                .collect();
        }
        texts
    };
    let values = |texts: &[(String, egui::Rect)]| {
        let values = texts
            .iter()
            .filter(|(text, _)| text.contains("PlayerStats"));
        values.map(|(_, place)| place.top()).collect::<Vec<_>>()
    };
    // The wheel also scrolls the list if the pointer gets above it.
    let before = texts([200., 215.], 0.);
    assert!(before.iter().any(|(text, _)| text == "Disconnect"));
    let below = texts([200., 215.], -2000.);
    let tops = values(&below);
    assert!(tops.len() >= 3, "{below:?}");
    // There is always something else to pull down again.
    let list = tops.iter().copied().fold(f32::MAX, f32::min);
    let strip = below.iter().map(|(_, place)| place.top());
    let strip = strip.filter(|top| *top > 40. && *top < list).count();
    assert!(strip > 0, "{below:?}");
    let back = texts([200., 215.], 2000.);
    assert!(
        back.iter().any(|(text, _)| text == "Disconnect"),
        "{back:?}"
    );
}

/// Android tells more about the connection while a game pauses, and it does so
/// as soon as the keyboard opens.
#[test]
fn new_rows_above_the_page_leave_the_text_field_alone() {
    let ctx = egui::Context::default();
    let unity = EngineKind::Unity(UnityBackend::Mono);
    let mut trainer = demo(unity, "Star Voyage", Scripts::Unity);
    trainer.install_style(&ctx);
    let size = egui::vec2(370., 685.);
    let clicks = ["Search by Value", "100, 25.5, true or a name"];
    shot(&ctx, &mut trainer, size, 1., &clicks);
    let field = ctx.memory(|m| m.focused());
    assert!(field.is_some());
    trainer.show_settings = true;
    for _ in 0..3 {
        let _ = ctx.run(Default::default(), |ctx| trainer.render(ctx));
    }
    assert_eq!(ctx.memory(|m| m.focused()), field);
}
