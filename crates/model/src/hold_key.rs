//! The keys of the keyboard that can be held for the second actions (`Profile::hold_key`).
//!
//! Nobody here reads the keyboard: the desktop is asked to tell about this one key and takes it away
//! from every program meanwhile. So only keys are allowed that nobody needs for typing, and whose
//! name for the desktop is the same with every layout. Modifiers are out for two more reasons: held,
//! they would mix with the keys that a second action sends, and KDE tells about one of them only when
//! it is let go. Sources: `agents/desktops.md`.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HoldKey {
    /// As Linux counts them (`input-event-codes.h`).
    pub code: u16,
    /// For the person.
    pub name: &'static str,
    /// The keysym, as the desktops want it (the shortcuts specification of freedesktop).
    pub keysym: &'static str,
}

const fn key(code: u16, name: &'static str, keysym: &'static str) -> HoldKey {
    HoldKey { code, name, keysym }
}

pub const HOLD_KEYS: [HoldKey; 20] = [
    key(59, "F1", "F1"),
    key(60, "F2", "F2"),
    key(61, "F3", "F3"),
    key(62, "F4", "F4"),
    key(63, "F5", "F5"),
    key(64, "F6", "F6"),
    key(65, "F7", "F7"),
    key(66, "F8", "F8"),
    key(67, "F9", "F9"),
    key(68, "F10", "F10"),
    key(87, "F11", "F11"),
    key(88, "F12", "F12"),
    key(70, "Scroll Lock", "Scroll_Lock"),
    key(102, "Home", "Home"),
    key(104, "Page Up", "Page_Up"),
    key(107, "End", "End"),
    key(109, "Page Down", "Page_Down"),
    key(110, "Insert", "Insert"),
    key(119, "Pause", "Pause"),
    key(127, "Menu", "Menu"),
];

impl HoldKey {
    /// `None`: this key cannot be held for the second actions.
    pub fn of(code: u16) -> Option<&'static HoldKey> {
        HOLD_KEYS.iter().find(|key| key.code == code)
    }
}
