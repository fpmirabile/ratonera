//! The programs that the service talks to on a desktop, made up from what agents/desktops.md and
//! the sources named there say about the real ones. On a private bus only.
use crate::PrivateBus;
use std::collections::{BTreeMap, HashMap};
use std::future::{Future, poll_fn};
use std::io::Read;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::runtime::Handle;
use tokio::sync::oneshot;
use zbus::connection::Builder;
use zbus::export::futures_core::Stream;
use zbus::object_server::Interface;
use zbus::zvariant::{OwnedFd, OwnedObjectPath, OwnedValue, Structure, Value};
use zbus::{Connection, interface};

/// One program with a name on a bus. It ends when this is dropped.
pub struct Program {
    pub bus: Connection,
    runtime: Handle,
    _end: oneshot::Sender<()>,
}

impl Program {
    pub fn start(bus: &PrivateBus) -> Self {
        Self::patient(bus, None)
    }

    /// Something of ours that waits this long for an answer. `None`: as long as the service does.
    pub fn patient(bus: &PrivateBus, patience: impl Into<Option<Duration>>) -> Self {
        let patience = patience.into();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let handle = runtime.handle().clone();
        let address = bus.socket().to_owned();
        let connect = async move {
            let builder = Builder::address(address.as_str())?;
            match patience {
                Some(patience) => builder.method_timeout(patience).build().await,
                None => builder.build().await,
            }
        };
        let bus = runtime.block_on(connect).unwrap();
        let (end, ended) = oneshot::channel();
        std::thread::spawn(move || drop(runtime.block_on(ended)));
        Program {
            bus,
            runtime: handle,
            _end: end,
        }
    }

    pub fn wait<T>(&self, what: impl Future<Output = T>) -> T {
        let what = async { tokio::time::timeout(Duration::from_secs(4), what).await };
        self.runtime.block_on(what).expect("no answer")
    }

    /// Something of ours that uses its connection.
    pub fn spawn(&self, task: impl Future<Output = ()> + Send + 'static) {
        self.runtime.spawn(task);
    }

    pub fn serves(self, path: &str, object: impl Interface) -> Self {
        self.serve(path, object);
        self
    }

    pub fn serve(&self, path: &str, object: impl Interface) {
        let served = self.wait(async { self.bus.object_server().at(path, object).await });
        assert!(served.unwrap(), "{path} is there already");
        // On a busy computer zbus begins to answer a moment later, and what comes before is lost.
        let (us, of) = (self.bus.unique_name().unwrap(), "org.freedesktop.DBus.Peer");
        let ping = || self.bus.call_method(Some(us), "/", Some(of), "Ping", &());
        let moment = Duration::from_millis(50);
        self.wait(async { while tokio::time::timeout(moment, ping()).await.is_err() {} });
    }

    pub fn has_the_name(self, name: &str) -> Self {
        self.wait(self.bus.request_name(name)).unwrap();
        self
    }

    pub fn call<B>(&self, to: &str, path: &str, of: &str, method: &str, body: &B)
    where
        B: serde::Serialize + zbus::zvariant::DynamicType,
    {
        self.wait(self.bus.call_method(Some(to), path, Some(of), method, body))
            .unwrap();
    }

    pub fn signal<B>(&self, path: &str, of: &str, name: &str, body: &B)
    where
        B: serde::Serialize + zbus::zvariant::DynamicType,
    {
        self.wait(self.bus.emit_signal(None::<&str>, path, of, name, body))
            .unwrap();
    }
}

/// It hangs for a while.
pub(crate) async fn while_it(hangs: impl Fn() -> bool) {
    while hangs() {
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
}

fn locked<T>(state: &Arc<Mutex<T>>) -> MutexGuard<'_, T> {
    state.lock().unwrap()
}

/// How this KWin is.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Works,
    /// The script has a mistake, so it says nothing.
    Mute,
    /// It hangs.
    NeverAnswers,
}

/// Survives a restart of KWin, like its settings of the devices.
#[derive(Default)]
pub struct Seat {
    front: [String; 3],
    /// To whom the script talks.
    script: Option<String>,
    /// How often it still says that a script is there which was unloaded.
    lingers: u32,
    pub unloaded: u32,
    pub devices: BTreeMap<String, Pointer>,
    /// What the devices call themselves, where a test says it.
    names: BTreeMap<String, String>,
    pub touchpads: BTreeMap<String, Touchpad>,
    /// Every one that somebody asked for, whatever came of it: device, property and value.
    pub writes: Vec<[String; 3]>,
    /// How often somebody read all of a touchpad or a mouse.
    pub looks: u32,
    /// Says nothing about them for so long.
    pub hangs: bool,
    /// The folder with its file. `None`: it writes none.
    pub settings: Option<PathBuf>,
}

