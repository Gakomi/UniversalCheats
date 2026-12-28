//! The variables of a Ren'Py game: the plain ones, and everything else as a tree.
//! The bridge only sends what is open here, see `crate::variables`.
use super::{
    bulk::Bulk,
    lock_button,
    quick::{self, Quick, editor_width},
    scan, search, submit, theme,
    widgets::{self, chip},
};
use crate::{
    bridges::{Edit, Session},
    config::SharedSettings,
    detector::EngineKind,
    scan::{Goal, Mode, Request, Step},
    state::{GameState, Held, LockKey, MATCH, SharedState, UnityRow},
    translator::Translator,
    variables::{Ask, Branch, Found, Leaf, Place, Reach, Tree, Within, is_path, reason},
};
use eframe::egui::{self, RichText, Ui, containers::menu::MenuButton};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};

const FLAGS: usize = 1;
const ALL: usize = 2;
const SEARCH: usize = 3;
const TITLES: [&str; 4] = [
    "Store Variables",
    "Flags (Booleans)",
    "All Variables",
    "Search by Value",
];
/// The room for 🔒 and ☆.
const BUTTONS: f32 = 82.;
/// Results on one page, as in the bridge.
const RESULTS: usize = 200;
/// How many results a search may have.
const LIMITS: [usize; 3] = [10_000, 100_000, 500_000];
/// How many levels a search opens. The last one is as good as all of them.
const DEPTHS: [u32; 7] = [0, 1, 2, 3, 5, 8, 30];
const PERSISTENT: &str = "persistent";

pub(super) struct Inspector {
    tab: usize,
    /// Of the first two pages.
    searches: [String; 2],
    bulk: Bulk,
    /// The open entries, and which of their children is shown first.
    open: BTreeMap<String, usize>,
    /// The first result that is shown.
    from: usize,
    text: String,
    within: Within,
    editable: bool,
    limit: usize,
    reach: Reach,
    /// What the results are compared with when they are searched again.
    again: Request,
    finder: search::Panel,
    filter: String,
    /// What this connection was asked to send.
    view: Option<Ask>,
}

impl Default for Inspector {
    fn default() -> Self {
        Self {
            tab: 0,
            searches: Default::default(),
            bulk: Default::default(),
            open: [(String::new(), 0)].into(),
            from: 0,
            text: String::new(),
            within: Within::All,
            editable: false,
            limit: LIMITS[1],
            reach: Reach::default(),
            again: Request {
                step: Step::Next,
                ..Default::default()
            },
            finder: Default::default(),
            filter: String::new(),
            view: None,
        }
    }
}

/// One line of the tree or of the results.
enum Line<'a> {
    Place(&'a Place),
    /// With its depth, and whether the whole path is shown.
    Leaf(&'a Leaf, usize, bool),
    /// The place in a long list: its path, or none for the results.
    Pages(Option<&'a str>, [usize; 3], usize),
    Note(String, usize),
}

enum Act {
    Toggle(String),
    Page(Option<String>, usize),
    Change(Edit),
}

/// Whether a path belongs to an entry of the tree, however deep.
fn inside(parent: &str, path: &str) -> bool {
    if parent.is_empty() {
        let other = ["store.", PERSISTENT, "@"];
        return !path.is_empty() && !other.iter().any(|start| path.starts_with(start));
    }
    path.strip_prefix(parent)
        .is_some_and(|rest| rest.starts_with(['.', '[']))
}

/// The lines of the open part of the tree.
fn lines<'a>(tree: &'a Tree, open: &BTreeMap<String, usize>) -> Vec<Line<'a>> {
    let branches: HashMap<_, _> = tree.open.iter().map(|b| (b.path.as_str(), b)).collect();
    let mut out = Vec::new();
    for place in &tree.stores {
        out.push(Line::Place(place));
        if open.contains_key(&place.path) {
            children(&place.path, 1, tree, &branches, open, &mut out);
        }
    }
    out
}

fn children<'a>(
    path: &str,
    depth: usize,
    tree: &Tree,
    branches: &HashMap<&'a str, &'a Branch>,
    open: &BTreeMap<String, usize>,
    out: &mut Vec<Line<'a>>,
) {
    let Some(branch) = branches.get(path) else {
        let text = if tree.full {
            "There is no room for this. Close something else first."
        } else {
            "Reading…"
        };
        return out.push(Line::Note(text.into(), depth));
    };
    if branch.gone {
        let text = "The game does not have this right now.";
        return out.push(Line::Note(text.into(), depth));
    }
    for leaf in &branch.rows {
        out.push(Line::Leaf(leaf, depth, false));
        if !leaf.around && open.contains_key(&leaf.path) {
            children(&leaf.path, depth + 1, tree, branches, open, out);
        }
    }
    let shown = branch.rows.len();
    if shown < branch.total {
        let place = [branch.from, shown, branch.total];
        out.push(Line::Pages(Some(&branch.path), place, depth));
    }
    if branch.total == 0 {
        out.push(Line::Note("Empty".into(), depth));
    }
    if branch.hidden > 0 {
        let text = format!(
            "{} more belong to Ren'Py and Python, or start with an underscore",
            branch.hidden
        );
        out.push(Line::Note(text, depth));
    }
    if !branch.computed.is_empty() {
        let names = branch.computed.join(", ");
        let text = format!("Not read, as the game's code would have to run: {names}");
        out.push(Line::Note(text, depth));
    }
}

