//! An icon in the panel, with what is wanted most often. A client like the window: what it can do is
//! in the root docs of `ratonera_ipc`.
//!
//! The panel asks for the icon and the menu over D-Bus, in two interfaces that KDE, most bars and an
//! extension of GNOME speak. Sources: the StatusNotifierItem page of the freedesktop wiki, and
//! `com.canonical.dbusmenu` as in `dbus-menu.xml` of libdbusmenu.
//!
//! The panel gives us a token with each click that opens the window. Without it Wayland lets no window
//! come to the front, so it goes on to the window (`ratonera_ipc::only_window`). Source: `activate`
//! and `actionActivated` in `applets/systemtray/statusnotifieritemsource.cpp` of plasma-workspace
//! 6.8.4, which sends it just before the click.
//!
//! Where there is no tray nothing is lost and nothing is said: then this waits for one to appear.
use super::{Place, is_late, next, notify, owner, owners};
use ratonera_ipc::{Error, Host, Link, MouseState, Result, Revision, Session, State, Why};
use ratonera_model::ipc::{Battery, BatteryLevel, MouseKey};
use ratonera_model::{DpiSettings, ProfileId, Settings};
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use zbus::Connection;
use zbus::zvariant::{ObjectPath, OwnedValue, Value};

const WATCHER: Place = Place {
    service: "org.kde.StatusNotifierWatcher",
    path: "/StatusNotifierWatcher",
    interface: "org.kde.StatusNotifierWatcher",
};
/// Where the panel looks.
const ITEM: &str = "/StatusNotifierItem";
const ITEM_INTERFACE: &str = "org.kde.StatusNotifierItem";
const MENU: &str = "/StatusNotifierItem/Menu";
const MENU_INTERFACE: &str = "com.canonical.dbusmenu";
/// As packaging/ installs it: the sign in one colour. By its name, so the panel can give it its own.
const ICON: &str = "io.github.ratonera-symbolic";

pub struct Tray {
    pub bus: Connection,
    pub host: Arc<dyn Host>,
    /// Starts the window, with the token for it. Waits for nothing.
    pub open: Arc<dyn Fn(Option<String>) + Send + Sync>,
}

/// What a line of the menu does.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Act {
    /// The name of a mouse.
    Mouse(MouseKey),
    /// Opens the list of its speeds.
    Speeds(MouseKey),
    Dpi(MouseKey, u16),
    /// See `ratonera_ipc::DESKTOP_SPEED`.
    DesktopSpeed(MouseKey, i8),
    /// Opens the list of profiles.
    Profiles,
    /// `None`: what the program in front asks for.
    Choose(Option<ProfileId>),
    StopMacros,
    Open,
    Quit,
    /// Between two groups.
    Line(usize),
}

#[derive(Debug, Clone, PartialEq)]
struct Entry {
    act: Act,
    text: String,
    /// One of several, or a switch.
    mark: Option<(&'static str, bool)>,
    inside: Vec<Entry>,
}

impl Entry {
    fn new(act: Act, text: impl Into<String>) -> Self {
        Entry {
            act,
            text: text.into(),
            mark: None,
            inside: vec![],
        }
    }

    fn marked(self, kind: &'static str, on: bool) -> Self {
        Entry {
            mark: Some((kind, on)),
            ..self
        }
    }
}

/// What the panel shows.
#[derive(Debug, Clone, PartialEq, Default)]
struct Face {
    about: String,
    is_urgent: bool,
    menu: Vec<Entry>,
}

#[derive(Default)]
struct Shown {
    face: Face,
    revision: u32,
    /// The number of a line is its place here, from 1, and stays the same: a click on a menu that
    /// has changed meanwhile must not do something else.
    known: Vec<Act>,
    /// For the next click that opens the window.
    token: Option<String>,
}

impl Shown {
    /// Which signals this needs.
    fn show(&mut self, face: Face) -> (bool, bool) {
        fn learn(known: &mut Vec<Act>, entries: &[Entry]) {
            for entry in entries {
                if !known.contains(&entry.act) {
                    known.push(entry.act.clone());
                }
                learn(known, &entry.inside);
            }
        }
        learn(&mut self.known, &face.menu);
        let menu = face.menu != self.face.menu;
        let about = (&face.about, face.is_urgent) != (&self.face.about, self.face.is_urgent);
        self.revision += u32::from(menu);
        self.face = face;
        (about, menu)
    }

