//! The headers of groups in the list, the menus that move things, and where a
//! dragged row goes.
use super::{
    super::{
        theme,
        widgets::{self, chip},
    },
    Quick,
};
use crate::{
    config::QuickList,
    groups::{Line, NAME, Node},
    state::QuickEntry,
};
use eframe::egui::{
    self, Id, Popup, PopupCloseBehavior, Rect, RichText, Sense, Ui, UiBuilder,
    containers::menu::{MenuButton, MenuConfig},
    vec2,
};
use std::ops::Range;

/// The height of a header.
pub(super) const HEADER: f32 = 34.;
const UNNAMED: &str = "Unnamed group";
/// How far to the side a dragged row goes one group in or out.
const STEP: f32 = 24.;
/// A step in the order leaves the menu open for the next one.
const STAY: PopupCloseBehavior = PopupCloseBehavior::CloseOnClickOutside;

/// How a row is drawn.
#[derive(Clone, Copy)]
pub(super) struct Look {
    /// Counts the rows on the screen.
    pub number: usize,
    /// How far it is moved in by the groups around it.
    pub indent: f32,
    /// With its value in a second line.
    pub stacked: bool,
    /// While it is dragged.
    pub lifted: bool,
}

/// What can be done with the locks of a group.
#[derive(Clone, Copy, Default)]
pub(super) struct Locks {
    /// Something inside can still be locked.
    lock: bool,
    /// Something inside can be released.
    unlock: bool,
}

/// What was chosen in a header or in the menu of a row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Order {
    Fold(u32),
    Rename(u32),
    /// A new group inside of this one.
    Add(u32),
    /// A new group around this.
    Wrap(Node),
    Into(Node, u32),
    Out(Node),
    /// Past the next one in the same group. `true` is up.
    Step(Node, bool),
    /// Locks everything inside, or releases it with `false`.
    Hold(u32, bool),
    /// Without what is inside.
    Dissolve(u32),
    /// With everything inside.
    Delete(u32),
}

/// Where a dragged row goes when it is let go.
#[derive(Debug, PartialEq)]
pub(super) enum Goal {
    /// Where it was.
    Stay,
    /// Into the group of this row.
    Into { row: usize, id: u32 },
    /// The group of this row cannot take it.
    Refused { row: usize },
    /// Above this row, or below the last one.
    Gap {
        row: usize,
        depth: usize,
        parent: Option<u32>,
    },
}

pub(super) fn shown_name(name: &str) -> &str {
    match name.trim() {
        "" => UNNAMED,
        name => name,
    }
}

fn values(count: usize) -> String {
    match count {
        1 => "1 value".into(),
        n => format!("{n} values"),
    }
}

/// Everything that can be done with a row, apart from its value.
fn menu(ui: &mut Ui, list: &QuickList, node: Node, locks: Locks) -> Option<Order> {
    let mut chosen = None;
    let mut item = |ui: &mut Ui, title: &str, order: Order, on: bool| {
        if ui.add_enabled(on, egui::Button::new(title)).clicked() {
            chosen = Some(order);
            if !matches!(order, Order::Step(..)) {
                ui.close_kind(egui::UiKind::Menu);
            }
        }
    };
    if let Node::Group(id) = node {
        item(ui, "🔒 Lock All Inside", Order::Hold(id, true), locks.lock);
        item(
            ui,
            "🔓 Unlock All Inside",
            Order::Hold(id, false),
            locks.unlock,
        );
        ui.separator();
        item(ui, "Rename", Order::Rename(id), true);
        item(ui, "New Group Inside", Order::Add(id), list.has_room(id));
        ui.separator();
    }
    ui.menu_button("Move to Group", |ui| {
        egui::ScrollArea::vertical()
            .max_height(260.)
            .show(ui, |ui| {
                for line in list.lines() {
                    let Node::Group(id) = line.node else {
                        continue;
                    };
                    let name = list.group(id).map_or("", |group| &group.name);
                    let title = "    ".repeat(line.depth) + shown_name(name);
                    let on = list.parent(node) != Some(id) && list.fits(node, Some(id));
                    // Two groups can have the same name.
                    ui.push_id(id, |ui| item(ui, &title, Order::Into(node, id), on));
                }
                item(ui, "New Group…", Order::Wrap(node), list.wraps(node));
            });
    });
    let inside = list.parent(node).is_some();
    item(ui, "Move Out of Group", Order::Out(node), inside);
    for (title, up) in [("Move Up", true), ("Move Down", false)] {
        let on = list.neighbor(node, up).is_some();
        item(ui, title, Order::Step(node, up), on);
    }
    if let Node::Group(id) = node {
        ui.separator();
        let inside = list.inside(id);
        let count = inside
            .iter()
            .filter(|node| matches!(node, Node::Entry(_)))
            .count();
        if inside.is_empty() {
            item(ui, "Delete Group", Order::Dissolve(id), true);
        } else {
            ui.menu_button("Delete Group", |ui| {
                item(ui, "Keep What Is Inside", Order::Dissolve(id), true);
                let title = format!("Remove What Is Inside, Too ({})", values(count));
                item(ui, &title, Order::Delete(id), true);
            });
        }
    }
    chosen
}

