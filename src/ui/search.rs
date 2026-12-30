//! Search by Value for Unity, Unreal and Ren'Py games. Their bridges keep the
//! candidates of a scan, so every next one only reads those again: see `crate::scan`.
use super::{
    quick, theme,
    widgets::{self, chip},
};
use crate::{
    bridges::Session,
    detector::EngineKind,
    scan::{GROUPS, Goal, Mode, Report, Request, Scope, Step},
    state::{MATCH, UnityState},
};
use eframe::egui::{self, RichText, Ui};
use std::time::{Duration, SystemTime};

/// How many values a first scan may record.
const LIMITS: [usize; 5] = [20_000, 50_000, 100_000, 200_000, 500_000];

pub(super) struct Panel {
    /// What was entered, for the next request.
    pub request: Request,
    /// The comparisons of the first scan and of those after it.
    first: Mode,
    next: Mode,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            request: Request {
                limit: 200_000,
                ..Default::default()
            },
            first: Mode::Exact,
            next: Mode::Exact,
        }
    }
}

fn title(mode: Mode, started: bool) -> &'static str {
    match mode {
        Mode::Exact => "Exact Value",
        Mode::Greater => "Greater Than",
        Mode::Less => "Less Than",
        Mode::Unknown if started => "Any Value (Names Only)",
        Mode::Unknown => "Unknown Initial Value",
        Mode::Changed => "Changed",
        Mode::Unchanged => "Unchanged",
        Mode::Increased => "Increased",
        Mode::Decreased => "Decreased",
        Mode::IncreasedBy => "Increased By",
        Mode::DecreasedBy => "Decreased By",
    }
}

fn plural(count: usize, what: &str) -> String {
    let end = if count == 1 { "" } else { "s" };
    format!("{count} {what}{end}")
}

/// What has been found so far.
fn summary(report: &Report, values: usize, shown: usize) -> String {
    if report.generation == 0 {
        return "No scan yet".into();
    }
    let mut text = format!("Scan {} · ", report.generation);
    text += &match (values, report.scope) {
        (0, _) => "No results".into(),
        (_, Scope::Field) => {
            let objects = plural(report.objects, "object");
            format!("{} in {objects}", plural(values, "result"))
        }
        (_, Scope::Object) => {
            let objects = plural(report.objects, "object");
            format!("{objects} with {}", plural(values, "value"))
        }
    };
    if shown > 0 && shown < values && report.scope == Scope::Field {
        text += &format!(" · first {shown} shown");
    }
    if report.lost > 0 {
        text += &format!(" · {} no longer exist", report.lost);
    }
    if report.replaced > 0 {
        text += &format!(" · {} in new objects", report.replaced);
    }
    text
}

/// What the names of a result are called: its object, class and field.
fn names(engine: EngineKind) -> [&'static str; 3] {
    match engine {
        EngineKind::Unreal => ["Object", "Class", "Property"],
        EngineKind::RenPy => ["Inside of", "Class", "Name"],
        _ => ["Object", "Class", "Field"],
    }
}

/// The list of comparisons.
pub(super) fn comparison(ui: &mut Ui, mode: &mut Mode, modes: &[Mode], started: bool) {
    room(ui, 170.);
    egui::ComboBox::from_id_salt("scan mode")
        .selected_text(title(*mode, started))
        .width(170.)
        .height(400.)
        .show_ui(ui, |ui| {
            for value in modes {
                ui.selectable_value(mode, *value, title(*value, started));
            }
        });
}

/// The value to compare with, and whether Enter was pressed in it.
pub(super) fn wanted(ui: &mut Ui, value: &mut String) -> bool {
    let field = ui.add(
        widgets::field(value)
            .hint_text("100, 25.5, true or a name")
            .char_limit(256)
            .desired_width(150.),
    );
    field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
}

/// Drop-down lists do not move to the next line by themselves.
fn room(ui: &mut Ui, width: f32) {
    if ui.available_size_before_wrap().x < width + 24. {
        ui.end_row();
    }
}

