//! Restricted Ruby Marshal 4.8 reader for arrays of [id, name, zlib_source].
//! Only the compressed Main string is replaced; object and symbol indexes stay intact.
use flate2::{Compression, Decompress, FlushDecompress, Status, write::ZlibEncoder};
use std::io::{self, Write};

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "Unsupported or damaged RGSS Scripts file.",
    )
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> io::Result<&'a [u8]> {
        let (data, rest) = self.0.split_at_checked(n).ok_or_else(invalid)?;
        self.0 = rest;
        Ok(data)
    }

    fn byte(&mut self) -> io::Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn length(&mut self) -> io::Result<usize> {
        match self.byte()? {
            0 => Ok(0),
            n @ 1..=4 => {
                let mut bytes = [0; 4];
                bytes[..n as usize].copy_from_slice(self.take(n as usize)?);
                Ok(u32::from_le_bytes(bytes) as usize)
            }
            n @ 6..=127 => Ok((n - 5) as usize),
            _ => Err(invalid()),
        }
    }

    fn id(&mut self) -> io::Result<()> {
        match self.byte()? {
            b'i' => {
                let n = self.byte()? as i8;
                if (-4..=4).contains(&n) {
                    self.take(n.unsigned_abs() as usize)?;
                }
            }
            b'l' => {
                self.byte()?;
                let words = self.length()?;
                self.take(words.checked_mul(2).ok_or_else(invalid)?)?;
            }
            _ => return Err(invalid()),
        }
        Ok(())
    }

    fn bytes(&mut self) -> io::Result<&'a [u8]> {
        let n = self.length()?;
        self.take(n)
    }

    // Ruby 1.9 can wrap strings with :E or :encoding metadata.
    fn string(&mut self) -> io::Result<(usize, usize, &'a [u8])> {
        let wrapped = self.0.first() == Some(&b'I');
        if wrapped {
            self.byte()?;
        }
        if self.byte()? != b'"' {
            return Err(invalid());
        }
        let remaining = self.0.len();
        let bytes = self.bytes()?;
        let tail = self.0.len();
        if wrapped {
            for _ in 0..self.length()? {
                match self.byte()? {
                    b':' => {
                        self.bytes()?;
                    }
                    b';' => {
                        self.length()?;
                    }
                    _ => return Err(invalid()),
                }
                match self.byte()? {
                    b'T' | b'F' => {}
                    b'"' => {
                        self.bytes()?;
                    }
                    b'@' => {
                        self.length()?;
                    }
                    _ => return Err(invalid()),
                }
            }
        }
        Ok((remaining, tail, bytes))
    }
}

fn put_length(out: &mut Vec<u8>, n: usize) {
    match n {
        0 => out.push(0),
        1..=122 => out.push(n as u8 + 5),
        _ => {
            let size = (usize::BITS - n.leading_zeros()).div_ceil(8) as usize;
            out.push(size as u8);
            out.extend_from_slice(&n.to_le_bytes()[..size]);
        }
    }
}

fn main_string(data: &[u8]) -> io::Result<(usize, usize, &[u8])> {
    let mut reader = Reader(data);
    if reader.take(3)? != b"\x04\x08[" {
        return Err(invalid());
    }
    let mut main = None;
    for _ in 0..reader.length()? {
        if reader.byte()? != b'[' || reader.length()? != 3 {
            return Err(invalid());
        }
        reader.id()?;
        let (_, _, name) = reader.string()?;
        let (remaining, tail, source) = reader.string()?;
        if name.trim_ascii().eq_ignore_ascii_case(b"main") {
            if main.is_some() {
                return Err(io::Error::other("Multiple RGSS Main scripts found."));
            }
            main = Some((data.len() - remaining, data.len() - tail, source));
        }
    }
    if !reader.0.is_empty() {
        return Err(invalid());
    }
    main.ok_or_else(|| io::Error::other("No standard RGSS Main script found."))
}

fn decompress(compressed: &[u8]) -> io::Result<Vec<u8>> {
    let mut decoder = Decompress::new(true);
    const LIMIT: usize = 4 * 1024 * 1024;
    let mut main = Vec::with_capacity(LIMIT + 1);
    let status = decoder.decompress_vec(compressed, &mut main, FlushDecompress::Finish)?;
    if status != Status::StreamEnd
        || main.is_empty()
        || main.len() > LIMIT
        || decoder.total_in() != compressed.len() as u64
    {
        return Err(invalid());
    }
    Ok(main)
}

pub(super) fn bridge_token(data: &[u8]) -> Option<String> {
    let (_, _, compressed) = main_string(data).ok()?;
    let main = decompress(compressed).ok()?;
    let marker = b"  TOKEN = \"";
    let line = main
        .split(|&b| b == b'\n')
        .find_map(|line| line.strip_prefix(marker))?;
    let token = line.strip_suffix(b"\"")?;
    if token.len() > 128 {
        return None;
    }
    Some(std::str::from_utf8(token).ok()?.to_owned())
}