impl Quick {
    /// Opens the menu of a row with the right mouse button or by holding a finger
    /// on it. The keyboard finds the same menu in the drawer or the header.
    pub(super) fn context(&self, row: &egui::Response, node: Node, locks: Locks) -> Option<Order> {
        let menu = |ui: &mut Ui| menu(ui, &self.list, node, locks);
        let shown = Popup::context_menu(row).close_behavior(STAY).show(menu);
        shown?.inner
    }

    /// A button for the same menu. egui numbers widgets in their order, so one
    /// with an ID of its own stays open and focused while its row moves.
    pub(super) fn menu_button(
        &self,
        ui: &mut Ui,
        id: Id,
        title: &str,
        width: f32,
        node: Node,
        locks: Locks,
    ) -> Option<Order> {
        let size = vec2(width, ui.spacing().interact_size.y);
        let (place, _) = ui.allocate_exact_size(size, Sense::empty());
        let layout = egui::Layout::centered_and_justified(egui::Direction::LeftToRight);
        let own = UiBuilder::new().layer_id(ui.layer_id()).max_rect(place);
        let own = own.layout(layout);
        let mut own = Ui::new(ui.ctx().clone(), id, own);
        own.set_clip_rect(ui.clip_rect());
        let (button, shown) = MenuButton::from_button(chip(title).truncate())
            .config(MenuConfig::new().close_behavior(STAY))
            .ui(&mut own, |ui| menu(ui, &self.list, node, locks));
        let chosen = shown?.inner?;
        // Whoever uses the keyboard goes on from here.
        if !matches!(chosen, Order::Step(..)) && ui.memory(|m| m.focused().is_some()) {
            button.request_focus();
        }
        Some(chosen)
    }