impl Panel {
    fn scope(&mut self, ui: &mut Ui, unreal: bool) {
        let scope = &mut self.request.scope;
        let fields = if unreal { "Properties" } else { "Fields" };
        let name = |scope| {
            if scope == Scope::Field {
                fields
            } else {
                "Objects"
            }
        };
        room(ui, 96.);
        egui::ComboBox::from_id_salt("scan scope")
            .selected_text(name(*scope))
            .width(96.)
            .show_ui(ui, |ui| {
                for (value, hint) in [
                    (Scope::Field, "Every value is a result of its own"),
                    (
                        Scope::Object,
                        "An object stays with all its values as long as one of them matches, so each scan can ask for another one",
                    ),
                ] {
                    ui.selectable_value(scope, value, name(value))
                        .on_hover_text(hint);
                }
            })
            .response
            .on_hover_text("What a scan narrows down");
    }

    fn choices(&mut self, ui: &mut Ui, engine: EngineKind, started: bool) {
        // Python has one type for all whole numbers, and one for decimal ones.
        let kinds = match engine {
            EngineKind::Unreal => &GROUPS[..],
            EngineKind::RenPy => &GROUPS[..7],
            _ => &GROUPS[..GROUPS.len() - 1],
        };
        if engine != EngineKind::RenPy {
            self.scope(ui, engine == EngineKind::Unreal);
        }
        let kind = &mut self.request.kind;
        let known = GROUPS.iter().find(|(name, _)| name == kind);
        room(ui, 130.);
        egui::ComboBox::from_id_salt("scan type")
            .selected_text(known.map_or("All types", |(_, title)| title))
            .width(130.)
            .show_ui(ui, |ui| {
                for (value, title) in kinds {
                    ui.selectable_value(kind, (*value).into(), *title);
                }
            })
            .response
            .on_hover_text(
                "The type of the value. Texts are only searched if you choose them or enter one.",
            );
        let (mode, modes) = if started {
            (&mut self.next, &Mode::ALL[..])
        } else {
            (&mut self.first, &Mode::FIRST[..])
        };
        comparison(ui, mode, modes, started);
    }

