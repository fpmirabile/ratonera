//! A host with simulated mice, for the tests and trials of the window. It keeps every promise of
//! the contract, and nothing in it is a device: what a mouse, a desktop and time would do, the
//! methods of [`FakeHost`] do.
#![expect(clippy::unwrap_used, reason = "only for tests and trials")]
use crate::*;
use ratonera_model::clock::{Clock, FakeClock, Time};
use ratonera_model::ipc::{Battery, TouchpadKey};
use ratonera_model::{
    Action, AllSettings, BTN_EXTRA, BTN_RIGHT, Bus as MouseBus, ButtonId, Buttons, Capabilities,
    Config, DeviceSpec, DpiSettings, LastStep, LastSteps, Lifetime, LightKind, Lights, Mouse,
    MouseId, MouseProfile, Path, ProfileId, Setting, SharedProfile, device,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard};

/// Clones are the same host.
#[derive(Clone)]
pub struct FakeHost(Arc<Mutex<Inner>>);

#[derive(Default)]
struct Inner {
    clock: FakeClock,
    settings: Settings,
    preview: Option<Preview>,
    /// Written into the file by hand, and nobody has looked since.
    in_the_file: Option<Settings>,
    /// The profile chosen by hand.
    by_hand: Option<ProfileId>,
    /// Which mouse a client watches.
    watching: BTreeMap<u32, MouseKey>,
    mice: BTreeMap<MouseKey, Simulated>,
    /// Models that are left alone although there are several profiles.
    given_back: BTreeSet<String>,
    last_mouse: u32,
    touchpads: BTreeMap<TouchpadKey, SimulatedTouchpad>,
    last_touchpad: u32,
    clients: BTreeMap<u32, Arc<Listener>>,
    last_client: u32,
    /// All that concerns no single device. Its mice and touchpads are not used.
    general: State,
    /// The person's device files for mice that are not here.
    files_of_others: Vec<DeviceSpec>,
    /// In front, latest first.
    recent: Vec<Program>,
    installed: Vec<Program>,
    /// See `FakeHost::presses`.
    presses: Vec<ButtonEvent>,
    /// See `FakeHost::macro_stops`.
    macro_stops: u32,
    /// See `FakeHost::touchpad_settings_opened`.
    touchpad_settings_opened: u32,
    is_stopped: bool,
    /// To be told when nothing is locked any more.
    news: Vec<(u32, Event)>,
}

struct Simulated {
    /// Without a file of the person's own.
    bare: Mouse,
    /// What follows from the settings is worked out when somebody asks.
    shown: MouseState,
    listening: Option<Listening>,
    /// Went down while somebody listened.
    kept: BTreeSet<ButtonId>,
    /// The DPI step that a button chose last in each profile.
    steps: LastSteps,
}

struct SimulatedTouchpad {
    shown: TouchpadState,
    /// What the desktop has. Of this only `is_on`, `off_with_mouse` and `now` count.
    desktop: TouchpadState,
    takes_changes: bool,
}

struct Preview {
    client: u32,
    settings: Settings,
    until: Time,
}

struct Listening {
    client: u32,
    until: Time,
    to: To,
}

#[derive(Clone, Copy, PartialEq)]
enum To {
    Record,
    /// `Session::find_buttons`: the left one first. `true` while it is down.
    FindLeft(bool),
    FindOthers,
}

const DOES_NOT_FIT: &str = "The settings do not fit this mouse.";

fn refused<T>(why: &str) -> Result<T> {
    Err(Error::Refused(why.into()))
}

fn temporary<T>(values: T) -> Setting<T> {
    Setting {
        values,
        lifetime: Lifetime::Temporary,
    }
}

/// A G502 X PLUS as its device file describes it, on the native path. Its lights are those of
/// agents/lights.md, section 4.
pub fn g502_x_plus() -> MouseState {
    let spec = device::named("g502-x-plus").expect("this device file is part of the program");
    let lights = Lights {
        effects: [
            LightKind::Off,
            LightKind::Static,
            LightKind::PerLed,
            LightKind::Breathing,
            LightKind::Cycle,
            LightKind::Wave,
            LightKind::Signature,
        ]
        .into(),
        each: spec.leds.iter().map(|led| led.id).collect(),
        idle_off_from_s: Some(60),
    };
    let id = MouseId {
        bus: MouseBus::Usb,
        vendor: 0x046d,
        product: 0xc547,
        child: Some(0x4099),
    };
    let ids = spec.buttons.iter().map(|b| b.id.clone());
    let buttons = Buttons {
        path: Path::Native,
        remappable: ids.filter(|id| *id != "left".into()).collect(),
    };
    let mouse = Mouse {
        id,
        name: spec.name.clone(),
        capabilities: Capabilities {
            buttons: Some(buttons),
            dpi: spec.dpi.map(|range| temporary(vec![range])),
            report_rates_hz: Some(temporary(spec.report_rates_hz.clone())),
            lights: Some(temporary(lights)),
        },
        spec: Some(spec),
    };
    MouseState {
        battery: Some(Battery {
            percent: Some(47),
            ..Battery::default()
        }),
        own_dpi: Some(DpiSettings {
            stages: vec![800, 1200, 1600, 2400, 3200],
            active: 1,
            shift: 400,
        }),
        report_rate_hz: Some(1000),
        ..connected(mouse)
    }
}

/// Five buttons and a wheel, by a maker nobody knows, on the generic path. The desktop can change
/// its speed.
pub fn any_brand() -> MouseState {
    let mouse = Mouse {
        id: MouseId {
            bus: MouseBus::Usb,
            vendor: 0x1234,
            product: 0x5678,
            child: None,
        },
        name: "Some mouse".into(),
        spec: None,
        capabilities: Capabilities {
            buttons: Some(Buttons {
                path: Path::Generic,
                remappable: (BTN_RIGHT..=BTN_EXTRA).map(ButtonId::Linux).collect(),
            }),
            ..Capabilities::default()
        },
    };
    let speed = Speed {
        desktop: Some(0),
        ..Speed::default()
    };
    MouseState {
        speed,
        ..connected(mouse)
    }
}

