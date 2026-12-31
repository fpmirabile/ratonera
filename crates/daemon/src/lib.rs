//! Runs the mice, and is the program `ratonerad`. Each connected mouse has a `MouseLoop` in a thread
//! of its own, which takes the native path when the mouse offers it and the generic path otherwise;
//! `Service` keeps them. An `Access` describes how to reach a mouse: `linux` for the real ones,
//! `simulated` for the others.
//!
//! Around them:
//! - `core` decides which settings and which profile each mouse has. It waits for nothing but
//!   the disk, so all of it runs in a test at once; `touchpads`, `keys_to_hold`, `last_steps` and
//!   `speeds_before` are its parts for those. `store` has the files, and `host` shows it to the
//!   clients.
//! - `orders` has the words between `core` and those who do the work, below.
//! - `shell` does what waits: it looks for mice, carries out what the core orders and passes on what
//!   happens. While nothing does, no thread of the service wakes up.
//! - `desktop` has a task for each thing that a desktop can tell or do.
//!
//! No mouse is opened before the name on the bus is ours, and the name is given back after the last
//! mouse. So there are never two services with one mouse.
#![warn(clippy::unwrap_used)]
pub mod battery;
pub mod core;
pub mod desktop;
mod generic;
pub mod host;
mod keys_to_hold;
mod last_steps;
pub mod linux;
mod log;
pub mod made_up;
mod mouse_loop;
mod native;
pub mod orders;
pub mod own_files;
mod own_steps;
pub mod program;
pub mod release;
mod service;
pub mod shell;
pub mod simulated;
mod speeds_before;
pub mod store;
mod touchpads;

pub use mouse_loop::MouseLoop;
pub use service::Service;

use ratonera_engine::{Effect, Engine, Event};
use ratonera_input::{EventSource, Movement, PointerSettings, VirtualOutput};
use ratonera_model::clock::Time;
use ratonera_model::ipc::{Battery, Unavailable};
use ratonera_model::{
    ButtonEvent, Config, DpiSettings, LastSteps, Lighting, Mouse, Path, Problems, ProfileId,
};
use ratonera_proto::NativeMouse;

#[cfg(test)]
const _: () = assert!(!ratonera_model::REAL_MICE);

/// The ways to reach one connected mouse. Nothing is opened before it is asked for, and a mouse
/// may be opened again after it was closed.
///
/// If a real one waits, it must end when the `Wakeup` of its loop says so (`Service::start`).
pub trait Access: Send {
    /// Opens the mouse with the driver of its family and only reads. `None` when no family fits.
    /// Waits until `deadline` for a mouse that is asleep, and then fails with `Offline`. When the
    /// `Waker` ends this wait, it fails with `Woken`.
    fn native(&mut self, deadline: Time) -> Option<ratonera_proto::Result<Box<dyn NativeMouse>>>;

    /// The mouse as the generic path sees it, without opening it. `None` when that path must
    /// leave it alone (`ratonera_input::find`: `NotForUs`, or `Found::needs_consent`).
    fn generic(&mut self) -> Option<Mouse>;

    /// The input node, for the generic path. With `Error::Io` the loop ends as `End::Failed`.
    fn source(&mut self) -> ratonera_input::Result<Box<dyn EventSource>>;

    /// New virtual devices, which the desktop has noticed when this returns. They offer all that
    /// `Mouse::can_send` promises and, on the generic path, all that the node of `source` can send.
    fn output(&mut self, mouse: &Mouse) -> ratonera_input::Result<Box<dyn VirtualOutput>>;

    fn pointer_settings(&mut self) -> Box<dyn PointerSettings>;

    /// The input node, for the native path: to hold the movement of the mouse while it scrolls, or to
    /// see the buttons of one that works by itself. Opens the node, and grabs nothing yet. `None`: not
    /// possible here, so `Action::MoveToScroll` is only the click and nobody sees those buttons.
    fn movement(&mut self) -> Option<Box<dyn Movement>> {
        None
    }
}

/// Gets the names of the input nodes of a real mouse and of our virtual one in its place, like
/// `event5`, whenever they have to feel the same. `None` just before the virtual one disappears:
/// Linux gives its name to the next device.
pub type Twins = std::sync::Arc<dyn Fn(&str, Option<&str>) + Send + Sync>;

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// `None`: only look, and hand the mouse back if we had it. Sending a configuration again is
    /// how to go on after `Notice::Stopped` or `Notice::Problem`, and puts the saved DPI of the
    /// profile in use back after a button of the mouse chose another step.
    Config(Option<Config>),
    /// Because the user or the focused program says so.
    Profile(ProfileId),
    /// See `ratonera_engine::Event::StopMacros`.
    StopMacros,
    /// Tell which buttons go down and up instead of doing their work, or no longer.
    /// See `ratonera_engine::Event::Listen`.
    Listen(bool),
    /// Tell which buttons go down and up while they do their work, or no longer.
    /// See `ratonera_engine::Event::Watch`.
    ///
    /// Also for a mouse that is only looked at: its input node is read then without grabbing it.
    Watch(bool),
    /// The same, and the left one is told too. Only without a configuration and on the generic path:
    /// then the mouse works by itself. `Watch` ends it.
    FindLeft,
    /// See `ratonera_engine::Event::HoldKey`.
    HoldKey(u16, bool),
    /// See `ratonera_engine::Event::ForgetSteps`.
    ForgetSteps(Vec<ProfileId>),
    /// See `ratonera_engine::Event::Lock`.
    Lock(bool),
    /// Hand the mouse back and close it, or open it anew and go on. While the computer sleeps or
    /// another person uses it.
    Rest(bool),
    /// Hand the mouse back and end.
    Stop,
}

