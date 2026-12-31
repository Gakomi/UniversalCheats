//! What the shortcuts of pinned values do, and the drawer to choose them.
use super::{
    super::{submit, theme, widgets},
    Chosen, Quick, amounts, column, describe, flag,
    groups::shown_name,
    is_number, lockable, settable, text, with,
};
use crate::{
    bridges::{Edit, Session},
    config::{SET_VALUE, parse_step},
    groups::Node,
    state::{ActorField, GameState, LockKey, QuickAction, QuickEntry, same_value, toggle_lock},
    translator::Translator,
};
use eframe::egui::{self, Ui};
use serde_json::Number;
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
use widgets::chip;

/// The largest number that is exact in JavaScript.
const LARGEST: i128 = 9_007_199_254_740_991;

/// The whole numbers a value can hold.
fn range(now: &Edit) -> (i128, i128) {
    match now {
        Edit::Gold { .. } | Edit::Actor { .. } | Edit::Stat { .. } => (0, LARGEST),
        Edit::Item { .. } => (0, u32::MAX.into()),
        Edit::Variable { .. } => (-LARGEST, LARGEST),
        Edit::Unity { kind, .. } => match kind.as_str() {
            "Int" => (i32::MIN.into(), i32::MAX.into()),
            "Tagged" => ((i32::MIN / 2).into(), (i32::MAX / 2).into()),
            "Short" => (i16::MIN.into(), i16::MAX.into()),
            "SByte" => (i8::MIN.into(), i8::MAX.into()),
            "UInt" => (0, u32::MAX.into()),
            "UShort" => (0, u16::MAX.into()),
            "Byte" => (0, u8::MAX.into()),
            _ => (i64::MIN.into(), i64::MAX.into()),
        },
        _ => (i64::MIN.into(), i64::MAX.into()),
    }
}

/// `now` counted up or down, at most to the limit of its type. `None` if a
/// whole number would get decimals.
pub(super) fn stepped(now: &Edit, step: &Number, up: bool) -> Option<Edit> {
    let old = text(now);
    if let (Ok(old), Some(step)) = (old.parse::<i64>(), step.as_i64()) {
        let (old, step) = (i128::from(old), i128::from(step));
        let (least, most) = range(now);
        let next = if up { old + step } else { old - step };
        let next = next.clamp(least.min(old), most.max(old));
        return with(now, &next.to_string(), 0);
    }
    let step = step.as_f64()?;
    let next = old.parse::<f64>().ok()? + if up { step } else { -step };
    if matches!(now, Edit::Unity { kind, .. } if kind == "Float") {
        return with(now, &(next as f32).to_string(), 0);
    }
    // 0.1 + 0.2 is 0.30000000000000004.
    let short = format!("{next:.9}").parse().unwrap_or(next);
    let noise = (short - next).abs() <= next.abs() * 1e-12;
    with(now, &if noise { short } else { next }.to_string(), 0)
}

/// The amount to start with: 100 for money and other large numbers, 1 or 10 for
/// smaller ones.
pub(super) fn default_step(now: &Edit, name: &str) -> Number {
    let size = text(now).parse::<f64>().map_or(0., f64::abs);
    let small = amounts(now, name).steps == super::SMALL;
    match now {
        Edit::Gold { .. }
        | Edit::Actor {
            field: ActorField::Exp,
            ..
        } => 100,
        _ if size < 100. => 1,
        _ if size < 1000. || small => 10,
        _ => 100,
    }
    .into()
}

/// Values that were just counted, until the game reports them. Otherwise a
/// second press would start from the same number as the first.
#[derive(Default)]
pub(super) struct Recent(HashMap<LockKey, (Instant, Vec<Edit>)>);

impl Recent {
    /// Longer than a snapshot takes in any engine.
    const WAIT: Duration = Duration::from_millis(1500);

