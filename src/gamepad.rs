use crate::config::PadCombo;
use gilrs::{Axis, Button, EventType};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Control {
    Button(Button),
    // Keep distinct codes for extra buttons without a gilrs mapping.
    Raw(u32),
}

impl Control {
    pub fn label(self) -> String {
        use Button::*;
        let button = match self {
            Self::Raw(code) => return format!("Button {code:#x}"),
            Self::Button(button) => button,
        };
        match button {
            South => "A",
            East => "B",
            West => "X",
            North => "Y",
            LeftTrigger => "L1",
            RightTrigger => "R1",
            LeftTrigger2 => "L2",
            RightTrigger2 => "R2",
            LeftThumb => "L3",
            RightThumb => "R3",
            Select => "View",
            Mode => "Guide",
            DPadUp => "D-pad Up",
            DPadDown => "D-pad Down",
            DPadLeft => "D-pad Left",
            DPadRight => "D-pad Right",
            _ => return format!("{button:?}"),
        }
        .into()
    }
}

pub struct Capture {
    start: Instant,
    device: Option<usize>,
    best: Vec<Control>,
}

impl Capture {
    pub fn new() -> Self {
        Self {
            start: Instant::now(),
            device: None,
            best: vec![],
        }
    }
    pub fn remaining(&self) -> Duration {
        Duration::from_millis(2500).saturating_sub(self.start.elapsed())
    }

    fn observe(&mut self, device: usize, held: &[Control]) {
        if *self.device.get_or_insert(device) == device && held.len() >= self.best.len() {
            self.best = held.to_vec();
        }
    }

    pub fn binding(&self) -> Option<PadCombo> {
        (1..=3)
            .contains(&self.best.len())
            .then(|| PadCombo::Custom(std::array::from_fn(|i| self.best.get(i).copied())))
    }

    /// The buttons so far and the time that is left.
    pub fn progress(&self) -> String {
        let keys = self
            .binding()
            .map_or_else(|| "Hold 1–3 buttons".into(), PadCombo::label);
        format!("{keys} · {:.1}s", self.remaining().as_secs_f32())
    }
}

#[derive(Default)]
pub struct Pads {
    held: HashMap<usize, Vec<Control>>,
    pub capture: Option<Capture>,
}

impl Pads {
    // Return only rising edges. gilrs reports analog triggers either as
    // buttons or Z axes depending on the Steam Input mapping.
    pub fn event(&mut self, id: usize, event: EventType) -> Option<(Control, &[Control])> {
        let (control, down) = match event {
            EventType::Connected | EventType::Disconnected => {
                self.held.remove(&id);
                if self.capture.as_ref().is_some_and(|c| c.device == Some(id)) {
                    self.capture = None;
                }
                return None;
            }
            EventType::ButtonPressed(b, code) | EventType::ButtonReleased(b, code) => {
                let key = if b == Button::Unknown {
                    Control::Raw(code.into_u32())
                } else {
                    Control::Button(b)
                };
                (key, matches!(event, EventType::ButtonPressed(..)))
            }
            EventType::AxisChanged(axis @ (Axis::LeftZ | Axis::RightZ), value, _) => {
                if (0.35..0.65).contains(&value) {
                    return None;
                }
                let button = if axis == Axis::LeftZ {
                    Button::LeftTrigger2
                } else {
                    Button::RightTrigger2
                };
                (Control::Button(button), value >= 0.65)
            }
            _ => return None,
        };
        self.change(id, control, down)
    }

    fn change(&mut self, id: usize, key: Control, down: bool) -> Option<(Control, &[Control])> {
        let held = self.held.entry(id).or_default();
        if !down {
            held.retain(|b| *b != key);
            return None;
        }
        if held.contains(&key) {
            return None;
        }
        held.push(key);
        if let Some(record) = &mut self.capture {
            record.observe(id, held);
            return None;
        }
        Some((key, held))
    }
}

pub fn custom_matches(keys: [Option<Control>; 3], held: &[Control]) -> bool {
    keys.iter().flatten().count() == held.len()
        && !held.is_empty()
        && held.iter().all(|b| keys.contains(&Some(*b)))
}

#[test]
fn capture_keeps_simultaneous_buttons_on_one_pad() {
    let mut pads = Pads {
        capture: Some(Capture::new()),
        ..Default::default()
    };
    let a = Control::Button(Button::South);
    let view = Control::Button(Button::Select);
    let paddle = Control::Raw(0x102c0);
    for (device, key, down) in [
        (0, a, true),
        (0, a, false),
        (0, view, true),
        (1, a, true),
        (0, paddle, true),
        (0, paddle, false),
    ] {
        assert!(pads.change(device, key, down).is_none());
    }
    let binding = pads.capture.take().unwrap().binding().unwrap();
    assert_eq!(binding.label(), "View + Button 0x102c0");
    let PadCombo::Custom(keys) = binding else {
        panic!()
    };
    assert!(custom_matches(keys, &[paddle, view]));
    assert!(!custom_matches(keys, &[view, paddle, a]));
    assert!(!custom_matches(keys, &[view]));
    assert!(pads.change(0, view, true).is_none());
    assert!(pads.change(0, paddle, true).is_some());
}

#[test]
fn capture_limits_and_settings_roundtrip() {
    let mut capture = Capture::new();
    assert!(capture.binding().is_none());
    let controls = [
        Button::Mode,
        Button::LeftTrigger,
        Button::RightTrigger,
        Button::Select,
    ]
    .map(Control::Button);
    for n in 1..=3 {
        capture.observe(1, &controls[..n]);
        let combo = capture.binding().unwrap();
        let json = serde_json::to_string(&combo).unwrap();
        assert_eq!(serde_json::from_str::<PadCombo>(&json).unwrap(), combo);
    }
    capture.observe(1, &controls);
    assert!(capture.binding().is_none());
}
