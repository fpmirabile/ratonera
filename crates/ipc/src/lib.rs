//! What the service and the window say to each other: the whole contract between the two. The
//! `ratonera` command uses it too.
//!
//! # The two sides
//! A [`Host`] has the mice: the service, or [`fake::FakeHost`]. For each client it opens a
//! [`Session`], which is everything a client can do. [`serve`] puts a host on D-Bus, and
//! [`Client`] is a session on the other end. So a session is used in the same way whether there is
//! a bus in between or not, and one set of tests, [`contract`], holds all of them to the same
//! behaviour: `contract_tests!` runs it against whatever implements [`contract::World`].
//!
//! | Who writes | implements | tries it with |
//! |---|---|---|
//! | the service | `Host` and `Session` | `contract_tests!`, whose clients are [`contract::Watcher`]s |
//! | the window | nothing; it uses a `Session` | `FakeHost::connect`, or `ratonera-simulated-service` |
//!
//! There are two things to ask for: the [`State`], which is what is so right now, and the
//! [`Settings`], which are what the person wants. The settings are one document for all mice, with
//! one [`Revision`]. What one mouse has in them is under its `Mouse::model`, also while it is not
//! connected. The functions of [`Settings`] change them (`change`, `follow`, `remove_profile`,
//! `remove_macro`), so that every client does it in the same way.
//!
//! # Rules for every session
//! - **No call waits** for a mouse, a person or another program. A call that starts something
//!   returns at once, and what came of it is in the next [`State`].
//! - **[`Event::Changed`] says only that something changed.** Ask for the state then. It is not
//!   repeated until this client has asked, so there is no flood and no timer. Over D-Bus, events
//!   begin with the first call.
//! - **Settings cannot be overwritten unseen.** [`Session::set_settings`] names the [`Revision`] it
//!   is based on, and fails with [`Error::Stale`] if that is no longer the one in force. Then read
//!   them again and tell the person.
//! - **A mouse for which nothing was changed is only looked at** (`Settings::config_of` is `None`):
//!   it does its own work, and nothing is written to it. The first settings that change something
//!   for it take it over. Those that change nothing for it any more hand it back:
//!   [`Session::give_back`], and also undoing the first change. Setting the old settings again
//!   undoes a `give_back`.
//! - **A mouse with a button for the next profile** is used without any change of its own as soon as
//!   there is a second profile (`Settings::has_work_for`). Before that the button goes through the
//!   profiles that are stored in the mouse, which [`MouseState::own_profiles`] says. After a
//!   `give_back` it is so again, until something is changed for this mouse.
//! - **Each profile keeps the DPI step that a button chose last in it**, for each mouse, also over a
//!   restart. It is no setting, so it has no revision and nothing undoes it. Settings with another
//!   step in use, or without this one, are the later choice.
//! - **One profile is in use for all mice** ([`State::profile`]), whoever chose it: a client, the
//!   program in front, or a button of any mouse.
//! - **A preview and listening belong to one client** and end when it leaves, so a window that
//!   crashes leaves nothing behind. Another client gets [`Error::Busy`] meanwhile. Any number of
//!   clients can watch.
//! - **Paused** ([`Session::pause`]) every mouse is handed back and works by itself. No setting
//!   changes by that, and settings can be changed meanwhile: they count from `resume` on.
//! - **Dropping a session is leaving.**
//!
//! # Keys and buttons
//! The service never reads a keyboard (`agents/input.md`). The one key that a person may choose to
//! hold for the second actions is told by the desktop: [`KeyToHold`]. To record keys, the window
//! listens to its own keyboard. For the buttons of the mouse there are two calls:
//! - [`Session::watch`], while the page of a mouse is shown. The buttons go on doing their work, and
//!   the window lights them up on the drawing. The speed is followed too: [`MouseState::speed`] and
//!   `own_dpi` change when a DPI button is pressed, also on a mouse that is only looked at.
//! - [`Session::listen`], only while a macro is recorded. It keeps the buttons from doing anything
//!   meanwhile.
//!
//! **What can be seen on a mouse that is only looked at**, or while Ratonera is paused, is what it
//! tells without being asked for anything that changes it:
//! - the buttons that Linux gets too, which are all of them on a mouse of any brand;
//! - on a Logitech mouse the DPI step after each press of a DPI button. That was seen on the real
//!   one, in the mode in which it does its own work (`agents/real-devices.md`, P2).
//!
//! Its other special buttons (G-Shift, DPI shift, the one for profiles) reach nobody then: the
//! mouse would have to be told to report them, and nothing is written to such a mouse. They light up
//! from the first change on. A mouse of another brand that changes its speed by itself never says so.
//!
//! # Lights, pointer steps and polling rate
//! `Mouse::capabilities` says what this mouse offers, and the window shows nothing else. What a
//! profile wants is in `Profile`, where `None` is always the mouse's own: it comes back when a
//! profile that says something else ends. [`MouseState`] says what is in force.
//! - **To try a light effect**, [`Session::preview`] settings in which the profile in use has it.
//!   Repeat that at least every [`PREVIEW`] while the person looks at it. It ends by itself
//!   when the window closes, crashes or hangs.
//! - **Lights that this mouse cannot do** are no reason to refuse settings, which may come from
//!   somewhere else. The profile is used without them, and [`Trouble::lights_left_out`] is among
//!   the troubles of the mouse. A DPI or a polling rate that it lacks is refused.
//!
//! # Adding a mouse
//! Every mouse works without this. A description only gives a mouse a better name, its buttons names
//! instead of numbers, and the drawing markers. [`MouseState::described_by`] says who it is from:
//! - `Nobody`: the window offers "Set up buttons";
//! - `Ratonera`: there is nothing to add;
//! - `Person`: the window offers to change it, to share it and to take it away. With `replaces_ours`
//!   it says that this file is used although Ratonera has one for this mouse.
//!
//! **The steps**, for a window that has only this text:
//! 1. [`Session::find_buttons`]. Ask for **the left button**, and only for that. [`Event::Heard`]
//!    tells it down and up. It clicks as always, here and later, so nobody is locked out; and as
//!    long as it has not been pressed, every other button does its work too and none is told.
//! 2. Then ask for the others, one after the other. Each is told with `Heard` and does nothing else.
//!    The left one is not told any more. One that is pressed twice is told twice.
//! 3. [`Session::end_listening`]. It also ends by itself, with [`Event::ListeningEnded`]:
//!    [`LISTENING`] after the last press, when the mouse goes away or is added or given back, when
//!    the screen is locked, and while Ratonera is paused. Then the window begins again at step 1 and
//!    keeps what it has. Whichever way it ends, all buttons are back at their work.
//! 4. Let the person name the buttons and put the markers where they belong. Nothing is running
//!    meanwhile.
//! 5. [`Session::add_mouse`] with a [`Description`], which names each
//!    button as `Heard` did, the left one among them. `Refused` says all that is wrong with it at
//!    once. Then `described_by` is `Person`, and `Mouse::spec` has the names, hints and markers, as
//!    for a mouse that Ratonera ships a file for.
//!
//! To change it, begin with what `Mouse::spec` has and call `add_mouse` again with all of it;
//! `find_buttons` is needed only for new buttons. **Settings stay** through all of this: they are by
//! button, whatever it is called. After `add_mouse` and `forget_mouse` the revision can be another
//! one, because the names in the settings have changed.
//!
//! `add_mouse` and `forget_mouse` are `Refused` if somebody has changed the file since the service
//! last looked at it. It looks again then, so the next [`State`] has what is in there now.
//!
//! **Only a receiver.** Where Linux does not show the mouse behind a receiver, its number would
//! stand for every mouse that somebody uses with one like it. So `find_buttons` and `add_mouse` are
//! `Refused` there, and say why. The mouse works.
//!
//! **Files.** Each is `devices/<id>.toml` in the person's own folder (`~/.config/ratonera`), the same
//! format as in `docs/adding-a-mouse.md`. One made or changed by hand counts at once too, and the
//! settings of its mouse go along to its `id`, unless there are some under that already: at once, or
//! when the mouse is connected again. One with a mistake is left out, which the troubles of
//! [`State`] say, and concerns no other mouse.
//!
//! **Sharing.** [`Session::share_mouse`] gives a [`SharedMouse`]. Show its text, and save it with
//! [`SharedMouse::save`] in [`downloads`] or where the person says, and show `how`. **Nothing is
//! ever sent.** The file has no serial number: the service never reads one. The name is what the
//! person typed, so let them read it before.
//!
//! **A mouse that Linux takes for a whole keyboard** ([`MouseState::rule`]) needs two things first,
//! and no file takes the place of either: the person agrees (`Link::AsksFirst`), and Linux gets a
//! rule for this one model.
//!
//! **A Logitech mouse** that Ratonera has no file for is added like any other. Its special buttons
//! are left out: only its maker's protocol could tell them, and which of them is which must be
//! measured before anything may be written to such a mouse. They go on doing what they do.
//!
//! # All settings in one file
//! For another computer, or to begin again. [`save_settings`] makes the file, which does not name
//! the home folder of the person. To bring one in, [`read_settings`] and **show `inside` and `warning` before** [`Session::bring_in`]: whoever made
//! the file may be a stranger, and it can start programs. To undo it, bring in what `all_settings`
//! gave before. The file is chosen with [`choose_file`], in the window of the desktop; where there is
//! none, let the person type it.
//!
//! # Touchpads
//! Their settings belong to the desktop, which keeps them for every program, also when Ratonera is
//! gone. The service only changes them there (`agents/touchpads.md`).
//! - **Nothing in this contract can switch a touchpad off**, on any desktop. [`Fix::TouchpadOn`]
//!   switches one on.
//! - **The window shows what `TouchpadState::now` has** and nothing else. GNOME has no scroll speed,
//!   for example. Its words name `TouchpadState::desktop`, and say that it counts for every touchpad
//!   where [`WhichTouchpad::All`] says so.
//! - **Undo and "as it was before"** have no call of their own: the client sends the old values, or
//!   `TouchpadState::before`, with [`Session::set_touchpad`]. What is again as it was before is no
//!   longer in `before`.
//! - **What the person changes elsewhere is theirs:** it stays, and what was before is forgotten.
//!   If it is found while one of our changes is made, it becomes what was before that change.
//! - A host on a desktop with one pointer speed for all mice runs
//!   [`one_speed_contract_tests!`](crate::one_speed_contract_tests) too.
//! - A host that can have touchpads runs [`touchpad_contract_tests!`](crate::touchpad_contract_tests)
//!   too, once for each kind of desktop.
//!
//! # The tray
//! It lives in the service and is a client like any other, with a `Session` of its own from
//! [`Host::connect`]. So it can do no more than the window, and both hear what the other does.
//! | Shows or does | With |
//! |---|---|
//! | the mouse and its battery, also when it is low | `MouseState::battery`, `Battery::is_low` |
//! | its speed, and its steps | `MouseState::speed` and `own_dpi`; [`Session::settings`], again when the revision is another one; [`Session::use_saved_dpi`] |
//! | the profiles, and the one in use | [`Session::settings`]; [`State::profile`] |
//! | another profile, or what the program in front asks for ("Automatic") | [`Session::choose_profile`] |
//! | "Stop all macros", while one plays | [`State::plays_macro`], [`Session::stop_macros`] |
//! | "Pause Ratonera", "Resume Ratonera" | [`State::paused`], [`Session::pause`], [`Session::resume`] |
//! | "Open Ratonera", also a click on the icon | [`only_window`]: it starts the program of the window, which looks whether there is one |
//! | "Quit Ratonera" | [`quit`]: the window closes too |
//!
//! # On D-Bus
//! Session bus, name `io.github.ratonera`, object `/io/github/ratonera`, interface
//! `io.github.ratonera.Daemon1`. A mouse is its [`MouseKey`], `u`, and a
//! touchpad its [`TouchpadKey`].
//!
//! | Method | In | Out |
//! |---|---|---|
//! | `State` | | `s` version, `s` [`State`] as JSON |
//! | `Settings` | | `t` revision, `s` [`Settings`] as JSON |
//! | `SetSettings` | `t` based on, `s` JSON | `t` the new revision |
//! | `AllSettings` | | `s` [`AllSettings`] as JSON |
//! | `SettingsText` | | `s` |
//! | `ReadSettings` | `s` the text | `s` [`AllSettings`] as JSON |
//! | `BringIn` | `s` [`AllSettings`] as JSON | `s` the file with those from before |
//! | `UseSavedDpi` | `u` | |
//! | `SetDesktopSpeed` | `u`, `n` | |
//! | `Preview`, `EndPreview` | `s` JSON; nothing | |
//! | `Watch`, `EndWatching` | `u`; nothing | |
//! | `Listen`, `FindButtons`, `EndListening` | `u` | |
//! | `AddMouse` | `u`, `s` [`Description`] as JSON | |
//! | `ForgetMouse` | `u` | |
//! | `ShareMouse` | `u` | `s` [`SharedMouse`] as JSON |
//! | `ChooseProfile` | `s` id, empty for automatic | |
//! | `Pause`, `Resume` | | |
//! | `StopMacros` | | |
//! | `Programs` | | `s` list of [`Program`] as JSON |
//! | `StartWithSystem` | `b` | |
//! | `Fix` | `s` [`Fix`] as JSON | |
//! | `GiveBack` | `u` | `t` the new revision |
//! | `GiveBackAll` | | `t` the new revision |
//! | `SetTouchpad` | `u` touchpad, `s` [`TouchpadSettings`] as JSON | |
//! | `LookAtDesktop` | | |
//! | `Quit` | | ends the service: because the person stops it or closes all of Ratonera, or to start another version |
//! | `QuitAll` | | ends the window and then the service: [`quit`] |
//!
//! Signals, each sent to one client and never broadcast: `Changed`, `Pressed` and `Heard` (`s`
//! button, `b` down), `ListeningEnded`. Errors: `io.github.ratonera.Error.` and the name of the [`Error`].
//!
//! The window has a name of its own, `io.github.ratonera.Window`, with one method, `Show` (`s` token,
//! may be empty), at `/io/github/ratonera/Window`, interface `io.github.ratonera.Window1`: see
//! [`only_window`]. It fails while the window closes with all of Ratonera. From there the service broadcasts `Quit` when the person ends Ratonera, for every
//! window, also for one that is only about to open. When the service ends without it, the window stays
//! and says so.
//!
//! **Versions.** Window and service come in one package and must be the same version, so nothing
//! here needs to stay compatible, except the first `s` of `State`, `Quit` and `QuitAll`: with those a
//! new window recognises an old service ([`Error::OtherVersion`]), replaces it
//! ([`Client::restart_service`]) or ends it ([`Client::quit`]). A plain call never starts the service; [`Client::start_service`]
//! does.
//!
//! # Security
//! - **Who may call:** every program of the same user. The session bus lets no other user in, and
//!   we add no check, because programs of one user cannot be told apart reliably. A sandbox such
//!   as Flatpak keeps its programs out unless the person allows this name. Never serve this on the
//!   system bus.
//! - **What a hostile program of the user could do:** set a button to start a program, read the
//!   settings with the recorded macros in them, disable buttons, stop the service, or take our
//!   name while the service is not running. It could already start programs, read and change our
//!   files, and end our processes. It does not get further than the person: we run without special
//!   rights, the left click always works, and nothing here writes the mouse's memory.
//! - **What is never sent:** serial numbers, window titles, keys as they are typed, and the
//!   buttons pressed, except to a client that watches or listens. The session bus lets the programs of the
//!   user monitor all of its traffic, though. One that does sees those buttons too, and a macro
//!   when it is saved or read: record no passwords.
//! - **Limits:** [`MAX_TEXT`] for each text, checked before it is read, and
//!   [`AllSettings::MAX_BYTES`] for that of a file with all settings; [`MAX_CLIENTS`] at a time.
//!   The bus itself lets larger messages through, so a hostile program can make us hold one for a
//!   moment.
//!
//! # Why zbus
//! Measured on 2026-12-29 (Arch, Rust 1.101, release profile of this workspace, 4 jobs): one small
//! service with one method and one signal, idle on a private bus. "Added" is above the same
//! program without a bus (366 kB, 0.43 MB of its own).
//!
//! | | Program, added | Memory, added | Wake-ups idle | Clean build | Licence |
//! |---|---|---|---|---|---|
//! | zbus 5.19 on tokio, one thread | 1.5 MB | 1.5 MB | 0 | 43 s | MIT |
//! | zbus 5.19 as it comes (async-io) | 1.4 MB | 1.5 MB | 2 per second | 46 s | MIT |
//! | dbus 0.9 (libdbus) | 0.6 MB | 0.6 MB | 1 per second in its `serve` | 11 s | Apache-2.0 or MIT; the C library is AFL or GPL |
//! | rustbus 0.19 | 0.1 MB | 0.15 MB | 0 | 7 s | MIT |
//!
//! rustbus is the lightest, but brings second versions of `nix`, `syn` and `thiserror`, and the
//! window contains zbus already (Slint's accessibility). dbus needs C headers to build. zbus stays
//! below the limits of `agents/architecture.md`; only on tokio does it keep the one about wake-ups.
//!
//! This crate with two simulated mice, all of it: 3.1 MB program, 3.1 MB of memory of its own,
//! no wake-up in 30 seconds, also after 200 clients have come and gone.
//!
#![warn(clippy::unwrap_used)]
mod client;
pub mod contract;
pub mod fake;
mod file_dialog;
mod one_file;
mod server;
mod share;
mod state;
mod window;
mod wire;

