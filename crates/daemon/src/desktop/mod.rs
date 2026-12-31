//! Everything that depends on the desktop, each task behind a small interface of its own. What a
//! desktop does not offer is said once, in plain words, and the rest goes on.
//!
//! Each part is a task that sleeps until its desktop says something. None of them waits longer than
//! `ANSWER` for another program, except for `screen`, for which nobody waits, and `hold_key`, which
//! waits for the person. Only `gsettings` starts one, for a moment, and `start` those that the
//! person asks for.
pub mod apps;
pub mod gnome;
mod gsettings;
pub mod hold_key;
pub mod kwin;
pub mod kwin_file;
pub mod screen;
pub mod session;
pub mod speed;
pub mod start;
pub mod touchpad;
pub mod tray;
pub mod wlroots;
pub mod x11;

use ratonera_model::clock::Time;
use serde::Serialize;
use std::collections::{BTreeSet, HashMap};
use std::future::{Future, poll_fn};
use std::io;
use std::path::Path;
use std::pin::{Pin, pin};
use std::time::Duration;
use tokio::net::UnixStream;
use tokio::sync::mpsc::UnboundedSender;
use tokio::time::timeout;
use zbus::Connection;
use zbus::export::futures_core::Stream;
use zbus::names::BusName;
use zbus::proxy::{Builder, CacheProperties, MethodFlags, Proxy};
use zbus::zvariant::{DynamicDeserialize, DynamicType, Value};
use zbus::{MatchRule, Message, MessageStream};

/// The window in front, as the desktop describes it. Its title is never kept or passed on.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Window {
    pub class: String,
    pub desktop_file: String,
    /// Not every desktop says it.
    pub pid: Option<u32>,
}

/// Knows which window is in front on one kind of desktop. KWin is looked for on the bus, and at the
/// same time Wayland or X11 on its socket, and with Wayland GNOME on the bus. On X11 KWin is found
/// both ways. Both then give a window the same names, so nothing happens twice.
pub trait FocusSource: Send + 'static {
    /// Until the desktop is gone for good, or for ever. `tell` waits for nothing.
    fn run(self, tell: impl Fn(Focus) + Send + Sync + 'static) -> impl Future<Output = ()> + Send;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Focus {
    /// `None`: no window at all.
    Front(Option<Window>),
    /// It is there, and says it from now on.
    Works,
    /// This is another desktop, so far.
    NotHere,
    /// It is there, but does not do its part.
    Silent,
    /// The display server that we were connected to has ended, and with it all that was on the screen.
    Ended,
}

/// What follows from the end of the connection to a display server. Only one that is closed says that
/// the server is gone: after a word that we do not understand it is still there.
fn after(end: io::Result<()>) -> Focus {
    use io::ErrorKind::{BrokenPipe, ConnectionReset, UnexpectedEof};
    match end {
        Err(e) if matches!(e.kind(), UnexpectedEof | ConnectionReset | BrokenPipe) => Focus::Ended,
        _ => Focus::NotHere,
    }
}

/// KWin is started again when it has crashed. Until then nothing is said and the profile stays.
const RETURNS: Duration = Duration::from_secs(10);

const NO_FOCUS: &str = "Profiles cannot switch automatically on this desktop";
const SILENT: &str = "Profiles cannot switch automatically: KDE does not tell which app is active";

/// Who can say it. The numbers for `Sources`.
pub const KWIN: usize = 0;
/// wlroots or X11.
pub const DISPLAY: usize = 1;
pub const GNOME: usize = 2;

/// What the sources have said so far.
#[derive(Default)]
pub struct Sources {
    last: [Option<Focus>; 3],
    /// One that worked has stopped: say so at this time.
    doubt: Option<Time>,
    is_told: bool,
}

impl Sources {
    /// `focus`: not `Front`.
    pub fn said(&mut self, source: usize, focus: Focus, now: Time) {
        if focus == Focus::Works {
            self.doubt = None;
            self.is_told = false;
        }
        let worked = self.last[source].replace(focus) == Some(Focus::Works);
        if worked && !self.last.contains(&Some(Focus::Works)) {
            self.doubt = Some(now + RETURNS);
        }
    }

