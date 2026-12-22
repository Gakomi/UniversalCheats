use super::{
    highlight, lock_button, submit,
    unity::{command, valid},
};
use crate::{
    bridges::{DatabaseLabel, Edit, Session, database_labels},
    detector::{EngineKind, Game},
    state::{Locks, SharedState, UnityRow},
    translator::Translator,
};
use eframe::egui::{self, RichText, Ui};
use std::collections::BTreeMap;

const KINDS: [(&str, &str, &str); 5] = [
    ("Int", "i32", "Whole number. Used by WOLF RPG variables."),
    ("Long", "i64", "Large whole number"),
    ("Float", "f32", "Decimal number"),
    ("Double", "f64", "Precise decimal number"),
    ("Tagged", "i32 · 2n+1", "Whole number stored as 2n+1"),
];

#[derive(Clone, Copy, Default, PartialEq)]
enum Tab {
    #[default]
    Search,
    Watch,
    Labels,
}

struct Watched {
    label: String,
    kind: String,
}

#[derive(Default)]
pub(super) struct Inspector {
    tab: Tab,
    kind: usize,
    target: String,
    query: String,
    database: Vec<DatabaseLabel>,
    /// By row ID, which is an address and a type.
    watched: BTreeMap<String, Watched>,
    drafts: BTreeMap<String, String>,
}

fn kind_label(kind: &str) -> &str {
    KINDS.iter().find(|k| k.0 == kind).map_or(kind, |k| k.1)
}

impl Inspector {
    pub(super) fn new(game: &Game) -> Self {
        Self {
            database: if game.engine == EngineKind::WolfRpg {
                database_labels(game)
            } else {
                Vec::new()
            },
            ..Default::default()
        }
    }