/// How a search went.
fn summary(found: &Found) -> String {
    let results = match found.total {
        0 if found.running => "Nothing yet".into(),
        0 => "Nothing found".into(),
        1 => "1 result".into(),
        n => format!("{n} results"),
    };
    let mut text = match found.searches {
        0 | 1 => String::new(),
        n => format!("Search {n} · "),
    };
    let end = if found.visited == 1 { "" } else { "s" };
    text += &format!("{results} in {} value{end}", found.visited);
    text += match found.cut.as_str() {
        "" => "",
        "limit" => " · stopped at the most results, so some are missing",
        "stop" => " · stopped, so some may be missing",
        "error" => " · ended early by a problem, so some may be missing",
        _ => " · stopped after too many values, so some may be missing",
    };
    if found.deeper > 0 && !found.running {
        text += &format!(
            " · {} entries are deeper than the search went",
            found.deeper
        );
    }
    text
}

fn change(leaf: &Leaf) -> Option<Edit> {
    let value = leaf.value.clone().filter(|_| leaf.fixed.is_empty())?;
    Some(Edit::Store {
        key: leaf.path.clone(),
        value,
    })
}

/// A result of a scan as an edit that keeps its type.
fn scanned(row: &UnityRow) -> Option<Edit> {
    let value = match row.kind.as_str() {
        _ if row.gone || !row.fixed.is_empty() => return None,
        "Long" => row.value.parse::<i64>().ok()?.into(),
        "Double" => {
            let number = row.value.parse::<f64>().ok()?;
            serde_json::Number::from_f64(number)?.into()
        }
        "Bool" => Value::Bool(row.value == "true"),
        "String" => row.value.clone().into(),
        _ => return None,
    };
    Some(Edit::Store {
        key: row.id.clone(),
        value,
    })
}

/// The name of a type in Python.
fn python(kind: &str) -> &str {
    match kind {
        "Long" => "int",
        "Double" => "float",
        "Bool" => "bool",
        "String" => "str",
        "Enum" => "enum",
        other => other,
    }
}

fn persistent(path: &str) -> bool {
    path == PERSISTENT || inside(PERSISTENT, path)
}

/// 🔒 and ☆ of a value. A place in a set would be another entry after every change.
fn buttons(ui: &mut Ui, quick: &mut Quick, held: &mut Held, now: &Edit, closed: bool) {
    let LockKey::Store(path) = now.key() else {
        return;
    };
    ui.add_enabled_ui(is_path(&path), |ui| {
        ui.add_enabled_ui(!closed, |ui| {
            lock_button(ui, &mut held.locks, now.clone(), &mut quick.editor);
        });
        quick.star(ui, LockKey::Store(path));
    });
}

/// The editor of a value, or what is known of it.
fn value(
    ui: &mut Ui,
    quick: &mut Quick,
    leaf: &Leaf,
    now: Option<&Edit>,
    closed: bool,
) -> Option<Edit> {
    if let Some(now) = now.filter(|_| !closed) {
        return quick.editor.show(ui, now, &leaf.name);
    }
    let text = match (&leaf.same, &leaf.value) {
        _ if leaf.kind == "gone" => "Gone".into(),
        (Some(same), _) if leaf.around => format!("Leads back to {same}"),
        (Some(same), _) => format!("Same as {same}"),
        (_, Some(Value::String(text))) => text.clone(),
        (_, Some(value)) => value.to_string(),
        _ if leaf.kind == "none" => "None".into(),
        _ => leaf.text.clone(),
    };
    let hint = match leaf.fixed.as_str() {
        _ if leaf.kind == "gone" => "The game does not have this right now.",
        _ if now.is_some() => "Allow changes to persistent data first, above the list.",
        "" => &text,
        fixed => reason(fixed),
    };
    weak(ui, &text, hint);
    None
}

fn weak(ui: &mut Ui, text: &str, hint: &str) {
    let label = ui.add(egui::Label::new(RichText::new(text).weak()).truncate());
    if !hint.is_empty() {
        label.on_hover_text(hint);
    }
}

impl Inspector {
    pub(super) fn tabs(
        &mut self,
        ui: &mut Ui,
        quick: &mut Quick,
        settings: &SharedSettings,
        message: &mut String,
    ) {
        for (index, title) in TITLES.into_iter().enumerate() {
            quick::tab(ui, quick, &mut self.tab, index, title);
        }
        let mut settings = settings.lock().unwrap();
        let switch = ui
            .checkbox(&mut settings.choices, "Choices in the Game")
            .on_hover_text("When the game offers a choice, a small button at its top left opens a list of all choices, also hidden ones: what each does and where it leads.");
        // On a computer, the overlay saves the settings.
        if cfg!(target_os = "android")
            && switch.changed()
            && let Err(e) = settings.save()
        {
            *message = e.to_string();
        }
    }

