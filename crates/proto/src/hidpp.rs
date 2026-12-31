//! Logitech HID++ 2.0: buttons, DPI, polling rate, lights and battery.
//!
//! From the wire up: `Transport` carries reports (`hidraw`, or the simulator), `guard` is the only
//! code that sends and refuses what is not in its list, `link` matches answers and decides when a
//! mouse is lost, `codec` turns bytes into values, `survey` finds out what a mouse can do, `mouse`
//! is the `NativeMouse`, and `lights` keeps its lights. `discovery` finds mice without opening anything and `baseline` keeps what
//! the hand-back needs.
//!
//! Sources of the protocol facts, named again where they are used: Solaar 1.1.20
//! (`logitech_receiver`), libratbag, cvuchener/hidpp, OpenLogi and the kernel's hid-logitech-*
//! drivers, as collected in agents/logitech.md. No code was taken from them.
mod baseline;
mod codec;
pub mod discovery;
mod down;
mod guard;
pub mod hidraw;
mod learned;
mod lights;
mod link;
mod message;
mod mouse;
mod survey;

pub use baseline::restores_owed;
pub use link::paired;
pub use mouse::HidppMouse;

use crate::Result;
use ratonera_model::MOUSE_BUTTONS;
use ratonera_model::clock::Time;
use std::collections::BTreeSet;

/// Carries raw HID++ reports (0x10 short = 7 bytes, 0x11 long = 20 bytes, report ID included).
/// Implemented by the real hidraw device and by the simulator. Knows nothing about their meaning;
/// the list of accepted messages sits above it, and nothing else may call `send`.
pub trait Transport: Send {
    /// `Error::Io` when this report did not get through, although the mouse is still there.
    fn send(&mut self, report: &[u8]) -> Result<()>;
    /// `None` means nothing arrived before `deadline`, which is absolute: unrelated traffic must
    /// not extend a wait. Also when someone used the `Waker`; `woken` says which. The simulator
    /// moves its clock instead of waiting (see `FakeClock`).
    fn recv(&mut self, deadline: Time) -> Result<Option<Vec<u8>>>;

    /// Whether the last `recv` used up a wake-up. The clock alone cannot tell: the wake-up may
    /// come in the same moment as the deadline. A transport that leaves this out must return
    /// before the deadline when it is woken.
    fn woken(&mut self) -> bool {
        false
    }

    /// The buttons of this mouse that programs believe to be down. `None` when that cannot be known
    /// here.
    ///
    /// The mouse itself tells only about changes, and silencing a button that is down may lose its
    /// release (test T8). So with `None` a reassigned button that Linux normally sees stays with
    /// the mouse until any button has been pressed or released: if it is the first one, that
    /// press still does what it does in the mouse.
    fn pressed(&mut self) -> Option<PressedButtons> {
        None
    }

    /// No mouse at the other end that something could happen to.
    fn is_simulated(&self) -> bool {
        false
    }
}

/// Mouse buttons that are down, by their Linux codes. Collecting codes into it drops all others:
/// the node that is asked can be a keyboard too, and what is typed there must not get further than
/// that (agents/input.md).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PressedButtons(BTreeSet<u16>);

impl PressedButtons {
    pub fn contains(&self, code: u16) -> bool {
        self.0.contains(&code)
    }
}

impl FromIterator<u16> for PressedButtons {
    fn from_iter<T: IntoIterator<Item = u16>>(codes: T) -> Self {
        let buttons = codes.into_iter().filter(|c| MOUSE_BUTTONS.contains(c));
        PressedButtons(buttons.collect())
    }
}

/// Names of the features this driver uses.
mod feature {
    pub const ROOT: u16 = 0x0000;
    pub const FEATURE_SET: u16 = 0x0001;
    pub const FIRMWARE: u16 = 0x0003;
    pub const NAME: u16 = 0x0005;
    pub const BATTERY_STATUS: u16 = 0x1000;
    pub const BATTERY_VOLTAGE: u16 = 0x1001;
    pub const BATTERY: u16 = 0x1004;
    pub const WIRELESS: u16 = 0x1D4B;
    pub const DPI: u16 = 0x2201;
    pub const DPI_EXTENDED: u16 = 0x2202;
    pub const RATE: u16 = 0x8060;
    pub const RATE_EXTENDED: u16 = 0x8061;
    pub const LED_ZONES: u16 = 0x8070;
    pub const RGB: u16 = 0x8071;
    pub const PER_LED: u16 = 0x8081;
    pub const ONBOARD: u16 = 0x8100;
    pub const BUTTON_SPY: u16 = 0x8110;
}

/// The device byte of a receiver, and of a mouse on a cable.
pub(crate) const DIRECT: u8 = 0xFF;

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU32, Ordering};

    /// A folder that disappears with the value.
    pub struct TempDir(PathBuf);

    impl TempDir {
        pub fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let name = format!("ratonera-proto-{}-{n}", std::process::id());
            let path = std::env::temp_dir().join(name);
            std::fs::create_dir(&path).unwrap();
            TempDir(path)
        }

        pub fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}
