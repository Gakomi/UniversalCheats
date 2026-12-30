use super::{
    quick::{self, MEMORY_KINDS as KINDS, Quick, command, valid},
    scan, submit, theme,
    tools::Tools,
    widgets,
};
use crate::{
    bridges::{DatabaseLabel, Edit, Session, database_labels},
    detector::{EngineKind, Game},
    state::{Held, MATCH, PATH, SharedState, UnityRow, UnityState},
    translator::Translator,
};
use eframe::egui::{self, RichText, Ui};

#[derive(Clone, Copy, Default, PartialEq)]
enum Tab {
    #[default]
    Search,
    Labels,
    Pointers,
    Lua,
}

#[derive(Default)]
pub(super) struct Inspector {
    tab: Tab,
    kind: usize,
    query: String,
    database: Vec<DatabaseLabel>,
    pub tools: Tools,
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

    /// Starts with a search for all common types.
    pub(super) fn any_type() -> Self {
        Self {
            kind: KINDS.len(),
            ..Default::default()
        }
    }

    pub(super) fn tabs(&mut self, ui: &mut Ui, quick: &mut Quick) {
        quick::tab(ui, quick, &mut self.tab, Tab::Search, "Search by Value");
        if !self.database.is_empty() {
            quick::tab(ui, quick, &mut self.tab, Tab::Labels, "Database Labels");
        }
        quick::tab(ui, quick, &mut self.tab, Tab::Pointers, "Pointer Scan");
        let lua = if self.tools.running() {
            "● Lua (running)"
        } else {
            "Lua"
        };
        quick::tab(ui, quick, &mut self.tab, Tab::Lua, lua);
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        bar: &mut scan::Bar,
        quick: &mut Quick,
        session: Option<&Session>,
        state: &SharedState,
        translator: &Translator,
        message: &mut String,
        mode: impl FnOnce(&mut Ui),
    ) {
        if self.tools.running() && self.tab != Tab::Lua {
            ui.colored_label(
                theme::AMBER,
                "● A Lua script is running and can change the game.",
            );
        }
        match self.tab {
            // Both take the lock of the state themselves.
            Tab::Pointers => {
                // Values that are pinned, locked or found by a path.
                let known: Vec<UnityRow> = state
                    .lock()
                    .unwrap()
                    .unity
                    .rows
                    .iter()
                    .filter(|r| r.group == PATH || (r.group == MATCH && r.owner.is_empty()))
                    .cloned()
                    .collect();
                return self.tools.pointers.show(ui, quick, state, &known);
            }
            Tab::Lua => return self.tools.lua.show(ui, state),
            _ => (),
        }
        let mut state = state.lock().unwrap();
        if self.tab == Tab::Labels {
            state.names = self.labels(ui, quick, translator);
            return;
        }
        let Some(session) = session.filter(|s| s.live()) else {
            ui.weak("Connect to an offline single-player game to search its memory.");
            return;
        };
        let state = &mut *state;
        state.names = quick.names();
        let (data, held) = (&state.unity, &mut state.held);
        let mut send = |held: &mut Held, edit| *message = submit(session, &mut held.locks, edit);
        if !data.message.is_empty() {
            widgets::banner(ui, &data.message);
        }
        // Pinned and locked values are sent as well.
        let rows: Vec<_> = data.rows.iter().filter(|row| row.owner == MATCH).collect();
        let progress = scan::Progress {
            results: data.matches,
            shown: scan::shown(data.matches, rows.len()),
            searching: data.searching,
            can_back: data.can_back,
        };
        let mut live = !data.paused;
        if ui.checkbox(&mut live, "Live refresh").changed() {
            send(held, command("live", "", "", live.to_string()));
        }
        let all = (
            "All",
            "All (i32 + i64 + f32 + f64)",
            "Search all four common types",
        );
        let (kind, title, _) = KINDS.get(self.kind).copied().unwrap_or(all);
        let types = |ui: &mut Ui| {
            mode(ui);
            egui::ComboBox::from_id_salt("wolf-kind")
                .selected_text(title)
                .width(180.)
                .show_ui(ui, |ui| {
                    for (i, (_, title, hint)) in KINDS.iter().chain([&all]).enumerate() {
                        ui.selectable_value(&mut self.kind, i, *title)
                            .on_hover_text(*hint);
                    }
                })
                .response
                .on_hover_text("Type for the next first scan. Start with i32.");
        };
        if let Some(command) = bar.show(ui, &progress, |text| valid(kind, text), types) {
            send(held, command.edit(kind));
        }
        if !rows.is_empty()
            && let Some(action) = bar
                .bulk
                .show(ui, &format!("{} shown", rows.len()), rows.len())
        {
            let edits = rows.iter().map(|row| edit_of(row)).collect();
            bar.bulk.apply(&action, edits, held);
        }
        let mut chosen = None;
        widgets::list(ui, "wolf").show_rows(ui, 34., rows.len(), |ui, range| {
            for index in range {
                let row = rows[index];
                let locked = held.locks.contains_key(&edit_of(row).key());
                theme::row(ui, index, locked, 32.);
                ui.push_id(&row.id, |ui| {
                    if result(ui, quick, data, row, translator, held, &mut send) {
                        chosen = Some((row.name.clone(), row.kind.clone()));
                    }
                });
            }
        });
        if let Some((address, kind)) = chosen {
            let pointers = &mut self.tools.pointers;
            pointers.target = address;
            pointers.kind = KINDS.iter().position(|k| k.0 == kind).unwrap_or_default();
            self.tab = Tab::Pointers;
        }
    }

