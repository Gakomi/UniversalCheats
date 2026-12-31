//! Sorts pinned values into groups with the mouse and the keyboard.
use super::*;
use crate::groups::Node::{Entry, Group as Header};
use egui::{Key, Modifiers};

/// The rows with their depth: values by number, groups by name.
fn outline(list: &QuickList) -> String {
    let rows = list.lines().into_iter().map(|line| {
        let name = match line.node {
            Entry(index) => order(list)[index].to_string(),
            Header(id) => list.group(id).unwrap().name.clone(),
        };
        ">".repeat(line.depth) + &name
    });
    rows.collect::<Vec<_>>().join(" ")
}

fn id(trainer: &Trainer, name: &str) -> u32 {
    let mut groups = trainer.quick.list.groups.iter();
    groups.find(|group| group.name == name).unwrap().id
}

fn value(trainer: &Trainer, id: u32) -> usize {
    let ids = order(&trainer.quick.list);
    ids.iter().position(|own| *own == id).unwrap()
}

fn at(texts: &[(String, Rect)], text: &str) -> Rect {
    let place = texts.iter().find(|(own, _)| own.trim() == text);
    place.unwrap_or_else(|| panic!("no {text} in {texts:?}")).1
}

/// Whether the row of a variable is there. Messages have a colon.
fn shows(texts: &[(String, Rect)], id: u32) -> bool {
    let name = format!("Variable #{id:04}");
    let mut texts = texts.iter().map(|(text, _)| text);
    texts.any(|text| text.starts_with(&name) && !text.contains(':'))
}

/// Two groups, with values in the first one.
fn sorted(folder: &std::path::Path) -> (egui::Context, Trainer) {
    let (ctx, mut trainer) = pinned(folder, &[1, 2, 3, 6, 7]);
    let quick = &mut trainer.quick;
    let [stats, _] = ["Hero", "Bag"].map(|name| quick.list.add_group(name));
    for _ in 0..3 {
        quick.place(Entry(0), Some(stats), None);
    }
    assert_eq!(outline(&quick.list), "6 7 Hero >1 >2 >3 Bag");
    deck_frame(&ctx, &mut trainer, None);
    (ctx, trainer)
}

/// Where the row of a group is taken, and where it is opened and closed.
fn handle(texts: &[(String, Rect)], name: &str) -> [Pos2; 2] {
    let name = at(texts, name);
    let chevron = name.left_center() - egui::vec2(32., 0.);
    [chevron - egui::vec2(36., 0.), chevron]
}

fn drag(ctx: &egui::Context, trainer: &mut Trainer, start: Pos2, end: Pos2) {
    // Away from the hint of the last place, then down.
    frame(ctx, trainer, vec![Event::PointerMoved(start)]);
    frame(ctx, trainer, vec![button(start, true)]);
    for part in 1..=5 {
        let pos = start + (end - start) * (part as f32 / 5.);
        frame(ctx, trainer, vec![Event::PointerMoved(pos)]);
    }
    assert!(egui::DragAndDrop::has_payload_of_type::<Lifted>(ctx));
    frame(ctx, trainer, vec![button(end, false)]);
    assert!(!egui::DragAndDrop::has_any_payload(ctx));
    // The list may scroll to the row.
    for _ in 0..30 {
        frame(ctx, trainer, vec![]);
    }
}

fn key(key: Key, modifiers: Modifiers) -> Vec<Event> {
    let event = |pressed| Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers,
    };
    vec![event(true), event(false)]
}

