//! Keep the original WCP for import. Only unpack checksum-pinned releases.
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, BufReader, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU8, Ordering},
};

const LIMIT: u64 = 512 << 20;

/// Cmod reads the Wine path from a desktop entry, then unescapes it.
/// Only infer the standard Download -> D: mapping.
pub fn shortcut(downloads: &Path, exe: &Path) -> io::Result<tempfile::NamedTempFile> {
    let exe = exe.canonicalize()?;
    let relative=exe.strip_prefix(downloads.canonicalize()?)
        .map_err(|_|io::Error::other("For automatic Cmod launch put the game in Download (D:), or supply ID:/path/to/game.desktop."))?;
    let path = relative
        .to_str()
        .filter(|s| {
            s.to_ascii_lowercase().ends_with(".exe")
                && !s.contains("wine ")
                && s.chars()
                    .all(|c| c.is_alphanumeric() || " /._-()[]".contains(c))
        })
        .ok_or_else(|| {
            io::Error::other("Use an existing Cmod shortcut for this executable path.")
        })?;
    let mut file = tempfile::Builder::new()
        .prefix("UniversalCheats-")
        .suffix(".desktop")
        .tempfile_in(downloads)?;
    let windows = path.replace('/', r"\\").replace(' ', r"\ ");
    writeln!(
        file,
        "[Desktop Entry]\nType=Application\nName=UniversalCheats\nExec=wine D:\\\\{windows}"
    )?;
    Ok(file)
}
pub struct Package {
    pub name: &'static str,
    tag: &'static str,
    digest: &'static str,
}
const CURRENT: &str = "proton-11.0-3-20261229";
const PREVIOUS: &str = "proton-11.0-2-20261120";
pub const PACKAGES: &[Package] = &[
    Package {
        name: "proton-11.0-3-arm64ec.wcp",
        tag: CURRENT,
        digest: "2c4ac9a76fea23798b531db64ba3bfab97496afbc8e83af296a56847b5c2b9bc",
    },
    Package {
        name: "proton-11.0-3-x86_64.wcp",
        tag: CURRENT,
        digest: "e9ed00982759bf91a2d1a5f2c44bd19f3362bfd7fb9022d33935591cfedb178a",
    },
    Package {
        name: "proton-wine-11.0-3-arm64ec.wcp.xz",
        tag: CURRENT,
        digest: "c66610a38bbf9445756fa5352f99b4ba60c785bac923ec0bfc227e997d672b77",
    },
    Package {
        name: "proton-wine-11.0-3-x86_64.wcp.xz",
        tag: CURRENT,
        digest: "aef2dde1d2af22801bcff09d0df66505543d89d2a13e564e11a203d1b09ab542",
    },
    Package {
        name: "proton-11.0-2-arm64ec.wcp",
        tag: PREVIOUS,
        digest: "9cda61b7e0688a60219a64d0a22a92d88097470d2a959129d9083678306f5ae8",
    },
    Package {
        name: "proton-11.0-2-x86_64.wcp",
        tag: PREVIOUS,
        digest: "e283ff362517b0d52e0f3f906ecbd0997759112d54bde4cb80087ea5ce2fbe68",
    },
    Package {
        name: "proton-wine-11.0-2-arm64ec.wcp.xz",
        tag: PREVIOUS,
        digest: "3da4c1aa17f41746ef2ab4d452abf44e1f600000df028adbfc368789db27edc5",
    },
    Package {
        name: "proton-wine-11.0-2-x86_64.wcp.xz",
        tag: PREVIOUS,
        digest: "649b2b0f837f5a6be35e1a98d478cbaa063f3ef2afb488925f03c31c40bf69f9",
    },
];

/// Earlier builds with the name of a current one. They stay usable, but a
/// download replaces them.
const EARLIER: &[&str] = &[
    // proton-11.0-3-20261222
    "56b5831eb0d6f9c7bc2c1cb1a3a5f0f96fde691f3c75ff9f44f3c712a5ea5571",
    "5eb34d33f20ac324a33aeb77eeb32175dcd47883af2fc247e1dd28e5407d5c92",
    "5786796626a91d4dae5ef13d915ae2dfc1cfd3dab4a3585db7d72e4ca2b1b92d",
    "ac566ddf4c4eb5755416f8be00ad4ce7de9e19b6bf971be6083e465b705c5836",
];