    /// The controls. `before` is drawn in front of them.
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        engine: EngineKind,
        session: &Session,
        data: &UnityState,
        before: impl FnOnce(&mut Ui),
    ) -> Result<(), String> {
        let Some(report) = &data.scan else {
            ui.horizontal_wrapped(before);
            widgets::banner(
                ui,
                "This game has the bridge of an older UniversalCheats, which cannot search like this. Patch the game again to update it.",
            );
            return Ok(());
        };
        let started = report.generation > 0;
        if !data.widget_filter {
            self.request.skip_widgets = false;
        }
        let mut send = None;
        ui.weak(if started {
            "Change the value in the game, then press Next Scan. Only the results so far are read again. New Scan starts over."
        } else {
            "Enter a value shown in the game, or choose Unknown Initial Value. Names below limit the search to certain objects."
        });
        ui.horizontal_wrapped(|ui| {
            before(ui);
            self.choices(ui, engine, started);
            let mode = if started { self.next } else { self.first };
            let enter = mode.takes_value() && wanted(ui, &mut self.request.value);
            let step = if started { Step::Next } else { Step::First };
            let request = Request {
                step,
                mode,
                limit: if engine == EngineKind::Unreal {
                    0
                } else {
                    self.request.limit
                },
                ..self.request.clone()
            };
            let goal = Goal::new(&request).err();
            let mut button = |ui: &mut Ui, wanted, title: &str, wrong: &str| {
                let ready = step == wanted && !data.searching && goal.is_none();
                let ready = ready && (!started || data.matches > 0);
                let button = if step == wanted {
                    widgets::primary(title)
                } else {
                    egui::Button::new(title)
                };
                let why = match &goal {
                    _ if step != wanted => wrong,
                    Some(problem) => problem,
                    None if data.searching => "A scan is running.",
                    None if data.can_back => "Nothing is left. Press Back to retry.",
                    None => "Nothing is left. Press New Scan.",
                };
                let button = ui.add_enabled(ready, button).on_disabled_hover_text(why);
                if button.clicked() || enter && ready {
                    send = Some(request.clone());
                }
            };
            button(
                ui,
                Step::First,
                "First Scan",
                "Press New Scan to search the whole game again.",
            );
            button(ui, Step::Next, "Next Scan", "Start with First Scan.");
            if super::scan::back(ui, data.can_back && !data.searching) {
                send = Some(Request {
                    step: Step::Back,
                    ..Default::default()
                });
            }
            let new = ui.add_enabled(started || data.searching, egui::Button::new("New Scan"));
            if new.on_hover_text("Forget all results").clicked() {
                send = Some(Request {
                    step: Step::New,
                    ..Default::default()
                });
            }
        });
        ui.horizontal_wrapped(|ui| {
            let (object, class, field) = match engine {
                EngineKind::Unreal => ("Object or component", "Class, such as BP_Hero", "Property"),
                EngineKind::RenPy => ("Path, such as hero.stats", "Class or dict", "Name or key"),
                _ => ("GameObject", "Class or component", "Field"),
            };
            let Request {
                object: a,
                class: b,
                field: c,
                ..
            } = &mut self.request;
            for (text, hint) in [(a, object), (b, class), (c, field)] {
                ui.add(
                    widgets::field(text)
                        .hint_text(hint)
                        .char_limit(128)
                        .desired_width(160.),
                )
                .on_hover_text(format!(
                    "{hint}: part of its name. Every scan only keeps results which contain it."
                ));
            }
            room(ui, 70.);
            let options = egui::containers::menu::MenuButton::from_button(chip("Options"));
            options.ui(ui, |ui| self.options(ui, engine));
            if data.widget_filter {
                ui.checkbox(&mut self.request.skip_widgets, "Exclude widgets")
                    .on_hover_text("Skip menu and HUD objects on the next scan. Start a new scan to search excluded objects again.");
            }
        });
        if data.widget_filter && data.rows.iter().any(|row| row.group == MATCH && row.widget) {
            ui.weak(
                "Widget values may reset when a menu reopens. Try Exclude widgets and scan again.",
            );
        }
        ui.horizontal_wrapped(|ui| {
            if data.searching {
                let part = report.done as f32 / report.total.max(1) as f32;
                ui.add(
                    egui::ProgressBar::new(part.clamp(0., 1.))
                        .desired_width(150.)
                        .text(format!("Scanning {:.0} %", part.clamp(0., 1.) * 100.)),
                );
                let stop = ui.add(chip("Stop"));
                if stop
                    .on_hover_text("End this scan. The results before it stay.")
                    .clicked()
                {
                    send = Some(Request {
                        step: Step::Stop,
                        ..Default::default()
                    });
                }
            }
            let shown = data.rows.iter().filter(|row| row.group == MATCH).count();
            let line = ui.label(summary(report, data.matches, shown));
            if started {
                let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
                let age = now
                    .unwrap_or_default()
                    .saturating_sub(Duration::from_secs(report.time));
                line.on_hover_text(format!(
                    "{} · session {} · {} · {} s ago",
                    report.engine,
                    report.run,
                    title(report.mode, report.generation > 1),
                    age.as_secs()
                ));
            }
        });
        if report.cut {
            widgets::banner(
                ui,
                "The scan stopped at its limit, so the right value may be missing. Enter names, choose a type or raise the limit under Options.",
            );
        }
        match send {
            Some(request) => session.scan(&request),
            None => Ok(()),
        }
    }

    fn options(&mut self, ui: &mut Ui, engine: EngineKind) {
        ui.label("Tolerance of decimal numbers");
        ui.add(
            widgets::field(&mut self.request.tolerance)
                .hint_text("As displayed")
                .char_limit(16)
                .desired_width(140.),
        );
        ui.weak(
            "Empty: 100 finds 99.6, and any change counts.\n0.5: numbers may differ by up to 0.5.",
        );
        ui.separator();
        if engine == EngineKind::Unreal {
            ui.weak("All matches are kept. Only the first 2,000 are shown.\nBroad scans can use a lot of memory.");
            return;
        }
        ui.label("Values that a first scan records");
        ui.horizontal(|ui| {
            for limit in LIMITS {
                let title = format!("{} k", limit / 1000);
                ui.selectable_value(&mut self.request.limit, limit, title);
            }
        });
        ui.weak("More need more memory and time in the game.");
    }
}

/// How wide the columns of the results are, if there is room for them.
pub(super) struct Columns {
    widths: [f32; 5],
    editor: f32,
}

/// The two buttons in front of a row.
const BUTTONS: f32 = 82.;

