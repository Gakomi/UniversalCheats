use super::{
    highlight, lock_button,
    quick::{self, Quick, command, valid},
    scan, submit,
};
use crate::{
    bridges::Session,
    detector::EngineKind,
    state::{GameState, Locks, MATCH, SharedState, Target},
    translator::Translator,
};
use eframe::egui::{self, Ui};

const TABS: usize = 4;
const SEARCH: usize = 3;

#[derive(Default)]
pub(super) struct Inspector {
    pub problem: Option<String>,
    /// Loader to install temporarily. None when the game has its own.
    pub plan: Option<&'static crate::bridges::Runtime>,
    tab: usize,
    query: [String; TABS],
    lookup: String,
    class: String,
    /// The rows this connection was asked to send.
    view: Option<&'static str>,
}

impl Inspector {
    pub(super) fn tabs(&mut self, ui: &mut Ui, quick: &mut Quick, engine: EngineKind) {
        let (globals, inspector) = match engine {
            EngineKind::Unreal => ("Globals", "Object & Property Inspector"),
            EngineKind::Godot { .. } => ("Autoloads & Globals", "Node & Property Inspector"),
            _ => ("PlayerPrefs", "Class & Object Inspector"),
        };
        let titles = ["Speed & TimeScale", globals, inspector, "Search by Value"];
        for (i, title) in titles.into_iter().enumerate() {
            quick::tab(ui, quick, &mut self.tab, i, title);
        }
    }

    /// Asks the game to send only the rows of the open tab. Pinned and locked
    /// values always come.
    pub(super) fn request(&mut self, session: Option<&Session>, engine: EngineKind, quick: bool) {
        let Some(session) = session.filter(|s| s.live()) else {
            self.view = None;
            return;
        };
        let view = match self.tab {
            _ if quick => "none",
            0 => "none",
            1 if matches!(engine, EngineKind::Unity(_)) => "pref",
            1 => "global",
            2 => "field",
            _ => MATCH,
        };
        if self.view != Some(view)
            && session
                .send(command("view", view, "", String::new()))
                .is_ok()
        {
            self.view = Some(view);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        engine: EngineKind,
        bar: &mut scan::Bar,
        quick: &mut Quick,
        session: Option<&Session>,
        state: &SharedState,
        translator: &Translator,
        message: &mut String,
    ) {
        let unreal = engine == EngineKind::Unreal;
        let godot = matches!(engine, EngineKind::Godot { .. });
        let unity = !unreal && !godot;
        let Some(session) = session.filter(|s| s.live()) else {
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
        if self.tab == 0 {
            super::speed_bar(ui, session, &mut state, message);
        }
        let GameState {
            unity: data, locks, ..
        } = &mut *state;
        let mut send = |locks: &mut Locks, edit| *message = submit(session, locks, edit);
        if !data.message.is_empty() {
            super::status_banner(ui, &data.message);
        }
        if self.tab == 0 {
            ui.collapsing("Advanced · one-time scale and lock", |ui| {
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
                ui.weak(if unreal {
                    "WorldSettings.TimeDilation · Games may override this value."
                } else if godot {
                    "Engine.time_scale · Games may override this value or use real time."
                } else {
                    "0× pauses scaled time. Games may override this value or use unscaled time."
                });
            });
            return;
        }
        if unreal && self.tab == 1 {
            ui.weak("Game instance, game state and mode, player state, controller, pawn and the game's own subsystems, with the managers and components they use. Lists, maps and structs are included.");
        } else if unreal && self.tab == 2 {
            ui.weak("Player controllers, player states, pawns and one additional class, including their lists, maps and structs");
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
            let rows = data.rows.iter().filter(|row| row.group == MATCH).count();
            let progress = scan::Progress {
                results: data.matches,
                shown: scan::shown(data.matches, rows),
                searching: data.searching,
            };
            let valid = |text: &str| Target::parse(text).is_some();
            if let Some(command) = bar.show(ui, &progress, valid, |_| ()) {
                send(locks, command.edit(""));
            }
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
                        .hint_text("Filter this list by name, class, translation or value")
                        .desired_width(330.),
                )
                .changed();
            if self.tab < SEARCH && ui.button("Rescan").clicked() {
                send(locks, command("scan", "", "", String::new()));
            }
        });
        let needle = self.query[self.tab].trim().to_lowercase();
        let mut total = 0;
        let rows: Vec<_> = data
            .rows
            .iter()
            .filter(|row| match self.tab {
                1 => row.group == if unity { "pref" } else { "global" },
                2 => row.group == "field",
                _ => row.group == MATCH,
            })
            .inspect(|_| total += 1)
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
        // An empty list may only mean that the filter hides everything.
        ui.weak(if needle.is_empty() {
            format!("{total} values shown")
        } else {
            format!("{} of {total} values match the filter above", rows.len())
        });
        let mut scroll = egui::ScrollArea::vertical().id_salt(("unity", self.tab));
        if changed {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        scroll.show_rows(ui, 76., rows.len(), |ui, range| {
            for i in range {
                let (row, label) = &rows[i];
                ui.push_id((&row.group, &row.id), |ui| {
                    let (action, id) = quick.address(data, row);
                    let now = command(&action, &id, &row.kind, row.value.clone());
                    highlight(ui, locks.contains_key(&now.key()), 58.);
                    ui.add(egui::Label::new(label).truncate())
                        .on_hover_text(label);
                    ui.horizontal_wrapped(|ui| {
                        if valid(&row.kind, &row.value) {
                            lock_button(ui, locks, now.clone());
                        }
                        quick.star_row(ui, data, row, locks);
                        ui.weak(&row.kind);
                        if let Some(edit) = quick.editor.show(ui, &now) {
                            send(locks, edit);
                        }
                        if let Some(previous) = &row.previous {
                            scan::previous_label(ui, previous);
                        }
                    });
                    ui.separator();
                });
            }
        });
    }
}
