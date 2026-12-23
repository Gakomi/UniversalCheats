//! Fetch release metadata automatically; replace binaries only after an explicit click.
use crate::ui::{theme, widgets};
use eframe::egui;
use semver::Version;
use sha2::{Digest, Sha256};
#[cfg(not(target_os = "android"))]
use std::io;
use std::{
    fs,
    io::Write,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
        mpsc,
    },
    time::Duration,
};

const CURRENT: &str = env!("CARGO_PKG_VERSION");
const RELEASES: &str = "https://github.com/Gakomi/UniversalCheats/releases";
#[cfg(target_os = "linux")]
const ASSET: &str = "universal_cheats-linux-x86_64";
#[cfg(target_os = "windows")]
const ASSET: &str = "universal_cheats-windows-x86_64.exe";
#[cfg(target_os = "android")]
const ASSET: &str = "universal_cheats-android-arm64.apk";

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

fn select(url: &reqwest::Url, current: &str) -> Result<Option<Version>> {
    let tag = url
        .as_str()
        .strip_prefix(&format!("{RELEASES}/tag/v"))
        .ok_or("Unexpected GitHub release redirect.")?
        .split(['?', '#'])
        .next()
        .unwrap();
    let version = Version::parse(tag)?;
    Ok(
        (version.pre.is_empty() && version.cmp_precedence(&Version::parse(current)?).is_gt())
            .then_some(version),
    )
}

async fn latest(client: &reqwest::Client, current: &str) -> Result<Option<Version>> {
    let response = client
        .get(format!("{RELEASES}/latest"))
        .send()
        .await?
        .error_for_status()?;
    select(response.url(), current)
}

// GitHub includes a digest alongside each download even for older releases
// without a separate checksum manifest. Never use another asset's digest.
fn asset_digest(html: &str, version: &Version) -> Result<String> {
    let link = format!("href=\"/Gakomi/UniversalCheats/releases/download/v{version}/{ASSET}\"");
    let digest = html
        .split_once(&link)
        .and_then(|(_, tail)| tail.split("</li>").next())
        .and_then(|row| row.split_once("sha256:"))
        .and_then(|(_, value)| value.get(..64))
        .filter(|value| value.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or("Missing GitHub checksum for this platform.")?;
    Ok(digest.to_ascii_lowercase())
}

fn verify(header: &[u8], sha: Sha256, received: u64, size: u64, expected: &str) -> Result<()> {
    #[cfg(target_os = "linux")]
    let magic = b"\x7fELF";
    #[cfg(target_os = "windows")]
    let magic = b"MZ";
    #[cfg(target_os = "android")]
    let magic = b"PK\x03\x04";
    if received != size || !header.starts_with(magic) {
        return Err("Incomplete or invalid update file.".into());
    }
    let digest: String = sha.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if expected != digest {
        return Err("Update checksum mismatch.".into());
    }
    Ok(())
}

async fn download(
    client: &reqwest::Client,
    version: &Version,
    dir: &Path,
    progress: &AtomicU8,
) -> Result<tempfile::TempPath> {
    let assets = client
        .get(format!("{RELEASES}/expanded_assets/v{version}"))
        .send()
        .await?
        .error_for_status()?
        .bytes()
        .await?;
    let digest = asset_digest(std::str::from_utf8(&assets)?, version)?;
    let url = format!("{RELEASES}/download/v{version}/{ASSET}");
    let mut response = client.get(url).send().await?.error_for_status()?;
    let size = response
        .content_length()
        .filter(|n| (4..=256 * 1024 * 1024).contains(n))
        .ok_or("Missing or unexpected download size.")?;
    let mut stage = tempfile::NamedTempFile::new_in(dir)?;
    let mut sha = Sha256::new();
    let mut header = Vec::new();
    let mut received = 0;
    while let Some(chunk) = response.chunk().await? {
        received += chunk.len() as u64;
        if received > size {
            return Err("Update exceeds expected size.".into());
        }
        header.extend_from_slice(&chunk[..(4 - header.len()).min(chunk.len())]);
        sha.update(&chunk);
        stage.write_all(&chunk)?;
        progress.store((received * 100 / size) as u8, Ordering::Relaxed);
    }
    verify(&header, sha, received, size, &digest)?;
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::PermissionsExt;
        stage
            .as_file()
            .set_permissions(fs::Permissions::from_mode(0o755))?;
    }
    stage.as_file().sync_all()?;
    Ok(stage.into_temp_path())
}

enum Outcome {
    Checked(Option<Version>),
    Staged(tempfile::TempPath),
}

async fn worker(
    update: Option<Version>,
    dir: Option<std::path::PathBuf>,
    progress: Arc<AtomicU8>,
) -> Result<Outcome> {
    let client = reqwest::Client::builder()
        .user_agent("UniversalCheats-Updater")
        .https_only(true)
        .connect_timeout(Duration::from_secs(12))
        .read_timeout(Duration::from_secs(45))
        .build()?;
    if let Some(update) = update {
        let dir = dir.ok_or("Update directory unavailable.")?;
        fs::create_dir_all(&dir)?;
        return Ok(Outcome::Staged(
            download(&client, &update, &dir, &progress).await?,
        ));
    }
    Ok(Outcome::Checked(latest(&client, CURRENT).await?))
}

