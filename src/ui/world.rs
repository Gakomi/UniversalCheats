//! The "World" tab of Unreal games on Android: levels, actors, components, and
//! the values and functions of one object.
use super::{
    quick::command,
    theme,
    widgets::{self, banner, chip},
};
use crate::{
    bridges::Edit,
    state::{Access, Method, Opened, Part, World},
};
use eframe::egui::{self, RichText, Ui};

#[derive(Default)]
pub(super) struct Page {
    /// What the list of actors is narrowed to.
    filter: String,
    functions: bool,
    query: String,
    /// The chosen function, and a text for each of its inputs.
    chosen: Option<(String, Vec<String>)>,
    /// The object that all of this belongs to.
    object: i64,
}

fn open(number: i64) -> Edit {
    command("open", &number.to_string(), "", String::new())
}

/// Values that a call can take. The others stay as the game would create them.
fn enterable(kind: &str) -> bool {
    !matches!(kind, "List" | "String" | "Text" | "Reference")
}

fn signature(method: &Method) -> String {
    let list = |values: &[(String, String)]| {
        let all: Vec<_> = values
            .iter()
            .map(|(name, kind)| format!("{name}: {kind}"))
            .collect();
        all.join(", ")
    };
    let mut text = format!("({})", list(&method.inputs));
    if !method.outputs.is_empty() {
        text += &format!(" → {}", list(&method.outputs));
    }
    text
}

fn access(ui: &mut Ui, access: Access) {
    let (text, color, hint) = match access {
        Access::Memory => (
            "Memory access",
            theme::AMBER,
            "Changes are written straight into the memory of the game. Functions cannot be called.",
        ),
        Access::Learning => (
            "Looking for the game's frame…",
            theme::CYAN,
            "The bridge watches the engine object to find the place between two frames. This takes a few seconds while the game is visible.",
        ),
        Access::Frames => (
            "On the game thread",
            theme::EMERALD,
            "Changes are made between two frames. The functions of this version of Unreal could not be recognized.",
        ),
        Access::Calls => (
            "On the game thread · Functions",
            theme::EMERALD,
            "Changes are made between two frames, and functions can be called.",
        ),
    };
    widgets::pill(ui, text, color).on_hover_text(hint);
}

/// One line that opens an object.
fn row(ui: &mut Ui, part: &Part, index: usize) -> bool {
    theme::row(ui, index, false, 28.);
    let mut clicked = false;
    ui.horizontal(|ui| {
        ui.set_height(24.);
        clicked = ui.add(chip("Open")).clicked();
        let level = match &*part.level {
            "" => String::new(),
            level => format!(" · {level}"),
        };
        ui.add(egui::Label::new(RichText::new(&part.name).strong()).truncate())
            .on_hover_text(&part.name);
        ui.add(egui::Label::new(RichText::new(format!("{}{level}", part.class)).weak()).truncate());
    });
    clicked
}

impl Page {
    /// Draws everything above the values of an object. Returns whether these
    /// should follow. `send` gets what the user asks for.
    pub(super) fn show(&mut self, ui: &mut Ui, world: &World, send: &mut dyn FnMut(Edit)) -> bool {
        ui.horizontal_wrapped(|ui| {
            access(ui, world.access);
            let name = if world.name.is_empty() {
                "No world"
            } else {
                &world.name
            };
            ui.strong(name);
            let levels = match world.levels.len() {
                1 => "1 level".to_owned(),
                count => format!("{count} levels"),
            };
            ui.weak(format!(
                "{levels} · {} actors · {} objects",
                world.actors, world.objects
            ))
            .on_hover_text(world.levels.join("\n"));
        });
        match &world.open {
            Some(object) => self.object(ui, object, world.access, send),
            None => {
                self.actors(ui, world, send);
                false
            }
        }
    }

    fn actors(&mut self, ui: &mut Ui, world: &World, send: &mut dyn FnMut(Edit)) {
        let hint = "Filter actors by name, class or level";
        if widgets::search(ui, &mut self.filter, hint, 330.).changed() {
            send(command("actors", self.filter.trim(), "", String::new()));
        }
        let shown = world.parts.len();
        ui.weak(if shown < world.matching {
            format!(
                "The first {shown} of {} actors. Filter to see others.",
                world.matching
            )
        } else {
            format!("{shown} actors")
        });
        widgets::list(ui, "actors").show_rows(ui, 28., shown, |ui, range| {
            for i in range {
                let part = &world.parts[i];
                if ui.push_id(part.number, |ui| row(ui, part, i)).inner {
                    send(open(part.number));
                }
            }
        });
    }