    /// Asks the game for what is on screen. Pinned and locked values always come.
    pub(super) fn request(&mut self, session: Option<&Session>, choices: bool, quick: bool) {
        let Some(session) = session.filter(|s| s.live()) else {
            self.view = None;
            return;
        };
        let tab = match self.tab {
            _ if quick => "none",
            ALL => "tree",
            SEARCH => "scan",
            _ => "none",
        };
        let open = self.open.iter().filter(|_| tab == "tree");
        let view = Ask::View {
            tab,
            open: open.map(|(path, from)| (path.clone(), *from)).collect(),
            from: self.from,
            engine: self.reach.engine,
            hidden: self.reach.hidden,
            choices,
        };
        if self.view.as_ref() != Some(&view) && session.ask(&view).is_ok() {
            self.view = Some(view);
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
        let state = &mut *state;
        // Apps keep the bridge they were patched with.
        let old = state.unity.scan.is_none();
        match self.tab {
            ALL if old => widgets::banner(
                ui,
                "This game has the bridge of an older UniversalCheats, which only knows plain variables. Patch the game again to update it.",
            ),
            ALL => self.all(ui, quick, session, state, translator, message),
            SEARCH if old => {
                let engine = EngineKind::RenPy;
                scan::show(ui, bar, quick, engine, session, state, translator, message);
            }
            SEARCH => self.search(ui, quick, session, state, translator, message),
            _ => self.plain(ui, quick, session, state, translator, message),
        }
    }

    fn plain(
        &mut self,
        ui: &mut Ui,
        quick: &mut Quick,
        session: &Session,
        state: &mut GameState,
        translator: &Translator,
        message: &mut String,
    ) {
        if self.tab == 0 {
            super::speed_bar(ui, session, state, message);
        }
        ui.weak("Plain values of the default store. Lists, objects, other stores and persistent data are under All Variables.");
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
        let GameState { store, held, .. } = state;
        let rows: Vec<_> = store
            .iter()
            .filter(|(_, value)| value.is_boolean() == (self.tab == FLAGS))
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
            let edit = |(key, _, value): &(&String, String, &Value)| Edit::Store {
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

    /// What a search and the tree include.
    fn choices(&mut self, ui: &mut Ui, find: bool) {
        let hidden = widgets::chip("Names with _").selected(self.reach.hidden);
        let hint = "Variables of a store whose names start with an underscore.\nInside of objects they are always listed.";
        self.reach.hidden ^= ui.add(hidden).on_hover_text(hint).clicked();
        let engine = widgets::chip("Engine & Python").selected(self.reach.engine);
        let hint = "What belongs to Ren'Py and Python. Ren'Py does not note who created\na variable, so this is a good guess.";
        self.reach.engine ^= ui.add(engine).on_hover_text(hint).clicked();
        MenuButton::from_button(chip("Where to search")).ui(ui, |ui| {
            let reach = &mut self.reach;
            ui.checkbox(&mut reach.persistent, "Persistent data");
            ui.checkbox(&mut reach.screens, "Variables of open screens");
            if find {
                ui.checkbox(&mut self.editable, "Only values that can be edited");
            }
            ui.separator();
            ui.label("How deep");
            ui.horizontal(|ui| {
                for depth in DEPTHS {
                    let title = match depth {
                        0 => "Names only".into(),
                        30 => "All".into(),
                        _ => depth.to_string(),
                    };
                    ui.selectable_value(&mut reach.depth, depth, title);
                }
            });
            ui.weak("How many lists and objects inside of each other are opened.\nA large game can take a minute. It goes on meanwhile.");
            if find {
                ui.separator();
                ui.label("The most results");
                ui.horizontal(|ui| {
                    for limit in LIMITS {
                        let title = format!("{} k", limit / 1000);
                        ui.selectable_value(&mut self.limit, limit, title);
                    }
                });
            }
        });
    }

    fn find(&self, text: Option<String>, stop: bool) -> Ask {
        Ask::Find {
            text,
            stop,
            within: self.within,
            editable: self.editable,
            limit: self.limit,
            reach: self.reach.clone(),
        }
    }

    /// Goes on with the results after something has changed in the game.
    fn next(&mut self, ui: &mut Ui, found: &Found) -> Option<Ask> {
        if found.searches == 0 {
            ui.weak("To search these results again after a change, patch the game again: its bridge is an older one.");
            return None;
        }
        ui.horizontal_wrapped(|ui| {
            ui.label("Changed in the game? Keep only");
            // Any value would keep them all.
            let modes = Mode::ALL.into_iter().filter(|mode| *mode != Mode::Unknown);
            let modes: Vec<_> = modes.collect();
            search::comparison(ui, &mut self.again.mode, &modes, true);
            let enter = self.again.mode.takes_value() && search::wanted(ui, &mut self.again.value);
            let problem = match Goal::new(&self.again) {
                _ if found.running => Some("A search is running.".into()),
                _ if found.total == 0 => {
                    Some("Nothing is left. Press Search to start over.".into())
                }
                goal => goal.err(),
            };
            let ready = problem.is_none();
            let button = ui
                .add_enabled(ready, widgets::primary("Search Again"))
                .on_hover_text(
                    "Reads only these results again. Each time compares with the search before.",
                )
                .on_disabled_hover_text(problem.unwrap_or_default());
            (button.clicked() || enter && ready).then(|| {
                self.from = 0;
                Ask::Again(self.again.clone())
            })
        })
        .inner
    }

    /// The controls above the tree.
    fn controls(&mut self, ui: &mut Ui, tree: &Tree) -> Option<Ask> {
        let mut ask = None;
        ui.horizontal_wrapped(|ui| {
            // Drop-down lists do not move to the next line by themselves.
            let width = (ui.available_width() - 210.).clamp(120., 300.);
            let field = ui.add(
                widgets::field(&mut self.text)
                    .hint_text("Name, path, value or type")
                    .char_limit(256)
                    .desired_width(width),
            );
            let titles = [
                (Within::All, "Names & values"),
                (Within::Name, "Names & paths"),
                (Within::Value, "Values"),
                (Within::Type, "Types"),
            ];
            let title = titles.iter().find(|(within, _)| *within == self.within);
            egui::ComboBox::from_id_salt("search within")
                .selected_text(title.map_or("", |(_, title)| title))
                .width(130.)
                .show_ui(ui, |ui| {
                    for (within, title) in titles {
                        ui.selectable_value(&mut self.within, within, title);
                    }
                })
                .response
                .on_hover_text("A dot or bracket looks for a part of the path: hero. or gui.\nQuotes only look for texts: \"100\"");
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let ready = !self.text.trim().is_empty();
            let start = ui.add_enabled(ready, widgets::primary("Search"));
            let start = start.on_hover_text("Look through the whole game once");
            if start.clicked() || enter && ready {
                self.from = 0;
                ask = Some(self.find(Some(self.text.clone()), false));
            }
            let Some(found) = &tree.found else { return };
            if found.running && ui.button("Stop").clicked() {
                ask = Some(self.find(None, true));
            }
            if ui.button("Back to All").clicked() {
                self.from = 0;
                ask = Some(self.find(None, false));
            }
        });
        if let Some(found) = &tree.found {
            ask = ask.or(self.next(ui, found));
        }
        ui.horizontal_wrapped(|ui| {
            self.choices(ui, true);
            if let Some(found) = &tree.found {
                if found.running {
                    ui.spinner();
                }
                ui.label(summary(found));
            } else {
                ui.weak(&tree.runtime);
            }
        });
        ask
    }

    fn all(
        &mut self,
        ui: &mut Ui,
        quick: &mut Quick,
        session: &Session,
        state: &mut GameState,
        translator: &Translator,
        message: &mut String,
    ) {
        let GameState { tree, held, .. } = state;
        let Some(tree) = tree else {
            ui.weak("Reading the variables…");
            return;
        };
        ui.weak("Everything the running game has, as it is now. Loading, rollback and the game itself can bring old values back, and only saving keeps new ones.");
        let mut asked = self.controls(ui, tree);
        let shared = self.open.contains_key(PERSISTENT)
            || (tree.found.iter()).any(|found| found.rows.iter().any(|row| persistent(&row.path)));
        if shared {
            ui.horizontal_wrapped(|ui| {
                let mut on = tree.trusted;
                let title = "Allow changes to persistent data";
                if ui.checkbox(&mut on, title).changed() {
                    asked = Some(Ask::Trust { on });
                }
                ui.weak("All saves share it, and the game writes it to disk by itself. Loading does not bring old values back.");
            });
        }
        let lines = match &tree.found {
            None => lines(tree, &self.open),
            Some(found) => {
                let branches = tree.open.iter().map(|b| (b.path.as_str(), b)).collect();
                let mut out = Vec::new();
                for leaf in &found.rows {
                    out.push(Line::Leaf(leaf, 0, true));
                    if self.open.contains_key(&leaf.path) {
                        children(&leaf.path, 1, tree, &branches, &self.open, &mut out);
                    }
                }
                if found.total > RESULTS {
                    let place = [found.from, found.rows.len(), found.total];
                    out.push(Line::Pages(None, place, 0));
                }
                out
            }
        };
        if let Some(found) = &tree.found {
            let rows = found
                .rows
                .iter()
                .filter(|leaf| is_path(&leaf.path) && (tree.trusted || !persistent(&leaf.path)));
            let edits: Vec<_> = rows.filter_map(change).collect();
            let label = format!("{} values shown", edits.len());
            if let Some(action) = self.bulk.show(ui, &label, edits.len()) {
                self.bulk.apply(&action, edits, held);
            }
        }
        let stacked = ui.available_width() < 700.;
        let height = if stacked { 66. } else { 32. };
        let list = widgets::list(ui, ("variables", tree.found.is_some()));
        let mut act = None;
        list.show_rows(ui, height, lines.len(), |ui, range| {
            for index in range {
                let line = &lines[index];
                let id = match line {
                    Line::Place(place) => ("place", place.path.as_str()),
                    Line::Leaf(leaf, ..) => ("leaf", leaf.path.as_str()),
                    Line::Pages(path, ..) => ("pages", path.unwrap_or("@results")),
                    Line::Note(..) => ("note", ""),
                };
                let locked = matches!(line, Line::Leaf(leaf, ..)
                    if held.locks.contains_key(&LockKey::Store(leaf.path.clone())));
                ui.push_id((id, index), |ui| {
                    theme::row(ui, index, locked, height);
                    let done = self.line(ui, line, stacked, tree.trusted, quick, held, translator);
                    act = act.take().or(done);
                });
            }
        });
        match act {
            None => (),
            Some(Act::Toggle(path)) => {
                if self.open.remove(&path).is_none() {
                    self.open.insert(path, 0);
                } else {
                    self.open.retain(|other, _| !inside(&path, other));
                }
            }
            Some(Act::Page(None, from)) => self.from = from,
            Some(Act::Page(Some(path), from)) => {
                self.open.retain(|other, _| !inside(&path, other));
                self.open.insert(path, from);
            }
            Some(Act::Change(edit)) => *message = submit(session, &mut held.locks, edit),
        }
        if let Some(ask) = asked
            && let Err(problem) = session.ask(&ask)
        {
            *message = problem;
        }
    }

    /// The triangle and the name of an entry. Both open it if there is something
    /// inside.
    fn name(
        &self,
        ui: &mut Ui,
        path: &str,
        title: RichText,
        opens: bool,
        width: f32,
    ) -> Option<Act> {
        let size = egui::vec2(20., 24.);
        let mut clicked = false;
        if opens {
            let open = self.open.contains_key(path);
            let hint = if open { "Close" } else { "Look inside" };
            let (_, mut icon) = ui.allocate_exact_size(size, egui::Sense::click());
            icon.rect = egui::Rect::from_center_size(icon.rect.center(), egui::Vec2::splat(13.));
            egui::collapsing_header::paint_default_icon(ui, f32::from(open), &icon);
            clicked = icon.on_hover_text(hint).clicked();
        } else {
            ui.add_space(size.x + ui.spacing().item_spacing.x);
        }
        let layout = egui::Layout::left_to_right(egui::Align::Center);
        ui.allocate_ui_with_layout(egui::vec2(width, size.y), layout, |ui| {
            ui.set_width(width);
            let whole = title.text().to_owned();
            let mut label = egui::Label::new(title).truncate().selectable(false);
            if opens {
                label = label.sense(egui::Sense::click());
            }
            clicked |= ui.add(label).on_hover_text(whole).clicked();
        });
        clicked.then(|| Act::Toggle(path.into()))
    }

    #[allow(clippy::too_many_arguments)]
    fn line(
        &self,
        ui: &mut Ui,
        line: &Line,
        stacked: bool,
        trusted: bool,
        quick: &mut Quick,
        held: &mut Held,
        translator: &Translator,
    ) -> Option<Act> {
        let mut act = None;
        let step = if stacked { 10. } else { 22. };
        match line {
            Line::Place(place) => {
                ui.horizontal(|ui| {
                    ui.set_height(32.);
                    let title = match place.path.as_str() {
                        "" => "Default store",
                        PERSISTENT => "Persistent data",
                        "@screens" => "Open screens",
                        other => other,
                    };
                    let title = RichText::new(title).color(theme::CYAN).strong();
                    let width = (ui.available_width() - 160.).min(260.);
                    act = self.name(ui, &place.path, title, true, width);
                    let engine = if place.engine { " · Ren'Py's own" } else { "" };
                    ui.weak(format!("{}{engine}", place.size));
                });
            }
            Line::Note(text, depth) => {
                ui.horizontal(|ui| {
                    ui.set_height(32.);
                    ui.add_space(*depth as f32 * step + 28.);
                    weak(ui, text, text);
                });
            }
            Line::Pages(path, [from, shown, total], depth) => {
                ui.horizontal(|ui| {
                    ui.set_height(32.);
                    ui.add_space(*depth as f32 * step);
                    let page = if path.is_some() { 100 } else { RESULTS };
                    let mut button = |ui: &mut Ui, on, title: &str, to| {
                        if ui.add_enabled(on, chip(title)).clicked() {
                            act = Some(Act::Page(path.map(str::to_owned), to));
                        }
                    };
                    let end = from + shown;
                    button(ui, *from > 0, "First", 0);
                    button(ui, *from > 0, "Previous", from.saturating_sub(page));
                    button(ui, end < *total, "Next", end);
                    button(ui, end < *total, "Last", (total - 1) / page * page);
                    ui.weak(format!("{} to {end} of {total}", from + 1));
                });
            }
            Line::Leaf(leaf, depth, whole) => {
                let closed = persistent(&leaf.path) && !trusted;
                let now = change(leaf);
                let name = if *whole { &leaf.path } else { &leaf.name };
                let name = translator.display_with_original(name);
                let mut kind = if leaf.class.is_empty() {
                    leaf.kind.clone()
                } else {
                    leaf.class.clone()
                };
                if leaf.size > 0 {
                    kind += &format!(" · {}", leaf.size);
                }
                if !leaf.previous.is_empty() {
                    kind += &format!(" · was {}", leaf.previous);
                }
                let mut toggled = None;
                let mut end = |ui: &mut Ui| {
                    if let Some(now) = &now {
                        buttons(ui, quick, held, now, closed);
                    }
                    let edit = value(ui, quick, leaf, now.as_ref(), closed);
                    act = edit.map(Act::Change);
                };
                ui.horizontal(|ui| {
                    ui.set_height(32.);
                    let start = ui.available_width();
                    ui.add_space(*depth as f32 * step);
                    // The values stand below each other.
                    let rest = if stacked {
                        0.
                    } else {
                        editor_width(start) + BUTTONS
                    };
                    let short = stacked && leaf.previous.is_empty();
                    let kinds = if short { 90. } else { 130. };
                    let width = ui.available_width() - rest - kinds;
                    let opens = leaf.size > 0 && !leaf.around;
                    let width = (width - 40.).max(60.);
                    toggled = self.name(ui, &leaf.path, name.as_str().into(), opens, width);
                    let size = egui::vec2(kinds, 24.);
                    let layout = egui::Layout::left_to_right(egui::Align::Center);
                    ui.allocate_ui_with_layout(size, layout, |ui| {
                        ui.set_width(kinds);
                        weak(ui, &kind, &format!("{kind}\n{}", leaf.path));
                    });
                    if !stacked {
                        end(ui);
                    }
                });
                if stacked {
                    ui.horizontal(|ui| {
                        ui.set_height(30.);
                        ui.add_space(*depth as f32 * step + 28.);
                        end(ui);
                    });
                }
                act = act.or(toggled);
            }
        }
        act
    }

    fn search(
        &mut self,
        ui: &mut Ui,
        quick: &mut Quick,
        session: &Session,
        state: &mut GameState,
        translator: &Translator,
        message: &mut String,
    ) {
        let GameState {
            unity: data, held, ..
        } = state;
        ui.horizontal_wrapped(|ui| self.choices(ui, false));
        self.finder.request.reach = Some(self.reach.clone());
        let engine = EngineKind::RenPy;
        if let Err(problem) = self.finder.show(ui, engine, session, data, |_| ()) {
            *message = problem;
        }
        let changed = ui
            .horizontal(|ui| {
                let hint = "Filter this list by path, type or value";
                widgets::search(ui, &mut self.filter, hint, 330.).changed()
            })
            .inner;
        let needle = self.filter.trim().to_lowercase();
        let rows: Vec<_> = data
            .rows
            .iter()
            .filter(|row| {
                row.group == MATCH
                    && (needle.is_empty()
                        || [&row.id, &row.class_name, &row.value]
                            .iter()
                            .any(|text| text.to_lowercase().contains(&needle)))
            })
            .collect();
        let edits = rows.iter().filter(|row| is_path(&row.id));
        let label = format!("{} values shown", rows.len());
        if let Some(action) = self.bulk.show(ui, &label, rows.len()) {
            let edits = edits.filter_map(|row| scanned(row)).collect();
            self.bulk.apply(&action, edits, held);
        }
        let mut scroll = widgets::list(ui, "variables scan");
        if changed {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        let columns = search::Columns::of(ui);
        if let Some(columns) = columns.as_ref().filter(|_| !rows.is_empty()) {
            columns.header(ui, engine);
        }
        let height = if columns.is_some() { 32. } else { 60. };
        scroll.show_rows(ui, height, rows.len(), |ui, range| {
            for index in range {
                let row = rows[index];
                let now = scanned(row);
                let key = LockKey::Store(row.id.clone());
                let mut edit = None;
                ui.push_id(&row.id, |ui| {
                    theme::row(ui, index, held.locks.contains_key(&key), height);
                    // Two parts of a row need it, one after the other.
                    let both = std::cell::RefCell::new((&mut *quick, &mut *held));
                    let front = |ui: &mut Ui| {
                        let (quick, held) = &mut *both.borrow_mut();
                        if let Some(now) = &now {
                            buttons(ui, quick, held, now, false);
                        }
                    };
                    let mut value = |ui: &mut Ui| {
                        if row.gone {
                            return weak(ui, "Gone", "The next scan drops it.");
                        }
                        let Some(now) = &now else {
                            return weak(ui, &row.value, reason(&row.fixed));
                        };
                        edit = both.borrow_mut().0.editor.show(ui, now, &row.name);
                    };
                    let previous = row.previous.as_deref().unwrap_or_default();
                    if let Some(columns) = &columns {
                        let [owner, name] = [&row.owner, &row.name]
                            .map(|text| translator.display_with_original(text));
                        let texts = [&owner, &row.class_name, &name, python(&row.kind), previous];
                        return columns.row(ui, texts, front, value);
                    }
                    ui.spacing_mut().item_spacing.y = 4.;
                    let line = egui::vec2(ui.available_width(), 24.);
                    let layout = egui::Layout::right_to_left(egui::Align::Center);
                    ui.allocate_ui_with_layout(line, layout, |ui| {
                        scan::previous_label(ui, previous);
                        let path = translator.display_with_original(&row.id);
                        quick::name_label(ui, ui.available_width(), &path);
                    });
                    ui.horizontal(|ui| {
                        ui.set_height(32.);
                        front(ui);
                        value(ui);
                    });
                });
                if let Some(edit) = edit {
                    *message = submit(session, &mut held.locks, edit);
                }
            }
        });
    }
}

/// What the bridge sends for a small game.
#[cfg(test)]
pub(super) mod samples {
    use super::*;
    use serde_json::json;

    pub fn tree(found: bool) -> Tree {
        let leaf = |path: &str, kind: &str, more: Value| {
            let name = path.rsplit('.').next().unwrap();
            let name = name.find('[').map_or(name, |at| &name[at..]);
            let mut leaf = json!({ "path": path, "name": name, "kind": kind });
            let more = more.as_object().unwrap().clone();
            leaf.as_object_mut().unwrap().extend(more);
            leaf
        };
        let hero = vec![
            leaf(
                "hero.friend",
                "object",
                json!({"class": "Person", "text": "Lucy", "size": 4}),
            ),
            leaf("hero.health", "float", json!({"value": 72.5})),
            leaf("hero.home", "none", json!({"fixed": "none"})),
            leaf(
                "hero.items",
                "list",
                json!({"class": "RevertableList", "text": "\"key\", \"map\"", "size": 240}),
            ),
            leaf("hero.name", "str", json!({"value": "Eve"})),
        ];
        let mut store = vec![
            leaf("day", "int", json!({"value": 12})),
            leaf(
                "ending",
                "tuple",
                json!({"text": "1, \"good\"", "size": 2, "class": "tuple"}),
            ),
            leaf(
                "hero",
                "object",
                json!({"class": "Hero", "text": "Eve", "size": 5}),
            ),
            leaf("met_lucy", "bool", json!({"value": true})),
            leaf(
                "partner",
                "object",
                json!({"class": "Person", "text": "Lucy", "size": 4, "same": "hero.friend"}),
            ),
        ];
        let long = "a_very_long_name_that_does_not_fit_into_one_line".repeat(3);
        store.push(leaf(
            &long,
            "str",
            json!({"fixed": "long", "text": "Once upon a time ".repeat(7)}),
        ));
        let items: Vec<_> = (100..200)
            .map(|n| {
                leaf(
                    &format!("hero.items[{n}]"),
                    "str",
                    json!({"value": format!("item {n}")}),
                )
            })
            .collect();
        let mut tree = json!({
            "runtime": "Ren'Py 8.3.7 · Python 3.9", "run": "1", "trusted": false, "full": false,
            "stores": [
                {"path": "", "engine": false, "size": 6},
                {"path": "store.gui", "engine": false, "size": 154},
                {"path": "store.updater", "engine": true, "size": 40},
                {"path": "persistent", "engine": false, "size": 2},
                {"path": "@screens", "engine": false, "size": 1},
            ],
            "open": [
                {"path": "", "from": 0, "total": 6, "hidden": 644, "rows": store},
                {"path": "hero", "from": 0, "total": 5, "rows": hero, "computed": ["level", "title"]},
                {"path": "hero.items", "from": 100, "total": 240, "rows": items},
                {"path": "persistent", "from": 0, "total": 2, "rows": [
                    leaf("persistent.best", "int", json!({"value": 900})),
                    leaf("persistent.endings", "set", json!({"class": "RevertableSet", "text": "1, 3", "size": 2})),
                ]},
                {"path": "store.gui", "gone": true},
            ],
        });
        if found {
            tree["found"] = json!({
                "from": 0, "total": 415, "cut": "limit", "running": true, "visited": 52_310, "deeper": 12,
                "searches": 2,
                "rows": [
                    leaf("hero.health", "float", json!({"value": 72.5, "previous": "80.25"})),
                    leaf("hero.items", "list", json!({"class": "RevertableList", "text": "\"key\"", "size": 240})),
                    leaf("hero.pet", "gone", json!({})),
                    leaf("persistent.best", "int", json!({"value": 900})),
                    leaf("seen[#3]", "str", json!({"value": "park", "fixed": "set"})),
                ],
            });
        }
        serde_json::from_value(tree).unwrap()
    }

    pub fn rows() -> Vec<UnityRow> {
        let row = |path: &str, owner: &str, class: &str, kind: &str, value: &str, fixed: &str| {
            let name = path.rsplit('.').next().unwrap();
            serde_json::from_value(json!({
                "id": path, "group": MATCH, "owner": owner, "className": class, "instance": 0,
                "name": name, "kind": kind, "value": value, "previous": "80", "fixed": fixed,
            }))
            .unwrap()
        };
        vec![
            row("gold", "Default store", "StoreModule", "Long", "72", ""),
            row("hero.health", "hero", "Hero", "Double", "72.5", ""),
            row("ending[0]", "ending", "tuple", "Long", "72", "tuple"),
        ]
    }
}

#[test]
fn the_tree_shows_what_is_open() {
    let tree = samples::tree(false);
    let shown = |open: &[&str]| -> Vec<String> {
        let open = open.iter().map(|path| (path.to_string(), 0)).collect();
        let lines = lines(&tree, &open);
        let text = |line: &Line| match line {
            Line::Place(place) => format!("+{}", place.path),
            Line::Leaf(leaf, depth, _) => format!("{depth} {}", leaf.path),
            Line::Pages(path, place, depth) => format!("{depth} {path:?} {place:?}"),
            Line::Note(text, depth) => format!("{depth} {text}"),
        };
        lines.iter().map(text).collect()
    };
    let closed = [
        "+",
        "+store.gui",
        "+store.updater",
        "+persistent",
        "+@screens",
    ];
    assert_eq!(shown(&[]), closed);
    let lines = shown(&["", "hero", "persistent"]);
    assert_eq!(
        lines[..6],
        [
            "+",
            "1 day",
            "1 ending",
            "1 hero",
            "2 hero.friend",
            "2 hero.health"
        ]
    );
    assert!(lines[9].starts_with("2 Not read") && lines[9].ends_with("level, title"));
    assert_eq!(lines[10], "1 met_lucy");
    assert!(lines[13].starts_with("1 644 more belong"));
    assert!(
        lines.ends_with(
            &["1 persistent.best", "1 persistent.endings", "+@screens"].map(String::from)
        )
    );
    // Long lists come in pages.
    let lines = shown(&["", "hero", "hero.items"]);
    assert_eq!(lines[8], "3 hero.items[100]");
    assert!(
        lines.contains(&"3 Some(\"hero.items\") [100, 100, 240]".into()),
        "{lines:?}"
    );
    // An entry that is gone, and one that has not arrived yet.
    assert!(shown(&["store.gui"])[2].contains("does not have this"));
    assert_eq!(shown(&["store.updater"])[3], "1 Reading…");
}

#[test]
fn closing_an_entry_closes_what_is_inside() {
    for (parent, path, expected) in [
        ("", "hero", true),
        ("", "persistent", false),
        ("", "persistent.x", false),
        ("", "store.gui", false),
        ("", "", false),
        ("hero", "hero.items", true),
        ("hero", "hero[1]", true),
        ("hero", "heroine", false),
        ("persistent", "persistent.x", true),
    ] {
        assert_eq!(inside(parent, path), expected, "{parent} {path}");
    }
}

/// Clicks through the page of everything and looks at what the game is asked.
#[cfg(not(target_os = "android"))]
#[test]
fn the_tree_asks_for_what_is_opened() {
    use super::{Trainer, tests::deck_frame};
    let ctx = egui::Context::default();
    let mut trainer = Trainer::new(None);
    trainer.install_style(&ctx);
    trainer.scanning = None;
    let game = crate::detector::Game {
        root: "/games/story".into(),
        executable: None,
        engine: EngineKind::RenPy,
        has_anticheat: false,
        scripts: crate::detector::Scripts::Unavailable,
    };
    trainer.quick = Quick::new(&game, String::new());
    trainer.game = Some(game);
    let (session, mut sent) = Session::listening();
    trainer.session = Some(session);
    {
        let mut state = trainer.state.lock().unwrap();
        state.unity.scan = Some(Default::default());
        state.tree = Some(samples::tree(false));
        state.unity.rows = samples::rows();
        state.unity.matches = 3;
    }
    let mut click = |trainer: &mut Trainer, title: &str, nth: usize| {
        let texts = deck_frame(&ctx, trainer, None);
        let place = texts.iter().filter(|(text, _)| text == title).nth(nth);
        let place = place
            .unwrap_or_else(|| panic!("no {title} {nth} in {texts:?}"))
            .1;
        while sent.try_recv().is_ok() {}
        let texts = deck_frame(&ctx, trainer, Some(place.center()));
        let mut asked: Vec<Value> = Vec::new();
        while let Ok(text) = sent.try_recv() {
            asked.push(serde_json::from_str(&text).unwrap());
        }
        let texts: Vec<_> = texts.into_iter().map(|(text, _)| text).collect();
        (texts, asked)
    };
    let has = |texts: &[String], text: &str| texts.iter().any(|t| t.contains(text));

    let (texts, asked) = click(&mut trainer, "All Variables", 0);
    let expected = serde_json::json!({
        "cmd": "view", "tab": "tree", "open": [["", 0]], "from": 0, "engine": false, "hidden": false,
        "choices": true,
    });
    assert_eq!(asked, [expected]);
    for text in [
        "Default store",
        "store.gui",
        "Persistent data",
        "day",
        "Same as hero.friend",
    ] {
        assert!(has(&texts, text), "{text} in {texts:?}");
    }
    let (texts, asked) = click(&mut trainer, "hero", 0);
    assert_eq!(asked[0]["open"], serde_json::json!([["", 0], ["hero", 0]]));
    assert!(has(&texts, "health") && has(&texts, "Not read") && has(&texts, "None"));
    let (_, asked) = click(&mut trainer, "Engine & Python", 0);
    assert_eq!(asked[0]["engine"], true);

    // Pinning and locking use the path, as a script would write it.
    let (_, _) = click(&mut trainer, "🔒", 0);
    let held = |trainer: &Trainer| {
        let state = trainer.state.lock().unwrap();
        state.held.locks.keys().cloned().collect::<Vec<_>>()
    };
    assert_eq!(held(&trainer), [LockKey::Store("day".into())]);
    click(&mut trainer, "☆", 1);
    trainer.follow_values();
    let pinned = trainer.state.lock().unwrap().held.pinned.clone();
    assert_eq!(pinned.into_iter().collect::<Vec<_>>(), ["hero.health"]);

    // Closing the store also closes the hero.
    let (texts, asked) = click(&mut trainer, "Default store", 0);
    assert_eq!(asked[0]["open"], serde_json::json!([]));
    assert!(!has(&texts, "health"));
    // Persistent data can only be changed after a permission.
    let (texts, _) = click(&mut trainer, "Persistent data", 0);
    assert!(has(&texts, "All saves share it") && has(&texts, "900"));
    assert!(!texts.contains(&"Set".into()));
    let (_, asked) = click(&mut trainer, "Allow changes to persistent data", 0);
    assert!(
        asked.contains(&serde_json::json!({"cmd": "trust", "on": true})),
        "{asked:?}"
    );
    trainer.state.lock().unwrap().tree.as_mut().unwrap().trusted = true;
    let (texts, _) = click(&mut trainer, "Persistent data", 0);
    assert!(!has(&texts, "900"));
    let (texts, _) = click(&mut trainer, "Persistent data", 0);
    assert!(texts.contains(&"Set".into()));

    // A search starts with a text, and its results take the place of the tree.
    assert!(
        click(&mut trainer, "Search", 0)
            .1
            .iter()
            .all(|asked| asked["cmd"] != "find")
    );
    trainer.renpy.text = "hero".into();
    let (_, asked) = click(&mut trainer, "Search", 0);
    let find = asked.iter().find(|asked| asked["cmd"] == "find").unwrap();
    let reach = serde_json::json!({
        "engine": true, "hidden": false, "persistent": true, "screens": false, "depth": 3,
    });
    assert_eq!(
        (&find["text"], &find["within"], &find["reach"]),
        (&"hero".into(), &"all".into(), &reach)
    );
    trainer.state.lock().unwrap().tree = Some(samples::tree(true));
    let (texts, asked) = click(&mut trainer, "Stop", 0);
    assert_eq!(
        (&asked[0]["stop"], &asked[0]["text"]),
        (&true.into(), &Value::Null)
    );
    assert!(has(
        &texts,
        "415 results in 52310 values · stopped at the most results"
    ));
    assert!(has(&texts, "hero.items") && has(&texts, "Gone") && has(&texts, "1 to 5 of 415"));
    assert!(has(&texts, "Search 2 · 415") && has(&texts, "float · was 80.25"));
    let (_, asked) = click(&mut trainer, "Next", 0);
    assert_eq!(asked[0]["from"], 5);

    // After a change in the game, the results are searched again.
    let again = |asked: &[Value]| asked.iter().find(|a| a["cmd"] == "again").cloned();
    let found = |trainer: &Trainer, change: fn(&mut Found)| {
        let mut state = trainer.state.lock().unwrap();
        change(state.tree.as_mut().unwrap().found.as_mut().unwrap());
    };
    trainer.renpy.again.value = "90".into();
    let (_, asked) = click(&mut trainer, "Search Again", 0);
    assert_eq!(again(&asked), None, "one is running");
    found(&trainer, |found| found.running = false);
    let (_, asked) = click(&mut trainer, "Search Again", 0);
    let next = again(&asked).unwrap();
    assert_eq!(
        (&next["step"], &next["mode"], &next["value"]),
        (&"next".into(), &"exact".into(), &"90".into())
    );
    assert!(asked.iter().any(|a| a["from"] == 0), "the first page");
    click(&mut trainer, "Exact Value", 0);
    let (texts, _) = click(&mut trainer, "Decreased", 0);
    assert!(!texts.contains(&"90".into()), "there is nothing to enter");
    let (_, asked) = click(&mut trainer, "Search Again", 0);
    assert_eq!(again(&asked).unwrap()["mode"], "decreased");
    found(&trainer, |found| found.total = 0);
    let (_, asked) = click(&mut trainer, "Search Again", 0);
    assert_eq!(again(&asked), None, "nothing is left");
    found(&trainer, |found| found.searches = 0);
    let (texts, asked) = click(&mut trainer, "Back to All", 0);
    assert!(has(&texts, "patch the game again") && !has(&texts, "Search Again"));
    let end =
        |asked: &Value| asked["cmd"] == "find" && asked["stop"] == false && asked["text"].is_null();
    assert!(asked.iter().any(end), "{asked:?}");

    // A scan looks at the same places, and its results are edited by path.
    let (texts, asked) = click(&mut trainer, "Search by Value", 0);
    assert_eq!(asked[0]["tab"], "scan");
    assert!(has(&texts, "Inside of") && has(&texts, "float") && !has(&texts, "Fields"));
    let (_, asked) = click(&mut trainer, "−", 0);
    assert_eq!(
        asked,
        [serde_json::json!({"type": "store", "key": "gold", "value": 71})]
    );
    trainer.renpy.finder.request.value = "72".into();
    let (_, asked) = click(&mut trainer, "First Scan", 0);
    assert_eq!(
        (&asked[0]["cmd"], &asked[0]["reach"]),
        (&"scan".into(), &reach)
    );

    // An app that was patched long ago only has plain variables.
    let mut state = trainer.state.lock().unwrap();
    state.unity.scan = None;
    state.tree = None;
    drop(state);
    let (texts, _) = click(&mut trainer, "All Variables", 0);
    assert!(has(&texts, "Patch the game again"));
    let (texts, _) = click(&mut trainer, "Search by Value", 0);
    assert!(has(&texts, "Unknown Initial Value"));
}