pub use client::Client;
pub use file_dialog::choose_file;
pub use one_file::{FILE_NAME, beside, content, read_settings, save_settings, settings_text};
pub use server::{Server, serve, wait_for_turn};
pub use share::*;
pub use state::*;
pub use window::{CLOSING, Call, Called, OnlyWindow, only_window, quit};
pub use wire::{Bus, MAX_CLIENTS, MAX_TEXT};

use ratonera_model::ipc::{MouseKey, TouchpadKey};
use ratonera_model::{AllSettings, ButtonEvent, Description, ProfileId, Settings};
use std::time::Duration;

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// How long a preview lasts after the last `Session::preview`.
pub const PREVIEW: Duration = Duration::from_secs(10);
/// How long listening lasts: as long as a macro may. Looking for buttons goes on for as long after
/// each press.
pub const LISTENING: Duration = Duration::from_millis(ratonera_model::MAX_MACRO_MS);
/// What `Session::set_desktop_speed` takes; 0 is what the desktop calls normal.
pub const DESKTOP_SPEED: std::ops::RangeInclusive<i8> = -10..=10;

/// Gets the events of one client. Called from any thread, also in the middle of a call, so it only
/// passes the event on: it does not wait and does not use the session.
pub type Listener = Box<dyn Fn(Event) + Send + Sync>;

