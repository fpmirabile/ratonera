//! The window of the desktop in which a person chooses a file. Programs ask for it over D-Bus, with
//! no library for it: the portal of the desktop, which GNOME, KDE and the others bring along for
//! programs from Flatpak, and which also serves those outside.
//!
//! Source: `data/org.freedesktop.portal.FileChooser.xml` and `org.freedesktop.portal.Request.xml` of
//! xdg-desktop-portal.
use crate::server::{next, wire_runtime};
use crate::{Bus, Error, Result};
use std::collections::HashMap;
use std::ffi::OsString;
use std::future::poll_fn;
use std::hash::{BuildHasher, Hasher, RandomState};
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;
use std::task::Poll;
use std::time::{Duration, Instant};
use tokio::time::timeout;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};
use zbus::{Connection, MatchRule, MessageStream};

const NAME: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const INTERFACE: &str = "org.freedesktop.portal.FileChooser";
const REQUEST: &str = "org.freedesktop.portal.Request";
/// To open it. The bus may have to start the portal first.
const OPENS: Duration = Duration::from_secs(10);

/// What shows the dialog for the portal: one of these for each desktop.
const SHOWS: &str = "org.freedesktop.impl.portal.desktop";
/// Nobody closes a dialog faster than this, from the question on.
const HURRY: Duration = Duration::from_millis(500);

/// Waits for as long as the person takes. `None`: they have changed their mind. `new`: how a file to
/// be written is called, unless they call it something else; the dialog asks before one is
/// replaced. Without it they choose one that is there.
///
/// Fails if this desktop has no such window, and then a path can still be typed.
pub fn choose_file(bus: Bus, title: &str, new: Option<&str>) -> Result<Option<PathBuf>> {
    wire_runtime()?.block_on(async {
        let connection = bus.builder()?.build().await?;
        let answer = ask(&connection, title, new).await;
        let _ = connection.close().await;
        answer
    })
}

async fn ask(connection: &Connection, title: &str, new: Option<&str>) -> Result<Option<PathBuf>> {
    let broken = |why: &str| Error::Failed(format!("No window to choose a file: {why}."));
    // Other programs can answer in the place of the portal if they know it.
    let token = format!("ratonera{:x}", RandomState::new().build_hasher().finish());
    let name = connection.unique_name().map(|name| name.as_str());
    let name = name.unwrap_or_default().trim_start_matches(':');
    let request = format!("{PATH}/request/{}/{token}", name.replace('.', "_"));
    // Before the question: the answer may be faster than what the question returns.
    let answers = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(NAME)?
        .interface(REQUEST)?
        .member("Response")?
        .path(request.as_str())?
        .build();
    let mut answers = MessageStream::for_match_rule(answers, connection, Some(1)).await?;
    let owners = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender("org.freedesktop.DBus")?
        .interface("org.freedesktop.DBus")?
        .member("NameOwnerChanged")?
        .arg(0, NAME)?
        .build();
    let mut owners = MessageStream::for_match_rule(owners, connection, Some(4)).await?;
    let dialogs = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender("org.freedesktop.DBus")?
        .interface("org.freedesktop.DBus")?
        .member("NameOwnerChanged")?
        .arg0ns(SHOWS)?
        .build();
    let mut dialogs = MessageStream::for_match_rule(dialogs, connection, Some(64)).await?;

    // 0: the pattern of a name, and not a type.
    let shows = |name: &str, pattern: &str| (name.to_owned(), vec![(0u32, pattern.to_owned())]);
    let mut options = HashMap::from([("handle_token", Value::from(token))]);
    let method = match new {
        Some(name) => {
            options.insert("current_name", Value::from(name));
            "SaveFile"
        }
        None => {
            let filters = vec![shows("Settings", "*.toml"), shows("All files", "*")];
            options.insert("filters", Value::from(filters));
            "OpenFile"
        }
    };
    // The first one names the window that the dialog belongs to, which Slint does not tell.
    let body = ("", title, options);
    let since = Instant::now();
    let asked = connection.call_method(Some(NAME), PATH, Some(INTERFACE), method, &body);
    let opened = timeout(OPENS, asked).await;
    let opened = opened.map_err(|_| broken("the desktop does not answer"))??;
    let handle: OwnedObjectPath = opened.body().deserialize()?;
    if handle.as_str() != request {
        // Before version 0.9, of 2017.
        return Err(broken("the portal of the desktop is too old"));
    }

    let mut answer = std::pin::pin!(next(&mut answers));
    // The portal is gone, and the dialog with it.
    let mut owner = std::pin::pin!(is_gone(&mut owners));
    let answer = poll_fn(|cx| match answer.as_mut().poll(cx) {
        Poll::Pending => owner.as_mut().poll(cx).map(|()| None),
        answer @ Poll::Ready(_) => answer,
    });
    let answer = answer.await.ok_or_else(|| broken("it has closed"))?;
    let (code, mut results): (u32, HashMap<String, OwnedValue>) = answer.body().deserialize()?;
    match code {
        0 => {
            let files = results.remove("uris").map(Vec::<String>::try_from);
            let files = files.and_then(|files| files.ok()).unwrap_or_default();
            let file = files.first().and_then(|file| path(file));
            file.map(Some).ok_or_else(|| broken("it gave no file"))
        }
        1 => Ok(None),
        _ => {
            // The bus tells of a crash before the portal can answer for it.
            let gone = is_gone(&mut dialogs);
            let crashed = timeout(Duration::ZERO, gone).await.is_ok();
            match is_closed(since.elapsed(), crashed) {
                true => Ok(None),
                false => Err(broken("it ended by itself")),
            }
        }
    }
}

/// Waits until one of these names has no owner any more.
async fn is_gone(owners: &mut MessageStream) {
    while let Some(owner) = next(owners).await {
        let now = owner.body().deserialize::<(String, String, String)>();
        if now.is_ok_and(|(_, _, new)| new.is_empty()) {
            break;
        }
    }
}

/// Whether an answer that is neither a file nor "Cancel" comes from a person. The portal of GTK gives
/// the same one, 2 without a file, if they press Esc or close the window, if its program crashes and
/// if that cannot start. Seen with xdg-desktop-portal 1.22.2 and -gtk 1.15.3, where one that could not
/// start took 30 ms at most.
fn is_closed(after: Duration, crashed: bool) -> bool {
    after >= HURRY && !crashed
}

/// `file:///home/me/my%20file` as Linux calls it.
fn path(uri: &str) -> Option<PathBuf> {
    let mut rest = uri.strip_prefix("file://").filter(|p| p.starts_with('/'))?;
    let mut path = vec![];
    while let Some((before, after)) = rest.split_once('%') {
        path.extend(before.as_bytes());
        path.push(u8::from_str_radix(after.get(..2)?, 16).ok()?);
        rest = &after[2..];
    }
    path.extend(rest.as_bytes());
    Some(OsString::from_vec(path).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whoever presses Esc is not asked for a path, and whoever never saw a dialog is.
    #[test]
    fn closed_by_a_person_or_broken() {
        let (fast, slow) = (Duration::from_millis(30), Duration::from_secs(2));
        assert!(is_closed(slow, false));
        assert!(!is_closed(slow, true), "it crashed while it was open");
        assert!(!is_closed(fast, false), "it could not start");
    }
}
