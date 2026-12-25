//! Minimal editor for the compiled `AndroidManifest.xml` inside an APK.
//!
//! Strings keep their original encoding. Only new ones are encoded here, so
//! nothing in the game's own manifest is lost or normalized.

const NAME: u32 = 0x0101_0003;
const DEBUGGABLE: u32 = 0x0101_000f;
const VALUE: u32 = 0x0101_0024;
const CLEARTEXT: u32 = 0x0101_04ec;
const SECURITY_CONFIG: u32 = 0x0101_0527;
const NONE: u32 = u32::MAX;
const UTF8: u32 = 1 << 8;
const ANDROID: &str = "http://schemas.android.com/apk/res/android";

const POOL: u16 = 0x0001;
const TREE: u16 = 0x0003;
const START: u16 = 0x0102;
const END: u16 = 0x0103;
const CDATA: u16 = 0x0104;
const RESOURCES: u16 = 0x0180;

const TYPE_STRING: u8 = 0x03;
const TYPE_BOOL: u8 = 0x12;

type Result<T> = std::result::Result<T, String>;

fn bad() -> String {
    "Unsupported Android manifest format.".into()
}

fn u16_at(data: &[u8], at: usize) -> Result<u16> {
    let bytes = data.get(at..at + 2).ok_or_else(bad)?;
    Ok(u16::from_le_bytes(bytes.try_into().unwrap()))
}

fn u32_at(data: &[u8], at: usize) -> Result<u32> {
    let bytes = data.get(at..at + 4).ok_or_else(bad)?;
    Ok(u32::from_le_bytes(bytes.try_into().unwrap()))
}