    fn number(&self, act: &Act) -> i32 {
        let at = self.known.iter().position(|known| known == act);
        at.map_or(-1, |at| at as i32 + 1)
    }

    /// Only what is in the menu now.
    fn entry(&self, number: i32) -> Option<&Entry> {
        fn find<'a>(entries: &'a [Entry], act: &Act) -> Option<&'a Entry> {
            entries.iter().find_map(|entry| match entry.act == *act {
                true => Some(entry),
                false => find(&entry.inside, act),
            })
        }
        let act = self
            .known
            .get(usize::try_from(number).ok()?.checked_sub(1)?)?;
        find(&self.face.menu, act)
    }

    fn layout(&self, number: i32, entries: &[Entry], own: Properties, depth: i32) -> Layout {
        let inside = entries.iter().filter(|_| depth != 0).map(|entry| {
            let of = self.number(&entry.act);
            let layout = self.layout(of, &entry.inside, properties(entry), depth - 1);
            owned(layout.into())
        });
        (number, own, inside.collect())
    }
}

type Properties = HashMap<String, OwnedValue>;
type Layout = (i32, Properties, Vec<OwnedValue>);

fn owned(value: Value<'_>) -> OwnedValue {
    value.try_into().expect("there is no file in it")
}

fn properties(entry: &Entry) -> Properties {
    let mut list: Vec<(&str, Value<'_>)> = vec![];
    match entry.act {
        Act::Line(_) => list.push(("type", "separator".into())),
        // `_` marks the letter for the keyboard.
        _ => list.push(("label", entry.text.replace('_', "__").into())),
    }
    if let Act::Mouse(_) = entry.act {
        list.push(("enabled", false.into()));
    }
    if let Some((kind, on)) = entry.mark {
        list.push(("toggle-type", kind.into()));
        list.push(("toggle-state", i32::from(on).into()));
    }
    if !entry.inside.is_empty() {
        list.push(("children-display", "submenu".into()));
    }
    let list = list.into_iter();
    list.map(|(name, value)| (name.into(), owned(value)))
        .collect()
}

enum Event {
    /// Who has the tray now, if there is one.
    Watcher(Option<String>),
    Changed,
    /// With the token that came before it.
    Open(Option<String>),
    Clicked(Act),
}

impl Tray {
    /// For ever, or until the bus is gone.
    pub async fn run(self) {
        let (events, mut arrived) = unbounded_channel();
        let Ok(mut changes) = owners(&self.bus, WATCHER.service).await else {
            return;
        };
        let watcher = owner(&self.bus, WATCHER.service).await;
        let _ = events.send(Event::Watcher(watcher));
        let to = events.clone();
        tokio::spawn(async move {
            while let Some(change) = next(&mut changes).await {
                let now = change.body().deserialize::<(String, String, String)>();
                let watcher = now.ok().map(|(_, _, now)| now);
                let _ = to.send(Event::Watcher(watcher.filter(|now| !now.is_empty())));
            }
        });
        let mut open = None;
        while let Some(event) = arrived.recv().await {
            match (event, &mut open) {
                (Event::Watcher(Some(watcher)), open) => {
                    if open.is_none() {
                        *open = Panel::new(&self, events.clone()).await;
                    }
                    if let Some(panel) = open {
                        panel.refresh().await;
                        panel.register(watcher).await;
                    }
                }
                (Event::Watcher(None), Some(panel)) => panel.watcher = None,
                (Event::Changed, Some(panel)) if panel.watcher.is_some() => {
                    // Several at once are one.
                    let clicks = drain(&mut arrived);
                    for event in clicks {
                        let _ = events.send(event);
                    }
                    panel.refresh().await;
                }
                (Event::Open(token), _) => (self.open)(token),
                (Event::Clicked(act), Some(panel)) => match act {
                    Act::Quit => ratonera_ipc::quit(self.host.as_ref(), &self.bus).await,
                    // A menu cannot say it, and nobody else would. Not if the mouse or what it was
                    // based on is gone since: then the menu is another one already.
                    act => {
                        if let Err(Error::Failed(why) | Error::Refused(why)) = panel.act(act) {
                            let bus = self.bus.clone();
                            tokio::spawn(async move {
                                notify(&bus, "That did not work", &why).await;
                            });
                        }
                    }
                },
                _ => {}
            }
        }
    }
}

/// Everything that has come already, except for `Changed`.
fn drain(arrived: &mut UnboundedReceiver<Event>) -> Vec<Event> {
    let all = std::iter::from_fn(|| arrived.try_recv().ok());
    all.filter(|event| !matches!(event, Event::Changed))
        .collect()
}

struct Panel {
    bus: Connection,
    session: Box<dyn Session>,
    shown: Arc<Mutex<Shown>>,
    settings: (Revision, Settings),
    name: String,
    /// The tray that has the icon.
    watcher: Option<String>,
}

impl Panel {
    async fn new(tray: &Tray, events: UnboundedSender<Event>) -> Option<Self> {
        let shown: Arc<Mutex<Shown>> = Arc::default();
        let click = {
            let (events, shown) = (events.clone(), shown.clone());
            move |act| {
                drop(events.send(match act {
                    Act::Open => Event::Open(lock(&shown).token.take()),
                    act => Event::Clicked(act),
                }));
            }
        };
        let click: Arc<dyn Fn(Act) + Send + Sync> = Arc::new(click);
        let server = tray.bus.object_server();
        let item = Item(shown.clone(), click.clone());
        server.at(ITEM, item).await.ok()?;
        server.at(MENU, Menu(shown.clone(), click)).await.ok()?;
        let name = format!("org.kde.StatusNotifierItem-{}-1", std::process::id());
        tray.bus.request_name(name.as_str()).await.ok()?;
        let tell = move |event| {
            if event == ratonera_ipc::Event::Changed {
                let _ = events.send(Event::Changed);
            }
        };
        Some(Panel {
            bus: tray.bus.clone(),
            session: tray.host.connect(Box::new(tell)),
            shown,
            settings: Default::default(),
            name,
            watcher: None,
        })
    }

    /// Once with each: one that appears while we look for it is found twice.
    async fn register(&mut self, watcher: String) {
        if self.watcher.as_ref() != Some(&watcher) {
            let done = WATCHER.call::<()>(&self.bus, "RegisterStatusNotifierItem", &self.name);
            // One that is slow has it all the same.
            let is_refused = done.await.is_err_and(|e| !is_late(&e));
            self.watcher = (!is_refused).then_some(watcher);
        }
    }

    async fn refresh(&mut self) {
        let Ok(face) = self.face() else { return };
        let ((about, menu), status, revision) = {
            let mut shown = lock(&self.shown);
            (shown.show(face), shown.status(), shown.revision)
        };
        if about {
            self.signal(ITEM, ITEM_INTERFACE, "NewToolTip", &()).await;
            self.signal(ITEM, ITEM_INTERFACE, "NewStatus", &status)
                .await;
        }
        if menu {
            let body = (revision, 0i32);
            self.signal(MENU, MENU_INTERFACE, "LayoutUpdated", &body)
                .await;
        }
    }

    async fn signal<B>(&self, path: &str, of: &str, name: &str, body: &B)
    where
        B: serde::Serialize + zbus::zvariant::DynamicType,
    {
        let _ = self
            .bus
            .emit_signal(None::<&str>, path, of, name, body)
            .await;
    }

    fn act(&mut self, act: Act) -> Result<()> {
        match act {
            Act::Choose(profile) => self.session.choose_profile(profile.as_ref()),
            Act::Dpi(mouse, dpi) => self.use_step(mouse, dpi),
            Act::DesktopSpeed(mouse, speed) => self.session.set_desktop_speed(mouse, speed),
            Act::StopMacros => self.session.stop_macros(),
            Act::Mouse(_)
            | Act::Speeds(_)
            | Act::Profiles
            | Act::Line(_)
            | Act::Open
            | Act::Quit => Ok(()),
        }
    }

    /// Nothing if this step is not there any more.
    fn use_step(&self, key: MouseKey, dpi: u16) -> Result<()> {
        let state = self.session.state()?;
        let (revision, mut settings) = self.session.settings()?;
        let profile = &state.profile.id;
        let mouse = state.mice.iter().find(|m| m.key == key);
        let steps = mouse.and_then(|m| Some((m, steps(m, &settings, profile)?)));
        let Some((mouse, mut steps)) = steps else {
            return Ok(());
        };
        let Some(at) = steps.stages.iter().position(|step| *step == dpi) else {
            return Ok(());
        };
        steps.active = at;
        let saved = settings.mouse_profile(&mouse.mouse.model(), profile).dpi;
        // A button has chosen another one. The other mice keep theirs.
        if saved.as_ref() == Some(&steps) {
            return self.session.use_saved_dpi(key);
        }
        settings.change(&mouse.mouse.model(), profile).dpi = Some(steps);
        self.session.set_settings(revision, settings).map(drop)
    }

    fn face(&mut self) -> Result<Face> {
        let state = self.session.state()?;
        if self.settings.0 != state.revision {
            self.settings = self.session.settings()?;
        }
        let mut face = Face::default();
        let mut lines = 0..;
        let mut line = |menu: &mut Vec<Entry>| {
            menu.extend(lines.next().map(|n| Entry::new(Act::Line(n), "")));
        };
        for mouse in &state.mice {
            let is_low = mouse.link == Link::Connected && mouse.battery.is_some_and(|b| b.is_low());
            face.is_urgent |= is_low;
            let title = title(mouse);
            face.about += &format!("{title}\n");
            face.menu.push(Entry::new(Act::Mouse(mouse.key), title));
            face.menu.extend(speeds(mouse, &self.settings.1, &state));
            line(&mut face.menu);
        }
        face.menu.extend(profiles(&self.settings.1, &state));
        if state.plays_macro {
            let stop = Entry::new(Act::StopMacros, "Stop all macros");
            face.menu.push(stop);
        }
        let is_line = |entry: &Entry| matches!(entry.act, Act::Line(_));
        if face.menu.last().is_some_and(|entry| !is_line(entry)) {
            line(&mut face.menu);
        }
        face.menu.push(Entry::new(Act::Open, "Open Ratonera"));
        face.menu.push(Entry::new(Act::Quit, "Quit Ratonera"));
        if state.paused {
            face.about += "Paused";
        }
        face.about.truncate(face.about.trim_end().len());
        Ok(face)
    }
}

/// Name, battery, and whether it is there.
fn title(mouse: &MouseState) -> String {
    let link = match mouse.link {
        Link::Away => Some("Disconnected"),
        Link::NoPermission => Some("No permission"),
        Link::AsksFirst => Some("Not enabled"),
        Link::Connected => None,
    };
    let battery = mouse.battery.as_ref().map(charge);
    let about: Vec<_> = link.map(Into::into).into_iter().chain(battery).collect();
    match about.is_empty() {
        true => mouse.mouse.name.clone(),
        false => format!("{}: {}", mouse.mouse.name, about.join(", ")),
    }
}

fn charge(battery: &Battery) -> String {
    let much = match (battery.percent, battery.level) {
        (Some(percent), _) => format!("{percent}%"),
        (None, Some(BatteryLevel::Critical)) => "battery almost empty".into(),
        (None, Some(BatteryLevel::Low)) => "battery low".into(),
        (None, Some(BatteryLevel::Good)) => "battery good".into(),
        (None, Some(BatteryLevel::Full)) => "battery full".into(),
        (None, None) => "battery unknown".into(),
    };
    match (battery.charging, battery.is_low()) {
        (true, _) => much + ", charging",
        (_, true) if battery.percent.is_some() => much + ", low",
        _ => much,
    }
}

/// The steps that this mouse goes through in this profile.
fn steps(mouse: &MouseState, settings: &Settings, profile: &ProfileId) -> Option<DpiSettings> {
    let own = settings.mouse_profile(&mouse.mouse.model(), profile).dpi;
    own.or_else(|| mouse.own_dpi.clone())
}

/// `None` where a click could do nothing that anybody would notice.
fn speeds(mouse: &MouseState, settings: &Settings, state: &State) -> Option<Entry> {
    if mouse.link != Link::Connected {
        return None;
    }
    let (now, inside) = if mouse.mouse.capabilities.dpi.is_some() {
        let dpi = mouse.speed.dpi.filter(|_| !state.paused)?;
        let step = |step: &u16| {
            let entry = Entry::new(Act::Dpi(mouse.key, *step), step.to_string());
            entry.marked("radio", *step == dpi)
        };
        // Each value once: two lines of a menu cannot do the same.
        let steps = steps(mouse, settings, &state.profile.id)?.stages;
        let steps: BTreeSet<_> = steps.into_iter().collect();
        (dpi.to_string(), steps.iter().map(step).collect())
    } else {
        let speed = mouse.speed.desktop?;
        let names = [
            (-10, "Slow"),
            (-5, "-5"),
            (0, "Default"),
            (5, "+5"),
            (10, "Fast"),
        ];
        let name = names.iter().find(|(place, _)| *place == speed);
        let step = |(place, name): &(i8, &str)| {
            let entry = Entry::new(Act::DesktopSpeed(mouse.key, *place), *name);
            entry.marked("radio", *place == speed)
        };
        let now = name.map_or(format!("{speed:+}"), |(_, name)| (*name).into());
        (now, names.iter().map(step).collect())
    };
    Some(Entry {
        inside,
        ..Entry::new(
            Act::Speeds(mouse.key),
            match mouse.mouse.capabilities.dpi {
                Some(_) => format!("DPI: {now}"),
                None if mouse.speed.is_for_all => format!("Pointer speed, all mice: {now}"),
                None => format!("Pointer speed: {now}"),
            },
        )
    })
}

/// `None` while there is only one.
fn profiles(settings: &Settings, state: &State) -> Option<Entry> {
    let in_use = settings.profile(&state.profile.id)?;
    if settings.profiles.len() < 2 {
        return None;
    }
    let can_choose = settings.auto_switch && state.no_automatic_profiles.is_none();
    let by_itself = can_choose && state.profile.why != Why::ByHand;
    let choose = Entry::new(Act::Choose(None), "Automatic").marked("radio", by_itself);
    let each = settings.profiles.iter().map(|profile| {
        let act = Act::Choose(Some(profile.id.clone()));
        let is_it = !by_itself && profile.id == in_use.id;
        Entry::new(act, profile.name.clone()).marked("radio", is_it)
    });
    Some(Entry {
        inside: { can_choose.then_some(choose) }
            .into_iter()
            .chain(each)
            .collect(),
        ..Entry::new(Act::Profiles, format!("Profile: {}", in_use.name))
    })
}

fn lock(shown: &Mutex<Shown>) -> MutexGuard<'_, Shown> {
    shown.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shown {
    fn status(&self) -> &'static str {
        match self.face.is_urgent {
            true => "NeedsAttention",
            false => "Active",
        }
    }
}

