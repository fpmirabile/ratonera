//! Types shared by every other crate. Nothing here belongs to one brand.
#![warn(clippy::unwrap_used)]
mod all_settings;
pub mod clock;
mod config;
mod describe;
pub mod device;
mod hold_key;
pub mod ipc;
mod lights;
mod mistakes;
mod mouse;
mod names;
mod settings;
pub mod wake;

/// Whether this program may open real devices. Only the one that is installed is built with the
/// feature. Every function that opens a device looks here first, so a test cannot reach a mouse
/// whatever it calls, and every crate that has such a function refuses to compile its tests with it.
pub const REAL_MICE: bool = cfg!(feature = "real-mice");

#[cfg(test)]
const _: () = assert!(!REAL_MICE, "tests never get access to real mice");

pub use all_settings::AllSettings;
pub use config::*;
pub use describe::*;
pub use device::DeviceSpec;
pub use hold_key::*;
pub use lights::*;
pub use mistakes::printable;
pub use mouse::*;
pub use names::*;
pub use settings::*;

/// Everything wrong with a device file or a configuration, in plain words, one entry each.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{}", .0.join("\n"))]
pub struct Problems(pub Vec<String>);

impl Problems {
    /// Of one device file: nobody corrects more at once.
    pub const MOST: usize = 50;

    /// If there are more than `MOST`, the last one only says that.
    fn cut(mut self) -> Self {
        if self.0.len() > Self::MOST {
            self.0.truncate(Self::MOST);
            self.0.push("and more, after these are corrected".into());
        }
        self
    }

    pub fn none_or(found: Vec<String>) -> Result<(), Problems> {
        if found.is_empty() {
            Ok(())
        } else {
            Err(Problems(found))
        }
    }
}
