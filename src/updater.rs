//! Fetch release metadata automatically; replace binaries only after an explicit click.
use eframe::egui;
use semver::Version;
use serde::Deserialize;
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
const API: &str = "https://api.github.com/repos/Gakomi/UniversalCheats/releases/latest";
#[cfg(target_os = "linux")]
const ASSET: &str = "universal_cheats-linux-x86_64";
#[cfg(target_os = "windows")]
const ASSET: &str = "universal_cheats-windows-x86_64.exe";
#[cfg(target_os = "android")]
const ASSET: &str = "universal_cheats-android-arm64.apk";

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<Asset>,
    draft: bool,
    prerelease: bool,
}
#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    digest: Option<String>,
}
#[derive(Clone, Debug)]
struct Update {
    version: Version,
    size: u64,
    digest: String,
}

fn select(release: Release, current: &str) -> Result<Option<Update>> {
    let version = Version::parse(
        release
            .tag_name
            .strip_prefix('v')
            .ok_or("Expected v-prefixed release tag")?,
    )?;
    if release.draft
        || release.prerelease
        || !version.pre.is_empty()
        || !version.cmp_precedence(&Version::parse(current)?).is_gt()
    {
        return Ok(None);
    }
    let asset = release
        .assets
        .into_iter()
        .find(|a| a.name == ASSET)
        .ok_or("Missing platform download")?;
    if !(4..=256 * 1024 * 1024).contains(&asset.size) {
        return Err("Unexpected download size".into());
    }
    let digest = asset.digest.ok_or("Release missing SHA-256")?;
    if !digest.starts_with("sha256:") || digest.len() != 71 {
        return Err("Invalid release digest".into());
    }
    Ok(Some(Update {
        version,
        size: asset.size,
        digest,
    }))
}

fn verify(header: &[u8], sha: Sha256, received: u64, update: &Update) -> Result<()> {
    #[cfg(target_os = "linux")]
    let magic = b"\x7fELF";
    #[cfg(target_os = "windows")]
    let magic = b"MZ";
    #[cfg(target_os = "android")]
    let magic = b"PK\x03\x04";
    if received != update.size || !header.starts_with(magic) {
        return Err("Incomplete or invalid update file".into());
    }
    let digest: String = sha.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if update.digest != format!("sha256:{digest}") {
        return Err("Update checksum mismatch".into());
    }
    Ok(())
}

async fn download(
    client: &reqwest::Client,
    update: &Update,
    dir: &Path,
    progress: &AtomicU8,
) -> Result<tempfile::TempPath> {
    let url = format!(
        "https://github.com/Gakomi/UniversalCheats/releases/download/v{}/{ASSET}",
        update.version
    );
    let mut response = client.get(url).send().await?.error_for_status()?;
    let mut stage = tempfile::NamedTempFile::new_in(dir)?;
    let mut sha = Sha256::new();
    let mut header = Vec::new();
    let mut received = 0;
    while let Some(chunk) = response.chunk().await? {
        received += chunk.len() as u64;
        if received > update.size {
            return Err("Update exceeds expected size".into());
        }
        header.extend_from_slice(&chunk[..(4 - header.len()).min(chunk.len())]);
        sha.update(&chunk);
        stage.write_all(&chunk)?;
        progress.store((received * 100 / update.size) as u8, Ordering::Relaxed);
    }
    verify(&header, sha, received, update)?;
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
    Checked(Option<Update>),
    Staged(tempfile::TempPath),
}

async fn worker(
    update: Option<Update>,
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
        let dir = dir.ok_or("Update directory unavailable")?;
        fs::create_dir_all(&dir)?;
        return Ok(Outcome::Staged(
            download(&client, &update, &dir, &progress).await?,
        ));
    }
    let bytes = client
        .get(API)
        .send()
        .await?
        .error_for_status()?
        .bytes()
        .await?;
    Ok(Outcome::Checked(select(
        serde_json::from_slice(&bytes)?,
        CURRENT,
    )?))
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
    available: Option<Update>,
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

    fn start(&mut self, update: Option<Update>) {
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
                    "New version available"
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
                Err(mpsc::TryRecvError::Disconnected) => Some(Err("Update worker stopped".into())),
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
                .fill(egui::Color32::from_rgb(25, 70, 95))
                .inner_margin(8)
                .corner_radius(6)
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.strong(format!(
                            "Update available: v{} (Current: v{CURRENT})",
                            update.version
                        ));
                        if self.installing {
                            ui.add(
                                egui::ProgressBar::new(
                                    self.progress.load(Ordering::Relaxed) as f32 / 100.,
                                )
                                .desired_width(170.)
                                .show_percentage(),
                            );
                        } else if ui
                            .add_enabled(
                                idle && self.pending.is_none(),
                                egui::Button::new("One-Click Update"),
                            )
                            .clicked()
                        {
                            self.start(Some(update));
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
            let data = client
                .get(API)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .bytes()
                .await
                .unwrap();
            let update = select(serde_json::from_slice(&data).unwrap(), "0.0.0")
                .unwrap()
                .unwrap();
            let progress = AtomicU8::default();
            let file = download(&client, &update, dir.path(), &progress)
                .await
                .unwrap();
            assert_eq!(file.metadata().unwrap().len(), update.size);
            assert_eq!(progress.load(Ordering::Relaxed), 100);
        });
    }
    #[test]
    fn requires_newer_stable_platform_release() {
        let release = || Release {
            draft: false,
            prerelease: false,
            tag_name: "v1.10.0".into(),
            assets: vec![Asset {
                name: ASSET.into(),
                size: 4,
                digest: Some(format!("sha256:{}", "0".repeat(64))),
            }],
        };
        assert!(select(release(), "1.9.9").unwrap().is_some());
        assert!(select(release(), "1.10.0").unwrap().is_none());
        assert!(select(release(), "2.0.0").unwrap().is_none());
        assert!(
            select(
                Release {
                    prerelease: true,
                    ..release()
                },
                "1.0.0"
            )
            .unwrap()
            .is_none()
        );
        assert!(
            select(
                Release {
                    assets: vec![],
                    ..release()
                },
                "1.0.0"
            )
            .is_err()
        );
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
        let update = Update {
            version: Version::new(1, 2, 3),
            size: 4,
            digest: format!("sha256:{hex}"),
        };
        assert!(verify(bytes, sha.clone(), 4, &update).is_ok());
        assert!(verify(b"html", sha.clone(), 4, &update).is_err());
        assert!(verify(bytes, sha, 3, &update).is_err());
        assert!(verify(bytes, Sha256::new(), 4, &update).is_err());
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
