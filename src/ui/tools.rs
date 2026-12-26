//! The pointer scanner and the Lua scripts, both for games whose memory is
//! searched. They work on threads of their own, so the window never waits.
use super::{
    quick::{self, MEMORY_KINDS, Quick},
    theme, widgets,
};
use crate::{
    bridges::{
        Handle, Session,
        pointer::{self, Control, Outcome, PointerPath, SavedScan, Settings},
    },
    script::{self, AddressList, Console, ListReply, ListRequest, Place, Run, Script},
    state::{SharedState, UnityRow},
};
use eframe::egui::{self, RichText, Ui};
use std::{
    path::PathBuf,
    sync::{Arc, atomic::Ordering::Relaxed, mpsc},
    thread,
    time::{Duration, Instant},
};

const EXAMPLES: [(&str, &str); 2] = [
    (
        "Example: inspect the process",
        include_str!("../../assets/scripts/inspect.lua"),
    ),
    (
        "Example: find a pointer path",
        include_str!("../../assets/scripts/pointer_path.lua"),
    ),
];

/// What both tools need.
#[derive(Default)]
pub(super) struct Tools {
    pub pointers: Pointers,
    pub lua: Lua,
    handle: Option<Arc<Handle>>,
}

impl Tools {
    /// Follows the session and answers what a script asks of the window. Called
    /// every frame, whichever page is shown.
    pub(super) fn pump(
        &mut self,
        quick: &mut Quick,
        state: &SharedState,
        session: Option<&Session>,
    ) {
        let handle = state.lock().unwrap().memory.clone();
        let same = match (&self.handle, &handle) {
            (Some(old), Some(new)) => Arc::ptr_eq(old, new),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.handle = handle.clone();
            // Nothing of the old process applies to the new one.
            self.lua.run = None;
            self.pointers.job = None;
            self.pointers.verify = self.pointers.auto_verify && handle.is_some();
        }
        if let Some(handle) = &self.handle {
            self.pointers.poll(handle);
        }
        while let Some(Ok((request, reply))) = self.lua.requests.as_ref().map(|r| r.try_recv()) {
            let mut state = state.lock().unwrap();
            let live = session.is_some_and(Session::live);
            let _ = reply.send(quick.script(request, &mut state, live));
        }
    }

    /// Whether a script runs, to show this on every page.
    pub(super) fn running(&self) -> bool {
        self.lua.run.as_ref().is_some_and(Run::running)
    }
}

type Reply = mpsc::Sender<Result<ListReply, String>>;

struct ToWindow {
    requests: mpsc::Sender<(ListRequest, Reply)>,
    window: egui::Context,
}

impl AddressList for ToWindow {
    fn request(
        &self,
        request: ListRequest,
        cancel: &dyn Fn() -> bool,
    ) -> Result<ListReply, String> {
        let (send, answer) = mpsc::channel();
        self.requests
            .send((request, send))
            .map_err(|_| "The window is gone.".to_owned())?;
        self.window.request_repaint();
        let start = Instant::now();
        loop {
            match answer.recv_timeout(Duration::from_millis(50)) {
                Ok(answer) => return answer,
                Err(mpsc::RecvTimeoutError::Timeout)
                    if !cancel() && start.elapsed() < Duration::from_secs(10) =>
                {
                    self.window.request_repaint();
                }
                Err(_) => return Err("The window did not answer.".into()),
            }
        }
    }
}

fn scripts_folder() -> Option<PathBuf> {
    Some(crate::config::folder()?.join("scripts"))
}

pub(super) struct Lua {
    name: String,
    code: String,
    seconds: u32,
    console: Arc<Console>,
    run: Option<Run>,
    requests: Option<mpsc::Receiver<(ListRequest, Reply)>>,
    saved: Vec<String>,
    note: String,
}

impl Default for Lua {
    fn default() -> Self {
        Self {
            name: String::new(),
            code: EXAMPLES[0].1.into(),
            seconds: 60,
            console: Default::default(),
            run: None,
            requests: None,
            saved: Vec::new(),
            note: String::new(),
        }
    }
}

