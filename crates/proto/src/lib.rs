//! Talking to a mouse in the protocol of its maker. One module per family; here only what they
//! share. Rules for every family:
//! - Each has its own list of accepted messages, checked before a byte is sent. Firmware update
//!   messages have no encoder and are in no list.
//! - The memory of the mouse is never written behind the user's back; see `Lifetime`.
//! - A mouse that no family recognises is never sent anything.
#![warn(clippy::unwrap_used)]
mod dpi;
pub mod hidpp;

#[cfg(test)]
const _: () = assert!(!ratonera_model::REAL_MICE);

use ratonera_model::clock::Time;
use ratonera_model::ipc::{Battery, Unavailable};
use ratonera_model::{ButtonEvent, ButtonId, DpiSettings, Lighting, Mouse};
use std::collections::BTreeSet;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("i/o: {0}")]
    Io(#[from] std::io::Error),
    #[error("the mouse did not answer in time")]
    Timeout,
    /// It may come back.
    #[error("the mouse is asleep or switched off")]
    Offline,
    /// Someone used the `Waker` before the mouse was opened. Says nothing about the mouse.
    #[error("interrupted")]
    Woken,
    /// Final: the node disappeared.
    #[error("the mouse was unplugged")]
    Gone,
    #[error("this mouse does not support {0}")]
    Unsupported(String),
    /// It answered with an error of its protocol.
    #[error("the mouse refused {request}: error {code:#04x}")]
    Device { request: String, code: u8 },
    #[error("invalid data: {0}")]
    Invalid(String),
    /// By us, before anything was sent.
    #[error("refused: {0}")]
    Refused(String),
}
pub type Result<T> = std::result::Result<T, Error>;

/// All we want from the mouse, as a whole. There are no single commands, so nothing can be
/// forgotten after it sleeps or reconnects.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Desired {
    /// Canonical names, as `Engine::handled` gives them.
    pub handled: BTreeSet<ButtonId>,
    /// `None`: leave as it is.
    pub dpi: Option<u16>,
    /// `None`: the mouse's own, which comes back if another one was in force.
    pub report_rate_hz: Option<u16>,
    /// `None`: the mouse's own lights.
    pub lighting: Option<Lighting>,
    /// Something goes on until the mouse says stop, such as a repeating macro: notice soon if the
    /// mouse is gone, although it has nothing to say. Costs a question every second.
    pub watch: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NativeEvent {
    Button(ButtonEvent),
    /// Out of reach. No ups follow for the buttons that were down: release everything.
    Offline,
    /// Back, and everything desired is in force again, except for buttons that are down or may be:
    /// see `take_over`. Those already down are not reported until they have been released and
    /// pressed again, as far as the driver can know.
    Online,
    /// Part of what is desired could not be set, for this reason. The rest works.
    Failed(String),
    /// Another program changed what we had set, and it is being put back, once.
    Interfered,
    /// Only while the mouse works by itself: one of its own buttons has changed its DPI step or its
    /// stored profile, so `own_dpi` has a new answer.
    OwnDpi,
    /// The driver gives the mouse up, for this reason. Buttons that were down have been reported up,
    /// and none are reported any more. Release everything, also the movement of the mouse: a macro
    /// that repeats could not be stopped with the mouse, and handing it back can take seconds. That
    /// comes next, with `hand_back` or by itself in the next `next_event`.
    Stopped {
        why: String,
        /// It does not take what we want, or another program is stronger. Otherwise too many
        /// messages were lost, which says nothing about the next time.
        for_good: bool,
    },
}

/// A connected mouse that speaks its maker's protocol. One thread owns it and calls it.
///
/// Until `take_over` nothing is written: finding out the capabilities only reads.
///
/// Which path a mouse takes: native when `capabilities().buttons` says `Path::Native`, generic
/// when it is `None`. A driver says `Native` only if it knows for sure which button is the left
/// one; without a device file that is never the case, though it may still offer DPI and polling rate.
/// The two paths are never used for the buttons of one mouse at the same time.
pub trait NativeMouse: Send {
    /// Who it is and what it can do, as read from the mouse. What the mouse says wins over the
    /// device file.
    fn mouse(&self) -> &Mouse;

