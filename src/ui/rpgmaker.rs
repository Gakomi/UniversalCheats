//! The tabs of RPG Maker games, and of others with the same kinds of values.
use super::{
    bulk::Bulk,
    lock_button,
    quick::{self, Quick, editor_width},
    scan, speed_bar, submit, theme, widgets,
};
use crate::{
    bridges::{Edit, Session},
    detector::{Engine, EngineKind},
    state::{ActorField, GameState, Held, LockKey, Locks, Named, SharedState},
    translator::Translator,
};
use eframe::egui::{self, RichText, Ui};
use serde_json::Value;
use std::{borrow::Cow, collections::BTreeMap};

/// Sent by RpgmCheatsBridge.js for values it cannot serialize.
const NON_JSON: &str = "[non-JSON object]";

#[derive(Clone, Copy, Default, PartialEq, Hash)]
enum Tab {
    #[default]
    Party,
    Items,
    Switches,
    Variables,
    Search,
}

#[derive(Default)]
struct Filter {
    query: String,
    hide_unnamed: bool,
    bulk: Bulk,
}

/// A value in the lists of an RPG Maker game.
trait Listed {
    fn json(&self) -> Cow<'_, Value>;
}

impl Listed for u32 {
    fn json(&self) -> Cow<'_, Value> {
        Cow::Owned((*self).into())
    }
}

impl Listed for bool {
    fn json(&self) -> Cow<'_, Value> {
        Cow::Owned((*self).into())
    }
}

impl Listed for Value {
    fn json(&self) -> Cow<'_, Value> {
        Cow::Borrowed(self)
    }
}

/// Whether a value equals what was typed. `only` is false if names are searched
/// too: then text may contain it, and flags are left out.
fn holds(value: &Value, typed: &str, only: bool) -> bool {
    match value {
        Value::Number(number) => typed.parse().is_ok_and(|n: f64| number.as_f64() == Some(n)),
        Value::Bool(on) => {
            let words = if *on {
                ["true", "on", "1"]
            } else {
                ["false", "off", "0"]
            };
            only && words.contains(&typed)
        }
        Value::String(text) if text != NON_JSON => {
            let text = text.to_lowercase();
            text == typed || !only && text.contains(typed)
        }
        _ => false,
    }
}

/// `#42` is an ID, `=500` a value. Anything else can be an ID, a name or a value.
fn matches(id: u32, name: &str, english: Option<&str>, value: &Value, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    if let Some(number) = needle.strip_prefix('#') {
        return number.parse::<u32>() == Ok(id);
    }
    if let Some(typed) = needle.strip_prefix('=').map(str::trim_start) {
        return typed.is_empty() || holds(value, typed, true);
    }
    (needle.as_bytes()[0].is_ascii_digit() && format!("{id:04}").contains(needle))
        || name.to_lowercase().contains(needle)
        || english.is_some_and(|s| s.to_lowercase().contains(needle))
        || holds(value, needle, false)
}

/// Names of the stats. Empty if the version has no such stat.
pub(super) fn stat_labels(engine: EngineKind) -> &'static [&'static str] {
    match engine {
        EngineKind::ChronoTrigger => &[
            "Max HP ", "Max MP ", "Power ", "Stamina ", "Speed ", "Magic ", "Hit ", "Evade ",
            "M.Def ",
        ],
        EngineKind::RpgMaker(Engine::XP) => &[
            "Max HP ", "Max SP ", "STR ", "DEX ", "INT ", "PDEF ", "AGI ", "ATK ",
        ],
        EngineKind::RpgMaker(Engine::VX) => {
            &["Max HP ", "Max MP ", "ATK ", "DEF ", "SPI ", "", "AGI ", ""]
        }
        _ => &[
            "Max HP ", "Max MP ", "ATK ", "DEF ", "MAT ", "MDF ", "AGI ", "LUK ",
        ],
    }
}

/// RPG Maker XP takes two stats from the equipment, and VX has only six.
pub(super) fn editable_stat(version: Option<Engine>, index: usize) -> bool {
    !(matches!(version, Some(Engine::XP | Engine::VX)) && matches!(index, 5 | 7))
}

/// Arrays and engine objects reach us as copies, null or a placeholder.
/// Holding one would overwrite the game's real object.
pub(super) fn lockable_variable(value: &Value) -> bool {
    value.is_number() || value.is_boolean() || value.as_str().is_some_and(|s| s != NON_JSON)
}

#[derive(Default)]
pub(super) struct Inspector {
    tab: Tab,
    filters: [Filter; 3],
    /// The variable whose JSON is being edited.
    draft: Option<(u32, String)>,
}

