//! The button engine of one mouse: button events in, effects out. Pure logic: no I/O, no clock,
//! no threads. Both paths, generic and native, use this one engine, which cannot tell them apart.
//!
//! Rules:
//! - The engine performs the action of every button event it gets, the stock one included
//!   (`Mouse::stock`). Whoever feeds it follows the rules of `ButtonEvent`.
//! - `handled` holds the canonical names of buttons with an action other than `Default` in either
//!   layer, and while listening or watching every one that can be reassigned. No effect tells that it
//!   changed, or that `dpi`, `lighting` or `holds_movement` did, so read all of them again after each
//!   call.
//! - An action is chosen on press and kept until that same button is released, whatever happens
//!   to the shift layer, the profile or the settings in between. Only a macro that repeats ends
//!   before that, when the profile or the settings change. Other lights alone do not end it.
//! - Effects are carried out in order. Key downs and ups are counted across buttons and macros, so
//!   for each code the effects alternate between down and up.
//! - `now` never goes back. After waking up late, `tick` keeps the order and the gaps of a macro
//!   and does not fire the missed steps in a burst.
//! - `handle` first does what `tick` would do, so no caller can get the order wrong.
//!
//! # DPI steps
//! Each profile keeps the step that a button chose last in it, also one that has the mouse's own
//! steps. It counts until the settings of the profile have another step in use, or no longer have this
//! one. While they do, it is not used but still known, so that a preview takes nothing away: whoever
//! saves such settings sends `ForgetSteps`. "Precision mode" is no step and never remembered.
//!
//! # Second actions
//! The shift layer is in force while a button with `Action::GShift` is held, or the key of the
//! profile (`Profile::hold_key`), or both: then until both are up. The key comes from the desktop as
//! `Event::HoldKey`, and a key that another profile has is remembered too, so that changing the
//! profile while it is held is the same as with a button.
//!
//! **Its release can be lost**: the desktop stops telling when another program takes all keys, or when
//! it crashes. So a key counts as held for [`HELD_AT_MOST`] after the last sign of it: it was told to be
//! down, or a button did a second action because of it. This is looked at when a button goes down, so
//! nothing wakes up for it. A key that is pressed and let go once more is up at once.
//!
//! # Drag to scroll
//! `Action::MoveToScroll` needs the movement of the mouse, which nobody else may see meanwhile. The
//! engine asks for it, and whoever feeds the engine holds it:
//!
//! | | The engine | Whoever feeds it |
//! |---|---|---|
//! | A button with this action goes down | `holds_movement` is true from now on | holds the movement back from the desktop, and sends what it gets as `Event::Moved` |
//! | The mouse moves | `Effect::FineScroll`, once it has moved enough not to be a click | performs it like any other effect |
//! | The button goes up | `holds_movement` is false. Without movement before that: down and up of what the button does out of the box | lets the movement go |
//! | `ReleaseAll`, `Lock(true)` | false, and no click | the same |
//! | Another button goes down | false after `Event::EndScrolling`, and no click | passes the press on, and sends that event |
//!
//! - **`holds_movement` is all there is to follow.** After each call the feeder compares it with what
//!   it does, and there is no other place where movement begins or ends to be held. So a way out that
//!   nobody thought of in the engine does not leave a mouse without movement.
//! - **The feeder lets go by itself** when it is about to forget the engine, stops, fails, or loses
//!   the mouse. It needs no word of the engine for that, but sends `ReleaseAll` as always.
//! - If the movement cannot be held right now, the feeder does nothing about it: without `Moved` the
//!   button is a click when it goes up. It does not try again before the next press.
//! - A click ends it because nobody can count on hearing that the button went up: on the native path
//!   that comes on another way than the movement. A person whose pointer stands still clicks. It is
//!   the same on both paths, for the buttons that the feeder passes on, not for keys and not for
//!   reassigned buttons, which come to the engine.
//! - A second button with this action changes nothing until both are up. Each is a click if the mouse
//!   has not moved enough since the first of them went down.
//! - Other settings, another profile and `Listen` do not cut it, like everything else that is held.
//! - On the generic path `GenericMouse` is the feeder, and takes the movement out of the frames that
//!   it has anyway. On the native path it is the loop of the service, with a
//!   `ratonera_input::Movement`.
#![warn(clippy::unwrap_used)]
mod engine;
mod playback;

pub use engine::{Engine, HELD_AT_MOST};

use ratonera_model::{ButtonEvent, ProfileId};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Button(ButtonEvent),
    /// Someone outside chose a profile, by hand or because a game got the focus. An unknown id
    /// changes nothing. Held keys and buttons are not cut; repeating macros stop.
    SelectProfile(ProfileId),
    /// The mouse is gone, or we must let go of it. Everything held is released, macros and layers
    /// are dropped, and an up without a down afterwards is ignored.
    ReleaseAll,
    /// Every macro ends now and lets go of what it holds, also one that plays once. What buttons
    /// hold themselves goes on, and any of them can start a macro again.
    StopMacros,
    /// From now on every button that can be reassigned only tells that it goes down or up
    /// (`Effect::Heard`), or no longer. One that is down at that moment is not told: it finishes
    /// what it did, or does nothing more if it was told before.
    Listen(bool),
    /// This key of the keyboard went down or up, as the desktop says. Down once more is no mistake.
    HoldKey {
        key: u16,
        down: bool,
    },
    /// The screen is locked: releases everything and presses no more keys, which would go into the
    /// password field, plays no macro and starts no program. Mouse buttons and DPI go on.
    Lock(bool),
    /// From now on `Effect::Pressed` tells every button that can be reassigned, which goes on doing
    /// its work; or no longer. One that is down at that moment is not told.
    Watch(bool),
    /// Back to the DPI step of the settings in the active profile, after a button chose another one.
    SavedDpi,
    /// The same in these profiles, whatever is active.
    ForgetSteps(Vec<ProfileId>),
    /// The mouse has moved by so much, as Linux counts it: right and down are positive. Only while
    /// `holds_movement` says so; otherwise nothing happens.
    Moved {
        x: i32,
        y: i32,
    },
    /// A mouse button that is none of the engine's went down. The buttons that scroll do nothing more
    /// until they go down again. If none does, nothing happens.
    EndScrolling,
}

/// Something to be done outside. See the rules above.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// A Linux key code. `BTN_*` codes belong to the virtual mouse, the rest to the keyboard.
    /// Each one is a report of its own, so programs see modifiers before the key.
    Key {
        code: u16,
        down: bool,
    },
    /// Wheel steps; positive is right and up, as in Linux.
    Scroll {
        x: i32,
        y: i32,
    },
    /// A part of a wheel step, in 120ths (`REL_WHEEL_HI_RES`); positive is right and up. `steps_x` and
    /// `steps_y` are the whole steps that are complete with it, for programs that know only those.
    /// The engine counts them, so whoever performs this has nothing to remember.
    FineScroll {
        x: i32,
        y: i32,
        steps_x: i32,
        steps_y: i32,
    },
    /// The active profile changed; the parts the engine does not handle must follow.
    ProfileChanged(ProfileId),
    Launch {
        program: String,
        args: Vec<String>,
    },
    /// While listening, instead of the action.
    Heard(ButtonEvent),
    /// While watching, before the action. Down and up alternate, except that `ReleaseAll` tells no up.
    Pressed(ButtonEvent),
}