    /// Where the next step starts, if the game says `now`.
    pub(super) fn base(&self, now: &Edit) -> Edit {
        let steps = self.0.get(&now.key());
        let steps = steps.filter(|(at, _)| at.elapsed() < Self::WAIT);
        let steps = steps.filter(|(_, seen)| seen.iter().any(|old| same_value(old, now)));
        steps
            .and_then(|(_, seen)| seen.last())
            .unwrap_or(now)
            .clone()
    }

    pub(super) fn note(&mut self, now: Edit, next: Edit) {
        let known = same_value(&self.base(&now), &now);
        let (at, seen) = self
            .0
            .entry(now.key())
            .or_insert_with(|| (Instant::now(), Vec::new()));
        if known {
            // The game has caught up, or something else changed the value.
            seen.clear();
            seen.push(now);
        }
        *at = Instant::now();
        seen.push(next);
        if seen.len() > 64 {
            seen.remove(0);
        }
    }

    pub(super) fn clear(&mut self) {
        self.0.clear();
    }
}

/// Texts and names can be long, but a message is read at a glance.
fn brief(text: String) -> String {
    if text.chars().count() <= 40 {
        return text;
    }
    text.chars().take(39).chain(['…']).collect()
}

impl Quick {
    /// Does what a shortcut stands for. Returns what to tell the user, or why it
    /// was not possible.
    pub(super) fn act(
        &mut self,
        index: usize,
        action: QuickAction,
        live: Option<&Session>,
        state: &mut GameState,
        translator: &Translator,
    ) -> Result<String, String> {
        let entry = &mut self.list.entries[index];
        let key = entry.key.clone();
        let name = match entry.label.trim() {
            "" => describe(state, self.engine, &key, translator),
            label => label.to_owned(),
        };
        let (label, name) = (name.clone(), brief(name));
        let locks = &mut state.held.locks;
        if action == QuickAction::Lock && locks.remove(&key).is_some() {
            return Ok(format!("Unlocked: {name}"));
        }
        let now = state.current(&key);
        let (Some(session), Some(now)) = (live, now) else {
            return Err(format!("Not in the game right now: {name}"));
        };
        if action == QuickAction::Lock {
            let now = self.recent.base(&now);
            if !lockable(&now) {
                return Err(format!("Cannot be locked: {name}"));
            }
            let message = format!("Locked: {name} ({})", brief(text(&now)));
            toggle_lock(&mut state.held.locks, now);
            return Ok(message);
        }
        if action == QuickAction::Set {
            let Some(value) = &entry.set_value else {
                return Err(format!("No value to set yet: {name}"));
            };
            let Some(next) = with(&now, value, 0) else {
                return Err(format!(
                    "{name} cannot be set to {}",
                    brief(value.to_owned())
                ));
            };
            let message = format!("Set: {name} ({})", brief(text(&next)));
            return self.change(session, state, now, next, message);
        }
        if !is_number(&now) {
            return Err(format!("Not a number: {name}"));
        }
        let step = entry.step_amount.get_or_insert_with(|| {
            self.unsaved.mark();
            default_step(&now, &label)
        });
        let up = action == QuickAction::Increase;
        // A lock is what the value will be, whatever the game says.
        let held = state.held.locks.get(&key);
        let base = held.cloned().unwrap_or_else(|| self.recent.base(&now));
        let Some(next) = stepped(&base, step, up) else {
            return Err(format!(
                "{name} is a whole number and cannot change by {step}"
            ));
        };
        if same_value(&next, &base) {
            return Ok(format!("{name}: {} is the limit", brief(text(&next))));
        }
        let message = format!(
            "{name}: {} ({}{step})",
            brief(text(&next)),
            if up { '+' } else { '−' }
        );
        self.change(session, state, now, next, message)
    }

    /// Sends `next`, which a lock then holds. Returns the message, or a problem.
    fn change(
        &mut self,
        session: &Session,
        state: &mut GameState,
        now: Edit,
        next: Edit,
        message: String,
    ) -> Result<String, String> {
        let problem = submit(session, &mut state.held.locks, next.clone());
        if !problem.is_empty() {
            return Err(problem);
        }
        // The field shows the new value again.
        self.editor.0.remove(&now.key());
        self.recent.note(now, next);
        Ok(message)
    }