    /// Lists the database. Returns the names on screen, so that only those are
    /// translated.
    fn labels(&mut self, ui: &mut Ui, quick: &mut Quick, translator: &Translator) -> Vec<String> {
        ui.weak("Names from the game's database. They do not show where a value is stored: find the value first, choose ☆, then name it here.");
        let changed = ui
            .add(
                widgets::field(&mut self.query)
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
        let mut scroll = widgets::list(ui, "wolf-labels");
        if changed {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        scroll
            .show_rows(ui, 30., shown.len(), |ui, range| {
                let mut names = Vec::new();
                for i in range {
                    let label = shown[i];
                    ui.push_id(i, |ui| {
                        ui.horizontal(|ui| {
                            ui.set_height(30.);
                            quick.label_menu(ui, &label.name);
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

/// What sets this row to its value.
fn edit_of(row: &UnityRow) -> Edit {
    command(MATCH, &row.id, &row.kind, row.value.clone())
}

/// One search result, which has an address instead of a name.
fn result(
    ui: &mut Ui,
    quick: &mut Quick,
    data: &UnityState,
    row: &UnityRow,
    translator: &Translator,
    held: &mut Held,
    send: &mut impl FnMut(&mut Held, Edit),
) -> bool {
    let now = edit_of(row);
    let mut pointer_scan = false;
    ui.horizontal(|ui| {
        ui.set_height(32.);
        if valid(&row.kind, &row.value) {
            quick.lock_row(ui, data, row, held, &now);
        }
        quick.star_row(ui, data, row, held);
        pointer_scan = ui
            .small_button("⤳")
            .on_hover_text("Pointer scan for this address")
            .clicked();
        ui.monospace(&row.name);
        ui.weak(quick::kind_label(&row.kind));
        let label = quick.label(data, held, row).map(str::to_owned);
        let name = label.clone().unwrap_or_default();
        if let Some(edit) = quick.editor.show(ui, &now, &name) {
            send(held, edit);
        }
        quick.bind_menu(ui, data, row, held);
        if let Some(previous) = &row.previous {
            scan::previous_label(ui, previous);
        }
        if let Some(label) = label {
            let label = translator.display_with_original(&label);
            ui.add(egui::Label::new(label).truncate());
        }
    });
    pointer_scan
}
