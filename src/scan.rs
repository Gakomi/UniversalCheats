//! Searching the values of a Unity, Unreal or Ren'Py game again and again. The
//! bridge in the game keeps the candidates and only ever reads those again, so here
//! is what the trainer and the bridges have to agree on. The rules are written five
//! times, as most bridges are not in Rust. tests/scan_rules.txt keeps them the same.
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Step {
    /// Looks through the game and forgets what was found before.
    #[default]
    First,
    /// Reads the candidates again and drops those which do not match.
    Next,
    /// Restores the candidates and baseline before the last completed Next Scan.
    Back,
    /// Forgets everything.
    New,
    /// Ends the running scan. The candidates stay as they were before it.
    Stop,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    /// Every value is a candidate of its own.
    #[default]
    Field,
    /// Objects are. One stays with all its values as long as any of them matches.
    Object,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Exact,
    Greater,
    Less,
    /// Any value. Only the names decide.
    Unknown,
    Changed,
    Unchanged,
    Increased,
    Decreased,
    IncreasedBy,
    DecreasedBy,
}

impl Mode {
    pub const ALL: [Self; 10] = [
        Self::Exact,
        Self::Increased,
        Self::Decreased,
        Self::Changed,
        Self::Unchanged,
        Self::IncreasedBy,
        Self::DecreasedBy,
        Self::Greater,
        Self::Less,
        Self::Unknown,
    ];
    pub const FIRST: [Self; 4] = [Self::Exact, Self::Unknown, Self::Greater, Self::Less];

    /// Whether something has to be entered for it.
    pub fn takes_value(self) -> bool {
        use Mode::*;
        matches!(self, Exact | Greater | Less | IncreasedBy | DecreasedBy)
    }

    /// Whether it compares with an earlier scan.
    pub fn relative(self) -> bool {
        !Self::FIRST.contains(&self)
    }

    /// Whether only numbers can be compared like this.
    fn numeric(self) -> bool {
        use Mode::*;
        matches!(self, Greater | Less | IncreasedBy | DecreasedBy)
    }
}

/// `{"cmd":"scan", …}`. Unknown to bridges that are older than this.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Request {
    pub step: Step,
    pub scope: Scope,
    pub mode: Mode,
    pub value: String,
    /// By how much decimal numbers may differ. Empty for what a game displays:
    /// 100 finds 99.6 and 25.5 finds 25.52.
    pub tolerance: String,
    /// A type or one of `GROUPS`. Empty for all, but texts only if one is entered.
    pub kind: String,
    /// Parts of the names of candidates, in any case.
    pub object: String,
    pub class: String,
    pub field: String,
    /// Omit Unreal UI objects, which often hold temporary display values.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub skip_widgets: bool,
    /// The most values that a first scan records. 0 for what the bridge likes.
    pub limit: usize,
    /// Where a first scan looks. Ren'Py only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reach: Option<crate::variables::Reach>,
}

/// What `Request::kind` can be, and what the user reads.
pub const GROUPS: [(&str, &str); 18] = [
    ("", "All types"),
    ("Number", "Numbers"),
    ("Whole", "Whole numbers"),
    ("Decimal", "Decimal numbers"),
    ("Bool", "Bool"),
    ("Enum", "Enum"),
    ("Text", "Text"),
    ("SByte", "Int8 · SByte"),
    ("Byte", "UInt8 · Byte"),
    ("Short", "Int16 · Short"),
    ("UShort", "UInt16 · UShort"),
    ("Int", "Int32 · Int"),
    ("UInt", "UInt32 · UInt"),
    // Unsigned ones are sent as Long, too.
    ("Long", "Int64 · Long"),
    ("Float", "Float"),
    ("Double", "Double"),
    ("String", "String"),
    ("Name", "FName"),
];

/// How a scan went, as part of every snapshot. `UnityState::matches` is the number
/// of values and `UnityState::searching` whether a scan is running.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Report {
    /// The runtime of the game, such as "Unity IL2CPP".
    pub engine: String,
    /// Another one for every start of the game. Candidates do not outlive it.
    pub run: String,
    /// Finished scans since the last New Scan. 0 if there is nothing to go on with.
    pub generation: u32,
    /// When the last one ended, in seconds since 1970.
    pub time: u64,
    pub scope: Scope,
    pub mode: Mode,
    /// To how many objects the values belong.
    pub objects: usize,
    /// Candidates which the last scan lost because their object was gone.
    pub lost: usize,
    /// Candidates which belong to another object with the same path now, as after
    /// loading a save. Ren'Py only.
    pub replaced: usize,
    /// Of the running scan, in objects or values.
    pub done: usize,
    pub total: usize,
    /// The first scan stopped at its limit.
    pub cut: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Sample {
    /// Also flags as 0 and 1, and the number of an enum.
    Whole(i128),
    Real(f64),
    Text(Arc<str>),
}