    fn object(
        &mut self,
        ui: &mut Ui,
        object: &Opened,
        access: Access,
        send: &mut dyn FnMut(Edit),
    ) -> bool {
        if self.object != object.part.number {
            self.object = object.part.number;
            self.chosen = None;
            self.query.clear();
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button("← All actors").clicked() {
                send(command("open", "", "", String::new()));
            }
            ui.label(RichText::new(&object.part.name).size(16.).strong());
            ui.weak(object.bases.join(" → "))
                .on_hover_text("Its class and what that is based on");
        });
        ui.horizontal_wrapped(|ui| {
            if let Some(outer) = &object.outer {
                let button = ui.add(chip(format!("Belongs to {}", outer.name)));
                if button.on_hover_text(&outer.class).clicked() {
                    send(open(outer.number));
                }
            }
            for part in &object.components {
                if ui
                    .add(chip(&part.name))
                    .on_hover_text(&part.class)
                    .clicked()
                {
                    send(open(part.number));
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            for (functions, title) in [
                (false, "Properties".to_owned()),
                (
                    true,
                    format!("Functions ({}) · experimental", object.functions.len()),
                ),
            ] {
                if widgets::tab(ui, self.functions == functions, title).clicked() {
                    self.functions = functions;
                }
            }
        });
        if self.functions {
            self.functions(ui, object, access, send);
        }
        !self.functions
    }

    fn functions(
        &mut self,
        ui: &mut Ui,
        object: &Opened,
        access: Access,
        send: &mut dyn FnMut(Edit),
    ) {
        if access != Access::Calls {
            banner(
                ui,
                "Functions can only be looked at with this connection. Calling them needs the bridge inside the game: a debuggable game or a patched copy, and a version of Unreal that could be recognized.",
            );
        } else {
            ui.weak(
                "A function that is called at the wrong moment can crash the game. Save first.",
            );
        }
        let chosen = self.chosen.as_mut().and_then(|(name, texts)| {
            let method = object
                .functions
                .iter()
                .find(|method| method.name == *name)?;
            Some((method, texts))
        });
        if let Some((method, texts)) = chosen {
            widgets::card(ui, true, |ui| {
                ui.strong(format!("{}::{}", method.class, method.name));
                texts.resize(method.inputs.len(), String::new());
                for ((name, kind), text) in method.inputs.iter().zip(texts.iter_mut()) {
                    ui.horizontal(|ui| {
                        ui.label(format!("{name} ({kind})"));
                        if kind == "Bool" {
                            let mut on = text == "true";
                            if ui.checkbox(&mut on, "").changed() {
                                *text = on.to_string();
                            }
                        } else if enterable(kind) {
                            ui.add(widgets::field(text).hint_text("Empty").desired_width(160.));
                        } else {
                            ui.weak("stays empty");
                        }
                    });
                }
                if !method.problem.is_empty() {
                    ui.weak(&method.problem);
                }
                let ready = access == Access::Calls && method.problem.is_empty();
                if ui.add_enabled(ready, widgets::primary("Call")).clicked() {
                    let texts = serde_json::to_string(texts).unwrap_or_default();
                    send(command("call", &method.name, "", texts));
                }
            });
        }
        widgets::search(
            ui,
            &mut self.query,
            "Filter functions by name or class",
            330.,
        );
        let needle = self.query.trim().to_lowercase();
        let found: Vec<&Method> = object
            .functions
            .iter()
            .filter(|method| {
                needle.is_empty()
                    || [&method.name, &method.class]
                        .iter()
                        .any(|t| t.to_lowercase().contains(&needle))
            })
            .collect();
        widgets::list(ui, "functions").show_rows(ui, 28., found.len(), |ui, range| {
            for i in range {
                let method = found[i];
                theme::row(ui, i, false, 28.);
                ui.push_id(&method.name, |ui| {
                    ui.horizontal(|ui| {
                        ui.set_height(24.);
                        if ui.add(chip("Choose")).clicked() {
                            self.chosen = Some((method.name.clone(), Vec::new()));
                        }
                        let name = RichText::new(&method.name);
                        let usable = method.problem.is_empty();
                        let name = if usable { name.strong() } else { name.weak() };
                        ui.add(egui::Label::new(name).truncate())
                            .on_hover_text(&method.class);
                        let text = RichText::new(signature(method)).weak();
                        let label = ui.add(egui::Label::new(text).truncate());
                        if !method.problem.is_empty() {
                            label.on_hover_text(&method.problem);
                        }
                    });
                });
            }
        });
    }
}
