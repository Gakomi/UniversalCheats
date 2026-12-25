//! Reversible APK changes, signed with APK Signature Scheme v2.
//!
//! The original entries stay at their offsets. New and replaced files go after
//! them, followed by a new directory. Native libraries keep their alignment,
//! and the original APK is the unchanged beginning plus a small saved tail.
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::File,
    io::{BufWriter, Read, Seek, SeekFrom, Write},
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

const CHUNK: usize = 1024 * 1024;
const BLOCK_MAGIC: &[u8; 16] = b"APK Sig Block 42";
const V2: u32 = 0x7109_871a;
const ECDSA_SHA256: u32 = 0x0201;

type Result<T> = std::result::Result<T, String>;

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

pub struct Signer<'a> {
    pub certificate: Vec<u8>,
    pub public_key: Vec<u8>,
    /// SHA-256 with ECDSA, as a DER signature.
    pub sign: &'a dyn Fn(&[u8]) -> Result<Vec<u8>>,
}

/// What is needed to get the original back from a patched APK.
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Original {
    pub kept: u64,
    pub sha256: String,
}

struct Layout {
    /// End of the last file, before a signing block.
    content: u64,
    entries: Vec<(String, Vec<u8>)>,
    len: u64,
}

fn layout(file: &mut File) -> Result<Layout> {
    let bad = || "Unsupported or damaged APK.".to_string();
    let len = file.seek(SeekFrom::End(0)).map_err(text)?;
    let mut tail = vec![0; len.min(65_557) as usize];
    file.seek(SeekFrom::Start(len - tail.len() as u64))
        .and_then(|_| file.read_exact(&mut tail))
        .map_err(text)?;
    let int = |at: usize| u32::from_le_bytes(tail[at..at + 4].try_into().unwrap());
    let end = (0..tail.len().saturating_sub(21))
        .rev()
        .find(|&i| {
            tail[i..].starts_with(b"PK\x05\x06")
                && i + 22 + usize::from(u16::from_le_bytes([tail[i + 20], tail[i + 21]]))
                    == tail.len()
        })
        .ok_or_else(bad)?;
    let (size, start) = (u64::from(int(end + 12)), u64::from(int(end + 16)));
    // Android does not install ZIP64 archives either.
    if start == u64::from(u32::MAX) || start + size != len - (tail.len() - end) as u64 {
        return Err(bad());
    }
    let mut directory = vec![0; size as usize];
    file.seek(SeekFrom::Start(start))
        .and_then(|_| file.read_exact(&mut directory))
        .map_err(text)?;
    let mut entries = Vec::new();
    let mut rest = &directory[..];
    while !rest.is_empty() {
        let head = rest
            .get(..46)
            .filter(|h| h.starts_with(b"PK\x01\x02"))
            .ok_or_else(bad)?;
        let part = |at: usize| usize::from(u16::from_le_bytes([head[at], head[at + 1]]));
        let name = part(28);
        let record = 46 + name + part(30) + part(32);
        let raw = rest.get(..record).ok_or_else(bad)?;
        entries.push((
            String::from_utf8_lossy(&raw[46..46 + name]).into_owned(),
            raw.to_vec(),
        ));
        rest = &rest[record..];
    }
    let mut content = start;
    if start >= 32 {
        let mut foot = [0; 24];
        file.seek(SeekFrom::Start(start - 24))
            .and_then(|_| file.read_exact(&mut foot))
            .map_err(text)?;
        if foot[8..] == *BLOCK_MAGIC {
            let size = u64::from_le_bytes(foot[..8].try_into().unwrap());
            content = size
                .checked_add(8)
                .and_then(|s| start.checked_sub(s))
                .ok_or_else(bad)?;
        }
    }
    Ok(Layout {
        content,
        entries,
        len,
    })
}

fn signature_file(name: &str) -> bool {
    name.strip_prefix("META-INF/").is_some_and(|n| {
        !n.contains('/')
            && (n == "MANIFEST.MF"
                || [".SF", ".RSA", ".DSA", ".EC"]
                    .iter()
                    .any(|end| n.to_ascii_uppercase().ends_with(end)))
    })
}

/// Hash in the 1 MiB chunks of the signature scheme.
#[derive(Default)]
struct Chunks {
    digests: Vec<u8>,
    count: u32,
    pending: Vec<u8>,
}

impl Chunks {
    fn update(&mut self, mut data: &[u8]) {
        while !data.is_empty() {
            let take = data.len().min(CHUNK - self.pending.len());
            self.pending.extend(&data[..take]);
            data = &data[take..];
            if self.pending.len() == CHUNK {
                self.section();
            }
        }
    }