impl Package {
    fn accepts(&self, digest: &str, latest: bool) -> bool {
        digest == self.digest || (!latest && EARLIER.contains(&digest))
    }
}

pub fn installed(dir: &Path) -> bool {
    let binary = |name| {
        dir.join(name)
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() > 0)
    };
    binary("bin/wineserver") && (binary("bin/wine") || binary("bin/wine64"))
}

pub fn package(path: &Path) -> bool {
    path.file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.ends_with(".wcp") || s.ends_with(".wcp.xz"))
}

pub fn discover(roots: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut stack: Vec<_> = roots.into_iter().map(|p| (p, 0)).collect();
    let mut budget = 10000;
    stack.reverse();
    while let Some((dir, depth)) = stack.pop() {
        if installed(&dir) {
            found.push(dir);
            continue;
        }
        let Ok(entries) = dir.read_dir() else {
            continue;
        };
        for entry in entries.flatten() {
            if budget == 0 {
                return found;
            }
            budget -= 1;
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_file() && package(&entry.path()) {
                found.push(entry.path());
            } else if kind.is_dir() && depth < 6 {
                stack.push((entry.path(), depth + 1));
            }
        }
    }
    found.sort();
    found.dedup();
    found
}

fn validate(file: File, xz: bool, extract: Option<&Path>) -> io::Result<()> {
    let input = BufReader::new(file);
    let reader: Box<dyn Read> = if xz {
        Box::new(lzma_rust2::XzReader::new(input, false))
    } else {
        Box::new(ruzstd::decoding::StreamingDecoder::new(input).map_err(io::Error::other)?)
    };
    let mut archive = tar::Archive::new(reader.take(2u64 << 30));
    let (mut profile, mut server, mut wine) = (false, false, false);
    for item in archive.entries()? {
        let mut item = item?;
        let path = item.path()?.into_owned();
        let path = path.strip_prefix(".").unwrap_or(&path);
        match path.to_str() {
            Some("bin/wineserver") => {
                server = item.header().entry_type().is_file() && item.size() > 0
            }
            Some("bin/wine" | "bin/wine64") => {
                wine = item.header().entry_type().is_symlink()
                    || (item.header().entry_type().is_file() && item.size() > 0)
            }
            Some("profile.json") if item.size() < 65536 => {
                let mut bytes = vec![];
                item.read_to_end(&mut bytes)?;
                let info: serde_json::Value = serde_json::from_slice(&bytes)?;
                profile = matches!(info["type"].as_str(), Some("Wine" | "Proton"))
                    && info["versionName"].is_string();
                if let Some(dir) = extract {
                    fs::write(dir.join("profile.json"), bytes)?;
                }
                continue;
            }
            _ => {}
        }
        if let Some(dir) = extract
            && !item.unpack_in(dir)?
        {
            return Err(io::Error::other("Unsafe runner path."));
        }
    }
    let mut stream = archive.into_inner();
    io::copy(&mut stream, &mut io::sink())?;
    if !profile || !server || !wine || stream.limit() == 0 || extract.is_some_and(|p| !installed(p))
    {
        return Err(io::Error::other("Invalid or oversized Proton/Wine WCP."));
    }
    Ok(())
}

