//! What the trainer and the bridge for Ren'Py say to each other about the
//! variables of a game. The other half is `src/bridges/renpy/values.py`.
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Where a search looks.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reach {
    /// Also what belongs to Ren'Py and Python.
    pub engine: bool,
    /// Also names that start with an underscore.
    pub hidden: bool,
    pub persistent: bool,
    /// The variables of open screens.
    pub screens: bool,
    /// How many times it looks inside of what it finds.
    pub depth: u32,
}

impl Default for Reach {
    fn default() -> Self {
        Self {
            engine: false,
            hidden: false,
            persistent: true,
            screens: false,
            depth: 3,
        }
    }
}

/// What a search compares.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Within {
    #[default]
    All,
    Name,
    Value,
    Type,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "cmd", rename_all = "lowercase")]
pub enum Ask {
    /// What the next snapshots have to contain, besides the plain variables.
    View {
        tab: &'static str,
        /// The open entries, and which of their children is shown first.
        open: Vec<(String, usize)>,
        /// The first result that is shown.
        from: usize,
        engine: bool,
        hidden: bool,
        /// Show what the choices of an open menu do, inside of the game.
        choices: bool,
    },
    /// Without a text, it ends the search and keeps or forgets its results.
    Find {
        text: Option<String>,
        stop: bool,
        within: Within,
        editable: bool,
        limit: usize,
        reach: Reach,
    },
    /// Reads the results again and keeps those that fit. Unknown to older bridges.
    Again(crate::scan::Request),
    /// Whether persistent data may be changed.
    Trust { on: bool },
    /// Pinned and locked values, which are always sent.
    Follow { paths: Vec<String> },
}

/// The open part of everything that a game has.
#[derive(Default, Deserialize, Serialize)]
pub struct Tree {
    /// Such as "Ren'Py 8.3.7 · Python 3.9".
    pub runtime: String,
    /// Another one for every start of the game.
    pub run: String,
    pub stores: Vec<Place>,
    pub open: Vec<Branch>,
    pub found: Option<Found>,
    /// Persistent data may be changed.
    pub trusted: bool,
    /// Not all open entries had room.
    pub full: bool,
}

/// A store, persistent data or the open screens.
#[derive(Deserialize, Serialize)]
pub struct Place {
    pub path: String,
    pub engine: bool,
    pub size: usize,
}

/// An open entry. Without rows if it is not there any more.
#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Branch {
    pub path: String,
    pub gone: bool,
    pub from: usize,
    pub total: usize,
    /// Names that the filters leave out.
    pub hidden: usize,
    pub rows: Vec<Leaf>,
    /// Properties. Reading one would run code of the game.
    pub computed: Vec<String>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Found {
    pub rows: Vec<Leaf>,
    pub from: usize,
    pub total: usize,
    /// Why the search has not seen everything, or nothing.
    pub cut: String,
    pub running: bool,
    pub visited: usize,
    /// Entries that were not opened, as they are too deep.
    pub deeper: usize,
    /// How many searches have led to this. 0 from bridges without `Ask::Again`.
    pub searches: u32,
}

/// One variable, entry of a collection or attribute.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Leaf {
    /// Where it is found again, such as `hero.stats["str"]`.
    pub path: String,
    pub name: String,
    pub kind: String,
    /// Of a value that can be edited.
    pub value: Option<Value>,
    /// Describes any other one.
    pub text: String,
    /// What a result had before the last search, if that was something else.
    pub previous: String,
    /// The type of a value that is not one of Python's plain ones.
    pub class: String,
    /// Why it cannot be edited: see `reason`.
    pub fixed: String,
    /// How many entries and attributes it has.
    pub size: usize,
    /// Where the same object has been shown already.
    pub same: Option<String>,
    /// That is one of those it belongs to, so it would never end.
    #[serde(rename = "loop")]
    pub around: bool,
}

/// Why the bridge does not change a value.
pub fn reason(fixed: &str) -> &'static str {
    match fixed {
        "none" => "It is empty, so the type that the game expects is not known.",
        "enum" => "One of several names from the game's code.",
        "big" => "This number is too large to be edited.",
        "long" => "Texts with more than 256 or with broken characters are only shown.",
        "odd" => "This is not a finite number.",
        "set" => "The entries of a set have no place of their own.",
        "tuple" => "A tuple never changes. The game replaces it as a whole.",
        "class" => "It belongs to a class, which all its objects share and no save contains.",
        "internal" => "Python uses this itself.",
        _ => "This value is only shown.",
    }
}

/// Whether this could be the path of a variable: a name, followed by attributes
/// and by keys in brackets. A place in a set is none, as it means another entry
/// after every change.
pub fn is_path(text: &str) -> bool {
    let mut rest = match text.strip_prefix("@screens") {
        Some(rest) if rest.starts_with('[') => rest,
        _ => match after_name(text) {
            Some(rest) => rest,
            None => return false,
        },
    };
    while !rest.is_empty() {
        let next = if let Some(name) = rest.strip_prefix('.') {
            after_name(name)
        } else {
            rest.strip_prefix('[').and_then(after_key)
        };
        let Some(next) = next else { return false };
        rest = next;
    }
    true
}

fn after_name(text: &str) -> Option<&str> {
    let end = text
        .find(|c: char| c != '_' && !c.is_alphanumeric())
        .unwrap_or(text.len());
    let first = text.chars().next()?;
    (end > 0 && !first.is_numeric()).then(|| &text[end..])
}

/// What follows the bracket at the end of a key.
fn after_key(text: &str) -> Option<&str> {
    let (mut quoted, mut escaped) = (false, false);
    for (at, c) in text.char_indices() {
        match c {
            _ if c.is_control() => return None,
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            _ if quoted => (),
            ']' => return (at > 0).then(|| &text[at + 1..]),
            '[' | '#' => return None,
            _ => (),
        }
    }
    None
}

#[test]
fn paths_are_told_from_other_texts() {
    for path in [
        "money",
        "好感度",
        "_x9",
        "hero.stats[\"str\"].value",
        "store.gui.text_size",
        "persistent.endings[2]",
        "a[-1][1.5][None]",
        "a[\"x]\\\"[#\"]",
        "a[(1,\"b]\",)]",
        "@screens[\"shop\"][\"page\"]",
    ] {
        assert!(is_path(path), "{path}");
    }
    for text in [
        "",
        "2a",
        "a.",
        ".a",
        "a..b",
        "a b",
        "a[",
        "a[]",
        "a[1",
        "a]",
        "a[\"x]",
        "a[#0]",
        "a[1]b",
        "@screens",
        "@screens.a",
        "a.2",
        "a[\n]",
    ] {
        assert!(!is_path(text), "{text}");
    }
}
