//! The deep space look: colors, shapes and the backdrop of every window.
use crate::detector::EngineKind;
use eframe::egui::{self, Color32, CornerRadius, Stroke, Ui, epaint::Mesh};

const fn hex(rgb: u32) -> Color32 {
    Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

pub const SPACE: Color32 = hex(0x0D1017);
pub const CARD: Color32 = hex(0x151A26);
pub const BORDER: Color32 = hex(0x262F45);
/// Input fields, darker than what surrounds them.
const WELL: Color32 = hex(0x090C13);
const BUTTON: Color32 = hex(0x1D2435);
const HOVER: Color32 = hex(0x28324A);
pub const TEXT: Color32 = hex(0xD3DBEA);
pub const BRIGHT: Color32 = hex(0xF3F6FC);
pub const MUTED: Color32 = hex(0x93A0BA);

pub const CYAN: Color32 = hex(0x38BDF8);
pub const VIOLET: Color32 = hex(0x8B5CF6);
/// Connected, supported, done.
pub const EMERALD: Color32 = hex(0x34D399);
/// Locks and notices.
pub const AMBER: Color32 = hex(0xFBBF24);
/// Blocked or dangerous.
pub const ROSE: Color32 = hex(0xFB7185);

pub const RADIUS: u8 = 8;
/// The most opaque a tint over a card may be with text on top.
const TINT: u8 = 40;

/// A color laid thinly over whatever is behind it.
pub fn tint(color: Color32, alpha: u8) -> Color32 {
    let [r, g, b, _] = color.to_array();
    Color32::from_rgba_unmultiplied(r, g, b, alpha)
}

pub fn engine(engine: EngineKind) -> Color32 {
    match engine {
        EngineKind::RpgMaker(_) => hex(0xF9A03F),
        EngineKind::RenPy => hex(0xF472B6),
        EngineKind::Unity(_) => hex(0xCBD5E1),
        EngineKind::Unreal => hex(0x60A5FA),
        EngineKind::Godot { .. } => hex(0x2DD4BF),
        EngineKind::WolfRpg => hex(0xA3E635),
        EngineKind::GenericMemory => hex(0xC4A5FF),
        EngineKind::Unreal3 => hex(0x818CF8),
        EngineKind::Genome { .. } => hex(0xFCD34D),
        EngineKind::Sims4 => hex(0x4ADE80),
        EngineKind::Cocos => hex(0x7DD3FC),
        EngineKind::ChronoTrigger => hex(0x93C5FD),
    }
}

/// `alpha` is the opacity of the panels, which matters above a game.
pub fn install(ctx: &egui::Context, alpha: u8) {
    let mut visuals = egui::Visuals::dark();
    let radius = CornerRadius::same(RADIUS);
    visuals.panel_fill = tint(SPACE, alpha);
    visuals.window_fill = tint(CARD, alpha.saturating_add(15));
    visuals.window_stroke = Stroke::new(1_f32, BORDER);
    visuals.window_corner_radius = CornerRadius::same(RADIUS + 4);
    visuals.menu_corner_radius = radius;
    visuals.window_shadow.color = tint(hex(0x05070C), 160);
    visuals.popup_shadow.color = tint(hex(0x05070C), 160);
    visuals.extreme_bg_color = tint(WELL, alpha.saturating_add(30));
    visuals.faint_bg_color = tint(hex(0x8FA5D8), 14);
    visuals.code_bg_color = WELL;
    visuals.weak_text_color = Some(MUTED);
    visuals.hyperlink_color = CYAN;
    visuals.warn_fg_color = AMBER;
    visuals.error_fg_color = ROSE;
    visuals.selection.bg_fill = tint(CYAN, 70);
    visuals.selection.stroke = Stroke::new(1_f32, hex(0xE4F6FF));
    visuals.slider_trailing_fill = true;
    let widgets = &mut visuals.widgets;
    for (state, fill, stroke, text) in [
        (&mut widgets.noninteractive, CARD, BORDER, TEXT),
        (&mut widgets.inactive, BUTTON, hex(0x2C3650), TEXT),
        (&mut widgets.hovered, HOVER, tint(CYAN, 150), BRIGHT),
        (&mut widgets.active, hex(0x14475F), CYAN, BRIGHT),
        (&mut widgets.open, HOVER, tint(VIOLET, 170), BRIGHT),
    ] {
        state.weak_bg_fill = fill;
        state.bg_fill = fill;
        state.bg_stroke = Stroke::new(1_f32, stroke);
        state.fg_stroke = Stroke::new(1_f32, text);
        state.corner_radius = radius;
        state.expansion = 0.;
    }
    // Slider rails and check boxes need to stand out from a card.
    visuals.widgets.inactive.bg_fill = hex(0x2A344C);
    ctx.set_visuals(visuals);
}

/// A faint nebula behind the panels. Skipped above a game.
pub fn nebula(ui: &Ui) {
    let screen = ui.ctx().screen_rect();
    for (center, radius, color) in [
        (screen.right_top(), 0.62, VIOLET),
        (screen.left_bottom(), 0.5, CYAN),
    ] {
        const STEPS: u32 = 32;
        let radius = radius * screen.width();
        let mut mesh = Mesh::default();
        mesh.colored_vertex(center, tint(color, 26));
        for step in 0..=STEPS {
            let angle = step as f32 / STEPS as f32 * std::f32::consts::TAU;
            let edge = center + radius * egui::Vec2::angled(angle);
            mesh.colored_vertex(edge, Color32::TRANSPARENT);
            if step > 0 {
                mesh.add_triangle(0, step, step + 1);
            }
        }
        ui.painter().add(mesh);
    }
}

/// How a row in a list looks: every second one is lighter, and the one under
/// the pointer and locked ones stand out. Call before adding its contents.
pub fn row(ui: &Ui, index: usize, locked: bool, height: f32) {
    let size = egui::vec2(ui.available_width(), height);
    let rect = egui::Rect::from_min_size(ui.cursor().min, size).expand2(egui::vec2(3., 1.));
    let painter = ui.painter();
    let radius = f32::from(RADIUS - 2);
    if locked {
        painter.rect_filled(rect, radius, tint(AMBER, TINT));
        let bar = egui::Rect::from_min_size(rect.min, egui::vec2(3., rect.height()));
        painter.rect_filled(bar, 1.5, AMBER);
    } else if index % 2 == 1 {
        painter.rect_filled(rect, radius, ui.visuals().faint_bg_color);
    }
    if ui.rect_contains_pointer(rect) {
        painter.rect_filled(rect, radius, tint(CYAN, 14));
    }
}

#[test]
fn text_stays_readable() {
    fn luminance(color: Color32) -> f32 {
        let part = |v: u8| egui::ecolor::linear_f32_from_gamma_u8(v);
        0.2126 * part(color.r()) + 0.7152 * part(color.g()) + 0.0722 * part(color.b())
    }
    let contrast = |a: Color32, b: Color32| {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    };
    use crate::detector::{Engine, UnityBackend};
    let engines = [
        EngineKind::RpgMaker(Engine::MZ),
        EngineKind::RenPy,
        EngineKind::Unity(UnityBackend::Mono),
        EngineKind::Unreal,
        EngineKind::Godot {
            major: 4,
            csharp: false,
        },
        EngineKind::WolfRpg,
        EngineKind::GenericMemory,
        EngineKind::Unreal3,
        EngineKind::Genome { bridge: true },
        EngineKind::Sims4,
        EngineKind::Cocos,
        EngineKind::ChronoTrigger,
    ]
    .map(engine);
    for (i, color) in engines.iter().enumerate() {
        assert!(!engines[..i].contains(color));
    }
    for color in [TEXT, BRIGHT, MUTED, CYAN, EMERALD, AMBER, ROSE]
        .iter()
        .chain(&engines)
    {
        for back in [SPACE, CARD, BUTTON] {
            assert!(contrast(*color, back) > 4.5, "{color:?} on {back:?}");
        }
    }
}
