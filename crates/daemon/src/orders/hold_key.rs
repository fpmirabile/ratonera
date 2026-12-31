//! The keys of the keyboard that open the second actions: what a desktop is asked, and what it says.
//! `crate::keys_to_hold` decides, `crate::desktop::hold_key` talks to the desktop.
use ratonera_ipc::KeyToHold;
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    /// Whether this desktop can do it. It is not asked to do anything.
    Look,
    /// Tell when these are held, in the place of those before. Empty: none, and no connection.
    /// Another number for one of them asks the person once more.
    Keys(BTreeMap<u16, u32>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Said {
    /// To `Ask::Look`.
    IsHere(bool),
    /// None of the keys is down now.
    Is(KeyToHold),
    /// This key went down, or up.
    Key(u16, bool),
}