    /// Chunks never span the archive's sections.
    fn section(&mut self) {
        if self.pending.is_empty() {
            return;
        }
        let mut sha = Sha256::new();
        sha.update([0xa5]);
        sha.update((self.pending.len() as u32).to_le_bytes());
        sha.update(&self.pending);
        self.digests.extend(sha.finalize());
        self.count += 1;
        self.pending.clear();
    }

    fn finish(mut self) -> Vec<u8> {
        self.section();
        let mut sha = Sha256::new();
        sha.update([0x5a]);
        sha.update(self.count.to_le_bytes());
        sha.update(&self.digests);
        sha.finalize().to_vec()
    }
}

fn prefixed(parts: &[&[u8]]) -> Vec<u8> {
    let len: usize = parts.iter().map(|p| p.len()).sum();
    let mut out = (len as u32).to_le_bytes().to_vec();
    out.extend(parts.concat());
    out
}

fn signing_block(digest: &[u8], signer: &Signer) -> Result<Vec<u8>> {
    let algorithm = ECDSA_SHA256.to_le_bytes();
    let signed = [
        prefixed(&[&prefixed(&[&algorithm, &prefixed(&[digest])])]),
        prefixed(&[&prefixed(&[&signer.certificate])]),
        prefixed(&[]),
    ]
    .concat();
    let signature = (signer.sign)(&signed)?;
    let block = prefixed(&[
        &prefixed(&[&signed]),
        &prefixed(&[&prefixed(&[&algorithm, &prefixed(&[&signature])])]),
        &prefixed(&[&signer.public_key]),
    ]);
    let value = prefixed(&[&block]);
    let size = (8 + 4 + value.len() + 8 + 16) as u64;
    let mut out = size.to_le_bytes().to_vec();
    out.extend((4 + value.len() as u64).to_le_bytes());
    out.extend(V2.to_le_bytes());
    out.extend(value);
    out.extend(size.to_le_bytes());
    out.extend(BLOCK_MAGIC);
    Ok(out)
}

/// A stored entry whose data starts at a multiple of four, or of the largest
/// page size for libraries, which Android can map without extracting them.
fn entry(offset: u64, name: &str, data: &[u8]) -> Result<(Vec<u8>, Vec<u8>)> {
    let offset = u32::try_from(offset).map_err(|_| "The APK is too large to patch.")?;
    let size = u32::try_from(data.len()).map_err(text)?;
    let mut crc = flate2::Crc::new();
    crc.update(data);
    let mut common = Vec::new();
    // Version, UTF-8 names, stored, 1980-01-01.
    for value in [20u16, 0x0800, 0, 0, 0x21] {
        common.extend(value.to_le_bytes());
    }
    for value in [crc.sum(), size, size] {
        common.extend(value.to_le_bytes());
    }
    common.extend((name.len() as u16).to_le_bytes());
    let mut local = b"PK\x03\x04".to_vec();
    local.extend(&common);
    // The extra field Android's own tools use for alignment.
    let unpadded = offset as usize + 30 + name.len() + 6;
    let alignment = if name.ends_with(".so") { 16_384u16 } else { 4 };
    let padding = unpadded.next_multiple_of(alignment.into()) - unpadded;
    local.extend((6 + padding as u16).to_le_bytes());
    local.extend(name.as_bytes());
    local.extend(0xd935u16.to_le_bytes());
    local.extend((2 + padding as u16).to_le_bytes());
    local.extend(alignment.to_le_bytes());
    local.resize(local.len() + padding, 0);
    local.extend(data);
    let mut central = b"PK\x01\x02".to_vec();
    central.extend(20u16.to_le_bytes());
    central.extend(&common);
    central.extend([0; 12]);
    central.extend(offset.to_le_bytes());
    central.extend(name.as_bytes());
    Ok((local, central))
}