fn connected(mouse: Mouse) -> MouseState {
    MouseState {
        described_by: by_nobody_else(&mouse),
        rule: None,
        key: MouseKey(0),
        mouse,
        link: Link::Connected,
        battery: None,
        simulated: true,
        configured: false,
        in_use: None,
        own_profiles: false,
        unavailable: vec![],
        own_dpi: None,
        speed: Speed::default(),
        report_rate_hz: None,
        lighting: None,
        troubles: vec![],
    }
}

/// Its buttons by what they send.
fn without_file(mut mouse: Mouse) -> Mouse {
    let spec = mouse.spec.take();
    for button in mouse
        .capabilities
        .buttons
        .iter_mut()
        .flat_map(|b| &mut b.remappable)
    {
        let code = spec.as_ref().and_then(|s| s.button(button)?.code());
        *button = code.map_or(button.clone(), ButtonId::Linux);
    }
    mouse
}

fn with_file(mut mouse: Mouse, file: DeviceSpec) -> Mouse {
    mouse.name = file.name.clone();
    mouse.spec = Some(file);
    let mut buttons = mouse.capabilities.buttons.take();
    for button in buttons.iter_mut().flat_map(|b| &mut b.remappable) {
        *button = mouse.canonical(button);
    }
    mouse.capabilities.buttons = buttons;
    mouse
}

fn by_person(file: &DeviceSpec, replaces_ours: bool) -> DescribedBy {
    DescribedBy::Person {
        file: format!("/home/me/.config/ratonera/devices/{}.toml", file.id),
        replaces_ours,
    }
}

/// Without a file of the person.
fn by_nobody_else(bare: &Mouse) -> DescribedBy {
    match bare.spec {
        Some(_) => DescribedBy::Ratonera,
        None => DescribedBy::Nobody,
    }
}

/// The one of a laptop on KDE, which offers everything, with the values that KDE begins with.
pub fn kde_touchpad() -> TouchpadState {
    TouchpadState {
        key: TouchpadKey(0),
        which: WhichTouchpad::BuiltIn,
        name: "ABCD1234:00 1234:5678 Touchpad".into(),
        desktop: "KDE".into(),
        is_on: true,
        off_with_mouse: false,
        now: TouchpadSettings {
            speed: Some(0),
            natural_scroll: Some(false),
            scroll_speed: Some(4),
            tap_to_click: Some(true),
            ignore_while_typing: Some(true),
            two_finger_right_click: Some(false),
        },
        before: TouchpadSettings::default(),
        not_taken: false,
    }
}

/// All touchpads on GNOME, which has no scroll speed, with the values that GNOME begins with.
pub fn gnome_touchpads() -> TouchpadState {
    let kde = kde_touchpad();
    TouchpadState {
        which: WhichTouchpad::All,
        name: String::new(),
        desktop: "GNOME".into(),
        now: TouchpadSettings {
            natural_scroll: Some(true),
            scroll_speed: None,
            ..kde.now
        },
        ..kde
    }
}

impl FakeHost {
    /// No mice, no touchpad, two installed games, and a system that can start it. Nobody has used it
    /// before.
    pub fn new() -> Self {
        let game = |key: &str, name: &str| Program {
            key: key.into(),
            name: name.into(),
            recent: false,
        };
        FakeHost(Arc::new(Mutex::new(Inner {
            general: State {
                starts_with_system: Some(false),
                is_new: true,
                ..State::default()
            },
            installed: vec![
                game("steam_app_427520", "Factorio"),
                game("steam_app_367520", "Hollow Knight"),
            ],
            ..Inner::default()
        })))
    }

    /// `g502_x_plus` and `any_brand`.
    pub fn with_two_mice() -> Self {
        let host = Self::new();
        host.plug(g502_x_plus());
        host.plug(any_brand());
        host
    }

    pub fn plug(&self, mouse: MouseState) -> MouseKey {
        self.change(|inner| {
            inner.last_mouse += 1;
            let key = MouseKey(inner.last_mouse);
            let shown = MouseState { key, ..mouse };
            let bare = match shown.described_by {
                DescribedBy::Person { .. } => without_file(shown.mouse.clone()),
                _ => shown.mouse.clone(),
            };
            let mouse = Simulated {
                bare,
                shown,
                listening: None,
                kept: BTreeSet::new(),
                steps: LastSteps::new(),
            };
            inner.mice.insert(key, mouse);
            key
        })
    }

    pub fn unplug(&self, mouse: MouseKey) {
        self.change(|inner| {
            inner.stop_listening(mouse);
            inner.general.changed_speed = inner.changed_speed();
            inner.mice.remove(&mouse);
            inner.watching.retain(|_, watched| *watched != mouse);
        });
    }

    /// Sets what is shown about a mouse: link, battery, troubles and so on. What follows from the
    /// settings (`configured`, `in_use`, `lighting` and the DPI) cannot be set. `report_rate_hz` is
    /// the mouse's own.
    pub fn edit(&self, mouse: MouseKey, edit: impl FnOnce(&mut MouseState)) {
        self.change(|inner| {
            let Some(found) = inner.mice.get_mut(&mouse) else {
                return;
            };
            edit(&mut found.shown);
            if found.shown.link != Link::Connected {
                inner.stop_listening(mouse);
            }
        });
    }

    /// For example `kde_touchpad` or `gnome_touchpads`. Nobody has one without this.
    pub fn plug_touchpad(&self, touchpad: TouchpadState) -> TouchpadKey {
        self.change(|inner| {
            inner.last_touchpad += 1;
            let key = TouchpadKey(inner.last_touchpad);
            let shown = TouchpadState { key, ..touchpad };
            let touchpad = SimulatedTouchpad {
                desktop: shown.clone(),
                shown,
                takes_changes: true,
            };
            inner.touchpads.insert(key, touchpad);
            key
        })
    }

    pub fn unplug_touchpad(&self, touchpad: TouchpadKey) {
        self.change(|inner| inner.touchpads.remove(&touchpad));
    }

