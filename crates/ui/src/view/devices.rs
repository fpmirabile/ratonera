//! The devices beside the page, what the header says of the one on it, and the settings of Ratonera
//! itself.
use super::memory::Thing;
use super::news::Service;
use super::trouble::{is_silent, is_unknown};
use super::{Place, Repair, View, short};
use ratonera_ipc::{ByHand, ChangedSpeed, Fix, Link, MouseState, WhichTouchpad};
use ratonera_model::ipc::{Battery, BatteryLevel, MouseKey, TouchpadKey};
use ratonera_model::{Bus, Mouse};
use std::collections::BTreeMap;

/// One device.
#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    /// Without the brand, which is under it.
    pub name: String,
    pub about: String,
    pub battery: Option<Charge>,
    /// To draw it. `None`: a touchpad.
    pub mouse: Option<Mouse>,
    /// Its page is open.
    pub is_now: bool,
}

/// How long a mouse that does not answer is said to be connecting, in seconds. The service waits
/// about as long for one that wakes up.
const CONNECTING: u8 = 10;

/// The brands whose mice carry their name in front of the model. Only to write the two under each
/// other; any other name stays whole.
const BRANDS: [&str; 21] = [
    "Logitech",
    "Razer",
    "SteelSeries",
    "Corsair",
    "HyperX",
    "ASUS",
    "ROCCAT",
    "Microsoft",
    "Glorious",
    "Cooler Master",
    "Redragon",
    "Trust",
    "Lenovo",
    "Dell",
    "HP",
    "Acer",
    "MSI",
    "BenQ",
    "Endgame Gear",
    "Pulsar",
    "Lamzu",
];

pub(super) fn split_brand(name: &str) -> Option<(&str, &str)> {
    BRANDS.into_iter().find_map(|brand| {
        let start = name.get(..brand.len())?;
        let rest = name[brand.len()..].strip_prefix(' ')?.trim();
        (start.eq_ignore_ascii_case(brand) && !rest.is_empty()).then_some((start, rest))
    })
}

/// Of the battery, now.
#[derive(Debug, Clone, PartialEq)]
pub struct Charge {
    /// In a line with other words.
    pub text: String,
    /// Beside its picture.
    pub short: String,
    /// 0 to 1.
    pub part: f32,
    pub is_low: bool,
    pub is_charging: bool,
}

fn level(battery: &Battery) -> Option<String> {
    let word = match battery.level {
        _ if battery.percent.is_some() => {
            return battery.percent.map(|p| format!("{p}% battery"));
        }
        Some(BatteryLevel::Critical) => "Battery almost empty",
        Some(BatteryLevel::Low) => "Battery low",
        Some(BatteryLevel::Good) => "Battery good",
        Some(BatteryLevel::Full) => "Battery full",
        None => return None,
    };
    Some(word.into())
}

/// Never an old reading as if it were a new one.
pub(super) fn charge(mouse: &MouseState) -> Option<Charge> {
    let battery = mouse.battery.filter(|_| mouse.link == Link::Connected)?;
    let text = level(&battery)?;
    let part = match (battery.percent, battery.level) {
        (Some(percent), _) => f32::from(percent.min(100)) / 100.,
        // About where the word is.
        (None, Some(BatteryLevel::Critical)) => 0.05,
        (None, Some(BatteryLevel::Low)) => 0.15,
        (None, Some(BatteryLevel::Good)) => 0.6,
        (None, _) => 1.,
    };
    let short = match (battery.percent, battery.level) {
        (Some(percent), _) => format!("{percent}%"),
        (None, Some(BatteryLevel::Critical)) => "Almost empty".into(),
        (None, Some(BatteryLevel::Low)) => "Low".into(),
        (None, Some(BatteryLevel::Good)) => "Good".into(),
        (None, _) => "Full".into(),
    };
    Some(Charge {
        short,
        is_charging: battery.charging,
        text: if battery.charging {
            format!("{text}, charging")
        } else {
            text
        },
        part,
        is_low: battery.is_low() && !battery.charging,
    })
}

/// How it is connected.
fn link(mouse: &Mouse) -> &'static str {
    match (mouse.id.bus, mouse.id.child) {
        (Bus::Bluetooth, _) => "Bluetooth",
        (Bus::Usb, Some(_)) => "Wireless",
        // A receiver for one mouse alone looks the same as a cable.
        (Bus::Usb, None) => "USB",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DeviceKey {
    Mouse(MouseKey),
    Touchpad(TouchpadKey),
}

/// A device that is there, for what "Refresh" has found.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct There {
    key: DeviceKey,
    name: String,
    /// A mouse does not while it is off, and not yet when it has just been plugged in.
    answers: bool,
}

