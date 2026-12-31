//! The keys of the keyboard that open the second actions. **Nobody here reads the keyboard:** the
//! desktop is asked to tell when one of these keys goes down and up. It asks the person, and says
//! nothing about any other key.
//!
//! That is the portal for global shortcuts. Sources: `data/org.freedesktop.portal.GlobalShortcuts.xml`,
//! `org.freedesktop.host.portal.Registry.xml`, `org.freedesktop.portal.Request.xml` and
//! `src/global-shortcuts.c` of xdg-desktop-portal 1.22.2. What each desktop makes of it is in
//! `agents/desktops.md`.
//!
//! - **A connection of its own**, and only while a key is needed. The portal wants to know who we are
//!   in the first call on a connection, and closing the connection ends all that was asked on it,
//!   also a question that is still on the screen.
//! - **The id of a shortcut has the key in it.** KDE looks at the key that we want only when it does
//!   not know the id yet; for another key it needs another id. The same goes for asking again.
//! - Several keys are asked for together, because KDE forgets those that are missing.
use super::{BUS, Late, Place, known, next, owner, owners, pause};
use crate::log::log;
use crate::orders::hold_key::{Ask, Said};
use ratonera_ipc::KeyToHold;
use ratonera_model::HoldKey;
use std::collections::{BTreeMap, HashMap};
use std::future::{Future, pending, poll_fn};
use std::hash::{BuildHasher, Hasher, RandomState};
use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::task::Poll;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};
use zbus::zvariant::{DynamicType, OwnedObjectPath, OwnedValue, Value};
use zbus::{Connection, MatchRule, MessageStream};

/// The name of our desktop file, without its ending. The portal wants one that is installed.
const APP: &str = "io.github.ratonera";
const NAME: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const SHORTCUTS: &str = "org.freedesktop.portal.GlobalShortcuts";
const REGISTRY: &str = "org.freedesktop.host.portal.Registry";
/// The error of the bus if nobody has a name, and nobody can be started for it.
const NOBODY: &str = "org.freedesktop.DBus.Error.ServiceUnknown";
/// The part of the portal that belongs to Hyprland, which gives no key by itself and does not say
/// so (`hyprland.portal` of xdg-desktop-portal-hyprland 1.5.0).
const HYPRLAND: &str = "org.freedesktop.impl.portal.desktop.hyprland";
/// What the person reads in the window of the desktop.
const DESCRIPTION: &str = "Hold for second actions";
/// The bus may have to start the portal first.
const OPENS: Duration = Duration::from_secs(10);
/// An answer that takes longer needs the person.
const SOON: Duration = Duration::from_millis(300);

type Tell = Arc<dyn Fn(Said) + Send + Sync>;

/// What our shortcut is called for the desktop.
pub fn id(key: &HoldKey, round: u32) -> String {
    match round {
        0 => format!("hold_{}", key.keysym),
        round => format!("hold_{}_{round}", key.keysym),
    }
}

/// `bus` is the one that everything here shares, and `connect` makes one of its own.
pub async fn run<C: Future<Output = Option<Connection>>>(
    bus: Connection,
    connect: impl Fn() -> C,
    mut asked: UnboundedReceiver<Ask>,
    tell: impl Fn(Said) + Send + Sync + 'static,
) {
    let tell: Tell = Arc::new(tell);
    let mut now: Option<(Connection, JoinHandle<()>)> = None;
    while let Some(ask) = asked.recv().await {
        let keys = match ask {
            Ask::Look => {
                if let Some(is_here) = is_here(&bus).await {
                    tell(Said::IsHere(is_here));
                }
                continue;
            }
            Ask::Keys(keys) => keys,
        };
        if let Some((own, task)) = now.take() {
            task.abort();
            let _ = own.close().await;
        }
        let keys = keys.into_iter();
        let keys = keys.filter_map(|(key, round)| Some((HoldKey::of(key)?, round)));
        let ids: BTreeMap<_, _> = keys.map(|(key, round)| (id(key, round), key)).collect();
        if ids.is_empty() {
            continue;
        }
        match connect().await {
            Some(own) => {
                let task = follow(own.clone(), ids, tell.clone());
                now = Some((own, tokio::spawn(task)));
            }
            None => tell(Said::Is(KeyToHold::Silent)),
        }
    }
}