    /// The person changes `is_on`, `off_with_mouse` or `now` in the desktop or with a key. As on
    /// KDE, nobody hears of it before a client lets us look.
    pub fn change_in_desktop(&self, touchpad: TouchpadKey, edit: impl FnOnce(&mut TouchpadState)) {
        if let Some(found) = self.lock().touchpads.get_mut(&touchpad) {
            edit(&mut found.desktop);
        }
    }

    /// What the desktop really has, whatever a client is shown. `None`: no such touchpad.
    pub fn in_desktop(&self, touchpad: TouchpadKey) -> Option<TouchpadState> {
        let inner = self.lock();
        inner.touchpads.get(&touchpad).map(|t| t.desktop.clone())
    }

    /// Whether what we ask for has any effect from now on.
    pub fn takes_changes(&self, touchpad: TouchpadKey, takes: bool) {
        if let Some(found) = self.lock().touchpads.get_mut(&touchpad) {
            found.takes_changes = takes;
        }
    }

    /// How often `Fix::TouchpadSettings` was asked for. No page opens here.
    pub fn touchpad_settings_opened(&self) -> u32 {
        self.lock().touchpad_settings_opened
    }

    /// The same as `edit` for what concerns no single device.
    pub fn edit_general(&self, edit: impl FnOnce(&mut State)) {
        self.change(|inner| edit(&mut inner.general));
    }

    /// Somebody writes the settings file. As with the service, it counts once somebody asks for
    /// the settings, and `state` alone does not notice it.
    pub fn edit_file(&self, settings: Settings) {
        self.with(|inner| inner.in_the_file = Some(settings));
    }

    /// The person presses or releases a button. Of what it does, only the DPI steps and choosing a
    /// profile happen here.
    pub fn button(&self, key: MouseKey, button: &ButtonId, down: bool) {
        self.with(|inner| {
            let Some(found) = inner.mice.get_mut(&key) else {
                return;
            };
            let button = found.shown.mouse.canonical(button);
            let can = &found.shown.mouse.capabilities.buttons;
            let ours = can.iter().any(|b| b.remappable.contains(&button));
            let is_left = found.shown.mouse.is_left(&button);
            let event = ButtonEvent { button, down };
            if let Some(listening) = &mut found.listening
                && let To::FindLeft(was_down) = listening.to
            {
                if is_left && (down || was_down) {
                    listening.to = if down {
                        To::FindLeft(true)
                    } else {
                        To::FindOthers
                    };
                    listening.until = inner.clock.now() + LISTENING;
                    inner
                        .news
                        .push((listening.client, Event::Heard(event.clone())));
                }
                inner.does(key, event, ours);
                return;
            }
            let button = event.button.clone();
            let kept = match (&found.listening, down) {
                (Some(_), true) if ours => found.kept.insert(button.clone()),
                (_, true) => false,
                (_, false) => found.kept.remove(&button),
            };
            match &mut found.listening {
                Some(to) if kept => {
                    if to.to == To::FindOthers {
                        to.until = inner.clock.now() + LISTENING;
                    }
                    inner.news.push((to.client, Event::Heard(event)));
                }
                None if kept => {}
                _ => inner.does(key, event, ours),
            }
        });
    }

    /// The presses and releases since the last time that did what they always do or what the
    /// settings say, instead of being told to a client that listens.
    pub fn presses(&self) -> Vec<ButtonEvent> {
        self.with(|inner| std::mem::take(&mut inner.presses))
    }

    /// How often `Session::stop_macros` was called. No macro plays here.
    pub fn macro_stops(&self) -> u32 {
        self.lock().macro_stops
    }

    /// The person goes to another program.
    pub fn in_front(&self, key: &str, name: &str) {
        self.change(|inner| {
            let before = inner.asked_for();
            inner.recent.retain(|p| p.key != key);
            let program = Program {
                key: key.into(),
                name: name.into(),
                recent: true,
            };
            inner.recent.insert(0, program);
            if inner.asked_for() != before {
                inner.by_hand = None;
            }
        });
    }

    pub fn pass(&self, time: Duration) {
        self.change(|inner| {
            inner.clock.advance(time);
            let now = inner.clock.now();
            inner.preview.take_if(|p| p.until <= now);
            let mut over = vec![];
            for (key, mouse) in &mut inner.mice {
                if mouse.listening.as_ref().is_some_and(|l| l.until <= now) {
                    over.push(*key);
                }
            }
            over.into_iter().for_each(|key| inner.stop_listening(key));
        });
    }

    pub fn is_stopped(&self) -> bool {
        self.lock().is_stopped
    }

    /// After `Host::stop`. The settings are still there.
    pub fn start(&self) {
        self.change(|inner| inner.is_stopped = false);
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap()
    }

    fn with<T>(&self, act: impl FnOnce(&mut Inner) -> T) -> T {
        let mut inner = self.lock();
        let result = act(&mut inner);
        let news = std::mem::take(&mut inner.news);
        let clients = inner.clients.clone();
        drop(inner);
        for (client, event) in news {
            if let Some(tell) = clients.get(&client) {
                tell(event);
            }
        }
        result
    }

    fn change<T>(&self, act: impl FnOnce(&mut Inner) -> T) -> T {
        self.with(|inner| {
            let result = act(inner);
            inner.changed();
            result
        })
    }
}

impl Default for FakeHost {
    fn default() -> Self {
        Self::new()
    }
}

impl Host for FakeHost {
    fn connect(&self, listener: Listener) -> Box<dyn Session> {
        let mut inner = self.lock();
        inner.last_client += 1;
        let client = inner.last_client;
        inner.clients.insert(client, Arc::new(listener));
        Box::new(FakeSession {
            host: self.clone(),
            client,
        })
    }

    fn stop(&self) {
        self.with(|inner| {
            inner.is_stopped = true;
            inner.preview = None;
            inner.by_hand = None;
            inner.watching.clear();
            for mouse in inner.mice.values_mut() {
                mouse.listening = None;
            }
            let clients = inner.clients.keys();
            inner.news.extend(clients.map(|c| (*c, Event::Stopped)));
        });
    }
}