    /// The step, the value to set, the shortcuts and the group of an entry. Returns what was chosen.
    pub(super) fn drawer(
        &mut self,
        ui: &mut Ui,
        index: usize,
        now: Option<&Edit>,
    ) -> Option<Chosen> {
        let mut chosen = None;
        egui::Frame::new()
            .fill(ui.visuals().faint_bg_color)
            .corner_radius(theme::RADIUS - 2)
            .inner_margin(egui::Margin::symmetric(8, 5))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if cfg!(target_os = "android") {
                    ui.weak("Step, Set Value & Group");
                } else {
                    ui.weak("Hotkeys, Step, Set Value & Group");
                }
                let entry = &mut self.list.entries[index];
                if now.is_none_or(is_number) {
                    ui.horizontal_wrapped(|ui| {
                        let (draft, unsaved) = (&mut self.step_text, &mut self.unsaved);
                        chosen = step_field(ui, entry, draft, unsaved, now).map(Chosen::Step);
                    });
                } else {
                    ui.weak("Only numbers can be increased and decreased.");
                }
                if now.is_none_or(settable) {
                    ui.horizontal_wrapped(|ui| {
                        let set = set_field(ui, entry, &mut self.unsaved, now);
                        chosen = chosen.take().or(set.map(Chosen::Step));
                    });
                }
                #[cfg(not(target_os = "android"))]
                self.bindings(ui, index, now);
                #[cfg(target_os = "android")]
                ui.weak("Hotkeys need UniversalCheats on a computer. Those of an imported list are kept.");
                ui.horizontal_wrapped(|ui| {
                    title(ui, "Group");
                    let node = Node::Entry(index);
                    let group = self.list.parent(node).and_then(|id| self.list.group(id));
                    let name = group.map_or("None", |group| shown_name(&group.name));
                    // Only one drawer is open at a time.
                    let own = egui::Id::new("quick drawer menu");
                    let order = self.menu_button(ui, own, name, 190., node, Default::default());
                    chosen = chosen.take().or(order.map(Chosen::Order));
                });
            });
        chosen
    }
}

fn step_field(
    ui: &mut Ui,
    entry: &mut QuickEntry,
    draft: &mut Option<String>,
    unsaved: &mut crate::config::Unsaved,
    now: Option<&Edit>,
) -> Option<QuickAction> {
    if let (None, Some(now)) = (&entry.step_amount, now) {
        entry.step_amount = Some(default_step(now, &entry.label));
        unsaved.mark();
    }
    let known = entry.step_amount.as_ref().map(Number::to_string);
    let mut text = draft.clone().or(known).unwrap_or_default();
    title(ui, "Step Amount");
    let parsed = parse_step(&text);
    let mut field = widgets::field(&mut text)
        .hint_text("100")
        .char_limit(20)
        .desired_width(96.);
    if parsed.is_none() && draft.is_some() {
        field = field.text_color(theme::ROSE);
    }
    let field = ui
        .add(field)
        .on_hover_text("How much Increase and Decrease change the value, such as 100 or 0.5");
    if field.changed() {
        if let Some(step) = parse_step(&text) {
            entry.step_amount = Some(step);
            unsaved.mark();
        }
        *draft = Some(text);
    }
    if !field.has_focus() {
        *draft = None;
    }
    let step = entry.step_amount.as_ref()?;
    let mut chosen = None;
    for (sign, action) in [('−', QuickAction::Decrease), ('+', QuickAction::Increase)] {
        let fits = now.is_some_and(|now| stepped(now, step, sign == '+').is_some());
        if ui
            .add_enabled(fits, chip(format!("{sign} {step}")))
            .clicked()
        {
            chosen = Some(action);
        }
    }
    if now.is_some_and(|now| stepped(now, step, true).is_none()) {
        ui.colored_label(theme::AMBER, "This value only takes whole numbers.");
    }
    chosen
}

