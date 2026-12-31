//! Device files: everything that differs between mice lives in `devices/*.toml`, not in code.
//! A file adds names, positions and what the mouse cannot tell about itself. It is never needed
//! for a mouse to work.
use crate::config::unique;
use crate::mistakes::{self, printable, quoted};
use crate::{Action, BTN_LEFT, Bus, ButtonId, KEY_MAX, MouseButton, MouseId, Problems, TYPING};
use include_dir::{Dir, include_dir};
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

static BUILTIN: Dir<'_> = include_dir!("$CARGO_MANIFEST_DIR/../../devices");

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceSpec {
    pub schema: u32,
    /// Same as the file name without `.toml`.
    pub id: String,
    pub name: String,
    pub status: Status,
    /// Whose protocol the mouse speaks. Leave out if none that we know: it then takes the
    /// generic path.
    #[serde(default)]
    pub family: Option<Family>,
    #[serde(rename = "match")]
    pub matches: Match,
    /// This and the next only for the simulated mouse: a real one is asked. Leave out what you do
    /// not know.
    #[serde(default)]
    pub dpi: Option<DpiRange>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub report_rates_hz: Vec<u16>,
    /// `hidpp` only: the button table (0x8110) after a power cycle, one HID button number per
    /// slot, 0 for none. Needed only for a mouse that answers zeros when asked. Measured, never guessed.
    #[serde(default)]
    pub factory_button_map: Option<Vec<u8>>,
    pub buttons: Vec<ButtonSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub leds: Vec<LedSpec>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Written from documentation; nobody has run it on the real mouse yet.
    Untested,
    /// Someone ran the checklist in docs/adding-a-mouse.md on the real mouse.
    Verified,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Family {
    /// Logitech HID++ 2.0.
    Hidpp,
}

/// Each entry is `vendor:product`, four lowercase hex digits each. One match is enough.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Match {
    /// With a cable, or with a receiver that belongs to this mouse alone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub usb: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bluetooth: Vec<String>,
    /// Behind a receiver that serves several mice: `MouseId::child`, whatever the receiver.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub receiver: Vec<String>,
}

impl Match {
    pub fn accepts(&self, id: &MouseId) -> bool {
        let (list, product) = match (id.child, id.bus) {
            (Some(child), _) => (&self.receiver, child),
            (None, Bus::Usb) => (&self.usb, id.product),
            (None, Bus::Bluetooth) => (&self.bluetooth, id.product),
        };
        list.contains(&format!("{:04x}:{product:04x}", id.vendor))
    }

    /// All of them, however the mouse is connected.
    pub fn ids(&self) -> impl Iterator<Item = &String> {
        self.usb.iter().chain(&self.bluetooth).chain(&self.receiver)
    }

    /// Whether there is a mouse for both.
    pub fn overlaps(&self, other: &Match) -> bool {
        let lists = [
            (&self.usb, &other.usb),
            (&self.bluetooth, &other.bluetooth),
            (&self.receiver, &other.receiver),
        ];
        lists.iter().any(|(a, b)| a.iter().any(|id| b.contains(id)))
    }
}

/// Receivers that people use with several mice, or with another one than the one they came with. So
/// their number says nothing about the mouse. Sources: `logitech_receiver/base_usb.py` of Solaar
/// 1.1.20, and for c547 its `docs/devices`, where it is seen with a PRO X.
const RECEIVERS: &[&str] = &[
    "046d:c517",
    "046d:c518",
    "046d:c51a",
    "046d:c51b",
    "046d:c521",
    "046d:c525",
    "046d:c526",
    "046d:c52b",
    "046d:c52e",
    "046d:c52f",
    "046d:c531",
    "046d:c532",
    "046d:c534",
    "046d:c535",
    "046d:c537",
    "046d:c539",
    "046d:c53a",
    "046d:c53d",
    "046d:c53f",
    "046d:c541",
    "046d:c545",
    "046d:c547",
    "046d:c548",
    "046d:c54d",
    "17ef:6042",
];