impl Columns {
    pub(super) fn of(ui: &Ui) -> Option<Self> {
        let width = ui.available_width() - 16.;
        let editor = quick::editor_width(width - 500.);
        let gaps = 6. * ui.spacing().item_spacing.x;
        let rest = width - BUTTONS - editor - gaps;
        (width >= 860.).then(|| Self {
            widths: [0.22, 0.22, 0.29, 0.11, 0.16].map(|part| (part * rest).floor()),
            editor,
        })
    }

    pub(super) fn header(&self, ui: &mut Ui, engine: EngineKind) {
        let [object, class, field] = names(engine);
        ui.horizontal(|ui| {
            ui.set_height(20.);
            ui.add_space(BUTTONS);
            for (title, width) in [object, class, field, "Type", "Previous"]
                .into_iter()
                .zip(self.widths)
            {
                cell(ui, width, |ui| {
                    ui.label(RichText::new(title).color(theme::CYAN));
                });
            }
            ui.label(RichText::new("Current").color(theme::CYAN));
        });
    }

    /// Object, class, name, type and previous value between two parts of a row.
    pub(super) fn row(
        &self,
        ui: &mut Ui,
        texts: [&str; 5],
        buttons: impl FnOnce(&mut Ui),
        editor: impl FnOnce(&mut Ui),
    ) {
        ui.horizontal(|ui| {
            ui.set_height(32.);
            cell(ui, BUTTONS - ui.spacing().item_spacing.x, buttons);
            for (i, (text, width)) in texts.into_iter().zip(self.widths).enumerate() {
                cell(ui, width, |ui| {
                    if i < 3 {
                        quick::name_label(ui, width, text);
                    } else {
                        ui.add(egui::Label::new(RichText::new(text).weak()).truncate())
                            .on_hover_text(text);
                    }
                });
            }
            cell(ui, self.editor, editor);
        });
    }
}

fn cell(ui: &mut Ui, width: f32, add: impl FnOnce(&mut Ui)) {
    let size = egui::vec2(width, ui.available_height());
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    ui.allocate_ui_with_layout(size, layout, |ui| {
        ui.set_width(width);
        add(ui);
    });
}

#[test]
fn results_are_summed_up() {
    let mut report = Report::default();
    assert_eq!(summary(&report, 0, 0), "No scan yet");
    report.generation = 2;
    assert_eq!(summary(&report, 0, 0), "Scan 2 · No results");
    report.objects = 1;
    assert_eq!(summary(&report, 1, 1), "Scan 2 · 1 result in 1 object");
    (report.objects, report.lost) = (3, 4);
    assert_eq!(
        summary(&report, 900, 500),
        "Scan 2 · 900 results in 3 objects · first 500 shown · 4 no longer exist"
    );
    (report.scope, report.lost) = (Scope::Object, 0);
    assert_eq!(
        summary(&report, 900, 3),
        "Scan 2 · 3 objects with 900 values"
    );
}

/// Draws the controls, after clicking a text and typing into what it is.
#[cfg(all(test, not(target_os = "android")))]
fn frame(
    ctx: &egui::Context,
    panel: &mut Panel,
    session: &Session,
    data: &UnityState,
    click: &str,
    typed: &str,
) -> Vec<String> {
    let mut texts: Vec<(String, egui::Rect)> = Vec::new();
    // Where it is, pressed, released, typed, and the result.
    for step in 0..6 {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200., 800.),
            )),
            ..Default::default()
        };
        if !click.is_empty() && (step == 1 || step == 2) {
            let place = texts.iter().rfind(|(text, _)| text == click);
            let pos = place.unwrap_or_else(|| panic!("no {click} in {texts:?}"));
            let pos = pos.1.center();
            input.events = vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: step == 1,
                    modifiers: Default::default(),
                },
            ];
        }
        if step == 3 && !typed.is_empty() {
            input.events = vec![egui::Event::Text(typed.into())];
        }
        let output = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let engine = EngineKind::Unity(crate::detector::UnityBackend::Mono);
                panel.show(ui, engine, session, data, |_| ()).unwrap();
            });
        });
        // Pressed on the text of the frame before.
        if step == 1 {
            continue;
        }
        let shapes = output.shapes.into_iter();
        texts = shapes
            .filter_map(|s| match s.shape {
                egui::Shape::Text(text) => {
                    let rect = text.galley.rect.translate(text.pos.to_vec2());
                    Some((text.galley.text().to_owned(), rect))
                }
                _ => None,
            })
            .collect();
    }
    texts.into_iter().map(|(text, _)| text).collect()
}

