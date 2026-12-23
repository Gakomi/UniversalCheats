use super::{
    bulk::Bulk,
    lock_button,
    quick::{self, Quick, editor_width},
    scan, submit, theme, widgets,
};
use crate::{
    bridges::{Edit, Session},
    detector::EngineKind,
    state::{GameState, SharedState},
    translator::Translator,
};
use eframe::egui::Ui;

const SEARCH: usize = 2;

#[derive(Default)]
pub(super) struct Inspector {
    tab: usize,
    searches: [String; SEARCH],
    bulk: Bulk,
}

impl Inspector {
    pub(super) fn tabs(&mut self, ui: &mut Ui, quick: &mut Quick) {
        let titles = ["Store Variables", "Flags (Booleans)", "Search by Value"];
        for (index, title) in titles.into_iter().enumerate() {
            quick::tab(ui, quick, &mut self.tab, index, title);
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
        let Some(session) = session.filter(|s| s.live()) else {
            ui.weak("Launch a Ren'Py game and start or load a story to inspect store values.");
            return;
        };
        let mut state = state.lock().unwrap();
        if self.tab == 0 {
            super::speed_bar(ui, session, &mut state, message);
        }
        if self.tab == SEARCH {
            let engine = EngineKind::RenPy;
            return scan::show(
                ui, bar, quick, engine, session, &mut state, translator, message,
            );
        }
        let search = &mut self.searches[self.tab];
        let changed = ui
            .horizontal(|ui| {
                let width = (ui.available_width() - 40.).min(620.);
                let hint = "Search by name, English translation or value";
                ui.push_id(self.tab, |ui| widgets::search(ui, search, hint, width))
                    .inner
                    .changed()
            })
            .inner;
        let needle = search.trim().to_lowercase();
        let GameState { store, held, .. } = &mut *state;
        let rows: Vec<_> = store
            .iter()
            .filter(|(_, value)| value.is_boolean() == (self.tab == 1))
            .filter_map(|(key, value)| {
                let label = translator.display_with_original(key);
                (needle.is_empty()
                    || label.to_lowercase().contains(&needle)
                    || value.to_string().to_lowercase().contains(&needle))
                .then_some((key, label, value))
            })
            .collect();
        let label = format!("{} matching values", rows.len());
        if let Some(action) = self.bulk.show(ui, &label, rows.len()) {
            let edit = |(key, _, value): &(&String, String, &serde_json::Value)| Edit::Store {
                key: (*key).clone(),
                value: (*value).clone(),
            };
            self.bulk
                .apply(&action, rows.iter().map(edit).collect(), held);
        }
        let locks = &mut held.locks;
        let mut scroll = widgets::list(ui, ("store", self.tab));
        if changed {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        let stacked = ui.available_width() < 560.;
        let height = if stacked { 66. } else { 32. };
        scroll.show_rows(ui, height, rows.len(), |ui, range| {
            for index in range {
                let (key, label, value) = &rows[index];
                let now = Edit::Store {
                    key: (*key).clone(),
                    value: (*value).clone(),
                };
                let mut edited = None;
                ui.push_id(key, |ui| {
                    theme::row(ui, index, locks.contains_key(&now.key()), height);
                    ui.horizontal(|ui| {
                        ui.set_height(32.);
                        ui.add_enabled_ui(quick::lockable(&now), |ui| {
                            lock_button(ui, locks, now.clone(), &mut quick.editor);
                        });
                        quick.star(ui, now.key());
                        let width = if stacked {
                            ui.available_width()
                        } else {
                            ui.available_width() - editor_width(ui.max_rect().width())
                        };
                        quick::name_label(ui, width.max(80.), label);
                        if !stacked {
                            edited = quick.editor.show(ui, &now, key);
                        }
                    });
                    if stacked {
                        ui.horizontal(|ui| edited = quick.editor.show(ui, &now, key));
                    }
                });
                if let Some(edit) = edited {
                    *message = submit(session, locks, edit);
                }
            }
        });
    }
}