impl Lua {
    fn start(&mut self, handle: Arc<Handle>, window: egui::Context) {
        let (send, requests) = mpsc::channel();
        let list = Arc::new(ToWindow {
            requests: send,
            window: window.clone(),
        });
        self.requests = Some(requests);
        self.note.clear();
        let limit = Duration::from_secs(self.seconds.into());
        let code = self.code.clone();
        let console = self.console.clone();
        match script::start(code, handle, list, console, limit, move || {
            window.request_repaint();
        }) {
            Ok(run) => self.run = Some(run),
            Err(e) => self.note = e.to_string(),
        }
    }

    pub(super) fn show(&mut self, ui: &mut Ui, state: &SharedState) {
        let handle = state.lock().unwrap().memory.clone();
        let running = self.run.as_ref().is_some_and(Run::running);
        ui.weak("Lua 5.4 with the uc functions. A script can change the game's memory, so only run scripts you understand. The restrictions catch mistakes, they do not make unknown scripts safe.");
        ui.horizontal_wrapped(|ui| {
            let can = handle.is_some() && !running;
            if ui.add_enabled(can, widgets::primary("Run")).clicked()
                && let Some(handle) = &handle
            {
                self.start(handle.clone(), ui.ctx().clone());
            }
            if ui.add_enabled(running, widgets::danger("Stop")).clicked()
                && let Some(run) = &self.run
            {
                run.stop();
            }
            if ui
                .button("Reset")
                .on_hover_text("Stops the script and clears the output. Frozen values stay.")
                .clicked()
            {
                self.run = None;
                self.console.clear();
                self.note.clear();
            }
            ui.label("Time limit");
            ui.add(
                egui::DragValue::new(&mut self.seconds)
                    .range(1..=3600)
                    .suffix(" s"),
            );
            if running {
                ui.spinner();
                ui.colored_label(theme::AMBER, "Script running");
                ui.ctx().request_repaint_after(Duration::from_millis(200));
            } else if handle.is_none() {
                ui.weak("Connect to the game to run a script.");
            }
        });
        let folder = scripts_folder();
        ui.horizontal_wrapped(|ui| {
            ui.add(
                widgets::field(&mut self.name)
                    .hint_text("Script name")
                    .char_limit(64)
                    .desired_width(120.),
            );
            let name = self.name.trim();
            let can = folder.is_some() && script::valid_name(name);
            if ui.add_enabled(can, egui::Button::new("Save")).clicked()
                && let Some(folder) = &folder
            {
                self.note = match Script::new(name, &self.code).save(folder) {
                    Ok(()) => format!("Saved {name}."),
                    Err(e) => format!("Not saved: {e}"),
                };
            }
            let list = egui::ComboBox::from_id_salt("lua-load")
                .selected_text("Load…")
                .width(90.)
                .show_ui(ui, |ui| {
                    for name in &self.saved {
                        if ui.selectable_label(false, name).clicked()
                            && let Some(folder) = &folder
                        {
                            match Script::load(&folder.join(format!("{name}.json"))) {
                                Ok(script) => {
                                    self.name = script.name;
                                    self.code = script.code;
                                    self.note.clear();
                                }
                                Err(e) => self.note = format!("Not loaded: {e}"),
                            }
                        }
                    }
                    for (name, code) in EXAMPLES {
                        if ui.selectable_label(false, name).clicked() {
                            self.name.clear();
                            self.code = code.into();
                        }
                    }
                });
            if list.response.clicked()
                && let Some(folder) = &folder
            {
                self.saved = Script::saved(folder);
            }
        });
        if !self.note.is_empty() {
            widgets::banner(ui, &self.note);
        }
        egui::ScrollArea::vertical()
            .id_salt("lua-code")
            .max_height(300.)
            .show(ui, |ui| {
                ui.add(
                    egui::TextEdit::multiline(&mut self.code)
                        .code_editor()
                        .desired_rows(14)
                        .desired_width(f32::INFINITY)
                        .char_limit(script::MAX_CODE / 4),
                );
            });
        ui.label("Output");
        egui::ScrollArea::vertical()
            .id_salt("lua-output")
            .max_height(200.)
            .stick_to_bottom(true)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for (error, line) in self.console.lines() {
                    let text = RichText::new(line).monospace();
                    let text = if error { text.color(theme::ROSE) } else { text };
                    ui.add(egui::Label::new(text).wrap());
                }
            });
    }
}