impl Inspector {
    pub(super) fn tabs(&mut self, ui: &mut Ui, quick: &mut Quick, engine: EngineKind) {
        let maker = matches!(engine, EngineKind::RpgMaker(_));
        if !maker && self.tab == Tab::Switches {
            self.tab = Tab::default();
        }
        for (tab, title) in [
            (Tab::Party, "Party & Gold"),
            (Tab::Items, "Items"),
            (Tab::Switches, "Switches"),
            (Tab::Variables, if maker { "Variables" } else { "Story" }),
            (Tab::Search, "Search by Value"),
        ] {
            if maker || tab != Tab::Switches {
                quick::tab(ui, quick, &mut self.tab, tab, title);
            }
        }
    }

    pub(super) fn end_session(&mut self) {
        self.draft = None;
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
        let Some(session) = session.filter(|s| s.live()) else {
            ui.weak("Launch a supported game and load a save to edit live values.");
            return;
        };
        let mut state = state.lock().unwrap();
        let state: &mut GameState = &mut state;
        let mut list = List {
            tab: self.tab,
            quick,
            translator,
            held: &mut state.held,
            draft: &mut self.draft,
        };
        let edited = match self.tab {
            Tab::Search => {
                return scan::show(ui, bar, quick, engine, session, state, translator, message);
            }
            Tab::Party => {
                speed_bar(ui, session, state, message);
                party(ui, engine, quick, state, translator)
            }
            Tab::Items => list.show(ui, &mut self.filters[0], &state.items, |id, n| Edit::Item {
                id,
                value: *n,
            }),
            Tab::Switches => list.show(ui, &mut self.filters[1], &state.switches, |id, on| {
                Edit::Switch { id, value: *on }
            }),
            Tab::Variables => list.show(ui, &mut self.filters[2], &state.variables, |id, v| {
                Edit::Variable {
                    id,
                    value: v.clone(),
                }
            }),
        };
        if let Some(edit) = edited {
            *message = submit(session, &mut state.held.locks, edit);
        }
    }
}

fn party(
    ui: &mut Ui,
    engine: EngineKind,
    quick: &mut Quick,
    state: &mut GameState,
    translator: &Translator,
) -> Option<Edit> {
    let mut edited = None;
    let locks = &mut state.held.locks;
    widgets::list(ui, "party").show(ui, |ui| {
        let gold = Edit::Gold { value: state.gold };
        theme::row(ui, 1, locks.contains_key(&LockKey::Gold), 32.);
        ui.horizontal(|ui| {
            ui.set_height(32.);
            lock_button(ui, locks, gold.clone(), &mut quick.editor);
            quick.star(ui, LockKey::Gold);
            ui.label(RichText::new("Gold").strong().color(theme::AMBER));
            edited = quick.editor.show(ui, &gold, "");
        });
        if state.actors.is_empty() {
            ui.weak("No party data loaded.");
        }
        let version = engine.rpg_version();
        let magic = if version == Some(Engine::XP) {
            "SP "
        } else {
            "MP "
        };
        let labels = stat_labels(engine);
        for (&id, actor) in &mut state.actors {
            let frame = egui::Frame::new()
                .fill(ui.visuals().faint_bg_color)
                .stroke(egui::Stroke::new(1_f32, theme::BORDER))
                .corner_radius(theme::RADIUS)
                .inner_margin(8);
            let shown = ui.push_id(id, |ui| {
                frame.show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let name = translator.display_with_original(&actor.name);
                    ui.horizontal(|ui| {
                        ui.monospace(RichText::new(format!("#{id}")).color(theme::MUTED));
                        let name = RichText::new(name).strong();
                        ui.add(egui::Label::new(name).truncate())
                            .on_hover_text(&actor.name);
                    });
                    let mut edited = None;
                    ui.spacing_mut().item_spacing.x = 14.;
                    ui.horizontal_wrapped(|ui| {
                        for (field, label, n) in [
                            (ActorField::Level, "LEVEL ", &mut actor.level),
                            (ActorField::Hp, "HP ", &mut actor.hp),
                            (ActorField::Mp, magic, &mut actor.mp),
                        ] {
                            let edit = |n: u32| Edit::Actor {
                                id,
                                field,
                                value: n.into(),
                            };
                            edited = number(ui, locks, quick, n, label, edit).or(edited.take());
                        }
                        let field = ActorField::Exp;
                        let edit = |value| Edit::Actor { id, field, value };
                        edited = number(ui, locks, quick, &mut actor.exp, "EXP ", edit)
                            .or(edited.take());
                        if let Some(sp) = &mut actor.sp {
                            let edit = |value| Edit::Actor {
                                id,
                                field: ActorField::Sp,
                                value,
                            };
                            edited = number(ui, locks, quick, sp, "SP ", edit).or(edited.take());
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        for (index, label) in labels.iter().enumerate() {
                            let value = actor.stats.get_mut(index);
                            let Some(value) = value.filter(|_| !label.is_empty()) else {
                                continue;
                            };
                            if !editable_stat(version, index) {
                                ui.label(format!("{label}{value}"));
                                continue;
                            }
                            let edit = |value| Edit::Stat { id, index, value };
                            edited = number(ui, locks, quick, value, label, edit).or(edited.take());
                        }
                    });
                    edited
                })
            });
            edited = shown.inner.inner.or(edited.take());
        }
    });
    edited
}