#[derive(Clone, Copy, PartialEq)]
enum Class {
    Whole,
    Real,
    Flag,
    Enum,
    Text,
    Other,
}

impl Class {
    fn of(kind: &str) -> Self {
        match kind {
            "SByte" | "Byte" | "Short" | "UShort" | "Int" | "UInt" | "Long" => Self::Whole,
            "Float" | "Double" => Self::Real,
            "Bool" => Self::Flag,
            "Enum" => Self::Enum,
            "String" | "Name" | "Text" => Self::Text,
            _ => Self::Other,
        }
    }
}

/// What was entered.
#[derive(Clone, Debug, PartialEq)]
enum Want {
    Nothing,
    Flag(bool),
    Text(String),
    Number {
        whole: Option<i128>,
        real: f64,
        /// The last digit: 1 for 25 and 0.1 for 25.5.
        unit: f64,
    },
}

/// What a scan keeps.
#[derive(Clone, Debug, PartialEq)]
pub struct Goal {
    mode: Mode,
    kind: String,
    want: Want,
    tolerance: Option<f64>,
    first: bool,
}

fn number(text: &str) -> Option<Want> {
    let plain = |c: char| c.is_ascii_digit() || matches!(c, '+' | '-' | '.' | 'e' | 'E');
    let word = text.trim_start_matches(['+', '-']);
    let known = ["nan", "inf", "infinity"].iter();
    if !text.chars().all(plain) && !known.clone().any(|k| word.eq_ignore_ascii_case(k)) {
        return None;
    }
    let real: f64 = text.parse().ok()?;
    let decimals = text.split_once('.').map_or(0, |(_, d)| d.len().min(15));
    let whole = text.parse().ok();
    let whole = whole.or_else(|| {
        (real.fract() == 0. && real.abs() < 9_007_199_254_740_992.).then_some(real as i128)
    });
    let unit = 0.1f64.powi(decimals as i32);
    Some(Want::Number { whole, real, unit })
}

impl Goal {
    pub fn new(request: &Request) -> Result<Self, String> {
        let &Request { mode, step, .. } = request;
        let first = step == Step::First;
        let text = request.value.trim();
        let kind = request.kind.clone();
        let class = match &*kind {
            "Text" => Class::Text,
            "Number" | "Whole" | "Decimal" => Class::Whole,
            kind => Class::of(kind),
        };
        if first && mode.relative() {
            return Err("This needs an earlier scan to compare with.".into());
        }
        if mode.numeric() && matches!(class, Class::Flag | Class::Enum | Class::Text) {
            return Err("Only numbers can be compared like this.".into());
        }
        let flag = match text.to_ascii_lowercase().as_str() {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        };
        let want = if !mode.takes_value() {
            Want::Nothing
        } else if class == Class::Text {
            Want::Text(request.value.clone())
        } else if class == Class::Flag {
            let flag = flag.or(match text {
                "1" => Some(true),
                "0" => Some(false),
                _ => None,
            });
            Want::Flag(flag.ok_or("Enter true or false.")?)
        } else if let Some(number) = number(text) {
            number
        } else if mode != Mode::Exact || text.is_empty() || !kind.is_empty() && class != Class::Enum
        {
            return Err("Enter a number.".into());
        } else if let Some(flag) = flag.filter(|_| class != Class::Enum) {
            Want::Flag(flag)
        } else {
            Want::Text(text.into())
        };
        if let Want::Number { real, .. } = want {
            let finite = real.is_finite() || mode == Mode::Exact;
            let positive = real > 0. || !matches!(mode, Mode::IncreasedBy | Mode::DecreasedBy);
            if !finite || !positive {
                return Err(if finite {
                    "Enter a number above 0."
                } else {
                    "Enter a number."
                }
                .into());
            }
        }
        let tolerance = match request.tolerance.trim() {
            "" => None,
            text => Some(
                text.parse()
                    .ok()
                    .filter(|t: &f64| t.is_finite() && *t >= 0.)
                    .ok_or("The tolerance has to be a number of 0 or more.")?,
            ),
        };
        Ok(Self {
            mode,
            kind,
            want,
            tolerance,
            first,
        })
    }

    pub fn any(&self) -> bool {
        self.mode == Mode::Unknown
    }

