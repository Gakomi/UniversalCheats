//! Replaces one file inside an encrypted RGSS archive (`.rgssad`, `.rgss2a`,
//! `.rgss3a`). The game notes where each file lies as it starts, and may keep
//! running while the original is put back. So no other file moves: the new
//! contents are appended, and only the entry of the replaced file changes.

use std::io;

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "Unsupported or damaged RGSS archive.",
    )
}

fn next(key: u32) -> u32 {
    key.wrapping_mul(7).wrapping_add(3)
}

/// The same operation encrypts and decrypts the contents of a file.
fn crypt(data: &[u8], mut key: u32) -> Vec<u8> {
    let mut out = data.to_vec();
    for chunk in out.chunks_mut(4) {
        for (byte, mask) in chunk.iter_mut().zip(key.to_le_bytes()) {
            *byte ^= mask;
        }
        key = next(key);
    }
    out
}

fn number(data: &[u8], at: usize, key: u32) -> io::Result<u32> {
    let bytes = data.get(at..at + 4).ok_or_else(invalid)?;
    Ok(u32::from_le_bytes(bytes.try_into().unwrap()) ^ key)
}

fn same_name(stored: &[u8], wanted: &str) -> bool {
    let plain = |b: u8| if b == b'/' { b'\\' } else { b };
    stored.len() == wanted.len()
        && stored
            .iter()
            .zip(wanted.bytes())
            .all(|(&a, b)| plain(a).eq_ignore_ascii_case(&plain(b)))
}

struct Entry {
    offset: usize,
    size: usize,
    key: u32,
    /// Where the entry says where the file is, and the key of that place.
    at: usize,
    mask: u32,
    /// The last byte of the name, decrypted and as stored.
    last: (usize, u8),
}

/// The entry of `wanted`, and for the first version the key after all entries.
fn find(data: &[u8], wanted: &str) -> io::Result<(u8, Entry, u32)> {
    let version = match data.get(..8) {
        Some([b'R', b'G', b'S', b'S', b'A', b'D', 0, version @ (1 | 3)]) => *version,
        _ => return Err(invalid()),
    };
    let mut found = None;
    let mut key = 0xDEAD_CAFE;
    let mut at = 8;
    if version == 3 {
        key = number(data, 8, 0)?.wrapping_mul(9).wrapping_add(3);
        at = 12;
    }
    loop {
        let (start, mask) = (at, key);
        let (offset, size, file_key, length) = if version == 3 {
            let offset = number(data, at, key)? as usize;
            if offset == 0 {
                break;
            }
            let length = number(data, at + 12, key)? as usize;
            let size = number(data, at + 4, key)? as usize;
            let file_key = number(data, at + 8, key)?;
            at += 16;
            (offset, size, file_key, length)
        } else {
            if at == data.len() {
                break;
            }
            let length = number(data, at, key)? as usize;
            key = next(key);
            at += 4;
            (0, 0, 0, length)
        };
        if length == 0 || length > 1024 {
            return Err(invalid());
        }
        let stored = data.get(at..at + length).ok_or_else(invalid)?;
        let mut name = Vec::with_capacity(length);
        for (i, byte) in stored.iter().enumerate() {
            let mask = if version == 3 {
                key.to_le_bytes()[i % 4]
            } else {
                let mask = key as u8;
                key = next(key);
                mask
            };
            name.push(byte ^ mask);
        }
        at += length;
        let last = (at - 1, name[length - 1]);
        let (offset, size, file_key) = if version == 3 {
            (offset, size, file_key)
        } else {
            let size = number(data, at, key)? as usize;
            key = next(key);
            at += 4;
            let offset = at;
            at = at.checked_add(size).ok_or_else(invalid)?;
            (offset, size, key)
        };
        if offset.checked_add(size).is_none_or(|end| end > data.len()) {
            return Err(invalid());
        }
        if found.is_none() && same_name(&name, wanted) {
            found = Some(Entry {
                offset,
                size,
                key: file_key,
                at: start,
                mask,
                last,
            });
        }
    }
    let entry =
        found.ok_or_else(|| io::Error::other(format!("The game's archive has no {wanted}.")))?;
    Ok((version, entry, key))
}

pub(super) fn read(data: &[u8], name: &str) -> io::Result<Vec<u8>> {
    let (_, entry, _) = find(data, name)?;
    Ok(crypt(
        &data[entry.offset..entry.offset + entry.size],
        entry.key,
    ))
}