fn hash(path: &Path) -> io::Result<String> {
    let mut sha = Sha256::new();
    let mut file = File::open(path)?;
    let mut buf = vec![0; 128 * 1024];
    if file.metadata()?.len() > LIMIT {
        return Err(io::Error::other("Oversized WCP."));
    }
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        sha.update(&buf[..n]);
    }
    Ok(sha.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

pub fn check(path: &Path) -> io::Result<()> {
    if installed(path) {
        return Ok(());
    }
    if !package(path) {
        return Err(io::Error::other("Missing Wine runner."));
    }
    if let Some(pkg) = PACKAGES.iter().find(|p| path.ends_with(p.name)) {
        if !pkg.accepts(&hash(path)?, false) {
            return Err(io::Error::other("Runner SHA-256 mismatch."));
        }
        return Ok(());
    }
    validate(
        File::open(path)?,
        path.extension().is_some_and(|e| e == "xz"),
        None,
    )
}

pub fn import(
    dir: &Path,
    source: &Path,
    download: bool,
    progress: &AtomicU8,
) -> io::Result<PathBuf> {
    let name = source
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|_| package(source))
        .ok_or_else(|| io::Error::other("Select a .wcp or .wcp.xz."))?;
    fs::create_dir_all(dir)?;
    let dest = dir.join(name);
    let pkg = PACKAGES.iter().find(|p| p.name == name);
    let cached = dest.exists()
        && match pkg {
            Some(pkg) => pkg.accepts(
                &hash(&dest)?,
                download || hash(source).is_ok_and(|h| h == pkg.digest),
            ),
            None => check(&dest).is_ok(),
        };
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    if cached {
        if pkg.is_none() && hash(source)? != hash(&dest)? {
            return Err(io::Error::other("Another package has this name."));
        }
    } else if download {
        let tag = pkg.ok_or_else(|| io::Error::other("Unknown package."))?.tag;
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(async {
                let url = format!(
                    "https://github.com/GameNative/proton-wine/releases/download/{tag}/{name}"
                );
                let mut response = reqwest::Client::builder()
                    .connect_timeout(std::time::Duration::from_secs(30))
                    .read_timeout(std::time::Duration::from_secs(90))
                    .build()?
                    .get(url)
                    .send()
                    .await?
                    .error_for_status()?;
                let length = response.content_length().unwrap_or(LIMIT).clamp(1, LIMIT);
                let mut total = 0;
                while let Some(chunk) = response.chunk().await? {
                    total += chunk.len() as u64;
                    if total > LIMIT {
                        return Err("Download exceeds 512 MiB.".into());
                    }
                    tmp.write_all(&chunk)?;
                    progress.store((total * 75 / length).min(75) as u8, Ordering::Relaxed);
                }
                Ok::<_, Box<dyn std::error::Error + Send + Sync>>(())
            })
            .map_err(io::Error::other)?;
    } else if io::copy(&mut File::open(source)?.take(LIMIT + 1), &mut tmp)? > LIMIT {
        return Err(io::Error::other("Archive exceeds 512 MiB."));
    }
    progress.store(76, Ordering::Relaxed);
    let archive = if cached { &dest } else { tmp.path() };
    if let Some(pkg) = pkg {
        if !cached && !pkg.accepts(&hash(archive)?, download) {
            return Err(io::Error::other("Runner SHA-256 mismatch."));
        }
        let unpacked = dir.join(format!("{name}.unpacked"));
        // Another build of the same name may be unpacked there.
        if !cached || !installed(&unpacked) {
            progress.store(82, Ordering::Relaxed);
            let stage = tempfile::tempdir_in(dir)?;
            validate(
                File::open(archive)?,
                name.ends_with(".xz"),
                Some(stage.path()),
            )?;
            if unpacked.exists() {
                fs::remove_dir_all(&unpacked)?
            }
            fs::rename(stage.path(), unpacked)?;
        }
    } else {
        validate(File::open(archive)?, name.ends_with(".xz"), None)?;
    }
    if !cached {
        tmp.persist(&dest)?;
    }
    progress.store(95, Ordering::Relaxed);
    Ok(dest)
}