/// A number field with its lock, star and quick buttons. Returns the edit when
/// the number changed.
fn number<N: egui::emath::Numeric>(
    ui: &mut Ui,
    locks: &mut Locks,
    quick: &mut Quick,
    value: &mut N,
    label: &str,
    edit: impl Fn(N) -> Edit,
) -> Option<Edit> {
    let locked = locks.contains_key(&edit(*value).key());
    // Keep them together instead of wrapping between them.
    let digits = value.to_f64().to_string().len();
    let padding = 2. * ui.spacing().button_padding.x;
    let width = 108. + padding + 7. * (label.len() + digits) as f32;
    if ui.available_size_before_wrap().x < width {
        ui.end_row();
    }
    let edited = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.;
        let changed = ui
            .scope(|ui| {
                if locked {
                    ui.visuals_mut().widgets.inactive.weak_bg_fill = theme::tint(theme::AMBER, 60);
                }
                ui.add(
                    egui::DragValue::new(value)
                        .prefix(label)
                        .range(0..=9_007_199_254_740_991u64),
                )
                .changed()
            })
            .inner;
        let now = edit(*value);
        lock_button(ui, locks, now.clone(), &mut quick.editor);
        quick.star(ui, now.key());
        let chosen = quick::amount_menu(ui, &now);
        chosen.or_else(|| changed.then_some(now))
    });
    edited.inner
}

/// The items, switches or variables of a game.
struct List<'a> {
    tab: Tab,
    quick: &'a mut Quick,
    translator: &'a Translator,
    held: &'a mut Held,
    draft: &'a mut Option<(u32, String)>,
}