impl Seat {
    /// As KConfig does it: a new file takes the place of the old one.
    fn save(&self) {
        if let Some(folder) = &self.settings {
            let new = folder.join("kcminputrc.AbCdEf");
            std::fs::write(&new, "[Libinput]\n").unwrap();
            std::fs::rename(new, folder.join("kcminputrc")).unwrap();
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Pointer {
    pub speed: f64,
    pub flat: bool,
    pub left_handed: bool,
}

/// As KWin has it for a touchpad. Sources: agents/touchpads.md.
#[derive(Debug, Clone, PartialEq)]
pub struct Touchpad {
    pub name: String,
    pub vendor: u32,
    pub product: u32,
    pub is_built_in: bool,
    pub is_on: bool,
    pub off_with_mouse: bool,
    pub speed: f64,
    pub natural_scroll: bool,
    pub scroll_factor: f64,
    /// 0: it cannot tap.
    pub fingers: i32,
    pub tap_to_click: bool,
    /// `None`: it cannot.
    pub ignore_while_typing: Option<bool>,
    /// The same.
    pub two_finger_right_click: Option<bool>,
    /// The other way to a right click.
    pub has_click_areas: bool,
    /// False: it says that all went well and changes nothing.
    pub takes_changes: bool,
}

impl Default for Touchpad {
    fn default() -> Self {
        Touchpad {
            name: "ABCD1234:00 1234:5678 Touchpad".into(),
            vendor: 0x1234,
            product: 0x5678,
            is_built_in: true,
            is_on: true,
            off_with_mouse: true,
            speed: 0.0,
            natural_scroll: false,
            scroll_factor: 1.0,
            fingers: 3,
            tap_to_click: true,
            ignore_while_typing: Some(true),
            two_finger_right_click: Some(false),
            has_click_areas: true,
            takes_changes: true,
        }
    }
}

pub struct KWin {
    program: Program,
    pub seat: Arc<Mutex<Seat>>,
}

struct Scripting(Kind, Arc<Mutex<Seat>>);

#[interface(name = "org.kde.kwin.Scripting")]
impl Scripting {
    #[zbus(name = "loadScript")]
    async fn load(&self, file: &str, plugin: &str) -> i32 {
        if self.0 == Kind::NeverAnswers {
            std::future::pending::<()>().await;
        }
        assert_eq!(plugin, "io.github.ratonera.focus");
        let mut seat = locked(&self.1);
        if seat.script.is_some() || seat.lingers > 0 {
            return -1;
        }
        let script = std::fs::read_to_string(file).unwrap();
        let to = script.split("callDBus(\"").nth(1).unwrap();
        seat.script = Some(to.split('"').next().unwrap().into());
        0
    }

    #[zbus(name = "isScriptLoaded")]
    async fn is_loaded(&self, _plugin: &str) -> bool {
        if self.0 == Kind::NeverAnswers {
            std::future::pending::<()>().await;
        }
        let mut seat = locked(&self.1);
        let lingers = seat.lingers > 0;
        seat.lingers = seat.lingers.saturating_sub(1);
        lingers || seat.script.is_some()
    }

    #[zbus(name = "unloadScript")]
    async fn unload(&self, _plugin: &str) -> bool {
        if self.0 == Kind::NeverAnswers {
            std::future::pending::<()>().await;
        }
        let mut seat = locked(&self.1);
        seat.unloaded += 1;
        let was_there = seat.script.take().is_some();
        seat.lingers = if was_there { 2 } else { 0 };
        was_there
    }

    #[zbus(name = "start")]
    async fn run(&self, #[zbus(connection)] bus: &Connection) {
        if self.0 == Kind::Works {
            say(bus, &self.1).await;
        }
    }
}

/// What the script does.
async fn say(bus: &Connection, seat: &Arc<Mutex<Seat>>) {
    let (to, front) = {
        let seat = locked(seat);
        (seat.script.clone(), seat.front.clone())
    };
    if let Some(to) = to {
        let of = "io.github.ratonera.Focus1";
        let [class, file, pid] = front;
        let flags = zbus::message::Flags::NoReplyExpected;
        let call = zbus::Message::method_call("/io/github/ratonera/Focus", "Focused")
            .and_then(|m| m.destination(to)?.interface(of)?.with_flags(flags))
            .and_then(|m| m.build(&(class, file, pid)));
        bus.send(&call.unwrap()).await.unwrap();
    }
}

struct Device(String, Arc<Mutex<Seat>>);

impl Device {
    fn change(&self, change: impl FnOnce(&mut Pointer)) {
        let mut seat = locked(&self.1);
        change(seat.devices.get_mut(&self.0).unwrap());
        seat.save();
    }

    fn now(&self) -> Pointer {
        locked(&self.1).devices[&self.0].clone()
    }
}

#[interface(name = "org.kde.KWin.InputDevice")]
impl Device {
    #[zbus(property, name = "name")]
    fn name(&self) -> String {
        let name = locked(&self.1).names.get(&self.0).cloned();
        name.unwrap_or_else(|| "Some mouse".into())
    }
    #[zbus(property, name = "supportsPointerAcceleration")]
    async fn supports(&self) -> bool {
        locked(&self.1).looks += 1;
        while_it(|| locked(&self.1).hangs).await;
        true
    }
    #[zbus(property, name = "pointerAcceleration")]
    fn speed(&self) -> f64 {
        self.now().speed
    }
    #[zbus(property, name = "pointerAcceleration")]
    fn set_speed(&self, speed: f64) {
        self.change(|p| p.speed = speed);
    }
    #[zbus(property, name = "pointerAccelerationProfileFlat")]
    fn flat(&self) -> bool {
        self.now().flat
    }
    #[zbus(property, name = "pointerAccelerationProfileFlat")]
    fn set_flat(&self, on: bool) {
        self.change(|p| p.flat = on);
    }
    #[zbus(property, name = "pointerAccelerationProfileAdaptive")]
    fn adaptive(&self) -> bool {
        !self.now().flat
    }
    #[zbus(property, name = "pointerAccelerationProfileAdaptive")]
    fn set_adaptive(&self, on: bool) {
        self.change(|p| p.flat = !on);
    }
    #[zbus(property, name = "leftHanded")]
    fn left_handed(&self) -> bool {
        self.now().left_handed
    }
    #[zbus(property, name = "leftHanded")]
    fn set_left_handed(&self, on: bool) {
        self.change(|p| p.left_handed = on);
    }
}

struct TouchpadDevice(String, Arc<Mutex<Seat>>);

impl TouchpadDevice {
    fn now(&self) -> Touchpad {
        locked(&self.1).touchpads[&self.0].clone()
    }

    fn write(&self, name: &str, value: impl ToString, change: impl FnOnce(&mut Touchpad)) {
        let mut seat = locked(&self.1);
        let written = [self.0.clone(), name.into(), value.to_string()];
        seat.writes.push(written);
        let touchpad = seat.touchpads.get_mut(&self.0).unwrap();
        if touchpad.takes_changes {
            change(touchpad);
            seat.save();
        }
    }
}

/// KWin never says that one of these has changed.
#[interface(name = "org.kde.KWin.InputDevice")]
impl TouchpadDevice {
    #[zbus(property(emits_changed_signal = "false"), name = "touchpad")]
    async fn is_touchpad(&self) -> bool {
        locked(&self.1).looks += 1;
        while_it(|| locked(&self.1).hangs).await;
        true
    }
    #[zbus(property(emits_changed_signal = "false"), name = "name")]
    fn name(&self) -> String {
        self.now().name
    }
    #[zbus(property(emits_changed_signal = "false"), name = "vendor")]
    fn vendor(&self) -> u32 {
        self.now().vendor
    }
    #[zbus(property(emits_changed_signal = "false"), name = "product")]
    fn product(&self) -> u32 {
        self.now().product
    }
    #[zbus(property(emits_changed_signal = "false"), name = "enabled")]
    fn is_on(&self) -> bool {
        self.now().is_on
    }
    #[zbus(property, name = "enabled")]
    fn set_is_on(&self, on: bool) {
        self.write("enabled", on, |t| t.is_on = on);
    }
    #[zbus(
        property(emits_changed_signal = "false"),
        name = "supportsDisableEventsOnExternalMouse"
    )]
    fn is_built_in(&self) -> bool {
        self.now().is_built_in
    }
    #[zbus(
        property(emits_changed_signal = "false"),
        name = "disableEventsOnExternalMouse"
    )]
    fn off_with_mouse(&self) -> bool {
        self.now().off_with_mouse
    }
    #[zbus(property, name = "disableEventsOnExternalMouse")]
    fn set_off_with_mouse(&self, on: bool) {
        self.write("disableEventsOnExternalMouse", on, |t| {
            t.off_with_mouse = on;
        });
    }
    #[zbus(
        property(emits_changed_signal = "false"),
        name = "supportsPointerAcceleration"
    )]
    fn supports_speed(&self) -> bool {
        true
    }
    #[zbus(property(emits_changed_signal = "false"), name = "pointerAcceleration")]
    fn speed(&self) -> f64 {
        self.now().speed
    }
    #[zbus(property, name = "pointerAcceleration")]
    fn set_speed(&self, speed: f64) {
        self.write("pointerAcceleration", speed, |t| t.speed = speed);
    }
    #[zbus(
        property(emits_changed_signal = "false"),
        name = "supportsNaturalScroll"
    )]
    fn supports_natural_scroll(&self) -> bool {
        true
    }
    #[zbus(property(emits_changed_signal = "false"), name = "naturalScroll")]
    fn natural_scroll(&self) -> bool {
        self.now().natural_scroll
    }
    #[zbus(property, name = "naturalScroll")]
    fn set_natural_scroll(&self, on: bool) {
        self.write("naturalScroll", on, |t| t.natural_scroll = on);
    }
    #[zbus(property(emits_changed_signal = "false"), name = "scrollFactor")]
    fn scroll_factor(&self) -> f64 {
        self.now().scroll_factor
    }
    #[zbus(property, name = "scrollFactor")]
    fn set_scroll_factor(&self, factor: f64) {
        self.write("scrollFactor", factor, |t| t.scroll_factor = factor);
    }
    #[zbus(property(emits_changed_signal = "false"), name = "tapFingerCount")]
    fn fingers(&self) -> i32 {
        self.now().fingers
    }
    #[zbus(property(emits_changed_signal = "false"), name = "tapToClick")]
    fn tap_to_click(&self) -> bool {
        self.now().tap_to_click
    }
    #[zbus(property, name = "tapToClick")]
    fn set_tap_to_click(&self, on: bool) {
        self.write("tapToClick", on, |t| {
            t.tap_to_click = on && t.fingers > 0;
        });
    }
    #[zbus(
        property(emits_changed_signal = "false"),
        name = "supportsDisableWhileTyping"
    )]
    fn supports_typing(&self) -> bool {
        self.now().ignore_while_typing.is_some()
    }
    #[zbus(property(emits_changed_signal = "false"), name = "disableWhileTyping")]
    fn typing(&self) -> bool {
        self.now().ignore_while_typing == Some(true)
    }
    #[zbus(property, name = "disableWhileTyping")]
    fn set_typing(&self, on: bool) {
        self.write("disableWhileTyping", on, |t| {
            t.ignore_while_typing = t.ignore_while_typing.map(|_| on);
        });
    }
    #[zbus(
        property(emits_changed_signal = "false"),
        name = "supportsClickMethodAreas"
    )]
    fn supports_click_areas(&self) -> bool {
        self.now().has_click_areas
    }
    #[zbus(
        property(emits_changed_signal = "false"),
        name = "supportsClickMethodClickfinger"
    )]
    fn supports_clickfinger(&self) -> bool {
        self.now().two_finger_right_click.is_some()
    }
    #[zbus(
        property(emits_changed_signal = "false"),
        name = "clickMethodClickfinger"
    )]
    fn clickfinger(&self) -> bool {
        self.now().two_finger_right_click == Some(true)
    }
    #[zbus(property, name = "clickMethodClickfinger")]
    fn set_clickfinger(&self, on: bool) {
        self.write("clickMethodClickfinger", on, |t| {
            t.two_finger_right_click = t.two_finger_right_click.map(|_| on);
        });
    }
}

