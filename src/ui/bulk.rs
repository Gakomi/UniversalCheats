//! Changes all values of a filtered list at once.
use super::{
    quick::{flag, is_number, lockable, text, with},
    widgets::{self, chip},
};
use crate::{
    bridges::Edit,
    state::{Held, toggle_lock},
};
use eframe::egui::Ui;

/// Above this number of values, the user confirms once more.
const SURE: usize = 20;
/// More would take the game many seconds. They are not cheats either.
const MOST: usize = 1000;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Action {
    Lock,
    Unlock,
    Set(String),
    Multiply(f64),
}

#[derive(Default)]
pub(super) struct Bulk {
    amount: String,
    waiting: Option<Action>,
    note: String,
}

/// `now` times `factor`, rounded for whole numbers.
fn scaled(now: &Edit, factor: f64) -> Option<Edit> {
    let old = text(now);
    let product = old.parse::<f64>().ok()? * factor;
    let decimal = match now {
        Edit::Store { value, .. } | Edit::Variable { value, .. } => value.is_f64(),
        Edit::Unity { kind, .. } => matches!(kind.as_str(), "Float" | "Double"),
        _ => false,
    };
    if decimal {
        return with(now, &product.to_string(), 0);
    }
    // Beyond this, a product would not be exact.
    (product.abs() < 9e15).then(|| with(now, &format!("{:.0}", product.round()), 0))?
}

impl Bulk {
    /// The controls for a list of `count` values, after a label. Returns an
    /// action to apply.
    pub(super) fn show(&mut self, ui: &mut Ui, label: &str, count: usize) -> Option<Action> {
        let mut chosen = None;
        ui.horizontal_wrapped(|ui| {
            ui.weak(label);
            if let Some(action) = &self.waiting {
                let what = match action {
                    Action::Lock => format!("Lock {count} values?"),
                    Action::Unlock => format!("Unlock {count} values?"),
                    Action::Set(text) => format!("Set {count} values to {text}?"),
                    Action::Multiply(by) => format!("Multiply {count} values by {by}?"),
                };
                ui.strong(what);
                if ui.add(widgets::danger("Yes, All")).clicked() {
                    chosen = self.waiting.take();
                } else if ui.add(chip("Cancel")).clicked() {
                    self.waiting = None;
                }
                return;
            }
            if count == 0 {
                return;
            }
            let mut action = None;
            for (title, hint, choice) in [
                (
                    "🔒 Lock All Shown",
                    "Hold every value of this list as it is now",
                    Action::Lock,
                ),
                (
                    "🔓 Unlock All Shown",
                    "Let the game change every value of this list again",
                    Action::Unlock,
                ),
            ] {
                if ui.add(chip(title)).on_hover_text(hint).clicked() {
                    action = Some(choice);
                }
            }
            ui.add(
                widgets::field(&mut self.amount)
                    .hint_text("Set all shown to…")
                    .char_limit(32)
                    .desired_width(120.),
            );
            let amount = self.amount.trim();
            if ui
                .add_enabled(!amount.is_empty(), chip("Set All"))
                .on_hover_text("Numbers take the number. Switches take on or off.")
                .clicked()
            {
                action = Some(Action::Set(amount.into()));
            }
            let factor = amount.parse().ok().filter(|f: &f64| f.is_finite());
            if ui
                .add_enabled(factor.is_some(), chip("× Multiply"))
                .on_hover_text("Multiply every number of this list by the amount")
                .clicked()
            {
                action = factor.map(Action::Multiply);
            }
            if let Some(action) = action {
                self.note.clear();
                if count > MOST {
                    self.note = format!("Filter the list first, to at most {MOST} values.");
                } else if count > SURE && action != Action::Unlock {
                    self.waiting = Some(action);
                } else {
                    chosen = Some(action);
                }
            }
            if !self.note.is_empty() {
                ui.label(&self.note);
            }
        });
        chosen
    }

    /// Applies the action to the current values in `rows`.
    pub(super) fn apply(&mut self, action: &Action, rows: Vec<Edit>, held: &mut Held) {
        self.apply_to(action, [(rows, held)]);
    }

