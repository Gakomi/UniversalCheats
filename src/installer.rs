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
    // Joined one by one: the shell does not take "/" in an icon path.
    #[cfg(target_os = "windows")]
    return Ok(required(dirs::data_local_dir())?
        .join("Programs")
        .join("UniversalCheats")
        .join("universal_cheats.exe"));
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

/// Where Windows keeps what belongs to our installation.
#[cfg(target_os = "windows")]
struct Places {
    exe: PathBuf,
    start_menu: PathBuf,
    desktop: PathBuf,
    /// The entry in "Installed apps".
    key: String,
}

#[cfg(target_os = "windows")]
impl Places {
    fn of_user() -> io::Result<Self> {
        Ok(Self {
            exe: destination()?,
            start_menu: required(dirs::data_dir())?
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs"),
            desktop: required(dirs::desktop_dir())?,
            key: r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\UniversalCheats"
                .into(),
        })
    }

    fn folder(&self) -> &Path {
        self.exe.parent().unwrap_or(&self.exe)
    }
}

#[cfg(target_os = "windows")]
fn powershell(script: &str) -> io::Result<std::process::Command> {
    use std::os::windows::process::CommandExt;
    let shell = required(env::var_os("SystemRoot").map(PathBuf::from))?
        .join("System32/WindowsPowerShell/v1.0/powershell.exe");
    let mut command = std::process::Command::new(shell);
    command
        .creation_flags(0x08000000) // No console window.
        // A PowerShell 7 parent would hand down modules that 5.1 cannot load.
        .env_remove("PSModulePath")
        .args(["-NoProfile", "-NonInteractive", "-Command"])
        .arg(format!("$ErrorActionPreference='Stop'\n{script}"));
    Ok(command)
}

#[cfg(target_os = "windows")]
fn finish(mut command: std::process::Command) -> io::Result<()> {
    let output = command.output()?;
    if output.status.success() {
        return Ok(());
    }
    Err(io::Error::other(
        String::from_utf8_lossy(&output.stderr).into_owned(),
    ))
}

#[cfg(target_os = "windows")]
fn shortcuts(places: &Places, desktop: bool) -> io::Result<()> {
    let mut folders = vec![&places.start_menu];
    if desktop {
        folders.push(&places.desktop);
    }
    for folder in folders {
        fs::create_dir_all(folder)?;
        let mut command = powershell(
            r#"
            $link=(New-Object -ComObject WScript.Shell).CreateShortcut($env:UC_LINK)
            $link.TargetPath=$env:UC_TARGET
            $link.Arguments=''
            $link.WorkingDirectory=[IO.Path]::GetDirectoryName($env:UC_TARGET)
            $link.IconLocation=$env:UC_TARGET+',0'
            $link.Description='UniversalCheats'
            $link.Save()
            "#,
        )?;
        command
            .env("UC_TARGET", &places.exe)
            .env("UC_LINK", folder.join("UniversalCheats.lnk"));
        finish(command)?;
    }
    Ok(())
}

/// Lists us in "Installed apps", from where we can be removed again.
#[cfg(target_os = "windows")]
fn register(places: &Places) -> io::Result<()> {
    let mut command = powershell(
        r#"
        New-Item -Path $env:UC_KEY -Force | Out-Null
        $text=@{DisplayName='UniversalCheats'; DisplayVersion=$env:UC_VERSION; Publisher='Gakomi'
            DisplayIcon=$env:UC_TARGET+',0'; InstallLocation=$env:UC_FOLDER
            UninstallString='"'+$env:UC_TARGET+'" --uninstall'}
        $numbers=@{NoModify=1; NoRepair=1; EstimatedSize=[int]$env:UC_SIZE}
        foreach($name in $text.Keys){ New-ItemProperty -Path $env:UC_KEY -Name $name -Value $text[$name] | Out-Null }
        foreach($name in $numbers.Keys){ New-ItemProperty -Path $env:UC_KEY -Name $name -Value $numbers[$name] -PropertyType DWord | Out-Null }
        "#,
    )?;
    command
        .env("UC_KEY", &places.key)
        .env("UC_VERSION", env!("CARGO_PKG_VERSION"))
        .env("UC_TARGET", &places.exe)
        .env("UC_FOLDER", places.folder())
        .env("UC_SIZE", (places.exe.metadata()?.len() / 1024).to_string());
    finish(command)
}

/// Removes the shortcuts and the entry that lead to this installation, and no
/// others. Settings and saved values stay.
#[cfg(target_os = "windows")]
fn unregister(places: &Places) -> io::Result<()> {
    let mut command = powershell(
        r#"
        foreach($path in $env:UC_MENU,$env:UC_DESKTOP){
            if((Test-Path -LiteralPath $path) -and (New-Object -ComObject WScript.Shell).CreateShortcut($path).TargetPath -eq $env:UC_TARGET){
                Remove-Item -LiteralPath $path
            }
        }
        if((Test-Path $env:UC_KEY) -and (Get-ItemProperty $env:UC_KEY).InstallLocation -eq $env:UC_FOLDER){
            Remove-Item -Path $env:UC_KEY -Recurse
        }
        "#,
    )?;
    command
        .env("UC_MENU", places.start_menu.join("UniversalCheats.lnk"))
        .env("UC_DESKTOP", places.desktop.join("UniversalCheats.lnk"))
        .env("UC_TARGET", &places.exe)
        .env("UC_KEY", &places.key)
        .env("UC_FOLDER", places.folder());
    finish(command)
}