/// `None`: nobody knows. The portal is not started for this: too early in a session it would not find
/// its desktop.
async fn is_here(bus: &Connection) -> Option<bool> {
    let properties = Place {
        service: NAME,
        path: PATH,
        interface: "org.freedesktop.DBus.Properties",
    };
    let version = properties.call(bus, "Get", &(SHORTCUTS, "version")).await;
    match known::<OwnedValue>(version) {
        Err(Late) => None,
        Ok(Some(_)) => Some(true),
        Ok(None) if owner(bus, NAME).await.is_some() => Some(false),
        Ok(None) => {
            let names = BUS.call(bus, "ListActivatableNames", &()).await;
            let names: Vec<String> = names.ok()?;
            // It may do it once somebody has started it.
            (!names.iter().any(|name| name == NAME)).then_some(false)
        }
    }
}

type Ids = BTreeMap<String, &'static HoldKey>;

/// Why a session is over.
enum Over {
    /// This desktop does not offer it.
    NotHere,
    /// The person said no.
    Refused,
    Failed(String),
    /// There is another portal already.
    Gone,
}

/// Until the person says no, or this connection is closed.
async fn follow(bus: Connection, ids: Ids, tell: Tell) {
    let Ok(mut portal) = owners(&bus, NAME).await else {
        return;
    };
    // Since it has worked last.
    let tries = AtomicU32::new(0);
    loop {
        let over = first(session(&bus, &ids, &tell, &tries), ends(&mut portal)).await;
        match over {
            Over::Refused => return tell(Said::Is(KeyToHold::Refused)),
            Over::NotHere => tell(Said::Is(KeyToHold::NotHere)),
            Over::Gone => {
                tell(Said::Is(KeyToHold::Unknown));
                continue;
            }
            Over::Failed(why) => {
                log(&format!("The key for second actions does not work: {why}."));
                tell(Said::Is(KeyToHold::Silent));
                if let Some(wait) = pause(&bus, tries.fetch_add(1, Relaxed)) {
                    first(sleep(wait), begins(&mut portal)).await;
                    continue;
                }
            }
        }
        // Another one may do it.
        begins(&mut portal).await;
    }
}

/// Whether the portal had an owner, and has one now. `None` once the bus is gone.
async fn change(portal: &mut MessageStream) -> Option<(bool, bool)> {
    let change = next(portal).await?;
    let (_, old, new): (String, String, String) = change.body().deserialize().ok()?;
    Some((!old.is_empty(), !new.is_empty()))
}

async fn ends(portal: &mut MessageStream) -> Over {
    while let Some((had, has)) = change(portal).await {
        match (had, has) {
            (true, true) => return Over::Gone,
            (true, false) => return ended(),
            _ => {}
        }
    }
    ended()
}

fn ended() -> Over {
    Over::Failed("the part of the desktop for it has ended".into())
}

/// Never without a bus: whoever has closed it ends this task too.
async fn begins(portal: &mut MessageStream) {
    while let Some((_, has)) = change(portal).await {
        if has {
            return;
        }
    }
    pending().await
}

async fn first<T>(one: impl Future<Output = T>, other: impl Future<Output = T>) -> T {
    let (mut one, mut other) = (pin!(one), pin!(other));
    poll_fn(|cx| match one.as_mut().poll(cx) {
        Poll::Pending => other.as_mut().poll(cx),
        done @ Poll::Ready(_) => done,
    })
    .await
}

impl From<zbus::Error> for Over {
    fn from(e: zbus::Error) -> Self {
        match &e {
            zbus::Error::MethodError(name, ..) if is_missing(name) => Over::NotHere,
            // Its words can have anything in them, and go into the log.
            zbus::Error::MethodError(name, ..) => Over::Failed(name.to_string()),
            _ => Over::Failed("the desktop does not answer".into()),
        }
    }
}

/// Nobody has this name, or not this interface.
fn is_missing(error: &str) -> bool {
    let error = error.strip_prefix("org.freedesktop.DBus.Error.");
    error.is_some_and(|e| {
        matches!(
            e,
            "ServiceUnknown"
                | "NameHasNoOwner"
                | "UnknownInterface"
                | "UnknownMethod"
                | "UnknownObject"
        )
    })
}