impl Inner {
    fn changed(&mut self) {
        if !self.is_stopped {
            let clients = self.clients.keys();
            self.news.extend(clients.map(|c| (*c, Event::Changed)));
        }
    }

    fn mouse(&mut self, key: MouseKey) -> Result<&mut Simulated> {
        self.mice.get_mut(&key).ok_or(Error::NoSuchMouse)
    }

    fn touchpad(&mut self, key: TouchpadKey) -> Result<&mut SimulatedTouchpad> {
        self.touchpads.get_mut(&key).ok_or(Error::NoSuchTouchpad)
    }

    fn stop_listening(&mut self, mouse: MouseKey) {
        let listening = self.mice.get_mut(&mouse).and_then(|m| m.listening.take());
        if let Some(Listening { client, .. }) = listening {
            self.news.push((client, Event::ListeningEnded));
        }
    }

    /// What is applied now.
    fn applied(&self) -> &Settings {
        let preview = self.preview.as_ref().map(|p| &p.settings);
        preview.unwrap_or(&self.settings)
    }

    /// Which profile the program in front asks for; `None` for the usual one.
    fn asked_for(&self) -> Option<ProfileId> {
        let key = self.recent.first()?.key.to_lowercase();
        let has = |p: &&SharedProfile| p.apps.iter().any(|a| a.to_lowercase() == key);
        let settings = Some(self.applied()).filter(|s| s.auto_switch)?;
        Some(settings.profiles.iter().find(has)?.id.clone())
    }

    fn profile(&self) -> ActiveProfile {
        let by_hand = self.by_hand.as_ref();
        let known = by_hand.filter(|id| self.applied().profile(id).is_some());
        if let Some(id) = known {
            let (id, why) = (id.clone(), Why::ByHand);
            return ActiveProfile { id, why };
        }
        let asked = self.asked_for().zip(self.recent.first());
        let asked = asked.map(|(id, front)| ActiveProfile {
            id,
            why: Why::Program(front.name.clone()),
        });
        asked.unwrap_or_default()
    }

    fn state(&self) -> State {
        let mut touchpads: Vec<_> = self.touchpads.values().map(|t| t.shown.clone()).collect();
        touchpads.sort_by_key(|t| t.which != WhichTouchpad::BuiltIn);
        let profile = self.profile();
        let show = |m: &Simulated| {
            let mouse = &m.shown.mouse;
            let is_used = !self.general.paused && !m.is_searched();
            let config = self.config_in(self.applied(), &m.shown).filter(|_| is_used);
            let path = mouse.capabilities.buttons.as_ref().map(|b| b.path);
            let has_profiles = path == Some(Path::Native) && mouse.has_profile_button();
            MouseState {
                configured: self.config_in(&self.settings, &m.shown).is_some(),
                own_profiles: config.is_none() && has_profiles,
                ..m.state(config.as_ref(), &profile.id)
            }
        };
        State {
            revision: Revision::of(&self.settings),
            mice: self.mice.values().map(show).collect(),
            profile,
            touchpads,
            changed_speed: self.changed_speed(),
            ..self.general.clone()
        }
    }

    /// With those of mice that are not there any more.
    fn changed_speed(&self) -> ChangedSpeed {
        let mice = self.mice.values().map(|m| m.shown.speed.changed());
        mice.fold(self.general.changed_speed, ChangedSpeed::max)
    }

    /// What it has to do by these settings.
    fn config_in(&self, settings: &Settings, state: &MouseState) -> Option<Config> {
        let (mouse, model) = (&state.mouse, state.mouse.model());
        let is_wrong = state.troubles.iter().any(|t| t.found == DOES_NOT_FIT);
        let is_free = is_wrong || self.given_back.contains(&model);
        let is_used = !is_free && settings.has_work_for(mouse);
        let anyway = is_used.then(|| settings.config_anyway(&model));
        settings.config_of(&model).or(anyway)
    }

    /// Its own buttons are used for something else, or could be.
    fn is_taken(&self, key: MouseKey) -> bool {
        let mouse = &self.mice[&key];
        let has_any = || {
            let config = self.config_in(self.applied(), &mouse.shown);
            config.is_some()
        };
        !self.general.paused && !mouse.is_searched() && has_any()
    }

    /// A press or release that nobody holds back. `ours`: it could be.
    fn does(&mut self, key: MouseKey, event: ButtonEvent, ours: bool) {
        if ours && self.sees(key, &event.button) {
            let watching = self.watching.iter();
            let watchers = watching.filter(|(_, watched)| **watched == key);
            let tell = |(c, _): (&u32, _)| (*c, Event::Pressed(event.clone()));
            self.news.extend(watchers.map(tell));
        }
        if event.down {
            self.act(key, &event.button);
        }
        self.presses.push(event);
    }

    /// On a mouse that is only looked at: those that Linux gets too.
    fn sees(&self, key: MouseKey, button: &ButtonId) -> bool {
        let mouse = &self.mice[&key].shown.mouse;
        let spec = mouse.spec.as_ref().and_then(|s| s.button(button));
        let code = match button {
            ButtonId::Linux(code) => Some(*code),
            ButtonId::Named(_) => spec.and_then(|b| b.code()),
        };
        self.is_taken(key) || code.is_some()
    }

