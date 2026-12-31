//! What the service says to whoever looks for a mistake.
use std::io::{self, Write};

/// For the journal of the system. Never a key, a macro, the name of a program or a serial number.
/// If nobody takes it, as on a full disk, it is lost: the mice are more important.
pub(crate) fn log(what: &str) {
    let _ = writeln!(io::stderr(), "{what}");
}