const DEVICES: &str = "/org/kde/KWin/InputDevice";

impl KWin {
    pub fn start(bus: &PrivateBus, kind: Kind) -> Self {
        Self::with(bus, kind, Arc::default())
    }

    pub fn with(bus: &PrivateBus, kind: Kind, seat: Arc<Mutex<Seat>>) -> Self {
        let mut program = Program::start(bus).serves("/Scripting", Scripting(kind, seat.clone()));
        let devices: Vec<_> = locked(&seat).devices.keys().cloned().collect();
        for name in devices {
            let path = format!("{DEVICES}/{name}");
            program = program.serves(&path, Device(name, seat.clone()));
        }
        let touchpads: Vec<_> = locked(&seat).touchpads.keys().cloned().collect();
        for name in touchpads {
            let path = format!("{DEVICES}/{name}");
            program = program.serves(&path, TouchpadDevice(name, seat.clone()));
        }
        KWin {
            program: program.has_the_name("org.kde.KWin"),
            seat,
        }
    }

    /// It crashes, and is started again.
    pub fn restarts(self, bus: &PrivateBus) -> Self {
        let seat = self.seat.clone();
        locked(&seat).script = None;
        self.wait_until_gone();
        Self::with(bus, Kind::Works, seat)
    }

    fn wait_until_gone(self) {
        self.program.wait(self.program.bus.clone().close()).unwrap();
    }

