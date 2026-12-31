//! What the tests of the service, the terminal and the window have in place of a real computer: the
//! programs of a desktop on a bus of their own, an X server, and a mouse behind a socket.
//!
//! Only for tests: the others name this crate in their dev-dependencies, and nowhere else. It does not
//! know the service: the tests inside of `ratonera-daemon` would have two of it, the one under test and
//! the one that this crate was built with.
pub mod desktop;
pub mod gnome;
pub mod gnome_shell;
mod mouse;
mod private_bus;
pub mod x11;

pub use mouse::Mouse;
pub use private_bus::PrivateBus;

/// The programs that are installed have real mice, so none of them can be built with this in it.
const _: () = assert!(!ratonera_model::REAL_MICE);
