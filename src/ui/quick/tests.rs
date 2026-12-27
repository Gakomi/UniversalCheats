//! Moves pinned values around and presses their shortcuts.
use super::{
    super::{
        Trainer,
        tests::{deck_frame, demo},
    },
    hotkeys::{Recent, default_step, stepped},
    *,
};
use crate::{
    config::{KeyCombo, Press, parse_step},
    detector::{Engine, Scripts},
    ui::DECK_ZOOM,
};
use egui::{Event, Pos2, Rect};
use serde_json::json;
mod groups;

const MV: EngineKind = EngineKind::RpgMaker(Engine::MV);

/// A game whose list has these variables of the demo, saved in `folder`.
fn pinned(folder: &std::path::Path, ids: &[u32]) -> (egui::Context, Trainer) {
    let ctx = egui::Context::default();
    let mut trainer = demo(MV, "Star Voyage", Scripts::Unavailable);
    trainer.install_style(&ctx);
    let quick = &mut trainer.quick;
    quick.list = saved(folder);
    let keys = ids.iter().map(|id| LockKey::Variable(*id));
    quick.list.entries = keys.map(QuickEntry::new).collect();
    quick.open = true;
    (ctx, trainer)
}

fn order(list: &QuickList) -> Vec<u32> {
    let ids = list.entries.iter().map(|entry| match entry.key {
        LockKey::Variable(id) => id,
        _ => 0,
    });
    ids.collect()
}

/// The list in the file.
fn saved(folder: &std::path::Path) -> QuickList {
    QuickList::open_in(Some(folder.into()), "Engine", "Game").0
}

/// One frame with these events. Returns the visible texts with their places.
fn frame(ctx: &egui::Context, trainer: &mut Trainer, events: Vec<Event>) -> Vec<(String, Rect)> {
    let size = egui::vec2(1280., 800.) / DECK_ZOOM;
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
        events,
        ..Default::default()
    };
    let shapes = ctx.run(input, |ctx| trainer.render(ctx)).shapes;
    let texts = shapes.into_iter().filter_map(|shape| match shape.shape {
        egui::Shape::Text(text) => {
            let place = text.galley.rect.translate(text.pos.to_vec2());
            let seen = shape.clip_rect.contains(place.center());
            seen.then(|| (text.galley.text().to_owned(), place))
        }
        _ => None,
    });
    texts.collect()
}

fn button(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    }
}

/// The handle of the row that shows this variable.
fn grip(texts: &[(String, Rect)], id: u32) -> Pos2 {
    let stars = texts.iter().filter(|(text, _)| text == "★");
    let name = format!("Variable #{id:04}");
    let row = texts.iter().find(|(text, _)| text.starts_with(&name));
    let row = row.unwrap_or_else(|| panic!("no {name} in {texts:?}")).1;
    let star = stars.map(|(_, place)| place.center());
    let star = star.min_by_key(|star| (star.y - row.center().y).abs() as i32);
    let y = star.unwrap().y;
    let mut locks = texts.iter().filter(|(text, _)| text == "🔒");
    let lock = locks.find(|(_, place)| (place.center().y - y).abs() < 6.);
    egui::pos2(lock.unwrap().1.left() - 24., y)
}

fn click(ctx: &egui::Context, trainer: &mut Trainer, title: &str) -> Vec<(String, Rect)> {
    let texts = deck_frame(ctx, trainer, None);
    let place = texts.iter().find(|(text, _)| text == title);
    let place = place.unwrap_or_else(|| panic!("no {title} in {texts:?}")).1;
    deck_frame(ctx, trainer, Some(place.center()))
}

fn has(texts: &[(String, Rect)], text: &str) -> bool {
    texts.iter().any(|(t, _)| t.contains(text))
}