    pub fn has_the_script(&self) -> bool {
        locked(&self.seat).script.is_some()
    }

    pub fn front(&self, class: &str, file: &str, pid: &str) {
        locked(&self.seat).front = [class, file, pid].map(str::to_owned);
        self.program.wait(say(&self.program.bus, &self.seat));
    }

    pub fn plug(&mut self, node: &str, name: &str, pointer: Pointer) {
        {
            let mut seat = locked(&self.seat);
            seat.devices.insert(node.into(), pointer);
            seat.names.insert(node.into(), name.into());
        }
        let object = Device(node.into(), self.seat.clone());
        self.program.serve(&format!("{DEVICES}/{node}"), object);
        let of = "org.kde.KWin.InputDeviceManager";
        self.program.signal(DEVICES, of, "deviceAdded", &node);
    }

    pub fn unplug(&mut self, node: &str) {
        // First what others can ask: a question can be on its way.
        let (path, bus) = (format!("{DEVICES}/{node}"), &self.program.bus);
        let removed = async { bus.object_server().remove::<Device, _>(path).await };
        assert!(self.program.wait(removed).unwrap());
        locked(&self.seat).devices.remove(node);
    }

    pub fn pointer(&self, name: &str) -> Pointer {
        locked(&self.seat).devices[name].clone()
    }

    pub fn plug_touchpad(&self, node: &str, touchpad: Touchpad) {
        locked(&self.seat).touchpads.insert(node.into(), touchpad);
        self.has_touchpad(node, true);
    }

    /// While another person uses the computer KWin has no devices. It keeps their settings.
    pub fn has_touchpad(&self, node: &str, is_there: bool) {
        let (path, bus) = (format!("{DEVICES}/{node}"), &self.program.bus);
        if is_there {
            let object = TouchpadDevice(node.into(), self.seat.clone());
            self.program.serve(&path, object);
        } else {
            let removed = async { bus.object_server().remove::<TouchpadDevice, _>(path).await };
            assert!(self.program.wait(removed).unwrap());
        }
        let name = if is_there {
            "deviceAdded"
        } else {
            "deviceRemoved"
        };
        let of = "org.kde.KWin.InputDeviceManager";
        self.program.signal(DEVICES, of, name, &node);
    }

    /// What the person changes in its page, or with the touchpad key. Nobody is told, but it is written
    /// into the file.
    pub fn touchpad(&self, node: &str, change: impl FnOnce(&mut Touchpad)) -> Touchpad {
        let mut seat = locked(&self.seat);
        let touchpad = seat.touchpads.get_mut(node).unwrap();
        let before = touchpad.clone();
        change(touchpad);
        let now = touchpad.clone();
        if now != before {
            seat.save();
        }
        now
    }

    /// The same for a mouse.
    pub fn change_pointer(&self, node: &str, change: impl FnOnce(&mut Pointer)) {
        let mut seat = locked(&self.seat);
        change(seat.devices.get_mut(node).unwrap());
        seat.save();
    }

    /// Everything that was written to touchpads, as `name value`.
    pub fn writes(&self) -> Vec<String> {
        let seat = locked(&self.seat);
        let writes = seat.writes.iter();
        writes
            .map(|[_, name, value]| format!("{name} {value}"))
            .collect()
    }
}

