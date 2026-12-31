//! Files from other projects which the app needs: loaders for Unity and Unreal
//! games, and models for translation. They come from a release of our own, so no
//! other server has to be up. `files/check.py` tells when there are newer ones.
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{self, Write},
    time::Duration,
};

const RELEASE: &str = "https://github.com/Gakomi/UniversalCheats/releases/download/files-1";
/// The name and checksum of every file in it.
const SUMS: &str = include_str!("../files/SHA256SUMS");

fn sum(name: &str) -> Option<&'static str> {
    let mut lines = SUMS.lines().filter_map(|line| line.split_once("  "));
    lines.find(|(_, own)| *own == name).map(|(sum, _)| sum)
}

pub fn hash(bytes: &[u8]) -> String {
    hex(Sha256::digest(bytes).as_slice())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Whether these are the contents of this file.
pub fn genuine(name: &str, bytes: &[u8]) -> bool {
    sum(name).is_some_and(|sum| sum == hash(bytes))
}

/// Writes a file to `to` and checks it. `progress` gets the number of bytes so
/// far, and of all if the server tells.
pub async fn download(
    name: &str,
    to: &mut File,
    mut progress: impl FnMut(u64, Option<u64>),
) -> io::Result<()> {
    let sum = sum(name).ok_or_else(|| io::Error::other(format!("Unknown file: {name}")))?;
    let mut response = reqwest::Client::builder()
        .user_agent("UniversalCheats")
        // No limit for the whole file, which can be large.
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(30))
        .build()
        .map_err(io::Error::other)?
        .get(format!("{RELEASE}/{name}"))
        .send()
        .await
        .and_then(|response| response.error_for_status())
        .map_err(io::Error::other)?;
    let total = response.content_length();
    let (mut done, mut sha) = (0, Sha256::new());
    while let Some(chunk) = response.chunk().await.map_err(io::Error::other)? {
        to.write_all(&chunk)?;
        sha.update(&chunk);
        done += chunk.len() as u64;
        progress(done, total);
    }
    if hex(sha.finalize().as_slice()) != sum {
        return Err(io::Error::other(format!(
            "{name} did not match its expected checksum."
        )));
    }
    to.sync_all()
}

#[test]
fn every_file_has_a_checksum() {
    for name in [
        "UE4SS_v4.0.0.zip",
        "ja-en.config.json",
        "ko-en.model.safetensors",
    ] {
        assert_eq!(sum(name).unwrap().len(), 64);
    }
    assert!(sum("other").is_none() && !genuine("UE4SS_v4.0.0.zip", b""));
}
