//! Building blocks shared by all tabs and windows.
use super::theme::{self, AMBER, BORDER, BRIGHT, CYAN, MUTED, RADIUS, ROSE, SPACE, tint};
use crate::{detector::EngineKind, fonts::details};
use eframe::egui::{
    self, Button, Color32, CornerRadius, Margin, Response, RichText, Sense, Stroke, TextureHandle,
    Ui, WidgetText,
};

/// The name of the program, as large as the header allows.
#[derive(Default)]
pub struct Logo(Option<TextureHandle>);

impl Logo {
    pub fn show(&mut self, ui: &mut Ui, height: f32) {
        let texture = self.0.get_or_insert_with(|| {
            let image = include_bytes!("../../assets/logo.png");
            let image = eframe::icon_data::from_png_bytes(image).expect("bundled logo");
            let size = [image.width as usize, image.height as usize];
            let options = egui::TextureOptions {
                // It is drawn at a fraction of its size.
                mipmap_mode: Some(egui::TextureFilter::Linear),
                ..egui::TextureOptions::LINEAR
            };
            let image = egui::ColorImage::from_rgba_unmultiplied(size, &image.rgba);
            ui.ctx().load_texture("logo", image, options)
        });
        let full = texture.size_vec2();
        let scale = (height / full.y).min(ui.available_width() / full.x);
        let image = egui::Image::new((texture.id(), full * scale));
        ui.add(image.alt_text("UniversalCheats"));
    }
}

/// A raised panel over the full width.
pub fn card<R>(ui: &mut Ui, compact: bool, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new()
        .fill(ui.visuals().window_fill)
        .stroke(Stroke::new(1_f32, BORDER))
        .corner_radius(RADIUS + 2)
        .inner_margin(if compact { 8 } else { 14 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// A message over the full width, in the color of its meaning.
pub fn notice(ui: &mut Ui, color: Color32, text: impl Into<WidgetText>) {
    egui::Frame::new()
        .fill(tint(color, 26))
        .stroke(Stroke::new(1_f32, tint(color, 110)))
        .corner_radius(RADIUS)
        .inner_margin(Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(egui::Label::new(text).wrap());
        });
}

pub fn banner(ui: &mut Ui, message: &str) {
    let text = RichText::new(message)
        .size(13.)
        .color(Color32::from_rgb(255, 236, 190));
    notice(ui, AMBER, text);
}

/// A small label with rounded ends.
pub fn pill(ui: &mut Ui, text: &str, color: Color32) -> Response {
    let text = RichText::new(text)
        .family(details(true))
        .size(12.5)
        .color(color);
    ui.add(
        Button::new(text)
            .fill(tint(color, 28))
            .stroke(Stroke::new(1_f32, tint(color, 120)))
            .corner_radius(CornerRadius::same(12))
            .min_size(egui::vec2(0., 22.))
            .small()
            .sense(Sense::hover()),
    )
}

pub fn engine_pill(ui: &mut Ui, engine: EngineKind) -> Response {
    pill(ui, engine.label(), theme::engine(engine))
}

/// The button for the next step.
pub fn primary(text: &str) -> Button<'_> {
    Button::new(RichText::new(text).color(SPACE).strong())
        .fill(CYAN)
        .stroke(Stroke::new(1_f32, Color32::from_rgb(140, 220, 255)))
}

/// A compact button inside a row.
pub fn chip(text: impl Into<RichText>) -> Button<'static> {
    Button::new(text.into().size(12.5)).corner_radius(RADIUS - 2)
}

/// A page of the tab bar, underlined when it is open.
pub fn tab(ui: &mut Ui, selected: bool, title: impl Into<RichText>) -> Response {
    let title = title.into();
    let title = if selected { title.strong() } else { title };
    let mut button = Button::selectable(selected, title);
    if selected {
        button = button.fill(tint(CYAN, 30)).stroke(Stroke::NONE);
    }
    let response = ui.add(button);
    if selected {
        let line = response.rect.shrink2(egui::vec2(8., 0.));
        ui.painter()
            .hline(line.x_range(), line.bottom() - 1., Stroke::new(2_f32, CYAN));
    }
    response
}

/// A symbol that stays pressed, in the color of its meaning.
pub fn toggle(ui: &mut Ui, on: bool, glyph: &str, color: Color32) -> Response {
    let text = RichText::new(glyph).color(if on { color } else { MUTED });
    let button = Button::new(text.size(15.))
        .corner_radius(RADIUS - 2)
        .min_size(egui::vec2(32., 0.))
        .selected(on);
    ui.add(if on {
        button
            .fill(tint(color, 56))
            .stroke(Stroke::new(1_f32, tint(color, 170)))
    } else {
        button
    })
}

/// A button that shows or hides something. Returns whether it was clicked.
pub fn switch(ui: &mut Ui, on: &mut bool, title: &str) -> bool {
    let button = Button::new(title).selected(*on);
    let clicked = ui.add(button).clicked();
    *on ^= clicked;
    clicked
}

/// A line of text to type, as tall as the buttons beside it.
pub fn field(text: &mut String) -> egui::TextEdit<'_> {
    egui::TextEdit::singleline(text)
        .margin(Margin::symmetric(8, 5))
        .min_size(egui::vec2(0., 28.))
        .vertical_align(egui::Align::Center)
}

/// A search or filter field with a button to empty it.
pub fn search(ui: &mut Ui, text: &mut String, hint: &str, width: f32) -> Response {
    let mut response = ui.add(field(text).hint_text(hint).desired_width(width));
    if !text.is_empty()
        && ui
            .add(chip("×"))
            .on_hover_text("Clear the filter")
            .clicked()
    {
        text.clear();
        response.mark_changed();
    }
    response
}

/// The values of a page, in the height that is left. On half a phone, or one
/// held sideways, there is none. The list is then nearly as high as the page,
/// which scrolls, and leaves a strip of it to pull everything else back.
pub fn list(ui: &Ui, id: impl std::hash::Hash) -> egui::ScrollArea {
    let list = egui::ScrollArea::vertical().id_salt(id).auto_shrink(false);
    if ui.available_height() >= 200. {
        return list;
    }
    let height = (ui.clip_rect().height() - 56.).max(120.);
    list.min_scrolled_height(height).max_height(height)
}

/// A button to click twice, as it cannot be undone.
pub fn danger(text: &str) -> Button<'_> {
    Button::new(RichText::new(text).color(BRIGHT))
        .fill(tint(ROSE, 60))
        .stroke(Stroke::new(1_f32, tint(ROSE, 170)))
}