#[cfg(not(target_os = "android"))]
fn replace(
    stage: tempfile::TempPath,
    exe: &Path,
    restart: impl FnOnce(&Path) -> io::Result<()>,
) -> Result<()> {
    #[cfg(target_os = "linux")]
    let backup_dir = tempfile::tempdir_in(exe.parent().unwrap())?;
    #[cfg(target_os = "linux")]
    let old = backup_dir.path().join("previous");
    #[cfg(target_os = "linux")]
    fs::hard_link(exe, &old)?;
    #[cfg(target_os = "windows")]
    let old = exe.with_extension("exe.old");
    #[cfg(target_os = "windows")]
    {
        if old.exists() {
            return Err(
                "Previous .exe.old still exists. Close the older copy and remove its backup."
                    .into(),
            );
        }
        fs::rename(exe, &old)?;
    }
    if let Err(error) = stage.persist(exe) {
        #[cfg(target_os = "windows")]
        fs::rename(old, exe)?;
        return Err(error.into());
    }
    if let Err(error) = restart(exe) {
        fs::rename(old, exe)?;
        return Err(error.into());
    }
    Ok(())
}

#[cfg(target_os = "windows")]
pub fn cleanup() {
    // Only the replacement process receives this flag. The previous image may
    // stay locked until its window and background threads have exited.
    if std::env::args_os().nth(1).is_some_and(|s| s == "--updated")
        && let Ok(exe) = std::env::current_exe()
    {
        std::thread::spawn(move || {
            let old = exe.with_extension("exe.old");
            for _ in 0..50 {
                if fs::remove_file(&old).is_ok() || !old.exists() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        });
    }
}

#[derive(Default)]
pub struct Updater {
    available: Option<Version>,
    pending: Option<mpsc::Receiver<Result<Outcome>>>,
    progress: Arc<AtomicU8>,
    pub installing: bool,
    status: String,
}
impl Updater {
    pub fn new(start: bool) -> Self {
        let mut this = Self::default();
        if start {
            #[cfg(target_os = "windows")]
            cleanup();
            this.start(None);
        }
        this
    }

    fn start(&mut self, update: Option<Version>) {
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        self.installing = update.is_some();
        self.progress.store(0, Ordering::Relaxed);
        let progress = self.progress.clone();
        self.status = if self.installing {
            "Downloading update…"
        } else {
            "Checking for updates…"
        }
        .into();
        #[cfg(not(target_os = "android"))]
        let dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_owned));
        #[cfg(target_os = "android")]
        let dir = crate::android_ui::cache_dir().map(|p| p.join("updates"));
        std::thread::spawn(move || {
            let result = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(Into::into)
                .and_then(|rt| rt.block_on(worker(update, dir, progress)));
            let _ = tx.send(result);
        });
    }

    fn complete(&mut self, outcome: Outcome, ctx: &egui::Context) -> Result<()> {
        match outcome {
            Outcome::Checked(update) => {
                self.status = if update.is_some() {
                    concat!("Current version: v", env!("CARGO_PKG_VERSION"))
                } else {
                    "Up to date"
                }
                .into();
                self.available = update;
            }
            Outcome::Staged(stage) => {
                #[cfg(target_os = "android")]
                {
                    let _ = ctx;
                    let apk = stage.parent().unwrap().join("universal_cheats-update.apk");
                    stage.persist(apk)?;
                    self.status =
                        match crate::android_ui::dispatch("update", "", "") {
                            1 => "Confirm the update in Android.",
                            0 => "Allow installs from this app, then return to continue.",
                            _ => return Err(
                                "Cannot open installer. Check the APK signature and permissions."
                                    .into(),
                            ),
                        }
                        .into();
                }
                #[cfg(not(target_os = "android"))]
                {
                    replace(stage, &std::env::current_exe()?, |path| {
                        std::process::Command::new(path)
                            .arg("--updated")
                            .spawn()
                            .map(|_| ())
                    })?;
                    self.available = None;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
        Ok(())
    }

    pub fn banner(&mut self, ui: &mut egui::Ui, idle: bool) {
        if let Some(rx) = &self.pending {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
            let result = match rx.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Disconnected) => Some(Err("Update worker stopped.".into())),
                Err(mpsc::TryRecvError::Empty) => None,
            };
            if let Some(result) = result {
                self.pending = None;
                self.installing = false;
                if let Err(error) = result.and_then(|outcome| self.complete(outcome, ui.ctx())) {
                    self.status = format!("Update failed: {error}");
                }
            }
        }
        if let Some(update) = self.available.clone() {
            egui::Frame::new()
                .fill(theme::tint(theme::CYAN, 36))
                .stroke(egui::Stroke::new(1_f32, theme::CYAN))
                .inner_margin(8)
                .corner_radius(theme::RADIUS)
                .show(ui, |ui| {
                    ui.label(
                        egui::RichText::new(format!(
                            "Update Available: v{update} — Would you like to update now?"
                        ))
                        .strong(),
                    );
                    ui.horizontal_wrapped(|ui| {
                        if self.installing {
                            ui.add(
                                egui::ProgressBar::new(
                                    self.progress.load(Ordering::Relaxed) as f32 / 100.,
                                )
                                .desired_width(170.)
                                .show_percentage(),
                            );
                        } else if self.pending.is_none() {
                            if ui
                                .add_enabled(idle, widgets::primary("Update Now"))
                                .clicked()
                            {
                                self.start(Some(update));
                            } else if ui.button("Later").clicked() {
                                self.available = None;
                                self.status = "Update postponed".into();
                            }
                        }
                        if !idle && !self.installing {
                            ui.small("Finish setup or disconnect to update.");
                        }
                    });
                    if !self.installing {
                        ui.small(&self.status);
                    }
                });
        }
    }

    pub fn settings(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    self.pending.is_none(),
                    egui::Button::new("Check for Updates"),
                )
                .clicked()
            {
                self.start(None);
            }
            ui.small(format!("v{CURRENT}  {}", self.status));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "downloads the latest release to a temporary directory"]
    fn github_download() {
        let dir = tempfile::tempdir().unwrap();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let client = reqwest::Client::builder()
                .user_agent("UniversalCheats-Updater")
                .build()
                .unwrap();
            let update = latest(&client, "0.0.0").await.unwrap().unwrap();
            let progress = AtomicU8::default();
            let file = download(&client, &update, dir.path(), &progress)
                .await
                .unwrap();
            assert!(file.metadata().unwrap().len() > 4);
            assert_eq!(progress.load(Ordering::Relaxed), 100);
        });
    }
    #[test]
    fn requires_newer_stable_redirect() {
        let url = |suffix: &str| reqwest::Url::parse(&format!("{RELEASES}/{suffix}")).unwrap();
        let release = url("tag/v1.10.0?source=latest");
        assert_eq!(
            select(&release, "1.9.9").unwrap(),
            Some(Version::new(1, 10, 0))
        );
        assert!(select(&release, "1.10.0").unwrap().is_none());
        assert!(select(&release, "2.0.0").unwrap().is_none());
        assert!(
            select(&url("tag/v2.0.0-beta.1"), "1.0.0")
                .unwrap()
                .is_none()
        );
        for path in ["latest", "tag/vinvalid", "tag/v1.2.3/extra"] {
            assert!(select(&url(path), "1.0.0").is_err());
        }
    }

    #[test]
    fn digest_is_scoped_to_tag_and_asset() {
        let link = format!("href=\"/Gakomi/UniversalCheats/releases/download/v1.2.3/{ASSET}\"");
        let hash = "a".repeat(64);
        let version = Version::new(1, 2, 3);
        assert_eq!(
            asset_digest(&format!("{link}>sha256:{hash}</li>"), &version).unwrap(),
            hash
        );
        assert!(asset_digest(&format!("{link}></li><li>sha256:{hash}"), &version).is_err());
        assert!(asset_digest(&format!("{link}>sha256:{hash}"), &Version::new(2, 0, 0)).is_err());
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn checks_digest_size_and_magic() {
        let bytes = b"\x7fELF";
        let sha = Sha256::new().chain_update(bytes);
        let hex: String = sha
            .clone()
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert!(verify(bytes, sha.clone(), 4, 4, &hex).is_ok());
        assert!(verify(b"html", sha.clone(), 4, 4, &hex).is_err());
        assert!(verify(bytes, sha, 3, 4, &hex).is_err());
        assert!(verify(bytes, Sha256::new(), 4, 4, &hex).is_err());
    }
    #[cfg(not(target_os = "android"))]
    #[test]
    fn failed_restart_restores_original() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("app.exe");
        fs::write(&exe, b"old").unwrap();
        let stage = tempfile::NamedTempFile::new_in(dir.path())
            .unwrap()
            .into_temp_path();
        fs::write(&stage, b"new").unwrap();
        assert!(
            replace(stage, &exe, |path| {
                assert_eq!(fs::read(path)?, b"new");
                Err(io::Error::other("restart failed"))
            })
            .is_err()
        );
        assert_eq!(fs::read(exe).unwrap(), b"old");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn restart_uses_replacement_binary() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("universal_cheats");
        fs::copy("/bin/false", &exe).unwrap();
        let stage = tempfile::NamedTempFile::new_in(dir.path())
            .unwrap()
            .into_temp_path();
        fs::copy("/bin/true", &stage).unwrap();
        replace(stage, &exe, |path| {
            assert!(std::process::Command::new(path).status()?.success());
            Ok(())
        })
        .unwrap();
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
