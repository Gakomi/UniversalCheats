//! Store WCPs intact: container managers need the original archive and profile.
use std::{
    fs::{self, File},
    io::{self, BufReader, Read, Write},
    path::{Path, PathBuf},
};

const LIMIT: u64 = 512 << 20;
pub const PACKAGES: [&str; 4] = [
    "proton-11.0-3-x86_64.wcp",
    "proton-11.0-3-arm64ec.wcp",
    "proton-wine-11.0-3-x86_64.wcp.xz",
    "proton-wine-11.0-3-arm64ec.wcp.xz",
];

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
        if dir.join("bin/wineserver").is_file()
            && ["bin/wine", "bin/wine64"]
                .iter()
                .any(|p| dir.join(p).is_file())
        {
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

// Inspect the payload without ever materializing archive paths or symlinks.
fn validate(file: File, xz: bool) -> io::Result<()> {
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
            Some("bin/wineserver") => server = item.size() > 0,
            Some("bin/wine" | "bin/wine64") => wine = true,
            Some("profile.json") if item.size() < 65536 => {
                let info: serde_json::Value = serde_json::from_reader(&mut item)?;
                profile = matches!(info["type"].as_str(), Some("Wine" | "Proton"))
                    && info["versionName"].is_string();
            }
            _ => {}
        }
    }
    let mut stream = archive.into_inner();
    io::copy(&mut stream, &mut io::sink())?;
    if !profile || !server || !wine || stream.limit() == 0 {
        return Err(io::Error::other("Invalid or oversized Proton/Wine WCP"));
    }
    Ok(())
}

pub fn import(dir: &Path, source: &Path, download: bool) -> io::Result<PathBuf> {
    let name = source
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|_| package(source))
        .ok_or_else(|| io::Error::other("Select a .wcp or .wcp.xz"))?;
    fs::create_dir_all(dir)?;
    let dest = dir.join(name);
    if dest.exists() {
        return Err(io::Error::other("Already imported"));
    }
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    if download {
        if !PACKAGES.contains(&name) {
            return Err(io::Error::other("Unknown package"));
        }
        tokio::runtime::Builder::new_current_thread().enable_all().build()?.block_on(async {
            let url = format!("https://github.com/GameNative/proton-wine/releases/download/proton-11.0-3-20261222/{name}");
            let mut response = reqwest::get(url).await?.error_for_status()?;
            let mut total = 0;
            while let Some(chunk) = response.chunk().await? {
                total += chunk.len() as u64;
                if total > LIMIT {return Err("Download exceeds 512 MiB".into())}
                tmp.write_all(&chunk)?;
            }
            Ok::<_,Box<dyn std::error::Error+Send+Sync>>(())
        }).map_err(io::Error::other)?;
    } else if io::copy(&mut File::open(source)?.take(LIMIT + 1), &mut tmp)? > LIMIT {
        return Err(io::Error::other("Archive exceeds 512 MiB"));
    }
    validate(tmp.reopen()?, name.ends_with(".xz"))?;
    tmp.persist_noclobber(&dest)?;
    Ok(dest)
}

pub fn export(source: &Path, downloads: &Path) -> io::Result<PathBuf> {
    let dest = downloads.join(source.file_name().unwrap());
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
    fn scan_and_reject_invalid_imports() {
        let root = tempfile::tempdir().unwrap();
        let bin = root.path().join("Proton/bin");
        fs::create_dir_all(&bin).unwrap();
        for name in ["wine", "wineserver"] {
            File::create(bin.join(name)).unwrap();
        }
        for name in PACKAGES {
            let path = root.path().join(name);
            fs::write(&path, b"invalid").unwrap();
            assert!(import(&root.path().join("runners"), &path, false).is_err());
            assert!(export(&path, root.path()).is_err());
        }
        assert_eq!(discover(vec![root.path().into()]).len(), 5);
        assert_eq!(root.path().join("runners").read_dir().unwrap().count(), 0);
    }

    #[test]
    #[ignore = "requires local GameNative release assets in WCP_DIR"]
    fn real_packages() {
        let root = tempfile::tempdir().unwrap();
        let src = PathBuf::from(std::env::var_os("WCP_DIR").unwrap());
        for name in PACKAGES {
            import(root.path(), &src.join(name), false).unwrap();
        }
    }
}
