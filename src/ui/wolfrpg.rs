use super::{
    highlight, lock_button,
    quick::{self, MEMORY_KINDS as KINDS, Quick, command, valid},
    scan, submit,
};
use crate::{
    bridges::{DatabaseLabel, Edit, Session, database_labels},
    detector::{EngineKind, Game},
    state::{Locks, MATCH, SharedState, UnityRow, UnityState},
    translator::Translator,
};
use eframe::egui::{self, RichText, Ui};

#[derive(Clone, Copy, Default, PartialEq)]
enum Tab {
    #[default]
    Search,
    Labels,
}

#[derive(Default)]
pub(super) struct Inspector {
    tab: Tab,
    kind: usize,
    query: String,
    database: Vec<DatabaseLabel>,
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

    pub(super) fn tabs(&mut self, ui: &mut Ui, quick: &mut Quick) {
        quick::tab(ui, quick, &mut self.tab, Tab::Search, "Search by Value");
        if !self.database.is_empty() {
            quick::tab(ui, quick, &mut self.tab, Tab::Labels, "Database Labels");
        }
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
    ) {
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
        let (data, locks) = (&state.unity, &mut state.locks);
        let mut send = |locks: &mut Locks, edit| *message = submit(session, locks, edit);
        if !data.message.is_empty() {
            super::status_banner(ui, &data.message);
        }
        // Pinned and locked values are sent as well.
        let rows: Vec<_> = data.rows.iter().filter(|row| row.owner == MATCH).collect();
        let progress = scan::Progress {
            results: data.matches,
            shown: scan::shown(data.matches, rows.len()),
            searching: data.searching,
        };
        let mut live = !data.paused;
        if ui.checkbox(&mut live, "Live refresh").changed() {
            send(locks, command("live", "", "", live.to_string()));
        }
        let all = (
            "All",
            "All (i32 + i64 + f32 + f64)",
            "Search all four common types",
        );
        let (kind, title, _) = KINDS.get(self.kind).copied().unwrap_or(all);
        let types = |ui: &mut Ui| {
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
            send(locks, command.edit(kind));
        }
        egui::ScrollArea::vertical()
            .id_salt("wolf")
            .auto_shrink(false)
            .show_rows(ui, 34., rows.len(), |ui, range| {
                for row in &rows[range] {
                    ui.push_id(&row.id, |ui| {
                        result(ui, quick, data, row, translator, locks, &mut send);
                    });
                }
            });
    }

    /// Lists the database. Returns the names on screen, so that only those are
    /// translated.
    fn labels(&mut self, ui: &mut Ui, quick: &mut Quick, translator: &Translator) -> Vec<String> {
        ui.weak("Names from the game's database. They do not show where a value is stored: find the value first, choose ☆, then name it here.");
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

/// One search result, which has an address instead of a name.
fn result(
    ui: &mut Ui,
    quick: &mut Quick,
    data: &UnityState,
    row: &UnityRow,
    translator: &Translator,
    locks: &mut Locks,
    send: &mut impl FnMut(&mut Locks, Edit),
) {
    let now = command(MATCH, &row.id, &row.kind, row.value.clone());
    highlight(ui, locks.contains_key(&now.key()), 32.);
    ui.horizontal(|ui| {
        ui.set_height(32.);
        if valid(&row.kind, &row.value) {
            lock_button(ui, locks, now.clone());
        }
        quick.star_row(ui, data, row, locks);
        ui.monospace(&row.name);
        ui.weak(quick::kind_label(&row.kind));
        if let Some(edit) = quick.editor.show(ui, &now) {
            send(locks, edit);
        }
        quick.bind_menu(ui, row);
        if let Some(previous) = &row.previous {
            scan::previous_label(ui, previous);
        }
        if let Some(label) = quick.label(row) {
            let label = translator.display_with_original(label);
            ui.add(egui::Label::new(label).truncate());
        }
    });
}
