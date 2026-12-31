//! What `core` is told and what it answers: the words between those who decide (`core` and its parts)
//! and those who carry out (`shell` and `desktop`). Nothing here does anything or knows how it is done,
//! so no `tokio` and no `zbus`.
pub mod hold_key;
pub mod speed;
pub mod touchpad;

use crate::Command;
use ratonera_ipc::{ByHand, Link};
use ratonera_model::ipc::MouseKey;
use ratonera_model::{Config, LastSteps, Mouse};
use std::path::PathBuf;

/// A mouse that is there.
#[derive(Debug, Clone, PartialEq)]
pub struct Seen {
    /// Different for every connection, also of the same mouse.
    pub place: String,
    /// The nodes it is used through. With others it has to be opened anew.
    pub nodes: Vec<PathBuf>,
    /// Without capabilities if only the mouse itself can tell them.
    pub mouse: Mouse,
    /// `Connected`, `NoPermission` or `AsksFirst`.
    pub link: Link,
    /// With `NoPermission`: our rule leaves it out as a keyboard, so `Fix::GivePermission` does not
    /// help, and the person has to agree as for `AsksFirst`.
    pub is_left_out: bool,
    /// Linux shows only a receiver, whose number says nothing about the mouse behind it.
    pub is_receiver: bool,
    pub simulated: bool,
}

/// The program in front.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct App {
    /// In lowercase, the best one first. A profile can name any of them; the window offers the
    /// first. Never empty.
    pub keys: Vec<String>,
    pub name: String,
    /// Our own window. While the person changes the profile of a game, it stays in force.
    pub is_ours: bool,
}

/// Why no mouse is used right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rest {
    /// The computer is about to sleep.
    Sleep,
    /// Another person uses the computer.
    Away,
}

/// Whether Ratonera starts when the computer turns on, or why there is no switch for it here.
pub type Starts = std::result::Result<bool, ByHand>;

/// Something to be done outside, in this order.
#[derive(Debug, Clone, PartialEq)]
pub enum Order {
    /// A new loop for this mouse, in place of the one it has.
    Start {
        key: MouseKey,
        /// Goes with everything that this loop tells (`Core::noticed`).
        run: u32,
        place: String,
        config: Option<Config>,
        /// What buttons chose last, as far as anybody knows.
        steps: LastSteps,
        /// The person has agreed to `Link::AsksFirst`.
        with_keys: bool,
    },
    Send(MouseKey, Command),
    /// The mouse is gone.
    End(MouseKey),
    /// Look for mice (`Core::seen`) and for other programs that change them (`Core::rivals`).
    Look,
    Launch {
        program: String,
        args: Vec<String>,
    },
    /// Say this once, for a person who does not look at Ratonera now.
    Notify {
        title: String,
        text: String,
    },
    /// On the screen for a moment, in the place of the one before.
    Show(String),
    /// From -1 to 1. No mouse: of all, where the desktop has only one speed.
    DesktopSpeed(Option<MouseKey>, f64),
    /// The one that the desktop had before the first `DesktopSpeed`.
    DesktopSpeedBack(Option<MouseKey>, f64),
    /// Read the speed of the pointer again, for every mouse.
    LookAtSpeeds,
    /// The answer goes to `Core::touchpad_said`.
    Touchpad(touchpad::Ask),
    /// The answer goes to `Core::key_said`.
    HoldKey(hold_key::Ask),
    /// See whether we start when the computer turns on (`Core::starts_with_system`), and whether the
    /// desktop can tell about a key (`Core::key_said`): it may have changed since.
    LookAtStart,
    /// Hand all mice back and end.
    Stop,
}
