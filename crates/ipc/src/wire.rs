//! Names, limits and errors as they are on the bus.
use crate::{Error, Result};
use serde::{Serialize, de::DeserializeOwned};
use zbus::connection::Builder;
use zbus::message::{Header, Message};
use zbus::names::ErrorName;

pub(crate) const NAME: &str = "io.github.ratonera";
pub(crate) const PATH: &str = "/io/github/ratonera";
pub(crate) const INTERFACE: &str = "io.github.ratonera.Daemon1";
/// Both sides come from one package.
pub(crate) const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Bytes of one text, in either direction. Fifty of the longest macros fit.
pub const MAX_TEXT: usize = 1024 * 1024;
pub const MAX_CLIENTS: usize = 32;

/// Where the service is found.
#[derive(Debug, Clone)]
pub enum Bus {
    /// The one of the person's desktop session. Never in a test.
    Session,
    /// A private one, by its address.
    At(String),
}

impl Bus {
    pub(crate) fn builder(&self) -> zbus::Result<Builder<'static>> {
        match self {
            Bus::Session => Builder::session(),
            Bus::At(address) => Builder::address(address.as_str()),
        }
    }
}

pub(crate) fn encode(value: &impl Serialize) -> Result<String> {
    let text = serde_json::to_string(value).map_err(|e| Error::Failed(e.to_string()))?;
    within_limit(&text)?;
    Ok(text)
}

pub(crate) fn decode<T: DeserializeOwned>(text: &str) -> Result<T> {
    within_limit(text)?;
    serde_json::from_str(text).map_err(|e| Error::Refused(format!("It cannot be read: {e}")))
}

fn within_limit(text: &str) -> Result<()> {
    if text.len() > MAX_TEXT {
        return Err(Error::Refused("This is too large.".into()));
    }
    Ok(())
}

const ERRORS: &str = "io.github.ratonera.Error.";

impl Error {
    fn name(&self) -> &'static str {
        match self {
            Error::NotRunning => "NotRunning",
            Error::OtherVersion(_) => "OtherVersion",
            Error::NoSuchMouse => "NoSuchMouse",
            Error::NoSuchTouchpad => "NoSuchTouchpad",
            Error::Stale => "Stale",
            Error::Busy => "Busy",
            Error::Refused(_) => "Refused",
            Error::Failed(_) => "Failed",
        }
    }

    fn from_name(name: &str, text: String) -> Self {
        match name.strip_prefix(ERRORS) {
            Some("NotRunning") => Error::NotRunning,
            Some("NoSuchMouse") => Error::NoSuchMouse,
            Some("NoSuchTouchpad") => Error::NoSuchTouchpad,
            Some("Stale") => Error::Stale,
            Some("Busy") => Error::Busy,
            Some("Refused") => Error::Refused(text),
            // `OtherVersion` is only ever found out by the client.
            _ => Error::Failed(text),
        }
    }
}

impl From<zbus::Error> for Error {
    fn from(e: zbus::Error) -> Self {
        // Nobody has the name, or whoever had it left before answering.
        const GONE: [&str; 3] = [
            "org.freedesktop.DBus.Error.ServiceUnknown",
            "org.freedesktop.DBus.Error.NameHasNoOwner",
            "org.freedesktop.DBus.Error.NoReply",
        ];
        match e {
            zbus::Error::MethodError(name, _, _) if GONE.contains(&name.as_str()) => {
                Error::NotRunning
            }
            zbus::Error::MethodError(name, text, _) => {
                Error::from_name(&name, text.unwrap_or_default())
            }
            e => Error::Failed(format!("The service cannot be reached: {e}")),
        }
    }
}

/// An `Error` as the answer to a call.
#[derive(Debug)]
pub(crate) struct Failure {
    name: String,
    text: String,
}

impl From<Error> for Failure {
    fn from(e: Error) -> Self {
        Failure {
            name: format!("{ERRORS}{}", e.name()),
            text: e.to_string(),
        }
    }
}

impl zbus::DBusError for Failure {
    fn create_reply(&self, call: &Header<'_>) -> zbus::Result<Message> {
        Message::error(call, self.name())?.build(&(&self.text,))
    }

    fn name(&self) -> ErrorName<'_> {
        ErrorName::from_str_unchecked(&self.name)
    }

    fn description(&self) -> Option<&str> {
        Some(&self.text)
    }
}