struct Item(Arc<Mutex<Shown>>, Arc<dyn Fn(Act) + Send + Sync>);

/// Pictures by their size, which we have none of.
type Pixmaps = Vec<(i32, i32, Vec<u8>)>;

#[zbus::interface(name = "org.kde.StatusNotifierItem")]
impl Item {
    #[zbus(property(emits_changed_signal = "const"))]
    fn category(&self) -> &str {
        // KDE puts these further to the left than "Hardware", and lets nobody move them (reported:
        // bugs.kde.org/384782).
        "ApplicationStatus"
    }
    #[zbus(property(emits_changed_signal = "const"))]
    fn id(&self) -> &str {
        "ratonera"
    }
    #[zbus(property(emits_changed_signal = "const"))]
    fn title(&self) -> &str {
        "Ratonera"
    }
    #[zbus(property(emits_changed_signal = "false"))]
    fn status(&self) -> &str {
        lock(&self.0).status()
    }
    #[zbus(property(emits_changed_signal = "const"))]
    fn window_id(&self) -> i32 {
        0
    }
    #[zbus(property(emits_changed_signal = "const"))]
    fn icon_name(&self) -> &str {
        ICON
    }
    /// Of the icon naming specification of freedesktop.
    #[zbus(property(emits_changed_signal = "const"))]
    fn attention_icon_name(&self) -> &str {
        "battery-low"
    }
    #[zbus(property(emits_changed_signal = "false"))]
    fn tool_tip(&self) -> (String, Pixmaps, String, String) {
        let about = lock(&self.0).face.about.clone();
        (ICON.into(), vec![], "Ratonera".into(), about)
    }
    #[zbus(property(emits_changed_signal = "const"))]
    fn item_is_menu(&self) -> bool {
        false
    }
    #[zbus(property(emits_changed_signal = "const"))]
    fn menu(&self) -> ObjectPath<'_> {
        ObjectPath::from_static_str_unchecked(MENU)
    }

    fn provide_xdg_activation_token(&self, token: String) {
        lock(&self.0).token = Some(token).filter(|token| !token.is_empty());
    }
    fn activate(&self, _x: i32, _y: i32) {
        (self.1)(Act::Open);
    }
    fn secondary_activate(&self, _x: i32, _y: i32) {}
    fn scroll(&self, _delta: i32, _orientation: &str) {}
}

