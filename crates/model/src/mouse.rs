//! Which mouse this is, what it can do, and the names of its buttons.
use crate::device::{DeviceSpec, DpiRange, Factory};
use crate::{Action, Lighting, Lights};
use serde::{Deserialize, Serialize};

/// Linux button codes. Source: `linux/input-event-codes.h`.
/// The kernel numbers HID mouse buttons in order from here, so button 4, which programs treat as
/// "back", is `BTN_SIDE` and not `BTN_BACK`. Source: `drivers/hid/hid-input.c`.
pub const BTN_LEFT: u16 = 0x110;
pub const BTN_RIGHT: u16 = 0x111;
pub const BTN_MIDDLE: u16 = 0x112;
pub const BTN_SIDE: u16 = 0x113;
pub const BTN_EXTRA: u16 = 0x114;

/// What the virtual keyboard offers: up to `KEY_MICMUTE`, without SysRq (which is Print Screen
/// too), power, sleep, wake-up and suspend, which no button of a mouse should be able to press.
/// Codes above that are rare on keyboards. Source of the codes: `linux/input-event-codes.h`.
pub fn is_on_keyboard(code: u16) -> bool {
    matches!(code, 1..=248) && !matches!(code, 99 | 116 | 142 | 143 | 205)
}

/// The buttons 1 to 16 of a mouse: `BTN_MOUSE` up to before `BTN_JOYSTICK`, where the kernel puts
/// them. Source: `linux/input-event-codes.h` and `drivers/hid/hid-input.c`.
pub const MOUSE_BUTTONS: std::ops::RangeInclusive<u16> = 0x110..=0x11f;

/// `KEY_ESC` to `KEY_DELETE`: whatever can send one of these may be used to type.
/// Source: `linux/input-event-codes.h`.
pub const TYPING: std::ops::RangeInclusive<u16> = 1..=111;

/// The last code there is. Source: `linux/input-event-codes.h`.
pub const KEY_MAX: u16 = 0x2ff;

/// What every virtual mouse offers, whatever the real one has: `BTN_LEFT` to `BTN_TASK`.
pub const COMMON_BUTTONS: std::ops::RangeInclusive<u16> = 0x110..=0x117;

/// Mice on any other bus, virtual ones included, are left alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Bus {
    Usb,
    Bluetooth,
}

impl Bus {
    /// From the bus number in sysfs. Source: `BUS_*` in `linux/input.h`.
    pub fn from_linux(bus: u16) -> Option<Self> {
        match bus {
            0x03 => Some(Bus::Usb),
            0x05 => Some(Bus::Bluetooth),
            _ => None,
        }
    }
}

/// The model of a mouse and how it is connected. Two mice of the same model have the same id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct MouseId {
    pub bus: Bus,
    pub vendor: u16,
    /// Of the receiver, when `child` is set.
    pub product: u16,
    /// Identifies the mouse behind a receiver that serves several (Logitech calls it WPID).
    /// Linux shows such a mouse as a device of its own with this number as its product; whoever
    /// reads sysfs must look at the parent and fill in both, so that the generic and the native
    /// path agree on who the mouse is.
    #[serde(default)]
    pub child: Option<u16>,
}

/// Which way the presses of a mouse reach us.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Path {
    /// Linux input events, held back with a grab. Works with any mouse.
    Generic,
    /// The protocol of the maker.
    Native,
}

/// What happens to a changed setting when the mouse is switched off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lifetime {
    Temporary,
    /// Written into the mouse. Changes only when the user asks for it, never with a profile, so
    /// `Config::validate` refuses it inside profiles.
    Stored,
}

/// A setting inside the mouse. Only a family driver can change one, so it always takes the native
/// path, and the driver is who declares the lifetime. When unsure it declares `Stored`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Setting<T> {
    pub values: T,
    pub lifetime: Lifetime,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Buttons {
    pub path: Path,
    /// As returned by `Mouse::canonical`. Never the left button.
    pub remappable: Vec<ButtonId>,
}

/// `None` means that this mouse, here and now, does not offer it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Capabilities {
    pub buttons: Option<Buttons>,
    pub dpi: Option<Setting<Vec<DpiRange>>>,
    pub report_rates_hz: Option<Setting<Vec<u16>>>,
    pub lights: Option<Setting<Lights>>,
}

/// A connected mouse. Complete without a device file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Mouse {
    pub id: MouseId,
    pub name: String,
    pub spec: Option<DeviceSpec>,
    pub capabilities: Capabilities,
}

impl Mouse {
    /// The name of its model in the settings and in the names of files: the id from its device file,
    /// or its numbers, such as `usb-1234-5678`. Two mice of the same model share their settings,
    /// because nothing but a serial number tells them apart.
    pub fn model(&self) -> String {
        let id = &self.id;
        let bus = match id.bus {
            Bus::Usb => "usb",
            Bus::Bluetooth => "bluetooth",
        };
        let product = id.child.unwrap_or(id.product);
        let by_number = || format!("{bus}-{:04x}-{product:04x}", id.vendor);
        let spec = self.spec.as_ref();
        spec.map_or_else(by_number, |s| s.id.clone())
    }