    /// When `trouble` may have something to say.
    pub fn deadline(&self) -> Option<Time> {
        self.doubt
    }

    /// Why nobody knows which program is in front. Said once, when every source has given up.
    pub fn trouble(&mut self, now: Time) -> Option<&'static str> {
        self.doubt.take_if(|at| *at <= now);
        let given_up = |f: &Option<Focus>| matches!(f, Some(Focus::NotHere | Focus::Silent));
        if self.is_told || self.doubt.is_some() || !self.last.iter().all(given_up) {
            return None;
        }
        self.is_told = true;
        let is_silent = self.last.contains(&Some(Focus::Silent));
        Some(if is_silent { SILENT } else { NO_FOCUS })
    }
}

/// How long another program may take for an answer. A desktop that hangs costs only what needs it.
pub(crate) const ANSWER: Duration = Duration::from_secs(2);

/// That, or less on the connection of a test.
fn patience(bus: &Connection) -> Duration {
    bus.method_timeout().unwrap_or(ANSWER)
}

/// It has not said anything in time: it may have done what it was asked, and nobody knows. Any other
/// error is an answer.
fn is_late(e: &zbus::Error) -> bool {
    matches!(e, zbus::Error::InputOutput(e) if e.kind() == io::ErrorKind::TimedOut)
}

struct Late;

/// `None`: the answer is an error, or there is nobody to ask.
fn known<T>(answer: zbus::Result<T>) -> Result<Option<T>, Late> {
    match answer {
        Err(e) if is_late(&e) => Err(Late),
        answer => Ok(answer.ok()),
    }
}

/// How long to wait before the question that was not answered in time is asked again, for the `n`th
/// time from 0. `None`: often enough.
fn pause(bus: &Connection, n: u32) -> Option<Duration> {
    (n < 5).then(|| patience(bus) * 2u32.pow(n))
}

/// The first answer of a display server. If it takes longer, nobody is there so far, and it is
/// waited for all the same.
async fn begun<T>(
    begins: impl Future<Output = io::Result<T>>,
    patience: Duration,
    tell: &(impl Fn(Focus) + Sync),
) -> io::Result<T> {
    let mut begins = pin!(begins);
    match timeout(patience, &mut begins).await {
        Ok(server) => server,
        Err(_) => {
            tell(Focus::NotHere);
            begins.await
        }
    }
}

/// To a display server. Neither a slow one nor one that hangs keeps anything else waiting.
struct Socket {
    stream: UnixStream,
    /// Read already, and not yet asked for.
    waiting: Vec<u8>,
}

impl Socket {
    async fn connect(path: &Path) -> io::Result<Self> {
        let stream = UnixStream::connect(path).await?;
        let waiting = vec![];
        Ok(Socket { stream, waiting })
    }

    async fn send(&self, mut bytes: &[u8]) -> io::Result<()> {
        while !bytes.is_empty() {
            self.stream.writable().await?;
            match self.stream.try_write(bytes) {
                Ok(count) => bytes = &bytes[count..],
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    /// Exactly so many bytes.
    async fn read(&mut self, count: usize) -> io::Result<Vec<u8>> {
        while self.waiting.len() < count {
            self.stream.readable().await?;
            let mut buffer = [0; 4096];
            match self.stream.try_read(&mut buffer) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(count) => self.waiting.extend(&buffer[..count]),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(e),
            }
        }
        Ok(self.waiting.drain(..count).collect())
    }
}

/// Something on a bus that we use.
#[derive(Clone, Copy)]
struct Place<'a> {
    service: &'a str,
    path: &'a str,
    interface: &'a str,
}

impl Place<'_> {
    async fn proxy(&self, bus: &Connection) -> zbus::Result<Proxy<'static>> {
        Builder::<Proxy<'static>>::new(bus)
            .destination(self.service.to_owned())?
            .path(self.path.to_owned())?
            .interface(self.interface.to_owned())?
            // Otherwise it asks for all properties, and keeps them up to date.
            .cache_properties(CacheProperties::No)
            .build()
            .await
    }

    async fn call<R>(
        &self,
        bus: &Connection,
        method: &str,
        body: &(impl Serialize + DynamicType),
    ) -> zbus::Result<R>
    where
        R: for<'d> DynamicDeserialize<'d>,
    {
        let answer = timeout(patience(bus), self.ask(bus, method, body)).await;
        let late = |_| io::Error::new(io::ErrorKind::TimedOut, "no answer in time");
        answer.map_err(late)?
    }

    /// Waits for as long as the other program is there: zbus has no limit for calls with flags.
    async fn ask<R>(
        &self,
        bus: &Connection,
        method: &str,
        body: &(impl Serialize + DynamicType),
    ) -> zbus::Result<R>
    where
        R: for<'d> DynamicDeserialize<'d>,
    {
        let flags = MethodFlags::NoAutoStart.into();
        let proxy = self.proxy(bus).await?;
        let answer = proxy.call_with_flags(method, flags, body).await?;
        answer.ok_or_else(|| zbus::Error::Failure("no answer".into()))
    }
}

