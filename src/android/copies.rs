//! Patched copies of games on a connected phone, made on this computer.
//!
//! The original APKs stay here, so that the user can always go back. Android only
//! replaces an app that has the same signature. Removing the original first would
//! delete its saves, so that is never done from here.
use super::{
    adb::{Device, quoted, valid_package},
    jobs::{Folders, Job},
    signer::Key,
    strategy::{self, Installed},
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::AtomicU64,
};

type Result<T> = std::result::Result<T, String>;

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// Everything that belongs to one phone. The key is the same for all.
#[derive(Clone)]
pub struct Copies {
    root: PathBuf,
    phone: PathBuf,
}

fn files(dir: &Path, end: &str) -> Vec<PathBuf> {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    let mut paths: Vec<PathBuf> = entries.map(|entry| entry.path()).collect();
    paths.retain(|path| path.extension().is_some_and(|e| e == end) && path.is_file());
    // The base APK first
    paths.sort_by_key(|path| {
        (
            path.file_name().is_none_or(|n| n != "base.apk"),
            path.clone(),
        )
    });
    paths
}

/// The name of a file on the phone, which becomes one here.
fn name(path: &str) -> Result<&str> {
    let name = path.rsplit('/').next().unwrap_or_default();
    let plain = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-');
    if name.is_empty() || name.starts_with('.') || !name.bytes().all(plain) {
        return Err("Unsupported file name on the phone.".into());
    }
    Ok(name)
}

impl Copies {
    pub fn new(root: &Path, serial: &str) -> Self {
        // Phones in the network have a colon, which Windows does not allow.
        let plain = |c: char| if c.is_ascii_alphanumeric() { c } else { '_' };
        let phone = root.join(serial.chars().map(plain).collect::<String>());
        Self {
            root: root.into(),
            phone,
        }
    }

    fn folders(&self) -> Folders {
        Folders {
            data: self.phone.clone(),
            cache: self.phone.join("patched"),
        }
    }

    fn kept(&self, package: &str) -> PathBuf {
        self.phone.join("originals").join(package)
    }

    /// What connects the trainer to the installed copy of this game.
    pub fn token(&self, package: &str) -> Option<String> {
        self.folders().token(package)
    }

    /// A patched copy that still has to be installed.
    pub fn waiting(&self, package: &str) -> Option<Job> {
        self.folders().waiting(package).filter(|job| !job.restore)
    }

    /// The original of a game whose patched copy was made here.
    pub fn original(&self, package: &str) -> Option<Job> {
        let files = files(&self.kept(package), "apk");
        (!files.is_empty()).then(|| Job {
            package: package.into(),
            name: package.into(),
            files,
            restore: true,
        })
    }

    /// Copies the game to this computer and makes a patched copy of it. Nothing
    /// on the phone changes.
    pub fn make(&self, device: &Device, game: &Installed, progress: &AtomicU64) -> Result<Job> {
        if !valid_package(&game.package) || game.apks.is_empty() {
            return Err("Unsupported package name.".into());
        }
        if game.unreal.as_ref().map_err(String::clone)?.patched {
            return Err("This game is already patched.".into());
        }
        let kept = self.kept(&game.package);
        // An interrupted copy must not look like a complete one.
        let new = self
            .phone
            .join("originals")
            .join(format!(".{}", game.package));
        let _ = fs::remove_dir_all(&new);
        fs::create_dir_all(new.join("obb")).map_err(text)?;
        let result = (|| {
            for (i, path) in game.apks.iter().enumerate() {
                let name = if i == 0 { "base.apk" } else { name(path)? };
                device.pull(path, &new.join(name), progress)?;
            }
            for path in strategy::obb(device, &game.package) {
                device.pull(&path, &new.join("obb").join(name(&path)?), progress)?;
            }
            let key = Key::load(&self.root)?;
            let sources = files(&new, "apk");
            let folders = self.folders();
            let job =
                key.with(|signer| folders.patch(&game.package, &sources, signer, progress))?;
            if job.package != game.package {
                folders.discard(&job.package);
                return Err("The copied game has another package name.".into());
            }
            Ok(job)
        })();
        match result {
            Ok(job) => {
                let _ = fs::remove_dir_all(&kept);
                fs::rename(&new, &kept).map_err(text)?;
                Ok(job)
            }
            Err(e) => {
                let _ = fs::remove_dir_all(&new);
                Err(e)
            }
        }
    }

    /// Installs a copy, or the original again, if Android allows it.
    pub fn install(&self, device: &Device, job: &Job) -> Result<()> {
        device.install(&job.files)?;
        self.folders().finish(job)?;
        // Android deleted these if the user has uninstalled the game before.
        let there = strategy::obb(device, &job.package);
        for path in files(&self.kept(&job.package).join("obb"), "obb") {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or("Unsupported file name.")?;
            let folder = format!("/sdcard/Android/obb/{}", job.package);
            let target = format!("{folder}/{name}");
            if !there.contains(&target) {
                device.shell(&format!("mkdir -p {}", quoted(&folder)))?;
                device.copy_to(&path, &target)?;
            }
        }
        Ok(())
    }