#[test]
fn rows_are_dragged_into_groups_and_out() {
    let temp = tempfile::tempdir().unwrap();
    let (ctx, mut trainer) = sorted(temp.path());
    let step = |trainer: &mut Trainer, from: &str, to: &str, by: egui::Vec2, expected: &str| {
        let texts = deck_frame(&ctx, trainer, None);
        let place = |name: &str| match name.parse() {
            Ok(id) => grip(&texts, id),
            Err(_) => handle(&texts, name)[0],
        };
        drag(&ctx, trainer, place(from), place(to) + by);
        assert_eq!(outline(&trainer.quick.list), expected, "{from} to {to}");
        assert_eq!(outline(&saved(temp.path())), expected);
    };
    let down = |y: f32| egui::vec2(0., y);
    let trainer = &mut trainer;
    // Onto a header, which can be closed and empty.
    step(trainer, "6", "Bag", down(0.), "7 Hero >1 >2 >3 Bag >6");
    let items = id(trainer, "Bag");
    trainer.quick.obey(Order::Fold(items));
    step(trainer, "7", "Bag", down(0.), "Hero >1 >2 >3 Bag >6 >7");
    trainer.quick.obey(Order::Fold(items));
    // Between two values of a group, and from group to group.
    step(trainer, "3", "1", down(-12.), "Hero >3 >1 >2 Bag >6 >7");
    step(trainer, "1", "7", down(-12.), "Hero >3 >2 Bag >6 >1 >7");
    // The last row of a group: to the left is out, straight down is its end.
    let left = egui::vec2(-30., 12.);
    step(trainer, "6", "7", down(12.), "Hero >3 >2 Bag >1 >7 >6");
    step(trainer, "6", "6", left, "Hero >3 >2 Bag >1 >7 6");
    step(trainer, "2", "2", left, "Hero >3 2 Bag >1 >7 6");
    // Whole groups, past others and into them.
    step(trainer, "Bag", "Hero", down(-12.), "Bag >1 >7 Hero >3 2 6");
    step(trainer, "Hero", "Bag", down(0.), "Bag >1 >7 >Hero >>3 2 6");
    // A group cannot go into itself: what it holds is out of the way.
    step(trainer, "Bag", "2", down(12.), "2 Bag >1 >7 >Hero >>3 6");
    step(trainer, "Hero", "2", down(-12.), "Hero >3 2 Bag >1 >7 6");
}

#[test]
fn groups_stay_in_their_limits() {
    let temp = tempfile::tempdir().unwrap();
    let (ctx, mut trainer) = pinned(temp.path(), &[1]);
    let list = &mut trainer.quick.list;
    let [a, b, c, d, e] = ["A", "B", "C", "D", "E"].map(|name| list.add_group(name));
    for (inner, outer) in [(b, a), (c, b), (d, c)] {
        list.put(Header(inner), Some(outer), None).unwrap();
    }
    assert_eq!(outline(list), "1 A >B >>C >>>D E");
    let texts = deck_frame(&ctx, &mut trainer, None);
    let (start, end) = (handle(&texts, "E")[0], at(&texts, "D").center());
    drag(&ctx, &mut trainer, start, end);
    assert_eq!(outline(&trainer.quick.list), "1 A >B >>C >>>D E");
    assert!(!trainer.quick.list.fits(Header(e), Some(d)));
    // Below it, the line goes to the deepest place that is allowed.
    let end = egui::pos2(start.x + 200., at(&texts, "D").bottom() + 8.);
    drag(&ctx, &mut trainer, start, end);
    assert_eq!(outline(&trainer.quick.list), "1 A >B >>C >>>D >>>E");
}

