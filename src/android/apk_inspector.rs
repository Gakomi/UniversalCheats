//! Read-only metadata inspection. An APK never becomes a launchable Game.
use std::{fs::File, io::Read, path::Path};

pub fn selected(path: &Path) -> bool {
    path.extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("apk"))
        && !path.is_dir()
}

const BLOCKED: &str = "Blocked: anti-cheat or multiplayer marker found.";

fn restricted(text: &str) -> bool {
    [
        "libanogs.so",
        "libtersafe.so",
        "com.epicgames.ue4",
        "com/epicgames/ue4",
        "photonunitynetworking",
        "photonrealtime",
        "photon.pun",
        "libphoton",
        "multiplayer",
        "unity.netcode",
        "playfabmultiplayer",
        "libagora-rtc",
    ]
    .iter()
    .any(|key| text.contains(key))
}

pub fn inspect(path: &Path) -> Result<&'static str, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| format!("Cannot read APK: {e}"))?;
    let (mut rpg, mut renpy, mut godot) = (false, false, false);
    let (mut unity, mut data, mut il2cpp, mut mono) = (false, false, false, false);
    for entry in zip.file_names() {
        let name = entry.to_ascii_lowercase().replace('\\', "/");
        if name.split('/').any(super::marker) || restricted(&name) {
            return Err(BLOCKED.into());
        }
        rpg |= matches!(
            name.as_str(),
            "assets/www/js/plugins.js" | "assets/js/plugins.js"
        );
        renpy |= ["assets/game/", "assets/x-game/"].iter().any(|prefix| {
            name.strip_prefix(prefix).is_some_and(|p| {
                p.ends_with(".rpy") || p.ends_with(".rpyc") || p.starts_with("renpy/")
            })
        });
        godot |= name == "assets/project.binary"
            || name
                .strip_prefix("assets/")
                .is_some_and(|p| !p.contains('/') && p.ends_with(".pck"));
        unity |= name == "lib/arm64-v8a/libunity.so";
        data |= name.starts_with("assets/bin/data/");
        il2cpp |= name == "lib/arm64-v8a/libil2cpp.so";
        mono |= name.starts_with("lib/arm64-v8a/libmono") && name.ends_with(".so");
    }
    // Android binary XML string pools may use UTF-8 or UTF-16LE.
    const LIMIT: u64 = 4 * 1024 * 1024;
    let manifest = zip
        .by_name("AndroidManifest.xml")
        .map_err(|_| "Missing or unreadable AndroidManifest.xml")?;
    let mut bytes = Vec::new();
    manifest
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Cannot inspect manifest: {e}"))?;
    if bytes.is_empty() || bytes.len() as u64 > LIMIT {
        return Err("Empty or oversized Android manifest.".into());
    }
    bytes.retain(|b| *b != 0);
    bytes.make_ascii_lowercase();
    if restricted(&String::from_utf8_lossy(&bytes)) {
        return Err(BLOCKED.into());
    }
    Ok(match (rpg, renpy, godot, unity && data) {
        (true, false, false, false) => "RPG Maker MV/MZ",
        (false, true, false, false) => "Ren'Py",
        (false, false, true, false) => "Godot (version unconfirmed)",
        (false, false, false, true) => match (il2cpp, mono) {
            (true, false) => "Unity IL2CPP (ARM64)",
            (false, true) => "Unity Mono (ARM64)",
            _ => "Unity (ARM64)",
        },
        (false, false, false, false) => "Unknown engine",
        _ => "Multiple engine signatures",
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    fn check(entries: &[&str], manifest: &[u8]) -> Result<&'static str, String> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Game.APK");
        let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
        for name in entries.iter().copied().chain(["AndroidManifest.xml"]) {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
        }
        zip.write_all(manifest).unwrap();
        drop(zip.finish().unwrap());
        assert!(selected(&path));
        let before = std::fs::read(&path).unwrap();
        let result = inspect(&path);
        assert_eq!(std::fs::read(path).unwrap(), before);
        result
    }
    #[test]
    fn engine_hints_are_read_only() {
        for (entry, label) in [
            ("assets/www/js/plugins.js", "RPG Maker MV/MZ"),
            ("assets/js/plugins.js", "RPG Maker MV/MZ"),
            ("assets/x-game/script.rpyc", "Ren'Py"),
            ("assets/game/renpy/common", "Ren'Py"),
            ("assets/project.binary", "Godot"),
            ("assets/data.pck", "Godot"),
            ("lib/arm64-v8a/libunity.so", "Unknown"),
        ] {
            assert!(check(&[entry], b"fixture").unwrap().starts_with(label));
        }
        for (lib, backend) in [
            ("lib/arm64-v8a/libil2cpp.so", "IL2CPP"),
            ("lib/arm64-v8a/libmonobdwgc-2.0.so", "Mono"),
        ] {
            assert!(
                check(
                    &[
                        "lib/arm64-v8a/libunity.so",
                        "assets/bin/Data/globalgamemanagers",
                        lib
                    ],
                    b"fixture"
                )
                .unwrap()
                .contains(backend)
            );
        }
    }
    #[test]
    fn markers_override_engine_hints() {
        for marker in [
            "libanogs.so",
            "libtersafe.so",
            "libEasyAntiCheat.so",
            "PhotonRealtime.dll",
            "BattlEye",
        ] {
            assert_eq!(
                check(
                    &["assets/project.binary", &format!("lib/arm64-v8a/{marker}")],
                    b"fixture"
                )
                .unwrap_err(),
                BLOCKED
            );
        }
        let manifest: Vec<_> = "com.epicgames.ue4"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(check(&[], &manifest).unwrap_err(), BLOCKED);
        assert!(check(&[], b"").is_err());
    }
}