    pub fn discard(&self, package: &str) {
        self.folders().discard(package);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::android_native::{adb::tests::stand_in, axml, inspector, patch::tests::apk};
    use std::sync::atomic::Ordering;

    /// A folder is the phone: adb copies from and to it.
    #[test]
    fn a_copy_is_made_installed_and_undone() {
        if !crate::android_native::link::available() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let there = dir.path().join("phone");
        let (app, obb) = (
            there.join("app"),
            there.join("sdcard/Android/obb/com.example.unreal"),
        );
        fs::create_dir_all(&app).unwrap();
        fs::create_dir_all(&obb).unwrap();
        fs::write(obb.join("main.1.com.example.unreal.obb"), b"data").unwrap();
        let manifest = axml::unreal_sample(false, &[]);
        apk(&app.join("base.apk"), &[("AndroidManifest.xml", &manifest)]);
        let split = axml::sample(true, "com.example.unreal", true);
        let library = ("lib/arm64-v8a/libUnreal.so", &b"\x7fELF original"[..]);
        let name = "split_config.arm64_v8a.apk";
        apk(&app.join(name), &[("AndroidManifest.xml", &split), library]);
        // Android refuses the first installation, and then takes the APKs.
        let script = format!(
            "R='{}'; case $1 in
             pull) cp \"$2\" \"$3\";;
             push) cp \"$2\" \"$R$3\";;
             shell) shift 2; eval \"$(echo \"$1\" | sed \"s|/sdcard|$R/sdcard|g\")\" | sed \"s|$R/sdcard|/sdcard|g\";;
             install-multiple) if [ -f $R/other ]; then echo 'Failure [INSTALL_FAILED_UPDATE_INCOMPATIBLE: x]'; else cp \"$3\" $R/new.apk; cp \"$4\" $R/new2.apk; fi;;
             esac",
            there.display()
        );
        let device = stand_in(dir.path(), &script);
        let paths = [app.join("base.apk"), app.join(name)];
        let game = Installed {
            package: "com.example.unreal".into(),
            version: "1".into(),
            apks: paths
                .iter()
                .map(|p| p.to_str().unwrap().to_owned())
                .collect(),
            abi: "arm64-v8a".into(),
            running: false,
            unreal: inspector::inspect(&paths).map(|report| report.unreal.unwrap()),
        };
        // In adb's place, the phone's folder is part of the names.
        let copies = Copies::new(&dir.path().join("here"), "192.168.0.2:5555");
        assert!(copies.phone.ends_with("192_168_0_2_5555"));
        let progress = AtomicU64::new(0);
        fs::rename(&obb, there.join("later")).unwrap();
        let job = copies.make(&device, &game, &progress).unwrap();
        assert!(progress.load(Ordering::Relaxed) > 0);
        assert_eq!(copies.waiting(&game.package), Some(job.clone()));
        assert_eq!(copies.token(&game.package), None);
        let patched = inspector::inspect(&job.files).unwrap().unreal.unwrap();
        assert!(patched.patched);
        fs::write(there.join("other"), b"").unwrap();
        assert!(
            copies
                .install(&device, &job)
                .unwrap_err()
                .contains("yourself")
        );
        // Nothing is lost, so it can be tried again.
        assert_eq!(copies.waiting(&game.package), Some(job.clone()));
        fs::remove_file(there.join("other")).unwrap();
        let data = copies
            .kept(&game.package)
            .join("obb/main.1.com.example.unreal.obb");
        fs::write(&data, b"data").unwrap();
        fs::create_dir_all(there.join("sdcard/Android/obb")).unwrap();
        copies.install(&device, &job).unwrap();
        assert_eq!(
            fs::read(obb.join("main.1.com.example.unreal.obb")).unwrap(),
            b"data"
        );
        assert!(copies.token(&game.package).is_some());
        assert_eq!(copies.waiting(&game.package), None);
        let original = copies.original(&game.package).unwrap();
        assert_eq!(original.files.len(), 2);
        copies.install(&device, &original).unwrap();
        assert_eq!(
            fs::read(there.join("new.apk")).unwrap(),
            fs::read(&paths[0]).unwrap()
        );
        assert_eq!(
            fs::read(there.join("new2.apk")).unwrap(),
            fs::read(&paths[1]).unwrap()
        );
        assert_eq!(copies.token(&game.package), None);
        assert!(copies.original(&game.package).is_some());
    }

    #[test]
    fn names_from_the_phone_stay_in_their_folder() {
        assert_eq!(
            name("/data/app/x/split_config.en.apk").unwrap(),
            "split_config.en.apk"
        );
        assert!(name("/data/app/..").is_err());
        assert!(name("/data/app/a\\b.apk").is_err());
        assert!(name("").is_err());
    }
}
