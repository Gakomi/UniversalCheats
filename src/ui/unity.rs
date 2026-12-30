use super::{
    bulk::{Action, Bulk},
    lock_button,
    quick::{self, Quick, command, valid},
    ram, scan, search, submit, theme, widgets,
};
use crate::{
    bridges::Session,
    detector::EngineKind,
    state::{GameState, Held, MATCH, SharedState, Target},
    translator::Translator,
};
use eframe::egui::{self, Ui};

const TABS: usize = 5;
const SEARCH: usize = 3;
/// Only for Unreal games on Android.
const WORLD: usize = 4;
/// How many values a bulk lock may follow by name.
const FOLLOWED: usize = 64;

#[derive(Default)]
pub(super) struct Inspector {
    pub problem: Option<String>,
    /// Loader to install temporarily. None when the game has its own.
    pub plan: Option<&'static crate::bridges::Runtime>,
    tab: usize,
    query: [String; TABS],
    lookup: String,
    class: String,
    bulk: Bulk,
    finder: search::Panel,
    world: super::world::Page,
    /// The rows this connection was asked to send.
    view: Option<&'static str>,
}

impl Inspector {
    pub(super) fn tabs(&mut self, ui: &mut Ui, quick: &mut Quick, engine: EngineKind, world: bool) {
        let (globals, inspector) = match engine {
            EngineKind::Unreal => ("Globals", "Object & Property Inspector"),
            EngineKind::Genome { .. } => ("Character", "All Player Values"),
            EngineKind::Sims4 => ("Household", "All Sim Values"),
            EngineKind::Godot { .. } => ("Autoloads & Globals", "Node & Property Inspector"),
            _ => ("PlayerPrefs", "Class & Object Inspector"),
        };
        let titles = [
            "Speed & TimeScale",
            globals,
            inspector,
            "Search by Value",
            "World",
        ];
        let shown = if world { TABS } else { WORLD };
        // The bridge for this engine cannot change the speed.
        let first = usize::from(matches!(
            engine,
            EngineKind::Genome { .. } | EngineKind::Sims4
        ));
        self.tab = self.tab.clamp(first, shown - 1);
        for (i, title) in titles.into_iter().enumerate().take(shown).skip(first) {
            quick::tab(ui, quick, &mut self.tab, i, title);
        }
    }