/// Receivers for a mouse and a keyboard. With a file in devices/ and its udev rule every program of
/// the person could read that keyboard.
/// Source: the names in `usb.ids` (linux-usb.org).
const WITH_A_KEYBOARD: &[&str] = &[
    "03f0:0b0c",
    "03f0:0f0c",
    "0425:0101",
    "045e:071f",
    "046a:0008",
    "046a:002a",
    "046d:c503",
    "046d:c504",
    "046d:c505",
    "046d:c509",
    "04f2:1061",
    "04fc:05d8",
    "05af:0809",
    "0603:0002",
    "062a:0102",
    "062a:4101",
    "1020:0106",
    "17ef:6022",
    "17ef:6032",
    "17ef:609b",
    "1bcf:05c5",
    "1bcf:05cf",
    "1d57:0005",
    "1d57:32da",
    "1d57:ac01",
    "1d57:fa20",
];

/// Whether only a receiver can be seen here, and not which mouse is behind it.
pub fn is_receiver(id: &MouseId) -> bool {
    let number = format!("{:04x}:{:04x}", id.vendor, id.product);
    id.child.is_none() && RECEIVERS.contains(&number.as_str())
}

/// Logitech gaming mice on a cable that can tell what their buttons do, so they need no file. Only
/// mice, never a receiver or a keyboard: each has a line in packaging/udev/70-ratonera.rules, which
/// lets every program of the person talk to it.
/// Source: `data/devices` of libratbag, those with `Driver=hidpp20` and onboard profiles. Nobody has tried them
/// with Ratonera yet.
const DESCRIBE_THEMSELVES: &[&str] = &[
    "046d:c07d", // G502 Proteus Core
    "046d:c07e", // G402
    "046d:c07f", // G302
    "046d:c080", // G303
    "046d:c081", // G900
    "046d:c082", // G403 Wireless
    "046d:c083", // G403
    "046d:c084", // G102, G203
    "046d:c085", // G Pro
    "046d:c086", // G903
    "046d:c087", // G703
    "046d:c088", // G Pro Wireless
    "046d:c08b", // G502 HERO
    "046d:c08c", // G Pro
    "046d:c08d", // G502 LIGHTSPEED
    "046d:c08e", // MX518
    "046d:c08f", // G403 HERO
    "046d:c090", // G703 HERO
    "046d:c091", // G903 HERO
    "046d:c092", // G102, G203 LIGHTSYNC
    "046d:c094", // G Pro X Superlight
    "046d:c096", // G705
    "046d:c097", // G303 Shroud Edition
    "046d:c098", // G502 X LIGHTSPEED
    "046d:c099", // G502 X
    "046d:c09d", // G102, G203 LIGHTSYNC
    "046d:c332", // G502 Proteus Spectrum
];