pub fn export(source: &Path, downloads: &Path) -> io::Result<PathBuf> {
    fs::create_dir_all(downloads)?;
    let dest = downloads.join(source.file_name().unwrap());
    if dest.is_file() {
        let present = hash(&dest)?;
        if hash(source)? == present {
            return Ok(dest);
        }
        // Only our own copy of an earlier build may be replaced.
        if !EARLIER.contains(&present.as_str()) {
            return Err(io::Error::other(format!(
                "A different file exists at {}. Rename it before exporting.",
                dest.display()
            )));
        }
        fs::remove_file(&dest)?;
    }
    let mut file = File::create_new(&dest)?;
    if let Err(e) = File::open(source).and_then(|mut src| io::copy(&mut src, &mut file)) {
        let _ = fs::remove_file(&dest);
        return Err(e);
    }
    Ok(dest)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cmod_shortcut_is_scoped_and_temporary() {
        let root = tempfile::tempdir().unwrap();
        let downloads = root.path().join("Download");
        fs::create_dir_all(downloads.join("My Game")).unwrap();
        let exe = downloads.join("My Game/Game.exe");
        File::create(&exe).unwrap();
        let file = shortcut(&downloads, &exe).unwrap();
        let path = file.path().to_owned();
        assert!(
            fs::read_to_string(&path)
                .unwrap()
                .contains(r"Exec=wine D:\\My\ Game\\Game.exe")
        );
        drop(file);
        assert!(!path.exists());
        for bad in [
            "../Other.exe",
            "bad\nExec=other.exe",
            "bad\".exe",
            "not.txt",
        ] {
            let p = downloads.join(bad);
            File::create(&p).unwrap();
            assert!(shortcut(&downloads, &p).is_err());
        }
    }

    #[test]
    fn export_reuses_identical_files_and_preserves_conflicts() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("local.wcp");
        let downloads = root.path().join("Download");
        fs::write(&source, b"first").unwrap();
        let dest = export(&source, &downloads).unwrap();
        assert_eq!(export(&source, &downloads).unwrap(), dest);
        fs::write(&source, b"second").unwrap();
        assert!(export(&source, &downloads).is_err());
        assert_eq!(fs::read(dest).unwrap(), b"first");
    }

    #[test]
    fn earlier_builds_stay_usable_until_a_download() {
        let pkg = &PACKAGES[0];
        assert!(pkg.accepts(pkg.digest, true));
        assert!(pkg.accepts(EARLIER[0], false));
        assert!(!pkg.accepts(EARLIER[0], true));
        assert!(!pkg.accepts("other", false));
    }

    #[test]
    fn scan_and_reject_invalid_imports() {
        let root = tempfile::tempdir().unwrap();
        let bin = root.path().join("Proton/bin");
        fs::create_dir_all(&bin).unwrap();
        for name in ["wine", "wineserver"] {
            fs::write(bin.join(name), b"binary").unwrap();
        }
        for pkg in PACKAGES {
            let path = root.path().join(pkg.name);
            fs::write(&path, b"invalid").unwrap();
            assert!(
                import(
                    &root.path().join("runners"),
                    &path,
                    false,
                    &AtomicU8::default()
                )
                .is_err()
            );
            assert!(check(&path).is_err());
        }
        assert_eq!(discover(vec![root.path().into()]).len(), 1 + PACKAGES.len());
        assert_eq!(root.path().join("runners").read_dir().unwrap().count(), 0);
    }

    #[test]
    #[ignore = "downloads a GameNative release asset"]
    fn download_runner() {
        let root = tempfile::tempdir().unwrap();
        let progress = AtomicU8::default();
        let name = PACKAGES[1].name;
        let path = import(root.path(), Path::new(name), true, &progress).unwrap();
        assert_eq!(progress.load(Ordering::Relaxed), 95);
        assert!(installed(&root.path().join(format!("{name}.unpacked"))));
        check(&path).unwrap();
        export(&path, &root.path().join("Download")).unwrap();
    }

    #[test]
    #[ignore = "requires local GameNative release assets in WCP_DIR"]
    fn real_packages() {
        let root = tempfile::tempdir().unwrap();
        let src = PathBuf::from(std::env::var_os("WCP_DIR").unwrap());
        let mut count = 0;
        for pkg in PACKAGES.iter().filter(|p| src.join(p.name).exists()) {
            let p = import(
                root.path(),
                &src.join(pkg.name),
                false,
                &AtomicU8::default(),
            )
            .unwrap();
            assert!(installed(
                &root.path().join(format!("{}.unpacked", pkg.name))
            ));
            check(&p).unwrap();
            export(&p, &root.path().join("Download")).unwrap();
            count += 1;
        }
        assert!(count > 0);
    }
}
