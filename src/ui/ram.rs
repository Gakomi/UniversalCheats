//! Process RAM, the second way to search an Unreal game: a session beside the
//! bridge which reads the memory of the game, for values that have no name.
use super::{quick::Quick, scan, theme, widgets, wolfrpg};
use crate::{
    bridges::{self, Session},
    detector::Game,
    state::SharedState,
    translator::Translator,
};
use eframe::egui::{self, RichText, Ui};

#[derive(Default)]
pub(super) struct Ram {
    /// Chosen in Search by Value, instead of the properties of the bridge.
    pub on: bool,
    pub state: SharedState,
    session: Option<Session>,
    /// Whether the memory was open at the last look.
    connected: bool,
    problem: String,
    inspector: wolfrpg::Inspector,
}

/// The choice beside First Scan.
pub(super) fn mode(ui: &mut Ui, on: &mut bool) {
    ui.label(RichText::new("Mode:").color(theme::CYAN));
    for (value, title, hint) in [
        (
            false,
            "Unreal Properties (Named)",
            "Searches the game's objects, widgets, lists and maps. Results have names and can be found again after a restart.",
        ),
        (
            true,
            "Process RAM (Deep Scan)",
            "Searches the whole memory of the game, for values that have no name. Addresses change at every start. Works without the bridge as well.",
        ),
    ] {
        ui.selectable_value(on, value, title).on_hover_text(hint);
    }
}

impl Ram {
    pub(super) fn new() -> Self {
        Self {
            inspector: wolfrpg::Inspector::any_type(),
            ..Default::default()
        }
    }

    /// Open memory with one result.
    #[cfg(test)]
    pub(super) fn test() -> Self {
        let ram = Self {
            session: Some(Session::test()),
            connected: true,
            ..Self::new()
        };
        let mut state = ram.state.lock().unwrap();
        state.unity.matches = 1;
        state.unity.rows = serde_json::from_value(serde_json::json!([{
            "id": "7ff61234abc0 Int", "group": "match", "owner": "match", "className": "",
            "instance": 0x7ff6_1234_abc0_i64, "name": "7FF61234ABC0", "kind": "Int",
            "value": "720", "previous": "700",
        }]))
        .unwrap();
        drop(state);
        ram
    }

    /// The session, while the memory can be read.
    pub(super) fn live(&self) -> Option<&Session> {
        self.session.as_ref().filter(|s| s.live())
    }

    /// Addresses end with the process they belong to.
    pub(super) fn sync(&mut self, quick: &mut Quick) {
        let live = self.live().is_some();
        if std::mem::replace(&mut self.connected, live) && !live {
            quick.unbind();
        }
    }

    pub(super) fn close(&mut self) {
        self.session = None;
        self.connected = false;
        self.problem.clear();
        *self.state.lock().unwrap() = Default::default();
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        game: &Game,
        bar: &mut scan::Bar,
        quick: &mut Quick,
        translator: &Translator,
        message: &mut String,
    ) {
        if self.session.is_none() && self.problem.is_empty() {
            match bridges::process_memory(game, self.state.clone()) {
                Ok(session) => self.session = Some(session),
                Err(e) => self.problem = e.to_string(),
            }
        }
        let on = &mut self.on;
        let Some(session) = self.session.as_ref().filter(|s| s.live()) else {
            ui.horizontal_wrapped(|ui| mode(ui, on));
            if !*on {
                // Try again when it is chosen the next time.
                self.problem.clear();
            }
            match &self.session {
                Some(session) => {
                    ui.horizontal_wrapped(|ui| {
                        ui.spinner();
                        ui.label(session.health().1);
                    });
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(200));
                }
                None => {
                    widgets::banner(ui, &self.problem);
                }
            }
            return;
        };
        self.inspector.show(
            ui,
            bar,
            quick,
            Some(session),
            &self.state,
            translator,
            message,
            |ui| mode(ui, on),
        );
    }
}

/// While the bridge is not connected, the memory can be searched already.
pub(super) fn offer(ui: &mut Ui, on: &mut bool) {
    ui.horizontal_wrapped(|ui| mode(ui, on));
    ui.add(
        egui::Label::new(
            RichText::new("Process RAM can be searched as soon as the game runs, also if the bridge does not connect.")
                .weak(),
        )
        .wrap(),
    );
}