#[test]
fn values_are_dragged_to_another_place() {
    let temp = tempfile::tempdir().unwrap();
    let (ctx, mut trainer) = pinned(temp.path(), &[1, 2, 3, 6]);
    trainer.quick.save();
    let touch = |phase, pos| Event::Touch {
        device_id: egui::TouchDeviceId(1),
        id: egui::TouchId(1),
        phase,
        pos,
        force: None,
    };
    use egui::TouchPhase::{End, Move, Start};
    for fingers in [false, true] {
        trainer.quick.list.entries.sort_by_key(|e| match e.key {
            LockKey::Variable(id) => id,
            _ => 0,
        });
        for (from, to, below, expected) in [
            (1, 3, true, [2, 3, 1, 6]),
            (6, 2, false, [6, 2, 3, 1]),
            // Back to its own place, and past the end.
            (3, 3, false, [6, 2, 3, 1]),
            (6, 1, true, [2, 3, 1, 6]),
        ] {
            let texts = deck_frame(&ctx, &mut trainer, None);
            let start = grip(&texts, from);
            let end = grip(&texts, to) + egui::vec2(60., if below { 12. } else { -12. });
            let mut down = vec![Event::PointerMoved(start), button(start, true)];
            let mut up = vec![button(end, false)];
            if fingers {
                // What egui-winit sends for the first finger.
                down.insert(0, touch(Start, start));
                up.insert(0, touch(End, end));
                up.push(Event::PointerGone);
            }
            let step = |trainer: &mut Trainer, events| frame(&ctx, trainer, events);
            step(&mut trainer, down);
            for part in 1..=6 {
                let pos = start + (end - start) * (part as f32 / 6.);
                let mut events = vec![Event::PointerMoved(pos)];
                if fingers {
                    events.insert(0, touch(Move, pos));
                }
                step(&mut trainer, events);
            }
            assert!(egui::DragAndDrop::has_payload_of_type::<Lifted>(&ctx));
            // The row follows the pointer, and is drawn once.
            let texts = step(&mut trainer, vec![]);
            assert_eq!(texts.iter().filter(|(text, _)| text == "★").count(), 4);
            assert!((grip(&texts, from).y - end.y).abs() < 6.);
            step(&mut trainer, up);
            assert_eq!(order(&trainer.quick.list), expected, "{from} {fingers}");
            assert_eq!(order(&saved(temp.path())), expected);
            assert!(!egui::DragAndDrop::has_any_payload(&ctx));
            step(&mut trainer, vec![]);
        }
    }

    // Escape cancels it, and so does a list that changes meanwhile.
    for escape in [true, false] {
        let texts = deck_frame(&ctx, &mut trainer, None);
        let (start, end) = (grip(&texts, 2), grip(&texts, 6) + egui::vec2(0., 12.));
        let down = vec![Event::PointerMoved(start), button(start, true)];
        frame(&ctx, &mut trainer, down);
        frame(&ctx, &mut trainer, vec![Event::PointerMoved(end)]);
        assert!(egui::DragAndDrop::has_any_payload(&ctx));
        let key = Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        };
        if !escape {
            trainer.quick.push(QuickEntry::new(LockKey::Variable(4)));
        }
        let events = if escape { vec![key] } else { vec![] };
        frame(&ctx, &mut trainer, events);
        frame(&ctx, &mut trainer, vec![button(end, false)]);
        assert_eq!(order(&trainer.quick.list)[..4], [2, 3, 1, 6]);
    }

    // It stays in the hand outside of the window.
    let lift = |trainer: &mut Trainer| {
        let texts = deck_frame(&ctx, trainer, None);
        let (start, end) = (grip(&texts, 2), grip(&texts, 1) + egui::vec2(0., 12.));
        let down = vec![Event::PointerMoved(start), button(start, true)];
        frame(&ctx, trainer, down);
        frame(&ctx, trainer, vec![Event::PointerMoved(end)]);
        frame(&ctx, trainer, vec![Event::PointerGone]);
        let texts = frame(&ctx, trainer, vec![]);
        assert!((grip(&texts, 2).y - end.y).abs() < 6.);
        (start, end)
    };
    let (_, end) = lift(&mut trainer);
    frame(&ctx, &mut trainer, vec![button(end, false)]);
    assert_eq!(order(&trainer.quick.list)[..4], [3, 1, 2, 6]);

    // The system can take a finger away. The next touch does not drop the value.
    let (start, _) = lift(&mut trainer);
    let tap = start - egui::vec2(0., 90.);
    let down = vec![Event::PointerMoved(tap), button(tap, true)];
    frame(&ctx, &mut trainer, down);
    assert!(!egui::DragAndDrop::has_any_payload(&ctx));
    frame(&ctx, &mut trainer, vec![button(tap, false)]);
    assert_eq!(order(&trainer.quick.list)[..4], [3, 1, 2, 6]);
}