impl View {
    /// One plain word for one that does not simply work. The reason is in `ratonera status`.
    pub(super) fn state_of(&self, mouse: &MouseState) -> &'static str {
        let waits = self.silent.get(&mouse.key).copied().unwrap_or_default();
        match mouse.link {
            Link::Connected if is_silent(mouse) && waits < CONNECTING => "Connecting...",
            Link::Connected if is_unknown(mouse) => "Disconnected",
            // Whoever tries it out must not wait for a real one to change.
            Link::Connected if mouse.simulated => "Simulated",
            Link::Connected => "",
            Link::Away => "Disconnected",
            Link::NoPermission => "No permission",
            Link::AsksFirst => "Not enabled",
        }
    }

    pub(super) fn is_connecting(&self) -> bool {
        let mut mice = self.state.mice.iter();
        mice.any(|m| self.state_of(m) == "Connecting...")
    }

    /// Once a second meanwhile.
    pub(super) fn wait_for_answers(&mut self) {
        let silent = self.state.mice.iter().filter(|m| is_silent(m));
        let waited = |key| self.silent.get(key).copied().unwrap_or_default();
        let silent = silent.map(|m| (m.key, waited(&m.key).saturating_add(1)));
        self.silent = silent.collect::<BTreeMap<_, _>>();
    }

    /// The mice first, in the order of `mice`, then the touchpads.
    pub fn cards(&self) -> Vec<Card> {
        if self.service != Service::Running {
            return vec![];
        }
        let now = self.opened_card();
        let mice = self.state.mice.iter().enumerate().map(|(i, m)| {
            let whole = self.mouse_name(i);
            let brand = split_brand(&whole).map(|(brand, _)| brand);
            let about = match self.state_of(m) {
                // What it is stands above its page.
                "" | "Simulated" if !m.troubles.is_empty() => "Needs attention",
                "" => brand.unwrap_or(link(&m.mouse)),
                state => state,
            };
            Card {
                name: split_brand(&whole).map_or(&*whole, |(_, name)| name).into(),
                about: about.into(),
                battery: charge(m),
                mouse: Some(m.mouse.clone()),
                is_now: now == Some(i),
            }
        });
        let first = self.state.mice.len();
        let touchpads = self.state.touchpads.iter().enumerate().map(|(i, t)| {
            let whole = match t.which {
                // That it is this one stands under it.
                WhichTouchpad::BuiltIn => "Touchpad".into(),
                _ => self.touchpad_name(i),
            };
            Card {
                name: split_brand(&whole).map_or(&*whole, |(_, name)| name).into(),
                about: Self::state_of_touchpad(t).into(),
                battery: None,
                mouse: None,
                is_now: now == Some(first + i),
            }
        });
        mice.chain(touchpads).collect()
    }

    pub fn open_card(&mut self, i: usize) {
        self.is_chosen = true;
        match i.checked_sub(self.state.mice.len()) {
            None => self.show_mouse(i),
            Some(i) => self.show_touchpad(i),
        }
    }

    /// The place in `cards` of the page that is open.
    pub fn opened_card(&self) -> Option<usize> {
        let (mice, touchpads) = (&self.state.mice, &self.state.touchpads);
        match self.place {
            Place::Nothing | Place::Profiles | Place::Settings => None,
            Place::Mouse => mice.iter().position(|m| Some(m.key) == self.shown),
            Place::Touchpad => {
                let mut touchpads = touchpads.iter();
                let place = touchpads.position(|t| Some(t.key) == self.chosen_touchpad);
                place.map(|i| mice.len() + i)
            }
        }
    }

    /// Under the title: how the device is connected, or its state.
    pub fn status(&self) -> String {
        let status = match self.place {
            Place::Settings => return format!("Version {}", env!("CARGO_PKG_VERSION")),
            _ if self.service != Service::Running => "",
            Place::Profiles => return format!("{} is active", short(self.profile_name())),
            Place::Touchpad => self.touchpad().map_or("", Self::state_of_touchpad),
            Place::Mouse => self.mouse().map_or("", |m| match self.state_of(m) {
                "" => link(&m.mouse),
                state => state,
            }),
            Place::Nothing => "",
        };
        status.into()
    }

    pub fn battery(&self) -> Option<Charge> {
        let is_there = self.service == Service::Running && self.place == Place::Mouse;
        charge(self.mouse().filter(|_| is_there)?)
    }

    /// Looks for devices, and connects again those that do not answer and the one on the page: it can
    /// have a dead button without a problem that we know of. Connecting ends what is being done with
    /// its buttons, so then it is left alone. What is new is said once the service has looked.
    pub fn look_again(&mut self) {
        if self.is_looking() {
            return;
        }
        self.looked = Some(self.those_there());
        self.repair(Repair::Fix(Fix::LookAgain));
        let on_page = self.shown.filter(|_| self.place == Place::Mouse);
        let is_needed = self.needs_the_mouse();
        let helps = |m: &&MouseState| match Some(m.key) == on_page {
            true => !is_needed && (is_silent(m) || m.link == Link::Connected),
            false => is_silent(m),
        };
        let mice = self.state.mice.iter().filter(helps);
        for key in mice.map(|m| m.key).collect::<Vec<_>>() {
            self.repair(Repair::Fix(Fix::Reconnect(key)));
        }
    }

    pub fn is_looking(&self) -> bool {
        self.state.is_looking || self.repairs.is_looking()
    }

    /// The person does something for which it has to stay connected.
    fn needs_the_mouse(&self) -> bool {
        self.describing().is_some() || self.is_listening() || self.is_choosing_hold()
    }

    fn those_there(&self) -> Vec<There> {
        let mice = self.state.mice.iter().filter(|m| m.link != Link::Away);
        let mice = mice.map(|m| There {
            key: DeviceKey::Mouse(m.key),
            name: m.mouse.name.clone(),
            answers: !is_silent(m),
        });
        let touchpads = self.state.touchpads.iter().enumerate();
        let touchpads = touchpads.map(|(i, t)| There {
            key: DeviceKey::Touchpad(t.key),
            name: self.touchpad_name(i),
            answers: true,
        });
        mice.chain(touchpads).collect()
    }

    /// Of what "Refresh" has found. Nothing new needs no words: the page is as it was.
    pub(super) fn tell_what_is_new(&mut self) {
        if self.is_looking() {
            return;
        }
        let Some(before) = self.looked.take() else {
            return;
        };
        let now = self.those_there();
        // One that does not answer for a moment is neither gone nor new.
        let was_there = |now: &There| {
            let mut before = before.iter();
            before.any(|old| old.key == now.key && (old.answers || !now.answers))
        };
        let is_gone = |old: &There| old.answers && !now.iter().any(|now| now.key == old.key);
        let names = |those: &[There], counts: &dyn Fn(&There) -> bool| -> Vec<String> {
            let those = those.iter().filter(|t| counts(t));
            those.map(|t| t.name.clone()).collect()
        };
        let mut gone = names(&before, &is_gone);
        let mut new = names(&now, &|t| !was_there(t));
        // The same one under another number.
        new.retain(|name| match gone.iter().position(|old| old == name) {
            Some(i) => {
                gone.remove(i);
                false
            }
            None => true,
        });
        let said = [(new, "connected"), (gone, "disconnected")];
        let said = said.into_iter().filter(|(names, _)| !names.is_empty());
        let said = said.map(|(names, what)| {
            let names: Vec<String> = names.iter().map(|name| short(name)).collect();
            format!("{} {what}", names.join(" and "))
        });
        let said: Vec<String> = said.collect();
        match said.is_empty() {
            true => self.announce("Nothing new"),
            false => self.tell(said.join(", ")),
        }
    }

    // Settings

    /// `None`: there is no switch for it here.
    pub fn starts_with_system(&self) -> Option<bool> {
        if self.service != Service::Running {
            return None;
        }
        let wanted = self.wanted.iter().find_map(|w| match w.thing {
            Thing::StartWithSystem(on) => Some(on),
            _ => None,
        });
        self.state.starts_with_system.map(|is| wanted.unwrap_or(is))
    }

    pub fn switch_on_screen(&mut self) {
        let said = match self.settings().on_screen {
            true => "Show DPI on screen off",
            false => "Show DPI on screen on",
        };
        self.change_settings(said.into(), |s| s.on_screen = !s.on_screen);
    }

    /// What the person can do where there is no switch.
    pub fn start_by_hand(&self) -> Option<&ByHand> {
        let by_hand = self.state.start_by_hand.as_ref();
        by_hand.filter(|_| self.service == Service::Running)
    }

    pub fn switch_start(&mut self) {
        let Some(is) = self.starts_with_system() else {
            return;
        };
        let said = match is {
            true => "Ratonera no longer starts when the computer turns on",
            false => "Ratonera starts when the computer turns on",
        };
        self.change(said.into(), vec![Thing::StartWithSystem(!is)]);
    }

    /// Whether anything is changed for any mouse, connected or not.
    pub fn can_put_all_back(&self) -> bool {
        let has_speeds = self.state.changed_speed != ChangedSpeed::None;
        self.service == Service::Running && (!self.settings().mice.is_empty() || has_speeds)
    }

    /// "Reset all mice" changes the pointer speed also for mice that Ratonera does not know.
    pub fn puts_speed_of_all_back(&self) -> bool {
        self.state.changed_speed == ChangedSpeed::OfAll
    }

    /// Every mouse out of every profile. Profiles, macros and touchpads stay.
    pub fn put_all_back(&mut self) {
        if !self.can_put_all_back() {
            return;
        }
        let mut next = self.settings().clone();
        next.mice.clear();
        let mut things = vec![Thing::Settings(next)];
        let speeds = self.state.mice.iter();
        let speeds = speeds.filter_map(|m| Some((m.key, m.speed.desktop_before?)));
        things.extend(speeds.map(|(key, speed)| Thing::Speed(key, speed)));
        self.change("All mice reset".into(), things);
        self.gives_back.push(None);
    }
}