fn set_field(
    ui: &mut Ui,
    entry: &mut QuickEntry,
    unsaved: &mut crate::config::Unsaved,
    now: Option<&Edit>,
) -> Option<QuickAction> {
    const HINT: &str = "What the value is set to, whatever it is before";
    title(ui, "Set Value");
    let mut value = entry.set_value.clone().unwrap_or_default();
    let mut chosen = None;
    if now.and_then(flag).is_some() {
        for (own, name) in [("true", "On"), ("false", "Off")] {
            let on = value.eq_ignore_ascii_case(own);
            let button = ui.add(chip(name).selected(on)).on_hover_text(HINT);
            if button.clicked() {
                entry.set_value = (!on).then(|| own.into());
                unsaved.mark();
            }
        }
    } else {
        let number = now.is_none_or(is_number);
        let fits = now.is_some_and(|now| with(now, &value, 0).is_some());
        let wrong = now.is_some() && !fits && !value.is_empty();
        let mut field = widgets::field(&mut value)
            .hint_text(if number { "5000" } else { "Text" })
            .char_limit(SET_VALUE)
            .desired_width(if number { 96. } else { 160. });
        if wrong {
            field = field.text_color(theme::ROSE);
        }
        if ui.add(field).on_hover_text(HINT).changed() {
            entry.set_value = (!value.is_empty()).then_some(value);
            unsaved.mark();
        }
        let ready = fits && entry.set_value.is_some();
        if ui.add_enabled(ready, chip("Set Now")).clicked() {
            chosen = Some(QuickAction::Set);
        }
        if wrong {
            ui.colored_label(theme::AMBER, "This value cannot be set to that.");
        }
    }
    if !cfg!(target_os = "android") && entry.set_value.is_none() && !entry.set_binding.is_empty() {
        ui.colored_label(theme::AMBER, "The Set Key needs a value.");
    }
    chosen
}

/// In front of every line of the drawer, so that the controls line up.
fn title(ui: &mut Ui, text: &str) {
    column(ui, 96., text.into());
}

#[cfg(not(target_os = "android"))]
pub(super) use keys::Keys;

/// Everything that needs a keyboard or a controller.
#[cfg(not(target_os = "android"))]
mod keys {
    use super::*;
    use crate::{
        config::{Binding, Press},
        overlay::Overlay,
        state::SharedState,
        ui::ram::Ram,
    };
    use eframe::egui::RichText;

    /// The shortcut of an entry that is being recorded.
    #[derive(Clone, Copy, PartialEq)]
    struct Recording {
        index: usize,
        /// Of the whole list. It ends if an entry comes or goes.
        entries: usize,
        action: QuickAction,
        pad: bool,
    }