/// Whatever a test did.
impl Drop for KWin {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            assert_none_switches_off(&self.writes());
        }
    }
}

/// The main rule for touchpads: what is written about being on or off can only be "on".
pub fn assert_none_switches_off(writes: &[String]) {
    let harmless = [
        "pointerAcceleration",
        "naturalScroll",
        "scrollFactor",
        "tapToClick",
        "disableWhileTyping",
        "clickMethodClickfinger",
        "speed",
        "natural-scroll",
        "tap-to-click",
        "disable-while-typing",
        "click-method",
        "motion-acceleration",
        "two-finger-click",
    ];
    for write in writes {
        let name = write.split(' ').next().unwrap();
        let is_on = [
            "enabled true",
            "send-events 'enabled'",
            "touchpad-enabled true",
        ]
        .contains(&write.as_str());
        assert!(is_on || harmless.contains(&name), "{write}");
    }
}

/// What systemd was asked.
#[derive(Default)]
pub struct Asked {
    pub enabled: bool,
    /// Enabled only until the computer is started again.
    pub is_runtime: bool,
    /// This desktop never starts `graphical-session.target`.
    pub no_target: bool,
    /// Does what it was asked and takes its time to say so.
    pub is_slow: bool,
    /// The same for this one method.
    pub hangs_at: &'static str,
    /// Older than 250, so it does not know `ExitType`.
    pub is_old: bool,
    /// Each with what the program got, its own name first.
    pub started: Vec<Vec<String>>,
    /// What each found in its environment beside the usual.
    pub environments: Vec<Vec<String>>,
}

/// What systemd makes of one word of `ExecStart`. Source: `replace_env_argv` in
/// `src/basic/env-util.c`, and systemd.service(5), "Command lines".
fn expanded(word: &str) -> String {
    let is_variable = |c: char| c.is_ascii_alphabetic();
    if word
        .strip_prefix('$')
        .is_some_and(|w| w.starts_with(is_variable))
    {
        return "(a variable)".into();
    }
    let (mut text, mut rest) = (String::new(), word);
    while let Some((before, after)) = rest.split_once('$') {
        text += before;
        rest = after;
        if let Some(after) = after.strip_prefix('$') {
            text.push('$');
            rest = after;
        } else if let Some((_, after)) = after.strip_prefix('{').and_then(|w| w.split_once('}')) {
            text += "(a variable)";
            rest = after;
        } else {
            text.push('$');
        }
    }
    text + rest
}

pub struct Systemd {
    _program: Program,
    pub asked: Arc<Mutex<Asked>>,
}

struct Manager(Arc<Mutex<Asked>>);

type Changes = Vec<(String, String, String)>;
type Properties = Vec<(String, OwnedValue)>;

#[interface(name = "org.freedesktop.systemd1.Manager")]
impl Manager {
    async fn get_unit_file_state(&self, unit: &str) -> zbus::fdo::Result<&str> {
        while_it(|| locked(&self.0).hangs_at == "GetUnitFileState").await;
        assert_eq!(unit, "ratonerad.service");
        let asked = locked(&self.0);
        Ok(match (asked.enabled, asked.is_runtime) {
            (true, _) => "enabled",
            (false, true) => "enabled-runtime",
            (false, false) => "disabled",
        })
    }

    fn enable_unit_files(
        &self,
        units: Vec<String>,
        runtime: bool,
        _force: bool,
    ) -> (bool, Changes) {
        assert!(units == ["ratonerad.service"] && !runtime);
        locked(&self.0).enabled = true;
        (true, vec![])
    }

    fn disable_unit_files(&self, units: Vec<String>, runtime: bool) -> Changes {
        assert!(units == ["ratonerad.service"] && !runtime);
        locked(&self.0).enabled = false;
        vec![]
    }

    async fn reload(&self) {
        while_it(|| locked(&self.0).is_slow).await;
    }

    fn load_unit(&self, name: &str) -> OwnedObjectPath {
        assert_eq!(name, "graphical-session.target");
        OwnedObjectPath::try_from(TARGET).unwrap()
    }

    async fn start_transient_unit(
        &self,
        name: &str,
        mode: &str,
        properties: Properties,
        others: Vec<(String, Properties)>,
    ) -> zbus::fdo::Result<OwnedObjectPath> {
        assert!(name.starts_with("app-ratonera-") && name.ends_with(".service"));
        assert!(mode == "fail" && others.is_empty());
        let mut properties: HashMap<_, _> = properties.into_iter().collect();
        let is = |key: &str, value: &str| {
            properties.get(key).map(|v| v.downcast_ref::<&str>()) == Some(Ok(value))
        };
        if locked(&self.0).is_old {
            if properties.contains_key("ExitType") {
                let why = "Cannot set property ExitType, or unknown property.";
                return Err(zbus::fdo::Error::PropertyReadOnly(why.into()));
            }
            assert!(is("KillMode", "process"));
        } else {
            assert!(is("ExitType", "cgroup"));
        }
        let environment = properties.remove("Environment").map(Vec::try_from);
        let environment = environment.map_or(vec![], Result::unwrap);
        locked(&self.0).environments.push(environment);
        type Commands = Vec<(String, Vec<String>, bool)>;
        let mut commands = Commands::try_from(properties.remove("ExecStart").unwrap()).unwrap();
        let (file, line, _) = commands.remove(0);
        assert_eq!(file, line[0]);
        let line = line.iter().map(|word| expanded(word)).collect();
        locked(&self.0).started.push(line);
        while_it(|| locked(&self.0).hangs_at == "StartTransientUnit").await;
        Ok(OwnedObjectPath::try_from("/job/1").unwrap())
    }
}