pub(super) fn patch(data: &[u8], ruby: &str) -> io::Result<Vec<u8>> {
    let (start, end, compressed) = main_string(data)?;
    let main = decompress(compressed)?;
    if main
        .windows(b"RpgmCheatsBridge".len())
        .any(|s| s == b"RpgmCheatsBridge")
    {
        return Err(io::Error::other("RGSS bridge already present."));
    }
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    // Preserve the BOM and leading magic comments (notably Ruby 1.9 encoding).
    let mut pos = if main.starts_with(b"\xef\xbb\xbf") {
        3
    } else {
        0
    };
    for line in main[pos..].split_inclusive(|c| *c == b'\n') {
        if !line.trim_ascii_start().starts_with(b"#") {
            break;
        }
        pos += line.len();
    }
    encoder.write_all(&main[..pos])?;
    writeln!(encoder, "\n{ruby}")?;
    encoder.write_all(&main[pos..])?;
    let packed = encoder.finish()?;
    let mut out = data[..start].to_vec();
    put_length(&mut out, packed.len());
    out.extend_from_slice(&packed);
    out.extend_from_slice(&data[end..]);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{bridges::rgss::Installation, detector};
    use flate2::read::ZlibDecoder;
    use std::{fs, io::Read};

    fn fixture(wrapped: bool) -> Vec<u8> {
        let mut bytes = b"\x04\x08[\x07".to_vec();
        for (i, name) in ["Other", "Main"].iter().enumerate() {
            bytes.extend_from_slice(b"[\x08i\x06");
            if wrapped {
                bytes.push(b'I');
            }
            bytes.push(b'"');
            put_length(&mut bytes, name.len());
            bytes.extend_from_slice(name.as_bytes());
            if wrapped {
                if i == 0 {
                    bytes.extend_from_slice(b"\x06:\x06ET");
                } else {
                    bytes.extend_from_slice(b"\x06;\0T");
                }
            }
            let mut writer = ZlibEncoder::new(Vec::new(), Compression::default());
            writer
                .write_all(b"# encoding: utf-8\nGraphics.update\n")
                .unwrap();
            let compressed = writer.finish().unwrap();
            bytes.push(b'"');
            put_length(&mut bytes, compressed.len());
            bytes.extend_from_slice(&compressed);
        }
        bytes
    }

    #[test]
    fn install_and_restore_all_generations() {
        for (ext, generation) in [("rxdata", 1), ("rvdata", 2), ("rvdata2", 3)] {
            let dir = tempfile::tempdir().unwrap();
            let folder = dir.path().join("Data");
            fs::create_dir(&folder).unwrap();
            let file = folder.join(format!("Scripts.{ext}"));
            let backup = folder.join(format!("Scripts.{ext}.rpgmcheats.bak"));
            let bytes = fixture(generation == 3);
            fs::write(&file, &bytes).unwrap();
            let mut game = detector::detect(dir.path()).unwrap();
            game.executable = Some(dir.path().join("Game.exe"));
            let installation = Installation::install(&game, "/test").unwrap();
            assert_eq!(fs::read(&backup).unwrap(), bytes);
            assert!(Installation::install(&game, "/other").is_err());
            let patched = fs::read(&file).unwrap();
            let (start, _, packed) = main_string(&patched).unwrap();
            assert_eq!(&bytes[..start], &patched[..start]);
            let mut main = String::new();
            ZlibDecoder::new(packed).read_to_string(&mut main).unwrap();
            assert!(main.starts_with("# encoding: utf-8\n"));
            assert!(main.contains(&format!("VERSION = {generation}")));
            assert!(main.contains("TOKEN = \"/test\""));
            assert!(main.ends_with("Graphics.update\n"));
            drop(installation);
            assert_eq!(fs::read(&file).unwrap(), bytes);
            assert!(!backup.exists());
            std::mem::forget(Installation::install(&game, "/stale").unwrap());
            crate::bridges::recovery::recover_if_needed(&game, false).unwrap();
            assert_eq!(fs::read(&file).unwrap(), bytes);
            assert!(!backup.exists());
            let mut installation = Installation::install(&game, "/test").unwrap();
            fs::write(&file, "user edits").unwrap();
            assert!(installation.restore().is_err());
            assert_eq!(fs::read(&backup).unwrap(), bytes);
            assert_eq!(fs::read(&file).unwrap(), b"user edits");
        }
    }

    #[test]
    fn reject_invalid_or_modified_scripts() {
        let bytes = fixture(true);
        for n in 0..bytes.len() {
            assert!(patch(&bytes[..n], "test").is_err());
        }
        let modified = patch(&bytes, "module RpgmCheatsBridge; end").unwrap();
        assert!(patch(&modified, "test").is_err());
        let mut damaged = bytes;
        *damaged.last_mut().unwrap() ^= 1;
        assert!(patch(&damaged, "test").is_err());
    }
}