/// Asks for the keys, and tells about them for as long as the desktop does.
async fn session(bus: &Connection, ids: &Ids, tell: &Tell, tries: &AtomicU32) -> Over {
    let over = async {
        let mut open = open(bus).await?;
        let list = ask(bus, &mut open, ids, tell).await?;
        let mut keys = Keys {
            ids,
            triggers: ids.values().map(|k| (k.code, String::new())).collect(),
            is_by_hand: owner(bus, HYPRLAND).await.is_some(),
        };
        tell(Said::Is(keys.are_now(list)));
        tries.store(0, Relaxed);
        Ok(listen(&mut open, keys, tell).await)
    };
    over.await.unwrap_or_else(|over| over)
}

/// A session of the portal, which can be asked for keys once.
struct Open {
    signals: Signals,
    session: OwnedObjectPath,
    token: String,
}

async fn open(bus: &Connection) -> Result<Open, Over> {
    let rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(NAME)?
        .path_namespace(PATH)?
        .build();
    // Before the first question: an answer may be faster than what the question returns.
    let signals = MessageStream::for_match_rule(rule, bus, None).await?;
    // Who we are. It fails with a portal from before 2025, which does not need it, and where our
    // desktop file is not installed: then the next one fails too. So not `is_missing`: without this
    // interface it is only the older portal.
    let app = (APP, HashMap::<&str, Value<'_>>::new());
    match call(bus, REGISTRY, "Register", &app).await {
        Err(zbus::Error::MethodError(name, ..)) if name.as_str() == NOBODY => {
            return Err(Over::NotHere);
        }
        Err(zbus::Error::MethodError(..)) => {}
        done => drop(done?),
    }

    let token = token();
    let options = HashMap::from([
        ("handle_token", Value::from(&token)),
        ("session_handle_token", Value::from(&token)),
    ]);
    let request = call(bus, SHORTCUTS, "CreateSession", &(options,)).await?;
    // The rule above lets everybody through who sends something to us alone.
    let portal = request.header().sender().map(ToString::to_string);
    let mut signals = Signals(signals, portal);
    let request: OwnedObjectPath = request.body().deserialize()?;
    let answer = timeout(OPENS, response(&mut signals, &request)).await;
    let Ok(Some((0, results))) = answer else {
        return Err(Over::Failed("the desktop gave no session".into()));
    };
    let session = results.get("session_handle").map(|handle| &**handle);
    let session = match session {
        Some(Value::Str(path)) => {
            OwnedObjectPath::try_from(path.as_str()).map_err(zbus::Error::from)?
        }
        Some(Value::ObjectPath(path)) => path.clone().into(),
        _ => return Err(Over::Failed("the desktop named no session".into())),
    };
    Ok(Open {
        signals,
        session,
        token,
    })
}

/// Returns what the desktop says of each key.
async fn ask(
    bus: &Connection,
    open: &mut Open,
    ids: &Ids,
    tell: &Tell,
) -> Result<Vec<(String, String)>, Over> {
    let wanted = |(id, key): (&String, &&HoldKey)| {
        let about = HashMap::from([
            ("description", Value::from(DESCRIPTION)),
            ("preferred_trigger", Value::from(key.keysym)),
        ]);
        (id.clone(), about)
    };
    let list: Vec<_> = ids.iter().map(wanted).collect();
    let options = HashMap::from([("handle_token", Value::from(format!("{}b", open.token)))]);
    let bind = (&open.session, list, "", options);
    let request = call(bus, SHORTCUTS, "BindShortcuts", &bind).await?;
    let request: OwnedObjectPath = request.body().deserialize()?;
    let (answer, is_by_person) = {
        let mut answer = pin!(response(&mut open.signals, &request));
        match timeout(SOON, &mut answer).await {
            Ok(answer) => (answer, false),
            Err(_) => {
                tell(Said::Is(KeyToHold::Asking));
                (answer.await, true)
            }
        }
    };
    match answer {
        Some((0, results)) => Ok(results.get("shortcuts").map(triggers).unwrap_or_default()),
        Some((1, _)) => Err(Over::Refused),
        // GNOME says a no like that too, and the portal that something has failed
        // (`shortcuts_bound_cb`), which takes no time.
        Some(_) if is_by_person => Err(Over::Refused),
        Some(_) => Err(Over::Failed("the desktop gave no key".into())),
        None => Err(ended()),
    }
}

/// What the desktop has for our shortcuts.
struct Keys<'a> {
    ids: &'a Ids,
    /// By code. None of them has a key as long as the desktop does not say which.
    triggers: BTreeMap<u16, String>,
    is_by_hand: bool,
}

