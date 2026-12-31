//! The generic path, for any mouse: read its Linux input events, hold them back, and send them on
//! through virtual devices, changed where the user asked for it.
//!
//! `find` says which mice there are, `linux` opens them, and one `GenericMouse` for each does the
//! rest. The native path uses only `perform`, a `VirtualOutput`, and `Scrolling` with a `Movement`.
#![warn(clippy::unwrap_used)]
pub mod fake;
pub mod find;
mod frames;
mod generic;
pub mod linux;
mod node;

pub use generic::GenericMouse;
pub use node::{Presses, Scrolling};

#[cfg(test)]
const _: () = assert!(!ratonera_model::REAL_MICE);

use ratonera_engine::Effect;
use ratonera_model::Problems;
use ratonera_model::clock::Time;
use ratonera_model::{
    BTN_LEFT, ButtonId, Buttons, Capabilities, DeviceSpec, MOUSE_BUTTONS, Mouse, MouseId, Path,
    TYPING, is_on_keyboard,
};
use std::collections::BTreeSet;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("i/o: {0}")]
    Io(#[from] std::io::Error),
    /// Final: this source or output will not work again.
    #[error("the device is gone")]
    Gone,
    #[error("a button is being held; try again when it is released")]
    ButtonHeld,
    #[error("refused: {0}")]
    Refused(String),
    #[error(transparent)]
    Config(#[from] Problems),
}
pub type Result<T> = std::result::Result<T, Error>;

/// How the name of our virtual mouse begins, for whoever has to tell it from others.
pub const VIRTUAL_MOUSE: &str = "Ratonera virtual mouse";

/// Event types and axes. Source: `linux/input-event-codes.h`.
pub const EV_KEY: u16 = 0x01;
pub const EV_REL: u16 = 0x02;
pub const EV_MSC: u16 = 0x04;
/// Which physical button the key event right after it belongs to.
pub const MSC_SCAN: u16 = 0x04;
pub const REL_X: u16 = 0x00;
pub const REL_Y: u16 = 0x01;
pub const REL_HWHEEL: u16 = 0x06;
pub const REL_WHEEL: u16 = 0x08;
pub const REL_WHEEL_HI_RES: u16 = 0x0b;
pub const REL_HWHEEL_HI_RES: u16 = 0x0c;

/// One Linux input event without its time stamp.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputEvent {
    pub kind: u16,
    pub code: u16,
    pub value: i32,
}

impl InputEvent {
    /// Adds it to `x` and `y` if it moves the pointer.
    pub(crate) fn moves(&self, x: &mut i32, y: &mut i32) -> bool {
        let sum = match (self.kind, self.code) {
            (EV_REL, REL_X) => x,
            (EV_REL, REL_Y) => y,
            _ => return false,
        };
        *sum = sum.saturating_add(self.value);
        true
    }

    pub fn key(code: u16, down: bool) -> Self {
        InputEvent {
            kind: EV_KEY,
            code,
            value: down.into(),
        }
    }

    pub fn rel(axis: u16, value: i32) -> Self {
        InputEvent {
            kind: EV_REL,
            code: axis,
            value,
        }
    }
}

/// A button or key goes down in it.
pub(crate) fn has_press(frame: &[InputEvent]) -> bool {
    frame.iter().any(|e| e.kind == EV_KEY && e.value == 1)
}

/// Events that happened together. The `SYN_REPORT` that ends them is implied, never included.
pub type Frame = Vec<InputEvent>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceInfo {
    pub id: MouseId,
    pub name: String,
    /// `EV_KEY` codes and `EV_REL` axes it says it can send. The virtual mouse must offer them too.
    pub keys: BTreeSet<u16>,
    pub axes: BTreeSet<u16>,
}

/// Of all that a node can send, what counts as a key of a keyboard: everything but the mouse
/// buttons if one can type with it, and nothing otherwise. A mouse that only has, say, volume keys
/// has them as buttons.
pub(crate) fn keyboard_keys(all: &BTreeSet<u16>) -> BTreeSet<u16> {
    if !all.iter().any(|code| TYPING.contains(code)) {
        return BTreeSet::new();
    }
    let keys = all.iter().filter(|code| !MOUSE_BUTTONS.contains(code));
    keys.copied().collect()
}

impl SourceInfo {
    /// The keys of a node that is a mouse and a keyboard in one, like our G502; empty for any other.
    /// They are only passed on: no button of the mouse, and nothing that can be reassigned.
    pub fn keyboard_keys(&self) -> BTreeSet<u16> {
        keyboard_keys(&self.keys)
    }

