//! Short messages after a shortcut, also above the game while the trainer is
//! hidden.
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

    /// `hidden` is while the game is in front of the trainer.
    pub(super) fn show(&mut self, ctx: &egui::Context, hidden: bool) {
        let Some(said) = self.said else { return };
        if self.shown.is_some_and(|at| at.elapsed() >= SHOWN)
            || self.shown.is_none() && said.elapsed() >= LATE
        {
            self.said = None;
            return;
        }
        // Gamescope would show a second window instead of the game.
        if hidden && *crate::GAMESCOPE {
            return;
        }
        let since = self.shown.get_or_insert_with(Instant::now).elapsed();
        ctx.request_repaint_after(SHOWN.saturating_sub(since));
        if hidden {
            self.above_game(ctx);
            return;
        }
        egui::Area::new("toast".into())
            .anchor(egui::Align2::CENTER_BOTTOM, [0., -28.])
            .order(egui::Order::Tooltip)
            .interactable(false)
            .show(ctx, |ui| card(ui, &self.text));
    }

    /// A small window of its own that takes neither the focus nor clicks.
    fn above_game(&self, ctx: &egui::Context) {
        let font = egui::FontId::new(SIZE, crate::fonts::details(true));
        let text = ctx.fonts(|f| f.layout_no_wrap(self.text.clone(), font, Color32::WHITE));
        let size = text.size() + egui::vec2(2. * MARGIN.0 + 4., 2. * MARGIN.1 + 4.);
        // On the screen of the trainer, which is usually the one of the game.
        let own = ctx.input(|i| i.viewport().outer_rect);
        let corner = own.map_or(egui::Pos2::ZERO, |own| {
            egui::pos2(own.center().x - size.x / 2., own.top())
        });
        let window = egui::ViewportBuilder::default()
            .with_title("UniversalCheats message")
            .with_position(corner.max(egui::Pos2::ZERO) + egui::vec2(0., 28.))
            .with_inner_size(size)
            .with_window_type(egui::X11WindowType::Notification)
            .with_window_level(egui::WindowLevel::AlwaysOnTop)
            .with_decorations(false)
            .with_resizable(false)
            .with_transparent(true)
            .with_taskbar(false)
            .with_active(false)
            .with_mouse_passthrough(true);
        let id = egui::ViewportId::from_hash_of("toast");
        ctx.show_viewport_immediate(id, window, |ctx, _| {
            egui::CentralPanel::default()
                .frame(egui::Frame::new().inner_margin(1))
                .show(ctx, |ui| card(ui, &self.text));
        });
    }
}

const SIZE: f32 = 15.;
const MARGIN: (f32, f32) = (14., 8.);

fn card(ui: &mut Ui, text: &str) {
    egui::Frame::new()
        .fill(theme::tint(theme::CARD, 235))
        .stroke(egui::Stroke::new(1_f32, theme::tint(theme::CYAN, 150)))
        .corner_radius(theme::RADIUS)
        .inner_margin(egui::Margin::symmetric(MARGIN.0 as i8, MARGIN.1 as i8))
        .show(ui, |ui| {
            let text = RichText::new(text)
                .family(crate::fonts::details(true))
                .size(SIZE)
                .color(theme::BRIGHT);
            ui.add(egui::Label::new(text).extend());
        });
}