impl List<'_> {
    fn show<T: Listed>(
        &mut self,
        ui: &mut Ui,
        filter: &mut Filter,
        values: &BTreeMap<u32, Named<T>>,
        now: impl Fn(u32, &T) -> Edit,
    ) -> Option<Edit> {
        let tab = self.tab;
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            let width = (ui.available_width() - 270.).clamp(140., 620.);
            changed |= widgets::search(
                ui,
                &mut filter.query,
                "Search by ID, name, translation or value",
                width,
            )
            .on_hover_text("500 finds IDs, names and values. #500 finds only this ID, =500 only values, and =on only switches that are on.")
            .changed();
            changed |= ui
                .checkbox(&mut filter.hide_unnamed, "Hide Empty / Unnamed")
                .on_hover_text(
                    "Hide blank labels. Zero quantities and off switches remain editable.",
                )
                .changed();
        });
        let needle = filter.query.trim().to_lowercase();
        let mut keys = Vec::with_capacity(values.len());
        for (&id, entry) in values {
            let translated = if needle.is_empty() {
                None
            } else {
                self.translator.english(&entry.name)
            };
            let hidden = filter.hide_unnamed && entry.name.trim().is_empty();
            if !hidden && matches(id, &entry.name, translated, &entry.value.json(), &needle) {
                keys.push(id);
            }
        }
        let label = format!("{} of {} entries", keys.len(), values.len());
        if let Some(action) = filter.bulk.show(ui, &label, keys.len()) {
            let rows = keys.iter().map(|id| (id, &values[id]));
            let rows = rows.filter(|(_, entry)| !entry.read_only);
            let rows = rows.map(|(id, entry)| now(*id, &entry.value)).collect();
            filter.bulk.apply(&action, rows, self.held);
        }
        let mut scroll = widgets::list(ui, tab);
        if changed {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        let stacked = ui.available_width() < 720.;
        let height = if stacked { 66. } else { 32. };
        let mut edited = None;
        scroll.show_rows(ui, height, keys.len(), |ui, range| {
            for index in range {
                let id = keys[index];
                let entry = &values[&id];
                let now = now(id, &entry.value);
                let row = ui.push_id((tab, id), |ui| {
                    theme::row(ui, index, self.held.locks.contains_key(&now.key()), height);
                    self.row(ui, &entry.name, now, id, stacked, entry.read_only)
                });
                edited = row.inner.or(edited.take());
            }
        });
        edited
    }

    fn row(
        &mut self,
        ui: &mut Ui,
        original: &str,
        now: Edit,
        id: u32,
        stacked: bool,
        read_only: bool,
    ) -> Option<Edit> {
        let mut edited = None;
        let mut value = |list: &mut Self, ui: &mut Ui| {
            if read_only {
                quick::fixed(ui, &now);
            } else {
                edited = list.value(ui, original, &now, id);
            }
        };
        ui.horizontal(|ui| {
            ui.set_height(32.);
            ui.add_enabled_ui(!read_only && quick::lockable(&now), |ui| {
                let locks = &mut self.held.locks;
                lock_button(ui, locks, now.clone(), &mut self.quick.editor);
            });
            self.quick.star(ui, now.key());
            ui.monospace(RichText::new(format!("#{id:04}")).color(theme::MUTED));
            let name = self.translator.display_with_original(original);
            let width = if stacked {
                ui.available_width()
            } else {
                let json = if self.tab == Tab::Variables { 50. } else { 0. };
                ui.available_width() - editor_width(ui.max_rect().width()) - json
            };
            quick::name_label(ui, width.max(48.), &name);
            if !stacked {
                value(self, ui);
            }
        });
        if stacked {
            ui.horizontal(|ui| value(self, ui));
        }
        edited
    }

    fn value(&mut self, ui: &mut Ui, name: &str, now: &Edit, id: u32) -> Option<Edit> {
        let Edit::Variable { value, .. } = now else {
            return self.quick.editor.show(ui, now, name);
        };
        // A variable can hold anything, also another type than now.
        let Some((_, text)) = self.draft.as_mut().filter(|(key, _)| *key == id) else {
            if ui
                .add(widgets::chip("{ }"))
                .on_hover_text("Edit as JSON, to change lists, objects or the type")
                .clicked()
            {
                *self.draft = Some((id, value.to_string()));
            }
            return self.quick.editor.show(ui, now, name);
        };
        ui.add(widgets::field(text).desired_width((ui.available_width() - 150.).clamp(60., 300.)));
        let parsed = serde_json::from_str(text);
        if parsed.is_err() {
            ui.colored_label(theme::ROSE, "!")
                .on_hover_text("Enter valid JSON");
        }
        let apply = ui.add_enabled(parsed.is_ok(), widgets::primary("Apply"));
        let cancel = ui.button("Cancel");
        if apply.clicked() || cancel.clicked() {
            *self.draft = None;
        }
        let value = parsed.ok().filter(|_| apply.clicked())?;
        Some(Edit::Variable { id, value })
    }
}

#[test]
fn match_ids_names_and_values() {
    use serde_json::json;
    let hit = |value: Value, q: &str| {
        matches(
            42,
            "薬草 Élite",
            Some("Healing Herb"),
            &value,
            &q.to_lowercase(),
        )
    };
    for q in [
        "0042", "#42", "薬", "ÉLITE", "hErB", "500", "=500", "= 500.0", "=",
    ] {
        assert!(hit(json!(500), q), "{q}");
    }
    for q in ["#4", "#500", "=42", "50", "5000", "sword"] {
        assert!(!hit(json!(500), q), "{q}");
    }
    assert!(hit(json!(-1.5), "-1.5") && hit(json!("500"), "=500"));
    assert!(hit(json!("Dark Sword"), "sword") && !hit(json!("Dark Sword"), "=sword"));
    // Half of all names contain "on".
    assert!(hit(json!(true), "=on") && hit(json!(false), "=0"));
    assert!(!hit(json!(true), "on") && !hit(json!(true), "=500"));
    assert!(!hit(json!([500]), "500") && !hit(json!(NON_JSON), "json"));
    assert!(matches(1, "", None, &json!(null), "1"));
    // A name can hold the number as well.
    assert!(matches(7, "Quest 500", None, &json!(0), "500"));
}

#[test]
fn only_scalar_variables_can_be_locked() {
    use serde_json::json;
    for value in [json!(3), json!(-1.5), json!(true), json!("name")] {
        assert!(lockable_variable(&value));
    }
    for value in [json!(null), json!([1]), json!({"a": 1}), json!(NON_JSON)] {
        assert!(!lockable_variable(&value));
    }
    assert!(include_str!("../bridges/RpgmCheatsBridge.js").contains(NON_JSON));
}