    /// What the window has to follow.
    fn act(&mut self, key: MouseKey, button: &ButtonId) {
        let profile = self.profile().id;
        let mouse = &self.mice[&key].shown.mouse;
        let model = mouse.model();
        let is_taken = self.is_taken(key);
        let part = match is_taken {
            true => self.applied().mouse_profile(&model, &profile),
            false => MouseProfile::default(),
        };
        let mut set = part.buttons.iter();
        let action = set.find(|(id, _)| mouse.canonical(id) == *button);
        let action = match action.map(|(_, action)| action) {
            None | Some(Action::Default) => mouse.stock(button),
            Some(action) => action.clone(),
        };
        let ids: Vec<_> = { self.applied().profiles.iter() }
            .map(|p| p.id.clone())
            .collect();
        match action {
            Action::DpiUp | Action::DpiDown | Action::DpiCycle => {
                let found = self.mice.get_mut(&key).expect("looked up above");
                let own = found.shown.own_dpi.as_mut();
                let Some(dpi) = part.dpi.as_ref().or(own.as_deref()) else {
                    return;
                };
                let chosen = found.steps.get(&profile).filter(|_| is_taken);
                let chosen = chosen.and_then(|last| last.stage(part.dpi.as_ref(), Some(dpi)));
                let now = chosen.unwrap_or(dpi.active);
                let last = dpi.stages.len() - 1;
                let next = match action {
                    Action::DpiUp => (now + 1).min(last),
                    Action::DpiDown => now.saturating_sub(1),
                    _ if now == last => 0,
                    _ => now + 1,
                };
                match own {
                    Some(own) if !is_taken => own.active = next,
                    _ => {
                        let set = part.dpi.as_ref();
                        let last = LastStep {
                            stage: next,
                            dpi: dpi.stages[next],
                            instead_of: set.map(|set| set.stages[set.active]),
                        };
                        found.steps.insert(profile, last);
                    }
                }
            }
            Action::NextProfile if is_taken => {
                let now = ids.iter().position(|id| *id == profile).unwrap_or(0);
                self.by_hand = Some(ids[(now + 1) % ids.len()].clone());
            }
            Action::SelectProfile { id } if is_taken => self.by_hand = Some(id),
            _ => return,
        }
        self.changed();
    }

    /// After any change of them. A mouse that is no longer ours tells nobody its buttons.
    fn apply(&mut self) -> Revision {
        self.preview = None;
        let settings = &self.settings;
        let has_more = settings.profiles.len() > 1;
        self.given_back
            .retain(|model| has_more && settings.config_of(model).is_none());
        for mouse in self.mice.values_mut() {
            let model = mouse.shown.mouse.model();
            let is_used = settings.has_work_for(&mouse.shown.mouse);
            let is_used = is_used && !self.given_back.contains(&model);
            let is_used = is_used || settings.config_of(&model).is_some();
            mouse.steps.retain(|id, last| {
                let set = settings.mouse_profile(&model, id).dpi;
                is_used && settings.profile(id).is_some() && last.counts(set.as_ref())
            });
        }
        let is_searched = |m: &Simulated| m.is_searched() && !self.general.paused;
        let is_free = |m: &&Simulated| !self.is_taken(m.shown.key) && !is_searched(m);
        let free = self.mice.values().filter(is_free).map(|m| m.shown.key);
        for key in free.collect::<Vec<_>>() {
            self.stop_listening(key);
        }
        Revision::of(&self.settings)
    }

    /// Every mouse of this model. Its settings stay.
    fn describe(&mut self, key: MouseKey, by: DescribedBy, change: impl Fn(Mouse) -> Mouse) {
        let mouse = &self.mice[&key];
        let (id, old) = (mouse.bare.id, mouse.shown.mouse.model());
        if let Some(spec) = &mouse.shown.mouse.spec {
            self.settings.without_names(spec);
        }
        let new = change(mouse.bare.clone()).model();
        if let Some(part) = self.settings.mice.remove(&old) {
            self.settings.mice.insert(new, part);
        }
        self.give_file(id, by, change);
    }

    /// The same without the settings.
    fn give_file(&mut self, id: MouseId, by: DescribedBy, change: impl Fn(Mouse) -> Mouse) {
        let same = self.mice.values_mut().filter(|m| m.shown.mouse.id == id);
        let mut keys = vec![];
        for mouse in same {
            mouse.shown.mouse = change(mouse.bare.clone());
            mouse.shown.described_by = by.clone();
            keys.push(mouse.shown.key);
        }
        keys.into_iter().for_each(|key| self.stop_listening(key));
    }

    /// The person's own.
    fn files(&self) -> Vec<DeviceSpec> {
        let own = |m: &Simulated| m.own_file().ok().cloned();
        let mut files: Vec<_> = self.mice.values().filter_map(own).collect();
        // Two of one model have one file.
        files.dedup();
        files.extend(self.files_of_others.iter().cloned());
        files
    }

    fn bring_in(&mut self, all: AllSettings) {
        let before = std::mem::replace(&mut self.settings, all.settings);
        let mut others = all.own_files;
        let mice = self.mice.values();
        let bare: BTreeMap<_, _> = mice.map(|m| (m.bare.id, m.bare.clone())).collect();
        for (id, bare) in bare {
            let own = others.iter().position(|file| file.matches.accepts(&id));
            match own.map(|own| others.remove(own)) {
                Some(file) => {
                    let by = by_person(&file, bare.spec.is_some());
                    self.give_file(id, by, |bare| with_file(without_file(bare), file.clone()));
                }
                None => self.give_file(id, by_nobody_else(&bare), |bare| bare),
            }
        }
        self.files_of_others = others;
        for mouse in self.mice.values_mut() {
            let (model, shown) = (mouse.shown.mouse.model(), &mut mouse.shown);
            shown.troubles.retain(|t| t.found != DOES_NOT_FIT);
            if self.settings.check_mouse(&shown.mouse).is_err() {
                let last = before.mice.get(&model).cloned();
                self.settings.mice.remove(&model);
                self.settings.mice.extend(last.map(|part| (model, part)));
                shown.troubles.push(Trouble {
                    found: DOES_NOT_FIT.into(),
                    advice: "The last ones that worked are in use instead.".into(),
                    fix: None,
                });
            }
        }
        self.apply();
    }

    fn check(&self, settings: &Settings) -> Result<()> {
        let mice = self.mice.values().map(|m| &m.shown.mouse);
        let checked = settings.check_change(&self.settings, mice);
        checked.map_err(|problems| Error::Refused(problems.to_string()))
    }
}

impl Speed {
    fn changed(&self) -> ChangedSpeed {
        match self.desktop_before {
            None => ChangedSpeed::None,
            Some(_) if self.is_for_all => ChangedSpeed::OfAll,
            Some(_) => ChangedSpeed::OfSome,
        }
    }
}