    /// Addresses mean nothing in another run of the game.
    pub(super) fn clear_session(&mut self) {
        self.watched.clear();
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
            ui.selectable_value(&mut self.tab, Tab::Search, "Search by Value");
            ui.selectable_value(&mut self.tab, Tab::Watch, "Watchlist");
            if !self.database.is_empty() {
                ui.selectable_value(&mut self.tab, Tab::Labels, "Database Labels");
            }
        });
        ui.separator();
        let mut state = state.lock().unwrap();
        if self.tab == Tab::Labels {
            state.names = self.labels(ui, translator);
            return;
        }
        let Some(session) = session.filter(|s| s.live()) else {
            ui.weak("Connect to a WOLF RPG Editor game to search its memory.");
            return;
        };
        let state = &mut *state;
        state.names = self.watched.values().map(|w| w.label.clone()).collect();
        let (data, locks) = (&state.unity, &mut state.locks);
        let mut send = |locks: &mut Locks, edit| *message = submit(session, locks, edit);
        if !data.message.is_empty() {
            super::status_banner(ui, &data.message);
        }
        if self.tab == Tab::Search {
            self.search(ui, data.matches, data.searching, |edit| send(locks, edit));
        } else if self.watched.is_empty() {
            ui.weak("Choose Watch next to a search result.");
        } else {
            ui.weak("Type a name for each value, or pick one in Database Labels. The list is cleared on disconnect.");
        }
        let rows: Vec<_> = data
            .rows
            .iter()
            .filter(|row| match self.tab {
                Tab::Search => row.owner == "match",
                _ => self.watched.contains_key(&row.id),
            })
            .collect();
        let gone = self.watched.len().saturating_sub(rows.len());
        if self.tab == Tab::Watch && gone > 0 {
            ui.horizontal(|ui| {
                ui.weak(format!("{gone} no longer in the game's memory"));
                if ui.small_button("Remove").clicked() {
                    self.watched.retain(|id, watched| {
                        let keep = rows.iter().any(|row| row.id == *id);
                        if !keep {
                            send(locks, command("pin", id, &watched.kind, "false".into()));
                        }
                        keep
                    });
                }
            });
        }
        egui::ScrollArea::vertical()
            .id_salt(("wolf", self.tab == Tab::Search))
            .auto_shrink(false)
            .show_rows(ui, 34., rows.len(), |ui, range| {
                for row in &rows[range] {
                    ui.push_id(&row.id, |ui| {
                        self.row(ui, row, translator, locks, &mut send);
                    });
                }
            });
    }

    fn row(
        &mut self,
        ui: &mut Ui,
        row: &UnityRow,
        translator: &Translator,
        locks: &mut Locks,
        send: &mut impl FnMut(&mut Locks, Edit),
    ) {
        let restore = command("match", &row.id, &row.kind, row.value.clone());
        highlight(ui, locks.contains_key(&restore.key()), 32.);
        ui.horizontal(|ui| {
            ui.set_height(32.);
            if valid(&row.kind, &row.value) {
                lock_button(ui, locks, restore);
            }
            let mut watch = self.watched.contains_key(&row.id);
            if ui.toggle_value(&mut watch, "Watch").changed() {
                if watch {
                    let watched = Watched {
                        label: String::new(),
                        kind: row.kind.clone(),
                    };
                    self.watched.insert(row.id.clone(), watched);
                } else {
                    self.watched.remove(&row.id);
                }
                send(locks, command("pin", &row.id, &row.kind, watch.to_string()));
            }
            ui.monospace(&row.name);
            ui.weak(kind_label(&row.kind));
            if let Some(value) = self.edit(ui, row) {
                send(locks, command("match", &row.id, &row.kind, value));
            }
            if let Some(watched) = self.watched.get_mut(&row.id) {
                if self.tab == Tab::Watch {
                    ui.add(
                        egui::TextEdit::singleline(&mut watched.label)
                            .hint_text("Label")
                            .char_limit(64)
                            .desired_width(200.),
                    );
                    if translator.enabled
                        && let Some(english) = translator.english(&watched.label)
                    {
                        ui.add(egui::Label::new(RichText::new(english).weak()).truncate());
                    }
                } else if !watched.label.is_empty() {
                    ui.add(
                        egui::Label::new(translator.display_with_original(&watched.label))
                            .truncate(),
                    );
                }
            }
        });
    }

    fn search(&mut self, ui: &mut Ui, matches: usize, searching: bool, mut send: impl FnMut(Edit)) {
        ui.weak("Scan for a number shown in the game. Change it in the game, enter the new number and filter until few results remain. Then edit or lock one.");
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt("wolf-kind")
                .selected_text(KINDS[self.kind].1)
                .width(105.)
                .show_ui(ui, |ui| {
                    for (i, (_, title, hint)) in KINDS.iter().enumerate() {
                        ui.selectable_value(&mut self.kind, i, *title)
                            .on_hover_text(*hint);
                    }
                })
                .response
                .on_hover_text("Type for the next First Scan. Start with i32.");
            let field = ui.add(
                egui::TextEdit::singleline(&mut self.target)
                    .hint_text("100")
                    .char_limit(32)
                    .desired_width(120.),
            );
            let value = self.target.trim().to_owned();
            let kind = KINDS[self.kind].0;
            let ready = !searching && valid(kind, &value);
            // Results keep the type they were found with.
            let filter = !searching && matches > 0 && value.parse::<f64>().is_ok();
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let first = ui.add_enabled(ready, egui::Button::new("First Scan"));
            let next = ui.add_enabled(filter, egui::Button::new("Next Scan (Filter)"));
            if next.clicked() || enter && filter {
                send(command("filter", "", "", value));
            } else if first.clicked() || enter && ready {
                send(command("find", "", kind, value));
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

    fn edit(&mut self, ui: &mut Ui, row: &UnityRow) -> Option<String> {
        let mut value = self.drafts.get(&row.id).unwrap_or(&row.value).clone();
        let field = ui.add(egui::TextEdit::singleline(&mut value).desired_width(120.));
        if field.changed() {
            self.drafts.insert(row.id.clone(), value.clone());
        }
        let ok = valid(&row.kind, &value);
        if ui.add_enabled(ok, egui::Button::new("Set")).clicked()
            || (ok && field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
        {
            self.drafts.remove(&row.id);
            return Some(value);
        }
        if self.drafts.contains_key(&row.id) && ui.small_button("Reset").clicked() {
            self.drafts.remove(&row.id);
        }
        None
    }

    /// Lists the database. Returns the names on screen, so that only those are
    /// translated.
    fn labels(&mut self, ui: &mut Ui, translator: &Translator) -> Vec<String> {
        ui.weak("Names from the game's database. They do not show where a value is stored: find the value first, choose Watch, then name it here.");
        let changed = ui
            .add(
                egui::TextEdit::singleline(&mut self.query)
                    .hint_text("Search names, tables or translations")
                    .desired_width(330.),
            )
            .changed();
        let needle = self.query.trim().to_lowercase();
        let shown: Vec<_> = self
            .database
            .iter()
            .filter(|label| {
                needle.is_empty()
                    || [&label.name, &label.table].iter().any(|text| {
                        text.to_lowercase().contains(&needle)
                            || translator
                                .english(text)
                                .is_some_and(|en| en.to_lowercase().contains(&needle))
                    })
            })
            .collect();
        ui.weak(format!("{} of {} names", shown.len(), self.database.len()));
        let mut scroll = egui::ScrollArea::vertical()
            .id_salt("wolf-labels")
            .auto_shrink(false);
        if changed {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        let watched = &mut self.watched;
        scroll
            .show_rows(ui, 30., shown.len(), |ui, range| {
                let mut names = Vec::new();
                for i in range {
                    let label = shown[i];
                    ui.push_id(i, |ui| {
                        ui.horizontal(|ui| {
                            ui.set_height(30.);
                            ui.add_enabled_ui(!watched.is_empty(), |ui| {
                                ui.menu_button("Use for…", |ui| {
                                    for (id, value) in watched.iter_mut() {
                                        let address = id.split(' ').next().unwrap_or(id);
                                        let title = format!(
                                            "{:0>8} {}",
                                            address.to_uppercase(),
                                            value.label
                                        );
                                        if ui.button(title).clicked() {
                                            value.label = label.name.clone();
                                            ui.close();
                                        }
                                    }
                                });
                            });
                            ui.label(translator.display_with_original(&label.name));
                            let table = translator.display_with_original(&label.table);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!("{} · {table}", label.database)).weak(),
                                )
                                .truncate(),
                            );
                        });
                    });
                    names.push(label.name.clone());
                    names.push(label.table.clone());
                }
                names
            })
            .inner
    }
}
