use crate::{DESKTOP_SPEED, Error, Result};
use ratonera_model::ipc::{Battery, MouseKey, TouchpadKey, Unavailable};
use ratonera_model::{
    Config, DESKTOP, DpiSettings, HoldKey, Lighting, Mouse, Path, ProfileId, Settings,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};

/// Everything a client shows, as it is now.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct State {
    /// Of the settings in force.
    pub revision: Revision,
    /// In use for all mice, a preview included.
    pub profile: ActiveProfile,
    /// Every mouse is handed back until `Session::resume`.
    pub paused: bool,
    /// A macro plays on any mouse that goes on until it is stopped, or for a number of times. One
    /// that plays once ends sooner than anybody could stop it.
    pub plays_macro: bool,
    /// In the order in which they were connected.
    pub mice: Vec<MouseState>,
    /// Built-in ones first. Empty: there is none, or see `no_touchpads`.
    pub touchpads: Vec<TouchpadState>,
    /// There is a touchpad, but its settings cannot be changed here: why, in plain words. `None`
    /// also while nobody knows yet.
    pub no_touchpads: Option<String>,
    /// `None`: there is no switch for it here, or nobody knows yet.
    pub starts_with_system: Option<bool>,
    /// How to do it without us, where we know that there is no switch.
    pub start_by_hand: Option<ByHand>,
    /// Nobody has decided yet whether Ratonera starts when the computer turns on. The window does it
    /// when it is opened for the first time ever, and says so: that is `Session::start_with_system`.
    /// Whoever has enabled it by hand has decided too.
    pub is_new: bool,
    /// Somebody has asked for `Fix::LookAgain`, and not all devices have been looked for since.
    pub is_looking: bool,
    /// A pointer speed of ours that is still on the desktop, also when no mouse is connected.
    /// `Session::give_back_all` takes it back.
    pub changed_speed: ChangedSpeed,
    /// Why profiles cannot follow the program in front here, in plain words. `None`: they can.
    pub no_automatic_profiles: Option<String>,
    /// How it is with the key that is held for the second actions.
    pub key_to_hold: KeyToHold,
    /// What concerns no single mouse, or one that is not connected.
    pub troubles: Vec<Trouble>,
}

/// See `State::changed_speed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangedSpeed {
    #[default]
    None,
    /// Of single mice, which may not be connected, or on another desktop that the person uses too.
    OfSome,
    /// The one that all mice have together here.
    OfAll,
}

/// What the desktop says about the keys of `Profile::hold_key`. Only the desktop can tell when one is
/// held, and it asks the person first. A session for it is open only while the profile in use has such
/// a key, and then for those of all profiles.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyToHold {
    /// None is needed right now, or the desktop has not answered yet.
    #[default]
    Unknown,
    /// This desktop does not offer it: only a button of the mouse can be held.
    NotHere,
    /// The desktop waits for the person to confirm it.
    Asking,
    /// The person said no there to all that count now. Nobody asks again before `Fix::AskForKey`.
    Refused,
    /// The desktop offers it, and something went wrong. `Fix::AskForKey` tries again.
    Silent,
    /// By the code of the key that was asked for, what the person has to hold, as the desktop writes
    /// it. They can choose another key there. Empty: it has none there, or was refused beside others
    /// that work, until `Fix::AskForKey`.
    Ready(BTreeMap<u16, String>),
    /// The person assigns a key in the settings of the desktop, Hyprland, which does not say which one:
    /// the name of the shortcut there, for each that was never pressed so far.
    ByHand(BTreeMap<u16, String>),
}

impl KeyToHold {
    /// What the person has to hold for this key: another one than ours if they chose that in the
    /// desktop.
    pub fn name(&self, key: u16) -> String {
        let ours = HoldKey::of(key).map_or(String::new(), |key| key.name.into());
        let KeyToHold::Ready(keys) = self else {
            return ours;
        };
        let plain = |text: &str| -> String {
            let text = text.chars().filter(|c| c.is_alphanumeric());
            text.collect::<String>().to_lowercase()
        };
        // KDE writes "Ins" and "PgUp", and GNOME "Press F8" and "Press <Shift>F8".
        let short = match key {
            104 => "pgup",
            109 => "pgdown",
            110 => "ins",
            _ => "",
        };
        match keys.get(&key).filter(|text| !text.is_empty()) {
            None => ours,
            Some(text) => {
                let text = text.strip_prefix("Press ").unwrap_or(text);
                let text = text.replace('<', "").replace('>', "+");
                let has = |name: &str| !name.is_empty() && plain(&text).ends_with(name);
                let is_ours = !text.contains('+') && (has(&plain(&ours)) || has(short));
                if is_ours { ours } else { text }
            }
        }
    }