/// A long list moves on while a value is held at its edge.
#[test]
fn long_lists_scroll_under_a_dragged_value() {
    let temp = tempfile::tempdir().unwrap();
    let ids: Vec<_> = (1..=60).collect();
    let (ctx, mut trainer) = pinned(temp.path(), &ids);
    let texts = deck_frame(&ctx, &mut trainer, None);
    assert!(!has(&texts, "Variable #0060"));
    let start = grip(&texts, 1);
    let end = egui::pos2(start.x, 800. / DECK_ZOOM - 14.);
    let down = vec![Event::PointerMoved(start), button(start, true)];
    frame(&ctx, &mut trainer, down);
    frame(&ctx, &mut trainer, vec![Event::PointerMoved(end)]);
    let mut frames = 0;
    while !has(&frame(&ctx, &mut trainer, vec![]), "Variable #0060") {
        frames += 1;
        assert!(frames < 2_000);
    }
    for _ in 0..40 {
        frame(&ctx, &mut trainer, vec![]);
    }
    frame(&ctx, &mut trainer, vec![button(end, false)]);
    assert_eq!(order(&trainer.quick.list).last(), Some(&1));
    assert_eq!(order(&saved(temp.path())).last(), Some(&1));
}

/// The drawer belongs to its value, wherever that goes.
#[test]
fn the_drawer_follows_its_value() {
    let mut quick = Quick::default();
    let ids = [1, 2, 3, 4, 5];
    for index in 0..ids.len() {
        for gap in 0..=ids.len() {
            for open in 0..ids.len() {
                quick.list.entries = ids.map(|id| QuickEntry::new(LockKey::Variable(id))).into();
                quick.drawer = Some(open);
                let before = (gap < ids.len()).then_some(Node::Entry(gap));
                quick.place(Node::Entry(index), None, before);
                assert_eq!(order(&quick.list)[quick.drawer.unwrap()], ids[open]);
                let moved = quick.list.entries.len();
                assert_eq!(moved, ids.len());
            }
        }
    }
    quick.drawer = Some(2);
    let own = order(&quick.list)[2];
    quick.take(0);
    assert_eq!(order(&quick.list)[quick.drawer.unwrap()], own);
    quick.take(1);
    assert_eq!(quick.drawer, None);
}

