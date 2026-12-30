//! Value search: the controls of all engines but Unity, Unreal and Ren'Py, and the
//! results of RPG Maker, whose snapshots hold every value. Ren'Py apps with an older
//! bridge are searched like this, too.
use super::{
    bulk::Bulk,
    lock_button,
    quick::{self, Quick, editor_width},
    rpgmaker::editable_stat,
    submit, theme,
    widgets::{self, chip},
};
use crate::{
    bridges::{Edit, Session},
    detector::EngineKind,
    state::{Compare, GameState, LockKey, Locks, Target},
    translator::Translator,
};
use eframe::egui::{self, Ui};

/// The width of the previous value beside the current one.
const PREVIOUS: f32 = 130.;
/// Results that the bridges send with a snapshot.
const SHOWN: usize = 500;

pub(super) enum Command {
    /// Without a number, record every value.
    First(Option<String>),
    Next(Compare, String),
    Back,
    Clear,
}

impl Command {
    /// For bridges that search inside the game. `kind` is the type to look for.
    pub(super) fn edit(self, kind: &str) -> Edit {
        match self {
            Self::First(number) => quick::command("find", "", kind, number.unwrap_or_default()),
            Self::Next(compare, number) => quick::command("filter", "", compare.name(), number),
            Self::Back => quick::command("back", "", "", String::new()),
            Self::Clear => quick::command("clear", "", "", String::new()),
        }
    }
}

#[derive(Default)]
pub(super) struct Bar {
    number: String,
    pub bulk: Bulk,
}

pub(super) struct Progress {
    pub results: usize,
    /// Results with a row. All of them if the engine has no limit.
    pub shown: usize,
    pub searching: bool,
    pub can_back: bool,
}

pub(super) fn back(ui: &mut Ui, ready: bool) -> bool {
    ui.add_enabled(ready, egui::Button::new("Back"))
        .on_hover_text("Undo the last Next Scan without changing the game")
        .clicked()
}

impl Bar {
    /// `valid` checks a number for the first scan. Later ones keep its type.
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        progress: &Progress,
        valid: impl Fn(&str) -> bool,
        types: impl FnOnce(&mut Ui),
    ) -> Option<Command> {
        let &Progress {
            results,
            shown,
            searching,
            can_back,
        } = progress;
        ui.weak("Enter a number shown in the game, or start with Unknown Initial Value. Change it in the game, then narrow the results until few remain.");
        let mut command = None;
        let number = |bar: &Self| bar.number.trim().to_owned();
        ui.horizontal_wrapped(|ui| {
            types(ui);
            let field = ui.add(
                widgets::field(&mut self.number)
                    .hint_text("100, 500 or 25.5")
                    .char_limit(32)
                    .desired_width(120.),
            );
            let ready = !searching && valid(&number(self));
            if ui
                .add_enabled(ready, egui::Button::new("First Scan"))
                .on_hover_text("Find every value equal to the number")
                .clicked()
            {
                command = Some(Command::First(Some(number(self))));
            }
            if ui
                .add_enabled(!searching, egui::Button::new("Unknown Initial Value"))
                .on_hover_text("Record every value, for example of a health bar without a number")
                .clicked()
            {
                command = Some(Command::First(None));
            }
            if ui
                .add_enabled(
                    searching || results > 0 || can_back,
                    egui::Button::new("Clear"),
                )
                .clicked()
            {
                command = Some(Command::Clear);
            }
            if searching {
                ui.spinner();
                ui.label("Scanning…");
            } else {
                ui.label(match results {
                    0 => "No results".into(),
                    1 => "1 result".into(),
                    _ if shown == 0 => format!("{results} values recorded"),
                    _ if shown < results => format!("{results} results · first {shown} shown"),
                    _ => format!("{results} results"),
                });
            }
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if enter && !searching && results > 0 && Target::parse(&number(self)).is_some() {
                command = Some(Command::Next(Compare::Exact, number(self)));
            } else if enter && ready {
                command = Some(Command::First(Some(number(self))));
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new("Next Scan").color(theme::CYAN));
            if back(ui, can_back && !searching) {
                command = Some(Command::Back);
            }
            for (compare, title, hint) in [
                (Compare::Exact, "Exact Value", "Equal to the number above"),
                (
                    Compare::Increased,
                    "↑ Increased",
                    "Higher than at the last scan",
                ),
                (
                    Compare::Decreased,
                    "↓ Decreased",
                    "Lower than at the last scan",
                ),
                (
                    Compare::Changed,
                    "≠ Changed",
                    "Different from the last scan",
                ),
                (
                    Compare::Unchanged,
                    "= Unchanged",
                    "The same as at the last scan",
                ),
            ] {
                let ready = !searching
                    && results > 0
                    && (compare != Compare::Exact || Target::parse(&number(self)).is_some());
                if ui
                    .add_enabled(ready, chip(title))
                    .on_hover_text(hint)
                    .clicked()
                {
                    command = Some(Command::Next(compare, number(self)));
                }
            }
        });
        command
    }
}

/// How many results have a row in a snapshot.
pub(super) fn shown(results: usize, rows: usize) -> usize {
    // Values that ceased to exist have no row, but were not left out.
    if rows == 0 { 0 } else { results.min(SHOWN) }
}