/// Hiding a value changes nothing else about it.
#[test]
fn hidden_values_stay_locked_and_keep_their_hotkeys() {
    let temp = tempfile::tempdir().unwrap();
    let (ctx, mut trainer) = sorted(temp.path());
    let (session, mut sent) = Session::listening();
    trainer.session = Some(session);
    let f6 = Press::Key(KeyCombo::try_from("F6".to_owned()).unwrap());
    let two = value(&trainer, 2);
    let entry = &mut trainer.quick.list.entries[two];
    entry.increase_binding.set(f6);
    entry.step_amount = parse_step("10");
    let lock = |id: u32, value: i64| Edit::Variable {
        id,
        value: value.into(),
    };
    let locks = |trainer: &Trainer| trainer.state.lock().unwrap().held.locks.clone();
    let hold = lock(2, 35);
    trainer
        .state
        .lock()
        .unwrap()
        .held
        .locks
        .insert(hold.key(), hold.clone());
    let texts = deck_frame(&ctx, &mut trainer, None);
    assert!(has(&texts, "3 values") && has(&texts, "🔒 1"));
    let before = trainer.quick.list.clone();
    assert!(before.entries[two].lock.is_some());
    while sent.try_recv().is_ok() {}

    let [_, chevron] = handle(&texts, "Hero");
    let texts = deck_frame(&ctx, &mut trainer, Some(chevron));
    assert!(trainer.quick.list.groups[0].collapsed);
    for id in [1, 2, 3] {
        assert!(!shows(&texts, id), "{texts:?}");
    }
    assert!(shows(&texts, 6) && has(&texts, "Bag"));
    // The header still tells that something is locked.
    assert!(has(&texts, "3 values") && has(&texts, "🔒 1"));
    assert_eq!(trainer.quick.list.entries, before.entries);
    assert_eq!(locks(&trainer), [(hold.key(), hold)].into());
    assert!(sent.try_recv().is_err(), "nothing goes to the game");

    // The hotkey of a hidden value.
    trainer.overlay.pressed.push(f6);
    let texts = deck_frame(&ctx, &mut trainer, None);
    assert!(has(&texts, ": 45 (+10)"), "{texts:?}");
    assert_eq!(locks(&trainer)[&LockKey::Variable(2)], lock(2, 45));
    assert!(sent.try_recv().unwrap().contains("45"));

    // What is not shown is left out here.
    assert!(has(&texts, "2 of 5 values shown"));
    click(&ctx, &mut trainer, "🔒 Lock All Shown");
    let held = locks(&trainer);
    assert!(held.contains_key(&LockKey::Variable(6)) && !held.contains_key(&LockKey::Variable(1)));

    // It stays closed without the game, and in the file.
    trainer.quick.end_session();
    assert!(saved(temp.path()).groups[0].collapsed);
    trainer.quick.list = saved(temp.path());
    let texts = deck_frame(&ctx, &mut trainer, None);
    assert!(!shows(&texts, 2));
    let texts = deck_frame(&ctx, &mut trainer, Some(chevron));
    assert!(shows(&texts, 2) && has(&texts, "5 values"));
    let list = &trainer.quick.list;
    assert_eq!(outline(list), outline(&before));
    assert_eq!(
        list.entries[two].increase_binding,
        before.entries[two].increase_binding
    );
    assert_eq!(list.entries[two].lock, Some(lock(2, 45)));
}

/// The button in the header and the menu, also for hidden values and groups
/// inside of the group.
#[test]
fn a_group_is_locked_and_released_at_once() {
    let temp = tempfile::tempdir().unwrap();
    let (ctx, mut trainer) = sorted(temp.path());
    let quick = &mut trainer.quick;
    let (hero, bag) = (quick.list.groups[0].id, quick.list.groups[1].id);
    quick.place(Header(bag), Some(hero), None);
    quick.place(Entry(0), Some(bag), None);
    assert_eq!(outline(&quick.list), "7 Hero >1 >2 >3 >Bag >>6");
    let held = |trainer: &Trainer| {
        let state = trainer.state.lock().unwrap();
        let mut ids: Vec<_> = (0..10)
            .filter(|id| state.held.locks.contains_key(&LockKey::Variable(*id)))
            .collect();
        ids.sort();
        ids
    };
    // The lock button in the row of a group.
    let press = |trainer: &mut Trainer, name: &str| {
        let texts = deck_frame(&ctx, trainer, None);
        let row = at(&texts, name).center().y;
        let mut locks = texts.iter().filter(|(text, _)| text.starts_with("🔒"));
        let lock = locks.find(|(_, place)| (place.center().y - row).abs() < 12.);
        deck_frame(&ctx, trainer, Some(lock.unwrap().1.center()))
    };
    press(&mut trainer, "Bag");
    assert_eq!(held(&trainer), [6]);
    // One is locked already, so the button takes the others too.
    trainer.quick.obey(Order::Fold(hero));
    press(&mut trainer, "Hero");
    assert_eq!(held(&trainer), [1, 2, 3, 6]);
    let texts = deck_frame(&ctx, &mut trainer, None);
    assert!(has(&texts, "Locked 3 of 4.") && has(&texts, "🔒 4"));
    assert!(
        trainer
            .quick
            .list
            .entries
            .iter()
            .filter(|e| e.lock.is_some())
            .count()
            == 4
    );
    press(&mut trainer, "Hero");
    assert_eq!(held(&trainer), [0; 0]);

    // The menu by the right mouse button.
    let choose = |trainer: &mut Trainer, item: &str| {
        let texts = deck_frame(&ctx, trainer, None);
        let pos = at(&texts, "4 values").center();
        for pressed in [true, false] {
            let press = Event::PointerButton {
                pos,
                button: egui::PointerButton::Secondary,
                pressed,
                modifiers: Default::default(),
            };
            frame(&ctx, trainer, vec![Event::PointerMoved(pos), press]);
        }
        let texts = click(&ctx, trainer, item);
        assert!(!has(&texts, "Move to Group"), "the menu is closed");
    };
    choose(&mut trainer, "🔒 Lock All Inside");
    assert_eq!(held(&trainer), [1, 2, 3, 6]);
    choose(&mut trainer, "🔓 Unlock All Inside");
    assert_eq!(held(&trainer), [0; 0]);
}