/// The side that has the mice.
pub trait Host: Send + Sync {
    /// A new client. It has left when the session is dropped.
    fn connect(&self, listener: Listener) -> Box<dyn Session>;

    /// End the program and hand the mice back, because a client asked for it or because the bus,
    /// and with it the person's session, is gone. Returns at once, as a `Listener` does.
    fn stop(&self);
}

/// Everything a client can do. See the rules above.
///
/// With a mouse that is not connected (any more), every call that names one fails with
/// `NoSuchMouse`.
pub trait Session: Send + Sync {
    fn state(&self) -> Result<State>;

    /// Those that are in force and saved. Where a part of the file could not be used, the last ones
    /// that worked are here in its place, and a trouble says so.
    fn settings(&self) -> Result<(Revision, Settings)>;

    /// Checks (`Settings::check_change`, with the mice that are there), saves and applies. A mouse
    /// that is away gets them when it is back. Fails with `Refused` and changes nothing if something
    /// is wrong. Ends a preview, whoever began it. A mouse for which nothing is different hears
    /// nothing of it: its macros go on, and so does the DPI step that a button of it chose
    /// (`use_saved_dpi`).
    ///
    /// Where the part of a mouse in the file cannot be used, the file keeps what it says there until
    /// settings come in which that mouse has something else.
    fn set_settings(&self, based_on: Revision, settings: Settings) -> Result<Revision>;

