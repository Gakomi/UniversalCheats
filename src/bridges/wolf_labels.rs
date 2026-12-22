//! Names from the database of an unpacked WOLF RPG Editor game.
use crate::detector::Game;
use std::{fs, io::Read};

/// A name the author gave to a value, or to a row of values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DatabaseLabel {
    pub database: &'static str,
    pub table: String,
    pub name: String,
}

const FILES: [(&str, &str); 3] = [
    // Money, stats and items in the bag live in the changeable database.
    ("Variable DB", "CDataBase.project"),
    ("System DB", "SysDatabase.project"),
    ("User DB", "DataBase.project"),
];
const MAX_BYTES: u64 = 64 * 1024 * 1024;

pub fn database_labels(game: &Game) -> Vec<DatabaseLabel> {
    let basic = crate::detector::wolf_basic_data(&game.root);
    let mut labels = Vec::new();
    for (database, file) in FILES {
        let mut bytes = Vec::new();
        let read = fs::File::open(crate::detector::resolve(&basic, file))
            .and_then(|f| f.take(MAX_BYTES).read_to_end(&mut bytes));
        if read.is_ok() {
            // Keep the names before anything unexpected in the file.
            let _ = parse(&bytes, database, &mut labels);
        }
    }
    labels
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take(&mut self, count: usize) -> Option<&[u8]> {
        let (head, tail) = self.0.split_at_checked(count)?;
        self.0 = tail;
        Some(head)
    }

    fn number(&mut self) -> Option<usize> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().unwrap()) as usize)
    }

    fn text(&mut self) -> Option<String> {
        let length = self.number()?;
        let bytes = self.take(length)?;
        let bytes = bytes.strip_suffix(b"\0").unwrap_or(bytes);
        // Version 3 writes UTF-8, older versions Shift JIS.
        Some(match std::str::from_utf8(bytes) {
            Ok(text) => text.to_owned(),
            Err(_) => encoding_rs::SHIFT_JIS.decode(bytes).0.into_owned(),
        })
    }

    fn texts(&mut self) -> Option<Vec<String>> {
        let count = self.number()?;
        (0..count).map(|_| self.text()).collect()
    }
}

fn parse(bytes: &[u8], database: &'static str, labels: &mut Vec<DatabaseLabel>) -> Option<()> {
    let mut file = Reader(bytes);
    for _ in 0..file.number()? {
        let table = file.text()?;
        let fields = file.texts()?;
        let entries = file.texts()?;
        for name in fields.into_iter().chain(entries) {
            // Leave out unused fields and separator lines.
            if name.chars().any(char::is_alphanumeric) {
                labels.push(DatabaseLabel {
                    database,
                    table: table.trim().to_owned(),
                    name: name.trim().to_owned(),
                });
            }
        }
        // Description, then per field: type, hint, choices, their numbers and
        // the initial value.
        file.text()?;
        let types = file.number()?;
        file.take(types)?;
        file.texts()?;
        for _ in 0..file.number()? {
            file.texts()?;
        }
        for _ in 0..file.number()? {
            let numbers = file.number()?;
            file.take(numbers.checked_mul(4)?)?;
        }
        let initial = file.number()?;
        file.take(initial.checked_mul(4)?)?;
    }
    Some(())
}

#[cfg(test)]
pub(super) fn sample_project(table: &[u8], names: &[&[u8]]) -> Vec<u8> {
    let number = |n: usize| (n as u32).to_le_bytes().to_vec();
    let text = |t: &[u8]| [number(t.len() + 1), t.to_vec(), vec![0]].concat();
    let mut table = [text(table), number(names.len())].concat();
    for name in names {
        table.extend(text(name));
    }
    table.extend(
        [
            number(1),
            text(b"Row"),
            text(b"note"),
            number(2),
            vec![0, 0],
        ]
        .concat(),
    );
    table.extend(
        [
            number(1),
            text(b"hint"),
            number(1),
            number(1),
            text(b"choice"),
        ]
        .concat(),
    );
    table.extend(
        [
            number(1),
            number(2),
            number(5),
            number(6),
            number(1),
            number(9),
        ]
        .concat(),
    );
    [number(2), table.clone(), table].concat()
}

#[test]
fn names_in_both_encodings() {
    let money = "所持金";
    let sjis = encoding_rs::SHIFT_JIS.encode(money).0.into_owned();
    for bytes in [money.as_bytes(), &sjis] {
        let file = sample_project(b"Party", &[bytes, b"", b"------"]);
        let mut labels = Vec::new();
        parse(&file, "User DB", &mut labels).unwrap();
        let names: Vec<_> = labels.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, [money, "Row", money, "Row"]);
        assert_eq!(labels[0].table, "Party");
        // Damaged files keep what was read and never panic.
        for length in 0..file.len() {
            let mut labels = Vec::new();
            assert_eq!(parse(&file[..length], "User DB", &mut labels), None);
        }
        let mut huge = file.clone();
        huge[4..8].fill(0xff);
        assert_eq!(parse(&huge, "User DB", &mut Vec::new()), None);
    }
}