#[test]
fn an_earlier_export_is_only_replaced_when_asked() {
    let temp = tempfile::tempdir().unwrap();
    let (ctx, mut trainer) = pinned(temp.path(), &[1, 2]);
    let folder = temp.path().join("shared");
    trainer.quick.title = "Voyage".into();
    trainer.quick.share.folder = Some(folder.clone());
    // The files with the names of their values.
    let files = || {
        let files = std::fs::read_dir(&folder).unwrap().map(|file| {
            let file = file.unwrap().path();
            let list = crate::config::import_list(MV, &file).unwrap();
            let label = list.entries[0].label.clone();
            (
                file.file_name().unwrap().to_str().unwrap().to_owned(),
                label,
            )
        });
        let mut files: Vec<_> = files.collect();
        files.sort();
        files
    };
    let file = |name: &str, label: &str| (name.to_owned(), label.to_owned());
    let step = |trainer: &mut Trainer, label: &str, titles: &[&str]| {
        trainer.quick.list.entries[0].label = label.into();
        for title in titles {
            click(&ctx, trainer, title);
        }
        deck_frame(&ctx, trainer, None)
    };
    let export = "Export Quick List";
    // Nothing to ask about yet.
    let texts = step(&mut trainer, "one", &[export]);
    assert!(has(&texts, "Exported to ") && !has(&texts, "already exists"));
    assert_eq!(files(), [file("Voyage.json", "one")]);
    // Asking changes nothing.
    let texts = step(&mut trainer, "two", &[export]);
    assert!(has(&texts, "Voyage.json already exists.") && !has(&texts, "Exported"));
    let texts = step(&mut trainer, "two", &["Cancel"]);
    assert!(!has(&texts, "already exists"));
    assert_eq!(files(), [file("Voyage.json", "one")]);

    let texts = step(&mut trainer, "three", &[export, "Overwrite"]);
    assert!(has(&texts, "Exported over ") && !has(&texts, "already exists"));
    assert_eq!(files(), [file("Voyage.json", "three")]);

    let old = std::fs::File::options()
        .write(true)
        .open(folder.join("Voyage.json"))
        .unwrap();
    old.set_modified(std::time::SystemTime::UNIX_EPOCH).unwrap();
    let texts = step(&mut trainer, "four", &[export, "New File"]);
    assert!(has(&texts, "Exported to ") && !has(&texts, "already exists"));
    let both = [
        file("Voyage (2).json", "four"),
        file("Voyage.json", "three"),
    ];
    assert_eq!(files(), both);
    // The last one is meant from now on.
    let texts = step(&mut trainer, "five", &[export]);
    assert!(has(&texts, "Voyage (2).json already exists."));
    // Importing ends the question, and so does an empty list.
    let texts = step(&mut trainer, "five", &["Import Quick List"]);
    assert!(!has(&texts, "already exists") && has(&texts, "⬆ Up"));
    let texts = step(&mut trainer, "five", &[export]);
    assert!(has(&texts, "already exists") && !has(&texts, "⬆ Up"));
    trainer.quick.list.entries.clear();
    assert!(!has(
        &deck_frame(&ctx, &mut trainer, None),
        "already exists"
    ));
    assert_eq!(files(), both);
}

/// A window of the system would open below the overlay.
#[test]
fn a_file_to_import_is_found_inside_the_overlay() {
    let temp = tempfile::tempdir().unwrap();
    let (ctx, mut trainer) = pinned(temp.path(), &[1, 2]);
    let shared = temp.path().join("shared");
    let friend = temp.path().join("friend");
    std::fs::create_dir_all(&shared).unwrap();
    std::fs::create_dir_all(&friend).unwrap();
    let text = crate::config::export_list(MV, "Voyage", &trainer.quick.list).unwrap();
    std::fs::write(friend.join("Voyage.json"), text).unwrap();
    std::fs::write(friend.join("broken.json"), "{}").unwrap();
    trainer.quick.share.folder = Some(shared);
    trainer.quick.list.entries.truncate(1);
    for title in ["Import Quick List", "⬆ Up", "🗀  friend"] {
        click(&ctx, &mut trainer, title);
    }
    // The wrong file can be followed by another one.
    click(&ctx, &mut trainer, "🗋  broken.json");
    assert_eq!(order(&trainer.quick.list), [1]);
    let texts = deck_frame(&ctx, &mut trainer, None);
    assert!(has(&texts, "Voyage.json") && !has(&texts, "Imported"));
    click(&ctx, &mut trainer, "🗋  Voyage.json");
    assert_eq!(order(&trainer.quick.list), [1, 2]);
    let texts = deck_frame(&ctx, &mut trainer, None);
    assert!(!has(&texts, "⬆ Up"));
}

