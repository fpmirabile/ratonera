//! KDE's window manager: which window is in front, the pointer settings of each mouse, and the
//! settings of touchpads.
//!
//! Only a script inside KWin knows the first. We load a small one, which calls us back, and unload
//! it at the end. Facts about KWin 6.8.4 with their sources: agents/desktops.md; input
//! devices: `src/backends/libinput/{connection,device}.{h,cpp}` of KWin.
use super::{Focus, FocusSource, Late, Place, Window, known, next, owner, owners, pause};
use crate::orders::touchpad::{self, Change, Found, Id, Model, Reading, Setting};
use ratonera_input::VIRTUAL_MOUSE;
use ratonera_ipc::WhichTouchpad;
use ratonera_model::ipc::MouseKey;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::time::{Instant, sleep, timeout, timeout_at};
use zbus::message::Header;
use zbus::proxy::MethodFlags;
use zbus::zvariant::{OwnedValue, Value};
use zbus::{Connection, MatchRule, MessageStream};

pub(super) const KWIN: &str = "org.kde.KWin";
const SCRIPTING: Place = Place {
    service: KWIN,
    path: "/Scripting",
    interface: "org.kde.kwin.Scripting",
};
/// What KWin knows our script by.
const PLUGIN: &str = "io.github.ratonera.focus";
const OUR_PATH: &str = "/io/github/ratonera/Focus";

/// It calls our unique name, which nobody else ever gets: a script that is left over from a crash
/// talks to nobody. Everything as text, because KWin drops an argument that is undefined, and with
/// it the whole call. The try: a window that is gone cannot be disconnected from.
const SCRIPT: &str = r#"let last = null;
function send() {
  const w = workspace.activeWindow;
  callDBus("@DEST@", "/io/github/ratonera/Focus", "io.github.ratonera.Focus1", "Focused",
           String(w?.resourceClass ?? ""), String(w?.desktopFileName ?? ""), String(w?.pid ?? ""));
}
workspace.windowActivated.connect(w => {
  try { last?.windowClassChanged.disconnect(send); } catch (e) {}
  last = w; w?.windowClassChanged.connect(send); send();
});
send();
"#;

/// Unloading takes KWin a moment, and until then it does not load the script again.
const UNLOADING: Duration = Duration::from_secs(1);
/// The script says at once which window is in front. A mistake in it says nothing at all.
pub const FIRST_WORD: Duration = Duration::from_secs(2);
/// KWin takes its name on the bus before it is ready for scripts.
pub const PATIENCE: Duration = Duration::from_secs(30);

enum Event {
    /// KWin has started, ended, or started again.
    Owner(Option<String>),
    /// From whom, and what.
    Focused(String, Option<Window>),
}

pub struct KWin {
    pub bus: Connection,
    /// Where the script is written to.
    pub folder: PathBuf,
    /// As the constants, except in a test.
    pub first_word: Duration,
    pub patience: Duration,
}

impl FocusSource for KWin {
    async fn run(self, tell: impl Fn(Focus) + Send + Sync + 'static) {
        let (events, mut arrived) = unbounded_channel();
        let object = Object(events.clone());
        let served = self.bus.object_server().at(OUR_PATH, object).await;
        let (Ok(_), Ok(mut changes)) = (served, owners(&self.bus, KWIN).await) else {
            return tell(Focus::NotHere);
        };
        let _ = events.send(Event::Owner(owner(&self.bus, KWIN).await));
        tokio::spawn(async move {
            while let Some(change) = next(&mut changes).await {
                if let Ok((_, _, now)) = change.body().deserialize::<(String, String, String)>() {
                    let now = Some(now).filter(|name| !name.is_empty());
                    let _ = events.send(Event::Owner(now));
                }
            }
        });
        // The KWin whose script we have, if it works.
        let mut kwin = None;
        let mut waiting = None;
        while let Some(event) = next_of(&mut waiting, &mut arrived).await {
            match event {
                Event::Owner(None) => {
                    // The profile stays as it is: KWin comes back in a moment.
                    kwin = None;
                    tell(Focus::NotHere);
                }
                Event::Owner(Some(name)) => {
                    if kwin.as_ref() != Some(&name) {
                        match self.load_patiently(&name, &mut arrived, &tell).await {
                            Ok(works) => {
                                tell(if works { Focus::Works } else { Focus::Silent });
                                kwin = Some(name);
                            }
                            Err(event) => waiting = event,
                        }
                    }
                }
                Event::Focused(from, window) => {
                    if kwin == Some(from) {
                        tell(Focus::Works);
                        tell(Focus::Front(window));
                    }
                }
            }
        }
    }
}