/// Level and EXP exclude each other. The button must not swap them forever.
#[test]
fn a_group_with_level_and_exp_can_be_released() {
    let temp = tempfile::tempdir().unwrap();
    let (_, trainer) = pinned(temp.path(), &[]);
    let mut state = trainer.state.lock().unwrap();
    let [level, exp] =
        [ActorField::Level, ActorField::Exp].map(|field| QuickEntry::new(LockKey::Actor(1, field)));
    let now = unlocked(&state, &level).unwrap();
    toggle_lock(&mut state.held.locks, now);
    assert_eq!(unlocked(&state, &level), None);
    assert_eq!(unlocked(&state, &exp), None);
}

#[test]
fn groups_are_made_named_and_deleted() {
    let temp = tempfile::tempdir().unwrap();
    let (ctx, mut trainer) = pinned(temp.path(), &[1, 2, 3]);
    let write = |trainer: &mut Trainer, text: &str| {
        frame(&ctx, trainer, vec![Event::Text(text.into())]);
        frame(&ctx, trainer, key(Key::Enter, Modifiers::NONE));
        deck_frame(&ctx, trainer, None)
    };
    // The name is typed right after the button.
    click(&ctx, &mut trainer, "New Group");
    let texts = write(&mut trainer, "Player Stats");
    assert!(has(&texts, "Player Stats") && has(&texts, "Empty"));
    // Or before it.
    trainer.quick.form.label = " Inventory ".into();
    click(&ctx, &mut trainer, "New Group");
    assert_eq!(outline(&trainer.quick.list), "1 2 3 Player Stats Inventory");
    assert!(trainer.quick.form.label.is_empty());

    let menu = |trainer: &mut Trainer, group: usize, items: &[&str]| {
        let texts = deck_frame(&ctx, trainer, None);
        let mut buttons: Vec<_> = texts.iter().filter(|(text, _)| text == "…").collect();
        buttons.sort_by(|a, b| a.1.top().total_cmp(&b.1.top()));
        let mut texts = deck_frame(&ctx, trainer, Some(buttons[group].1.center()));
        for item in items {
            // Above the list, which can have the same name.
            let place = texts.iter().rfind(|(text, _)| text.trim() == *item);
            let place = place.unwrap_or_else(|| panic!("no {item} in {texts:?}"));
            let place = place.1.center();
            texts = deck_frame(&ctx, trainer, Some(place));
        }
        texts
    };
    menu(&mut trainer, 1, &["Rename"]);
    let texts = write(&mut trainer, "Bag");
    assert!(has(&texts, "Bag") && !has(&texts, "Inventory"));
    // The name is a text field as well.
    let place = at(&texts, "Player Stats").center();
    deck_frame(&ctx, &mut trainer, Some(place));
    frame(&ctx, &mut trainer, key(Key::A, Modifiers::COMMAND));
    write(&mut trainer, "Hero");
    assert_eq!(outline(&trainer.quick.list), "1 2 3 Hero Bag");

    menu(&mut trainer, 0, &["New Group Inside"]);
    write(&mut trainer, "Skills");
    assert_eq!(outline(&trainer.quick.list), "1 2 3 Hero >Skills Bag");
    // The menu stays open for the next step.
    menu(&mut trainer, 2, &["Move Up"]);
    assert_eq!(outline(&trainer.quick.list), "1 2 3 Bag Hero >Skills");
    let texts = deck_frame(&ctx, &mut trainer, None);
    let up = at(&texts, "Move Up").center();
    deck_frame(&ctx, &mut trainer, Some(up));
    assert_eq!(outline(&trainer.quick.list), "1 2 Bag 3 Hero >Skills");
    frame(&ctx, &mut trainer, key(Key::Escape, Modifiers::NONE));

    // Values by the right mouse button.
    let context = |trainer: &mut Trainer, id: u32, items: &[&str]| {
        let texts = deck_frame(&ctx, trainer, None);
        let name = format!("Variable #{id:04}");
        let place = texts.iter().find(|(text, _)| text.starts_with(&name));
        let pos = place.unwrap().1.left_center() + egui::vec2(5., 0.);
        for pressed in [true, false] {
            let press = Event::PointerButton {
                pos,
                button: egui::PointerButton::Secondary,
                pressed,
                modifiers: Default::default(),
            };
            frame(&ctx, trainer, vec![Event::PointerMoved(pos), press]);
        }
        let mut texts = deck_frame(&ctx, trainer, None);
        for item in items {
            // Above the list, which can have the same name.
            let place = texts.iter().rfind(|(text, _)| text.trim() == *item);
            let place = place.unwrap_or_else(|| panic!("no {item} in {texts:?}"));
            let place = place.1.center();
            texts = deck_frame(&ctx, trainer, Some(place));
        }
        assert!(!has(&texts, "Move to Group"), "the menu is closed");
    };
    context(&mut trainer, 1, &["Move to Group", "Skills"]);
    context(&mut trainer, 2, &["Move to Group", "Hero"]);
    assert_eq!(outline(&trainer.quick.list), "Bag 3 Hero >Skills >>1 >2");
    context(&mut trainer, 1, &["Move Out of Group"]);
    context(&mut trainer, 3, &["Move to Group", "New Group…"]);
    write(&mut trainer, "Misc");
    assert_eq!(
        outline(&trainer.quick.list),
        "Bag Misc >3 Hero >Skills >1 >2"
    );
    assert_eq!(
        outline(&saved(temp.path())),
        "Bag New Group >3 Hero >Skills >1 >2"
    );

    // An empty group goes at once. Others ask what to do with the values.
    menu(&mut trainer, 0, &["Delete Group"]);
    assert_eq!(outline(&trainer.quick.list), "Misc >3 Hero >Skills >1 >2");
    let lock = Edit::Variable {
        id: 2,
        value: 5.into(),
    };
    let locks = |trainer: &Trainer| trainer.state.lock().unwrap().held.locks.clone();
    let held = [(lock.key(), lock)];
    trainer.state.lock().unwrap().held.locks = held.clone().into();
    menu(&mut trainer, 1, &["Delete Group", "Keep What Is Inside"]);
    assert_eq!(outline(&trainer.quick.list), "Misc >3 Skills 1 2");
    assert_eq!(locks(&trainer), held.into());
    let texts = menu(&mut trainer, 0, &["Delete Group"]);
    assert_eq!(outline(&trainer.quick.list), "Misc >3 Skills 1 2");
    let remove = at(&texts, "Remove What Is Inside, Too (1 value)").center();
    deck_frame(&ctx, &mut trainer, Some(remove));
    assert_eq!(outline(&trainer.quick.list), "Skills 1 2");
}