    /// The row of a group. `locked` tells whether an entry is held, and `free`
    /// whether it could be. Without a connection nothing can be released.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn header(
        &mut self,
        ui: &mut Ui,
        id: u32,
        look: Look,
        connected: bool,
        locked: impl Fn(&QuickEntry) -> bool,
        free: impl Fn(&QuickEntry) -> bool,
    ) -> Option<Order> {
        let node = Node::Group(id);
        let inside = self.list.inside(id);
        let entries = inside.iter().filter_map(|node| match node {
            Node::Entry(index) => self.list.entries.get(*index),
            Node::Group(_) => None,
        });
        let count = entries.clone().count();
        let locked = entries.clone().filter(|entry| locked(entry)).count();
        let locks = Locks {
            lock: entries.clone().any(free),
            unlock: connected && locked > 0,
        };
        let row = background(ui, node, HEADER - 2.);
        let mut chosen = self.context(&row, node, locks);
        let size = vec2(ui.available_width(), HEADER - 2.);
        let card = Rect::from_min_size(ui.cursor().min, size).expand2(vec2(3., 1.));
        let radius = f32::from(theme::RADIUS - 2);
        let light = if ui.rect_contains_pointer(card) {
            44
        } else {
            28
        };
        ui.painter()
            .rect_filled(card, radius, theme::tint(theme::CYAN, light));
        ui.horizontal(|ui| {
            ui.set_height(HEADER - 2.);
            self.handle(ui, node, look.lifted);
            let rename = self.rename.take_if(|own| *own == id).is_some();
            let group = self.list.group_mut(id)?;
            if chevron(ui, group.collapsed, shown_name(&group.name)) {
                chosen = Some(Order::Fold(id));
            }
            // What comes after the name.
            let rest = if look.stacked { 170. } else { 300. };
            let width = (ui.available_width() - rest).clamp(70., 280.);
            let field = Id::new(("quick group", id));
            if rename {
                let all = egui::text::CCursorRange::two(
                    egui::text::CCursor::new(0),
                    egui::text::CCursor::new(group.name.chars().count()),
                );
                let mut state = egui::text_edit::TextEditState::default();
                state.cursor.set_char_range(Some(all));
                state.store(ui.ctx(), field);
                ui.memory_mut(|memory| memory.request_focus(field));
            }
            // It looks like a title until it can be changed.
            let hovered = ui.ctx().read_response(field).is_some_and(|r| r.hovered());
            let framed = hovered || ui.memory(|memory| memory.has_focus(field));
            let name = widgets::field(&mut group.name)
                .id(field)
                .frame(framed)
                .font(egui::FontId::new(15., crate::fonts::details(true)))
                .text_color(theme::BRIGHT)
                .hint_text(UNNAMED)
                .char_limit(NAME)
                .desired_width(width);
            if ui.add(name).on_hover_text("Click to rename").changed() {
                self.unsaved.mark();
            }
            if !look.lifted {
                let own = Id::new(("quick group menu", id));
                chosen = self.menu_button(ui, own, "…", 32., node, locks).or(chosen);
            }
            let text = match count {
                0 if look.stacked => "Empty".into(),
                0 => "Empty · drag values here".into(),
                n => values(n),
            };
            ui.add(egui::Label::new(RichText::new(text).weak()).selectable(false));
            if count > 0 {
                let title = match locked {
                    0 => "🔒".into(),
                    n => format!("🔒 {n}"),
                };
                let hint = match (locks.lock, locks.unlock) {
                    (true, _) => "Lock all values inside as they are now, also hidden ones",
                    (_, true) => "Unlock all values inside, also hidden ones",
                    _ => "No value inside can be locked or unlocked now",
                };
                let on = locks.lock || locks.unlock;
                let button = ui.add_enabled_ui(on, |ui| {
                    widgets::toggle(ui, locked > 0, &title, theme::AMBER)
                        .on_hover_text(hint)
                        .on_disabled_hover_text(hint)
                });
                if button.inner.clicked() {
                    chosen = Some(Order::Hold(id, locks.lock));
                }
            }
            chosen
        })
        .inner
    }

    /// Does what was chosen, except for `Delete` and `Hold`.
    pub(super) fn obey(&mut self, order: Order) {
        let place = match order {
            Order::Into(node, id) => Some((node, Some(id), None)),
            Order::Out(node) => self.list.outside(node).map(|(p, b)| (node, p, b)),
            Order::Step(node, up) => self.list.neighbor(node, up).map(|(p, b)| (node, p, b)),
            Order::Add(parent) => {
                let id = self.add_group("");
                Some((Node::Group(id), Some(parent), None))
            }
            Order::Wrap(node) => {
                let parent = self.list.parent(node);
                let id = self.add_group("");
                self.place(Node::Group(id), parent, Some(node));
                // An empty group moves no entry.
                self.place(node, Some(id), None);
                self.reveal = Some(Node::Group(id));
                None
            }
            Order::Fold(id) => {
                if let Some(group) = self.list.group_mut(id) {
                    group.collapsed ^= true;
                }
                // A shortcut cannot be recorded out of sight.
                #[cfg(not(target_os = "android"))]
                self.keys.reset();
                self.unsaved.mark();
                None
            }
            Order::Rename(id) => {
                self.rename = Some(id);
                None
            }
            Order::Dissolve(id) => {
                self.list.dissolve(id);
                self.unsaved.mark();
                None
            }
            Order::Delete(_) | Order::Hold(..) => None,
        };
        if let Some((node, parent, before)) = place {
            self.place(node, parent, before);
        }
    }

    /// A new group at the end of the list. Without a name, it is typed next.
    pub(super) fn add_group(&mut self, name: &str) -> u32 {
        let id = if name.is_empty() {
            let id = self.list.add_group("New Group");
            self.rename = Some(id);
            id
        } else {
            self.list.add_group(name)
        };
        self.reveal = Some(Node::Group(id));
        self.unsaved.mark();
        id
    }

    /// Where the rows `own` go from here. `tops` has the place of every row and
    /// of the end, and `from` is where the row was taken. Onto a header means
    /// into its group. Between two rows, the way to the side decides if several
    /// groups end there.
    pub(super) fn goal(
        &self,
        lines: &[Line],
        tops: &[f32],
        height: f32,
        own: Range<usize>,
        pointer: egui::Pos2,
        from: f32,
    ) -> Goal {
        let Line { node, depth } = lines[own.start];
        let others: Vec<_> = (0..lines.len()).filter(|row| !own.contains(row)).collect();
        for &row in &others {
            let inner = tops[row] + HEADER * 0.25..tops[row] + HEADER * 0.75;
            if let Node::Group(id) = lines[row].node
                && inner.contains(&pointer.y)
            {
                return if self.list.fits(node, Some(id)) {
                    Goal::Into { row, id }
                } else {
                    Goal::Refused { row }
                };
            }
        }
        let middle = |row: usize| match lines[row].node {
            Node::Group(_) => tops[row] + HEADER / 2.,
            Node::Entry(_) => tops[row] + height / 2.,
        };
        let above = others.iter().filter(|row| middle(**row) < pointer.y);
        let above = &others[..above.count()];
        let below = others.get(above.len()).copied();
        let most = above.last().map_or(0, |row| {
            let open = match lines[*row].node {
                Node::Group(id) => self.list.group(id).is_some_and(|group| !group.collapsed),
                Node::Entry(_) => false,
            };
            lines[*row].depth + usize::from(open)
        });
        let least = below.map_or(0, |row| lines[row].depth).min(most);
        let side = ((pointer.x - from) / STEP).round() as isize;
        let wish = depth.saturating_add_signed(side);
        for depth in (least..=wish.clamp(least, most)).rev() {
            let around = above.iter().rev().map(|row| lines[*row]);
            let around = around.filter(|line| line.depth + 1 == depth);
            let parent = around.map(|line| line.node).next();
            let parent = match parent {
                Some(Node::Group(id)) => Some(id),
                _ => None,
            };
            if !self.list.fits(node, parent) {
                continue;
            }
            if above.len() == own.start && parent == self.list.parent(node) {
                break;
            }
            let row = below.unwrap_or(lines.len());
            return Goal::Gap { row, depth, parent };
        }
        Goal::Stay
    }
}

