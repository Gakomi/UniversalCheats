use super::{
    highlight, lock_button,
    quick::{self, Quick},
    scan, submit,
};
use crate::{
    bridges::{Edit, Session},
    detector::EngineKind,
    state::{GameState, SharedState},
    translator::Translator,
};
use eframe::egui::{self, Ui};

const SEARCH: usize = 2;

#[derive(Default)]
pub(super) struct Inspector {
    tab: usize,
    searches: [String; SEARCH],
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
            .add(
                egui::TextEdit::singleline(search)
                    .id_salt(("store-search", self.tab))
                    .hint_text("Search by name, English translation or value")
                    .desired_width(f32::INFINITY),
            )
            .changed();
        let needle = search.trim().to_lowercase();
        let GameState { store, locks, .. } = &mut *state;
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
        ui.weak(format!("{} matching values", rows.len()));
        let mut scroll = egui::ScrollArea::vertical().id_salt(("store", self.tab));
        if changed {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        let stacked = ui.available_width() < 560.;
        let height = if stacked { 70. } else { 34. };
        scroll.show_rows(ui, height, rows.len(), |ui, range| {
            for (key, label, value) in &rows[range] {
                let now = Edit::Store {
                    key: (*key).clone(),
                    value: (*value).clone(),
                };
                ui.push_id(key, |ui| {
                    highlight(ui, locks.contains_key(&now.key()), height);
                    ui.horizontal_wrapped(|ui| {
                        lock_button(ui, locks, now.clone());
                        quick.star(ui, now.key());
                        let width = if stacked {
                            // The rest of this line. The editor goes on the next one.
                            ui.available_size_before_wrap().x - 1.
                        } else {
                            ui.available_width() - 300.
                        };
                        ui.add_sized([width.max(80.), 28.], egui::Label::new(label).truncate())
                            .on_hover_text(label);
                        if let Some(edit) = quick.editor.show(ui, &now) {
                            *message = submit(session, locks, edit);
                        }
                    });
                });
            }
        });
    }
}