#[test]
fn groups_are_sorted_with_a_button() {
    const SORT: &str = "Sort Groups A–Z";
    let temp = tempfile::tempdir().unwrap();
    let (ctx, mut trainer) = pinned(temp.path(), &[1, 2, 3]);
    let skills = trainer.quick.list.add_group("Skills");
    let texts = deck_frame(&ctx, &mut trainer, None);
    assert!(!has(&texts, SORT), "one group is always in order");
    let hero = trainer.quick.list.add_group("hero");
    for (id, group) in [(1, skills), (2, hero)] {
        let node = Entry(value(&trainer, id));
        trainer.quick.place(node, Some(group), None);
    }
    trainer.quick.obey(Order::Fold(skills));
    assert_eq!(outline(&trainer.quick.list), "3 Skills >1 hero >2");
    let texts = click(&ctx, &mut trainer, SORT);
    assert!(at(&texts, "hero").top() < at(&texts, "Skills").top());
    let list = &trainer.quick.list;
    assert_eq!(outline(list), "3 hero >2 Skills >1");
    assert_eq!(outline(&saved(temp.path())), outline(list));
    assert!(list.group(skills).unwrap().collapsed && !list.group(hero).unwrap().collapsed);
    // A new name counts with the next click. The open drawer stays with its value.
    trainer.quick.list.group_mut(hero).unwrap().name = "Vehicles".into();
    let before = value(&trainer, 2);
    trainer.quick.drawer = Some(before);
    click(&ctx, &mut trainer, SORT);
    assert_eq!(outline(&trainer.quick.list), "3 Skills >1 Vehicles >2");
    assert_ne!(value(&trainer, 2), before);
    assert_eq!(trainer.quick.drawer, Some(value(&trainer, 2)));
    // Rows can still be moved.
    trainer.quick.obey(Order::Step(Header(hero), true));
    assert_eq!(outline(&trainer.quick.list), "3 Vehicles >2 Skills >1");
}