/// Said once, in the way of the desktop. Where nobody shows it nothing is lost.
/// Source: the desktop notifications specification of freedesktop.
pub async fn notify(bus: &Connection, title: &str, text: &str) {
    let icon = "io.github.ratonera";
    let hints = HashMap::<&str, Value<'_>>::new();
    let none: &[&str] = &[];
    let body = ("Ratonera", 0u32, icon, title, text, none, hints, -1i32);
    let _: zbus::Result<u32> = NOTIFICATIONS.call(bus, "Notify", &body).await;
}

const NOTIFICATIONS: Place = Place {
    service: "org.freedesktop.Notifications",
    path: "/org/freedesktop/Notifications",
    interface: "org.freedesktop.Notifications",
};

/// The bus itself.
const BUS: Place = Place {
    service: "org.freedesktop.DBus",
    path: "/org/freedesktop/DBus",
    interface: "org.freedesktop.DBus",
};

/// Who has this name on the bus now.
async fn owner(bus: &Connection, name: &str) -> Option<String> {
    BUS.call(bus, "GetNameOwner", &name).await.ok()
}

/// Gets something whenever this name gets another owner, or loses it.
async fn owners(bus: &Connection, name: &str) -> zbus::Result<MessageStream> {
    let rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(BusName::try_from("org.freedesktop.DBus")?)?
        .interface("org.freedesktop.DBus")?
        .member("NameOwnerChanged")?
        .arg(0, name.to_owned())?
        .build();
    MessageStream::for_match_rule(rule, bus, None).await
}

/// Sends what `event` makes of each of these signals, until the bus is gone.
fn forward<E: Send + 'static>(
    signals: MessageStream,
    to: &UnboundedSender<E>,
    event: impl Fn(&Message) -> Option<E> + Send + 'static,
) {
    let to = to.clone();
    hear(
        signals,
        Box::new(move |signal| {
            if let Some(event) = event(signal) {
                let _ = to.send(event);
            }
        }),
    );
}

/// Apart and with a `Box`: each kind of future that is spawned makes the program 4 KB larger.
fn hear(mut signals: MessageStream, each: Box<dyn Fn(&Message) + Send>) {
    tokio::spawn(async move {
        while let Some(signal) = next(&mut signals).await {
            each(&signal);
        }
    });
}

const GNOME_SHELL: &str = "org.gnome.Shell";
const MATE_SETTINGS: &str = "org.mate.SettingsDaemon";
/// Budgie has the name of GNOME's shell too. Its own comes right after that one. Source:
/// `src/wm/shim.vala` and `src/wm/wm.vala` of budgie-desktop 10.9.2.
const BUDGIE: &str = "org.budgie_desktop.BudgieWM";