async fn next_of(
    waiting: &mut Option<Event>,
    arrived: &mut UnboundedReceiver<Event>,
) -> Option<Event> {
    match waiting.take() {
        Some(event) => Some(event),
        None => arrived.recv().await,
    }
}

impl KWin {
    /// False if the script has not said a word. Fails when this KWin is not there any more, with
    /// the event that says so if it has come already.
    async fn load_patiently(
        &self,
        kwin: &str,
        arrived: &mut UnboundedReceiver<Event>,
        tell: &(impl Fn(Focus) + Sync),
    ) -> Result<bool, Option<Event>> {
        let end = Instant::now() + self.patience;
        let mut pause = Duration::from_millis(100);
        loop {
            if self.load().await.is_ok() {
                let word = async {
                    loop {
                        match arrived.recv().await {
                            Some(Event::Focused(from, window)) if from == kwin => {
                                return Ok(window);
                            }
                            Some(Event::Focused(..)) => {}
                            // At the beginning the same one can be named twice.
                            Some(Event::Owner(Some(name))) if name == kwin => {}
                            gone => return Err(gone),
                        }
                    }
                };
                if let Ok(word) = timeout(self.first_word, word).await {
                    tell(Focus::Front(word?));
                    return Ok(true);
                }
            }
            if owner(&self.bus, KWIN).await.as_deref() != Some(kwin) {
                return Err(None);
            }
            if Instant::now() + pause >= end {
                return Ok(false);
            }
            sleep(pause).await;
            pause *= 2;
        }
    }

    async fn load(&self) -> zbus::Result<()> {
        let to = self.bus.unique_name().map(ToString::to_string);
        let script = SCRIPT.replace("@DEST@", &to.unwrap_or_default());
        let file = self.folder.join("focus.js");
        let written =
            std::fs::create_dir_all(&self.folder).and_then(|()| std::fs::write(&file, script));
        written.map_err(|e| zbus::Error::InputOutput(e.into()))?;
        let _: bool = SCRIPTING.call(&self.bus, "unloadScript", &PLUGIN).await?;
        let end = Instant::now() + UNLOADING;
        while SCRIPTING.call(&self.bus, "isScriptLoaded", &PLUGIN).await? {
            if Instant::now() >= end {
                break;
            }
            sleep(Duration::from_millis(20)).await;
        }
        let body = (file.to_string_lossy().into_owned(), PLUGIN);
        let id: i32 = SCRIPTING.call(&self.bus, "loadScript", &body).await?;
        if id < 0 {
            return Err(zbus::Error::Failure("KWin still has the script".into()));
        }
        // Not `run` of the script with this number: a number can belong to two of them.
        SCRIPTING.call(&self.bus, "start", &()).await
    }
}

/// At the end. Does nothing on another desktop, and does not wait for an answer.
pub async fn unload(bus: &Connection) {
    if let Ok(kwin) = SCRIPTING.proxy(bus).await {
        let flags = MethodFlags::NoReplyExpected | MethodFlags::NoAutoStart;
        let _: zbus::Result<Option<bool>> =
            kwin.call_with_flags("unloadScript", flags, &PLUGIN).await;
    }
}

struct Object(UnboundedSender<Event>);

/// Other programs of the person could call it too, so `run` looks at who did.
#[zbus::interface(name = "io.github.ratonera.Focus1")]
impl Object {
    fn focused(
        &self,
        class: String,
        desktop_file: String,
        pid: &str,
        #[zbus(header)] header: Header<'_>,
    ) {
        let window = Window {
            class,
            desktop_file,
            pid: pid.parse().ok(),
        };
        // KWin itself has windows without any of these, but no program does.
        let window = Some(window).filter(|w| *w != Window::default());
        if let Some(from) = header.sender() {
            let _ = self.0.send(Event::Focused(from.to_string(), window));
        }
    }
}