/// Everything works without a mouse.
#[test]
fn groups_are_used_with_the_keyboard() {
    let temp = tempfile::tempdir().unwrap();
    let (ctx, mut trainer) = sorted(temp.path());
    let press = |trainer: &mut Trainer, own: Key| {
        frame(&ctx, trainer, key(own, Modifiers::NONE));
        frame(&ctx, trainer, vec![])
    };
    // Goes on with Tab until something at this place has the focus.
    type Find<'a> = &'a dyn Fn(&[(String, Rect)]) -> Pos2;
    let reach = |trainer: &mut Trainer, find: Find| {
        for _ in 0..200 {
            let texts = press(trainer, Key::Tab);
            let focus = ctx.memory(|memory| memory.focused());
            let place = focus.and_then(|id| ctx.read_response(id)).map(|r| r.rect);
            // The frame of a menu takes the focus as well.
            let place = place.filter(|place| place.height() < 40.);
            if place.is_some_and(|place| place.contains(find(&texts))) {
                return;
            }
        }
        panic!("not reached");
    };
    reach(&mut trainer, &|texts| handle(texts, "Hero")[1]);
    for closed in [true, false, true, false] {
        let key = if closed { Key::Enter } else { Key::Space };
        let texts = press(&mut trainer, key);
        assert_eq!(trainer.quick.list.groups[0].collapsed, closed);
        assert_eq!(shows(&texts, 2), !closed);
    }
    let dots = |texts: &[(String, Rect)]| {
        let row = at(texts, "Hero").center().y;
        let mut dots = texts.iter().filter(|(text, _)| text == "…");
        let dots = dots.find(|(_, place)| (place.center().y - row).abs() < 12.);
        dots.unwrap().1.center()
    };
    reach(&mut trainer, &dots);
    press(&mut trainer, Key::Enter);
    reach(&mut trainer, &|texts| at(texts, "Move Up").center());
    press(&mut trainer, Key::Enter);
    press(&mut trainer, Key::Enter);
    assert_eq!(outline(&trainer.quick.list), "Hero >1 >2 >3 6 7 Bag");
    press(&mut trainer, Key::Escape);

    // A value finds the same menu in its drawer.
    trainer.quick.drawer = Some(value(&trainer, 2));
    reach(&mut trainer, &|texts| {
        let mut name = texts.iter().filter(|(text, _)| text == "Hero");
        name.next_back().unwrap().1.center()
    });
    press(&mut trainer, Key::Enter);
    reach(&mut trainer, &|texts| at(texts, "Move Down").center());
    press(&mut trainer, Key::Enter);
    assert_eq!(outline(&trainer.quick.list), "Hero >1 >3 >2 6 7 Bag");
    reach(&mut trainer, &|texts| {
        at(texts, "Move Out of Group").center()
    });
    press(&mut trainer, Key::Enter);
    assert_eq!(outline(&trainer.quick.list), "Hero >1 >3 2 6 7 Bag");
    assert_eq!(trainer.quick.drawer, Some(value(&trainer, 2)));
}