/// Write a signed copy of `source` with `files` added or replaced. The rest
/// of the original goes to `tail`. Without `files` the APK is only signed.
pub fn patch(
    source: &Path,
    target: &Path,
    tail: &Path,
    files: &[(String, Vec<u8>)],
    signer: &Signer,
    progress: &AtomicU64,
) -> Result<Original> {
    let mut input = File::open(source).map_err(text)?;
    let layout = layout(&mut input)?;
    let changed: HashSet<&str> = files.iter().map(|(name, _)| name.as_str()).collect();
    let mut seen = HashSet::new();
    if let Some((name, _)) = layout
        .entries
        .iter()
        .find(|(name, _)| !seen.insert(name) && changed.contains(name.as_str()))
    {
        return Err(format!("Unsupported APK: {name} exists twice."));
    }
    let mut out = BufWriter::new(File::create(target).map_err(text)?);
    let (mut chunks, mut original) = (Chunks::default(), Sha256::new());
    let mut buffer = vec![0; 256 * 1024];
    let mut left = layout.content;
    input.seek(SeekFrom::Start(0)).map_err(text)?;
    while left > 0 {
        let part = &mut buffer[..left.min(256 * 1024) as usize];
        input.read_exact(part).map_err(text)?;
        out.write_all(part).map_err(text)?;
        chunks.update(part);
        original.update(&*part);
        left -= part.len() as u64;
        progress.fetch_add(part.len() as u64, Ordering::Relaxed);
    }
    let mut rest = Vec::new();
    input.read_to_end(&mut rest).map_err(text)?;
    if layout.content + rest.len() as u64 != layout.len {
        return Err("The APK changed while it was read. Try again.".into());
    }
    original.update(&rest);
    std::fs::write(tail, &rest).map_err(text)?;
    let mut directory = Vec::new();
    let mut count = 0u32;
    for (name, raw) in &layout.entries {
        if !signature_file(name) && !changed.contains(name.as_str()) {
            directory.extend(raw);
            count += 1;
        }
    }
    let mut offset = layout.content;
    for (name, data) in files {
        let (local, central) = entry(offset, name, data)?;
        out.write_all(&local).map_err(text)?;
        chunks.update(&local);
        offset += local.len() as u64;
        directory.extend(central);
        count += 1;
    }
    chunks.section();
    chunks.update(&directory);
    chunks.section();
    let count = u16::try_from(count).map_err(|_| "Unsupported APK: too many files.")?;
    let end = |start: u64| -> Result<Vec<u8>> {
        let start = u32::try_from(start).map_err(|_| "The APK is too large to patch.")?;
        let mut end = b"PK\x05\x06\0\0\0\0".to_vec();
        end.extend(count.to_le_bytes());
        end.extend(count.to_le_bytes());
        end.extend((directory.len() as u32).to_le_bytes());
        end.extend(start.to_le_bytes());
        end.extend([0, 0]);
        Ok(end)
    };
    // The digest covers the directory offset without the signing block.
    chunks.update(&end(offset)?);
    let block = signing_block(&chunks.finish(), signer)?;
    let start = offset + block.len() as u64;
    for part in [&block, &directory, &end(start)?] {
        out.write_all(part).map_err(text)?;
    }
    let file = out.into_inner().map_err(text)?;
    file.sync_all().map_err(text)?;
    Ok(Original {
        kept: layout.content,
        sha256: hex(original),
    })
}

fn hex(sha: Sha256) -> String {
    sha.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(any(target_os = "android", test))]