#[test]
fn values_count_by_their_step() {
    let step = |text: &str| parse_step(text).unwrap();
    let variable = |value: Value| Edit::Variable { id: 1, value };
    let unity = |kind: &str, value: &str| command("path", "A.b", kind, value.into());
    let gold = |value| Edit::Gold { value };
    let item = |value| Edit::Item { id: 1, value };
    for (now, by, up, next) in [
        (gold(250), "100", true, Some(gold(350))),
        (gold(250), "100", false, Some(gold(150))),
        // The limits of a type are not passed.
        (gold(50), "100", false, Some(gold(0))),
        (item(4), "10", false, Some(item(0))),
        (unity("Byte", "250"), "10", true, Some(unity("Byte", "255"))),
        (
            unity("Int", "2147483640"),
            "100",
            true,
            Some(unity("Int", "2147483647")),
        ),
        (unity("Int", "-5"), "10", false, Some(unity("Int", "-15"))),
        (gold(50), "0.5", true, None),
        (unity("Int", "5"), "0.5", true, None),
        (variable(json!(35)), "10", true, Some(variable(json!(45)))),
        (
            variable(json!(35)),
            "0.5",
            true,
            Some(variable(json!(35.5))),
        ),
        (variable(json!(-5)), "10", false, Some(variable(json!(-15)))),
        (
            unity("Float", "86.5"),
            "10",
            false,
            Some(unity("Float", "76.5")),
        ),
        // No digits that nobody typed.
        (
            unity("Float", "0.1"),
            "0.2",
            true,
            Some(unity("Float", "0.3")),
        ),
        (
            unity("Double", "0.1"),
            "0.2",
            true,
            Some(unity("Double", "0.3")),
        ),
    ] {
        assert_eq!(stepped(&now, &step(by), up), next, "{now:?} {by}");
    }
    for (now, name, by) in [
        (gold(0), "", 100),
        (variable(json!(5_000)), "Reputation", 100),
        (variable(json!(500)), "Reputation", 10),
        (variable(json!(35)), "Affection", 1),
        (variable(json!(5_000)), "Affection", 10),
        (unity("Float", "0.5"), "", 1),
    ] {
        assert_eq!(default_step(&now, name), by.into(), "{now:?}");
    }
}

/// Presses come faster than the game answers.
#[test]
fn quick_presses_add_up() {
    let gold = |value| Edit::Gold { value };
    let mut recent = Recent::default();
    let mut game = 100;
    for expected in [110, 120, 130] {
        let base = recent.base(&gold(game));
        let next = stepped(&base, &10.into(), true).unwrap();
        assert_eq!(next, gold(expected));
        recent.note(gold(game), next);
    }
    // It reports one after the other.
    for late in [110, 120, 130] {
        assert_eq!(recent.base(&gold(late)), gold(130));
    }
    recent.note(gold(130), gold(140));
    assert_eq!(recent.base(&gold(130)), gold(140));
    // Something was bought meanwhile.
    game = 90;
    assert_eq!(recent.base(&gold(game)), gold(game));
}

