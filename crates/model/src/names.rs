//! Names that are easily taken for each other, each with a type of its own. In files and on the bus
//! they are plain text.
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::fmt;

/// The id of a profile. Any text can be one: what counts is whether the settings have such a
/// profile, and `Settings::check_mouse` and `Config::validate` see to that.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ProfileId(Cow<'static, str>);

/// The profile that is in use while no program asks for another. It is always there, and a mouse
/// without settings of its own in another profile uses those that it has here.
pub const DESKTOP: ProfileId = ProfileId(Cow::Borrowed("default"));

impl ProfileId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<String> for ProfileId {
    fn from(id: String) -> Self {
        ProfileId(id.into())
    }
}

impl From<&str> for ProfileId {
    fn from(id: &str) -> Self {
        id.to_owned().into()
    }
}

impl fmt::Display for ProfileId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}
