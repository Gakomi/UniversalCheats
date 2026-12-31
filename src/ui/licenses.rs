//! The licenses of everything from other projects in the app.
use super::widgets;
use eframe::egui::{self, RichText, Ui};
use std::sync::Arc;

/// Written by files/licenses.py.
const TEXT: &str = include_str!("../../files/LICENSES.txt");

/// The text in lines of at most `most` characters.
fn wrapped(text: &str, most: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for line in text.lines() {
        let (mut own, mut length) = (String::new(), 0);
        for word in line.split_inclusive(' ') {
            let count = word.trim_end().chars().count();
            if length > 0 && length + count > most {
                lines.push(std::mem::take(&mut own));
                length = 0;
            }
            // An address can be longer than the line.
            for letter in word.chars() {
                if length == most {
                    lines.push(std::mem::take(&mut own));
                    length = 0;
                }
                own.push(letter);
                length += 1;
            }
        }
        lines.push(own);
    }
    lines
}

/// The button in the settings, and what it opens.
pub(super) fn show(ui: &mut Ui) {
    let id = egui::Id::new("licenses");
    let mut open = ui.data(|data| data.get_temp(id).unwrap_or(false));
    open |= ui
        .add(widgets::chip("Licenses"))
        .on_hover_text("The projects whose work is part of UniversalCheats")
        .clicked();
    if open {
        let window = egui::Modal::new(id.with("window")).show(ui.ctx(), |ui| {
            let size = ui.ctx().screen_rect().size();
            ui.set_width((size.x - 60.).clamp(200., 760.));
            let font = egui::FontId::monospace(12.);
            let (height, letter) =
                ui.fonts(|fonts| (fonts.row_height(&font), fonts.glyph_width(&font, 'M')));
            // Leaves room for the scroll bar.
            let most = ((ui.available_width() - 24.) / letter).max(20.) as usize;
            let known = ui.data(|data| data.get_temp::<(usize, Arc<Vec<String>>)>(id));
            let lines = match known {
                Some((own, lines)) if own == most => lines,
                _ => {
                    let lines = Arc::new(wrapped(TEXT, most));
                    ui.data_mut(|data| data.insert_temp(id, (most, lines.clone())));
                    lines
                }
            };
            egui::ScrollArea::vertical()
                .max_height((size.y - 130.).max(100.))
                .auto_shrink(false)
                .show_rows(ui, height, lines.len(), |ui, rows| {
                    for line in &lines[rows] {
                        let text = RichText::new(line).font(font.clone());
                        ui.add(egui::Label::new(text).extend());
                    }
                });
            ui.button("Close").clicked()
        });
        open = !window.inner && !window.should_close();
    }
    ui.data_mut(|data| data.insert_temp(id, open));
}

#[test]
fn long_lines_are_wrapped() {
    assert_eq!(wrapped("a bc def\n\n  x", 5), ["a bc ", "def", "", "  x"]);
    assert_eq!(wrapped("abcdefg h", 3), ["abc", "def", "g h"]);
    let lines = wrapped(TEXT, 40);
    assert!(lines.iter().all(|line| line.chars().count() <= 40));
}