struct Menu(Arc<Mutex<Shown>>, Arc<dyn Fn(Act) + Send + Sync>);

#[zbus::interface(name = "com.canonical.dbusmenu")]
impl Menu {
    #[zbus(property(emits_changed_signal = "const"))]
    fn version(&self) -> u32 {
        3
    }
    #[zbus(property(emits_changed_signal = "const"))]
    fn status(&self) -> &str {
        "normal"
    }

    /// `_names`: the properties that the panel wants. More of them do no harm.
    fn get_layout(
        &self,
        parent: i32,
        depth: i32,
        _names: Vec<String>,
    ) -> zbus::fdo::Result<(u32, Layout)> {
        let shown = lock(&self.0);
        let layout = if parent == 0 {
            let own = [("children-display".to_owned(), owned("submenu".into()))];
            shown.layout(0, &shown.face.menu, own.into(), depth)
        } else {
            let entry = shown.entry(parent).ok_or_else(no_such_line)?;
            shown.layout(parent, &entry.inside, properties(entry), depth)
        };
        Ok((shown.revision, layout))
    }

    fn get_group_properties(&self, ids: Vec<i32>, _names: Vec<String>) -> Vec<(i32, Properties)> {
        let shown = lock(&self.0);
        let all = || (1..=shown.known.len() as i32).collect();
        let ids = if ids.is_empty() { all() } else { ids };
        ids.into_iter()
            .filter_map(|id| Some((id, properties(shown.entry(id)?))))
            .collect()
    }

    fn get_property(&self, id: i32, name: &str) -> zbus::fdo::Result<OwnedValue> {
        let mut all = lock(&self.0).entry(id).map(properties);
        let found = all.as_mut().and_then(|all| all.remove(name));
        found.ok_or_else(no_such_line)
    }

    fn event(&self, id: i32, what: &str, _data: Value<'_>, _time: u32) {
        let clicked = lock(&self.0).entry(id).map(|entry| entry.act.clone());
        if let Some(act) = clicked.filter(|_| what == "clicked") {
            (self.1)(act);
        }
    }

    fn event_group(&self, events: Vec<(i32, String, OwnedValue, u32)>) -> Vec<i32> {
        for (id, what, data, time) in events {
            self.event(id, &what, data.into(), time);
        }
        vec![]
    }

    /// Whether it has to be asked for again. We say so ourselves when it changes.
    fn about_to_show(&self, _id: i32) -> bool {
        false
    }

    fn about_to_show_group(&self, _ids: Vec<i32>) -> (Vec<i32>, Vec<i32>) {
        (vec![], vec![])
    }
}

fn no_such_line() -> zbus::fdo::Error {
    zbus::fdo::Error::InvalidArgs("there is no such line in the menu".into())
}
