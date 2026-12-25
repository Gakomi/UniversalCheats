//! Patched copies on their way to Android's installer, and what undoes them.
//!
//! A game may be uninstalled while its new copy waits here, so everything
//! needed to finish or go back is on disk before that happens.
use super::patch::{self, Original, Signer};
use crate::bridges::native;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::AtomicU64,
};

type Result<T> = std::result::Result<T, String>;

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[derive(Serialize, Deserialize)]
struct Part {
    /// File name of the installed APK.
    name: String,
    /// Size after patching, which tells our copies apart.
    size: u64,
    original: Original,
}

#[derive(Serialize, Deserialize)]
struct Record {
    token: String,
    parts: Vec<Part>,
}

/// APKs ready to install.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Job {
    pub package: String,
    pub name: String,
    pub files: Vec<PathBuf>,
    /// These are the original APKs.
    pub restore: bool,
}

/// What Android reports about one installed app.
#[cfg(any(target_os = "android", test))]
#[derive(Clone, Debug, Deserialize)]
pub struct App {
    pub package: String,
    #[cfg(target_os = "android")]
    pub name: String,
    #[cfg(target_os = "android")]
    pub version: String,
    pub apks: Vec<PathBuf>,
    /// Signed with this device's key, so patched here.
    pub mine: bool,
}

#[derive(Clone)]
pub struct Folders {
    /// Tokens and original APK data. Kept while a patched game is installed.
    pub data: PathBuf,
    /// Large files, which Android may delete.
    pub cache: PathBuf,
}

fn size(path: &Path) -> u64 {
    path.metadata().map_or(0, |m| m.len())
}

fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

fn write(path: &Path, value: &impl Serialize) -> Result<()> {
    fs::write(path, serde_json::to_vec(value).map_err(text)?).map_err(text)
}

/// The base APK has any name when the user picks a file.
fn file_name(index: usize, path: &Path) -> String {
    match path.file_name().and_then(|n| n.to_str()) {
        Some(name) if index > 0 => name.into(),
        _ => "base.apk".into(),
    }
}

impl Folders {
    fn installed(&self, package: &str) -> PathBuf {
        self.data.join("installed").join(package)
    }

    fn staged(&self, package: &str) -> PathBuf {
        self.data.join("staged").join(package)
    }