    /// The settings and the person's own device files.
    fn all_settings(&self) -> Result<AllSettings>;

    /// The same as the text of one file. `Refused` if that would be too large to be brought in again,
    /// which only settings that were written by hand can be. The service makes and reads that text, and the window
    /// is half a megabyte smaller without that.
    fn settings_text(&self) -> Result<String> {
        settings_text(&self.all_settings()?)
    }

    /// What such a text says, for `bring_in`. Changes nothing. `Refused` says in one sentence why it
    /// cannot be used.
    fn read_settings(&self, text: &str) -> Result<AllSettings> {
        AllSettings::parse(text, std::env::home_dir().as_deref()).map_err(Error::Refused)
    }

    /// These in the place of all that `all_settings` has now, and nothing else changes. A copy of
    /// what was there is kept, and its file is returned: it can be brought in like any other.
    /// `Refused` for what `AllSettings::check` refuses, and then nothing has changed, as after
    /// `Failed`.
    ///
    /// What does not fit a mouse is no reason to refuse the rest. A mouse that is there has then what
    /// it had last, and a trouble says so; one that comes later is checked then. A mouse with keys
    /// that the person has not agreed to use is not used, whatever the file has for it.
    fn bring_in(&self, all: AllSettings) -> Result<String>;

    /// Back to the DPI that the settings say in the profile in use, after a button of this mouse chose
    /// another step. The other profiles and the other mice keep theirs. Tries once more if the mouse
    /// works by itself although it has settings. Nothing happens if nothing is changed for it, or
    /// while Ratonera is paused.
    fn use_saved_dpi(&self, mouse: MouseKey) -> Result<()>;