impl Keys<'_> {
    /// `list` is by the id. Those that are not in it stay as they were.
    fn are_now(&mut self, list: Vec<(String, String)>) -> KeyToHold {
        let ids = self.ids;
        let known = list.into_iter();
        let known = known.filter_map(|(id, trigger)| Some((ids.get(&id)?.code, trigger)));
        self.triggers.extend(known);
        if self.is_by_hand {
            let names = ids.iter();
            let names = names.map(|(id, key)| (key.code, format!("{APP}:{id}")));
            return KeyToHold::ByHand(names.collect());
        }
        KeyToHold::Ready(self.triggers.clone())
    }
}

/// Until the session ends.
async fn listen(open: &mut Open, mut keys: Keys<'_>, tell: &Tell) -> Over {
    while let Some(signal) = open.signals.next().await {
        let header = signal.header();
        let member = header.member().map_or("", |member| member.as_str());
        let body = signal.body();
        match member {
            "Activated" | "Deactivated" => {
                type Moved = (OwnedObjectPath, String, u64, HashMap<String, OwnedValue>);
                let moved = body.deserialize::<Moved>().ok();
                let id = moved
                    .filter(|(of, ..)| *of == open.session)
                    .map(|(_, id, ..)| id);
                if let Some(key) = id.and_then(|id| keys.ids.get(&id)) {
                    tell(Said::Key(key.code, member == "Activated"));
                }
            }
            "ShortcutsChanged" => {
                if let Ok((of, list)) =
                    body.deserialize::<(OwnedObjectPath, Vec<(String, About)>)>()
                    && of == open.session
                {
                    let list = list.into_iter().map(|(id, about)| (id, trigger(&about)));
                    tell(Said::Is(keys.are_now(list.collect())));
                }
            }
            "Closed" if header.path().is_some_and(|path| *path == *open.session) => {
                return Over::Failed("the desktop closed the session".into());
            }
            _ => {}
        }
    }
    ended()
}

/// Those of the portal, by the name that nobody else can have.
struct Signals(MessageStream, Option<String>);

impl Signals {
    async fn next(&mut self) -> Option<zbus::Message> {
        loop {
            let signal = next(&mut self.0).await?;
            let sender = signal.header().sender().map(ToString::to_string);
            if sender == self.1 {
                return Some(signal);
            }
        }
    }
}

type About = HashMap<String, OwnedValue>;

fn trigger(about: &About) -> String {
    let text = about.get("trigger_description");
    let text = text.and_then(|text| <&str>::try_from(text).ok());
    text.unwrap_or_default().into()
}

/// `a(sa{sv})`
fn triggers(list: &OwnedValue) -> Vec<(String, String)> {
    let list = list.try_clone().ok();
    let list = list.and_then(|list| Vec::<(String, About)>::try_from(list).ok());
    let list = list.unwrap_or_default().into_iter();
    list.map(|(id, about)| (id, trigger(&about))).collect()
}

async fn call(
    bus: &Connection,
    of: &str,
    method: &str,
    body: &(impl serde::Serialize + DynamicType),
) -> zbus::Result<zbus::Message> {
    let answer = bus.call_method(Some(NAME), PATH, Some(of), method, body);
    let late = |_| std::io::Error::from(std::io::ErrorKind::TimedOut);
    timeout(OPENS, answer).await.map_err(late)?
}

/// What came of a request, and with it.
async fn response(signals: &mut Signals, request: &OwnedObjectPath) -> Option<(u32, About)> {
    loop {
        let signal = signals.next().await?;
        let header = signal.header();
        let is_it = header.path().is_some_and(|path| *path == **request)
            && header.member().is_some_and(|member| member == "Response");
        if is_it {
            return signal.body().deserialize().ok();
        }
    }
}

/// Other programs could answer in the place of the desktop if they knew it. Old portals crash with a
/// `-` in it.
fn token() -> String {
    format!("ratonera{:x}", RandomState::new().build_hasher().finish())
}