    /// Why it does not work, in a few words, and whether `Fix::AskForKey` helps.
    pub fn problem(&self, key: u16) -> Option<(String, bool)> {
        let (why, helps) = match self {
            KeyToHold::Unknown => return None,
            KeyToHold::Ready(keys) if keys.get(&key).is_none_or(|text| !text.is_empty()) => {
                return None;
            }
            KeyToHold::ByHand(names) => {
                let name = names.get(&key)?;
                let why = format!("In the settings of Hyprland, assign a key to {name}");
                return Some((why, false));
            }
            KeyToHold::NotHere => ("Keys cannot be used on this desktop", false),
            KeyToHold::Asking => ("Confirm the key in the window of your desktop", false),
            KeyToHold::Refused => ("Not allowed", true),
            KeyToHold::Silent => ("The desktop does not respond", true),
            KeyToHold::Ready(_) => ("No key assigned", true),
        };
        Some((why.into(), helps))
    }
}

/// Something that only the person can do, by adding one line somewhere.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ByHand {
    /// Why we cannot, and where the line goes.
    pub why: String,
    pub lines: Vec<Line>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Line {
    /// The desktop that takes it.
    pub desktop: String,
    /// To be copied as it is.
    pub line: String,
}

/// Who may read it: every program of the user. So no serial number may ever get in here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MouseState {
    pub key: MouseKey,
    /// Without capabilities as long as nobody could ask the mouse.
    /// `capabilities.buttons.path` is the way it is driven, or will be.
    pub mouse: Mouse,
    pub link: Link,
    /// The last one known, also while the mouse is away. `Battery::is_low` says when to warn.
    pub battery: Option<Battery>,
    pub simulated: bool,
    pub described_by: DescribedBy,
    /// Only for a mouse that Linux takes for a whole keyboard, and only while it lacks the
    /// permission, which `Fix::GivePermission` does not give then: our rule leaves out keyboards.
    /// This line for a file in `/etc/udev/rules.d` does ([`RULES`]), once the mouse was plugged in again.
    /// Whoever writes the file as root makes it from the numbers in `Mouse::id` with
    /// `ratonera_model::device::rule` and takes no text from anybody.
    pub rule: Option<String>,
    /// Something was changed for it, in any profile (`Settings::config_of`), or it has a button for the
    /// next profile and there is more than one (`Settings::has_work_for`). Without that it is only
    /// looked at.
    pub configured: bool,
    /// The way its buttons are held back right now. `None` also for a mouse on the generic path
    /// with no button reassigned, which is left alone, and while Ratonera is paused.
    pub in_use: Option<Path>,
    /// It has a button for the next profile, which goes through the profiles that are stored in the
    /// mouse now and not through ours: the mouse works by itself. Each of those begins with a DPI step
    /// of its own, so that is what a press changes.
    #[serde(default)]
    pub own_profiles: bool,
    pub unavailable: Vec<Unavailable>,
    /// The mouse's own steps, or ready-made ones around the DPI in force. In use while the profile
    /// sets none. `active` is the step of now on a mouse that is only looked at, if it tells: read
    /// when the mouse connects and when a client begins to watch, and followed as long as one does.
    pub own_dpi: Option<DpiSettings>,
    pub speed: Speed,
    /// In force right now, a preview included: that of the profile, or the mouse's own. `None` when
    /// it cannot be changed or is not known.
    pub report_rate_hz: Option<u16>,
    /// What Ratonera shows with the lights right now, a preview included. `None`: they are the
    /// mouse's own, also because it cannot do those of the profile. Then `troubles` has the reason.
    pub lighting: Option<Lighting>,
    /// The most important first. Empty: nothing was found.
    pub troubles: Vec<Trouble>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Link {
    Connected,
    /// Asleep, off or out of reach: from here they look the same.
    Away,
    /// Linux does not let us open it.
    NoPermission,
    /// It has keys too and Ratonera has no device file for it, so it is left alone until the person
    /// agrees (`Fix::UseWithKeys`). One of the person's own does not take the place of that. After a
    /// yes it can still be `NoPermission`: see `MouseState::rule`.
    AsksFirst,
}