    /// The pointer speed of the desktop for this mouse, within `DESKTOP_SPEED`. It belongs to the
    /// desktop and not to the settings, so it is the same in every profile and has no revision: the
    /// last one wins. It takes no mouse over, because only the desktop changes. `Refused` where
    /// `Speed::desktop` is `None`.
    fn set_desktop_speed(&self, mouse: MouseKey, speed: i8) -> Result<()>;

    /// Applies settings without saving them, for as long as `PREVIEW`. Call it again with others
    /// while the person drags, or with the same ones to go on; up to ten times a second. Refuses
    /// what `set_settings` refuses, and everything while Ratonera is paused.
    fn preview(&self, settings: Settings) -> Result<()>;

    /// Back to the saved settings. Nothing happens without a preview of this client.
    fn end_preview(&self) -> Result<()>;

    /// From now on `Event::Pressed` tells this client the presses and releases of this mouse, which
    /// go on doing their work, and the state follows its speed. Not of the left button, which is the
    /// same everywhere. See "Keys and buttons" for what cannot be seen.
    ///
    /// One mouse at a time: another one takes its place. Lasts until `end_watching`, also while the
    /// mouse is away. A button that was down when the mouse went away is not told to be up. Watch
    /// only while the page is in front of the person: it costs a wake-up for each movement of a
    /// mouse that is only looked at.
    fn watch(&self, mouse: MouseKey) -> Result<()>;