impl Simulated {
    /// Somebody looks for its buttons, so its settings rest.
    fn is_searched(&self) -> bool {
        self.listening.as_ref().is_some_and(|l| l.to != To::Record)
    }

    /// The one that the desktop had for it.
    fn restore_speed(&mut self) {
        let speed = &mut self.shown.speed;
        speed.desktop = speed.desktop_before.take().or(speed.desktop);
    }

    fn listen(&mut self, client: u32, until: Time, to: To) -> Result<()> {
        self.is_free_for(client)?;
        self.listening = Some(Listening { client, until, to });
        Ok(())
    }

    fn is_free_for(&self, client: u32) -> Result<()> {
        match &self.listening {
            Some(l) if l.client != client => Err(Error::Busy),
            _ => Ok(()),
        }
    }

    fn may_be_described(&self) -> Result<()> {
        let buttons = self.shown.mouse.capabilities.buttons.as_ref();
        if self.shown.described_by == DescribedBy::Ratonera {
            return refused("Ratonera has a description of this mouse already.");
        }
        if matches!(self.shown.link, Link::AsksFirst | Link::NoPermission) {
            return refused("This mouse is not used yet.");
        }
        if buttons.is_some_and(|b| b.path == Path::Native) {
            return refused("The buttons of this mouse can only be described in its file.");
        }
        Ok(())
    }

    fn own_file(&self) -> Result<&DeviceSpec> {
        let is_own = matches!(self.shown.described_by, DescribedBy::Person { .. });
        let spec = self.shown.mouse.spec.as_ref().filter(|_| is_own);
        spec.ok_or_else(|| Error::Refused("You have not added this mouse.".into()))
    }

    /// `config` is what is applied to it now, if anything is.
    fn state(&self, config: Option<&Config>, profile: &ProfileId) -> MouseState {
        let mut state = MouseState {
            in_use: None,
            lighting: None,
            ..self.shown.clone()
        };
        let own = state.own_dpi.as_ref();
        state.speed.dpi = own.and_then(|d| d.stages.get(d.active).copied());
        let Some(config) = config else {
            return state;
        };
        let left_out = Trouble::lights_left_out(config, &state.mouse);
        state.troubles.extend(left_out);
        let Some(profile) = config.profile(profile) else {
            return state;
        };
        if let Some(dpi) = profile.dpi.as_ref().or(state.own_dpi.as_ref()) {
            let last = self.steps.get(&profile.id);
            let last = last.and_then(|last| last.stage(profile.dpi.as_ref(), Some(dpi)));
            state.speed.dpi = dpi.stages.get(last.unwrap_or(dpi.active)).copied();
        }
        state.report_rate_hz = profile.report_rate_hz.or(state.report_rate_hz);
        let lighting = profile.lighting.as_ref();
        let can = lighting.filter(|l| state.mouse.cannot_light(l).is_none());
        state.lighting = can.cloned();
        let layers = profile
            .buttons
            .values()
            .chain(profile.shift_buttons.values());
        let reassigned = layers.into_iter().any(|a| *a != Action::Default);
        let path = state.mouse.capabilities.buttons.as_ref().map(|b| b.path);
        let is_used = state.link == Link::Connected && (path == Some(Path::Native) || reassigned);
        state.in_use = path.filter(|_| is_used);
        state
    }
}

/// One setting gets another value. What we change is noted; what the person changes is theirs.
fn put<T: Copy + PartialEq>(
    now: &mut Option<T>,
    before: &mut Option<T>,
    value: Option<T>,
    by_us: bool,
) {
    if value.is_none() || value == *now {
        return;
    }
    *before = if by_us { before.or(*now) } else { None };
    *now = value;
    if *before == *now {
        *before = None;
    }
}

fn put_all(touchpad: &mut TouchpadState, values: TouchpadSettings, by_us: bool) {
    // Without `..`: whoever adds a setting has to think of it here.
    let TouchpadSettings {
        speed,
        natural_scroll,
        scroll_speed,
        tap_to_click,
        ignore_while_typing,
        two_finger_right_click,
    } = values;
    let (now, before) = (&mut touchpad.now, &mut touchpad.before);
    put(&mut now.speed, &mut before.speed, speed, by_us);
    put(
        &mut now.natural_scroll,
        &mut before.natural_scroll,
        natural_scroll,
        by_us,
    );
    put(
        &mut now.scroll_speed,
        &mut before.scroll_speed,
        scroll_speed,
        by_us,
    );
    put(
        &mut now.tap_to_click,
        &mut before.tap_to_click,
        tap_to_click,
        by_us,
    );
    put(
        &mut now.ignore_while_typing,
        &mut before.ignore_while_typing,
        ignore_while_typing,
        by_us,
    );
    put(
        &mut now.two_finger_right_click,
        &mut before.two_finger_right_click,
        two_finger_right_click,
        by_us,
    );
}

impl SimulatedTouchpad {
    /// Whether anything is different from what was shown.
    fn look(&mut self) -> bool {
        let last = self.shown.clone();
        self.shown.is_on = self.desktop.is_on;
        self.shown.off_with_mouse = self.desktop.off_with_mouse;
        put_all(&mut self.shown, self.desktop.now, false);
        self.shown != last
    }

    fn set(&mut self, wanted: TouchpadSettings) {
        self.look();
        let mut changed = self.shown.clone();
        put_all(&mut changed, wanted, true);
        changed.not_taken = false;
        if self.takes_changes {
            self.desktop.now = changed.now;
            self.shown = changed;
        } else {
            self.shown.not_taken = self.shown.now != changed.now;
        }
    }

    fn switch_on(&mut self) {
        self.look();
        self.desktop.is_on |= self.takes_changes;
        self.shown.is_on = self.desktop.is_on;
        self.shown.not_taken = !self.shown.is_on;
    }
}

struct FakeSession {
    host: FakeHost,
    client: u32,
}

