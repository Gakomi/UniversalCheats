//! Per-user installation. No administrator privileges or system-wide changes.
use eframe::egui;
use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

fn required(path: Option<PathBuf>) -> io::Result<PathBuf> {
    path.ok_or_else(|| io::Error::other("User directory unavailable."))
}

fn destination() -> io::Result<PathBuf> {
    #[cfg(target_os = "windows")]
    return Ok(
        required(dirs::data_local_dir())?.join("Programs/UniversalCheats/universal_cheats.exe")
    );
    #[cfg(not(target_os = "windows"))]
    Ok(required(dirs::home_dir())?.join(".local/bin/universal_cheats"))
}

fn write(path: &Path, mut source: impl io::Read, executable: bool) -> io::Result<()> {
    let parent = path.parent().unwrap();
    fs::create_dir_all(parent)?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    io::copy(&mut source, &mut tmp)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        tmp.as_file()
            .set_permissions(fs::Permissions::from_mode(if executable {
                0o755
            } else {
                0o644
            }))?;
    }
    #[cfg(not(unix))]
    let _ = executable;
    tmp.persist(path)?;
    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn shortcuts(home: &Path, exe: &Path) -> io::Result<()> {
    let data = home.join(".local/share");
    let path = exe
        .to_str()
        .filter(|s| !s.contains(['\n', '\r']))
        .ok_or_else(|| io::Error::other("Invalid launcher path."))?;
    // Desktop entry escaping is applied before Exec argument quoting.
    let path = path
        .replace('\\', r"\\\\")
        .replace('"', r#"\\""#)
        .replace('$', r"\\$")
        .replace('`', r"\\`")
        .replace('%', "%%");
    let entry = format!(
        "[Desktop Entry]\nType=Application\nName=UniversalCheats\nExec=\"{path}\"\nIcon=universal_cheats\nTerminal=false\nCategories=Game;\n"
    );
    write(
        &data.join("icons/hicolor/512x512/apps/universal_cheats.png"),
        &include_bytes!("../assets/icon.png")[..],
        false,
    )?;
    write(
        &data.join("applications/universal_cheats.desktop"),
        entry.as_bytes(),
        true,
    )
}

#[cfg(target_os = "windows")]
fn shortcuts(exe: &Path, desktop: bool) -> io::Result<()> {
    use std::os::windows::process::CommandExt;
    let shell = required(env::var_os("SystemRoot").map(PathBuf::from))?
        .join("System32/WindowsPowerShell/v1.0/powershell.exe");
    let mut folders =
        vec![required(dirs::data_dir())?.join("Microsoft/Windows/Start Menu/Programs")];
    if desktop {
        folders.push(required(dirs::desktop_dir())?);
    }
    for folder in folders {
        fs::create_dir_all(&folder)?;
        let output = std::process::Command::new(&shell)
            .creation_flags(0x08000000)
            .env("UC_TARGET", exe)
            .env("UC_LINK", folder.join("UniversalCheats.lnk"))
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                r#"
                $ErrorActionPreference='Stop'
                $link=(New-Object -ComObject WScript.Shell).CreateShortcut($env:UC_LINK)
                $link.TargetPath=$env:UC_TARGET
                $link.Arguments=''
                $link.WorkingDirectory=[IO.Path]::GetDirectoryName($env:UC_TARGET)
                $link.IconLocation=$env:UC_TARGET+',0'
                $link.Save()
            "#,
            ])
            .output()?;
        if !output.status.success() {
            return Err(io::Error::other(
                String::from_utf8_lossy(&output.stderr).into_owned(),
            ));
        }
    }
    Ok(())
}

pub fn install(desktop: bool) -> io::Result<PathBuf> {
    let src = env::current_exe()?;
    let dest = destination()?;
    if src != dest && dest.canonicalize().ok().as_ref() != Some(&src) {
        write(&dest, fs::File::open(src)?, true)?;
    }
    #[cfg(target_os = "windows")]
    shortcuts(&dest, desktop)?;
    #[cfg(not(target_os = "windows"))]
    {
        let _ = desktop;
        shortcuts(&required(dirs::home_dir())?, &dest)?;
    }
    Ok(dest)
}

#[derive(Default)]
pub struct Installer {
    prompt: bool,
    confirmed: bool,
    desktop: bool,
    message: String,
}

impl Installer {
    pub fn new() -> Self {
        let mut this = Self::default();
        if let (Ok(src), Ok(dest)) = (env::current_exe(), destination()) {
            this.prompt =
                src != dest && !dest.exists() && !Self::marker().is_some_and(|p| p.exists());
        }
        this
    }
    fn marker() -> Option<PathBuf> {
        Some(dirs::config_dir()?.join("UniversalCheats/portable"))
    }
    fn run(&mut self) {
        self.message = match install(self.desktop) {
            Ok(path) => {
                self.prompt = false;
                format!(
                    "Installed {}. Open it from the application menu next time.",
                    path.display()
                )
            }
            Err(error) => format!("Installation failed: {error}"),
        };
    }
    fn options(&mut self, ui: &mut egui::Ui) {
        #[cfg(target_os = "windows")]
        ui.checkbox(&mut self.desktop, "Create Desktop shortcut");
        if !self.message.is_empty() {
            ui.label(&self.message);
        }
    }
    pub fn modal(&mut self, ctx: &egui::Context) {
        if self.confirmed {
            egui::Modal::new("installation completed".into()).show(ctx, |ui| {
                ui.set_max_width(360.);
                ui.heading("Installation complete");
                ui.label(&self.message);
                if ui.button("Continue").clicked() {
                    self.confirmed = false;
                }
            });
            return;
        }
        if !self.prompt {
            return;
        }
        egui::Modal::new("install".into()).show(ctx, |ui| {
            ui.set_max_width(360.);
            ui.heading("Install UniversalCheats to System");
            ui.label("Install for your account and add an application menu shortcut.");
            if let Ok(path) = destination() {
                ui.weak(path.display().to_string());
            }
            self.options(ui);
            ui.horizontal_wrapped(|ui| {
                if ui.button("Install").clicked() {
                    self.run();
                    self.confirmed = !self.prompt;
                }
                if ui.button("Keep portable").clicked() {
                    self.prompt = false;
                    if let Some(path) = Self::marker() {
                        let _ = write(&path, &b""[..], false);
                    }
                }
            });
        });
    }
    pub fn settings(&mut self, ui: &mut egui::Ui) {
        if ui.button("Reinstall / Repair Desktop Shortcut").clicked() {
            self.run();
        }
        self.options(ui);
    }
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn repair_handles_spaces_and_field_codes() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("My %Home");
    let exe = home.join(".local/bin/universal_cheats");
    write(&exe, &b"binary"[..], true).unwrap();
    assert_ne!(exe.metadata().unwrap().permissions().mode() & 0o100, 0);
    let entry = home.join(".local/share/applications/universal_cheats.desktop");
    shortcuts(&home, &exe).unwrap();
    fs::write(&entry, "broken").unwrap();
    shortcuts(&home, &exe).unwrap();
    assert!(
        fs::read_to_string(entry)
            .unwrap()
            .contains("My %%Home/.local/bin/universal_cheats\"")
    );
    assert!(
        home.join(".local/share/icons/hicolor/512x512/apps/universal_cheats.png")
            .is_file()
    );
}
