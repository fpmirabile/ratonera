//! The settings of touchpads: what a desktop has, and what it is asked for. `crate::touchpads` decides,
//! `crate::desktop::touchpad` talks to the desktop.
use ratonera_ipc::WhichTouchpad;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The desktop that keeps the settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Keeper {
    #[serde(rename = "KDE")]
    Kde,
    #[serde(rename = "GNOME")]
    Gnome,
    Cinnamon,
    #[serde(rename = "MATE")]
    Mate,
}

/// A program, and what it is told.
pub type Page = (&'static str, &'static [&'static str]);

impl Keeper {
    /// For people.
    pub fn name(self) -> &'static str {
        match self {
            Keeper::Kde => "KDE",
            Keeper::Gnome => "GNOME",
            Keeper::Cinnamon => "Cinnamon",
            Keeper::Mate => "MATE",
        }
    }

    /// To open its own page for touchpads. Sources: the `.desktop` files of these pages.
    pub fn page(self) -> Page {
        match self {
            Keeper::Kde => ("systemsettings", &["kcm_touchpad"]),
            Keeper::Gnome => ("gnome-control-center", &["mouse"]),
            Keeper::Cinnamon => ("cinnamon-settings", &["mouse"]),
            // Its option for a page does not know the one for touchpads (`agents/touchpads.md`).
            Keeper::Mate => ("mate-mouse-properties", &[]),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Setting {
    /// Of the pointer, from -1 to 1.
    Speed,
    NaturalScroll,
    /// Times the normal speed.
    ScrollSpeed,
    TapToClick,
    IgnoreWhileTyping,
    /// `Switch` on KDE, `Clicks` elsewhere.
    TwoFingerRightClick,
}

/// What makes a press the right click, in the words of GNOME and Cinnamon. MATE has
/// the last two.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Clicks {
    /// Whatever libinput finds best for this touchpad.
    Default,
    None,
    /// The right lower corner.
    Areas,
    /// Two fingers.
    Fingers,
}

/// Exactly as the desktop has it, which can be finer than what the window shows.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Value {
    Switch(bool),
    Number(f64),
    Clicks(Clicks),
}

impl Value {
    /// KWin rounds numbers to three decimals in its file, so never `==`.
    pub fn is(self, other: Value) -> bool {
        match (self, other) {
            (Value::Number(a), Value::Number(b)) => (a - b).abs() <= 0.001,
            _ => self == other,
        }
    }
}

/// What tells touchpads apart for good. Two that are equal have the same settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Model {
    pub vendor: u16,
    pub product: u16,
    pub name: String,
}

/// `None`: the desktop has one set of settings for every touchpad.
pub type Id = Option<Model>;

/// A touchpad that Linux has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// The name of its input node, like `event5`. Another device can have it next.
    pub event: String,
    pub model: Model,
}

/// What a desktop has for one `Id` now.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub id: Id,
    pub which: WhichTouchpad,
    pub is_on: bool,
    pub off_with_mouse: bool,
    /// Those that are offered.
    pub values: BTreeMap<Setting, Value>,
}

/// From one value to another.
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub id: Id,
    pub setting: Setting,
    pub from: Value,
    pub to: Value,
    /// `to` is what the person had before us.
    pub is_back: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    /// All touchpads that Linux has now. The answer is `Read` or `Nobody`.
    Found(Vec<Found>),
    /// The same answer, about the same ones.
    Look,
    /// The answer is `Changed`.
    Change(Change),
    /// Leaves one that is on alone. The answer is `SwitchedOn`.
    SwitchOn(Id),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Said {
    /// This desktop does not let us change touchpads, or does not answer now.
    Nobody,
    /// The same, and it is not the one that we took it for: nothing that was read counts.
    AnotherDesktop,
    /// All that it lets us change, also without being asked. It can be fewer than Linux has.
    Read(Keeper, Vec<Reading>),
    Changed(Change, Outcome),
    /// Whether it is on now. `None`: the desktop does not answer.
    SwitchedOn(Id, Option<bool>),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Outcome {
    Done,
    /// Somebody else had changed it to this, just before or after us.
    Was(Value),
    /// The desktop let us write and left it as it was.
    NotTaken,
    /// It does not answer, or does not have this touchpad now. The change may have been made, or
    /// still come.
    Unknown,
}