    /// Why buttons or settings that this family knows are not offered, for the user. Empty when all
    /// are, or when the mouse simply lacks the rest.
    fn limits(&self) -> &[Unavailable] {
        &[]
    }

    /// The last one known. Without waiting for the mouse.
    fn battery(&self) -> Option<Battery> {
        None
    }

    /// When the mouse, or its receiver for it, last said anything at all.
    fn last_heard(&self) -> Option<Time> {
        None
    }

    /// Only Linux can tell when it is used again. Either it has not answered for a while, and nothing will
    /// announce it when it is back: it is asked again a few times and then left alone, until
    /// `set_desired`, `hand_back` or `moved`. Or it has its own lights back because it lies still.
    fn is_silent(&self) -> bool {
        false
    }

    /// Linux has just heard the mouse, so a silent one is worth another question, and the lights are
    /// wanted again.
    fn moved(&mut self) {}

    /// The polling rate that it had before `take_over`, once that is done. `None`: it does not say, or
    /// it cannot change with a profile. Without waiting for the mouse.
    fn own_report_rate_hz(&self) -> Option<u16> {
        None
    }

    /// The DPI steps for every profile that has none: with them the DPI buttons, whose work is ours
    /// after `take_over`, go on doing the same as before, and leaving a game brings back the DPI
    /// that the mouse had. `active` is the step in force before we changed anything; if it was at
    /// none of its steps, the one it starts with. Only reads, and blocks until done; ask before
    /// `take_over`.
    ///
    /// If the mouse does not say its steps, these are ready-made ones around the DPI in force. No
    /// one else needs to invent any. `None` when the DPI of this mouse cannot change with a profile.
    fn own_dpi(&mut self) -> Result<Option<DpiSettings>> {
        Ok(None)
    }

    /// Takes the buttons and applies `desired`. Blocks until done.
    /// - Before the first change, saves outside the process what `hand_back` needs. If that
    ///   fails, nothing is changed. If that record disappears later, it is written again before
    ///   the next change.
    /// - The left button is never silenced, and a `desired` that handles it is refused.
    /// - A button that is down stays with the mouse until its release. Where the driver cannot know
    ///   what is down, that can include the first press: see `hidpp::Transport::pressed`.
    /// - If any step fails, hands the mouse back and returns the first error. Lights are no such
    ///   step: they are set afterwards, inside `next_event`, and a mouse that refuses them says so
    ///   with `Failed` and keeps all the rest.
    fn take_over(&mut self, desired: Desired) -> Result<()>;

    /// Replaces what is desired and returns at once. The writing happens inside `next_event`; if
    /// this is called again before that, the older value is never sent. A button that is down
    /// changes only after its release. Does nothing before `take_over`.
    fn set_desired(&mut self, desired: Desired);

    /// Sends what is pending and returns the next event. `None` at `deadline`, or before it when
    /// someone used the `Waker` that the mouse was opened with, or when `battery` or `is_silent` has
    /// something new. Never holds back a button event to wait for the answer to a write.
    ///
    /// After `take_over`, reports the buttons in `handled` and also those that the mouse stops
    /// serving because we took over (on HID++ the DPI, profile and wheel tilt buttons). The
    /// engine performs the stock function of the latter. `Error::Gone` is final.
    fn next_event(&mut self, deadline: Time) -> Result<Option<NativeEvent>>;

    /// Returns the mouse to how `take_over` found it, checks it by reading back, and only then
    /// deletes what was saved. Works in a new process after a crash, and when there is nothing to
    /// undo. An error, also from passing `deadline` with the mouse asleep, means it is still owed:
    /// what was saved stays, and whoever starts next tries again.
    ///
    /// Returns what could not be put back, for the user. That can only be the DPI, the polling rate or
    /// the lights, for which the buttons must not wait. When the driver hands the mouse back by itself,
    /// inside another call, `next_event` says it with `Failed`.
    fn hand_back(&mut self, deadline: Time) -> Result<Vec<String>>;
}