fn put(data: &mut [u8], at: usize, value: u32) {
    data[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

struct Attribute {
    namespace: u32,
    name: u32,
    raw: u32,
    kind: u8,
    data: u32,
}

/// One chunk after the string pool and resource map.
struct Node {
    kind: u16,
    bytes: Vec<u8>,
}

struct Manifest {
    utf8: bool,
    /// Encoded, with length prefix and terminator.
    strings: Vec<Vec<u8>>,
    resources: Vec<u32>,
    nodes: Vec<Node>,
}

impl Manifest {
    fn parse(data: &[u8]) -> Result<Self> {
        if u16_at(data, 0)? != TREE {
            return Err(bad());
        }
        let end = (u32_at(data, 4)? as usize).min(data.len());
        let mut at = u16_at(data, 2)? as usize;
        let mut this = Self {
            utf8: false,
            strings: Vec::new(),
            resources: Vec::new(),
            nodes: Vec::new(),
        };
        while at + 8 <= end {
            let size = u32_at(data, at + 4)? as usize;
            let chunk = data.get(at..at + size).filter(|c| c.len() >= 8);
            let chunk = chunk.ok_or_else(bad)?;
            match u16_at(chunk, 0)? {
                POOL if this.strings.is_empty() => this.pool(chunk)?,
                RESOURCES if this.resources.is_empty() => {
                    this.resources = (u16_at(chunk, 2)? as usize..size.saturating_sub(3))
                        .step_by(4)
                        .map(|i| u32_at(chunk, i))
                        .collect::<Result<_>>()?;
                }
                kind => this.nodes.push(Node {
                    kind,
                    bytes: chunk.to_vec(),
                }),
            }
            at += size;
        }
        if this.strings.is_empty() || this.resources.len() > this.strings.len() {
            return Err(bad());
        }
        Ok(this)
    }

    fn pool(&mut self, chunk: &[u8]) -> Result<()> {
        // Manifests hold plain text. Styled spans would need their own offsets.
        if u32_at(chunk, 12)? != 0 {
            return Err(bad());
        }
        self.utf8 = u32_at(chunk, 16)? & UTF8 != 0;
        let offsets = u16_at(chunk, 2)? as usize;
        let start = u32_at(chunk, 20)? as usize;
        for i in 0..u32_at(chunk, 8)? as usize {
            let begin = start + u32_at(chunk, offsets + i * 4)? as usize;
            let mut at = begin;
            let end = if self.utf8 {
                // UTF-16 length, then byte length.
                at += 1 + usize::from(chunk.get(at).ok_or_else(bad)? >> 7);
                let first = *chunk.get(at).ok_or_else(bad)? as usize;
                let len = if first & 0x80 != 0 {
                    at += 2;
                    (first & 0x7f) << 8 | *chunk.get(at - 1).ok_or_else(bad)? as usize
                } else {
                    at += 1;
                    first
                };
                at + len + 1
            } else {
                let first = u16_at(chunk, at)? as usize;
                let len = if first & 0x8000 != 0 {
                    at += 4;
                    (first & 0x7fff) << 16 | u16_at(chunk, at - 2)? as usize
                } else {
                    at += 2;
                    first
                };
                at + len * 2 + 2
            };
            self.strings
                .push(chunk.get(begin..end).ok_or_else(bad)?.to_vec());
        }
        Ok(())
    }

    fn encode(&self, text: &str) -> Vec<u8> {
        // Only short ASCII names are added.
        debug_assert!(text.is_ascii() && text.len() < 128);
        let len = text.len() as u8;
        if self.utf8 {
            [&[len, len], text.as_bytes(), &[0]].concat()
        } else {
            [u16::from(len)]
                .into_iter()
                .chain(text.encode_utf16())
                .chain([0])
                .flat_map(u16::to_le_bytes)
                .collect()
        }
    }

    fn text(&self, index: u32) -> String {
        let Some(raw) = self.strings.get(index as usize) else {
            return String::new();
        };
        if self.utf8 {
            let at = 1 + usize::from(raw[0] >> 7);
            let at = at + 1 + usize::from(raw[at] >> 7);
            String::from_utf8_lossy(&raw[at..raw.len() - 1]).into_owned()
        } else {
            let at = if raw[1] & 0x80 != 0 { 4 } else { 2 };
            let units = raw[at..raw.len() - 2]
                .as_chunks()
                .0
                .iter()
                .map(|c| u16::from_le_bytes(*c));
            char::decode_utf16(units)
                .map(|c| c.unwrap_or('\u{fffd}'))
                .collect()
        }
    }

    fn string(&mut self, text: &str) -> u32 {
        let encoded = self.encode(text);
        // Attribute names come first and are looked up by resource instead.
        let skip = self.resources.len();
        let found = self.strings[skip..].iter().position(|s| *s == encoded);
        let index = found.map_or(self.strings.len(), |i| i + skip);
        if found.is_none() {
            self.strings.push(encoded);
        }
        index as u32
    }

    /// Index of an attribute name. The resource map covers the first strings,
    /// so a new one moves all others by one.
    fn attribute(&mut self, resource: u32, name: &str) -> Result<u32> {
        if let Some(i) = self.resources.iter().position(|r| *r == resource) {
            return Ok(i as u32);
        }
        let at = self.resources.len() as u32;
        let encoded = self.encode(name);
        self.strings.insert(at as usize, encoded);
        self.resources.push(resource);
        let shift = |bytes: &mut [u8], pos: usize| -> Result<()> {
            let old = u32_at(bytes, pos)?;
            if old != NONE && old >= at {
                put(bytes, pos, old + 1);
            }
            Ok(())
        };
        for node in &mut self.nodes {
            let bytes = &mut node.bytes;
            if !(0x0100..0x0180).contains(&node.kind) {
                continue;
            }
            let body = u16_at(bytes, 2)? as usize;
            shift(bytes, 12)?;
            shift(bytes, body)?;
            if node.kind == CDATA {
                if bytes.get(body + 7) == Some(&TYPE_STRING) {
                    shift(bytes, body + 8)?;
                }
                continue;
            }
            shift(bytes, body + 4)?;
            if node.kind == START {
                let (first, step) = (
                    body + u16_at(bytes, body + 8)? as usize,
                    u16_at(bytes, body + 10)? as usize,
                );
                for i in 0..u16_at(bytes, body + 12)? as usize {
                    let at = first + i * step;
                    for field in [0, 4, 8] {
                        shift(bytes, at + field)?;
                    }
                    if bytes.get(at + 15) == Some(&TYPE_STRING) {
                        shift(bytes, at + 16)?;
                    }
                }
            }
        }
        Ok(at)
    }

    fn element(&self, node: &Node) -> Result<String> {
        let body = u16_at(&node.bytes, 2)? as usize;
        Ok(self.text(u32_at(&node.bytes, body + 4)?))
    }

    fn attributes(&self, node: &Node) -> Result<Vec<Attribute>> {
        let bytes = &node.bytes;
        let body = u16_at(bytes, 2)? as usize;
        let first = body + u16_at(bytes, body + 8)? as usize;
        let step = u16_at(bytes, body + 10)? as usize;
        (0..u16_at(bytes, body + 12)? as usize)
            .map(|i| {
                let at = first + i * step;
                Ok(Attribute {
                    namespace: u32_at(bytes, at)?,
                    name: u32_at(bytes, at + 4)?,
                    raw: u32_at(bytes, at + 8)?,
                    kind: *bytes.get(at + 15).ok_or_else(bad)?,
                    data: u32_at(bytes, at + 16)?,
                })
            })
            .collect()
    }

    fn resource(&self, attribute: &Attribute) -> Option<u32> {
        self.resources.get(attribute.name as usize).copied()
    }

    fn value(&self, attribute: &Attribute) -> String {
        self.text(if attribute.kind == TYPE_STRING {
            attribute.data
        } else {
            attribute.raw
        })
    }

    fn finish(self) -> Vec<u8> {
        let mut offsets = Vec::new();
        let mut text = Vec::new();
        for string in &self.strings {
            offsets.extend((text.len() as u32).to_le_bytes());
            text.extend(string);
        }
        text.resize(text.len().next_multiple_of(4), 0);
        let mut out = vec![0; 8];
        let start = 28 + offsets.len();
        let mut chunk = |kind: u16, header: u16, fields: &[u32], parts: [&[u8]; 2]| {
            let size = 8 + fields.len() * 4 + parts[0].len() + parts[1].len();
            out.extend(kind.to_le_bytes());
            out.extend(header.to_le_bytes());
            out.extend((size as u32).to_le_bytes());
            out.extend(fields.iter().flat_map(|f| f.to_le_bytes()));
            out.extend(parts.concat());
        };
        let count = self.strings.len() as u32;
        let flags = if self.utf8 { UTF8 } else { 0 };
        chunk(
            POOL,
            28,
            &[count, 0, flags, start as u32, 0],
            [&offsets, &text],
        );
        chunk(RESOURCES, 8, &self.resources, [&[], &[]]);
        for node in self.nodes {
            out.extend(node.bytes);
        }
        let size = out.len() as u32;
        out[..2].copy_from_slice(&TREE.to_le_bytes());
        out[2..4].copy_from_slice(&8u16.to_le_bytes());
        put(&mut out, 4, size);
        out
    }
}

fn start(line: u32, namespace: u32, name: u32, attributes: &[Attribute]) -> Node {
    let mut bytes = Vec::new();
    bytes.extend(START.to_le_bytes());
    bytes.extend(16u16.to_le_bytes());
    bytes.extend((36 + attributes.len() as u32 * 20).to_le_bytes());
    for value in [line, NONE, namespace, name] {
        bytes.extend(value.to_le_bytes());
    }
    for value in [20, 20, attributes.len() as u16, 0, 0, 0] {
        bytes.extend(value.to_le_bytes());
    }
    for a in attributes {
        for value in [a.namespace, a.name, a.raw] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend([8, 0, 0, a.kind]);
        bytes.extend(a.data.to_le_bytes());
    }
    Node { kind: START, bytes }
}

fn end(line: u32, name: u32) -> Node {
    let mut bytes = Vec::new();
    bytes.extend(END.to_le_bytes());
    bytes.extend(16u16.to_le_bytes());
    for value in [24, line, NONE, NONE, name] {
        bytes.extend(value.to_le_bytes());
    }
    Node { kind: END, bytes }
}

/// Package name, and whether this is a split that only adds to a base APK.
pub fn package(data: &[u8]) -> Result<(String, bool)> {
    let xml = Manifest::parse(data)?;
    let root = xml.nodes.iter().find(|n| n.kind == START);
    let root = root.ok_or_else(bad)?;
    let (mut package, mut split) = (String::new(), false);
    for attribute in xml.attributes(root)? {
        match xml.text(attribute.name).as_str() {
            "package" => package = xml.value(&attribute),
            "split" => split = !xml.value(&attribute).is_empty(),
            _ => (),
        }
    }
    if package.is_empty() {
        return Err(bad());
    }
    Ok((package, split))
}

/// What a game says about itself.
#[derive(Default)]
pub struct Facts {
    /// Its developer allows others to look into it while it runs.
    pub debuggable: bool,
    /// Names and texts of its `meta-data`.
    pub notes: Vec<(String, String)>,
}

pub fn facts(data: &[u8]) -> Result<Facts> {
    let manifest = Manifest::parse(data)?;
    let mut facts = Facts::default();
    for node in manifest.nodes.iter().filter(|n| n.kind == START) {
        let element = manifest.element(node)?;
        let attributes = manifest.attributes(node)?;
        let find = |resource: u32| {
            let mut all = attributes.iter();
            all.find(|a| manifest.resource(a) == Some(resource))
        };
        if element == "application" {
            facts.debuggable = find(DEBUGGABLE).is_some_and(|a| a.kind == TYPE_BOOL && a.data != 0);
        } else if element == "meta-data"
            && let (Some(name), Some(value)) = (find(NAME), find(VALUE))
        {
            facts
                .notes
                .push((manifest.value(name), manifest.value(value)));
        }
    }
    Ok(facts)
}

/// Add missing permissions. With `cleartext`, let a WebView open `ws://`.
pub fn edit(data: &[u8], permissions: &[&str], cleartext: bool) -> Result<Vec<u8>> {
    let mut xml = Manifest::parse(data)?;
    // Both can move other strings, so add them before reading any index.
    let name = xml.attribute(NAME, "name")?;
    let clear = if cleartext {
        Some(xml.attribute(CLEARTEXT, "usesCleartextTraffic")?)
    } else {
        None
    };
    let android = xml.string(ANDROID);
    let mut missing = permissions.to_vec();
    let mut application = None;
    for (i, node) in xml.nodes.iter().enumerate() {
        if node.kind != START {
            continue;
        }
        match xml.element(node)?.as_str() {
            "application" if application.is_none() => application = Some(i),
            "uses-permission" => {
                for attribute in xml.attributes(node)? {
                    if xml.resource(&attribute) == Some(NAME) {
                        let value = xml.value(&attribute);
                        missing.retain(|p| *p != value);
                    }
                }
            }
            _ => (),
        }
    }
    let application = application.ok_or_else(bad)?;
    let node = &xml.nodes[application];
    let line = u32_at(&node.bytes, 8)?;
    if let Some(clear) = clear {
        let body = u16_at(&node.bytes, 2)? as usize;
        let (namespace, element) = (u32_at(&node.bytes, body)?, u32_at(&node.bytes, body + 4)?);
        let mut attributes = xml.attributes(node)?;
        // A security config would override the simple setting.
        attributes.retain(|a| !matches!(xml.resource(a), Some(CLEARTEXT | SECURITY_CONFIG)));
        // Android expects attributes in resource order, unknown names last.
        let at = attributes
            .iter()
            .position(|a| xml.resource(a).is_none_or(|r| r > CLEARTEXT))
            .unwrap_or(attributes.len());
        attributes.insert(
            at,
            Attribute {
                namespace: android,
                name: clear,
                raw: NONE,
                kind: TYPE_BOOL,
                data: NONE,
            },
        );
        xml.nodes[application] = start(line, namespace, element, &attributes);
    }
    if !missing.is_empty() {
        let element = xml.string("uses-permission");
        for permission in missing {
            let value = xml.string(permission);
            let attribute = Attribute {
                namespace: android,
                name,
                raw: value,
                kind: TYPE_STRING,
                data: value,
            };
            xml.nodes.splice(
                application..application,
                [start(line, NONE, element, &[attribute]), end(line, element)],
            );
        }
    }
    Ok(xml.finish())
}

/// A small manifest in either string encoding.
#[cfg(test)]
pub fn sample(utf8: bool, package: &str, split: bool) -> Vec<u8> {
    let mut xml = Manifest {
        utf8,
        strings: Vec::new(),
        resources: vec![SECURITY_CONFIG],
        nodes: Vec::new(),
    };
    xml.strings.push(xml.encode("networkSecurityConfig"));
    let text = |xml: &mut Manifest, name: &str, value: &str| {
        let (name, value) = (xml.string(name), xml.string(value));
        Attribute {
            namespace: NONE,
            name,
            raw: value,
            kind: TYPE_STRING,
            data: value,
        }
    };
    let mut root = vec![text(&mut xml, "package", package)];
    if split {
        root.push(text(&mut xml, "split", "config.arm64_v8a"));
    }
    let (manifest, application) = (xml.string("manifest"), xml.string("application"));
    let android = xml.string(ANDROID);
    let config = Attribute {
        namespace: android,
        name: 0,
        raw: NONE,
        kind: 1,
        data: 0x7f01_0000,
    };
    xml.nodes = vec![
        start(1, NONE, manifest, &root),
        start(2, NONE, application, &[config]),
        end(2, application),
        end(1, manifest),
    ];
    xml.finish()
}

/// The manifest of an Unreal game, with these notes.
#[cfg(test)]
pub fn unreal_sample(debuggable: bool, notes: &[(&str, &str)]) -> Vec<u8> {
    let mut xml = Manifest::parse(&sample(true, "com.example.unreal", false)).unwrap();
    let (name, value) = (xml.attribute(NAME, "name"), xml.attribute(VALUE, "value"));
    let flag = xml.attribute(DEBUGGABLE, "debuggable").unwrap();
    let (name, value) = (name.unwrap(), value.unwrap());
    let (application, meta) = (xml.string("application"), xml.string("meta-data"));
    let namespace = xml.string(ANDROID);
    let mut nodes = vec![start(
        2,
        NONE,
        application,
        &[Attribute {
            namespace,
            name: flag,
            raw: NONE,
            kind: TYPE_BOOL,
            data: if debuggable { NONE } else { 0 },
        }],
    )];
    for note in notes {
        let texts = [(name, note.0), (value, note.1)].map(|(name, text)| {
            let text = xml.string(text);
            Attribute {
                namespace,
                name,
                raw: text,
                kind: TYPE_STRING,
                data: text,
            }
        });
        nodes.extend([start(3, NONE, meta, &texts), end(3, meta)]);
    }
    xml.nodes.splice(1..2, nodes);
    xml.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permissions_and_cleartext_are_added_once() {
        for utf8 in [true, false] {
            let source = sample(utf8, "com.example.game", false);
            assert_eq!(
                package(&source).unwrap(),
                ("com.example.game".into(), false)
            );
            assert!(package(&sample(utf8, "a.b", true)).unwrap().1);
            let wanted = ["android.permission.INTERNET", "android.permission.OTHER"];
            let once = edit(&source, &wanted, true).unwrap();
            // A second pass finds everything in place.
            assert_eq!(edit(&once, &wanted, true).unwrap(), once);
            assert_eq!(package(&once).unwrap().0, "com.example.game");
            let xml = Manifest::parse(&once).unwrap();
            let mut found = Vec::new();
            for node in xml.nodes.iter().filter(|n| n.kind == START) {
                for a in xml.attributes(node).unwrap() {
                    let element = xml.element(node).unwrap();
                    found.push((element, xml.resource(&a), xml.value(&a), a.data));
                }
            }
            assert!(found.contains(&("application".into(), Some(CLEARTEXT), String::new(), NONE)));
            assert!(!found.iter().any(|f| f.1 == Some(SECURITY_CONFIG)));
            for permission in wanted {
                let count = found
                    .iter()
                    .filter(|f| f.0 == "uses-permission" && f.1 == Some(NAME) && f.2 == permission)
                    .count();
                assert_eq!(count, 1);
            }
            // Without cleartext the network settings stay as they are.
            let plain = Manifest::parse(&edit(&source, &wanted, false).unwrap()).unwrap();
            assert!(!plain.resources.contains(&CLEARTEXT));
        }
    }

    #[test]
    fn damaged_manifests_are_refused() {
        let source = sample(true, "a.b", false);
        for len in 0..source.len() {
            let _ = edit(&source[..len], &["x"], true);
            let mut broken = source.clone();
            broken[len] ^= 0xff;
            let _ = edit(&broken, &["x"], true);
        }
        assert!(edit(b"<manifest/>", &["x"], true).is_err());
    }
}