    /// What the drawer and the input loop tell each other.
    #[derive(Default)]
    pub(in super::super) struct Keys {
        recording: Option<Recording>,
        /// Start or stop with the next frame.
        changed: bool,
        /// What the button shows meanwhile.
        progress: String,
        /// Why a shortcut was refused, and for what.
        refused: Option<(usize, QuickAction, &'static str)>,
        /// Why those of the open drawer do not work.
        trouble: [Option<&'static str>; 4],
    }

    impl Keys {
        /// The entries have other places now.
        pub(in super::super) fn reset(&mut self) {
            self.changed |= self.recording.take().is_some();
            self.refused = None;
        }
    }

    impl Quick {
        /// Tells the input loop which shortcuts to record, and to follow while a
        /// game is connected.
        pub(in crate::ui) fn sync_keys(&mut self, overlay: &mut Overlay, connected: bool) {
            let count = self.list.entries.len();
            if self.keys.recording.is_some_and(|r| r.entries != count) || !self.open {
                self.keys.reset();
            }
            if std::mem::take(&mut self.keys.changed) {
                match self.keys.recording {
                    Some(recording) => overlay.record(recording.pad),
                    None => overlay.cancel_capture(),
                }
                overlay.recorded = None;
            }
            if let Some(result) = overlay.recorded.take()
                && let Some(recording) = self.keys.recording.take()
            {
                let entry = &mut self.list.entries[recording.index];
                match result {
                    Ok(press) => {
                        entry.binding_mut(recording.action).set(press);
                        self.unsaved.mark();
                    }
                    Err(reason) => {
                        self.keys.refused = Some((recording.index, recording.action, reason));
                    }
                }
            }
            match overlay.recording() {
                Some(progress) => self.keys.progress = progress,
                // Escape, or no button was held.
                None => self.keys.recording = None,
            }
            // Without a game, other programs keep their keys.
            let entries = self.list.entries.iter().filter(|_| connected);
            overlay.bind(
                entries
                    .flat_map(|e| e.bindings())
                    .map(|(_, binding)| binding),
            );
            if let Some(entry) = self.drawer.and_then(|index| self.list.entries.get(index)) {
                self.keys.trouble = entry
                    .bindings()
                    .map(|(_, binding)| overlay.trouble(binding));
            }
        }

        /// Does everything that is bound to what was pressed. Returns what to
        /// tell the user.
        pub(in crate::ui) fn press(
            &mut self,
            press: Press,
            session: Option<&Session>,
            state: &SharedState,
            ram: &Ram,
            translator: &Translator,
        ) -> Vec<String> {
            let mut said = Vec::new();
            if session.is_none() {
                return said;
            }
            let near = &mut *state.lock().unwrap();
            let far = &mut *ram.state.lock().unwrap();
            for index in 0..self.list.entries.len() {
                let entry = &self.list.entries[index];
                let actions = entry
                    .bindings()
                    .map(|(action, binding)| binding.is(press).then_some(action));
                let apart = super::super::is_apart(self.engine, entry);
                for action in actions.into_iter().flatten() {
                    let (live, state) = if apart {
                        (ram.live(), &mut *far)
                    } else {
                        (session.filter(|s| s.live()), &mut *near)
                    };
                    let done = self.act(index, action, live, state, translator);
                    said.push(done.unwrap_or_else(|problem| problem));
                }
            }
            said
        }

        /// One line for each action.
        pub(super) fn bindings(&mut self, ui: &mut Ui, index: usize, now: Option<&Edit>) {
            let count = self.list.entries.len();
            let number = now.is_none_or(is_number);
            for (line, action, name) in [
                (0, QuickAction::Lock, "Lock Key"),
                (1, QuickAction::Increase, "Increase (+)"),
                (2, QuickAction::Decrease, "Decrease (−)"),
                (3, QuickAction::Set, "Set Key"),
            ] {
                let fits = match action {
                    QuickAction::Lock => true,
                    QuickAction::Increase | QuickAction::Decrease => number,
                    QuickAction::Set => now.is_none_or(settable),
                };
                if !fits {
                    continue;
                }
                let binding = self.list.entries[index].binding_mut(action);
                let keys = &mut self.keys;
                ui.push_id(line, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        title(ui, name);
                        let (label, color) = if binding.is_empty() {
                            ("Not set".into(), theme::MUTED)
                        } else {
                            (binding.label(), theme::CYAN)
                        };
                        column(ui, 190., RichText::new(label).color(color));
                        for (pad, start) in [(false, "Press Key…"), (true, "Press Controller…")]
                        {
                            let own = Recording {
                                index,
                                entries: count,
                                action,
                                pad,
                            };
                            let on = keys.recording == Some(own);
                            let label = if on { &keys.progress } else { start };
                            if ui.add(chip(label).selected(on)).clicked() {
                                keys.recording = (!on).then_some(own);
                                keys.progress = start.into();
                                keys.refused = None;
                                keys.changed = true;
                            }
                        }
                        if ui.add_enabled(!binding.is_empty(), chip("Clear")).clicked() {
                            *binding = Binding::default();
                            keys.refused = None;
                            self.unsaved.mark();
                        }
                        let refused = keys.refused.filter(|r| (r.0, r.1) == (index, action));
                        let reason = refused.map(|r| r.2).or(keys.trouble[line]);
                        if let Some(reason) = reason {
                            ui.colored_label(theme::AMBER, reason);
                        }
                    });
                });
            }
        }
    }
}