    pub(super) fn searching(&self) -> bool {
        self.tab == SEARCH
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
            WORLD => "world",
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
        // The choice of Process RAM, if this game has it.
        mut ram: Option<&mut bool>,
    ) {
        let unreal = engine == EngineKind::Unreal;
        let godot = matches!(engine, EngineKind::Godot { .. });
        let genome = matches!(engine, EngineKind::Genome { .. });
        let sims = engine == EngineKind::Sims4;
        // They search by themselves, and name a value without its object.
        let character = genome || sims;
        let unity = !unreal && !godot && !character;
        let Some(session) = session.filter(|s| s.live()) else {
            ui.weak(if unreal {
                "Connect to an Unreal game to inspect live values."
            } else if godot {
                "Connect to a Godot game to inspect live values."
            } else if genome {
                "Connect to the game to see your character."
            } else if sims {
                "Connect to the game and load a household to see your Sims."
            } else {
                "Connect to a supported Unity game to inspect live values."
            });
            if let Some(ram) = ram.filter(|_| self.tab == SEARCH) {
                ram::offer(ui, ram, engine);
            }
            return;
        };
        let mut state = state.lock().unwrap();
        if self.tab == 0 && !state.unity.speed_available {
            let reason = "The speed of this game cannot be changed. It was built without Unity's time scale, as it never uses it.";
            let message = &state.unity.message;
            widgets::banner(ui, if message.is_empty() { reason } else { message });
            return;
        }
        if self.tab == 0 {
            super::speed_bar(ui, session, &mut state, message);
        }
        let GameState {
            unity: data, held, ..
        } = &mut *state;
        let mut send = |held: &mut Held, edit| *message = submit(session, &mut held.locks, edit);
        let mut scanned = None;
        if !data.message.is_empty() {
            widgets::banner(ui, &data.message);
        }
        if self.tab == WORLD {
            let Some(world) = &data.world else { return };
            if !self.world.show(ui, world, &mut |edit| send(held, edit)) {
                return;
            }
        }
        if self.tab == 0 {
            ui.collapsing("Advanced · one-time scale and lock", |ui| {
                let mut scale = data.scale;
                let restore = command("scale", "", "Float", scale.to_string());
                theme::row(ui, 0, held.locks.contains_key(&restore.key()), 34.);
                ui.horizontal(|ui| {
                    lock_button(ui, &mut held.locks, restore, &mut quick.editor);
                    if ui
                        .add(
                            egui::Slider::new(&mut scale, (if unity { 0.0 } else { 0.05 })..=10.0)
                                .step_by(0.05),
                        )
                        .changed()
                    {
                        send(held, command("scale", "", "Float", scale.to_string()));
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
                    widgets::field(&mut self.class)
                        .hint_text("Short class name")
                        .char_limit(128),
                );
                if ui.button("Find class").clicked() && !self.class.trim().is_empty() {
                    send(
                        held,
                        command("lookup", self.class.trim(), "", String::new()),
                    );
                }
            });
        } else if genome && self.tab == 1 {
            ui.weak("Skills, perks and points of your character. Equipment bonuses are not part of them. The game recalculates some values only when you change your equipment or load a save.");
        } else if sims && self.tab == 1 {
            ui.weak("Simoleons, and the needs, skills and jobs of your household. A skill is listed once the Sim has learned a part of it.");
        } else if self.tab == 2 || godot && self.tab == 1 {
            ui.weak(if sims {
                "Everything the game counts for your Sims, also hidden values. Changing those can have side effects, so save first."
            } else if genome {
                "Values of every component of your character, such as movement, combat and party."
            } else if !godot {
                "Large games show the first 4,096 fields. Narrow them by class or object name."
            } else if self.tab == 1 {
                "Values of autoloads, the singletons of a Godot game, including their dictionaries, lists and resources. Many games keep money and progress here. Large tables are shortened until you enter a name."
            } else {
                "Values of scripts in the current scene, including dictionaries, lists and resources. Large games are shortened until you enter a name."
            });
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    widgets::field(&mut self.class)
                        .hint_text(if sims {
                            "Part of a Sim or value name"
                        } else if genome {
                            "Part of a component or value name"
                        } else if godot {
                            "Part of a script, node or value name"
                        } else {
                            "Part of a class or object name"
                        })
                        .char_limit(128),
                );
                if ui.button("Find in game").clicked() {
                    send(held, command("class", self.class.trim(), "", String::new()));
                }
            });
        } else if self.tab == SEARCH && !godot && !character {
            let mode = |ui: &mut Ui| {
                if let Some(ram) = ram.as_deref_mut() {
                    ram::mode(ui, ram, engine);
                }
            };
            scanned = self.finder.show(ui, engine, session, data, mode).err();
        } else if self.tab == SEARCH {
            let rows = data.rows.iter().filter(|row| row.group == MATCH).count();
            let progress = scan::Progress {
                results: data.matches,
                shown: scan::shown(data.matches, rows),
                searching: data.searching,
                can_back: data.can_back,
            };
            let valid = |text: &str| Target::parse(text).is_some();
            let mode = |ui: &mut Ui| {
                if let Some(ram) = ram.as_deref_mut() {
                    ram::mode(ui, ram, engine);
                }
            };
            if let Some(command) = bar.show(ui, &progress, valid, mode) {
                send(held, command.edit(""));
            }
        } else if self.tab == 1 {
            ui.weak("PlayerPrefs edits are saved to disk. Back up your game preferences first.");
            ui.horizontal_wrapped(|ui| {
                ui.add(widgets::field(&mut self.lookup).hint_text("Exact preference key"));
                if ui.button("Look up").clicked() && !self.lookup.is_empty() {
                    send(held, command("lookup", &self.lookup, "", String::new()));
                }
            });
        }
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            let hint = "Filter this list by name, class, translation or value";
            changed = widgets::search(ui, &mut self.query[self.tab], hint, 330.).changed();
            if self.tab < SEARCH && ui.button("Rescan").clicked() {
                send(held, command("scan", "", "", String::new()));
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
                WORLD => row.group == "world",
                _ => row.group == MATCH,
            })
            .inspect(|_| total += 1)
            .filter_map(|row| {
                let [name, class, owner] = [&row.name, &row.class_name, &row.owner]
                    .map(|text| translator.display_with_original(text));
                let label = if row.group == "pref" {
                    format!("PlayerPrefs · {name}")
                } else if row.group == "world" {
                    // Its object is named above the list.
                    name
                } else if godot {
                    // As the game's own scripts would write it.
                    format!("{owner}.{name} · {class} #{}", row.instance)
                } else if character {
                    format!("{name} · {class}")
                } else if row.widget {
                    format!("[Widget] {class} · {owner} #{} · {name}", row.instance)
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
        let label = if needle.is_empty() {
            format!("{total} values shown")
        } else {
            format!("{} of {total} values match the filter above", rows.len())
        };
        if let Some(action) = self.bulk.show(ui, &label, rows.len()) {
            let edits = rows.iter().filter(|(row, _)| !row.gone).map(|(row, _)| {
                // Following too many objects by name would slow the game down.
                if action == Action::Lock && rows.len() <= FOLLOWED {
                    return quick.lock_edit(data, held, row);
                }
                let (group, id) = quick.address(data, held, row);
                command(&group, &id, &row.kind, row.value.clone())
            });
            let edits = edits.collect();
            self.bulk.apply(&action, edits, held);
        }
        let mut scroll = widgets::list(ui, ("unity", self.tab));
        if changed {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        let columns =
            search::Columns::of(ui).filter(|_| self.tab == SEARCH && !godot && !character);
        if let Some(columns) = columns.as_ref().filter(|_| !rows.is_empty()) {
            columns.header(ui, engine);
        }
        let height = if columns.is_some() { 32. } else { 60. };
        scroll.show_rows(ui, height, rows.len(), |ui, range| {
            for i in range {
                let (row, label) = &rows[i];
                ui.push_id((&row.group, &row.id), |ui| {
                    let (action, id) = quick.address(data, held, row);
                    let now = command(&action, &id, &row.kind, row.value.clone());
                    theme::row(ui, i, held.locks.contains_key(&now.key()), height);
                    let gone = |ui: &mut Ui| {
                        ui.weak("Gone").on_hover_text(
                            "The game has destroyed this object. The next scan drops it.",
                        );
                    };
                    if let Some(columns) = &columns {
                        let [name, class, owner] = [&row.name, &row.class_name, &row.owner]
                            .map(|text| translator.display_with_original(text));
                        let prefix = if row.widget { "[Widget] " } else { "" };
                        let owner = format!("{prefix}{owner} #{}", row.instance);
                        let previous = row.previous.as_deref().unwrap_or_default();
                        let mut edit = None;
                        // Both parts of the row need it, one after the other.
                        let quick = std::cell::RefCell::new(&mut *quick);
                        columns.row(
                            ui,
                            [&owner, &class, &name, &row.kind, previous],
                            |ui| {
                                if !row.gone {
                                    let quick = &mut quick.borrow_mut();
                                    if valid(&row.kind, &row.value) {
                                        quick.lock_row(ui, data, row, held, &now);
                                    }
                                    quick.star_row(ui, data, row, held);
                                }
                            },
                            |ui| {
                                if row.gone {
                                    gone(ui);
                                } else {
                                    let editor = &mut quick.borrow_mut().editor;
                                    edit = editor.show(ui, &now, &row.name);
                                }
                            },
                        );
                        if let Some(edit) = edit {
                            send(held, edit);
                        }
                        return;
                    }
                    ui.spacing_mut().item_spacing.y = 4.;
                    // A phone has no room for the previous value beside the editor.
                    let narrow = ui.available_width() < 560.;
                    let previous = |ui: &mut Ui| {
                        if let Some(previous) = &row.previous {
                            scan::previous_label(ui, previous);
                        }
                    };
                    let line = egui::vec2(ui.available_width(), 24.);
                    let layout = egui::Layout::right_to_left(egui::Align::Center);
                    ui.allocate_ui_with_layout(line, layout, |ui| {
                        if narrow {
                            previous(ui);
                        }
                        quick::name_label(ui, ui.available_width(), label);
                    });
                    ui.horizontal(|ui| {
                        ui.set_height(32.);
                        if row.gone {
                            gone(ui);
                            return;
                        }
                        if valid(&row.kind, &row.value) {
                            quick.lock_row(ui, data, row, held, &now);
                        }
                        quick.star_row(ui, data, row, held);
                        if row.group == "world" && row.kind == "Object" && row.value != "None" {
                            let button = ui.add(widgets::chip("→"));
                            if button.on_hover_text("Open this object").clicked() {
                                send(held, command("follow", &row.id, "", String::new()));
                            }
                        }
                        ui.weak(&row.kind);
                        if let Some(edit) = quick.editor.show(ui, &now, &row.name) {
                            send(held, edit);
                        }
                        if !narrow {
                            previous(ui);
                        }
                    });
                });
            }
        });
        if let Some(problem) = scanned {
            *message = problem;
        }
    }
}