/// Rebuild the original APK, byte for byte, from a patched one.
pub fn restore(
    patched: &Path,
    target: &Path,
    tail: &Path,
    original: &Original,
    progress: &AtomicU64,
) -> Result<()> {
    let mut input = File::open(patched).map_err(text)?.take(original.kept);
    let mut out = BufWriter::new(File::create(target).map_err(text)?);
    let mut sha = Sha256::new();
    let mut buffer = vec![0; 256 * 1024];
    loop {
        let n = input.read(&mut buffer).map_err(text)?;
        if n == 0 {
            break;
        }
        out.write_all(&buffer[..n]).map_err(text)?;
        sha.update(&buffer[..n]);
        progress.fetch_add(n as u64, Ordering::Relaxed);
    }
    let rest = std::fs::read(tail).map_err(|e| format!("Saved APK data is missing: {e}"))?;
    out.write_all(&rest).map_err(text)?;
    sha.update(&rest);
    out.into_inner().map_err(text)?.sync_all().map_err(text)?;
    if hex(sha) != original.sha256 {
        let _ = std::fs::remove_file(target);
        return Err("The installed game does not match its saved original.".into());
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::{fs, process::Command};

    pub fn apk(path: &Path, files: &[(&str, &[u8])]) {
        let mut zip = zip::ZipWriter::new(File::create(path).unwrap());
        for (i, (name, data)) in files.iter().enumerate() {
            let method = if i % 2 == 0 {
                zip::CompressionMethod::Stored
            } else {
                zip::CompressionMethod::Deflated
            };
            let options = zip::write::SimpleFileOptions::default().compression_method(method);
            zip.start_file(*name, options).unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap();
    }

    pub fn read(path: &Path, name: &str) -> Vec<u8> {
        let mut zip = zip::ZipArchive::new(File::open(path).unwrap()).unwrap();
        let mut out = Vec::new();
        zip.by_name(name).unwrap().read_to_end(&mut out).unwrap();
        out
    }

    pub fn unsigned() -> Signer<'static> {
        Signer {
            certificate: b"certificate".to_vec(),
            public_key: b"key".to_vec(),
            sign: &|data| Ok(Sha256::digest(data).to_vec()),
        }
    }

    #[test]
    fn original_returns_byte_for_byte() {
        let dir = tempfile::tempdir().unwrap();
        let path = |name: &str| dir.path().join(name);
        let big = vec![7; CHUNK * 2 + 5];
        apk(
            &path("game.apk"),
            &[
                ("AndroidManifest.xml", b"old"),
                ("assets/data", &big),
                ("META-INF/CERT.RSA", b"signature"),
                ("META-INF/services/keep", b"kept"),
            ],
        );
        let source = fs::read(path("game.apk")).unwrap();
        let files = [
            ("AndroidManifest.xml".to_string(), b"new".to_vec()),
            ("assets/bridge".to_string(), b"bridge".to_vec()),
            ("lib/arm64-v8a/a.so".to_string(), b"library".to_vec()),
        ];
        let progress = AtomicU64::new(0);
        let run = |from: &str, to: &str| {
            patch(
                &path(from),
                &path(to),
                &path(&format!("{to}.tail")),
                &files,
                &unsigned(),
                &progress,
            )
            .unwrap()
        };
        let original = run("game.apk", "patched.apk");
        assert_eq!(progress.load(Ordering::Relaxed), original.kept);
        assert_eq!(read(&path("patched.apk"), "AndroidManifest.xml"), b"new");
        assert_eq!(read(&path("patched.apk"), "assets/bridge"), b"bridge");
        assert_eq!(read(&path("patched.apk"), "assets/data"), big);
        let mut zip = zip::ZipArchive::new(File::open(path("patched.apk")).unwrap()).unwrap();
        assert!(zip.by_name("META-INF/CERT.RSA").is_err());
        assert!(zip.by_name("META-INF/services/keep").is_ok());
        for (name, alignment) in [("assets/bridge", 4), ("lib/arm64-v8a/a.so", 16_384)] {
            let start = zip.by_name(name).unwrap().data_start().unwrap();
            assert_eq!(start % alignment, 0, "{name}");
        }
        let back = |tail: &str, original: &Original| {
            restore(
                &path("patched.apk"),
                &path("back.apk"),
                &path(tail),
                original,
                &progress,
            )
        };
        back("patched.apk.tail", &original).unwrap();
        assert_eq!(fs::read(path("back.apk")).unwrap(), source);
        // A signed APK, whose signing block belongs to the tail.
        let again = run("patched.apk", "twice.apk");
        assert_eq!(read(&path("twice.apk"), "assets/bridge"), b"bridge");
        assert!(again.kept < fs::metadata(path("patched.apk")).unwrap().len());
        fs::write(path("wrong"), b"other").unwrap();
        assert!(back("wrong", &original).is_err() && !path("back.apk").exists());
        fs::write(path("broken.apk"), &source[..source.len() - 9]).unwrap();
        assert!(layout(&mut File::open(path("broken.apk")).unwrap()).is_err());
    }

    /// Run `openssl` with DER output and optional input.
    fn openssl(dir: &Path, args: &[&str]) -> Vec<u8> {
        let out = Command::new("openssl")
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    }

    /// Patch `source` with a throwaway key, which stays in `dir` for other
    /// parts of the same app.
    pub fn sign_with_openssl(
        dir: &Path,
        source: &Path,
        target: &Path,
        files: &[(String, Vec<u8>)],
    ) -> Original {
        if !dir.join("key.pem").exists() {
            let new = "req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -keyout key.pem -out cert.pem -subj /CN=Test -days 99";
            openssl(dir, &new.split(' ').collect::<Vec<_>>());
        }
        let sign = |data: &[u8]| {
            fs::write(dir.join("data"), data).unwrap();
            Ok(openssl(
                dir,
                &["dgst", "-sha256", "-sign", "key.pem", "data"],
            ))
        };
        let signer = Signer {
            certificate: openssl(dir, &["x509", "-in", "cert.pem", "-outform", "DER"]),
            public_key: openssl(
                dir,
                &["pkey", "-in", "key.pem", "-pubout", "-outform", "DER"],
            ),
            sign: &sign,
        };
        let progress = AtomicU64::new(0);
        patch(source, target, &dir.join("tail"), files, &signer, &progress).unwrap()
    }

    #[test]
    #[ignore = "requires openssl, APKSIGNER and UNIVERSALCHEATS_APK pointing to any APK"]
    fn official_tool_accepts_the_signature() {
        let dir = tempfile::tempdir().unwrap();
        let source = std::path::PathBuf::from(std::env::var_os("UNIVERSALCHEATS_APK").unwrap());
        let target = dir.path().join("patched.apk");
        let files = [("assets/bridge".to_string(), vec![1; 100])];
        sign_with_openssl(dir.path(), &source, &target, &files);
        let out = Command::new(std::env::var_os("APKSIGNER").unwrap())
            .args(["verify", "-v", "--min-sdk-version", "30"])
            .arg(&target)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success(),
            "{text}{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            text.contains("v2 scheme (APK Signature Scheme v2): true"),
            "{text}"
        );
    }
}