/// What the rest of the program should know or do.
#[derive(Debug, Clone, PartialEq)]
pub enum Notice {
    /// The mouse was taken over this way. Not said for a mouse on the generic path while no button
    /// is reassigned, because it is left alone.
    InUse(Path),
    /// Asleep, switched off or out of range.
    Offline,
    /// After `Offline`, or after a `Problem` with reaching the mouse.
    Online,
    /// Start this program for the user.
    Launch { program: String, args: Vec<String> },
    /// Something does not work, in plain words. The rest does. Goes into the log, so nothing from
    /// the configuration may be in it.
    Problem(String),
    /// The configuration that it got last does not fit this mouse. The one before stays in force, if
    /// there was one.
    DoesNotFit(Problems),
    /// While listening.
    Heard(ButtonEvent),
    /// While watched.
    Pressed(ButtonEvent),
    /// Who the mouse is and what it can do. For each time it is opened.
    Reached(Box<Mouse>),
    /// Something in it has changed.
    Now(Status),
    /// All that this mouse does not offer here: replaces what was said before, and is empty when
    /// that is over.
    Unavailable(Vec<Unavailable>),
    /// Another program changed the mouse, and we put it back. Next time we stop.
    OtherProgram,
    /// The mouse works by itself again, for this reason, until the next `Command::Config`. `InUse`
    /// follows without one if only answers were lost, and somebody moves the mouse or it comes back.
    Stopped(String),
    /// The last one.
    Ended(End),
}

/// How a mouse is right now, for whoever shows it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Status {
    /// Its buttons are held back this way right now.
    pub in_use: Option<Path>,
    /// `NativeMouse::own_dpi`
    pub own_dpi: Option<DpiSettings>,
    /// In force, where it can be changed.
    pub dpi: Option<u16>,
    /// That is the one of "Precision mode", while its button is held. Nobody knows it of a mouse that
    /// works by itself.
    pub is_precise: bool,
    /// In force, where it can be changed.
    pub report_rate_hz: Option<u16>,
    /// What buttons chose last in each profile, also while the mouse is away or works by itself.
    pub steps: LastSteps,
    /// `None`: the mouse's own.
    pub lighting: Option<Lighting>,
    pub battery: Option<Battery>,
    /// A macro plays that repeats.
    pub plays_macro: bool,
    /// A button of the mouse has chosen this profile, and nobody else has chosen one since.
    pub chosen: Option<ProfileId>,
    /// As `Command::Rest` asked.
    pub rests: bool,
}

/// Why a loop ended. Nothing is held any more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum End {
    /// As asked.
    Stopped,
    /// Unplugged. If the mouse is owed a hand-back, the loop of its next connection does it.
    Gone,
    /// It may work in a new loop, for example when the permission for its node has arrived.
    Failed(String),
}

/// `profile` is the one chosen from outside before there was an engine.
fn engine(
    mouse: &Mouse,
    config: Config,
    profile: Option<&ProfileId>,
    locked: bool,
    watched: bool,
) -> Result<Engine, Problems> {
    let mut engine = Engine::new(mouse, config)?;
    engine.handle(Event::Lock(locked), Time::ZERO);
    engine.handle(Event::Watch(watched), Time::ZERO);
    if let Some(id) = profile {
        // It is not in use yet: whoever starts it asks for its state, so the effects are no news.
        engine.handle(Event::SelectProfile(id.clone()), Time::ZERO);
    }
    Ok(engine)
}

/// Handing the mouse back has failed for this reason, so its buttons may be silent.
fn still_owed(e: &ratonera_proto::Error) -> Notice {
    Notice::Problem(format!(
        "{e}; if a button does not respond, switch the mouse off and on"
    ))
}

/// For the effects that both paths leave to the rest of the program.
fn notice(effect: Effect) -> Option<Notice> {
    match effect {
        Effect::Launch { program, args } => Some(Notice::Launch { program, args }),
        Effect::Heard(event) => Some(Notice::Heard(event)),
        Effect::Pressed(event) => Some(Notice::Pressed(event)),
        // `Status::chosen` says it, if a button did it.
        Effect::ProfileChanged(_) => None,
        Effect::Key { .. } | Effect::Scroll { .. } | Effect::FineScroll { .. } => None,
    }
}