    fn fresh(dir: PathBuf) -> Result<PathBuf> {
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).map_err(text)?;
        Ok(dir)
    }

    pub fn token(&self, package: &str) -> Option<String> {
        read::<Record>(&self.installed(package).join("record.json")).map(|r| r.token)
    }

    /// Make a patched copy of an app. `sources` starts with its base APK.
    pub fn patch(
        &self,
        name: &str,
        sources: &[PathBuf],
        signer: &Signer,
        progress: &AtomicU64,
    ) -> Result<Job> {
        let token = native::token()?;
        let changes = native::changes(sources, &token)?;
        let package = changes.package;
        // It becomes a folder name.
        if package.starts_with('.')
            || !package
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_'))
        {
            return Err("Unsupported package name.".into());
        }
        let cache = Self::fresh(self.cache.join(&package))?;
        let staged = Self::fresh(self.staged(&package))?;
        let result = (|| {
            let (mut parts, mut files) = (Vec::new(), Vec::new());
            for (i, (source, changed)) in sources.iter().zip(&changes.files).enumerate() {
                let target = cache.join(format!("{i}.apk"));
                let tail = staged.join(format!("{i}.tail"));
                let original = patch::patch(source, &target, &tail, changed, signer, progress)?;
                parts.push(Part {
                    name: file_name(i, source),
                    size: size(&target),
                    original,
                });
                files.push(target);
            }
            write(&staged.join("record.json"), &Record { token, parts })?;
            let job = Job {
                package: package.clone(),
                name: name.into(),
                files,
                restore: false,
            };
            write(&cache.join("job.json"), &job)?;
            Ok(job)
        })();
        if result.is_err() {
            self.discard(&package);
        }
        result
    }

    #[cfg(any(target_os = "android", test))]
    /// Rebuild the original APKs from an installed patched game, or from a
    /// patched copy that was never installed.
    pub fn undo(
        &self,
        package: &str,
        name: &str,
        patched: &[PathBuf],
        progress: &AtomicU64,
    ) -> Result<Job> {
        let waiting = patched.iter().all(|p| p.starts_with(&self.cache));
        let saved = if waiting {
            self.staged(package)
        } else {
            self.installed(package)
        };
        let record: Record = read(&saved.join("record.json"))
            .ok_or("The saved original data is missing. Reinstall the original game yourself.")?;
        let cache = self.cache.join(package);
        if !waiting {
            Self::fresh(cache.clone())?;
        }
        let result = (|| {
            let mut files = Vec::new();
            for (i, path) in patched.iter().enumerate() {
                let index = if waiting {
                    Some(i)
                } else {
                    let name = file_name(i, path);
                    record.parts.iter().position(|part| part.name == name)
                };
                let index = index
                    .filter(|&i| i < record.parts.len())
                    .ok_or("The installed game has other parts than its saved original.")?;
                let target = cache.join(format!("original-{index}.apk"));
                let tail = saved.join(format!("{index}.tail"));
                patch::restore(
                    path,
                    &target,
                    &tail,
                    &record.parts[index].original,
                    progress,
                )?;
                files.push(target);
            }
            let job = Job {
                package: package.into(),
                name: name.into(),
                files,
                restore: true,
            };
            write(&cache.join("job.json"), &job)?;
            Ok(job)
        })();
        match &result {
            // The patched copies are no longer needed.
            Ok(_) if waiting => patched.iter().for_each(|p| drop(fs::remove_file(p))),
            Err(_) if !waiting => drop(fs::remove_dir_all(&cache)),
            _ => (),
        }
        result
    }

    /// Android installed the job's APKs.
    pub fn finish(&self, job: &Job) -> Result<()> {
        let (staged, installed) = (self.staged(&job.package), self.installed(&job.package));
        if job.restore {
            let _ = fs::remove_dir_all(&staged);
            let _ = fs::remove_dir_all(&installed);
        } else {
            let _ = fs::remove_dir_all(&installed);
            fs::create_dir_all(self.data.join("installed")).map_err(text)?;
            fs::rename(&staged, &installed).map_err(text)?;
        }
        let _ = fs::remove_dir_all(self.cache.join(&job.package));
        Ok(())
    }

    /// A finished job whose APKs were not installed yet.
    #[cfg(not(target_os = "android"))]
    pub fn waiting(&self, package: &str) -> Option<Job> {
        read::<Job>(&self.cache.join(package).join("job.json"))
            .filter(|job| job.package == package && job.files.iter().all(|p| p.is_file()))
    }

    pub fn discard(&self, package: &str) {
        let _ = fs::remove_dir_all(self.cache.join(package));
        let _ = fs::remove_dir_all(self.staged(package));
    }

    #[cfg(any(target_os = "android", test))]
    /// Clean up after an interrupted session. Returns the jobs whose game is
    /// not installed, so these files can be its only copy.
    pub fn settle(&self, apps: &[App]) -> Vec<Job> {
        let mut pending = Vec::new();
        for entry in fs::read_dir(&self.cache).into_iter().flatten().flatten() {
            let package = entry.file_name().to_string_lossy().into_owned();
            let job = read::<Job>(&entry.path().join("job.json"))
                .filter(|job| job.package == package && job.files.iter().all(|p| p.is_file()));
            let Some(job) = job else {
                self.discard(&package);
                continue;
            };
            let Some(app) = apps.iter().find(|app| app.package == package) else {
                pending.push(job);
                continue;
            };
            let same = |record: &Record| {
                app.apks.len() == record.parts.len()
                    && app.apks.iter().enumerate().all(|(i, path)| {
                        let name = file_name(i, path);
                        let mut parts = record.parts.iter();
                        parts.any(|p| p.name == name && p.size == size(path))
                    })
            };
            let record = read::<Record>(&self.staged(&package).join("record.json"));
            let done = if job.restore {
                !app.mine
            } else {
                app.mine && record.as_ref().is_some_and(same)
            };
            if !done || self.finish(&job).is_err() {
                self.discard(&package);
            }
        }
        pending.sort_by(|a, b| a.name.cmp(&b.name));
        pending
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::android_native::{
        axml,
        patch::tests::{apk, unsigned},
    };

    struct Fixture {
        dir: tempfile::TempDir,
        folders: Folders,
        sources: Vec<PathBuf>,
        progress: AtomicU64,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let app = dir.path().join("app");
            fs::create_dir(&app).unwrap();
            let sources = vec![app.join("base.apk"), app.join("split_config.en.apk")];
            for (i, path) in sources.iter().enumerate() {
                let manifest = axml::sample(true, "com.example.game", i > 0);
                apk(
                    path,
                    &[
                        ("AndroidManifest.xml", &manifest),
                        (["assets/project.binary", "res/a"][i], b"config/features"),
                    ],
                );
            }
            Self {
                folders: Folders {
                    data: dir.path().join("data"),
                    cache: dir.path().join("cache"),
                },
                dir,
                sources,
                progress: AtomicU64::new(0),
            }
        }

        fn patch(&self) -> Job {
            self.folders
                .patch("Game", &self.sources, &unsigned(), &self.progress)
                .unwrap()
        }

        fn undo(&self, patched: &[PathBuf]) -> Result<Job> {
            self.folders
                .undo("com.example.game", "Game", patched, &self.progress)
        }

        /// Pretend that Android installed the APKs, listing splits in any order.
        fn install(&self, job: &Job) -> App {
            let app = self.dir.path().join("installed");
            fs::create_dir_all(&app).unwrap();
            let apks: Vec<_> = ["base.apk", "split_config.en.apk"]
                .iter()
                .zip(&job.files)
                .map(|(name, file)| {
                    fs::copy(file, app.join(name)).unwrap();
                    app.join(name)
                })
                .collect();
            App {
                package: job.package.clone(),
                apks,
                mine: !job.restore,
            }
        }

        fn is_original(&self, files: &[PathBuf]) -> bool {
            files
                .iter()
                .zip(&self.sources)
                .all(|(a, b)| fs::read(a).unwrap() == fs::read(b).unwrap())
        }
    }

    #[test]
    fn installed_copy_goes_back_to_the_original() {
        let f = Fixture::new();
        let job = f.patch();
        assert!(!f.is_original(&job.files));
        assert_eq!(f.folders.token(&job.package), None);
        let app = f.install(&job);
        f.folders.finish(&job).unwrap();
        assert!(f.folders.token(&job.package).is_some());
        assert!(!f.folders.cache.join(&job.package).exists());
        let back = f.undo(&app.apks).unwrap();
        assert!(back.restore && f.is_original(&back.files));
        f.folders.finish(&back).unwrap();
        assert_eq!(f.folders.token(&job.package), None);
        // Another version that was installed over ours is left alone.
        let job = f.patch();
        let app = f.install(&job);
        f.folders.finish(&job).unwrap();
        fs::write(&app.apks[0], b"changed").unwrap();
        assert!(f.undo(&app.apks).is_err());
        assert!(f.folders.token(&job.package).is_some());
    }

    #[test]
    fn interrupted_installs_are_kept_or_completed() {
        let f = Fixture::new();
        let job = f.patch();
        // The original is gone and the copy waits.
        assert_eq!(f.folders.settle(&[]), std::slice::from_ref(&job));
        let back = f.undo(&job.files).unwrap();
        assert!(f.is_original(&back.files) && !job.files[0].exists());
        assert_eq!(f.folders.settle(&[]), std::slice::from_ref(&back));
        // Android finished after the trainer was closed.
        assert!(f.folders.settle(&[f.install(&back)]).is_empty());
        let job = f.patch();
        let mut app = f.install(&job);
        assert!(f.folders.settle(std::slice::from_ref(&app)).is_empty());
        let token = f.folders.token(&job.package).unwrap();
        // A second copy that was never installed does not replace the token.
        f.patch();
        fs::write(&app.apks[0], b"another size").unwrap();
        assert!(f.folders.settle(std::slice::from_ref(&app)).is_empty());
        assert_eq!(f.folders.token(&job.package).unwrap(), token);
        app.mine = false;
        f.patch();
        assert!(f.folders.settle(&[app]).is_empty());
        assert!(!f.folders.cache.join(&job.package).exists());
        // Half-written files without a job.
        fs::create_dir_all(f.folders.cache.join("com.other")).unwrap();
        assert!(f.folders.settle(&[]).is_empty());
        assert!(!f.folders.cache.join("com.other").exists());
    }
}