    /// The same for values of several sessions.
    pub(super) fn apply_to<'a>(
        &mut self,
        action: &Action,
        lists: impl IntoIterator<Item = (Vec<Edit>, &'a mut Held)>,
    ) {
        let (mut done, mut total) = (0, 0);
        for (rows, held) in lists {
            total += rows.len();
            done += Self::change(action, rows, held);
        }
        let verb = match action {
            Action::Lock => "Locked",
            Action::Unlock => "Unlocked",
            Action::Set(_) | Action::Multiply(_) => "Changed",
        };
        self.report(verb, done, total);
    }

    /// Tells how many values were changed, here or by a group.
    pub(super) fn report(&mut self, verb: &str, done: usize, total: usize) {
        self.waiting = None;
        self.note = format!("{verb} {done} of {total}.");
    }

    /// Returns how many values took it.
    fn change(action: &Action, rows: Vec<Edit>, held: &mut Held) -> usize {
        let mut done = 0;
        match action {
            Action::Lock => {
                let before = held.locks.len();
                for now in rows {
                    if lockable(&now) && !held.locks.contains_key(&now.key()) {
                        toggle_lock(&mut held.locks, now);
                    }
                }
                done = held.locks.len() - before;
            }
            Action::Unlock => {
                for now in rows {
                    done += usize::from(held.locks.remove(&now.key()).is_some());
                }
            }
            Action::Set(_) | Action::Multiply(_) => {
                for now in rows {
                    let edit = match action {
                        Action::Multiply(factor) => {
                            is_number(&now).then(|| scaled(&now, *factor)).flatten()
                        }
                        Action::Set(text) if flag(&now).is_some() => {
                            let on = match text.to_lowercase().as_str() {
                                "on" | "true" | "1" => Some("true"),
                                "off" | "false" | "0" => Some("false"),
                                _ => None,
                            };
                            on.and_then(|on| with(&now, on, 0))
                        }
                        Action::Set(text) if is_number(&now) => with(&now, text, 0),
                        _ => None,
                    };
                    let Some(edit) = edit else { continue };
                    if let Some(locked) = held.locks.get_mut(&edit.key()) {
                        *locked = edit.clone();
                    }
                    held.outbox.push_back(edit);
                    done += 1;
                }
            }
        }
        done
    }
}

#[test]
fn whole_lists_change_at_once() {
    use crate::state::{ActorField, LockKey};
    use serde_json::json;
    let variable = |id, value| Edit::Variable { id, value };
    let actor = |field| Edit::Actor {
        id: 1,
        field,
        value: 5,
    };
    let rows = || {
        vec![
            Edit::Gold { value: 100 },
            variable(1, json!(2.5)),
            variable(2, json!("text")),
            variable(3, json!([1])),
            Edit::Switch {
                id: 1,
                value: false,
            },
            actor(ActorField::Level),
            actor(ActorField::Exp),
        ]
    };
    let (mut bulk, mut held) = (Bulk::default(), Held::default());
    bulk.apply(&Action::Lock, rows(), &mut held);
    // Lists cannot be locked, and level and EXP exclude each other.
    assert_eq!(bulk.note, "Locked 5 of 7.");
    bulk.apply(&Action::Set("7".into()), rows(), &mut held);
    // Text and switches do not take a number.
    assert_eq!(bulk.note, "Changed 4 of 7.");
    assert_eq!(held.outbox.pop_front(), Some(Edit::Gold { value: 7 }));
    assert_eq!(held.locks[&LockKey::Gold], Edit::Gold { value: 7 });
    held.outbox.clear();
    bulk.apply(&Action::Set("ON".into()), rows(), &mut held);
    assert_eq!(held.outbox, [Edit::Switch { id: 1, value: true }]);
    held.outbox.clear();
    bulk.apply(&Action::Multiply(1.5), rows(), &mut held);
    assert_eq!(
        held.outbox.iter().map(text).collect::<Vec<_>>(),
        ["150", "3.75", "8", "8"]
    );
    bulk.apply(&Action::Unlock, rows(), &mut held);
    assert!(held.locks.is_empty());
    assert_eq!(scaled(&Edit::Gold { value: 5 }, -1.), None);
}