/// What the service wants from `Pointers`.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    /// All mice, each with the name of its input node, like `event5`.
    Mice(Vec<(MouseKey, String)>),
    /// The second is our virtual mouse in place of the first. Gives it the same settings, now and
    /// whenever one of them comes back. `None`: there is none any more.
    SameAs(String, Option<String>),
    /// From -1 to 1.
    Speed(MouseKey, f64),
    /// The person may have changed something in the settings of KDE.
    Look,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Speed {
    /// From -1 to 1. `None` when it cannot be changed.
    Is(MouseKey, Option<f64>),
    /// Whether the desktop can do it at all.
    CanChange(bool),
}

const DEVICES: Place = Place {
    service: KWIN,
    path: "/org/kde/KWin/InputDevice",
    interface: "org.kde.KWin.InputDeviceManager",
};
const DEVICE: &str = "org.kde.KWin.InputDevice";
const ACCELERATION: &str = "pointerAcceleration";
/// What the person feels. Switching one of the first two on switches the other off.
const SAME: &[&str] = &[
    "pointerAccelerationProfileFlat",
    "pointerAccelerationProfileAdaptive",
    ACCELERATION,
    "leftHanded",
    "middleEmulation",
    "naturalScroll",
    "scrollFactor",
    "scrollOnButtonDown",
    "scrollButton",
    "scrollButtonLock",
];

type Settings = HashMap<String, OwnedValue>;

/// The pointer settings that KWin keeps for each device.
pub struct Pointers {
    bus: Connection,
    mice: BTreeMap<MouseKey, String>,
    /// Real and virtual.
    twins: BTreeMap<String, String>,
    /// What a real one and its twin had the last time, by the real one. They can differ in what only
    /// one of them can do.
    seen: BTreeMap<String, [Settings; 2]>,
    is_here: bool,
    /// Real ones about which KWin was too slow to say anything: how often in a row, and when it is
    /// asked again.
    late: BTreeMap<String, (u32, Instant)>,
}

impl Pointers {
    /// For ever, or until `asked` or the bus is closed.
    pub async fn run(
        bus: Connection,
        mut asked: UnboundedReceiver<Ask>,
        tell: impl Fn(Speed) + Send + Sync + 'static,
    ) {
        let mut pointers = Pointers {
            bus: bus.clone(),
            mice: BTreeMap::new(),
            twins: BTreeMap::new(),
            seen: BTreeMap::new(),
            is_here: false,
            late: BTreeMap::new(),
        };
        // Everything in one queue: what we are asked, KWin that comes, and its devices that do.
        enum Event {
            Asked(Ask),
            Owner(bool),
            Added(String),
        }
        let (events, mut arrived) = unbounded_channel();
        let to = events.clone();
        tokio::spawn(async move {
            while let Some(ask) = asked.recv().await {
                let _ = to.send(Event::Asked(ask));
            }
        });
        let Ok(mut changes) = owners(&bus, KWIN).await else {
            return tell(Speed::CanChange(false));
        };
        let _ = events.send(Event::Owner(owner(&bus, KWIN).await.is_some()));
        let to = events.clone();
        tokio::spawn(async move {
            while let Some(change) = next(&mut changes).await {
                let now = change.body().deserialize::<(String, String, String)>();
                let _ = to.send(Event::Owner(now.is_ok_and(|(_, _, now)| !now.is_empty())));
            }
        });
        if let Ok(mut added) = added(&bus).await {
            tokio::spawn(async move {
                while let Some(message) = next(&mut added).await {
                    if let Ok(name) = message.body().deserialize::<String>() {
                        let _ = events.send(Event::Added(name));
                    }
                }
            });
        }
        loop {
            let late = pointers.late.iter().min_by_key(|(_, (_, at))| *at);
            let late = late.map(|(name, (_, at))| (name.clone(), *at));
            let event = match late {
                Some((name, at)) => match timeout_at(at, arrived.recv()).await {
                    Ok(event) => event,
                    Err(_) => {
                        pointers.look_at(&name, &tell).await;
                        continue;
                    }
                },
                None => arrived.recv().await,
            };
            let Some(event) = event else { return };
            match event {
                Event::Owner(is_here) => {
                    pointers.is_here = is_here;
                    pointers.seen.clear();
                    tell(Speed::CanChange(is_here));
                    pointers.look_at_all(&tell).await;
                }
                // It has what KWin remembers for it, which nobody has chosen just now.
                Event::Added(name) => {
                    pointers.seen.clear();
                    pointers.look_at(&name, &tell).await;
                }
                Event::Asked(Ask::Mice(mice)) => {
                    pointers.mice = mice.into_iter().collect();
                    let mice: Vec<_> = pointers.mice.values().collect();
                    let is_one = |real: &String, twin: &mut String| {
                        mice.contains(&real) && !mice.contains(&&*twin)
                    };
                    pointers.twins.retain(is_one);
                    pointers.look_at_all(&tell).await;
                }
                Event::Asked(Ask::SameAs(real, twin)) => {
                    pointers.twins.remove(&real);
                    pointers.seen.remove(&real);
                    if let Some(twin) = twin {
                        pointers.twins.insert(real.clone(), twin);
                        pointers.look_at(&real, &tell).await;
                    }
                }
                Event::Asked(Ask::Speed(key, speed)) => pointers.change(key, speed, &tell).await,
                Event::Asked(Ask::Look) => pointers.look_at_all(&tell).await,
            }
        }
    }