const TARGET: &str = "/org/freedesktop/systemd1/unit/graphical_2dsession_2etarget";

struct Target(Arc<Mutex<Asked>>);

#[interface(name = "org.freedesktop.systemd1.Unit")]
impl Target {
    #[zbus(property)]
    fn active_state(&self) -> &str {
        if locked(&self.0).no_target {
            "inactive"
        } else {
            "active"
        }
    }
}

impl Systemd {
    pub fn start(bus: &PrivateBus) -> Self {
        let asked = Arc::<Mutex<Asked>>::default();
        let program = Program::start(bus)
            .serves("/org/freedesktop/systemd1", Manager(asked.clone()))
            .serves(TARGET, Target(asked.clone()))
            .has_the_name("org.freedesktop.systemd1");
        Systemd {
            _program: program,
            asked,
        }
    }
}

/// On a bus that stands for the one of the system.
pub struct Logind {
    program: Program,
    seat: Arc<Mutex<Login>>,
}

struct Login {
    /// The one with the desktop, by its number.
    display: Option<u8>,
    /// Of that one. Any other that is still there is neither.
    locked: bool,
    active: bool,
    hangs: bool,
    /// How often somebody asked for the session or a moment before sleep.
    asked: [u32; 2],
    /// Our ends of what `Inhibit` gave away.
    waits: Vec<UnixStream>,
}

struct LoginManager(Arc<Mutex<Login>>);

#[interface(name = "org.freedesktop.login1.Manager")]
impl LoginManager {
    async fn inhibit(&self, what: &str, _who: &str, _why: &str, mode: &str) -> OwnedFd {
        assert_eq!((what, mode), ("sleep", "delay"));
        locked(&self.0).asked[1] += 1;
        while_it(|| locked(&self.0).hangs).await;
        let (ours, theirs) = UnixStream::pair().unwrap();
        locked(&self.0).waits.push(ours);
        std::os::fd::OwnedFd::from(theirs).into()
    }
}

struct LoginUser(Arc<Mutex<Login>>);

#[interface(name = "org.freedesktop.login1.User")]
impl LoginUser {
    #[zbus(property)]
    async fn display(&self) -> (String, OwnedObjectPath) {
        locked(&self.0).asked[0] += 1;
        while_it(|| locked(&self.0).hangs).await;
        let (id, path) = match locked(&self.0).display {
            Some(n) => (n.to_string(), session(n)),
            None => (String::new(), "/".into()),
        };
        (id, OwnedObjectPath::try_from(path).unwrap())
    }
}

/// As logind names it: the first digit of a name is written as its code.
fn session(n: u8) -> String {
    format!("/org/freedesktop/login1/session/_3{n}")
}

struct LoginSession(u8, Arc<Mutex<Login>>);

#[interface(name = "org.freedesktop.login1.Session")]
impl LoginSession {
    #[zbus(property)]
    fn locked_hint(&self) -> bool {
        let login = locked(&self.1);
        login.display == Some(self.0) && login.locked
    }
    #[zbus(property)]
    fn active(&self) -> bool {
        let login = locked(&self.1);
        login.display == Some(self.0) && login.active
    }
}

impl Logind {
    /// With the session 3.
    pub fn start(bus: &PrivateBus) -> Self {
        let seat = Arc::new(Mutex::new(Login {
            display: Some(3),
            locked: false,
            active: true,
            hangs: false,
            asked: [0; 2],
            waits: vec![],
        }));
        let program = Program::start(bus)
            .serves("/org/freedesktop/login1", LoginManager(seat.clone()))
            .serves("/org/freedesktop/login1/user/self", LoginUser(seat.clone()))
            .serves(&session(3), LoginSession(3, seat.clone()))
            .has_the_name("org.freedesktop.login1");
        Logind { program, seat }
    }

    pub fn session(&self, is_locked: bool, active: bool) {
        let n = {
            let mut seat = locked(&self.seat);
            (seat.locked, seat.active) = (is_locked, active);
            seat.display.unwrap()
        };
        // Not all of what has changed is said: that is allowed.
        let changed: BTreeMap<&str, Value<'_>> = [("Active", active.into())].into();
        let body = ("org.freedesktop.login1.Session", changed, ["LockedHint"]);
        let of = "org.freedesktop.DBus.Properties";
        self.program
            .signal(&session(n), of, "PropertiesChanged", &body);
    }

    pub fn hangs(&self, on: bool) {
        locked(&self.seat).hangs = on;
    }

    pub fn asked(&self) -> [u32; 2] {
        locked(&self.seat).asked
    }

    /// The session with the desktop ends. The person's bus and programs may go on.
    pub fn logs_out(&self) {
        let n = locked(&self.seat).display.take().unwrap();
        let bus = &self.program.bus;
        let gone = async {
            bus.object_server()
                .remove::<LoginSession, _>(session(n))
                .await
        };
        assert!(self.program.wait(gone).unwrap());
        self.display_changed();
    }