enum Done {
    Scan(Result<Outcome, String>),
    Rescan(Option<Vec<PointerPath>>),
    /// The same paths, those which lead somewhere first, and how many do.
    Verify(Vec<PointerPath>, usize),
}

struct Job {
    control: Arc<Control>,
    result: mpsc::Receiver<Done>,
    title: &'static str,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.control.cancel.store(true, Relaxed);
    }
}

pub(super) struct Pointers {
    pub target: String,
    /// Index in MEMORY_KINDS.
    pub kind: usize,
    label: String,
    settings: Settings,
    modules: String,
    from: String,
    to: String,
    paths: Vec<PointerPath>,
    /// Kind and pointer size of `paths`.
    scanned: usize,
    job: Option<Job>,
    notes: Vec<String>,
    auto_verify: bool,
    /// Verify as soon as possible.
    verify: bool,
    /// Whether a scan was run or loaded.
    started: bool,
}

impl Default for Pointers {
    fn default() -> Self {
        Self {
            target: String::new(),
            kind: 0,
            label: String::new(),
            settings: Settings::default(),
            modules: String::new(),
            from: String::new(),
            to: String::new(),
            paths: Vec::new(),
            scanned: 0,
            job: None,
            notes: Vec::new(),
            auto_verify: true,
            verify: false,
            started: false,
        }
    }
}

fn hex(text: &str) -> Option<u64> {
    let text = text.trim();
    let text = text.strip_prefix("0x").unwrap_or(text);
    u64::from_str_radix(text, 16).ok()
}

fn scan_file(program: &str) -> Option<PathBuf> {
    let name: String = program
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || " .-_".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    (!name.is_empty())
        .then(crate::config::folder)
        .flatten()
        .map(|dir| dir.join("pointer_scans").join(format!("{name}.json")))
}

impl Pointers {
    fn run(
        &mut self,
        handle: &Arc<Handle>,
        title: &'static str,
        work: impl FnOnce(&Handle, &Control) -> Done + Send + 'static,
    ) {
        let control = Arc::new(Control::default());
        let (send, result) = mpsc::channel();
        let (handle, shared) = (handle.clone(), control.clone());
        thread::spawn(move || {
            let _ = send.send(work(&handle, &shared));
        });
        self.job = Some(Job {
            control,
            result,
            title,
        });
        self.notes.clear();
    }

    fn poll(&mut self, handle: &Arc<Handle>) {
        if let Some(job) = &self.job {
            let Ok(done) = job.result.try_recv() else {
                return;
            };
            self.job = None;
            match done {
                Done::Scan(Ok(outcome)) => {
                    self.notes = outcome.warnings;
                    self.paths = outcome.paths;
                    if self.paths.is_empty() {
                        self.notes
                            .push("No path was found. Try a larger depth or offset.".into());
                    }
                }
                Done::Scan(Err(e)) => self.notes = vec![e],
                Done::Rescan(Some(paths)) => {
                    self.notes = vec![format!(
                        "{} of {} paths lead to the new address.",
                        paths.len(),
                        self.paths.len()
                    )];
                    self.paths = paths;
                }
                Done::Rescan(None) => {
                    self.notes = vec!["The rescan was cancelled. All paths are kept.".into()];
                }
                Done::Verify(paths, leading) => {
                    self.notes = vec![format!(
                        "{leading} of {} paths lead to a readable address.",
                        paths.len()
                    )];
                    self.paths = paths;
                }
            }
        } else if self.verify && !self.paths.is_empty() {
            self.verify = false;
            self.revalidate(handle);
        }
    }

    fn revalidate(&mut self, handle: &Arc<Handle>) {
        let paths = self.paths.clone();
        self.run(handle, "Checking", move |handle, _| {
            let mut paths = paths;
            let mut leading = 0;
            if let Ok(target) = handle.target() {
                let modules = handle.modules();
                paths.sort_by_cached_key(|p| {
                    let ok = p.resolve(target, &modules, true).is_ok();
                    leading += usize::from(ok);
                    !ok
                });
            }
            Done::Verify(paths, leading)
        });
    }