    /// Nothing happens if this client does not watch.
    fn end_watching(&self) -> Result<()>;

    /// Only to record a macro. From now on `Event::Heard` tells the presses and releases of every
    /// button that can be reassigned, and they do nothing else. Not of the left one, which works as
    /// always. Lasts until `end_listening`; with `ListeningEnded` it ends by itself, after
    /// `LISTENING` or when the mouse goes away or is no longer ours.
    ///
    /// A button that is down when it begins is not told and finishes what it did. One that is down
    /// when it ends does nothing on its release. `Refused` for a mouse that is not `Connected`, that
    /// is only looked at, or while Ratonera is paused: then nobody can hold its buttons back, and the
    /// recording has only the keys.
    fn listen(&self, mouse: MouseKey) -> Result<()>;

    /// To describe a mouse: see "Adding a mouse". `Event::Heard` tells the left button, which clicks
    /// as always, and only once that has gone down and up every other one, which does nothing else
    /// from then on. What the settings give the buttons to do rests until it is over; the settings
    /// themselves stay.
    ///
    /// It ends as `listen` does, but `LISTENING` after the last press. A mouse has one client that
    /// listens or looks for buttons: `Busy`. `Refused` for one that Ratonera describes, that is not
    /// `Connected` or not on the generic path, and while Ratonera is paused.
    fn find_buttons(&self, mouse: MouseKey) -> Result<()>;

    /// Also ends `find_buttons`. Nothing happens if this client does not listen.
    fn end_listening(&self, mouse: MouseKey) -> Result<()>;

    /// Writes the person's own device file for this mouse, in place of the one it has. Counts for
    /// every mouse of this model. `Refused` with all that is wrong with it, for a button that the
    /// mouse does not have, for a mouse that Ratonera describes, and while the person has not
    /// agreed to use it. After `Failed` the mouse is as it was before.
    fn add_mouse(&self, mouse: MouseKey, description: Description) -> Result<()>;

    /// Takes away the person's own file for this mouse, which is then as it was before `add_mouse`,
    /// with the settings that it has now. The file stays beside the others under a name that ends in
    /// `.old`, or `.old-2` if there is one. `Refused` if there is none. After `Failed` the mouse is as
    /// it was before.
    fn forget_mouse(&self, mouse: MouseKey) -> Result<()>;