    /// Unlocked and in front.
    pub fn logs_in(&self, n: u8) {
        let object = LoginSession(n, self.seat.clone());
        self.program.serve(&session(n), object);
        {
            let mut seat = locked(&self.seat);
            (seat.display, seat.locked, seat.active) = (Some(n), false, true);
        }
        self.display_changed();
    }

    /// Never said for `user/self`, where one can only ask. Source: `user_send_changed` in
    /// `src/login/logind-session.c` of systemd.
    fn display_changed(&self) {
        let nothing = BTreeMap::<&str, Value<'_>>::new();
        let body = ("org.freedesktop.login1.User", nothing, ["Display"]);
        let of = "org.freedesktop.DBus.Properties";
        let path = "/org/freedesktop/login1/user/_31000";
        self.program.signal(path, of, "PropertiesChanged", &body);
    }

    pub fn sleeps(&self, on: bool) {
        let of = "org.freedesktop.login1.Manager";
        let path = "/org/freedesktop/login1";
        self.program.signal(path, of, "PrepareForSleep", &on);
    }

    /// Whether the computer has to wait before it sleeps.
    pub fn is_held(&self) -> bool {
        let mut seat = locked(&self.seat);
        seat.waits.retain_mut(|end| {
            end.set_nonblocking(true).unwrap();
            !matches!(end.read(&mut [0]), Ok(0))
        });
        !seat.waits.is_empty()
    }
}

/// A panel with a tray. Shows the icon the way real ones do: by asking for it and for its menu.
pub struct Panel {
    program: Program,
    /// Who registered, as (its connection, the name that it gave).
    icons: Arc<Mutex<Vec<(String, String)>>>,
    /// It has the icon, and does not say so.
    pub hangs: Arc<AtomicBool>,
}

struct Watcher(Arc<Mutex<Vec<(String, String)>>>, Arc<AtomicBool>);

#[interface(name = "org.kde.StatusNotifierWatcher")]
impl Watcher {
    async fn register_status_notifier_item(
        &self,
        service: String,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) {
        let from = header.sender().unwrap().to_string();
        locked(&self.0).push((from, service));
        while_it(|| self.1.load(Ordering::Relaxed)).await;
    }
}

/// One line of the menu, with those below it.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub id: i32,
    /// Empty between two groups.
    pub label: String,
    pub is_on: Option<bool>,
    pub inside: Vec<Line>,
}

type Layout = (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>);

impl Line {
    fn from((id, mut properties, inside): Layout) -> Self {
        let label = properties.remove("label").map(String::try_from);
        let state = properties.remove("toggle-state").map(i32::try_from);
        let below = inside.into_iter();
        Line {
            id,
            label: label.map_or(String::new(), Result::unwrap),
            is_on: state.map(|on| on.unwrap() == 1),
            inside: below.map(|value| Line::from(layout(value))).collect(),
        }
    }

    pub fn find(&self, label: &str) -> Option<&Line> {
        let mut below = self.inside.iter();
        match self.label == label {
            true => Some(self),
            false => below.find_map(|line| line.find(label)),
        }
    }
}

fn layout(line: OwnedValue) -> Layout {
    let line = Structure::try_from(Value::from(line)).unwrap();
    let [id, properties, inside] = line.into_fields().try_into().unwrap();
    let id = id.try_into().unwrap();
    (
        id,
        properties.try_into().unwrap(),
        inside.try_into().unwrap(),
    )
}

const ICON: &str = "/StatusNotifierItem";

impl Panel {
    pub fn start(bus: &PrivateBus) -> Self {
        Self::start_with(bus, || {})
    }

    /// `other` happens just before anybody can find it.
    pub fn start_with(bus: &PrivateBus, other: impl FnOnce()) -> Self {
        let (icons, hangs) = (Arc::default(), Arc::<AtomicBool>::default());
        let watcher = Watcher(Arc::clone(&icons), hangs.clone());
        let program = Program::start(bus).serves("/StatusNotifierWatcher", watcher);
        other();
        Panel {
            program: program.has_the_name("org.kde.StatusNotifierWatcher"),
            icons,
            hangs,
        }
    }

    pub fn ends(self) {
        self.program.wait(self.program.bus.clone().close()).unwrap();
    }

    pub fn icons(&self) -> usize {
        locked(&self.icons).len()
    }

    fn ask<B>(&self, path: &str, of: &str, method: &str, body: &B) -> zbus::Message
    where
        B: serde::Serialize + zbus::zvariant::DynamicType,
    {
        let (_, name) = locked(&self.icons).last().unwrap().clone();
        let bus = &self.program.bus;
        let call = bus.call_method(Some(name.as_str()), path, Some(of), method, body);
        self.program.wait(call).unwrap()
    }

    pub fn property<T: TryFrom<OwnedValue>>(&self, name: &str) -> T {
        let of = ("org.kde.StatusNotifierItem", name);
        let answer = self.ask(ICON, "org.freedesktop.DBus.Properties", "Get", &of);
        let value: OwnedValue = answer.body().deserialize().unwrap();
        T::try_from(value).unwrap_or_else(|_| panic!("{name} has another type"))
    }

    fn of_the_menu<B>(&self, method: &str, body: &B) -> zbus::Message
    where
        B: serde::Serialize + zbus::zvariant::DynamicType,
    {
        let menu: OwnedObjectPath = self.property("Menu");
        self.ask(menu.as_str(), "com.canonical.dbusmenu", method, body)
    }