/// First Scan, Next Scan again and again, and New Scan.
#[cfg(not(target_os = "android"))]
#[test]
fn scans_follow_each_other() {
    let ctx = egui::Context::default();
    let mut panel = Panel::default();
    let (session, mut sent) = Session::listening();
    let mut data = UnityState::default();
    let mut act = |data: &UnityState, click: &str, typed: &str| {
        let texts = frame(&ctx, &mut panel, &session, data, click, typed);
        let command = sent.try_recv().ok();
        assert!(sent.try_recv().is_err(), "one command at a time");
        let value = |json: String| serde_json::from_str::<serde_json::Value>(&json).unwrap();
        (texts, command.map(value))
    };
    let has = |texts: &[String], text: &str| texts.iter().any(|t| t.contains(text));

    // A bridge from before this search.
    let (texts, _) = act(&data, "", "");
    assert!(has(&texts, "Patch the game again") && !has(&texts, "First Scan"));

    data.scan = Some(Report::default());
    let (texts, _) = act(&data, "", "");
    assert!(has(&texts, "No scan yet"));
    // There is nothing to go on with, and nothing was entered.
    for button in ["Next Scan", "New Scan", "First Scan"] {
        assert_eq!(act(&data, button, "").1, None, "{button}");
    }
    act(&data, "100, 25.5, true or a name", "100");
    act(&data, "Class or component", "Hero");
    assert_eq!(act(&data, "Next Scan", "").1, None);
    let first = act(&data, "First Scan", "").1.unwrap();
    let wanted = serde_json::json!({
        "cmd": "scan", "step": "first", "scope": "field", "mode": "exact", "value": "100",
        "tolerance": "", "kind": "", "object": "", "class": "Hero", "field": "", "limit": 200_000,
    });
    assert_eq!(first, wanted);

    // While it runs, it can only be stopped or thrown away.
    data.searching = true;
    let (texts, _) = act(&data, "", "");
    assert!(has(&texts, "Scanning"));
    assert_eq!(act(&data, "First Scan", "").1, None);
    assert_eq!(act(&data, "Stop", "").1.unwrap()["step"], "stop");

    // Now only the results are read again, as often as needed.
    data.searching = false;
    data.matches = 2;
    for generation in 1..4 {
        data.scan = Some(Report {
            generation,
            objects: 2,
            ..Default::default()
        });
        let (texts, _) = act(&data, "", "");
        assert!(has(&texts, "2 results in 2 objects"), "{texts:?}");
        assert_eq!(act(&data, "First Scan", "").1, None);
        let next = act(&data, "Next Scan", "").1.unwrap();
        assert_eq!(
            (&next["step"], &next["mode"]),
            (&"next".into(), &"exact".into())
        );
        assert_eq!(next["value"], "100");
    }
    // A comparison with the last scan has no value to enter.
    act(&data, "Exact Value", "");
    let (texts, _) = act(&data, "Decreased", "");
    assert!(!has(&texts, "100"));
    let next = act(&data, "Next Scan", "").1.unwrap();
    assert_eq!(next["mode"], "decreased");
    act(&data, "Fields", "");
    act(&data, "Objects", "");
    act(&data, "All types", "");
    act(&data, "Whole numbers", "");
    let next = act(&data, "Next Scan", "").1.unwrap();
    assert_eq!(
        (&next["scope"], &next["kind"]),
        (&"object".into(), &"Whole".into())
    );

    // Nothing is left.
    data.matches = 0;
    assert_eq!(act(&data, "Back", "").1, None);
    data.can_back = true;
    data.searching = true;
    assert_eq!(act(&data, "Back", "").1, None);
    data.searching = false;
    assert_eq!(act(&data, "Back", "").1.unwrap()["step"], "back");
    assert_eq!(act(&data, "Next Scan", "").1, None);
    assert_eq!(act(&data, "New Scan", "").1.unwrap()["step"], "new");
    // The names stay for the next search.
    data.scan = Some(Report::default());
    let first = act(&data, "First Scan", "").1.unwrap();
    assert_eq!(
        (&first["value"], &first["class"]),
        (&"100".into(), &"Hero".into())
    );
}