    /// The person's own file for this mouse, for others. Writes and sends nothing. `Refused` if there
    /// is none.
    fn share_mouse(&self, mouse: MouseKey) -> Result<SharedMouse>;

    /// For all mice, by its id. Stays until the program in front asks for another profile than the
    /// one before did. `None`: what the program in front asks for, now. Not saved. `Refused` for an
    /// id that is not in the settings.
    fn choose_profile(&self, profile: Option<&ProfileId>) -> Result<()>;

    /// Hands back every mouse, until `resume` or the next login. Starting the service again in
    /// between changes nothing about it. No setting changes, and the speed that the desktop has for
    /// a mouse stays. Fine while it is paused already.
    fn pause(&self) -> Result<()>;

    /// Fine while it is not paused.
    fn resume(&self) -> Result<()>;

    /// Ends every macro that plays, on all mice, and lets go of what it holds. Nothing else changes,
    /// and a button can start it again.
    fn stop_macros(&self) -> Result<()>;

    /// To give one a profile: first those that were in front lately, the latest first, then the
    /// installed games. Each once, and never Ratonera itself.
    fn programs(&self) -> Result<Vec<Program>>;

    /// Returns once it is so. `Refused` where `State::starts_with_system` is `None`, or turns out
    /// to be. Whichever way it goes, the person has decided: `State::is_new` ends. `Failed` also when
    /// it is off now and that could not be noted, because then it does not stay off for sure.
    fn start_with_system(&self, on: bool) -> Result<()>;

    /// Does what a `Trouble` offers. `Fix::Reconnect` is allowed at any time. `Refused` for what
    /// the client has to do itself.
    fn fix(&self, fix: Fix) -> Result<()>;

    /// Puts the mouse back as it was before Ratonera: removes what it has in every profile, hands it
    /// back, and restores the speed that the desktop had for it. To undo it, set the settings from
    /// before again, and the speed. All of it counts for every mouse of this model, the speed too.
    ///
    /// If the settings cannot be saved nothing has changed. After any other failure it is handed back
    /// all the same, and the error says what was not done.
    fn give_back(&self, mouse: MouseKey) -> Result<Revision>;

    /// The same for every mouse, those that are not connected included. The profiles and the macros
    /// stay, and so do the touchpads: they have `TouchpadState::before`.
    fn give_back_all(&self) -> Result<Revision>;

    /// Changes settings that belong to the desktop, so there is no revision: the last one wins.
    /// `NoSuchTouchpad`; `Refused` for what `TouchpadState::check` refuses, and while the desktop
    /// does not answer. Then nothing has changed.
    fn set_touchpad(&self, touchpad: TouchpadKey, wanted: TouchpadSettings) -> Result<()>;

    /// Read the settings of the desktop again, those of the touchpads and the speed of the mice: when
    /// the window opens and when it gets the focus. What the person changes there is noticed without
    /// this too, where the desktop tells it or KDE writes its file. `Changed` follows only if something is
    /// different. Fine without any touchpad too.
    fn look_at_desktop(&self) -> Result<()>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Changed,
    /// Only for clients that watch, and none while somebody listens to the same mouse. The name is
    /// canonical, and down and up alternate.
    Pressed(ButtonEvent),
    /// Only for the client that listens or looks for buttons. The rules of `ButtonEvent` hold, but the
    /// left button is told by `find_buttons` although it clicks.
    Heard(ButtonEvent),
    /// Not after `end_listening`.
    ListeningEnded,
    /// The service is no longer running, and what this client had begun is over. `Changed` follows
    /// when it is back.
    Stopped,
}

/// The texts can be shown to a person.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("Ratonera is not running")]
    NotRunning,
    /// With the version of the service.
    #[error("The window and the service are different versions. The service has {0}.")]
    OtherVersion(String),
    #[error("This mouse is not connected")]
    NoSuchMouse,
    #[error("This touchpad is not connected")]
    NoSuchTouchpad,
    #[error("The settings changed outside this window")]
    Stale,
    #[error("Another window is doing this right now")]
    Busy,
    /// Not possible, for this reason in plain words. Nothing has changed.
    #[error("{0}")]
    Refused(String),
    /// Something is broken.
    #[error("{0}")]
    Failed(String),
}