pub(super) fn replace(data: &[u8], name: &str, contents: &[u8]) -> io::Result<Vec<u8>> {
    let (version, entry, mut key) = find(data, name)?;
    let size = u32::try_from(contents.len()).map_err(|_| invalid())?;
    let mut out = data.to_vec();
    if version == 3 {
        let offset = u32::try_from(data.len()).map_err(|_| invalid())?;
        out[entry.at..entry.at + 4].copy_from_slice(&(offset ^ entry.mask).to_le_bytes());
        out[entry.at + 4..entry.at + 8].copy_from_slice(&(size ^ entry.mask).to_le_bytes());
        out.extend(crypt(contents, entry.key));
        return Ok(out);
    }
    // Entries follow one another, so the old one stays and gets another name of
    // the same length, which leaves every key as it was.
    let (position, letter) = entry.last;
    out[position] ^= letter ^ b'_';
    out.extend_from_slice(&(name.len() as u32 ^ key).to_le_bytes());
    key = next(key);
    for byte in name.bytes() {
        let byte = if byte == b'/' { b'\\' } else { byte };
        out.push(byte ^ key as u8);
        key = next(key);
    }
    out.extend_from_slice(&(size ^ key).to_le_bytes());
    key = next(key);
    out.extend(crypt(contents, key));
    Ok(out)
}

/// An archive as the editor writes it, for tests.
#[cfg(test)]
pub(super) fn build(version: u8, files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = b"RGSSAD\0".to_vec();
    out.push(version);
    if version == 1 {
        let mut key = 0xDEAD_CAFEu32;
        for (name, contents) in files {
            out.extend((name.len() as u32 ^ key).to_le_bytes());
            key = next(key);
            for byte in name.bytes() {
                out.push(byte ^ key as u8);
                key = next(key);
            }
            out.extend((contents.len() as u32 ^ key).to_le_bytes());
            key = next(key);
            out.extend(crypt(contents, key));
        }
        return out;
    }
    out.extend(77u32.to_le_bytes());
    let key = 77u32 * 9 + 3;
    let table: usize = files.iter().map(|(name, _)| 16 + name.len()).sum();
    let mut offset = 12 + table + 4;
    for (name, contents) in files {
        for value in [
            offset as u32,
            contents.len() as u32,
            1234,
            name.len() as u32,
        ] {
            out.extend((value ^ key).to_le_bytes());
        }
        out.extend(
            name.bytes()
                .enumerate()
                .map(|(i, b)| b ^ key.to_le_bytes()[i % 4]),
        );
        offset += contents.len();
    }
    out.extend(key.to_le_bytes());
    for (_, contents) in files {
        out.extend(crypt(contents, 1234));
    }
    out
}

#[test]
fn a_file_is_replaced_and_no_other_moves() {
    for version in [1, 3] {
        let original = build(
            version,
            &[
                ("Data\\Before.rxdata", b"first file"),
                ("Data\\Scripts.rxdata", b"the scripts"),
                ("Graphics\\After.png", b"a picture, longer"),
            ],
        );
        assert_eq!(
            read(&original, "data/scripts.rxdata").unwrap(),
            b"the scripts"
        );
        let longer = b"the scripts and the bridge";
        let patched = replace(&original, "Data\\Scripts.rxdata", longer).unwrap();
        assert_eq!(read(&patched, "Data\\Scripts.rxdata").unwrap(), longer);
        for name in ["Data\\Before.rxdata", "Graphics\\After.png"] {
            let (_, before, _) = find(&original, name).unwrap();
            let (_, after, _) = find(&patched, name).unwrap();
            assert_eq!((before.offset, before.size), (after.offset, after.size));
            assert_eq!(
                read(&patched, name).unwrap(),
                read(&original, name).unwrap()
            );
        }
        // Only the entry of the replaced file differs in the old part.
        let changed = original
            .iter()
            .zip(&patched)
            .filter(|(a, b)| a != b)
            .count();
        assert!(changed <= if version == 1 { 1 } else { 8 }, "{changed}");
        assert!(read(&original, "Data\\Missing").is_err());
        for length in 0..original.len() {
            // Cut off anywhere, it is refused or read in full, without a panic.
            if let Ok(found) = read(&original[..length], "Data\\Scripts.rxdata") {
                assert_eq!(found, b"the scripts");
            }
        }
    }
}