#[test]
fn shortcuts_lock_and_count() {
    let temp = tempfile::tempdir().unwrap();
    let (ctx, mut trainer) = pinned(temp.path(), &[2, 7]);
    let (session, mut sent) = Session::listening();
    trainer.session = Some(session);
    let entry = LockKey::Variable(2);
    let locked = |trainer: &Trainer| {
        trainer
            .state
            .lock()
            .unwrap()
            .held
            .locks
            .get(&entry)
            .cloned()
    };
    let set = |value: i64| Edit::Variable {
        id: 2,
        value: value.into(),
    };

    // Everything is chosen in the drawer.
    let texts = click(&ctx, &mut trainer, "⌨");
    assert!(has(&texts, "Step Amount") && has(&texts, "Press Controller…"));
    assert_eq!(texts.iter().filter(|(t, _)| t == "Not set").count(), 4);
    let mut chosen = Vec::new();
    for (line, key) in [egui::Key::F6, egui::Key::F7, egui::Key::F9, egui::Key::F8]
        .into_iter()
        .enumerate()
    {
        let texts = deck_frame(&ctx, &mut trainer, None);
        let mut buttons = texts.iter().filter(|(text, _)| text == "Press Key…");
        let place = buttons.nth(line).unwrap().1.center();
        let texts = deck_frame(&ctx, &mut trainer, Some(place));
        assert!(has(&texts, "Press a key… (Esc cancels)"));
        let press = Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        };
        let mut raw = egui::RawInput {
            focused: true,
            events: vec![press],
            ..Default::default()
        };
        trainer.overlay.input(&ctx, &mut raw);
        let texts = deck_frame(&ctx, &mut trainer, None);
        assert!(has(&texts, key.name()) && !has(&texts, "Esc cancels"));
        chosen.push(Press::Key(
            KeyCombo::try_from(key.name().to_owned()).unwrap(),
        ));
    }
    let entries = &trainer.quick.list.entries;
    assert!(entries[0].lock_binding.is(chosen[0]) && entries[0].decrease_binding.is(chosen[2]));
    assert!(entries[0].set_binding.is(chosen[3]));
    assert!(entries[1].bindings().iter().all(|(_, b)| b.is_empty()));
    // It is saved with the next pause.
    std::thread::sleep(std::time::Duration::from_millis(550));
    deck_frame(&ctx, &mut trainer, None);
    let list = saved(temp.path());
    assert_eq!(list.entries, trainer.quick.list.entries);
    assert_eq!(list.entries[0].step_amount, parse_step("1"));

    let mut press = |trainer: &mut Trainer, which: usize| {
        trainer.overlay.pressed.push(chosen[which]);
        let texts = deck_frame(&ctx, trainer, None);
        let sent: Vec<_> = std::iter::from_fn(|| sent.try_recv().ok()).collect();
        let texts: Vec<_> = texts.into_iter().map(|(text, _)| text).collect();
        (texts, sent)
    };
    let says = |texts: &[String], text: &str| assert!(texts.iter().any(|t| t == text), "{texts:?}");
    trainer.quick.list.entries[0].label = "Love".into();
    trainer.quick.list.entries[0].step_amount = parse_step("10");
    let (texts, sent) = press(&mut trainer, 1);
    says(&texts, "Love: 45 (+10)");
    assert_eq!(sent, [serde_json::to_string(&set(45)).unwrap()]);
    assert_eq!(locked(&trainer), None);
    // The game has not answered yet, but both count.
    let (texts, _) = press(&mut trainer, 1);
    says(&texts, "Love: 55 (+10)");
    let (texts, _) = press(&mut trainer, 2);
    says(&texts, "Love: 45 (−10)");
    let (texts, sent) = press(&mut trainer, 0);
    says(&texts, "Locked: Love (45)");
    assert_eq!((locked(&trainer), sent.len()), (Some(set(45)), 0));
    // What is held moves along.
    let (_, sent) = press(&mut trainer, 1);
    assert_eq!((locked(&trainer), sent.len()), (Some(set(55)), 1));
    let (texts, _) = press(&mut trainer, 0);
    says(&texts, "Unlocked: Love");
    assert_eq!(locked(&trainer), None);

    // Set to an amount, whatever it is before.
    let (texts, sent) = press(&mut trainer, 3);
    says(&texts, "No value to set yet: Love");
    assert!(sent.is_empty());
    trainer.quick.list.entries[0].set_value = Some("many".into());
    let (texts, sent) = press(&mut trainer, 3);
    says(&texts, "Love cannot be set to many");
    assert!(sent.is_empty());
    trainer.quick.list.entries[0].set_value = Some(" 500 ".into());
    for _ in 0..2 {
        let (texts, sent) = press(&mut trainer, 3);
        says(&texts, "Set: Love (500)");
        assert_eq!(sent, [serde_json::to_string(&set(500)).unwrap()]);
        assert_eq!(locked(&trainer), None);
    }
    // The next step starts there, and a lock moves along.
    let (texts, _) = press(&mut trainer, 1);
    says(&texts, "Love: 510 (+10)");
    press(&mut trainer, 0);
    assert_eq!(locked(&trainer), Some(set(510)));
    press(&mut trainer, 3);
    assert_eq!(locked(&trainer), Some(set(500)));
    press(&mut trainer, 0);
    assert_eq!(locked(&trainer), None);

    // One key for several values. A switch cannot be counted.
    trainer.quick.list.entries[1].lock_binding = trainer.quick.list.entries[0].lock_binding.clone();
    trainer.quick.list.entries[1].increase_binding =
        trainer.quick.list.entries[0].increase_binding.clone();
    let (texts, _) = press(&mut trainer, 0);
    let both = texts.iter().find(|text| text.starts_with("Locked: Love"));
    assert!(both.unwrap().contains("\nLocked: Variable #0007"));
    let (texts, _) = press(&mut trainer, 1);
    assert!(texts.iter().any(|text| text.contains("Not a number: ")));

    // Nothing happens without a game.
    trainer.session = None;
    let before = trainer.quick.list.entries.clone();
    let (_, sent) = press(&mut trainer, 1);
    assert!(sent.is_empty() && before == trainer.quick.list.entries);
}