/// A backup brings back what is missing and where it was.
#[test]
fn groups_are_exported_and_imported() {
    let temp = tempfile::tempdir().unwrap();
    let (_, mut trainer) = sorted(temp.path());
    let quick = &mut trainer.quick;
    let (stats, items) = (quick.list.groups[0].id, quick.list.groups[1].id);
    quick.place(Header(items), Some(stats), Some(Entry(3)));
    quick.obey(Order::Fold(items));
    assert_eq!(outline(&quick.list), "6 7 Hero >1 >Bag >2 >3");
    let file = temp.path().join("list.json");
    std::fs::write(
        &file,
        crate::config::export_list(MV, "", &quick.list).unwrap(),
    )
    .unwrap();
    let read = || crate::config::import_list(MV, &file).unwrap();
    assert_eq!(read().entries, quick.list.entries);
    assert_eq!(read().groups, quick.list.groups);
    let merge = |quick: &mut Quick| quick.merge(MV, &read(), &mut Held::default(), None, false);

    // Into an empty list, twice.
    let mut other = Quick::default();
    for _ in 0..2 {
        merge(&mut other);
        assert_eq!(outline(&other.list), "6 7 Hero >1 >Bag >2 >3");
        assert_eq!(other.list.groups[1].name, "Bag");
        assert!(other.list.groups[1].collapsed);
    }
    // One value is gone, and one has moved.
    other.take(value_of(&other, 2));
    other.place(Entry(value_of(&other, 1)), None, None);
    let note = merge(&mut other);
    assert!(note.contains("Imported 1 ") && note.contains("4 were already"));
    assert_eq!(outline(&other.list), "6 7 Hero >Bag >3 >2 1");

    // The list of somebody else has other groups with the same numbers.
    let mut other = Quick::default();
    let own = other.list.add_group("Mine");
    other.push(QuickEntry::new(LockKey::Variable(2)));
    other.place(Entry(0), Some(own), None);
    merge(&mut other);
    assert_eq!(outline(&other.list), "Mine >2 6 7 Hero >1 >3");
    let mut ids: Vec<_> = other.list.groups.iter().map(|group| group.id).collect();
    ids.dedup();
    assert_eq!(ids.len(), 2);
}

fn value_of(quick: &Quick, id: u32) -> usize {
    order(&quick.list)
        .iter()
        .position(|own| *own == id)
        .unwrap()
}

/// Values of the engine and of process memory share a group. The memory gets
/// new addresses with every start.
#[test]
fn all_kinds_of_values_share_a_group() {
    let temp = tempfile::tempdir().unwrap();
    let mut quick = Quick::default();
    quick.engine = Some(EngineKind::Unreal);
    quick.list = saved(temp.path());
    let group = quick.list.add_group("Player");
    let address = LockKey::Unity(MATCH.into(), "12f4 Int".into());
    for key in [
        path_key("BP_Hero_C.Health"),
        address.clone(),
        path_key("memory:Float:ptr1;x"),
        LockKey::Store("hero.hp".into()),
        LockKey::Gold,
    ] {
        let mut entry = QuickEntry::new(key);
        if entry.in_memory() {
            entry.kind = "Int".into();
            entry.label = "HP".into();
        }
        quick.push(entry);
        let last = quick.list.entries.len() - 1;
        quick.place(Entry(last), Some(group), None);
    }
    let all = |quick: &Quick| {
        assert_eq!(quick.list.inside(group).len(), 5);
        assert_eq!(saved(temp.path()).inside(group).len(), 5);
    };
    all(&quick);
    // The address gets its lasting path and stays where it is.
    let state = SharedState::default();
    let found = RouteState::Found("memory:Int:ptr1;y".into());
    let route = ("12f4 Int".to_owned(), found);
    state.lock().unwrap().unity.routes.extend([route]);
    quick.adopt(&state);
    assert_eq!(quick.position(&path_key("memory:Int:ptr1;y")), Some(1));
    quick.list.entries[1].key = address;
    // The game ends.
    quick.end_session();
    all(&quick);
    assert!(quick.list.entries[1].is_unbound());
    assert_eq!(quick.list.entries[1].label, "HP");

    // Removing the group with its values also ends their locks.
    let (mut near, mut far) = (Held::default(), Held::default());
    for (index, held) in [(0, &mut near), (2, &mut far)] {
        let LockKey::Unity(action, id) = &quick.list.entries[index].key else {
            panic!()
        };
        let lock = command(action, id, "Int", "5".into());
        held.locks.insert(lock.key(), lock);
        follow_entry(held, &quick.list.entries[index]);
    }
    for index in (0..5).rev() {
        quick.discard(index, &mut near, &mut far);
    }
    assert!(near.locks.is_empty() && far.locks.is_empty());
    assert!(
        near.followed
            .values()
            .chain(far.followed.values())
            .all(|f| !f.pinned)
    );
    assert_eq!(quick.list.lines().len(), 1);
}