    async fn look_at_all(&mut self, tell: &(impl Fn(Speed) + Sync)) {
        let names: Vec<_> = self.mice.values().cloned().collect();
        for name in names {
            self.look_at(&name, tell).await;
        }
    }

    /// After a device came, by the name of either twin.
    async fn look_at(&mut self, name: &str, tell: &(impl Fn(Speed) + Sync)) {
        let mut twins = self.twins.iter();
        let twin = twins.find(|(real, twin)| *real == name || *twin == name);
        let real = twin.map_or(name, |(real, _)| real).to_owned();
        let twin = twin.map(|(_, twin)| twin.clone());
        let late = self.late.remove(&real).map_or(0, |(late, _)| late);
        let Some((&key, _)) = self.mice.iter().find(|(_, mouse)| **mouse == real) else {
            return;
        };
        match self.speed(&real, twin.as_deref()).await {
            Ok(speed) => tell(Speed::Is(key, speed)),
            Err(Late) => {
                let again = pause(&self.bus, late).map(|pause| Instant::now() + pause);
                self.late.extend(again.map(|at| (real, (late + 1, at))));
            }
        }
    }

    /// Of the real one, after both have the same settings: those of the real one, unless the person has
    /// changed only its twin. The settings of KDE list both.
    async fn speed(&mut self, real: &str, twin: Option<&str>) -> Result<Option<f64>, Late> {
        let Some(mut settings) = self.settings(real).await? else {
            return Ok(None);
        };
        if let Some(twin) = twin
            && let Some(mut ours) = self.ours(twin).await?
        {
            let only_ours =
                |[real, twin]: &[Settings; 2]| feels(real, &settings) && !feels(twin, &ours);
            if self.seen.get(real).is_some_and(only_ours) {
                self.copy(&ours, real, &settings).await?;
                settings = self.settings(real).await?.unwrap_or(settings);
            } else if self.copy(&settings, twin, &ours).await? {
                ours = self.ours(twin).await?.unwrap_or(ours);
            }
            self.seen.insert(real.into(), [settings.clone(), ours]);
        }
        Ok(speed(&settings))
    }

    async fn settings(&self, name: &str) -> Result<Option<Settings>, Late> {
        match self.is_here {
            true => known(settings(&self.bus, name).await),
            false => Ok(None),
        }
    }

    /// Of the virtual mouse. KWin may not know it yet. Then it says so when it does.
    async fn ours(&self, twin: &str) -> Result<Option<Settings>, Late> {
        // KWin may still have another device by this name, or have one again. It would keep our
        // settings for that one.
        let is_ours = |now: &Settings| {
            let name = now.get("name").and_then(|name| <&str>::try_from(name).ok());
            name.is_some_and(|name| name.starts_with(VIRTUAL_MOUSE))
        };
        Ok(self.settings(twin).await?.filter(is_ours))
    }

