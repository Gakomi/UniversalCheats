use super::{highlight, lock_button, submit};
use crate::{
    bridges::{Edit, Session},
    detector::EngineKind,
    state::{GameState, Locks, SharedState, UnityRow},
    translator::Translator,
};
use eframe::egui::{self, Ui};
use std::collections::BTreeMap;

const TABS: usize = 5;
const SEARCH: usize = 3;
const WATCH: usize = 4;

#[derive(Default)]
pub(super) struct Inspector {
    pub problem: Option<String>,
    /// Loader to install temporarily. None when the game has its own.
    pub plan: Option<&'static crate::bridges::Runtime>,
    tab: usize,
    query: [String; TABS],
    lookup: String,
    class: String,
    target: String,
    /// Row group and ID with its kind.
    watched: BTreeMap<(String, String), String>,
    /// The rows this connection was asked to send.
    view: Option<&'static str>,
    drafts: BTreeMap<(String, String), String>,
}

pub(super) fn command(action: &str, id: &str, kind: &str, value: String) -> Edit {
    Edit::Unity {
        action: action.into(),
        id: id.into(),
        kind: kind.into(),
        value,
    }
}

pub(super) fn valid(kind: &str, value: &str) -> bool {
    match kind {
        "Int" => value.parse::<i32>().is_ok(),
        // Stored as 2n + 1 in 32 bits.
        "Tagged" => value
            .parse::<i32>()
            .is_ok_and(|n| n.checked_mul(2).is_some()),
        "Long" => value.parse::<i64>().is_ok(),
        "Short" => value.parse::<i16>().is_ok(),
        "SByte" => value.parse::<i8>().is_ok(),
        "UInt" => value.parse::<u32>().is_ok(),
        "UShort" => value.parse::<u16>().is_ok(),
        "Byte" => value.parse::<u8>().is_ok(),
        "Double" => value.parse::<f64>().is_ok_and(f64::is_finite),
        "Float" => value.parse::<f32>().is_ok_and(f32::is_finite),
        "String" => true,
        _ => false,
    }
}