fn searched(engine: EngineKind, key: &LockKey) -> bool {
    match key {
        LockKey::Stat(_, index) => editable_stat(engine.rpg_version(), *index),
        // Ren'Py games have only store values.
        LockKey::Gold => engine != EngineKind::RenPy,
        _ => true,
    }
}

/// The whole tab for engines whose snapshots hold every value.
#[allow(clippy::too_many_arguments)]
pub(super) fn show(
    ui: &mut Ui,
    bar: &mut Bar,
    quick: &mut Quick,
    engine: EngineKind,
    session: &Session,
    state: &mut GameState,
    translator: &Translator,
    message: &mut String,
) {
    let results = state.scan.previous.len();
    let progress = Progress {
        results,
        shown: results,
        searching: false,
        can_back: state.scan.undo.is_some(),
    };
    let valid = |text: &str| Target::parse(text).is_some();
    match bar.show(ui, &progress, valid, |_| ()) {
        Some(Command::First(number)) => {
            let target = number.as_deref().and_then(Target::parse);
            state.first_scan(target, |key| searched(engine, key));
        }
        Some(Command::Next(compare, number)) => state.next_scan(compare, Target::parse(&number)),
        Some(Command::Back) => state.back_scan(),
        Some(Command::Clear) => state.scan = Default::default(),
        None => (),
    }
    if state.scan.started && state.scan.previous.is_empty() {
        ui.weak(if state.scan.undo.is_some() {
            "Nothing matches. Press Back to try another comparison."
        } else {
            "Nothing matches. Start again with First Scan or Unknown Initial Value."
        });
    }
    let results = state.scan.previous.len();
    if state.plugin_limit {
        ui.weak("Plugin scan limit reached. Some plugin values may be missing.");
    }
    if matches!(engine, EngineKind::RpgMaker(_))
        && matches!(
            state.scan.previous.keys().next_back(),
            Some(LockKey::Store(_))
        )
    {
        ui.weak("Plugin fields are edited directly. Back up your save before changing them.");
    }
    if results > 0
        && let Some(action) = bar.bulk.show(ui, &format!("{results} shown"), results)
    {
        let keys = state.scan.previous.keys();
        let keys = keys.filter(|key| !state.read_only(key));
        let rows = keys.filter_map(|key| state.current(key)).collect();
        bar.bulk.apply(&action, rows, &mut state.held);
    }
    let stacked = ui.available_width() < 820.;
    let height = if stacked { 68. } else { 34. };
    widgets::list(ui, "scan").show_rows(ui, height, results, |ui, range| {
        let results = state.scan.previous.iter();
        let shown: Vec<_> = results
            .enumerate()
            .skip(range.start)
            .take(range.len())
            .map(|(index, (key, previous))| (index, key.clone(), *previous))
            .collect();
        for (index, key, previous) in shown {
            let name = quick::describe(state, Some(engine), &key, translator);
            let now = state.current(&key);
            let now = now.as_ref();
            let fixed = state.read_only(&key);
            let locks = &mut state.held.locks;
            ui.push_id(&key, |ui| {
                theme::row(ui, index, locks.contains_key(&key), height - 2.);
                ui.horizontal(|ui| {
                    ui.set_height(32.);
                    if let Some(now) = now {
                        ui.add_enabled_ui(!fixed, |ui| {
                            lock_button(ui, locks, now.clone(), &mut quick.editor);
                        });
                    }
                    quick.star(ui, key.clone());
                    // The previous value has a place of its own.
                    let editor = editor_width(ui.max_rect().width() - PREVIOUS) + PREVIOUS;
                    let width = ui.available_width() - if stacked { 0. } else { editor };
                    quick::name_label(ui, width.max(60.), &name);
                    if !stacked {
                        result(
                            ui, quick, session, locks, now, previous, fixed, &name, message,
                        );
                    }
                });
                if stacked {
                    ui.horizontal(|ui| {
                        ui.set_height(30.);
                        result(
                            ui, quick, session, locks, now, previous, fixed, &name, message,
                        );
                    });
                }
            });
        }
    });
}

/// The current and the previous value.
#[allow(clippy::too_many_arguments)]
fn result(
    ui: &mut Ui,
    quick: &mut Quick,
    session: &Session,
    locks: &mut Locks,
    now: Option<&Edit>,
    previous: f64,
    fixed: bool,
    name: &str,
    message: &mut String,
) {
    let Some(now) = now else {
        ui.weak("Not in the game right now");
        return;
    };
    if fixed {
        quick::fixed(ui, now);
    } else if let Some(edit) = quick.editor.show(ui, now, name) {
        *message = submit(session, locks, edit);
    }
    previous_label(
        ui,
        &if quick::flag(now).is_some() {
            (previous != 0.).to_string()
        } else {
            previous.to_string()
        },
    );
}

/// The value at the last scan, beside the current one.
pub(super) fn previous_label(ui: &mut Ui, value: &str) {
    ui.add(egui::Label::new(egui::RichText::new(format!("Previous: {value}")).weak()).truncate())
        .on_hover_text("The value at the last scan");
}
