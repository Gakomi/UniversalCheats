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
            // gilrs makes buttons of these itself, except of those we named.
            EventType::AxisChanged(axis @ (Axis::DPadX | Axis::DPadY), value, _) => {
                let [less, more] = if axis == Axis::DPadX {
                    [Button::DPadLeft, Button::DPadRight]
                } else {
                    [Button::DPadUp, Button::DPadDown]
                };
                let [now, before] = if value < 0. {
                    [less, more]
                } else {
                    [more, less]
                };
                self.change(id, Control::Button(before), false);
                (Control::Button(now), value.abs() > 0.5)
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

/// Linux 7.4 has a driver for the Switch 2 Pro Controller which numbers the
/// buttons anew. gilrs still has the old order for the same ID, so it names them
/// wrongly, and the D-pad not at all. The names here are the printed ones.
#[cfg(target_os = "linux")]
pub fn switch2(pad: gilrs::Gamepad<'_>, event: EventType) -> EventType {
    let ours = (pad.vendor_id(), pad.product_id()) == (Some(0x57e), Some(0x2069));
    let Some(fixed) = ours.then(|| renamed(event)).flatten() else {
        return event;
    };
    let devices = std::fs::read_dir("/sys/bus/hid/drivers/nintendo");
    let mut devices = devices.into_iter().flatten().flatten();
    if devices.any(|d| d.file_name().to_string_lossy().contains(":057E:2069.")) {
        fixed
    } else {
        event
    }
}

#[cfg(target_os = "linux")]
fn renamed(event: EventType) -> Option<EventType> {
    use EventType::*;
    let button = |code: gilrs::ev::Code| match code.into_u32() {
        0x1_0130 => Button::South,
        0x1_0131 => Button::East,
        0x1_0133 => Button::West,
        0x1_0134 => Button::North,
        0x1_0136 => Button::LeftTrigger,
        0x1_0137 => Button::RightTrigger,
        0x1_0138 => Button::LeftTrigger2,
        0x1_0139 => Button::RightTrigger2,
        0x1_013a => Button::Select,
        0x1_013b => Button::Start,
        0x1_013c => Button::Mode,
        0x1_013d => Button::LeftThumb,
        0x1_013e => Button::RightThumb,
        _ => Button::Unknown,
    };
    match event {
        ButtonPressed(_, code) => Some(ButtonPressed(button(code), code)),
        ButtonReleased(_, code) => Some(ButtonReleased(button(code), code)),
        AxisChanged(_, value, code) => match code.into_u32() {
            0x3_0010 => Some(AxisChanged(Axis::DPadX, value, code)),
            0x3_0011 => Some(AxisChanged(Axis::DPadY, value, code)),
            _ => None,
        },
        _ => None,
    }
}

/// A controller that Steam, or another program, reads directly from USB. Linux
/// has no input device for it meanwhile, so nobody else can use it.
#[cfg(target_os = "linux")]
pub fn taken() -> Option<String> {
    taken_in(std::path::Path::new("/sys/bus/usb/devices"))
}

#[cfg(target_os = "linux")]
fn taken_in(devices: &std::path::Path) -> Option<String> {
    let parts = std::fs::read_dir(devices).ok()?.flatten();
    parts.map(|part| part.path()).find_map(|part| {
        let read = |name: &str| {
            let text = std::fs::read_to_string(part.join(name)).ok()?;
            Some(text.trim().to_owned())
        };
        let driver = std::fs::read_link(part.join("driver")).ok()?;
        let usbfs = driver.ends_with("usbfs");
        // An input device, but no keyboard or mouse.
        let taken =
            usbfs && read("bInterfaceClass")? == "03" && read("bInterfaceProtocol")? == "00";
        // The part is a link into the directory of its device.
        let device = std::fs::canonicalize(&part).ok()?;
        let name = std::fs::read_to_string(device.parent()?.join("product"));
        name.ok()
            .filter(|_| taken)
            .map(|name| name.trim().to_owned())
    })
}

pub fn custom_matches(keys: [Option<Control>; 3], held: &[Control]) -> bool {
    keys.iter().flatten().count() == held.len()
        && !held.is_empty()
        && held.iter().all(|b| keys.contains(&Some(*b)))
}

#[cfg(target_os = "linux")]
#[test]
fn switch_2_controller_has_the_printed_names() {
    let code = |kind: u16, code: u16| -> gilrs::ev::Code {
        serde_json::from_value(serde_json::json!({"kind": kind, "code": code})).unwrap()
    };
    let mut pads = Pads::default();
    let mut send = |event| {
        let down = pads.event(0, renamed(event).unwrap());
        down.map(|(key, held)| (key.label(), held.len()))
    };
    // What gilrs calls them does not matter.
    let button = |n| EventType::ButtonPressed(Button::RightTrigger, code(1, n));
    assert_eq!(send(button(0x13a)), Some(("View".into(), 1)));
    assert_eq!(send(button(0x130)), Some(("A".into(), 2)));
    // GL has no name.
    assert_eq!(send(button(0x224)), Some(("Button 0x10224".into(), 3)));
    for n in [0x13a, 0x130, 0x224] {
        send(EventType::ButtonReleased(Button::South, code(1, n)));
    }
    let hat = |n, value| EventType::AxisChanged(Axis::Unknown, value, code(3, n));
    assert_eq!(send(hat(0x11, -1.)), Some(("D-pad Up".into(), 1)));
    assert_eq!(send(hat(0x11, 1.)), Some(("D-pad Down".into(), 1)));
    assert_eq!(send(hat(0x10, 1.)), Some(("D-pad Right".into(), 2)));
    assert_eq!(send(hat(0x11, 0.)), None);
    assert_eq!(send(hat(0x10, -1.)), Some(("D-pad Left".into(), 1)));
    let stick = EventType::AxisChanged(Axis::LeftStickX, 1., code(3, 0));
    assert!(renamed(stick).is_none());
}

#[cfg(target_os = "linux")]
#[test]
fn a_controller_taken_by_steam_is_named() {
    use std::{fs, os::unix::fs::symlink};
    let temp = tempfile::tempdir().unwrap();
    let list = temp.path().join("list");
    fs::create_dir(&list).unwrap();
    let add = |name: &str, driver: &str, protocol: &str| {
        let part = temp.path().join(name).join("part");
        fs::create_dir_all(&part).unwrap();
        fs::write(part.join("../product"), format!("{name}\n")).unwrap();
        fs::write(part.join("bInterfaceClass"), "03\n").unwrap();
        fs::write(part.join("bInterfaceProtocol"), format!("{protocol}\n")).unwrap();
        symlink(
            format!("/sys/bus/usb/drivers/{driver}"),
            part.join("driver"),
        )
        .unwrap();
        symlink(part, list.join(name)).unwrap();
    };
    add("Mouse in a virtual machine", "usbfs", "02");
    add("Free pad", "usbhid", "00");
    assert_eq!(taken_in(&list), None);
    add("Switch 2 Pro Controller", "usbfs", "00");
    assert_eq!(taken_in(&list).unwrap(), "Switch 2 Pro Controller");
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