    /// The settings as typed.
    fn settings(&self) -> Result<Settings, String> {
        let mut settings = self.settings.clone();
        settings.modules = self
            .modules
            .split(',')
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .map(str::to_owned)
            .collect();
        for (text, value) in [
            (&self.from, &mut settings.from),
            (&self.to, &mut settings.to),
        ] {
            if !text.trim().is_empty() {
                *value = hex(text).ok_or("Addresses are written in hexadecimal.")?;
            }
        }
        settings.check()?;
        Ok(settings)
    }

    fn start(&mut self, handle: &Arc<Handle>, rescan: bool) {
        let Some(address) = hex(&self.target) else {
            self.notes = vec!["Enter the address of the value, in hexadecimal.".into()];
            return;
        };
        if rescan {
            let paths = self.paths.clone();
            self.run(handle, "Rescanning", move |handle, control| {
                Done::Rescan(
                    handle
                        .target()
                        .ok()
                        .and_then(|target| pointer::rescan(target, &paths, address, control)),
                )
            });
            return;
        }
        match self.settings() {
            Ok(settings) => {
                self.scanned = self.kind;
                self.started = true;
                self.paths.clear();
                self.run(handle, "Scanning", move |handle, control| {
                    Done::Scan(
                        handle
                            .target()
                            .and_then(|target| pointer::scan(target, address, &settings, control)),
                    )
                });
            }
            Err(e) => self.notes = vec![e],
        }
    }

    fn file(&mut self, handle: &Handle, save: bool) {
        let program = handle.program();
        let Some(file) = scan_file(&program) else {
            self.notes = vec!["No folder to save to.".into()];
            return;
        };
        let note = if save {
            let kind = MEMORY_KINDS[self.scanned].0;
            let width = handle.width();
            let settings = self.settings().unwrap_or_else(|_| self.settings.clone());
            let saved = SavedScan::new(&program, width, kind, &self.label, &settings, &self.paths);
            match saved.save(&file) {
                Ok(()) => format!("Saved {} paths.", self.paths.len()),
                Err(e) => format!("Not saved: {e}"),
            }
        } else {
            match SavedScan::load(&file, &program, handle.width()) {
                Ok(saved) => {
                    self.scanned = MEMORY_KINDS
                        .iter()
                        .position(|k| k.0 == saved.kind)
                        .unwrap_or_default();
                    self.kind = self.scanned;
                    self.label = saved.label;
                    self.modules = saved.settings.modules.join(", ");
                    self.settings = saved.settings;
                    self.paths = saved.paths;
                    self.started = true;
                    self.verify = true;
                    format!("Loaded {} paths.", self.paths.len())
                }
                Err(e) => format!("Not loaded: {e}"),
            }
        };
        self.notes = vec![note];
    }