    /// Whether values of a type are compared at all.
    pub fn covers(&self, kind: &str) -> bool {
        let class = Class::of(kind);
        let fits = match &*self.kind {
            // A scan of everything would record all texts of the game.
            "" => class != Class::Text || !self.first || matches!(self.want, Want::Text(_)),
            "Number" => matches!(class, Class::Whole | Class::Real),
            "Whole" => class == Class::Whole,
            "Decimal" => class == Class::Real,
            "Text" => class == Class::Text,
            exact => kind == exact,
        };
        let wanted = match &self.want {
            Want::Nothing => class != Class::Other,
            Want::Flag(_) => class == Class::Flag,
            Want::Text(_) => matches!(class, Class::Text | Class::Enum),
            // The number of an enum is not on screen, so it has to be asked for.
            Want::Number { .. } => {
                matches!(class, Class::Whole | Class::Real)
                    || class == Class::Enum && self.kind == "Enum"
            }
        };
        fits && wanted
    }

    /// `last` is the value at the last scan, if there was one, and `name` that of
    /// an enum. Infinity is larger than every number. NaN equals only itself and
    /// is neither larger nor smaller than anything.
    pub fn keeps(
        &self,
        kind: &str,
        now: &Sample,
        last: Option<&Sample>,
        name: impl FnOnce() -> Option<String>,
    ) -> bool {
        use Sample::*;
        if !self.covers(kind) {
            return false;
        }
        let near =
            |a: f64, b: f64, by: f64| a == b || a.is_nan() && b.is_nan() || (a - b).abs() <= by;
        if !self.mode.relative() {
            return match (&self.want, now) {
                (Want::Nothing, _) => true,
                (Want::Flag(flag), Whole(now)) => (*now != 0) == *flag,
                (Want::Text(text), Text(now)) => now.eq_ignore_ascii_case(text),
                (Want::Text(text), Whole(_)) => {
                    name().is_some_and(|n| n.eq_ignore_ascii_case(text))
                }
                (Want::Number { whole, real, .. }, Whole(now)) => match (self.mode, whole) {
                    (Mode::Exact, whole) => *whole == Some(*now),
                    (Mode::Greater, Some(whole)) => now > whole,
                    (Mode::Greater, None) => *now as f64 > *real,
                    (_, Some(whole)) => now < whole,
                    (_, None) => (*now as f64) < *real,
                },
                (Want::Number { real, unit, .. }, Real(now)) => match self.mode {
                    Mode::Exact => {
                        // As the game would store it.
                        let real = if kind == "Float" {
                            f64::from(*real as f32)
                        } else {
                            *real
                        };
                        near(*now, real, self.tolerance.unwrap_or(unit / 2.))
                    }
                    Mode::Greater => now > real,
                    _ => now < real,
                },
                _ => false,
            };
        }
        let by = self.tolerance.unwrap_or(0.);
        match (now, last) {
            (Text(now), Some(Text(last))) => match self.mode {
                Mode::Changed => now != last,
                Mode::Unchanged => now == last,
                _ => false,
            },
            (Whole(now), Some(Whole(last))) => match (self.mode, &self.want) {
                (Mode::Changed, _) => now != last,
                (Mode::Unchanged, _) => now == last,
                (Mode::Increased, _) => now > last,
                (Mode::Decreased, _) => now < last,
                (Mode::IncreasedBy, Want::Number { whole, .. }) => *whole == Some(now - last),
                (_, Want::Number { whole, .. }) => *whole == Some(last - now),
                _ => false,
            },
            (Real(now), Some(Real(last))) => match (self.mode, &self.want) {
                (Mode::Changed, _) => !near(*now, *last, by),
                (Mode::Unchanged, _) => near(*now, *last, by),
                (Mode::Increased, _) => now > last && now - last > by,
                (Mode::Decreased, _) => now < last && last - now > by,
                (mode, Want::Number { real, unit, .. }) => {
                    // Both ends were rounded on screen, so a whole digit may be missing.
                    let by = self.tolerance.unwrap_or(*unit);
                    let up = if mode == Mode::IncreasedBy {
                        now - last
                    } else {
                        last - now
                    };
                    up > 0. && (up - real).abs() <= by
                }
                _ => false,
            },
            _ => false,
        }
    }
}

/// The parts of names which a scan looks for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Names {
    object: String,
    class: String,
    field: String,
}

impl Names {
    pub fn new(request: &Request) -> Self {
        let plain = |text: &str| text.trim().to_lowercase();
        Self {
            object: plain(&request.object),
            class: plain(&request.class),
            field: plain(&request.field),
        }
    }

    pub fn any(&self) -> bool {
        self.object.is_empty() && self.class.is_empty() && self.field.is_empty()
    }

    pub fn object(&self, object: &str, class: &str) -> bool {
        let fits = |text: &str, part: &str| part.is_empty() || text.to_lowercase().contains(part);
        fits(object, &self.object) && fits(class, &self.class)
    }

    /// The name is only made if it is needed.
    pub fn field(&self, name: impl FnOnce() -> String) -> bool {
        self.field.is_empty() || name().to_lowercase().contains(&self.field)
    }
}