/// Who says how its buttons are called and where they are. See "Adding a mouse".
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DescribedBy {
    /// It works all the same.
    #[default]
    Nobody,
    /// A file that comes with Ratonera.
    Ratonera,
    /// The person, in a file of their own.
    Person {
        /// Where it is.
        file: String,
        /// Ratonera has a file for this mouse too, and this one is used.
        replaces_ours: bool,
    },
}

/// Where the line of `MouseState::rule` goes. It has to come before systemd's 73-seat-late.rules.
pub const RULES: &str = "/etc/udev/rules.d/71-ratonera-own.rules";

/// How fast the pointer is right now, a preview included.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Speed {
    /// `None` when the DPI cannot be changed or is not known.
    pub dpi: Option<u16>,
    /// See `Session::set_desktop_speed`. `None`: this desktop does not offer it.
    pub desktop: Option<i8>,
    /// What `desktop` was before Ratonera changed it, and is again after `Session::give_back`.
    /// `None`: Ratonera has not changed it. With this or with `configured` there is something to
    /// put back.
    pub desktop_before: Option<i8>,
    /// The desktop has only one speed, so a change counts for every mouse, and giving back one of those
    /// that offer it gives it back for all. A mouse with a DPI to change does not offer it then.
    pub is_for_all: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveProfile {
    pub id: ProfileId,
    pub why: Why,
}

impl Default for ActiveProfile {
    fn default() -> Self {
        ActiveProfile {
            id: DESKTOP,
            why: Why::Usual,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    /// It is "Desktop", and no program asks for another.
    Usual,
    /// Because of the program with this name.
    Program(String),
    /// Chosen in the window or with a button of the mouse.
    ByHand,
}

/// The settings that the desktop has for a touchpad. They count for every program and stay when
/// Ratonera ends, so they are not in the `Settings` and have no revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TouchpadState {
    pub key: TouchpadKey,
    pub which: WhichTouchpad,
    /// As the desktop has it, only to tell two of a kind apart. Empty with `WhichTouchpad::All`.
    pub name: String,
    /// Who keeps the settings, for sentences such as "KDE keeps these settings" and "More in KDE's
    /// settings": "KDE", "GNOME", "Cinnamon", "MATE".
    pub desktop: String,
    /// False: the person switched it off, in the desktop or with its key. `Fix::TouchpadOn` helps.
    pub is_on: bool,
    /// The desktop's own setting to do without it while a mouse is connected. Nobody can tell
    /// whether it is off because of that right now, and we do not change it.
    pub off_with_mouse: bool,
    /// `None`: not offered here, by this touchpad or by its desktop. A change that was asked for is
    /// here at once, and gone again if the desktop does not take it.
    pub now: TouchpadSettings,
    /// What those that Ratonera changed were before. `None`: not changed by us, or the person has
    /// changed it elsewhere since then. Only for what `now` has.
    pub before: TouchpadSettings,
    /// The last thing asked for had no effect.
    pub not_taken: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WhichTouchpad {
    BuiltIn,
    External,
    /// The desktop has one set of settings for every touchpad, as all but KDE have. Then this
    /// is the only one in the list, however many there are.
    All,
}

/// Also what is asked for: then `None` leaves a setting alone. Nothing in here can switch a
/// touchpad off, and nothing may be added that does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TouchpadSettings {
    /// Of the pointer, within `DESKTOP_SPEED`.
    pub speed: Option<i8>,
    /// The page follows the fingers.
    pub natural_scroll: Option<bool>,
    /// The place in [`SCROLL_SPEEDS`].
    pub scroll_speed: Option<u8>,
    pub tap_to_click: Option<bool>,
    pub ignore_while_typing: Option<bool>,
    /// A press with two fingers is the right click, wherever they are. False: a press in the right
    /// lower corner is. The desktops have both as ways to click, and a third one, neither of them,
    /// reads as false.
    pub two_finger_right_click: Option<bool>,
}

/// Times the normal speed. Only those of KDE's page, which shows any other as 1 (plasma-desktop
/// 6.8.4, `kcms/touchpad/ui/main.qml`).
pub const SCROLL_SPEEDS: [f64; 15] = [
    0.1, 0.3, 0.5, 0.75, 1.0, 1.5, 2.0, 3.0, 4.0, 5.0, 7.0, 9.0, 12.0, 15.0, 20.0,
];

impl TouchpadState {
    /// `Refused` for what is not offered here and for values that do not exist.
    pub fn check(&self, wanted: &TouchpadSettings) -> Result<()> {
        fn lacks<T>(wanted: Option<T>, now: Option<T>) -> bool {
            wanted.is_some() && now.is_none()
        }
        let now = &self.now;
        if lacks(wanted.speed, now.speed)
            || lacks(wanted.natural_scroll, now.natural_scroll)
            || lacks(wanted.scroll_speed, now.scroll_speed)
            || lacks(wanted.tap_to_click, now.tap_to_click)
            || lacks(wanted.ignore_while_typing, now.ignore_while_typing)
            || lacks(wanted.two_finger_right_click, now.two_finger_right_click)
        {
            return Err(Error::Refused("This cannot be changed here.".into()));
        }
        let is_known = wanted.speed.is_none_or(|s| DESKTOP_SPEED.contains(&s))
            && wanted
                .scroll_speed
                .is_none_or(|s| usize::from(s) < SCROLL_SPEEDS.len());
        if !is_known {
            return Err(Error::Refused("There is no such speed.".into()));
        }
        Ok(())
    }
}

/// Something wrong, in plain words, and what one click can do about it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trouble {
    /// One sentence.
    pub found: String,
    /// What to expect or do.
    pub advice: String,
    /// `None` when only the person can do something, such as move the mouse to wake it.
    pub fix: Option<Fix>,
}