    /// What the generic path can do with this mouse. The device file is optional and only adds
    /// names.
    pub fn mouse(&self, spec: Option<DeviceSpec>) -> Mouse {
        let mut mouse = Mouse {
            id: self.id,
            name: spec.as_ref().map_or(&self.name, |s| &s.name).clone(),
            spec,
            capabilities: Capabilities::default(),
        };
        let keyboard = self.keyboard_keys();
        let buttons = self.keys.difference(&keyboard).filter(|c| **c != BTN_LEFT);
        let remappable = buttons.map(|code| mouse.canonical(&ButtonId::Linux(*code)));
        mouse.capabilities.buttons = Some(Buttons {
            path: Path::Generic,
            remappable: remappable.collect(),
        });
        mouse
    }
}

/// One input node of a real mouse.
///
/// Rules for whoever finds and opens them:
/// - Only mice on a `Bus` we know. Never a keyboard, a virtual device, ours or anyone else's.
///   A node that is both mouse and keyboard needs a device file for this mouse, or the consent of
///   the person (agents/input.md). `find` decides this without opening anything.
///
/// Rules for whoever uses one (`GenericMouse` does):
/// - Grab only while the active profile takes over a button this node can send; otherwise the
///   mouse stays untouched.
/// - While grabbed, the desktop gets nothing from the mouse but what we send it. Every event that
///   is not a press or release of a handled button goes on unchanged, in the same frame and in
///   the same order. Two exceptions: the `MSC_SCAN` that announces a handled button goes away
///   with it, and a button that the engine holds down at the same moment is not sent twice.
/// - The keys of a node that is a keyboard too go through the virtual keyboard, and what else is
///   in their frame through the virtual mouse. They are never logged and never compared with
///   anything. Which of them are down is known only until they go up, so that none stays pressed.
/// - While not grabbed, the desktop already got every frame: send none of them on.
/// - Whether a button is handled is decided when it goes down and stays so until it goes up.
pub trait EventSource: Send {
    fn info(&self) -> &SourceInfo;

    /// The next frame, or `None` when nothing arrived before `deadline` or someone used the
    /// `Waker` that the mouse was opened with. A deadline in the past
    /// takes what is already waiting, and leaves the use of a `Waker` for the next real wait. When
    /// the kernel dropped events, the implementation compares states and returns the difference
    /// as a frame, so a release is never missed.
    fn next_frame(&mut self, deadline: Time) -> Result<Option<Frame>>;

    /// Holds the events back from everyone else. Fails with `ButtonHeld`, changing nothing, while
    /// any button is down: the desktop would never see its release. The implementation asks the
    /// kernel again after grabbing, because a press can slip in between. Frames from before the
    /// grab are discarded, since the desktop has seen them. Does nothing when already grabbed.
    fn grab(&mut self) -> Result<()>;

    /// Undoes `grab`; the kernel does the same when we die. Allowed at any time so that stopping
    /// always works, but in normal use wait until no button is held and read
    /// out what is waiting, because unread frames are discarded: nobody would know who should
    /// have sent them on. Does nothing when not grabbed.
    fn ungrab(&mut self) -> Result<()>;
}

/// The movement of a mouse whose buttons come over the native path, where the desktop gets it
/// directly. It is held only while `Engine::holds_movement` says so, to scroll with it.
///
/// It is the grab of the input node behind it, so everything that this node sends is held: the
/// buttons that the mouse was not told to keep quiet, the wheel, and the left click.
///
/// Also the way to see the buttons of such a mouse while it works by itself: `look`.
///
/// `linux::EvdevSource::for_native_path` is the real one. Rules for whoever writes one:
/// - The node is found and refused as for the generic path.
/// - Frames that arrive while it is held or looked at end the wait of the loop of this mouse, which is
///   for the native driver. So `NativeMouse::next_event` returns, and the loop asks for `frames`.
/// - Nothing is read, and nobody wakes up, before that.
/// - **Dropping it lets go**, and so does the kernel when the process dies, however that happens.
///
/// Rules for whoever uses one to hold the movement. `Scrolling` keeps the first three:
/// - `hold` when `holds_movement` becomes true, once for each press. After an error, `ButtonHeld`
///   included, go on without: then the button is a click.
/// - Of each frame, send `REL_X` and `REL_Y` to the engine as one `Event::Moved`, and **pass on all
///   the rest at once** through the `VirtualOutput`, the left click first of all. After the press of a
///   mouse button send `Event::EndScrolling`: the driver may not hear any button while the node is
///   grabbed (libratbag issue 1831), and then nothing else would end it.
/// - `let_go` when `holds_movement` becomes false. If a button that was passed on is still down then,
///   the desktop would never see its release: pass on the movement too until it is up, and let go
///   then. That is the only reason to hold it for longer.
/// - Let go also before the engine is replaced or dropped, when the mouse is `Offline`, `Stopped` or
///   handed back, when the output fails, and on every error of this trait.
pub trait Movement: Send {
    /// `SourceInfo::keyboard_keys` of the node.
    fn keyboard_keys(&self) -> BTreeSet<u16>;