impl Inspector {
    pub(super) fn clear_session(&mut self) {
        self.watched.clear();
        self.view = None;
        self.drafts.clear();
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        engine: EngineKind,
        session: Option<&Session>,
        state: &SharedState,
        translator: &Translator,
        message: &mut String,
    ) {
        let unreal = engine == EngineKind::Unreal;
        let godot = matches!(engine, EngineKind::Godot { .. });
        let unity = !unreal && !godot;
        let (globals, inspector) = match engine {
            EngineKind::Unreal => ("Globals", "Object & Property Inspector"),
            EngineKind::Godot { .. } => ("Autoloads & Globals", "Node & Property Inspector"),
            _ => ("PlayerPrefs", "Class & Object Inspector"),
        };
        ui.horizontal_wrapped(|ui| {
            for (i, title) in [
                "Speed & TimeScale",
                globals,
                inspector,
                "Search by Value",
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
            self.view = None;
            ui.weak(if unreal {
                "Connect to an Unreal game to inspect live values."
            } else if godot {
                "Connect to a Godot game to inspect live values."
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
        let view = match self.tab {
            0 => "none",
            1 if !unity => "global",
            1 => "pref",
            2 => "field",
            SEARCH => "match",
            _ => "watch",
        };
        if self.view != Some(view) {
            if self.view.is_none() {
                for ((group, id), kind) in &self.watched {
                    let id = format!("{group} {id}");
                    send(locks, command("pin", &id, kind, "true".into()));
                }
            }
            send(locks, command("view", view, "", String::new()));
            self.view = Some(view);
        }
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
                        egui::Slider::new(&mut scale, (if unity { 0.0 } else { 0.05 })..=10.0)
                            .step_by(0.05),
                    )
                    .changed()
                {
                    send(locks, command("scale", "", "Float", scale.to_string()));
                }
            });
            ui.horizontal_wrapped(|ui| {
                for speed in [0.0, 0.5, 1.0, 2.0, 4.0] {
                    if !unity && speed == 0.0 {
                        continue;
                    }
                    if ui.button(format!("{speed}×")).clicked() {
                        send(locks, command("scale", "", "Float", speed.to_string()));
                    }
                }
            });
            ui.weak(if unreal {
                "WorldSettings.TimeDilation · Games may override this value."
            } else if godot {
                "Engine.time_scale · Games may override this value or use real time."
            } else {
                "0× pauses scaled time. Games may override this value or use unscaled time."
            });
            return;
        }
        if unreal && self.tab == 1 {
            ui.weak("Game instance, game state and mode, player state, controller and pawn");
        } else if unreal && self.tab == 2 {
            ui.weak("Player controllers, player states, pawns and one additional class");
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.class)
                        .hint_text("Short class name")
                        .char_limit(128),
                );
                if ui.button("Find class").clicked() && !self.class.trim().is_empty() {
                    send(
                        locks,
                        command("lookup", self.class.trim(), "", String::new()),
                    );
                }
            });
        } else if self.tab == 2 || godot && self.tab == 1 {
            ui.weak(if !godot {
                "Large games show the first 4,096 fields. Narrow them by class or object name."
            } else if self.tab == 1 {
                "Values of autoloads, the singletons of a Godot game, including their dictionaries, lists and resources. Many games keep money and progress here. Large tables are shortened until you enter a name."
            } else {
                "Values of scripts in the current scene, including dictionaries, lists and resources. Large games are shortened until you enter a name."
            });
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.class)
                        .hint_text(if godot {
                            "Part of a script, node or value name"
                        } else {
                            "Part of a class or object name"
                        })
                        .char_limit(128),
                );
                if ui.button("Find in game").clicked() {
                    send(
                        locks,
                        command("class", self.class.trim(), "", String::new()),
                    );
                }
            });
        } else if self.tab == SEARCH {
            self.search(ui, data.matches, data.searching, |edit| send(locks, edit));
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
            if self.tab < SEARCH && ui.button("Rescan").clicked() {
                send(locks, command("scan", "", "", String::new()));
            }
        });
        let needle = self.query[self.tab].trim().to_lowercase();
        let rows: Vec<_> = data
            .rows
            .iter()
            .filter(|row| match self.tab {
                1 => row.group == if unity { "pref" } else { "global" },
                2 => row.group == "field",
                SEARCH => row.group == "match",
                _ => self
                    .watched
                    .contains_key(&(row.group.clone(), row.id.clone())),
            })
            .filter_map(|row| {
                let [name, class, owner] = [&row.name, &row.class_name, &row.owner]
                    .map(|text| translator.display_with_original(text));
                let label = if row.group == "pref" {
                    format!("PlayerPrefs · {name}")
                } else if godot {
                    // As the game's own scripts would write it.
                    format!("{owner}.{name} · {class} #{}", row.instance)
                } else {
                    format!("{class} · {owner} #{} · {name}", row.instance)
                };
                (needle.is_empty()
                    || [&label, &row.value]
                        .iter()
                        .any(|v| v.to_lowercase().contains(&needle)))
                .then_some((row, label))
            })
            .collect();
        ui.weak(format!(
            "{} values shown · {} watched",
            rows.len(),
            self.watched.len()
        ));
        if self.tab == WATCH && self.watched.is_empty() {
            ui.weak("Choose Watch next to a value in another tab.");
        }
        let mut scroll = egui::ScrollArea::vertical().id_salt(("unity", self.tab));
        if changed {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        scroll.show_rows(ui, 76., rows.len(), |ui, range| {
            for i in range {
                let (row, label) = &rows[i];
                ui.push_id((&row.group, &row.id), |ui| {
                    let restore = command(&row.group, &row.id, &row.kind, row.value.clone());
                    highlight(ui, locks.contains_key(&restore.key()), 70.);
                    ui.add(egui::Label::new(label).truncate())
                        .on_hover_text(label);
                    ui.horizontal_wrapped(|ui| {
                        if row.kind == "Bool" || valid(&row.kind, &row.value) {
                            lock_button(ui, locks, restore);
                        }
                        if let Some(watch) = self.watch(ui, row) {
                            let id = format!("{} {}", row.group, row.id);
                            send(locks, command("pin", &id, &row.kind, watch.to_string()));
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

    fn search(&mut self, ui: &mut Ui, matches: usize, searching: bool, mut send: impl FnMut(Edit)) {
        ui.weak("Scan for a number shown in the game. Change it in the game, enter the new number and filter until few results remain. Then edit or lock one.");
        ui.horizontal_wrapped(|ui| {
            let field = ui.add(
                egui::TextEdit::singleline(&mut self.target)
                    .hint_text("100, 500 or 25.5")
                    .char_limit(32)
                    .desired_width(120.),
            );
            let value = self.target.trim().to_owned();
            let ready = !searching && value.parse::<f64>().is_ok_and(f64::is_finite);
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let first = ui.add_enabled(ready, egui::Button::new("First Scan"));
            let next = ui.add_enabled(
                ready && matches > 0,
                egui::Button::new("Next Scan (Filter)"),
            );
            if next.clicked() || enter && ready && matches > 0 {
                send(command("filter", "", "", value));
            } else if first.clicked() || enter && ready {
                send(command("find", "", "", value));
            }
            if ui
                .add_enabled(searching || matches > 0, egui::Button::new("Clear"))
                .clicked()
            {
                send(command("clear", "", "", String::new()));
            }
            if searching {
                ui.spinner();
                ui.label("Scanning…");
            } else {
                ui.label(match matches {
                    0 => "No matches".into(),
                    1 => "1 match".into(),
                    501.. => format!("{matches} matches · first 500 shown"),
                    _ => format!("{matches} matches"),
                });
            }
        });
    }

    /// The new state if Watch was toggled.
    fn watch(&mut self, ui: &mut Ui, row: &UnityRow) -> Option<bool> {
        let key = (row.group.clone(), row.id.clone());
        let mut watch = self.watched.contains_key(&key);
        if !ui.toggle_value(&mut watch, "Watch").changed() {
            return None;
        }
        if watch {
            self.watched.insert(key, row.kind.clone());
        } else {
            self.watched.remove(&key);
        }
        Some(watch)
    }

    fn edit(&mut self, ui: &mut Ui, row: &UnityRow) -> Option<String> {
        let key = (row.group.clone(), row.id.clone());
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
    assert!(valid("Double", "1e60") && valid("Long", "5000000000"));
    assert!(!valid("Byte", "256") && !valid("UInt", "-1"));
}