#[cfg(target_os = "windows")]
pub fn uninstall() -> io::Result<()> {
    let places = Places::of_user()?;
    unregister(&places)?;
    // A running program cannot delete itself, so this goes on after we end.
    let mut command = powershell(
        r#"
        Wait-Process -Id $env:UC_PID -Timeout 60 -ErrorAction SilentlyContinue
        foreach($try in 1..60){
            try { if(Test-Path -LiteralPath $env:UC_TARGET){ Remove-Item -LiteralPath $env:UC_TARGET -Force }; break }
            catch { Start-Sleep -Seconds 1 }
        }
        if(!(Get-ChildItem -LiteralPath $env:UC_FOLDER -Force)){ Remove-Item -LiteralPath $env:UC_FOLDER }
        "#,
    )?;
    command
        .env("UC_PID", std::process::id().to_string())
        .env("UC_TARGET", &places.exe)
        .env("UC_FOLDER", places.folder())
        .current_dir(env::temp_dir());
    command.spawn().map(drop)
}

/// Keeps the listed version right after an update, and adds the entry for
/// installations of earlier versions.
#[cfg(target_os = "windows")]
fn refresh_registration() {
    let installed = env::current_exe()
        .ok()
        .zip(Places::of_user().ok())
        .filter(|(running, places)| running.canonicalize().ok() == places.exe.canonicalize().ok());
    if let Some((_, places)) = installed {
        std::thread::spawn(move || {
            if let Err(error) = register(&places) {
                crate::log(format_args!("Installed apps entry not updated: {error}"));
            }
        });
    }
}
pub fn install(desktop: bool) -> io::Result<PathBuf> {
    let src = env::current_exe()?;
    let dest = destination()?;
    if src != dest && dest.canonicalize().ok().as_ref() != Some(&src) {
        write(&dest, fs::File::open(src)?, true)?;
    }
    #[cfg(target_os = "windows")]
    {
        let places = Places::of_user()?;
        shortcuts(&places, desktop)?;
        register(&places)?;
    }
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
        #[cfg(target_os = "windows")]
        refresh_registration();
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

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::*;

    fn read(script: &str, path: &str) -> String {
        let mut command = powershell(script).unwrap();
        command.env("UC_PATH", path);
        let output = command.output().unwrap();
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    fn target(link: &Path) -> String {
        read(
            "(New-Object -ComObject WScript.Shell).CreateShortcut($env:UC_PATH).TargetPath",
            link.to_str().unwrap(),
        )
    }

    #[test]
    fn install_repair_and_uninstall_touch_only_our_own_entries() {
        let temp = tempfile::tempdir().unwrap();
        // The long name: the shell stores that, also if TEMP is a short one.
        let root = temp.path().canonicalize().unwrap();
        let root = PathBuf::from(root.to_str().unwrap().trim_start_matches(r"\\?\"));
        let places = Places {
            exe: root.join("Program Files").join("universal_cheats.exe"),
            start_menu: root.join("Start Menu"),
            desktop: root.join("My Desktop"),
            key: format!(
                r"HKCU:\Software\UniversalCheats-test-{}",
                std::process::id()
            ),
        };
        write(&places.exe, &b"binary"[..], true).unwrap();
        let menu = places.start_menu.join("UniversalCheats.lnk");
        let desktop = places.desktop.join("UniversalCheats.lnk");
        // An upgrade writes over the same link instead of adding one.
        for _ in 0..2 {
            shortcuts(&places, true).unwrap();
            register(&places).unwrap();
        }
        assert_eq!(fs::read_dir(&places.start_menu).unwrap().count(), 1);
        assert_eq!(target(&menu), places.exe.to_str().unwrap());
        assert_eq!(target(&desktop), places.exe.to_str().unwrap());
        let value = |name: &str| {
            read(
                &format!("(Get-ItemProperty $env:UC_PATH).{name}"),
                &places.key,
            )
        };
        assert_eq!(value("DisplayName"), "UniversalCheats");
        assert_eq!(value("DisplayVersion"), env!("CARGO_PKG_VERSION"));
        assert_eq!(
            value("UninstallString"),
            format!("\"{}\" --uninstall", places.exe.display())
        );
        // A link of the same name which leads elsewhere is the user's.
        let other = Places {
            exe: root.join("portable.exe"),
            start_menu: places.start_menu.clone(),
            desktop: places.desktop.clone(),
            key: places.key.clone(),
        };
        unregister(&other).unwrap();
        assert!(menu.is_file() && desktop.is_file() && !value("DisplayName").is_empty());
        unregister(&places).unwrap();
        assert!(!menu.exists() && !desktop.exists());
        assert_eq!(read("Test-Path $env:UC_PATH", &places.key), "False");
    }
}