    /// One button, one name: the id from the device file if it has that button, otherwise the
    /// Linux code. Events and capabilities carry this name; a configuration may use either.
    pub fn canonical(&self, id: &ButtonId) -> ButtonId {
        if let (ButtonId::Linux(code), Some(spec)) = (id, &self.spec)
            && let Some(b) = spec.buttons.iter().find(|b| b.code() == Some(*code))
        {
            return b.id.clone();
        }
        id.clone()
    }

    /// It has a button for the next profile. Until the mouse is ours, that goes through the profiles
    /// which are stored in the mouse.
    pub fn has_profile_button(&self) -> bool {
        let spec = self.spec.as_ref();
        spec.is_some_and(|spec| spec.has(Factory::NextProfile))
    }

    /// The left click must survive any mistake and any crash, so nothing may take it over.
    pub fn is_left(&self, id: &ButtonId) -> bool {
        self.canonical(id) == self.canonical(&ButtonId::Linux(BTN_LEFT))
    }

    /// Whether our virtual devices for this mouse can send this key code. They ignore any other,
    /// so a button set to it would do nothing without a word.
    pub fn can_send(&self, code: u16) -> bool {
        let own = || {
            let buttons = self.capabilities.buttons.iter();
            buttons
                .flat_map(|b| &b.remappable)
                .any(|id| *id == self.canonical(&ButtonId::Linux(code)))
        };
        is_on_keyboard(code) || COMMON_BUTTONS.contains(&code) || own()
    }

    /// Why its lights cannot be like this, in a few words. `None`: they can.
    pub fn cannot_light(&self, wanted: &Lighting) -> Option<String> {
        match &self.capabilities.lights {
            None => Some("its lights cannot be changed here".into()),
            Some(s) if s.lifetime == Lifetime::Stored => {
                Some("it stores its lights, so they cannot change with the profile".into())
            }
            Some(s) => s.values.refuse(&wanted.effect),
        }
    }

    /// What `Action::Default` stands for when we have to do it ourselves. Never `Default`;
    /// `Disabled` when nobody knows.
    pub fn stock(&self, id: &ButtonId) -> Action {
        let id = self.canonical(id);
        if let Some(b) = self.spec.as_ref().and_then(|s| s.button(&id)) {
            return b.stock();
        }
        match id {
            ButtonId::Linux(key) => Action::Key {
                key,
                modifiers: vec![],
            },
            ButtonId::Named(_) => Action::Disabled,
        }
    }
}

/// A button on the mouse. Written as text: `back` for an id from the device file, `linux:275` for
/// a Linux key code, which needs no device file. Ids in device files cannot contain `:`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub enum ButtonId {
    Named(String),
    Linux(u16),
}

impl From<String> for ButtonId {
    /// Bad text becomes a name that no mouse has, which validation then reports. So does another
    /// spelling of a code, such as `linux:0275`: as the same button it would replace the first one
    /// in a map before anybody could notice.
    fn from(s: String) -> Self {
        let code = s.strip_prefix("linux:").and_then(|n| n.parse().ok());
        match code.map(ButtonId::Linux) {
            Some(id) if id.to_string() == s => id,
            _ => ButtonId::Named(s),
        }
    }
}

impl From<&str> for ButtonId {
    fn from(s: &str) -> Self {
        s.to_owned().into()
    }
}

impl From<ButtonId> for String {
    fn from(id: ButtonId) -> Self {
        id.to_string()
    }
}

impl std::fmt::Display for ButtonId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ButtonId::Named(name) => f.write_str(name),
            ButtonId::Linux(code) => write!(f, "linux:{code}"),
        }
    }
}

/// A button went down or up. Both paths deliver exactly this.
///
/// Rules for whoever sends one:
/// - `button` is the canonical name.
/// - Down and up alternate for each button. Autorepeat and repeated states are not events.
/// - Only buttons whose own effect was held back (grabbed, or muted in the mouse) are sent,
///   because the receiver performs the action, the stock one included. Anything else would
///   happen twice.
/// - A button that was sent down is sent up too, even if it stopped being handled in between.
///   The one exception is a mouse that disappears.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ButtonEvent {
    pub button: ButtonId,
    pub down: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
    ScrollUp,
    ScrollDown,
    ScrollLeft,
    ScrollRight,
}

impl MouseButton {
    /// `None` for the wheel, which Linux reports as movement.
    pub fn code(self) -> Option<u16> {
        match self {
            MouseButton::Left => Some(BTN_LEFT),
            MouseButton::Right => Some(BTN_RIGHT),
            MouseButton::Middle => Some(BTN_MIDDLE),
            MouseButton::Back => Some(BTN_SIDE),
            MouseButton::Forward => Some(BTN_EXTRA),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two spellings of one button would silently replace each other in a map.
    #[test]
    fn every_button_id_has_one_spelling() {
        for good in ["linux:0", "linux:275", "linux:65535"] {
            assert!(matches!(ButtonId::from(good), ButtonId::Linux(_)));
        }
        for text in [
            "linux:275",
            "linux:0275",
            "linux:+275",
            "linux: 275",
            "linux:65536",
            "linux:-1",
            "linux:",
            "Linux:275",
            "back",
            "",
        ] {
            assert_eq!(ButtonId::from(text).to_string(), text);
        }
    }
}