/// Which of some desktops are there, by their names on the bus.
struct Here(BTreeSet<&'static str>);

/// Somebody has this name now, or nobody.
struct Owned {
    name: &'static str,
    is_here: bool,
}

impl Here {
    /// Those that are there now. What comes and goes from now on is sent, for `changed`. `None` if the
    /// bus is gone.
    async fn look<E: Send + 'static>(
        bus: &Connection,
        names: impl IntoIterator<Item = &'static str>,
        to: &UnboundedSender<E>,
        event: fn(Owned) -> E,
    ) -> Option<Self> {
        let mut here = BTreeSet::new();
        for name in names.into_iter().chain([BUDGIE]) {
            let changes = owners(bus, name).await.ok()?;
            forward(changes, to, move |change| {
                let now = change.body().deserialize::<(String, String, String)>();
                let is_here = now.is_ok_and(|(_, _, now)| !now.is_empty());
                Some(event(Owned { name, is_here }))
            });
            if owner(bus, name).await.is_some() {
                here.insert(name);
            }
        }
        Some(Here(here))
    }

    fn changed(&mut self, Owned { name, is_here }: Owned) {
        match is_here {
            true => self.0.insert(name),
            false => self.0.remove(name),
        };
    }

    fn has(&self, name: &str) -> bool {
        self.0.contains(name) && (name != GNOME_SHELL || !self.0.contains(BUDGIE))
    }
}

/// `None` once the bus is gone.
async fn next(stream: &mut MessageStream) -> Option<Message> {
    let next = poll_fn(|cx| Pin::new(&mut *stream).poll_next(cx)).await;
    next?.ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_once_that_nobody_knows() {
        let at = Time::from_secs;
        let mut sources = Sources::default();
        sources.said(DISPLAY, Focus::NotHere, at(0));
        sources.said(GNOME, Focus::NotHere, at(0));
        // KWin has not answered yet.
        assert_eq!(sources.trouble(at(0)), None);
        sources.said(KWIN, Focus::NotHere, at(1));
        assert_eq!(sources.trouble(at(1)), Some(NO_FOCUS));
        assert_eq!(sources.trouble(at(2)), None);
        // KWin starts, crashes, and is back before anybody has noticed.
        sources.said(KWIN, Focus::Works, at(10));
        sources.said(KWIN, Focus::NotHere, at(20));
        assert_eq!(
            (sources.trouble(at(29)), sources.deadline()),
            (None, Some(at(30)))
        );
        sources.said(KWIN, Focus::Works, at(29));
        assert_eq!((sources.trouble(at(40)), sources.deadline()), (None, None));
        // This time it does not work any more.
        sources.said(KWIN, Focus::NotHere, at(50));
        sources.said(KWIN, Focus::Silent, at(51));
        assert_eq!(sources.trouble(at(59)), None);
        assert_eq!(sources.trouble(at(60)), Some(SILENT));
        assert_eq!((sources.trouble(at(61)), sources.deadline()), (None, None));
    }

    /// As with KWin in a window of Sway. `deadline` in the past would wake us up again and again.
    #[test]
    fn one_ends_while_the_other_goes_on() {
        let at = Time::from_secs;
        let mut sources = Sources::default();
        sources.said(GNOME, Focus::NotHere, at(0));
        sources.said(DISPLAY, Focus::Works, at(0));
        sources.said(KWIN, Focus::Works, at(1));
        sources.said(KWIN, Focus::NotHere, at(2));
        assert_eq!((sources.trouble(at(2)), sources.deadline()), (None, None));
        // Now the other one too.
        sources.said(DISPLAY, Focus::NotHere, at(20));
        assert_eq!(sources.deadline(), Some(at(30)));
        assert_eq!(sources.trouble(at(30)), Some(NO_FOCUS));

        // The other one has not said anything yet.
        let mut sources = Sources::default();
        sources.said(GNOME, Focus::NotHere, at(0));
        sources.said(KWIN, Focus::Works, at(1));
        sources.said(KWIN, Focus::NotHere, at(2));
        assert_eq!((sources.trouble(at(12)), sources.deadline()), (None, None));
        sources.said(DISPLAY, Focus::NotHere, at(13));
        assert_eq!(sources.trouble(at(13)), Some(NO_FOCUS));
    }
}