/// Takes the clicks beside the contents of a row. Call before adding them.
pub(super) fn background(ui: &Ui, node: Node, height: f32) -> egui::Response {
    let size = vec2(ui.available_width(), height);
    let row = Rect::from_min_size(ui.cursor().min, size);
    // No stop for the keyboard.
    ui.interact(row, Id::new(("quick row", node)), Sense::CLICK)
}

/// Shows or hides what is in a group. Returns whether it was used.
fn chevron(ui: &mut Ui, collapsed: bool, name: &str) -> bool {
    let button = egui::Button::new("")
        .corner_radius(theme::RADIUS - 2)
        .min_size(vec2(32., 0.));
    let button = ui.add(button);
    let mut icon = button.clone();
    icon.rect = Rect::from_center_size(button.rect.center(), egui::Vec2::splat(13.));
    egui::collapsing_header::paint_default_icon(ui, f32::from(!collapsed), &icon);
    let clicked = button.clicked();
    let title = if collapsed { "Expand" } else { "Collapse" };
    button.widget_info(|| {
        let title = format!("{title} {name}");
        egui::WidgetInfo::selected(egui::WidgetType::CollapsingHeader, true, !collapsed, title)
    });
    button.on_hover_text(if collapsed {
        "Show what is inside"
    } else {
        "Hide what is inside. Locks and hotkeys keep working."
    });
    clicked
}
