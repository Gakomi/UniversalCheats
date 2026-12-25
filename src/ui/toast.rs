//! Short messages after a shortcut, also above the game while the trainer is
//! hidden. The pinned values can stay there as well.
use super::theme;
use eframe::egui::{self, Color32, RichText, Ui};
use std::time::{Duration, Instant};

const SHOWN: Duration = Duration::from_millis(2500);
/// For a message that had to wait for a window.
const LATE: Duration = Duration::from_secs(10);

#[derive(Default)]
pub(super) struct Toast {
    text: String,
    said: Option<Instant>,
    shown: Option<Instant>,
}

impl Toast {
    pub(super) fn say(&mut self, lines: Vec<String>) {
        if lines.is_empty() {
            return;
        }
        const MOST: usize = 6;
        let more = lines.len().saturating_sub(MOST);
        self.text = lines[..lines.len() - more].join("\n");
        if more > 0 {
            self.text += &format!("\nand {more} more");
        }
        self.said = Some(Instant::now());
        self.shown = None;
    }

    /// The message, until its time is over.
    pub(super) fn current(&mut self, ctx: &egui::Context) -> Option<&str> {
        let said = self.said?;
        if self.shown.is_some_and(|at| at.elapsed() >= SHOWN)
            || self.shown.is_none() && said.elapsed() >= LATE
        {
            self.said = None;
            return None;
        }
        let since = self.shown.get_or_insert_with(Instant::now).elapsed();
        ctx.request_repaint_after(SHOWN.saturating_sub(since));
        Some(&self.text)
    }

    /// Shows the message in the window of the trainer.
    pub(super) fn show(&mut self, ctx: &egui::Context) {
        let Some(text) = self.current(ctx) else {
            return;
        };
        egui::Area::new("toast".into())
            .anchor(egui::Align2::CENTER_BOTTOM, [0., -28.])
            .order(egui::Order::Tooltip)
            .interactable(false)
            .show(ctx, |ui| card(ui, text));
    }
}

/// A pinned value for the player to see: its name, the value and whether it is
/// locked.
pub(super) type Pinned = (String, String, bool);

/// What the player sees above the game while the trainer is hidden.
pub(super) struct Passive<'a> {
    pub pinned: &'a [Pinned],
    pub message: Option<&'a str>,
}

impl Passive<'_> {
    /// The width of the values and the height of a line.
    fn table(&self, ctx: &egui::Context) -> (f32, f32) {
        let (mut names, mut values, mut line) = (0_f32, 0_f32, 0_f32);
        for (name, value, _) in self.pinned {
            let (name, value) = (measure(ctx, name), measure(ctx, value));
            names = names.max(name.x);
            values = values.max(value.x);
            line = line.max(name.y).max(value.y);
        }
        // Steps, or the window would change with every digit.
        (((names + GAP + values) / 40.).ceil() * 40., line)
    }

    /// How much space it needs, if there is anything to show.
    pub(super) fn size(&self, ctx: &egui::Context) -> Option<egui::Vec2> {
        let border = 2. * egui::vec2(MARGIN.0 + 1., MARGIN.1 + 1.);
        let mut size = egui::Vec2::ZERO;
        if !self.pinned.is_empty() {
            let (width, line) = self.table(ctx);
            size = egui::vec2(width, line * self.pinned.len() as f32) + border;
        }
        if let Some(message) = self.message {
            let text = measure(ctx, message) + border;
            let gap = if size.y > 0. { GAP } else { 0. };
            size = egui::vec2(size.x.max(text.x), size.y + gap + text.y);
        }
        (size.y > 0.).then_some(size)
    }

    /// In a small window of its own that takes neither the focus nor clicks.
    #[cfg(not(target_os = "linux"))]
    pub(super) fn window(&self, ctx: &egui::Context) {
        let Some(size) = self.size(ctx) else { return };
        // On the screen of the trainer, which is usually the one of the game.
        let own = ctx.input(|i| i.viewport().outer_rect);
        let corner = own.map_or(egui::Pos2::ZERO, |own| {
            own.right_top() + egui::vec2(-size.x - 28., 28.)
        });
        let window = egui::ViewportBuilder::default()
            .with_title("UniversalCheats message")
            .with_position(corner.max(egui::Pos2::ZERO))
            .with_inner_size(size)
            .with_window_level(egui::WindowLevel::AlwaysOnTop)
            .with_decorations(false)
            .with_resizable(false)
            .with_transparent(true)
            .with_taskbar(false)
            .with_active(false)
            .with_mouse_passthrough(true);
        let id = egui::ViewportId::from_hash_of("toast");
        ctx.show_viewport_immediate(id, window, |ctx, _| self.show(ctx));
    }

    pub(super) fn show(&self, ctx: &egui::Context) {
        let right = egui::Layout::top_down(egui::Align::Max);
        egui::CentralPanel::default()
            .frame(egui::Frame::new())
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 0.;
                ui.with_layout(right, |ui| {
                    if !self.pinned.is_empty() {
                        let (width, line) = self.table(ctx);
                        frame(ui, |ui| self.values(ui, width, line));
                        ui.add_space(GAP);
                    }
                    if let Some(message) = self.message {
                        card(ui, message);
                    }
                });
            });
    }

    fn values(&self, ui: &mut Ui, width: f32, line: f32) {
        for (name, value, locked) in self.pinned {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(width, line), egui::Sense::hover());
            let color = if *locked { theme::AMBER } else { theme::BRIGHT };
            let painter = ui.painter();
            let left = egui::Align2::LEFT_TOP;
            painter.text(rect.left_top(), left, name, font(), theme::BRIGHT);
            let right = egui::Align2::RIGHT_TOP;
            painter.text(rect.right_top(), right, value, font(), color);
        }
    }
}

fn font() -> egui::FontId {
    egui::FontId::new(SIZE, crate::fonts::details(true))
}

fn measure(ctx: &egui::Context, text: &str) -> egui::Vec2 {
    ctx.fonts(|f| f.layout_no_wrap(text.to_owned(), font(), Color32::WHITE))
        .size()
}

const SIZE: f32 = 15.;
const MARGIN: (f32, f32) = (14., 8.);
/// Between names and values, and between the values and a message.
const GAP: f32 = 18.;

fn card(ui: &mut Ui, text: &str) {
    frame(ui, |ui| {
        let text = RichText::new(text).font(font()).color(theme::BRIGHT);
        ui.add(egui::Label::new(text).extend());
    });
}

fn frame(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(theme::tint(theme::CARD, 235))
        .stroke(egui::Stroke::new(1_f32, theme::tint(theme::CYAN, 150)))
        .corner_radius(theme::RADIUS)
        .inner_margin(egui::Margin::symmetric(MARGIN.0 as i8, MARGIN.1 as i8))
        .show(ui, content);
}
