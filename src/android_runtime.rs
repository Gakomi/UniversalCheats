//! Official Android runtime releases. The Activity also checks the package and signer.
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Read, Write},
    path::Path,
    sync::atomic::{AtomicU8, Ordering},
    time::Duration,
};

const LIMIT: u64 = 1536 << 20;

fn digest(sha: Sha256) -> String {
    sha.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn asset<'a>(html: &'a str, repo: &str, tag: &str, prefix: &str) -> io::Result<(&'a str, &'a str)> {
    let base = format!("/{repo}/releases/download/{tag}/");
    let mut matches = html.split("</li>").filter_map(|row| {
        let link = row
            .split("href=\"")
            .skip(1)
            .filter_map(|s| s.split_once('"'))
            .map(|(link, _)| link)
            .find(|link| link.starts_with(&base))?;
        let name = link
            .strip_prefix(&base)?
            .strip_prefix(prefix)?
            .strip_suffix(".apk")?;
        if name.is_empty() || !name.bytes().all(|c| c.is_ascii_digit() || c == b'.') {
            return None;
        }
        let digest = row.split_once("sha256:")?.1.get(..64)?;
        digest
            .bytes()
            .all(|c| c.is_ascii_hexdigit())
            .then_some((link, digest))
    });
    let apk = matches
        .next()
        .ok_or_else(|| io::Error::other("Official APK or SHA-256 not found."))?;
    if matches.next().is_some() {
        return Err(io::Error::other("Multiple runtime APKs match."));
    }
    Ok(apk)
}

pub fn fetch(pkg: &str, cache: &Path, progress: &AtomicU8) -> io::Result<()> {
    let (repo, prefix) = match pkg {
        "app.gamenative" => ("utkarshdalal/GameNative", "gamenative-v"),
        "com.winlator.cmod" => ("coffincolors/winlator", "Winlator-Cmod-v"),
        "com.winlator" => ("brunodev85/winlator", "Winlator_"),
        _ => return Err(io::Error::other("Unknown runtime.")),
    };
    let dir = cache.join("runtimes");
    fs::create_dir_all(&dir)?;
    let dest = dir.join(format!("{pkg}.apk"));
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let client = reqwest::Client::builder()
                .user_agent("UniversalCheats-Runtime")
                .https_only(true)
                .connect_timeout(Duration::from_secs(20))
                .read_timeout(Duration::from_secs(90))
                .build()?;
            let releases = format!("https://github.com/{repo}/releases");
            let latest = client
                .get(format!("{releases}/latest"))
                .send()
                .await?
                .error_for_status()?;
            let tag = latest
                .url()
                .as_str()
                .strip_prefix(&format!("{releases}/tag/"))
                .filter(|s| {
                    !s.is_empty()
                        && s.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                })
                .ok_or("Unexpected runtime release redirect.")?;
            let html = client
                .get(format!("{releases}/expanded_assets/{tag}"))
                .send()
                .await?
                .error_for_status()?
                .bytes()
                .await?;
            let (link, expected) = asset(std::str::from_utf8(&html)?, repo, tag, prefix)?;
            if let Ok(mut file) = fs::File::open(&dest)
                && file.metadata()?.len() <= LIMIT
            {
                let mut sha = Sha256::new();
                let mut buf = vec![0; 128 * 1024];
                loop {
                    let n = file.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    sha.update(&buf[..n]);
                }
                if digest(sha) == expected {
                    progress.store(100, Ordering::Relaxed);
                    return Ok(());
                }
            }
            let mut response = client
                .get(format!("https://github.com{link}"))
                .send()
                .await?
                .error_for_status()?;
            let size = response
                .content_length()
                .filter(|n| (4..=LIMIT).contains(n))
                .ok_or("Invalid runtime APK size.")?;
            let mut file = tempfile::NamedTempFile::new_in(&dir)?;
            let mut sha = Sha256::new();
            let mut total = 0;
            while let Some(chunk) = response.chunk().await? {
                total += chunk.len() as u64;
                if total > size {
                    return Err("Runtime APK exceeds expected size.".into());
                }
                file.write_all(&chunk)?;
                sha.update(&chunk);
                progress.store((total * 99 / size) as u8, Ordering::Relaxed);
            }
            if total != size || digest(sha) != expected {
                return Err("Runtime APK checksum mismatch.".into());
            }
            file.persist(dest)?;
            progress.store(100, Ordering::Relaxed);
            Ok::<(), Box<dyn std::error::Error + Send + Sync>>(())
        })
        .map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_standard_apk_from_expected_release() {
        let row = |name: &str| {
            format!(
                "<li><a href=\"/owner/repo/releases/download/v1/{name}.apk\">sha256:{}</li>",
                "a".repeat(64)
            )
        };
        let html = row("gamenative-v1-legacy-xr") + &row("gamenative-v1");
        assert!(
            asset(&html, "owner/repo", "v1", "gamenative-v")
                .unwrap()
                .0
                .ends_with("v1.apk")
        );
        assert!(asset(&html, "other/repo", "v1", "gamenative-v").is_err());
        assert!(asset(&html, "owner/repo", "v2", "gamenative-v").is_err());
        assert!(
            asset(
                &row("gamenative-v1-legacy-xr"),
                "owner/repo",
                "v1",
                "gamenative-v"
            )
            .is_err()
        );
    }

    #[test]
    #[ignore = "downloads official Android APKs or verifies cached copies in RUNTIME_CACHE"]
    fn official_apks() {
        let cache = std::env::var_os("RUNTIME_CACHE").unwrap();
        for pkg in ["app.gamenative", "com.winlator.cmod", "com.winlator"] {
            let progress = AtomicU8::default();
            fetch(pkg, Path::new(&cache), &progress).unwrap();
            assert_eq!(progress.load(Ordering::Relaxed), 100);
        }
    }
}