    pub fn menu(&self) -> Line {
        let none: &[&str] = &[];
        let answer = self.of_the_menu("GetLayout", &(0, -1, none));
        let (_, layout): (u32, Layout) = answer.body().deserialize().unwrap();
        Line::from(layout)
    }

    /// How many lines the panel gets when it asks for all that there are.
    pub fn lines(&self) -> usize {
        let none = (Vec::<i32>::new(), Vec::<String>::new());
        let answer = self.of_the_menu("GetGroupProperties", &none);
        let lines: Vec<(i32, HashMap<String, OwnedValue>)> = answer.body().deserialize().unwrap();
        lines.len()
    }

    pub fn click(&self, id: i32) {
        self.of_the_menu("Event", &(id, "clicked", Value::from(0), 0u32));
    }

    /// A click on the icon itself. On Wayland the panel sends a token first, as before a click on a
    /// line of the menu.
    pub fn activate(&self, token: Option<&str>) {
        if let Some(token) = token {
            self.gives(token);
        }
        self.ask(ICON, "org.kde.StatusNotifierItem", "Activate", &(0, 0));
    }

    pub fn gives(&self, token: &str) {
        let of = "org.kde.StatusNotifierItem";
        self.ask(ICON, of, "ProvideXdgActivationToken", &token);
    }

    /// The names of the signals from the icon and its menu, until there are none for a while.
    pub fn signals_after(&self, what: impl FnOnce()) -> Vec<String> {
        let (from, _) = locked(&self.icons).last().unwrap().clone();
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender(from)
            .unwrap()
            .build();
        let bus = &self.program.bus;
        let stream = zbus::MessageStream::for_match_rule(rule, bus, Some(64));
        let mut stream = self.program.wait(stream).unwrap();
        what();
        let mut names = vec![];
        self.program.wait(async {
            let quiet = Duration::from_millis(100);
            while let Ok(Some(signal)) = tokio::time::timeout(quiet, next(&mut stream)).await {
                names.push(signal.header().member().unwrap().to_string());
            }
            drop(stream);
        });
        names
    }
}

async fn next(stream: &mut zbus::MessageStream) -> Option<zbus::Message> {
    let next = poll_fn(|cx| Pin::new(&mut *stream).poll_next(cx)).await;
    next?.ok()
}

/// Shows what programs have to say, title and text.
pub struct Notifications {
    _program: Program,
    pub shown: Arc<Mutex<Vec<(String, String)>>>,
    moments: Arc<Mutex<Vec<(String, u32)>>>,
}

/// The second list is for those that nobody keeps.
struct Shows(
    Arc<Mutex<Vec<(String, String)>>>,
    Arc<Mutex<Vec<(String, u32)>>>,
);

#[interface(name = "org.freedesktop.Notifications")]
impl Shows {
    #[expect(clippy::too_many_arguments, reason = "the specification has them")]
    fn notify(
        &self,
        _program: String,
        replaces: u32,
        _icon: String,
        title: String,
        text: String,
        _actions: Vec<String>,
        hints: BTreeMap<String, OwnedValue>,
        time: i32,
    ) -> u32 {
        if hints.get("transient") == Some(&true.into()) && (1..3000).contains(&time) {
            locked(&self.1).push((title, replaces));
        } else {
            locked(&self.0).push((title, text));
        }
        1
    }
}

impl Notifications {
    pub fn start(bus: &PrivateBus) -> Self {
        let (shown, moments) = (Arc::default(), Arc::default());
        let shows = Shows(Arc::clone(&shown), Arc::clone(&moments));
        let program = Program::start(bus).serves("/org/freedesktop/Notifications", shows);
        Notifications {
            _program: program.has_the_name("org.freedesktop.Notifications"),
            shown,
            moments,
        }
    }

    /// What was there for a moment, and which message had to go for it.
    pub fn moments(&self) -> Vec<(String, u32)> {
        locked(&self.moments).clone()
    }
}

/// The display of Plasma for the volume and the like.
pub struct Osd {
    _program: Program,
    shown: Arc<Mutex<Vec<String>>>,
    asked: Arc<AtomicU32>,
    hangs: Arc<AtomicBool>,
}

struct OsdService(Arc<Mutex<Vec<String>>>, Arc<AtomicU32>, Arc<AtomicBool>);

#[interface(name = "org.kde.osdService")]
impl OsdService {
    #[zbus(name = "showText")]
    async fn show_text(&self, icon: String, text: String) {
        assert_eq!(icon, "input-mouse");
        self.1.fetch_add(1, Ordering::Relaxed);
        while_it(|| self.2.load(Ordering::Relaxed)).await;
        locked(&self.0).push(text);
    }
}

impl Osd {
    pub fn start(bus: &PrivateBus) -> Self {
        let (shown, asked, hangs) = (Arc::default(), Arc::default(), Arc::default());
        let service = OsdService(Arc::clone(&shown), Arc::clone(&asked), Arc::clone(&hangs));
        let program = Program::start(bus).serves("/org/kde/osdService", service);
        Osd {
            _program: program.has_the_name("org.kde.plasmashell"),
            shown,
            asked,
            hangs,
        }
    }

    pub fn shown(&self) -> Vec<String> {
        locked(&self.shown).clone()
    }

    pub fn asked(&self) -> u32 {
        self.asked.load(Ordering::Relaxed)
    }

    pub fn hangs(&self, on: bool) {
        self.hangs.store(on, Ordering::Relaxed);
    }
}
