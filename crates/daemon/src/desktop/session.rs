//! The person's session as logind sees it: locked or not, in front or not, and the computer that is
//! about to sleep. Works on every desktop. Source: `org.freedesktop.login1(5)`.
use super::{Late, Place, known, next, pause};
use std::os::fd::OwnedFd;
use tokio::sync::mpsc::unbounded_channel;
use tokio::time::timeout;
use zbus::zvariant::{self, OwnedObjectPath, OwnedValue};
use zbus::{Connection, MatchRule, MessageStream};

const LOGIND: &str = "org.freedesktop.login1";
const MANAGER: Place = Place {
    service: LOGIND,
    path: "/org/freedesktop/login1",
    interface: "org.freedesktop.login1.Manager",
};
const SLEEP: &str = "PrepareForSleep";
const USERS: &str = "/org/freedesktop/login1/user/";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

#[derive(Debug)]
pub enum Session {
    Locked(bool),
    /// False while another person uses the computer, or nobody after this one has logged out.
    Active(bool),
    /// The computer is about to sleep, or has woken up.
    Sleeps(bool),
    /// As long as somebody has this open, but no longer than a few seconds, the computer waits
    /// before it sleeps. There is a new one after each time.
    Waits(OwnedFd),
}

/// Until the bus is gone. Says nothing on a system without logind.
pub async fn follow(bus: Connection, tell: impl Fn(Session) + Send + Sync + 'static) {
    let (signals, mut arrived) = unbounded_channel();
    let forward = |mut stream: MessageStream| {
        let signals = signals.clone();
        tokio::spawn(async move {
            while let Some(signal) = next(&mut stream).await {
                let _ = signals.send(signal);
            }
        });
    };
    let sleep = signals_of(MANAGER.interface, SLEEP);
    let changes = signals_of(PROPERTIES, "PropertiesChanged");
    for rule in [sleep, changes].into_iter().flatten() {
        let stream = MessageStream::for_match_rule(rule, &bus, None).await;
        stream.into_iter().for_each(&forward);
    }
    drop(signals);
    let mut session = None;
    // What is still to be asked, and how often in a row logind was too slow to answer that.
    let (mut to_look, mut to_wait, mut late) = (true, true, 0);
    loop {
        if to_look {
            to_look = look(&bus, &mut session, &tell).await.is_err();
        }
        if to_wait {
            to_wait = wait(&bus, &tell).await.is_err();
        }
        let again = pause(&bus, late).filter(|_| to_look || to_wait);
        let signal = match again {
            Some(pause) => match timeout(pause, arrived.recv()).await {
                Ok(signal) => signal,
                Err(_) => {
                    late += 1;
                    continue;
                }
            },
            None => arrived.recv().await,
        };
        let Some(signal) = signal else { return };
        late = 0;
        let header = signal.header();
        if header.member().is_some_and(|m| m == SLEEP) {
            let sleeps = signal.body().deserialize().unwrap_or(false);
            tell(Session::Sleeps(sleeps));
            to_wait |= !sleeps;
        } else if header
            .path()
            .is_some_and(|path| concerns(path, session.as_deref()))
        {
            to_look = true;
        }
    }
}

/// From logind, whatever it is about.
fn signals_of(interface: &'static str, member: &'static str) -> zbus::Result<MatchRule<'static>> {
    let rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(LOGIND)?
        .path_namespace(MANAGER.path)?
        .interface(interface)?
        .member(member)?;
    Ok(rule.build())
}

/// Our session, or the users: the person can log out and in again while the service goes on, and
/// then has another one. The signal has the real path of the user, and never `user/self`.
fn concerns(path: &str, session: Option<&str>) -> bool {
    path.starts_with(USERS) || Some(path) == session
}

/// The session with the desktop. The service itself belongs to the person and to no session.
enum Desktop {
    /// logind does not say.
    Unknown,
    /// The person has logged out.
    None,
    /// The path of the session.
    Session(String),
}

async fn session_now(bus: &Connection) -> Result<Desktop, Late> {
    let display = get(bus, "/org/freedesktop/login1/user/self", "User", "Display").await?;
    let display = display.and_then(|d| <(String, OwnedObjectPath)>::try_from(d).ok());
    Ok(match display {
        None => Desktop::Unknown,
        Some((id, _)) if id.is_empty() => Desktop::None,
        Some((_, path)) => Desktop::Session(path.to_string()),
    })
}

async fn get(
    bus: &Connection,
    path: &str,
    of: &str,
    name: &str,
) -> Result<Option<OwnedValue>, Late> {
    let place = Place {
        service: LOGIND,
        path,
        interface: PROPERTIES,
    };
    let body = (format!("{LOGIND}.{of}"), name);
    known(place.call(bus, "Get", &body).await)
}

/// All of it, whatever has changed: what the signal says need not be all.
async fn look(
    bus: &Connection,
    session: &mut Option<String>,
    tell: &(impl Fn(Session) + Sync),
) -> Result<(), Late> {
    let now = match session_now(bus).await? {
        Desktop::Unknown => return Ok(()),
        Desktop::None => None,
        Desktop::Session(path) => Some(path),
    };
    let before = std::mem::replace(session, now);
    let Some(path) = session else {
        // Whoever sits there now is somebody else.
        if before.is_some() {
            tell(Session::Active(false));
        }
        return Ok(());
    };
    for (name, event) in [
        ("LockedHint", Session::Locked as fn(bool) -> Session),
        ("Active", Session::Active),
    ] {
        let value = get(bus, path, "Session", name).await?;
        if let Some(is_so) = value.and_then(|v| bool::try_from(v).ok()) {
            tell(event(is_so));
        }
    }
    Ok(())
}

async fn wait(bus: &Connection, tell: &(impl Fn(Session) + Sync)) -> Result<(), Late> {
    let why = "Hands the mouse back";
    let body = ("sleep", "Ratonera", why, "delay");
    let answer = MANAGER.call::<zvariant::OwnedFd>(bus, "Inhibit", &body);
    if let Some(waits) = known(answer.await)? {
        tell(Session::Waits(waits.into()));
    }
    Ok(())
}