impl FakeSession {
    fn act<T>(&self, act: impl FnOnce(&mut Inner) -> Result<T>) -> Result<T> {
        self.host.with(|inner| {
            if inner.is_stopped {
                return Err(Error::NotRunning);
            }
            act(inner)
        })
    }

    /// For what changes something if it succeeds.
    fn change<T>(&self, act: impl FnOnce(&mut Inner) -> Result<T>) -> Result<T> {
        self.act(|inner| {
            let result = act(inner)?;
            inner.changed();
            Ok(result)
        })
    }
}

impl Drop for FakeSession {
    fn drop(&mut self) {
        self.host.change(|inner| {
            inner.clients.remove(&self.client);
            inner.watching.remove(&self.client);
            inner.preview.take_if(|p| p.client == self.client);
            for mouse in inner.mice.values_mut() {
                mouse.listening.take_if(|l| l.client == self.client);
            }
        });
    }
}

impl Session for FakeSession {
    fn state(&self) -> Result<State> {
        self.act(|inner| Ok(inner.state()))
    }

    fn settings(&self) -> Result<(Revision, Settings)> {
        self.act(|inner| {
            if let Some(settings) = inner.in_the_file.take() {
                inner.settings = settings;
                inner.apply();
                inner.changed();
            }
            Ok((Revision::of(&inner.settings), inner.settings.clone()))
        })
    }

    fn set_settings(&self, based_on: Revision, settings: Settings) -> Result<Revision> {
        self.change(|inner| {
            if based_on != Revision::of(&inner.settings) {
                return Err(Error::Stale);
            }
            inner.check(&settings)?;
            inner.settings = settings;
            Ok(inner.apply())
        })
    }

    fn all_settings(&self) -> Result<AllSettings> {
        self.act(|inner| {
            Ok(AllSettings {
                settings: inner.settings.clone(),
                own_files: inner.files(),
            })
        })
    }

    fn bring_in(&self, all: AllSettings) -> Result<String> {
        self.change(|inner| {
            let checked = all.check();
            checked.map_err(|problems| Error::Refused(problems.to_string()))?;
            inner.bring_in(all);
            Ok("/home/me/.local/state/ratonera/backups/before.toml".into())
        })
    }

    fn use_saved_dpi(&self, mouse: MouseKey) -> Result<()> {
        self.change(|inner| {
            let profile = inner.profile().id;
            inner.mouse(mouse)?.steps.remove(&profile);
            Ok(())
        })
    }

    fn set_desktop_speed(&self, mouse: MouseKey, speed: i8) -> Result<()> {
        self.change(|inner| {
            let mouse = inner.mouse(mouse)?;
            if !DESKTOP_SPEED.contains(&speed) {
                return Err(Error::Refused("There is no such speed.".into()));
            }
            let shown = &mouse.shown.speed;
            if shown.desktop.is_none() {
                let why = "This desktop does not let us change the speed of this mouse.";
                return Err(Error::Refused(why.into()));
            }
            let all = shown.is_for_all;
            let key = mouse.shown.key;
            let mice = inner.mice.values_mut().map(|m| &mut m.shown);
            for mouse in mice.filter(|m| m.key == key || all && m.speed.is_for_all) {
                let shown = &mut mouse.speed;
                shown.desktop_before = shown.desktop_before.or(shown.desktop);
                shown.desktop = shown.desktop.and(Some(speed));
            }
            Ok(())
        })
    }

    fn preview(&self, settings: Settings) -> Result<()> {
        self.change(|inner| {
            let others = |p: &Preview| p.client != self.client;
            if inner.preview.as_ref().is_some_and(others) {
                return Err(Error::Busy);
            }
            if inner.general.paused {
                return Err(Error::Refused("Ratonera is paused.".into()));
            }
            inner.check(&settings)?;
            inner.preview = Some(Preview {
                client: self.client,
                settings,
                until: inner.clock.now() + PREVIEW,
            });
            Ok(())
        })
    }

    fn end_preview(&self) -> Result<()> {
        self.change(|inner| {
            inner.preview.take_if(|p| p.client == self.client);
            Ok(())
        })
    }

    fn watch(&self, mouse: MouseKey) -> Result<()> {
        self.act(|inner| {
            inner.mouse(mouse)?;
            inner.watching.insert(self.client, mouse);
            Ok(())
        })
    }

    fn end_watching(&self) -> Result<()> {
        self.act(|inner| {
            inner.watching.remove(&self.client);
            Ok(())
        })
    }

    fn listen(&self, mouse: MouseKey) -> Result<()> {
        self.act(|inner| {
            let until = inner.clock.now() + LISTENING;
            inner.mouse(mouse)?.is_free_for(self.client)?;
            let is_taken = inner.is_taken(mouse);
            let mouse = inner.mouse(mouse)?;
            if !is_taken {
                let why = "Ratonera does not hold the buttons of this mouse right now.";
                return Err(Error::Refused(why.into()));
            }
            if mouse.shown.link != Link::Connected {
                return Err(Error::Refused(
                    "The mouse does not answer right now.".into(),
                ));
            }
            mouse.listen(self.client, until, To::Record)
        })
    }

    fn find_buttons(&self, key: MouseKey) -> Result<()> {
        self.act(|inner| {
            let until = inner.clock.now() + LISTENING;
            let is_paused = inner.general.paused;
            let mouse = inner.mouse(key)?;
            mouse.may_be_described()?;
            let buttons = &mouse.shown.mouse.capabilities.buttons;
            if is_paused || mouse.shown.link != Link::Connected || buttons.is_none() {
                return refused("The mouse does not answer right now, or Ratonera is paused.");
            }
            mouse.listen(self.client, until, To::FindLeft(false))
        })
    }

    fn add_mouse(&self, key: MouseKey, description: Description) -> Result<()> {
        self.change(|inner| {
            let mouse = inner.mouse(key)?;
            mouse.may_be_described()?;
            let is_ours = mouse.bare.spec.is_some();
            let file = description.file(&mouse.shown.mouse);
            let file = file.map_err(|problems| Error::Refused(problems.to_string()))?;
            let by = by_person(&file, is_ours);
            inner.describe(key, by, |bare| with_file(bare, file.clone()));
            Ok(())
        })
    }