impl Trouble {
    /// `None`: this mouse can do the lights of all profiles.
    pub fn lights_left_out(config: &Config, mouse: &Mouse) -> Option<Trouble> {
        let profiles = config.lights_left_out(mouse);
        if profiles.is_empty() {
            return None;
        }
        let each = |(name, why)| format!("{name} ({why})");
        let profiles: Vec<_> = profiles.into_iter().map(each).collect();
        let profiles = profiles.join(", ");
        Some(Trouble {
            found: format!("This mouse cannot do the lights of these profiles: {profiles}."),
            advice: "They are used without them, and the lights stay as the mouse has them. \
                     Everything else in these profiles works."
                .into(),
            fix: None,
        })
    }
}

/// The window has the word for each on its button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fix {
    /// Hand it back, open it anew and apply the configuration.
    Reconnect(MouseKey),
    /// Look for mice again, and try again to open those that could not be.
    LookAgain,
    /// "Yes, use it although it has keys." Its keys are only passed on.
    UseWithKeys(MouseKey),
    /// Install the rule that lets us open mice, which asks for the password. The client does it: a
    /// service that may gain no rights cannot. Then it sends `LookAgain`.
    GivePermission,
    /// Switch it on again, whoever switched it off. Changes nothing else, and nothing at all while
    /// it is on. There is no way back from here: that would switch a touchpad off.
    TouchpadOn(TouchpadKey),
    /// Open the desktop's own page for touchpads. `Refused` while `State::touchpads` is empty.
    /// If its program does not start, the answer says why, and it is no trouble in `State`.
    TouchpadSettings,
    /// Ask the desktop once more for the key that is held for the second actions.
    AskForKey,
    /// Nothing: the person has read it. It is not told any more.
    Close,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Program {
    /// What `Profile::apps` takes.
    pub key: String,
    pub name: String,
    /// It was in front since the service started.
    pub recent: bool,
}

/// Stands for the content of the settings: the same ones have the same revision, also after the
/// service was restarted or the file was edited by hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Revision(pub u64);

impl Revision {
    pub fn of(settings: &Settings) -> Self {
        // Not meant against somebody who looks for two with the same number. Another version of
        // Rust may count differently, which costs one needless `Stale`.
        let mut hasher = DefaultHasher::new();
        let text = serde_json::to_string(settings).expect("settings are valid JSON");
        text.hash(&mut hasher);
        Revision(hasher.finish())
    }
}