#[test]
fn the_drawer_has_a_value_to_set() {
    let temp = tempfile::tempdir().unwrap();
    let (ctx, mut trainer) = pinned(temp.path(), &[3, 7]);
    let (session, mut sent) = Session::listening();
    trainer.session = Some(session);
    click(&ctx, &mut trainer, "⌨");
    // Nothing to set yet, so the button does nothing.
    click(&ctx, &mut trainer, "Set Now");
    assert!(sent.try_recv().is_err());
    let write = |trainer: &mut Trainer, text: &str| {
        let texts = deck_frame(&ctx, trainer, None);
        let title = texts.iter().find(|(text, _)| text == "Set Value").unwrap();
        let field = title.1.left_center() + egui::vec2(130., 0.);
        deck_frame(&ctx, trainer, Some(field));
        frame(&ctx, trainer, vec![Event::Text(text.into())]);
        deck_frame(&ctx, trainer, None)
    };
    let texts = write(&mut trainer, "x");
    assert!(has(&texts, "cannot be set to that"));
    trainer.quick.list.entries[0].set_value = None;
    let texts = write(&mut trainer, "4321");
    assert!(!has(&texts, "cannot be set to that"));
    let value = |trainer: &Trainer, index: usize| {
        let entry = &trainer.quick.list.entries[index];
        entry.set_value.clone()
    };
    assert_eq!(value(&trainer, 0).unwrap(), "4321");
    click(&ctx, &mut trainer, "Set Now");
    assert!(sent.try_recv().unwrap().contains("4321"));

    // A switch is set to on or off, never the other way round.
    let texts = deck_frame(&ctx, &mut trainer, None);
    let rows: Vec<_> = texts.iter().filter(|(text, _)| text == "⌨").collect();
    let texts = deck_frame(&ctx, &mut trainer, Some(rows[1].1.center()));
    assert!(has(&texts, "Set Key") && !has(&texts, "Set Now"));
    let title = texts.iter().find(|(text, _)| text == "Set Value").unwrap();
    let height = title.1.center().y;
    let near = |(_, place): &&(String, Rect)| (place.center().y - height).abs() < 5.;
    for (name, expected) in [("Off", Some("false")), ("On", Some("true")), ("On", None)] {
        let texts = deck_frame(&ctx, &mut trainer, None);
        let mut line = texts.iter().filter(near);
        let place = line.find(|(text, _)| text == name).unwrap().1;
        deck_frame(&ctx, &mut trainer, Some(place.center()));
        assert_eq!(value(&trainer, 1).as_deref(), expected);
    }
    let key = Press::Key(KeyCombo::try_from("F8".to_owned()).unwrap());
    trainer.quick.list.entries[1].set_binding.set(key);
    assert!(has(
        &deck_frame(&ctx, &mut trainer, None),
        "The Set Key needs a value."
    ));
    trainer.quick.list.entries[1].set_value = Some("false".into());
    for _ in 0..2 {
        trainer.overlay.pressed.push(key);
        let texts = deck_frame(&ctx, &mut trainer, None);
        assert!(has(&texts, "Set: ") && has(&texts, "(false)"));
        assert!(sent.try_recv().unwrap().contains("false"));
    }
}