    fn forget_mouse(&self, key: MouseKey) -> Result<()> {
        self.change(|inner| {
            inner.mouse(key)?.own_file()?;
            let by = by_nobody_else(&inner.mouse(key)?.bare);
            inner.describe(key, by, |bare| bare);
            Ok(())
        })
    }

    fn share_mouse(&self, key: MouseKey) -> Result<SharedMouse> {
        self.act(|inner| {
            let file = inner.mouse(key)?.own_file()?.to_share();
            Ok(SharedMouse::of(&file))
        })
    }

    fn end_listening(&self, mouse: MouseKey) -> Result<()> {
        self.act(|inner| {
            let listening = &mut inner.mouse(mouse)?.listening;
            listening.take_if(|l| l.client == self.client);
            Ok(())
        })
    }

    fn choose_profile(&self, profile: Option<&ProfileId>) -> Result<()> {
        self.change(|inner| {
            if profile.is_some_and(|id| inner.settings.profile(id).is_none()) {
                return Err(Error::Refused("There is no such profile.".into()));
            }
            inner.by_hand = profile.cloned();
            Ok(())
        })
    }

    fn pause(&self) -> Result<()> {
        self.change(|inner| {
            inner.general.paused = true;
            inner.apply();
            Ok(())
        })
    }

    fn resume(&self) -> Result<()> {
        self.change(|inner| {
            inner.general.paused = false;
            Ok(())
        })
    }

    fn stop_macros(&self) -> Result<()> {
        self.act(|inner| {
            inner.macro_stops += 1;
            Ok(())
        })
    }

    fn programs(&self) -> Result<Vec<Program>> {
        self.act(|inner| {
            let recent = |p: &&Program| inner.recent.iter().any(|r| r.key == p.key);
            let others = inner.installed.iter().filter(|p| !recent(p));
            Ok(inner.recent.iter().chain(others).cloned().collect())
        })
    }

    fn start_with_system(&self, on: bool) -> Result<()> {
        self.change(|inner| {
            let State {
                starts_with_system,
                start_by_hand,
                is_new,
                ..
            } = &mut inner.general;
            let Some(starts) = starts_with_system else {
                let why = start_by_hand.as_ref().map(|by_hand| by_hand.why.clone());
                let why = why.unwrap_or_else(|| "There is no switch for it here.".into());
                return Err(Error::Refused(why));
            };
            *starts = on;
            *is_new = false;
            Ok(())
        })
    }

    /// What it repairs is repaired at once.
    fn fix(&self, fix: Fix) -> Result<()> {
        self.change(|inner| {
            match fix {
                Fix::GivePermission => {
                    let why = "This needs your password, which the service cannot ask for.";
                    return Err(Error::Refused(why.into()));
                }
                Fix::Reconnect(mouse) | Fix::UseWithKeys(mouse) => {
                    inner.stop_listening(mouse);
                    inner.mouse(mouse)?.shown.link = Link::Connected;
                }
                Fix::Close => {}
                Fix::AskForKey => inner.general.key_to_hold = KeyToHold::Unknown,
                Fix::TouchpadOn(touchpad) => inner.touchpad(touchpad)?.switch_on(),
                Fix::TouchpadSettings if inner.touchpads.is_empty() => {
                    let why = "There is no touchpad to open the settings of.";
                    return Err(Error::Refused(why.into()));
                }
                Fix::TouchpadSettings => inner.touchpad_settings_opened += 1,
                Fix::LookAgain => {
                    for mouse in inner.mice.values_mut() {
                        let link = &mut mouse.shown.link;
                        if matches!(link, Link::Away | Link::NoPermission) {
                            *link = Link::Connected;
                            // Solved from outside before anybody looks again.
                            let given = Some(Fix::GivePermission);
                            mouse.shown.troubles.retain(|t| t.fix != given);
                        }
                    }
                }
            }
            let mice = inner.mice.values_mut().map(|m| &mut m.shown.troubles);
            for troubles in mice.chain([&mut inner.general.troubles]) {
                troubles.retain(|t| t.fix != Some(fix));
            }
            Ok(())
        })
    }

    fn give_back(&self, mouse: MouseKey) -> Result<Revision> {
        self.change(|inner| {
            let shown = &inner.mouse(mouse)?.shown;
            let model = shown.mouse.model();
            // The one of all mice was not changed for a mouse whose page does not have it.
            let all = shown.speed.is_for_all && shown.speed.desktop.is_some();
            inner.stop_listening(mouse);
            inner.settings.mice.remove(&model);
            inner.given_back.insert(model.clone());
            let mice = inner.mice.values_mut();
            let same =
                mice.filter(|m| m.shown.mouse.model() == model || all && m.shown.speed.is_for_all);
            same.for_each(Simulated::restore_speed);
            Ok(inner.apply())
        })
    }

    fn give_back_all(&self) -> Result<Revision> {
        self.change(|inner| {
            inner.settings.mice.clear();
            let models = inner.mice.values().map(|m| m.shown.mouse.model());
            inner.given_back.extend(models.collect::<Vec<_>>());
            let keys: Vec<_> = inner.mice.keys().copied().collect();
            keys.into_iter().for_each(|key| inner.stop_listening(key));
            inner.mice.values_mut().for_each(Simulated::restore_speed);
            inner.general.changed_speed = ChangedSpeed::None;
            Ok(inner.apply())
        })
    }

    fn set_touchpad(&self, touchpad: TouchpadKey, wanted: TouchpadSettings) -> Result<()> {
        self.change(|inner| {
            let touchpad = inner.touchpad(touchpad)?;
            touchpad.shown.check(&wanted)?;
            touchpad.set(wanted);
            Ok(())
        })
    }

    fn look_at_desktop(&self) -> Result<()> {
        self.act(|inner| {
            let mut is_new = false;
            for touchpad in inner.touchpads.values_mut() {
                is_new |= touchpad.look();
            }
            if is_new {
                inner.changed();
            }
            Ok(())
        })
    }
}