/// Whether to ask the mouse itself when it has no file.
pub fn describes_itself(id: &MouseId) -> bool {
    let number = format!("{:04x}:{:04x}", id.vendor, id.product);
    id.bus == Bus::Usb && id.child.is_none() && DESCRIBE_THEMSELVES.contains(&number.as_str())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DpiRange {
    pub min: u16,
    /// Equal to `min` for a single value.
    pub max: u16,
    /// Above 0.
    pub step: u16,
}
impl DpiRange {
    pub fn accepts(&self, dpi: u16) -> bool {
        (self.min..=self.max).contains(&dpi) && (dpi - self.min).is_multiple_of(self.step)
    }

    /// The largest that it accepts: `max` need not be a whole number of steps away from `min`.
    pub fn last(&self) -> u16 {
        let beyond = (self.max - self.min).checked_rem(self.step);
        self.max - beyond.unwrap_or(0)
    }
}

/// Exactly one of `native`, `linux_code` and `factory`: whoever takes over the work of a button has to
/// know what it is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ButtonSpec {
    pub id: ButtonId,
    pub label: String,
    /// Where it is on the mouse, or how to press it, for someone who does not know its name. Shown
    /// in brackets after the label.
    #[serde(default, rename = "where")]
    pub hint: Option<String>,
    /// What the button sends when nobody remaps it, if it is a plain mouse button.
    #[serde(default)]
    pub native: Option<MouseButton>,
    /// The same for a button beyond the usual five: the code Linux reports for it. A mouse that
    /// can type is a keyboard too, whose keys are only passed on, so no code of `TYPING`.
    #[serde(default)]
    pub linux_code: Option<u16>,
    /// The function the mouse performs by itself, for a button Linux never sees.
    #[serde(default)]
    pub factory: Option<Factory>,
    /// `hidpp` only: bit in the 0x8110 button state, counted from the least significant.
    /// Leave out until known.
    #[serde(default)]
    pub spy_bit: Option<u8>,
    /// Marker on the drawing: 0..1 from the top left corner.
    pub at: [f32; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Factory {
    DpiShift,
    DpiUp,
    DpiDown,
    DpiCycle,
    NextProfile,
}

impl ButtonSpec {
    /// The code Linux reports for this button, if it reports one.
    pub fn code(&self) -> Option<u16> {
        self.linux_code
            .or_else(|| self.native.and_then(MouseButton::code))
    }

    /// See `Mouse::stock`.
    pub fn stock(&self) -> Action {
        match (self.native, self.linux_code, self.factory) {
            (Some(button), ..) => Action::Mouse { button },
            (_, Some(key), _) => Action::Key {
                key,
                modifiers: vec![],
            },
            (.., Some(Factory::DpiShift)) => Action::DpiShift,
            (.., Some(Factory::DpiUp)) => Action::DpiUp,
            (.., Some(Factory::DpiDown)) => Action::DpiDown,
            (.., Some(Factory::DpiCycle)) => Action::DpiCycle,
            (.., Some(Factory::NextProfile)) => Action::NextProfile,
            (None, None, None) => Action::Disabled,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LedSpec {
    /// Number the mouse uses for this light; for `hidpp`, the zone id of 0x8081.
    pub id: u8,
    pub at: [f32; 2],
}

impl DeviceSpec {
    /// Of the file of one mouse. Ours have a few thousand.
    pub const MAX_BYTES: usize = 64 * 1024;

    /// Everything that is wrong is reported at once.
    pub fn parse(text: &str) -> Result<Self, Problems> {
        let d: DeviceSpec = toml::from_str(text).map_err(|_| mistakes::of(text))?;
        d.check().map_err(Problems::cut)?;
        Ok(d)
    }

    /// Whether it has the name of a mouse that it is not for: one that Ratonera knows, or one
    /// without a file (`Mouse::model`). The two would share their settings.
    pub fn has_anothers_id(&self) -> bool {
        let m = &self.matches;
        let numbers = [
            ("usb", &m.usb),
            ("usb", &m.receiver),
            ("bluetooth", &m.bluetooth),
        ];
        let is_own = |(bus, ids): &(&str, &Vec<String>)| {
            let mut names = ids
                .iter()
                .map(|id| format!("{bus}-{}", id.replace(':', "-")));
            names.any(|name| name == self.id)
        };
        let number = ["usb-", "bluetooth-"]
            .iter()
            .find_map(|bus| self.id.strip_prefix(bus));
        let is_number = number.is_some_and(|n| is_usb_id(&n.replacen('-', ":", 1)));
        is_number && !numbers.iter().any(is_own)
            || named(&self.id).is_some_and(|ours| !ours.matches.overlaps(m))
    }

    /// It has a button with this work.
    pub fn has(&self, work: Factory) -> bool {
        self.buttons.iter().any(|b| b.factory == Some(work))
    }

    pub fn button(&self, id: &ButtonId) -> Option<&ButtonSpec> {
        self.buttons.iter().find(|b| &b.id == id)
    }

    /// Messages are for someone writing their first device file.
    pub fn check(&self) -> Result<(), Problems> {
        let mut bad = vec![];
        let mut need = |ok: bool, message: String| {
            if !ok {
                bad.push(message);
            }
        };
        let m = &self.matches;
        need(self.schema == 1, "schema must be 1".into());
        need(
            // It is the name of a file too.
            is_id(&self.id),
            format!("id may contain only {OF_AN_ID}"),
        );
        need(is_a_line(&self.name), format!("name needs {A_LINE}"));
        need(
            m.ids().next().is_some(),
            "[match] needs at least one usb, bluetooth or receiver id".into(),
        );
        for id in &m.receiver {
            need(
                !m.usb.contains(id),
                format!(
                    "[match]: '{}' is in usb and in receiver. Behind a receiver that works with \
                     several mice it belongs only into receiver",
                    quoted(id)
                ),
            );
        }
        for id in m.ids() {
            need(
                !["0003:", "0005:"].iter().any(|bus| id.starts_with(bus)),
                format!(
                    "[match]: '{}' begins with the number of the bus. The vendor and the product \
                     come after it",
                    quoted(id)
                ),
            );
            need(
                is_usb_id(id),
                format!(
                    "[match]: '{}' must look like \"046d:c095\", in lowercase",
                    quoted(id)
                ),
            );
            need(
                !RECEIVERS.contains(&id.as_str()),
                format!(
                    "[match]: '{id}' is a receiver that works with other mice too. Take the number \
                     of the mouse behind it: receiver = [\"046d:4099\"]"
                ),
            );
        }
        if let Some(d) = self.dpi {
            need(
                d.step > 0 && d.min <= d.max,
                "[dpi] needs min up to max and a step above 0".into(),
            );
        }
        need(
            !self.report_rates_hz.contains(&0),
            "report_rates_hz cannot contain 0".into(),
        );

        need(
            unique(self.buttons.iter().map(|b| &b.id)),
            "two buttons share an id".into(),
        );
        need(
            unique(self.buttons.iter().filter_map(ButtonSpec::code)),
            "two buttons send the same thing (native or linux_code)".into(),
        );
        need(
            unique(self.buttons.iter().filter_map(|b| b.spy_bit)),
            "two buttons share a spy_bit".into(),
        );
        need(
            self.left().is_some(),
            "one button needs native = \"left\"".into(),
        );
        for b in &self.buttons {
            let id = quoted(&b.id);
            need(
                matches!(&b.id, ButtonId::Named(n) if is_plain(n, "")),
                format!("button '{id}': an id may contain only a-z, 0-9 and _"),
            );
            need(
                is_a_line(&b.label),
                format!("button '{id}': 'label' needs {A_LINE}"),
            );
            need(
                b.hint.as_ref().is_none_or(|h| is_a_line(h)),
                format!("button '{id}': 'where' needs {A_LINE}"),
            );
            need(
                inside(&b.at),
                format!("button '{id}': 'at' goes from 0 to 1"),
            );
            let sources = [
                b.native.is_some(),
                b.linux_code.is_some(),
                b.factory.is_some(),
            ];
            need(
                sources.iter().filter(|s| **s).count() <= 1,
                format!("button '{id}': use only one of native, linux_code and factory"),
            );
            need(
                sources.contains(&true),
                format!(
                    "button '{id}': say what it sends, with native or linux_code. If you do not \
                     know, leave the button out"
                ),
            );
            need(
                b.linux_code != Some(BTN_LEFT),
                format!("button '{id}': write native = \"left\" for the left button"),
            );
            need(
                b.linux_code
                    .is_none_or(|c| c > *TYPING.end() && c <= KEY_MAX),
                format!(
                    "button '{id}': linux_code must be a code that Linux reports for a mouse \
                     button, usually 272 to 287, not a key that types"
                ),
            );
            need(
                b.spy_bit.is_none_or(|bit| bit < 16),
                format!("button '{id}': spy_bit goes from 0 to 15"),
            );
            need(
                b.spy_bit.is_none() || self.family == Some(Family::Hidpp),
                format!("button '{id}': spy_bit needs family = \"hidpp\""),
            );
            need(
                b.spy_bit.is_some()
                    || self.family != Some(Family::Hidpp)
                    || self.status != Status::Verified,
                format!("button '{id}': a verified file needs its spy_bit"),
            );
        }
        if let Some(map) = &self.factory_button_map {
            need(
                self.family == Some(Family::Hidpp),
                "factory_button_map needs family = \"hidpp\"".into(),
            );
            need(
                map.len() <= 16 && map.iter().all(|b| *b <= 16),
                "factory_button_map has at most 16 numbers, from 0 to 16".into(),
            );
            need(
                self.buttons
                    .iter()
                    .filter_map(|b| b.spy_bit)
                    .all(|bit| usize::from(bit) < map.len()),
                "factory_button_map needs one number for every spy_bit".into(),
            );
            // A wrong map would silence the left click when the mouse is handed back.
            let left = self.left().and_then(|b| b.spy_bit).map(usize::from);
            let ones = map.iter().enumerate().filter(|(_, sends)| **sends == 1);
            need(
                left.is_some_and(|bit| ones.map(|(slot, _)| slot).eq([bit])),
                "factory_button_map must have a 1 at the spy_bit of the left button, and no other"
                    .into(),
            );
        }

        need(
            unique(self.leds.iter().map(|l| l.id)),
            "two LEDs share an id".into(),
        );
        for l in &self.leds {
            need(
                inside(&l.at),
                format!("LED {}: 'at' goes from 0 to 1", l.id),
            );
        }
        Problems::none_or(bad)
    }

    /// What can be used but is most likely a mistake. No file in devices/ may have any of it.
    pub fn doubts(&self) -> Vec<String> {
        let m = &self.matches;
        let mut doubts = vec![];
        for id in m.ids().filter(|id| WITH_A_KEYBOARD.contains(&id.as_str())) {
            doubts.push(format!(
                "{id} is a receiver for a keyboard too. Do not hand this file in: it would open that \
                 keyboard to every program"
            ));
        }
        let maker = |id: &str| id.split(':').next().map(str::to_owned);
        let is_known = |id: &String| RECEIVERS.iter().any(|r| maker(r) == maker(id));
        for id in m.receiver.iter().filter(|id| !is_known(id)) {
            doubts.push(format!(
                "no receiver of this maker is known to tell which mouse is behind it. Most likely \
                 right: usb = [\"{id}\"]"
            ));
        }
        let is_for_logitech =
            !self.leds.is_empty() || self.buttons.iter().any(|b| b.factory.is_some());
        if self.family.is_none() && is_for_logitech {
            doubts.push("factory and [[leds]] do nothing without family = \"hidpp\"".into());
        }
        doubts
    }

    fn left(&self) -> Option<&ButtonSpec> {
        self.buttons
            .iter()
            .find(|b| b.native == Some(MouseButton::Left))
    }
}

/// What a model of mouse can be called in the settings and in the names of files (`Mouse::model`).
/// Whoever makes a path from a name asks first: settings can be from a stranger.
pub fn is_id(name: &str) -> bool {
    is_plain(name, "-") && name.len() <= 200
}

pub(crate) const OF_AN_ID: &str = "a-z, 0-9, _ and -, and at most 200 of them";

fn is_plain(s: &str, extra: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| matches!(c, 'a'..='z' | '0'..='9' | '_') || extra.contains(c))
}

const A_LINE: &str = "1 to 80 letters, on one line, and no signs that turn their order around";

fn is_a_line(s: &str) -> bool {
    (1..=80).contains(&s.trim().chars().count()) && printable(s) == s
}

fn is_usb_id(s: &str) -> bool {
    let hex = |s: &str| s.len() == 4 && s.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'));
    s.split_once(':').is_some_and(|(v, p)| hex(v) && hex(p))
}

fn inside(at: &[f32; 2]) -> bool {
    at.iter().all(|v| (0.0..=1.0).contains(v))
}

/// The line of a udev rule that lets the person's programs read this mouse although Linux takes it for
/// a keyboard. `id` as in [`Match`]. packaging/udev/70-ratonera.rules has one for each file of ours.
pub fn rule(id: &str) -> String {
    let (vendor, product) = id.split_once(':').unwrap_or((id, ""));
    format!(
        "SUBSYSTEM==\"input\", KERNEL==\"event*\", ENV{{ID_INPUT_MOUSE}}==\"1\", \
         ATTRS{{id/vendor}}==\"{vendor}\", ATTRS{{id/product}}==\"{product}\", TAG+=\"uaccess\""
    )
}

/// Files compiled into the program. They are read once.
pub fn builtin() -> &'static [DeviceSpec] {
    static SPECS: LazyLock<Vec<DeviceSpec>> = LazyLock::new(|| {
        let files = BUILTIN.files();
        files
            .filter(|f| f.path().extension().is_some_and(|e| e == "toml"))
            .filter_map(|f| DeviceSpec::parse(f.contents_utf8()?).ok())
            .collect()
    });
    &SPECS
}

/// The file with this name, without `.toml`.
pub fn named(id: &str) -> Option<DeviceSpec> {
    builtin().iter().find(|d| d.id == id).cloned()
}

/// `None` is normal: the mouse works without a file.
pub fn find(id: &MouseId) -> Option<DeviceSpec> {
    let mut all = builtin().iter();
    all.find(|d| d.matches.accepts(id)).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// Runs in CI: a pull request with a broken device file fails here with a readable message.
    #[test]
    fn every_device_file_is_valid() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../devices");
        let mut seen = BTreeMap::new();
        let mut files = 0;
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|e| e != "toml") {
                continue;
            }
            files += 1;
            let shown = path.file_name().unwrap().display();
            let d = DeviceSpec::parse(&std::fs::read_to_string(&path).unwrap())
                .unwrap_or_else(|e| panic!("devices/{shown}:\n{e}"));
            assert_eq!(
                path.file_stem().unwrap().to_str(),
                Some(d.id.as_str()),
                "devices/{shown}: id must match the file name"
            );
            let m = &d.matches;
            assert_eq!(d.doubts(), Vec::<String>::new(), "devices/{shown}");
            assert!(
                !m.ids().any(|id| id.starts_with("1234:")),
                "devices/{shown}: 1234 is only in the example of the guide"
            );
            assert!(
                unique(d.buttons.iter().map(|b| b.at.map(f32::to_bits))),
                "devices/{shown}: two buttons have the same place ('at')"
            );
            for (kind, list) in [
                ("usb", &m.usb),
                ("bluetooth", &m.bluetooth),
                ("receiver", &m.receiver),
            ] {
                for id in list {
                    if let Some(other) = seen.insert((kind, id.clone()), d.id.clone()) {
                        panic!("devices/{shown}: {kind} {id} is already used by {other}");
                    }
                }
            }
        }
        assert!(files > 0);
        assert_eq!(builtin().len(), files);
    }

    /// A mouse that is also a keyboard gets no permission by itself, and nobody can tell from its
    /// file whether it is one.
    #[test]
    fn every_id_has_its_udev_rule() {
        let rules = include_str!("../../../packaging/udev/70-ratonera.rules");
        let all = builtin().iter().flat_map(|d| d.matches.ids());
        let needed: Vec<_> = all.map(|id| rule(id)).collect();
        for line in rules.lines().filter(|l| l.contains("ATTRS{id/product}")) {
            assert!(
                needed.iter().any(|n| n == line),
                "no file in devices/ needs this line of packaging/udev/70-ratonera.rules. Take it \
                 out:\n{line}"
            );
        }
        // Whatever is opened here every program of the person can read. Written out by hand on
        // purpose: a new line needs a look at what else that receiver is sold with, and at which of
        // its parts a keyboard types on.
        let native: Vec<_> = { rules.lines() }
            .filter(|l| l.contains("SUBSYSTEM==\"hidraw\""))
            .collect();
        let cable = |id: &str| {
            let product = id.trim_start_matches("046d:").to_uppercase();
            format!(
                r#"SUBSYSTEM=="hidraw", DEVPATH=="*/0003:046D:{product}.????/hidraw/hidraw*", TAG+="uaccess""#
            )
        };
        let mut expected = vec![
            r#"SUBSYSTEM=="hidraw", DEVPATH=="*/0003:046D:C547.????/hidraw/hidraw*", ATTRS{bInterfaceProtocol}=="00", TAG+="uaccess""#.to_owned(),
            cable("046d:c095"),
        ];
        expected.extend(DESCRIBE_THEMSELVES.iter().map(|id| cable(id)));
        assert_eq!(native, expected);
        for id in DESCRIBE_THEMSELVES {
            let others = RECEIVERS.iter().chain(WITH_A_KEYBOARD);
            assert!(!{ others }.any(|other| other == id), "{id}");
        }
        for d in builtin() {
            let m = &d.matches;
            for id in m.ids() {
                let line = rule(id);
                assert!(
                    rules.lines().any(|l| l == line),
                    "add this line for {} to packaging/udev/70-ratonera.rules, below the others \
                     like it:\n{line}",
                    d.name
                );
            }
        }
    }

    /// The one that people copy.
    #[test]
    fn the_example_in_the_guide_is_valid() {
        let text = include_str!("../../../docs/adding-a-mouse.md");
        let (_, rest) = text.split_once("```toml\n").unwrap();
        let (example, _) = rest.split_once("```").unwrap();
        let d = DeviceSpec::parse(example).unwrap();
        assert_eq!((d.family, d.status), (None, Status::Untested));
    }

    #[test]
    fn only_codes_that_a_mouse_button_can_have() {
        for (code, ok) in [
            (0, false),
            (30, false),
            (111, false),
            (115, true),
            (277, true),
            (287, true),
            (0x2ff, true),
            (0x300, false),
        ] {
            let text = PLAIN.replace("277", &code.to_string());
            let found = DeviceSpec::parse(&text).map_err(|p| p.0);
            assert_eq!(found.is_ok(), ok, "{code}");
            if let Err(found) = found {
                assert!(found.len() == 1 && found[0].contains("272 to 287"));
            }
        }
    }

    /// The least a file can say, for a brand without a family driver.
    const PLAIN: &str = r#"
        schema = 1
        id = "some-mouse"
        name = "Some mouse"
        status = "untested"
        [match]
        usb = ["1234:5678"]
        bluetooth = ["1234:5679"]
        [[buttons]]
        id = "left"
        label = "Left"
        native = "left"
        at = [0.1, 0.1]
        [[buttons]]
        id = "sixth"
        label = "Sixth"
        linux_code = 277
        at = [0.2, 0.1]
    "#;

    #[test]
    fn a_file_for_any_brand() {
        let d = DeviceSpec::parse(PLAIN).unwrap();
        let mut id = MouseId {
            bus: Bus::Usb,
            vendor: 0x1234,
            product: 0x5678,
            child: None,
        };
        assert!(d.matches.accepts(&id));
        id.bus = Bus::Bluetooth;
        assert!(!d.matches.accepts(&id));
        id.product = 0x5679;
        assert!(d.matches.accepts(&id));
        assert_eq!(find(&id), None);
    }

    #[test]
    fn the_g502_is_found_by_cable_and_behind_any_receiver() {
        for (product, child) in [
            (0xc095, None),
            (0xc547, Some(0x4099)),
            (0x0001, Some(0x4099)),
        ] {
            let id = MouseId {
                bus: Bus::Usb,
                vendor: 0x046d,
                product,
                child,
            };
            assert_eq!(find(&id).unwrap().id, "g502-x-plus");
        }
    }

    #[test]
    fn every_problem_is_reported_at_once() {
        let text = PLAIN
            .replace("1234:5678", "1234:567G")
            .replace("\"Left\"", "\"\"\nwhere = \" \"")
            .replace("\"sixth\"", "\"Sixth:\"")
            .replace("0.2, 0.1", "2.0, 0.1")
            .replace("linux_code = 277", "linux_code = 277\nspy_bit = 16");
        let Problems(found) = DeviceSpec::parse(&text).unwrap_err();
        assert_eq!(found.len(), 7, "{found:#?}");
    }

    /// In a list or a window it would say something else than in the file.
    #[test]
    fn a_name_that_turns_the_writing_around() {
        for sign in ['\u{202e}', '\u{2066}', '\u{200f}', '\u{61c}', '\u{1b}'] {
            let text = PLAIN
                .replace("Some mouse", &format!("Some{sign}mouse"))
                .replace(
                    "\"Left\"",
                    &format!("\"Le{sign}ft\"\nwhere = \"he{sign}re\""),
                );
            // TOML does not take the last one as it is.
            let text = text.replace('\u{1b}', "\\u001b");
            let Problems(found) = DeviceSpec::parse(&text).unwrap_err();
            assert_eq!(found.len(), 3, "{sign:?}: {found:#?}");
        }
        for name in ["鼠标", "עכבר", "فأرة", "Souris n° 3"] {
            assert!(DeviceSpec::parse(&PLAIN.replace("Some mouse", name)).is_ok());
        }
    }

    /// Its number would give every mouse behind it the names of this one.
    #[test]
    fn a_receiver_is_no_mouse() {
        for id in ["046d:c547", "046d:c52b", "17ef:6042"] {
            let text = PLAIN.replace("1234:5678", id);
            let Problems(found) = DeviceSpec::parse(&text).unwrap_err();
            assert!(found.len() == 1 && found[0].contains(id), "{found:?}");
            assert!(found[0].contains("receiver = "), "{found:?}");
        }
    }

    /// Each of them made a file that was "right" and a mouse that was never found, or one with
    /// buttons that stopped working.
    #[test]
    fn a_file_that_would_not_do_what_it_says() {
        let usb = "usb = [\"1234:5678\"]";
        let twice = "usb = [\"046d:4070\"]\nreceiver = [\"046d:4070\"]";
        for (from, to, hint) in [
            (usb, "usb = [\"0003:046d\"]", "the bus"),
            (usb, twice, "only into receiver"),
            ("linux_code = 277", "", "leave the button out"),
        ] {
            assert!(PLAIN.contains(from));
            let Problems(found) = DeviceSpec::parse(&PLAIN.replace(from, to)).unwrap_err();
            assert!(found.len() == 1 && found[0].contains(hint), "{found:?}");
        }
    }

    #[test]
    fn what_is_most_likely_a_mistake() {
        let doubts = |from, to| {
            assert!(PLAIN.contains(from));
            DeviceSpec::parse(&PLAIN.replace(from, to))
                .unwrap()
                .doubts()
        };
        assert!(doubts(PLAIN, PLAIN).is_empty());
        let usb = "usb = [\"1234:5678\"]";
        for (from, to, hint) in [
            (usb, "usb = [\"1bcf:05c5\"]", "keyboard"),
            (usb, "receiver = [\"1ea7:0064\"]", "usb = [\"1ea7:0064\"]"),
            ("linux_code = 277", "factory = \"dpi_up\"", "hidpp"),
        ] {
            let found = doubts(from, to);
            assert!(found.len() == 1 && found[0].contains(hint), "{found:?}");
        }
        // Lenovo sells one that works like those of Logitech.
        assert!(doubts(usb, "receiver = [\"17ef:1234\"]").is_empty());
    }

    #[test]
    fn a_newer_schema_is_named_as_the_problem() {
        let text = PLAIN.replace("schema = 1", "schema = 2\nnew_field = 1");
        assert_eq!(
            DeviceSpec::parse(&text).unwrap_err().0,
            ["schema must be 1"]
        );
    }

    #[test]
    fn a_factory_map_must_keep_the_left_click() {
        let mut d = named("g502-x-plus").unwrap();
        d.factory_button_map = Some((1..=11).collect());
        d.check().unwrap();
        for map in [
            vec![0; 11],
            vec![2, 1, 3, 4, 5, 6, 7, 8, 9, 10, 11],
            vec![1],
            // A second left click, which the driver refuses too.
            vec![1, 2, 3, 4, 5, 6, 1, 8, 9, 10, 11],
        ] {
            d.factory_button_map = Some(map);
            assert_eq!(d.check().unwrap_err().0.len(), 1);
        }
    }
}