    /// `now` is what `to` has. Whether anything was different.
    async fn copy(&self, from: &Settings, to: &str, now: &Settings) -> Result<bool, Late> {
        let mut is_new = false;
        for name in SAME {
            let (Some(wanted), Some(has)) = (from.get(*name), now.get(*name)) else {
                continue;
            };
            let switches_off = name.contains("Profile") && **wanted == Value::from(false);
            if wanted != has && !switches_off {
                known(set(&self.bus, to, name, wanted).await)?;
                is_new = true;
            }
        }
        Ok(is_new)
    }

    async fn change(&mut self, key: MouseKey, speed: f64, tell: &(impl Fn(Speed) + Sync)) {
        let Some(name) = self.mice.get(&key).cloned() else {
            return;
        };
        let _ = set(&self.bus, &name, ACCELERATION, &speed.into()).await;
        // What it is now, whether that worked or not. The virtual mouse gets the same.
        self.look_at(&name, tell).await;
    }
}

/// Devices that KWin gets, by name.
pub(super) async fn added(bus: &Connection) -> zbus::Result<MessageStream> {
    let rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(KWIN)?
        .path(DEVICES.path)?
        .interface(DEVICES.interface)?
        .member("deviceAdded")?
        .build();
    MessageStream::for_match_rule(rule, bus, None).await
}

async fn settings(bus: &Connection, device: &str) -> zbus::Result<Settings> {
    let place = Place {
        interface: "org.freedesktop.DBus.Properties",
        path: &path(device),
        ..DEVICES
    };
    place.call(bus, "GetAll", &DEVICE).await
}

async fn set(bus: &Connection, device: &str, name: &str, to: &Value<'_>) -> zbus::Result<()> {
    let place = Place {
        interface: "org.freedesktop.DBus.Properties",
        path: &path(device),
        ..DEVICES
    };
    place.call(bus, "Set", &(DEVICE, name, to)).await
}

fn path(device: &str) -> String {
    format!("{}/{device}", DEVICES.path)
}

/// The same for the person.
fn feels(a: &Settings, b: &Settings) -> bool {
    SAME.iter().all(|name| a.get(*name) == b.get(*name))
}

fn speed(settings: &Settings) -> Option<f64> {
    let can = settings.get("supportsPointerAcceleration")?;
    let now = f64::try_from(settings.get(ACCELERATION)?).ok()?;
    bool::try_from(can).ok()?.then_some(now.clamp(-1.0, 1.0))
}

/// What KWin has for each setting. There is no `supports...` for the scroll speed and for tapping.
const TOUCHPAD: [(Setting, &str, &str); 6] = [
    (Setting::Speed, ACCELERATION, "supportsPointerAcceleration"),
    (
        Setting::NaturalScroll,
        "naturalScroll",
        "supportsNaturalScroll",
    ),
    (Setting::ScrollSpeed, "scrollFactor", "scrollFactor"),
    (Setting::TapToClick, "tapToClick", "tapFingerCount"),
    (
        Setting::IgnoreWhileTyping,
        "disableWhileTyping",
        "supportsDisableWhileTyping",
    ),
    (
        Setting::TwoFingerRightClick,
        "clickMethodClickfinger",
        "supportsClickMethodClickfinger",
    ),
];
/// The person's touchpad key changes it too, for good. Written in `switch_on` only.
const ENABLED: &str = "enabled";

/// Those of `found` that KWin has now. `None` if it does not answer.
pub(super) async fn read_touchpads(bus: &Connection, found: &[Found]) -> Option<Vec<Reading>> {
    let mut readings: Vec<Reading> = vec![];
    for touchpad in found {
        let Some(now) = touchpad_now(bus, touchpad).await.ok()? else {
            continue;
        };
        // KWin has one entry in its file for all of a model, so the settings of the first count for
        // all. But each of them can be off, until it is loaded again.
        match readings.iter_mut().find(|r| r.id == now.id) {
            Some(first) => first.is_on &= now.is_on,
            None => readings.push(now),
        }
    }
    Some(readings)
}

