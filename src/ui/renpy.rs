use super::{highlight, lock_button, submit};
use crate::{
    bridges::{Edit, Session},
    state::{GameState, SharedState},
    translator::Translator,
};
use eframe::egui::{self, Ui};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct Inspector {
    tab: usize,
    searches: [String; 3],
    watched: BTreeSet<String>,
    drafts: BTreeMap<String, String>,
}

impl Inspector {
    pub(super) fn clear_drafts(&mut self) {
        self.drafts.clear();
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        session: Option<&Session>,
        state: &SharedState,
        translator: &Translator,
        message: &mut String,
    ) {
        ui.horizontal_wrapped(|ui| {
            for (index, label) in ["Store Variables", "Flags (Booleans)", "Watchlist"]
                .iter()
                .enumerate()
            {
                ui.selectable_value(&mut self.tab, index, *label);
            }
        });
        ui.separator();
        let Some(session) = session.filter(|s| s.live()) else {
            ui.weak("Launch a Ren'Py game and start or load a story to inspect store values.");
            return;
        };
        let search = &mut self.searches[self.tab];
        let changed = ui
            .add(
                egui::TextEdit::singleline(search)
                    .id_salt(("store-search", self.tab))
                    .hint_text("Search by name, English translation or value")
                    .desired_width(f32::INFINITY),
            )
            .changed();
        let needle = search.trim().to_lowercase();
        let mut state = state.lock().unwrap();
        let GameState { store, locks, .. } = &mut *state;
        let rows: Vec<_> = store
            .iter()
            .filter(|(key, value)| match self.tab {
                0 => value.is_number() || value.is_string(),
                1 => value.is_boolean(),
                _ => self.watched.contains(*key),
            })
            .filter_map(|(key, value)| {
                let label = translator.display_with_original(key);
                (needle.is_empty()
                    || label.to_lowercase().contains(&needle)
                    || value.to_string().to_lowercase().contains(&needle))
                .then_some((key, label, value))
            })
            .collect();
        if self.tab == 2 && self.watched.is_empty() {
            ui.weak("Choose Watch beside any variable or flag to follow it here.");
            return;
        }
        ui.weak(format!(
            "{} matching values · {} watched",
            rows.len(),
            self.watched.len()
        ));
        let mut scroll = egui::ScrollArea::vertical().id_salt(("store", self.tab));
        if changed {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        let stacked = ui.available_width() < 560.;
        scroll.show_rows(
            ui,
            if stacked { 70. } else { 34. },
            rows.len(),
            |ui, range| {
                for index in range {
                    let (key, label, value) = &rows[index];
                    let restore = Edit::Store {
                        key: (*key).clone(),
                        value: (*value).clone(),
                    };
                    ui.push_id(key, |ui| {
                        highlight(
                            ui,
                            locks.contains_key(&restore.key()),
                            if stacked { 70. } else { 34. },
                        );
                        ui.horizontal_wrapped(|ui| {
                            lock_button(ui, locks, restore);
                            let mut watch = self.watched.contains(*key);
                            if ui.toggle_value(&mut watch, "Watch").changed() {
                                if watch {
                                    self.watched.insert((*key).clone());
                                } else {
                                    self.watched.remove(*key);
                                }
                            }
                            let width = if stacked {
                                ui.available_width()
                            } else {
                                ui.available_width() - 300.
                            };
                            ui.add_sized([width.max(80.), 28.], egui::Label::new(label).truncate())
                                .on_hover_text(label);
                            if let Some(new_value) = self.edit(ui, key, value) {
                                *message = submit(
                                    session,
                                    locks,
                                    Edit::Store {
                                        key: (*key).clone(),
                                        value: new_value,
                                    },
                                );
                            }
                        });
                    });
                }
            },
        );
    }

    fn edit(&mut self, ui: &mut Ui, key: &str, value: &Value) -> Option<Value> {
        if let Some(mut flag) = value.as_bool() {
            return ui
                .checkbox(&mut flag, "")
                .changed()
                .then_some(Value::Bool(flag));
        }
        let mut text = self.drafts.get(key).cloned().unwrap_or_else(|| {
            value
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| value.to_string())
        });
        let field = ui.add(
            egui::TextEdit::singleline(&mut text)
                .desired_width(124.)
                .char_limit(256),
        );
        if field.changed() {
            self.drafts.insert(key.to_owned(), text.clone());
        }
        let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let mut next = None;
        if value.is_number() {
            for (label, step) in [("−", -1), ("+", 1)] {
                if ui.button(label).clicked() {
                    next = parse(value, &text, step);
                }
            }
        }
        let parsed = parse(value, &text, 0);
        if ui
            .add_enabled(parsed.is_some(), egui::Button::new("Set"))
            .clicked()
            || enter
        {
            next = parsed;
        }
        if self.drafts.contains_key(key)
            && ui
                .small_button("↺")
                .on_hover_text("Discard draft")
                .clicked()
        {
            self.drafts.remove(key);
        }
        if next.is_some() {
            self.drafts.remove(key);
        }
        next
    }
}

fn parse(old: &Value, text: &str, step: i64) -> Option<Value> {
    if old.is_string() {
        return Some(Value::String(text.to_owned()));
    }
    if old.is_i64() {
        return text.parse::<i64>().ok()?.checked_add(step).map(Value::from);
    }
    if old.is_f64() {
        let number = text.parse::<f64>().ok()? + step as f64;
        return number.is_finite().then(|| Value::from(number));
    }
    None
}

#[test]
fn edits_preserve_scalar_types() {
    assert_eq!(parse(&Value::from(1), "4", 1), Some(Value::from(5)));
    assert_eq!(parse(&Value::from(1), "2.5", 0), None);
    assert_eq!(parse(&Value::from(1), &i64::MAX.to_string(), 1), None);
    assert_eq!(parse(&Value::from(1.0), "NaN", 0), None);
    assert_eq!(parse(&Value::from(1.0), "4", -1), Some(Value::from(3.0)));
    assert_eq!(parse(&Value::from(""), "夏", 0), Some(Value::from("夏")));
}