#[test]
fn the_drawer_has_steps_to_click() {
    let temp = tempfile::tempdir().unwrap();
    let (ctx, mut trainer) = pinned(temp.path(), &[3, 7]);
    let (session, mut sent) = Session::listening();
    trainer.session = Some(session);
    let texts = click(&ctx, &mut trainer, "⌨");
    assert!(has(&texts, "+ 100") && has(&texts, "− 100"));
    click(&ctx, &mut trainer, "+ 100");
    assert!(sent.try_recv().unwrap().contains("1300"));
    trainer.quick.list.entries[0].step_amount = parse_step("0.5");
    click(&ctx, &mut trainer, "− 0.5");
    assert!(sent.try_recv().unwrap().contains("1299.5"));
    // The other row makes room, and closes this one when it is opened.
    let texts = deck_frame(&ctx, &mut trainer, None);
    let rows: Vec<_> = texts.iter().filter(|(text, _)| text == "⌨").collect();
    assert!(rows[1].1.top() - rows[0].1.bottom() > 100.);
    let texts = deck_frame(&ctx, &mut trainer, Some(rows[1].1.center()));
    assert_eq!(trainer.quick.drawer, Some(1));
    assert!(has(&texts, "Only numbers can be increased") && !has(&texts, "Increase (+)"));
    assert!(has(&texts, "Lock Key"));
    let rows: Vec<_> = texts.iter().filter(|(text, _)| text == "⌨").collect();
    deck_frame(&ctx, &mut trainer, Some(rows[1].1.center()));
    assert_eq!(trainer.quick.drawer, None);
}

#[test]
fn scripts_save_lock_and_remove_memory_values() {
    use crate::{
        bridges::pointer::PointerPath,
        script::{ListReply, ListRequest, Place},
    };
    let mut quick = Quick::default();
    quick.engine = Some(EngineKind::GenericMemory);
    let mut state = GameState::default();
    let path = PointerPath {
        width: 8,
        module: Some("My Game.exe".into()),
        module_stamp: 5,
        base: 0x10,
        offsets: vec![8, -4],
    };
    let add = |place, label: &str| ListRequest::Add {
        place,
        kind: "Int".into(),
        label: label.into(),
    };
    let mut ask = |quick: &mut Quick, request| quick.script(request, &mut state, true);
    let saved = ask(&mut quick, add(Place::Path(path.clone()), "Gold")).unwrap();
    let ListReply::Added(id) = saved else {
        panic!("{saved:?}")
    };
    assert_eq!(id, format!("memory:Int:{}", path.encode()));
    // Twice is once, and an address is pinned as usual.
    ask(&mut quick, add(Place::Path(path), "Gold")).unwrap();
    ask(&mut quick, add(Place::Address(0x1234), "Raw")).unwrap();
    assert_eq!(quick.list.entries.len(), 2);
    // A path can be shared, unlike an address.
    assert!(fits(EngineKind::GenericMemory, &quick.list.entries[0]));
    let freeze = |id: &str, value: Option<&str>| ListRequest::Freeze {
        id: id.into(),
        frozen: true,
        value: value.map(Into::into),
    };
    assert!(
        ask(&mut quick, freeze(&id, None)).is_err(),
        "no value known"
    );
    assert!(ask(&mut quick, freeze(&id, Some("x"))).is_err());
    ask(&mut quick, freeze("Gold", Some("5"))).unwrap();
    let ListReply::List(list) = ask(&mut quick, ListRequest::List).unwrap() else {
        panic!()
    };
    assert!(list[0].frozen && !list[1].frozen && list[1].id == "1234 Int");
    ask(&mut quick, ListRequest::Remove { id }).unwrap();
    assert!(ask(&mut quick, ListRequest::Remove { id: "gone".into() }).is_err());
    assert_eq!(quick.list.entries.len(), 1);
    assert!(state.held.locks.is_empty());
    let closed = quick.script(ListRequest::List, &mut state, false);
    assert!(closed.is_err());
}