    /// Fails with `ButtonHeld`, changing nothing, while Linux sees a button of the mouse down.
    fn hold(&mut self) -> Result<()>;

    /// What has arrived since the last time, the oldest first. Never waits. Empty while neither held
    /// nor looked at.
    fn frames(&mut self) -> Result<Vec<Frame>>;

    /// Allowed at any time. What has arrived and was not asked for is lost, so ask before.
    fn let_go(&mut self) -> Result<()>;

    /// Instead of `hold`, for a mouse that works by itself: `frames` gives what the desktop gets too,
    /// from now on and until it is dropped. Send none of them on.
    fn look(&mut self) -> Result<()>;
}

/// All that has arrived, for `Movement::frames`.
fn waiting(source: &mut dyn EventSource) -> Result<Vec<Frame>> {
    std::iter::from_fn(|| source.next_frame(Time::ZERO).transpose()).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputDevice {
    Mouse,
    Keyboard,
}

/// The virtual devices we send through. Used by both paths.
///
/// - There is one virtual mouse and one virtual keyboard for each real mouse, because the pointer
///   speed of the desktop is set per device. They must exist before the grab.
/// - They say openly that they are virtual and never carry a maker's vendor id.
/// - Who sends a wheel step sends both the plain and the `_HI_RES` axis, 120 for each step.
///   Frames passed on from a real mouse already have what they need.
/// - They offer everything that the real node can send. The kernel drops the rest without a word.
/// - Dropping the output removes the devices, and the kernel releases what they held.
pub trait VirtualOutput: Send {
    /// Sends one frame as a unit and returns without waiting for anybody to read it.
    fn emit(&mut self, device: OutputDevice, frame: &[InputEvent]) -> Result<()>;
}

/// The pointer settings of the desktop (speed, acceleration, left-handed use), which it keeps for
/// each device. Implemented where the desktop is known: on KWin over D-Bus (test G1).
pub trait PointerSettings: Send {
    /// Gives the virtual mouse the settings of the real one, before anything is sent through: on the
    /// generic path right after each grab, on the native path once for each virtual mouse. If it fails the mouse still works, so the implementation reports
    /// that by itself.
    fn copy_to_virtual(&mut self);
}

/// The virtual device for a key code that we send ourselves. The keyboard always has the same
/// ones; the mouse has the common buttons and those of the real one, which can be any code.
pub(crate) fn device_for(code: u16) -> OutputDevice {
    if is_on_keyboard(code) {
        OutputDevice::Keyboard
    } else {
        OutputDevice::Mouse
    }
}

/// Sends the effects that are input, in order, and returns the others.
pub fn perform(effects: Vec<Effect>, output: &mut dyn VirtualOutput) -> Result<Vec<Effect>> {
    let mut others = vec![];
    for effect in effects {
        match effect {
            Effect::Key { code, down } => {
                output.emit(device_for(code), &[InputEvent::key(code, down)])?;
            }
            Effect::Scroll { x, y } => {
                let mut frame = vec![];
                for (steps, axis, fine) in [
                    (y, REL_WHEEL, REL_WHEEL_HI_RES),
                    (x, REL_HWHEEL, REL_HWHEEL_HI_RES),
                ] {
                    if steps != 0 {
                        frame.push(InputEvent::rel(axis, steps));
                        frame.push(InputEvent::rel(fine, steps * 120));
                    }
                }
                output.emit(OutputDevice::Mouse, &frame)?;
            }
            Effect::FineScroll {
                x,
                y,
                steps_x,
                steps_y,
            } => {
                let all = [
                    (REL_WHEEL, steps_y),
                    (REL_WHEEL_HI_RES, y),
                    (REL_HWHEEL, steps_x),
                    (REL_HWHEEL_HI_RES, x),
                ];
                let moved = all.into_iter().filter(|(_, value)| *value != 0);
                let frame: Frame = moved.map(|(a, value)| InputEvent::rel(a, value)).collect();
                if !frame.is_empty() {
                    output.emit(OutputDevice::Mouse, &frame)?;
                }
            }
            other => others.push(other),
        }
    }
    Ok(others)
}
