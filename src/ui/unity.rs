use super::{highlight, lock_button, submit};
use crate::{
    bridges::{Edit, Session},
    state::{GameState, Locks, SharedState, UnityRow},
    translator::Translator,
};
use eframe::egui::{self, Ui};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct Inspector {
    pub problem: Option<String>,
    /// Loader to install temporarily. None when the game has its own.
    pub plan: Option<&'static crate::bridges::Runtime>,
    tab: usize,
    query: [String; 4],
    lookup: String,
    watched: BTreeSet<(String, String)>,
    drafts: BTreeMap<(String, String), String>,
}

fn command(action: &str, id: &str, kind: &str, value: String) -> Edit {
    Edit::Unity {
        action: action.into(),
        id: id.into(),
        kind: kind.into(),
        value,
    }
}

fn valid(kind: &str, value: &str) -> bool {
    match kind {
        "Int" => value.parse::<i32>().is_ok(),
        "Float" => value.parse::<f32>().is_ok_and(f32::is_finite),
        "String" => true,
        _ => false,
    }
}

impl Inspector {
    pub(super) fn clear_session(&mut self) {
        self.watched.clear();
        self.drafts.clear();
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        unreal: bool,
        session: Option<&Session>,
        state: &SharedState,
        translator: &Translator,
        message: &mut String,
    ) {
        ui.horizontal_wrapped(|ui| {
            for (i, title) in [
                "Speed & TimeScale",
                if unreal { "Globals" } else { "PlayerPrefs" },
                if unreal {
                    "Object & Property Inspector"
                } else {
                    "Class & Object Inspector"
                },
                "Watchlist",
            ]
            .into_iter()
            .enumerate()
            {
                ui.selectable_value(&mut self.tab, i, title);
            }
        });
        ui.separator();
        let Some(session) = session.filter(|s| s.live()) else {
            ui.weak(if unreal {
                "Connect to an Unreal game to inspect live values."
            } else {
                "Connect to a supported Unity game to inspect live values."
            });
            return;
        };
        let mut state = state.lock().unwrap();
        let GameState {
            unity: data, locks, ..
        } = &mut *state;
        let mut send = |locks: &mut Locks, edit| *message = submit(session, locks, edit);
        if !data.message.is_empty() {
            super::status_banner(ui, &data.message);
        }
        if self.tab == 0 {
            ui.heading(format!("Time scale · {:.2}×", data.scale));
            let mut scale = data.scale;
            let restore = command("scale", "", "Float", scale.to_string());
            highlight(ui, locks.contains_key(&restore.key()), 34.);
            ui.horizontal(|ui| {
                lock_button(ui, locks, restore);
                if ui
                    .add(
                        egui::Slider::new(&mut scale, (if unreal { 0.05 } else { 0.0 })..=10.0)
                            .step_by(0.05),
                    )
                    .changed()
                {
                    send(locks, command("scale", "", "Float", scale.to_string()));
                }
            });
            ui.horizontal_wrapped(|ui| {
                for speed in [0.0, 0.5, 1.0, 2.0, 4.0] {
                    if unreal && speed == 0.0 {
                        continue;
                    }
                    if ui.button(format!("{speed}×")).clicked() {
                        send(locks, command("scale", "", "Float", speed.to_string()));
                    }
                }
            });
            ui.weak(if unreal {
                "WorldSettings.TimeDilation · Games may override this value."
            } else {
                "0× pauses scaled time. Games may override this value or use unscaled time."
            });
            return;
        }
        if unreal && self.tab == 1 {
            ui.weak("GameInstance · Live integer, float and boolean properties");
        } else if unreal && self.tab == 2 {
            ui.weak("PlayerController, Character and one additional class");
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.lookup)
                        .hint_text("Short class name")
                        .char_limit(128),
                );
                if ui.button("Find class").clicked() && !self.lookup.trim().is_empty() {
                    send(
                        locks,
                        command("lookup", self.lookup.trim(), "", String::new()),
                    );
                }
            });
        } else if self.tab == 1 {
            ui.weak("PlayerPrefs edits are saved to disk. Back up your game preferences first.");
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.lookup).hint_text("Exact preference key"),
                );
                if ui.button("Look up").clicked() && !self.lookup.is_empty() {
                    send(locks, command("lookup", &self.lookup, "", String::new()));
                }
            });
        }
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            changed = ui
                .add(
                    egui::TextEdit::singleline(&mut self.query[self.tab])
                        .hint_text("Search names, classes, translations or values")
                        .desired_width(330.),
                )
                .changed();
            if ui.button("Rescan").clicked() {
                send(locks, command("scan", "", "", String::new()));
            }
        });
        let needle = self.query[self.tab].trim().to_lowercase();
        let rows: Vec<_> = data
            .rows
            .iter()
            .filter(|row| match self.tab {
                1 => row.group == if unreal { "global" } else { "pref" },
                2 => row.group == "field",
                _ => self.watched.contains(&(row.group.clone(), row.id.clone())),
            })
            .filter_map(|row| {
                let name = translator.display_with_original(&row.name);
                let owner = if row.group == "pref" {
                    String::new()
                } else {
                    format!(
                        "{} · {} #{}",
                        translator.display_with_original(&row.class_name),
                        translator.display_with_original(&row.owner),
                        row.instance
                    )
                };
                (needle.is_empty()
                    || [&name, &owner, &row.value]
                        .iter()
                        .any(|v| v.to_lowercase().contains(&needle)))
                .then_some((row, name, owner))
            })
            .collect();
        ui.weak(format!(
            "{} matching values · {} watched",
            rows.len(),
            self.watched.len()
        ));
        if self.tab == 3 && self.watched.is_empty() {
            ui.weak("Choose Watch next to a field or preference.");
        }
        let mut scroll = egui::ScrollArea::vertical().id_salt(("unity", self.tab));
        if changed {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        scroll.show_rows(ui, 76., rows.len(), |ui, range| {
            for i in range {
                let (row, name, owner) = &rows[i];
                ui.push_id((&row.group, &row.id), |ui| {
                    let restore = command(&row.group, &row.id, &row.kind, row.value.clone());
                    highlight(ui, locks.contains_key(&restore.key()), 70.);
                    let label = if owner.is_empty() {
                        format!("PlayerPrefs · {name}")
                    } else {
                        format!("{owner} · {name}")
                    };
                    ui.add(egui::Label::new(&label).truncate())
                        .on_hover_text(label);
                    ui.horizontal_wrapped(|ui| {
                        if row.kind == "Bool" || valid(&row.kind, &row.value) {
                            lock_button(ui, locks, restore);
                        }
                        if let Some(value) = self.edit(ui, row) {
                            send(locks, command(&row.group, &row.id, &row.kind, value));
                        }
                    });
                    ui.separator();
                });
            }
        });
    }

    fn edit(&mut self, ui: &mut Ui, row: &UnityRow) -> Option<String> {
        let key = (row.group.clone(), row.id.clone());
        let mut watch = self.watched.contains(&key);
        if ui.toggle_value(&mut watch, "Watch").changed() {
            if watch {
                self.watched.insert(key.clone());
            } else {
                self.watched.remove(&key);
            }
        }
        ui.weak(&row.kind);
        if row.kind == "Bool" {
            let mut flag = row.value.eq_ignore_ascii_case("true");
            return ui
                .checkbox(&mut flag, "")
                .changed()
                .then(|| flag.to_string());
        }
        let mut value = self.drafts.get(&key).unwrap_or(&row.value).clone();
        let field = ui.add(egui::TextEdit::singleline(&mut value).desired_width(145.));
        if field.changed() {
            self.drafts.insert(key.clone(), value.clone());
        }
        let ok = valid(&row.kind, &value);
        if ui.add_enabled(ok, egui::Button::new("Set")).clicked()
            || (ok && field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
        {
            self.drafts.remove(&key);
            return Some(value);
        }
        if self.drafts.contains_key(&key) && ui.small_button("Reset").clicked() {
            self.drafts.remove(&key);
        }
        None
    }
}

#[test]
fn preference_validation() {
    assert!(valid("String", "夏"));
    assert!(valid("Int", "-42"));
    assert!(!valid("Int", "2147483648"));
    assert!(valid("Float", "0.125"));
    assert!(!valid("Float", "NaN"));
    assert!(!valid("Float", "1e60"));
}