/// Such as `first exact 100 class=Hero`. A value without a name is the number.
#[cfg(test)]
pub(crate) fn request(text: &str) -> Request {
    let words: Vec<_> = text.split(' ').collect();
    let mut fields = serde_json::Map::new();
    for (i, word) in words.iter().enumerate() {
        let (name, value) = word
            .split_once('=')
            .unwrap_or_else(|| (["step", "mode", "value"][i], word));
        if name == "skip_widgets" {
            fields.insert(name.into(), value.parse::<bool>().unwrap().into());
            continue;
        }
        let number = value.parse::<u64>().ok().filter(|_| name == "limit");
        fields.insert(name.into(), number.map_or(value.into(), Into::into));
    }
    serde_json::from_value(fields.into()).expect(text)
}

/// One line of tests/scan_rules.txt: what is asked for, the value and the answer.
#[cfg(test)]
pub(crate) type Rule = (Request, String, String, String, bool);

#[cfg(test)]
pub(crate) fn rules() -> Vec<Rule> {
    let word = |text: &str| serde_json::Value::from(text);
    include_str!("../tests/scan_rules.txt")
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| {
            let parts: Vec<_> = line.split('|').map(str::trim).collect();
            let [mode, value, tolerance, kind, step, of, last, now, kept] = parts[..] else {
                panic!("{line}");
            };
            let request = Request {
                step: serde_json::from_value(word(step)).expect(line),
                mode: serde_json::from_value(word(mode)).expect(line),
                value: value.into(),
                tolerance: tolerance.into(),
                kind: kind.into(),
                ..Default::default()
            };
            assert!(["yes", "no"].contains(&kept), "{line}");
            (request, of.into(), last.into(), now.into(), kept == "yes")
        })
        .collect()
}

#[test]
fn rules_hold() {
    let sample = |kind: &str, text: &str| match kind {
        "Bool" => Sample::Whole((text == "true").into()),
        "Enum" => Sample::Whole(text.split_once(':').unwrap().0.parse().unwrap()),
        "Float" => Sample::Real(text.parse::<f32>().unwrap().into()),
        "Double" => Sample::Real(text.parse().unwrap()),
        "String" | "Name" => Sample::Text(text.into()),
        _ => Sample::Whole(text.parse().unwrap()),
    };
    let rules = rules();
    assert!(rules.len() > 90);
    for (request, kind, last, now, kept) in rules {
        let goal = Goal::new(&request).unwrap_or_else(|e| panic!("{request:?}: {e}"));
        let last = (request.step == Step::Next).then(|| sample(&kind, &last));
        let name = || Some(now.split_once(':')?.1.to_owned());
        let result = goal.keeps(&kind, &sample(&kind, &now), last.as_ref(), name);
        assert_eq!(result, kept, "{request:?} {kind} {last:?} {now}");
    }
}

#[test]
fn wrong_requests_are_refused() {
    let goal = |step, mode, value: &str, tolerance: &str, kind: &str| {
        Goal::new(&Request {
            step,
            mode,
            value: value.into(),
            tolerance: tolerance.into(),
            kind: kind.into(),
            ..Default::default()
        })
    };
    use Step::{First, Next};
    for mode in Mode::ALL {
        assert_eq!(goal(First, mode, "1", "", "").is_err(), mode.relative());
        assert!(goal(Next, mode, "1", "", "").is_ok());
        assert_eq!(goal(Next, mode, "", "", "").is_err(), mode.takes_value());
        assert_eq!(
            goal(Next, mode, "x", "", "Int").is_err(),
            mode.takes_value()
        );
    }
    for (mode, value, tolerance, kind) in [
        (Mode::Greater, "nan", "", ""),
        (Mode::Greater, "1", "", "Bool"),
        (Mode::IncreasedBy, "0", "", ""),
        (Mode::IncreasedBy, "-3", "", ""),
        (Mode::DecreasedBy, "inf", "", ""),
        (Mode::Exact, "2", "", "Bool"),
        (Mode::Exact, "1", "-1", ""),
        (Mode::Exact, "1", "nan", ""),
        (Mode::Exact, "1", "a", ""),
        (Mode::Exact, "infinitely", "", "Float"),
    ] {
        assert!(goal(Next, mode, value, tolerance, kind).is_err(), "{value}");
    }
    let names = Names::new(&Request {
        object: " hero".into(),
        field: "HP".into(),
        ..Default::default()
    });
    assert!(names.object("BP_Hero_2", "Stats") && !names.object("Wolf", "Hero"));
    assert!(names.field(|| "stats.hp".into()) && !names.field(|| "mana".into()));
    assert!(!names.any() && Names::default().any());
}