/// `None` if KWin does not have it, or has another device by its name.
async fn touchpad_now(bus: &Connection, touchpad: &Found) -> zbus::Result<Option<Reading>> {
    match settings(bus, &touchpad.event).await {
        Ok(settings) => Ok(reading(&settings, &touchpad.model)),
        Err(zbus::Error::MethodError(..)) => Ok(None),
        Err(e) => Err(e),
    }
}

fn reading(settings: &Settings, model: &Model) -> Option<Reading> {
    let is = |name| {
        let on = settings.get(name).and_then(|on| bool::try_from(on).ok());
        on == Some(true)
    };
    let is_id = |name, id: u16| {
        let has = settings.get(name).and_then(|id| u32::try_from(id).ok());
        has == Some(id.into())
    };
    let name = <&str>::try_from(settings.get("name")?).ok()?;
    let is_it = is("touchpad") && is_id("vendor", model.vendor) && is_id("product", model.product);
    if !is_it || name.trim() != model.name.trim() {
        return None;
    }
    let value = |name: &str| {
        let value = settings.get(name)?;
        let switch = || bool::try_from(value).ok().map(touchpad::Value::Switch);
        let number = f64::try_from(value).ok().filter(|n| n.is_finite());
        number.map(touchpad::Value::Number).or_else(switch)
    };
    let is_offered = |supports: &str| match settings.get(supports).map(|value| &**value) {
        Some(Value::Bool(can)) => *can,
        Some(Value::I32(fingers)) => *fingers > 0,
        other => other.is_some(),
    };
    // Switched off it becomes `clickMethodAreas`. A touchpad without them, as those of Apple, always
    // has two fingers. Sources: `Device::setClickMethod` in `device.cpp`, and
    // `src/evdev-mt-touchpad-buttons.c` of libinput 1.33.1.
    let can_change =
        |setting| setting != Setting::TwoFingerRightClick || is("supportsClickMethodAreas");
    let is_built_in = is("supportsDisableEventsOnExternalMouse");
    Some(Reading {
        id: Some(model.clone()),
        // Source: `tp_init_sendevents` in `src/evdev-mt-touchpad.c` of libinput 1.33.1.
        which: if is_built_in {
            WhichTouchpad::BuiltIn
        } else {
            WhichTouchpad::External
        },
        is_on: is(ENABLED),
        off_with_mouse: is_built_in && is("disableEventsOnExternalMouse"),
        values: { TOUCHPAD.iter() }
            .filter(|(setting, _, supports)| is_offered(supports) && can_change(*setting))
            .filter_map(|(setting, name, _)| Some((*setting, value(name)?)))
            .collect(),
    })
}

/// On those of this model that need it.
async fn set_touchpads(
    bus: &Connection,
    found: &[Found],
    id: &Id,
    (name, to): (&str, Value<'_>),
    needs_it: impl Fn(&Reading) -> bool,
) {
    let ours = found.iter().filter(|t| id.as_ref() == Some(&t.model));
    for touchpad in ours {
        // Its number may belong to another device by now.
        if let Ok(Some(now)) = touchpad_now(bus, touchpad).await
            && needs_it(&now)
        {
            let _ = set(bus, &touchpad.event, name, &to).await;
        }
    }
}

pub(super) async fn write_touchpad(bus: &Connection, found: &[Found], change: &Change) {
    let to = match change.to {
        touchpad::Value::Switch(on) => Value::from(on),
        touchpad::Value::Number(number) => Value::from(number),
        // Of other desktops.
        touchpad::Value::Clicks(_) => return,
    };
    if let Some((_, name, _)) = TOUCHPAD.iter().find(|(s, ..)| *s == change.setting) {
        set_touchpads(bus, found, &change.id, (name, to), |_| true).await;
    }
}

pub(super) async fn switch_on(bus: &Connection, found: &[Found], id: &Id) {
    let on = (ENABLED, true.into());
    set_touchpads(bus, found, id, on, |now| !now.is_on).await;
}