    fn options(&mut self, ui: &mut Ui) {
        ui.collapsing("Options", |ui| {
            let s = &mut self.settings;
            egui::Grid::new("pointer-options")
                .num_columns(2)
                .show(ui, |ui| {
                    ui.label("Depth").on_hover_text("Most pointers on the way. Each one more takes longer and finds more.");
                    ui.add(egui::DragValue::new(&mut s.depth).range(1..=pointer::MAX_DEPTH));
                    ui.end_row();
                    for (title, hint, value) in [
                        ("Offset up to", "How far behind the place a pointer leads to the next pointer or the value can be.", &mut s.max_offset),
                        ("Negative offset up to", "How far before it. Rarely needed.", &mut s.max_negative),
                    ] {
                        ui.label(title).on_hover_text(hint);
                        ui.add(
                            egui::DragValue::new(value)
                                .range(0..=pointer::MAX_OFFSET)
                                .hexadecimal(1, false, true)
                                .prefix("0x"),
                        );
                        ui.end_row();
                    }
                    ui.label("Alignment").on_hover_text("Pointers are looked for at multiples of this.");
                    egui::ComboBox::from_id_salt("pointer-alignment")
                        .selected_text(s.alignment.to_string())
                        .show_ui(ui, |ui| {
                            for value in [1, 2, 4, 8] {
                                ui.selectable_value(&mut s.alignment, value, value.to_string());
                            }
                        });
                    ui.end_row();
                    ui.label("Most results");
                    ui.add(egui::DragValue::new(&mut s.max_results).range(1..=pointer::MAX_RESULTS));
                    ui.end_row();
                    ui.label("Memory budget").on_hover_text("For the list of all pointers of the game.");
                    ui.add(egui::DragValue::new(&mut s.memory_mb).range(1..=4096).suffix(" MiB"));
                    ui.end_row();
                    ui.label("Most places").on_hover_text("Places which are followed back from the value.");
                    ui.add(egui::DragValue::new(&mut s.max_nodes).range(1..=10_000_000));
                    ui.end_row();
                    ui.label("Only from modules").on_hover_text("Names such as game.exe or UnityPlayer.dll, separated by commas. Empty: any.");
                    ui.add(widgets::field(&mut self.modules).desired_width(150.));
                    ui.end_row();
                    ui.label("Pointers between").on_hover_text("Only look for pointers in this range of addresses (hexadecimal). Empty: everywhere.");
                    ui.horizontal(|ui| {
                        ui.add(widgets::field(&mut self.from).hint_text("from").desired_width(70.));
                        ui.add(widgets::field(&mut self.to).hint_text("to").desired_width(70.));
                    });
                    ui.end_row();
                });
            ui.checkbox(&mut s.unstable, "Also list paths from absolute addresses")
                .on_hover_text("They rarely work after a restart, and are marked unstable.");
        });
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        quick: &mut Quick,
        state: &SharedState,
        known: &[UnityRow],
    ) {
        let handle = state.lock().unwrap().memory.clone();
        ui.weak("Looks for ways from the program's files to the address of a value. Scan, restart the game, find the value again, then Rescan with its new address: what remains is likely to last.");
        ui.horizontal_wrapped(|ui| {
            ui.label("Address");
            ui.add(
                widgets::field(&mut self.target)
                    .hint_text("hexadecimal")
                    .char_limit(18)
                    .desired_width(150.),
            );
            egui::ComboBox::from_id_salt("pointer-kind")
                .selected_text(MEMORY_KINDS[self.kind].1)
                .show_ui(ui, |ui| {
                    for (i, (_, title, hint)) in MEMORY_KINDS.iter().enumerate() {
                        ui.selectable_value(&mut self.kind, i, *title)
                            .on_hover_text(*hint);
                    }
                });
            if !known.is_empty() {
                egui::ComboBox::from_id_salt("pointer-saved")
                    .selected_text("Use a saved value…")
                    .width(200.)
                    .show_ui(ui, |ui| {
                        for row in known {
                            let text = format!("{} = {}", row.name, row.value);
                            if ui.selectable_label(false, text).clicked() {
                                self.target = row.name.clone();
                                self.kind = MEMORY_KINDS
                                    .iter()
                                    .position(|k| k.0 == row.kind)
                                    .unwrap_or_default();
                            }
                        }
                    });
            }
        });
        self.options(ui);
        ui.horizontal_wrapped(|ui| {
            let idle = self.job.is_none();
            let ready = idle && handle.is_some();
            if ui
                .add_enabled(ready, widgets::primary("Scan"))
                .on_hover_text("A new pointer scan. Replaces the list below.")
                .clicked()
                && let Some(handle) = &handle
            {
                self.start(handle, false);
            }
            if ui
                .add_enabled(ready && !self.paths.is_empty(), egui::Button::new("Rescan"))
                .on_hover_text("Keeps only the listed paths which lead to the address above.")
                .clicked()
                && let Some(handle) = &handle
            {
                self.start(handle, true);
            }
            if ui
                .add_enabled(
                    ready && !self.paths.is_empty(),
                    egui::Button::new("Revalidate"),
                )
                .clicked()
                && let Some(handle) = &handle
            {
                self.revalidate(handle);
            }
            if ui
                .add_enabled(idle && self.started, egui::Button::new("New"))
                .clicked()
            {
                self.paths.clear();
                self.notes.clear();
                self.started = false;
            }
            if ui
                .add_enabled(ready && !self.paths.is_empty(), egui::Button::new("Save"))
                .clicked()
                && let Some(handle) = &handle
            {
                self.file(handle, true);
            }
            if ui
                .add_enabled(ready, egui::Button::new("Load"))
                .on_hover_text("The paths which were saved for this program.")
                .clicked()
                && let Some(handle) = &handle
            {
                self.file(handle, false);
            }
            ui.checkbox(&mut self.auto_verify, "Check after reconnecting");
        });
        if let Some(job) = &self.job {
            ui.horizontal(|ui| {
                let percent = job.control.progress.load(Relaxed);
                ui.add(
                    egui::ProgressBar::new(percent as f32 / 100.)
                        .desired_width(260.)
                        .text(format!("{}… {percent}%", job.title)),
                );
                if ui.add(widgets::danger("Cancel")).clicked() {
                    job.control.cancel.store(true, Relaxed);
                }
            });
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
        for note in &self.notes {
            widgets::banner(ui, note);
        }
        if handle.is_none() {
            ui.weak("Connect to the game to scan.");
        }
        if !self.paths.is_empty() {
            self.list(ui, quick, state, handle.as_deref());
        }
    }

    fn list(
        &mut self,
        ui: &mut Ui,
        quick: &mut Quick,
        state: &SharedState,
        handle: Option<&Handle>,
    ) {
        ui.horizontal(|ui| {
            ui.label(format!("{} paths", self.paths.len()));
            ui.add(
                widgets::field(&mut self.label)
                    .hint_text("Name for saved values")
                    .char_limit(64)
                    .desired_width(200.),
            );
        });
        let kind = MEMORY_KINDS[self.scanned].0;
        let modules = handle.map(Handle::modules).unwrap_or_default();
        widgets::list(ui, "pointer-paths").show_rows(ui, 30., self.paths.len(), |ui, range| {
            for index in range {
                let path = &self.paths[index];
                theme::row(ui, index, false, 28.);
                ui.push_id(index, |ui| {
                    ui.horizontal(|ui| {
                        ui.set_height(30.);
                        if ui
                            .add_enabled(handle.is_some(), egui::Button::new("★"))
                            .on_hover_text(
                                "Save to the Quick tab, where it can be edited and locked",
                            )
                            .clicked()
                        {
                            let mut state = state.lock().unwrap();
                            let request = ListRequest::Add {
                                place: Place::Path(path.clone()),
                                kind: kind.into(),
                                label: self.label.trim().into(),
                            };
                            self.notes = vec![match quick.script(request, &mut state, true) {
                                Ok(_) => "Saved to the Quick tab.".into(),
                                Err(e) => e,
                            }];
                        }
                        let status = handle.map(|handle| {
                            let target = handle.target()?;
                            let address = path
                                .resolve(target, &modules, true)
                                .map_err(|e| e.to_string())?;
                            let mut bytes = vec![0; pointer::kind_size(kind)];
                            handle.read(address, &mut bytes)?;
                            Ok::<_, String>((address, bytes))
                        });
                        match status {
                            Some(Ok((address, bytes))) => {
                                ui.colored_label(theme::EMERALD, format!("{address:08X}"));
                                ui.monospace(quick::show_value(kind, &bytes));
                            }
                            Some(Err(e)) => {
                                ui.colored_label(theme::ROSE, "✖").on_hover_text(e);
                            }
                            None => {}
                        }
                        if !path.stable() {
                            ui.colored_label(theme::AMBER, "unstable").on_hover_text(
                                "Starts at an absolute address, which will likely change.",
                            );
                        }
                        let text = path.describe();
                        ui.add(egui::Label::new(RichText::new(&text).monospace()).truncate())
                            .on_hover_text(text);
                    });
                });
            }
        });
    }
}

#[cfg(test)]
#[cfg_attr(target_os = "android", allow(dead_code))]
impl Pointers {
    /// With one path, to draw the page.
    pub(super) fn filled() -> Self {
        Self {
            paths: vec![PointerPath {
                width: 8,
                module: Some("game.exe".into()),
                module_stamp: 1,
                base: 0x1a0,
                offsets: vec![0x10, -8],
            }],
            started: true,
            ..Self::default()
        }
    }
}
