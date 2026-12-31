//! What every host has to do, as tests. Whoever writes one makes a [`World`] of it and runs
//! [`contract_tests!`](crate::contract_tests) in its tests:
//!
//! ```text
//! mod contract {
//!     ratonera_ipc::contract_tests!(super::SimulatedService::new());
//! }
//! ```
#![expect(clippy::unwrap_used, reason = "these are tests")]
use crate::*;
use ratonera_model::ipc::TouchpadKey;
use ratonera_model::{
    Action, AllSettings, BTN_LEFT, BTN_RIGHT, ButtonId, DESKTOP, DescribedButton, DeviceSpec,
    DpiSettings, LightEffect, LightKind, Lighting, MouseProfile, Path, Rgb, SharedProfile,
};
use std::cell::RefCell;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};

/// A host, and what goes on around it. It begins without settings, with two mice of different models
/// that are `Connected`, and with the program "desktop" in front, which no profile knows:
/// - one on the native path, with a DPI and a polling rate that can change with a profile, and with a
///   battery. Its own DPI steps are several, and it has a button `dpi_up` for them, and another for
///   the next profile (`Factory::NextProfile`). Lights only if the service can change them;
/// - one on the generic path, whose speed the desktop can change.
///
/// There is no touchpad, except in a [`TouchpadWorld`].
///
/// Whatever happens may take effect a moment later: the tests wait for it.
pub trait World {
    fn connect(&self, listener: Listener) -> Box<dyn Session>;

    /// The hand on the mouse.
    fn button(&self, mouse: MouseKey, button: &ButtonId, down: bool);

    /// Whether a press or release did anything since the last time, reassigned or not. Not one
    /// that was told to a client.
    fn has_acted(&self) -> bool;

    /// Off, or on again.
    fn switch(&self, mouse: MouseKey, on: bool);

    /// How full it is now, for the mouse on the native path.
    fn battery(&self, mouse: MouseKey, percent: u8, charging: bool);

    /// Another program gets the focus. `key` is what `Profile::apps` has.
    fn in_front(&self, key: &str, name: &str);

    /// Lets time pass, without waiting for it.
    fn pass(&self, time: Duration);
}

/// With a touchpad beside the two mice: one entry in `State::touchpads`, which is on, not changed by
/// us, and has `off_with_mouse` set if its desktop has that. It offers everything that its desktop has.
pub trait TouchpadWorld: World {
    /// The person changes this in the desktop's own page. `None` leaves a setting alone.
    fn change_in_desktop(&self, touchpad: TouchpadKey, settings: TouchpadSettings);

    /// The person presses the key that switches it off or on.
    fn switch_touchpad(&self, touchpad: TouchpadKey, on: bool);

    /// Whether the desktop has it on, asked there and not in the service.
    fn is_touchpad_on(&self, touchpad: TouchpadKey) -> bool;

    /// From now on the desktop leaves everything as it is when asked to change it, and says that
    /// all went well; or it does what it is asked again.
    fn takes_changes(&self, touchpad: TouchpadKey, takes: bool);

    /// Whether the desktop can do without a touchpad while a mouse is connected. Then it is set so.
    fn has_off_with_mouse(&self) -> bool {
        true
    }
}

/// The desktop has one pointer speed for all mice, which it can change.
pub trait OneSpeedWorld: World {
    fn unplug(&self, mouse: MouseKey);
}

/// Only so long when something is broken.
const PATIENCE: Duration = Duration::from_secs(4);

/// A client that keeps what it is told.
pub struct Watcher {
    session: Box<dyn Session>,
    events: Receiver<Event>,
    /// Arrived while waiting for something else. Without `Changed`.
    kept: RefCell<Vec<Event>>,
}

impl std::ops::Deref for Watcher {
    type Target = dyn Session;

    fn deref(&self) -> &Self::Target {
        self.session.as_ref()
    }
}

impl Watcher {
    pub fn new(connect: impl FnOnce(Listener) -> Box<dyn Session>) -> Self {
        let (tell, events) = channel();
        let session = connect(Box::new(move |event| drop(tell.send(event))));
        Watcher {
            session,
            events,
            kept: RefCell::default(),
        }
    }

    /// Looks at the state, and again only when told that it changed.
    pub fn until(&self, what: &str, is_so: impl Fn(&State) -> bool) -> State {
        loop {
            let state = self.state().unwrap();
            if is_so(&state) {
                return state;
            }
            loop {
                match self.events.recv_timeout(PATIENCE) {
                    Ok(Event::Changed) => break,
                    Ok(other) => self.kept.borrow_mut().push(other),
                    Err(_) => panic!("never happened, or nobody said so: {what}\n{state:#?}"),
                }
            }
        }
    }

    pub fn until_mouse(
        &self,
        key: MouseKey,
        what: &str,
        is_so: impl Fn(&MouseState) -> bool,
    ) -> MouseState {
        let has = |s: &State| s.mice.iter().any(|m| m.key == key && is_so(m));
        let state = self.until(what, has);
        state.mice.into_iter().find(|m| m.key == key).unwrap()
    }

    /// The only touchpad there is.
    fn until_touchpad(&self, what: &str, is_so: impl Fn(&TouchpadState) -> bool) -> TouchpadState {
        let has = |s: &State| s.touchpads.len() == 1 && is_so(&s.touchpads[0]);
        self.until(what, has).touchpads.remove(0)
    }

    /// Whether `Changed` has arrived since the last time. Asks for the state, so the next change is
    /// told again.
    fn was_told(&self) -> bool {
        // What was sent before the answer to this has arrived with it.
        self.state().unwrap();
        let mut was_told = false;
        while let Ok(event) = self.events.try_recv() {
            match event {
                Event::Changed => was_told = true,
                other => self.kept.borrow_mut().push(other),
            }
        }
        was_told
    }

    /// The next event that is not `Changed`.
    pub fn event(&self) -> Event {
        if !self.kept.borrow().is_empty() {
            return self.kept.borrow_mut().remove(0);
        }
        loop {
            match self.events.recv_timeout(PATIENCE) {
                Ok(Event::Changed) => {}
                Ok(event) => return event,
                Err(e) => panic!("no event: {e}"),
            }
        }
    }

    /// Fails if something other than `Changed` has arrived.
    pub fn heard_nothing(&self) {
        // What was sent before the answer to this has arrived with it.
        let _ = self.state();
        loop {
            match self.events.recv_timeout(Duration::ZERO) {
                Ok(Event::Changed) => {}
                Ok(event) => self.kept.borrow_mut().push(event),
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => break,
            }
        }
        assert_eq!(*self.kept.borrow(), []);
    }

    fn mouse(&self, path: Path) -> MouseState {
        let state = self.state().unwrap();
        let is_it = |m: &MouseState| {
            let buttons = m.mouse.capabilities.buttons.as_ref();
            buttons.is_some_and(|b| b.path == path)
        };
        state.mice.into_iter().find(is_it).expect("both are there")
    }

    fn model(&self, key: MouseKey) -> String {
        let state = self.state().unwrap();
        let mouse = state.mice.iter().find(|m| m.key == key);
        mouse.expect("it is connected").mouse.model()
    }

    /// Those of now, after this change.
    fn with(&self, change: impl FnOnce(&mut Settings)) -> Settings {
        let mut settings = self.settings().unwrap().1;
        change(&mut settings);
        settings
    }

    /// Those of now, but this mouse has this in "Desktop", and nothing of its own elsewhere.
    fn with_part(&self, key: MouseKey, part: MouseProfile) -> Settings {
        let model = self.model(key);
        let part = [(DESKTOP.to_owned(), part)].into();
        self.with(|s| drop(s.mice.insert(model, part)))
    }

    fn save(&self, settings: Settings) -> Revision {
        let based_on = self.settings().unwrap().0;
        self.set_settings(based_on, settings).unwrap()
    }

    /// The first change for this mouse, or another one.
    fn begin(&self, path: Path, part: MouseProfile) -> MouseKey {
        let mouse = self.mouse(path);
        self.save(self.with_part(mouse.key, part));
        self.until_mouse(mouse.key, "configured", |m| m.configured);
        mouse.key
    }
}

fn client(world: &impl World) -> Watcher {
    Watcher::new(|listener| world.connect(listener))
}

/// The back button does this.
fn back_does(action: Action) -> MouseProfile {
    MouseProfile {
        buttons: [(back(), action)].into(),
        ..MouseProfile::default()
    }
}

/// The back button copies.
fn copies() -> MouseProfile {
    back_does(Action::Key {
        key: 46,
        modifiers: vec![29],
    })
}

fn back() -> ButtonId {
    ButtonId::Linux(0x113)
}

fn with_dpi(part: MouseProfile, dpi: u16) -> MouseProfile {
    let dpi = DpiSettings {
        stages: vec![dpi],
        active: 0,
        shift: dpi,
    };
    MouseProfile {
        dpi: Some(dpi),
        ..part
    }
}

/// "Game", for the program "game".
fn add_a_game(settings: &mut Settings) {
    settings.profiles.push(SharedProfile {
        id: "game".into(),
        name: "Game".into(),
        apps: vec!["Game".into()],
    });
}

fn by_hand(id: impl Into<ProfileId>) -> ActiveProfile {
    let (id, why) = (id.into(), Why::ByHand);
    ActiveProfile { id, why }
}

fn is_refused<T>(result: Result<T>) -> bool {
    matches!(result, Err(Error::Refused(why)) if !why.is_empty())
}

pub fn mice_for_which_nothing_was_changed_are_only_shown(world: impl World) {
    let window = client(&world);
    let state = window.state().unwrap();
    assert_eq!(state.mice.len(), 2);
    assert_ne!(state.mice[0].key, state.mice[1].key);
    assert_ne!(state.mice[0].mouse.model(), state.mice[1].mouse.model());
    assert_eq!(state.profile, ActiveProfile::default());
    assert!(!state.paused && !state.plays_macro);
    let settings = window.settings().unwrap();
    assert_eq!(settings, (state.revision, Settings::default()));
    for mouse in &state.mice {
        assert!(!mouse.mouse.name.is_empty());
        assert_eq!(mouse.link, Link::Connected);
        assert!(mouse.simulated, "nobody may take it for a real one");
        assert!(!mouse.configured && mouse.in_use.is_none());
        assert!(is_refused(window.listen(mouse.key)));
    }
    let native = window.mouse(Path::Native);
    let own = native.own_dpi.expect("its own steps");
    assert_eq!(native.speed.dpi, Some(own.stages[own.active]));
}

pub fn the_first_change_takes_the_mouse_over(world: impl World) {
    let (window, other) = (client(&world), client(&world));
    for path in [Path::Native, Path::Generic] {
        let before = window.mouse(path);
        other.state().unwrap();
        let settings = window.with_part(before.key, copies());
        let old = window.settings().unwrap().0;
        let revision = window.save(settings.clone());
        assert_ne!(revision, old);
        for client in [&window, &other] {
            let now = client.until_mouse(before.key, "taken over", |m| m.in_use == Some(path));
            assert!(now.configured);
            assert_eq!(client.state().unwrap().revision, revision);
            assert_eq!(client.settings().unwrap(), (revision, settings.clone()));
        }
        // Nothing was changed for the other one.
        if path == Path::Native {
            let generic = window.mouse(Path::Generic);
            assert!(!generic.configured && generic.in_use.is_none());
        }
    }
}

pub fn taking_the_last_change_back_hands_the_mouse_back(world: impl World) {
    let window = client(&world);
    let before = window.settings().unwrap().1;
    for path in [Path::Native, Path::Generic] {
        let mouse = window.begin(path, copies());
        window.until_mouse(mouse, "taken over", |m| m.in_use == Some(path));
        window.save(before.clone());
        let is_free = |m: &MouseState| !m.configured && m.in_use.is_none();
        window.until_mouse(mouse, "its own work again", is_free);
    }
}

pub fn two_writers_do_not_overwrite_each_other(world: impl World) {
    let (first, second) = (client(&world), client(&world));
    let mouse = first.begin(Path::Native, copies());
    let (seen_by_both, before) = second.settings().unwrap();
    let faster = first.with_part(mouse, with_dpi(copies(), 1600));
    let saved = first.set_settings(seen_by_both, faster.clone()).unwrap();
    let with_a_game = second.with(add_a_game);
    let late = second.set_settings(seen_by_both, with_a_game.clone());
    assert_eq!(late, Err(Error::Stale));
    let now = second.settings().unwrap();
    assert_eq!(now, (saved, faster));
    second.set_settings(now.0, with_a_game).unwrap();
    // The same settings are the same revision.
    let again = second.settings().unwrap().0;
    let back = second.set_settings(again, before).unwrap();
    assert_eq!(back, seen_by_both);
}

pub fn wrong_settings_change_nothing(world: impl World) {
    let window = client(&world);
    let mouse = window.begin(Path::Generic, copies());
    let before = window.settings().unwrap();
    let mut left = copies();
    let buttons = &mut left.buttons;
    buttons.insert(ButtonId::Linux(BTN_LEFT), Action::Disabled);
    let wrong = [
        window.with_part(mouse, left),
        // This one has no DPI to set.
        window.with_part(mouse, with_dpi(copies(), 800)),
        // For all mice.
        window.with(|s| s.profiles.clear()),
    ];
    for wrong in wrong {
        assert!(is_refused(window.set_settings(before.0, wrong.clone())));
        assert!(is_refused(window.preview(wrong)));
    }
    assert_eq!(window.settings().unwrap(), before);
}

pub fn what_an_absent_mouse_has_is_kept(world: impl World) {
    let window = client(&world);
    // Nobody can say whether this is right.
    let mut part = with_dpi(copies(), 7);
    part.buttons.insert("no such button".into(), Action::GShift);
    let absent = [(DESKTOP.to_owned(), part)];
    let settings = window.with(|s| drop(s.mice.insert("usb-dead-beef".into(), absent.into())));
    window.save(settings.clone());
    let mouse = window.begin(Path::Generic, copies());
    window.until_mouse(mouse, "the others work", |m| m.in_use.is_some());
    let now = window.settings().unwrap().1;
    assert_eq!(now.mice["usb-dead-beef"], settings.mice["usb-dead-beef"]);
}

pub fn a_mouse_that_is_not_there(world: impl World) {
    let window = client(&world);
    let state = window.state().unwrap();
    let last = state.mice.iter().map(|m| m.key.0).max().unwrap();
    let nobody = MouseKey(last + 1);
    let answers = [
        window.use_saved_dpi(nobody),
        window.set_desktop_speed(nobody, 0),
        window.watch(nobody),
        window.listen(nobody),
        window.end_listening(nobody),
        window.find_buttons(nobody),
        window.add_mouse(nobody, described("A mouse")),
        window.forget_mouse(nobody),
        window.share_mouse(nobody).map(drop),
        window.fix(Fix::Reconnect(nobody)),
        window.fix(Fix::UseWithKeys(nobody)),
        window.give_back(nobody).map(drop),
    ];
    for (i, answer) in answers.into_iter().enumerate() {
        assert_eq!(answer, Err(Error::NoSuchMouse), "call {i}");
    }
}

pub fn a_preview_is_applied_and_not_saved(world: impl World) {
    let window = client(&world);
    let mouse = window.begin(Path::Native, with_dpi(copies(), 800));
    let saved = window.settings().unwrap();
    for dpi in [1600, 3200] {
        let faster = window.with_part(mouse, with_dpi(copies(), dpi));
        window.preview(faster).unwrap();
        let what = "the speed of the preview";
        window.until_mouse(mouse, what, |m| m.speed.dpi == Some(dpi));
        assert_eq!(window.state().unwrap().revision, saved.0);
        assert_eq!(window.settings().unwrap(), saved);
    }
    window.end_preview().unwrap();
    window.until_mouse(mouse, "the saved speed", |m| m.speed.dpi == Some(800));
    // Nothing to end.
    window.end_preview().unwrap();
}

pub fn a_preview_ends_by_itself(world: impl World) {
    let (window, other) = (client(&world), client(&world));
    let mouse = window.begin(Path::Native, with_dpi(copies(), 800));
    let shows = |dpi| {
        let what = format!("{dpi} DPI");
        other.until_mouse(mouse, &what, |m| m.speed.dpi == Some(dpi));
    };
    let preview = |from: &Watcher| from.preview(from.with_part(mouse, with_dpi(copies(), 1600)));

    // After a while, unless it goes on.
    preview(&window).unwrap();
    shows(1600);
    world.pass(PREVIEW * 3 / 4);
    preview(&window).unwrap();
    world.pass(PREVIEW * 3 / 4);
    shows(1600);
    world.pass(PREVIEW);
    shows(800);

    // When somebody saves.
    preview(&window).unwrap();
    assert_eq!(preview(&other), Err(Error::Busy));
    other.end_preview().unwrap();
    shows(1600);
    other.save(other.with_part(mouse, with_dpi(copies(), 2400)));
    shows(2400);

    // When its client is gone.
    preview(&window).unwrap();
    shows(1600);
    drop(window);
    shows(2400);
    preview(&other).unwrap();
}

fn lit(part: MouseProfile, effect: LightEffect) -> MouseProfile {
    let lighting = Lighting {
        effect,
        brightness: 60,
        idle_off_s: 0,
    };
    MouseProfile {
        lighting: Some(lighting),
        ..part
    }
}

const RED: LightEffect = LightEffect::Static {
    color: Rgb { r: 255, g: 0, b: 0 },
};

const WAVE: LightEffect = LightEffect::Wave {
    period_ms: 2000,
    reverse: true,
};

fn has_no_lights_to_do(mouse: &MouseState) -> bool {
    mouse.lighting.is_none() && mouse.troubles.iter().any(|t| t.found.contains("Desktop ("))
}

pub fn lights_that_a_mouse_cannot_do_are_left_out_and_said(world: impl World) {
    let window = client(&world);
    for path in [Path::Native, Path::Generic] {
        let lights = window.mouse(path).mouse.capabilities.lights;
        let effects = [RED, WAVE];
        let cannot = |e: &LightEffect| match &lights {
            Some(lights) => !lights.values.effects.contains(&e.kind()),
            None => true,
        };
        // Every mouse has a number of lights, and none has a thousand.
        let too_many = LightEffect::PerLed {
            colors: vec![Rgb::default(); 1000],
        };
        for effect in effects.into_iter().filter(cannot).chain([too_many]) {
            let now = window.mouse(path);
            let settings = window.with_part(now.key, lit(copies(), effect));
            window.save(settings.clone());
            let what = "used without its lights";
            let is_so = |m: &MouseState| m.in_use == Some(path) && has_no_lights_to_do(m);
            let now = window.until_mouse(now.key, what, is_so);
            // As the person wrote them.
            assert_eq!(window.settings().unwrap().1, settings);
            world.button(now.key, &back(), true);
            world.button(now.key, &back(), false);
            assert!(world.has_acted());
        }
        let mouse = window.begin(path, copies());
        window.until_mouse(mouse, "nothing left out", |m| m.troubles.is_empty());
    }
}

pub fn a_light_effect_is_tried_and_ends_with_the_window(world: impl World) {
    let (window, other) = (client(&world), client(&world));
    let Some(lights) = window.mouse(Path::Native).mouse.capabilities.lights else {
        // Nothing to try, and the preview says so like the settings do.
        let mouse = window.begin(Path::Native, copies());
        let red = window.with_part(mouse, lit(copies(), RED));
        window.preview(red).unwrap();
        window.until_mouse(mouse, "no lights to try", has_no_lights_to_do);
        drop(window);
        other.until_mouse(mouse, "the end", |m| m.troubles.is_empty());
        return;
    };
    assert!(lights.values.effects.contains(&LightKind::Static));
    let mouse = window.begin(Path::Native, with_dpi(copies(), 1600));
    let shows = |effect: Option<LightEffect>| {
        let what = format!("{effect:?}");
        let is_so = |m: &MouseState| m.lighting.as_ref().map(|l| &l.effect) == effect.as_ref();
        let now = other.until_mouse(mouse, &what, is_so);
        assert_eq!(now.speed.dpi, Some(1600), "nothing else changes");
    };
    let all = || with_dpi(copies(), 1600);
    let lit = |effect| window.with_part(mouse, lit(all(), effect));
    let try_out = |effect| window.preview(lit(effect)).unwrap();
    // The mouse's own, until somebody wants others.
    shows(None);
    let saved = window.settings().unwrap();
    try_out(WAVE);
    shows(Some(WAVE));
    for g in [10, 20, 30] {
        let color = Rgb { r: 0, g, b: 0 };
        try_out(LightEffect::Static { color });
        shows(Some(LightEffect::Static { color }));
    }
    assert_eq!(window.settings().unwrap(), saved);
    window.end_preview().unwrap();
    shows(None);
    // It hangs.
    try_out(RED);
    shows(Some(RED));
    world.pass(PREVIEW);
    shows(None);
    // It saves, and tries another one out when it crashes.
    window.save(lit(RED));
    shows(Some(RED));
    try_out(LightEffect::Off);
    shows(Some(LightEffect::Off));
    drop(window);
    shows(Some(RED));
    other.give_back(mouse).unwrap();
    other.until_mouse(mouse, "its own", |m| m.lighting.is_none());
}

pub fn the_report_rate_of_a_game_does_not_stay_behind(world: impl World) {
    let window = client(&world);
    let before = window.mouse(Path::Native);
    let rates = before.mouse.capabilities.report_rates_hz;
    let rates = rates.expect("it can be changed").values;
    let mouse = window.begin(Path::Native, copies());
    let is_known = |m: &MouseState| m.in_use.is_some() && m.report_rate_hz.is_some();
    let own = window.until_mouse(mouse, "its own rate", is_known);
    let own = own.report_rate_hz.unwrap();
    let other = *rates.iter().find(|hz| **hz != own).expect("more than one");
    let model = window.model(mouse);
    window.save(window.with(|s| {
        add_a_game(s);
        s.change(&model, &"game".into()).report_rate_hz = Some(other);
    }));
    let shows = |hz| {
        let what = format!("{hz} Hz");
        window.until_mouse(mouse, &what, |m| m.report_rate_hz == Some(hz));
    };
    for _ in 0..2 {
        world.in_front("game", "The Game");
        shows(other);
        world.in_front("desktop", "Desktop");
        shows(own);
    }
}

pub fn the_battery_is_told(world: impl World) {
    let window = client(&world);
    let mouse = window.begin(Path::Native, copies());
    window.until_mouse(mouse, "taken over", |m| m.in_use.is_some());
    for (percent, charging, is_low) in [(80, false, false), (12, false, true), (12, true, false)] {
        world.battery(mouse, percent, charging);
        let has = |m: &MouseState| {
            m.battery
                .is_some_and(|b| b.percent == Some(percent) && b.charging == charging)
        };
        let now = window.until_mouse(mouse, &format!("{percent} %"), has);
        assert_eq!(now.battery.unwrap().is_low(), is_low);
    }
    // The last one known is better than none.
    let last = window.mouse(Path::Native).battery;
    world.switch(mouse, false);
    let away = window.until_mouse(mouse, "away", |m| m.link == Link::Away);
    assert_eq!(away.battery, last);
}

pub fn stopping_all_macros_changes_nothing_else(world: impl World) {
    let window = client(&world);
    // Also when there is nothing to stop.
    window.stop_macros().unwrap();
    let mouse = window.begin(Path::Native, with_dpi(copies(), 800));
    let faster = window.with_part(mouse, with_dpi(copies(), 1600));
    window.preview(faster).unwrap();
    let is_tried = |m: &MouseState| m.speed.dpi == Some(1600) && m.in_use.is_some();
    let before = window.until_mouse(mouse, "the preview", is_tried);
    window.stop_macros().unwrap();
    world.button(mouse, &back(), true);
    world.button(mouse, &back(), false);
    assert!(world.has_acted());
    assert_eq!(window.mouse(Path::Native), before);
}

pub fn watching_sees_the_buttons_do_their_work(world: impl World) {
    let (window, other) = (client(&world), client(&world));
    // Nothing to end.
    window.end_watching().unwrap();
    for path in [Path::Native, Path::Generic] {
        let mouse = window.begin(path, copies());
        let state = window.until_mouse(mouse, "taken over", |m| m.in_use == Some(path));
        let button = state.mouse.canonical(&back());
        window.watch(mouse).unwrap();
        other.watch(mouse).unwrap();
        for down in [true, false, true, false] {
            world.button(mouse, &back(), down);
            let button = button.clone();
            let pressed = Event::Pressed(ButtonEvent { button, down });
            assert_eq!(window.event(), pressed);
            assert_eq!(other.event(), pressed);
        }
        assert!(world.has_acted());
        for down in [true, false] {
            world.button(mouse, &ButtonId::Linux(BTN_LEFT), down);
        }
        // Whoever listens is the only one who hears them.
        other.listen(mouse).unwrap();
        world.button(mouse, &back(), true);
        assert!(matches!(other.event(), Event::Heard(_)));
        other.end_listening(mouse).unwrap();
        world.button(mouse, &back(), false);
        window.heard_nothing();
        other.heard_nothing();
    }
    // Only the last one.
    let native = window.mouse(Path::Native).key;
    world.button(native, &back(), true);
    world.button(native, &back(), false);
    window.end_watching().unwrap();
    world.button(window.mouse(Path::Generic).key, &back(), true);
    window.heard_nothing();
}

pub fn a_dpi_button_moves_the_speed(world: impl World) {
    let window = client(&world);
    let mut part = with_dpi(back_does(Action::DpiCycle), 800);
    part.dpi.as_mut().unwrap().stages.push(1600);
    let mouse = window.begin(Path::Native, part);
    let shows = |dpi| {
        let is_so = |m: &MouseState| m.in_use.is_some() && m.speed.dpi == Some(dpi);
        window.until_mouse(mouse, &format!("{dpi} DPI"), is_so);
    };
    shows(800);
    let press = |dpi| {
        world.button(mouse, &back(), true);
        world.button(mouse, &back(), false);
        shows(dpi);
    };
    for dpi in [1600, 800, 1600] {
        press(dpi);
    }
    let saved = window.settings().unwrap();
    window.use_saved_dpi(mouse).unwrap();
    shows(800);
    press(1600);
    // Nothing is different for this one: it stays where its button has put it.
    window.save(saved.1.clone());
    assert_eq!(window.settings().unwrap(), saved);
    let generic = window.begin(Path::Generic, copies());
    shows(1600);
    window.save(saved.1);
    // Nothing is changed for that one any more.
    window.use_saved_dpi(generic).unwrap();
    assert!(!window.mouse(Path::Generic).configured);
}

pub fn a_button_chooses_the_profile_for_all_mice(world: impl World) {
    let window = client(&world);
    window.save(window.with(add_a_game));
    let id = "game".into();
    let generic = window.begin(Path::Generic, back_does(Action::SelectProfile { id }));
    let native = window.begin(Path::Native, with_dpi(back_does(Action::NextProfile), 800));
    let model = window.model(native);
    window.save(window.with(|s| *s.change(&model, &"game".into()) = with_dpi(copies(), 1600)));
    let shows = |profile, dpi| {
        let native = |m: &MouseState| m.key != native || m.speed.dpi == Some(dpi);
        let is_so = |s: &State| {
            let mut mice = s.mice.iter();
            s.profile == profile && mice.all(|m| m.in_use.is_some() && native(m))
        };
        window.until("the profile for all", is_so);
    };
    shows(ActiveProfile::default(), 800);
    world.button(generic, &back(), true);
    world.button(generic, &back(), false);
    shows(by_hand("game"), 1600);
    window.choose_profile(None).unwrap();
    shows(ActiveProfile::default(), 800);
    world.button(native, &back(), true);
    world.button(native, &back(), false);
    shows(by_hand("game"), 1600);
}

pub fn each_profile_keeps_the_step_that_a_button_chose(world: impl World) {
    let window = client(&world);
    // "Game" has the mouse's own steps.
    let mut part = with_dpi(copies(), 800);
    part.dpi.as_mut().unwrap().stages.push(1600);
    let steps = part.dpi.clone();
    let native = window.begin(Path::Native, part);
    window.save(window.with(add_a_game));
    let model = window.model(native);
    window.save(window.with(|s| s.change(&model, &"game".into()).dpi = None));
    let own = window.mouse(Path::Native).own_dpi.expect("its own steps");
    let (begins, next) = (own.stages[own.active], own.stages[own.active + 1]);
    let press = |button: &ButtonId| {
        world.button(native, button, true);
        world.button(native, button, false);
    };
    let shows = |profile, dpi| {
        let is_so = |m: &MouseState| m.in_use.is_some() && m.speed.dpi == Some(dpi);
        window.until("each its own", |s| {
            s.profile == profile && s.mice.iter().any(|m| m.key == native && is_so(m))
        });
    };
    let desktop = || by_hand(DESKTOP);
    window.choose_profile(Some(&DESKTOP)).unwrap();
    shows(desktop(), 800);
    press(&"dpi_up".into());
    shows(desktop(), 1600);
    let button = profile_button(&window);
    press(&button);
    shows(by_hand("game"), begins);
    press(&"dpi_up".into());
    shows(by_hand("game"), next);
    for _ in 0..3 {
        press(&button);
        shows(desktop(), 1600);
        press(&button);
        shows(by_hand("game"), next);
    }
    world.switch(native, false);
    world.switch(native, true);
    shows(by_hand("game"), next);
    window.pause().unwrap();
    window.until("paused", |s| s.paused);
    window.resume().unwrap();
    shows(by_hand("game"), next);
    // One more step, and the chosen one is still there.
    let more = |dpi: &mut DpiSettings| dpi.stages.push(3200);
    window.save(window.with(|s| s.change(&model, &DESKTOP).dpi.iter_mut().for_each(more)));
    press(&button);
    shows(desktop(), 1600);
    // The one of the settings again, here only.
    window.use_saved_dpi(native).unwrap();
    shows(desktop(), 800);
    press(&button);
    shows(by_hand("game"), next);
    // Another choice in the settings is the later one.
    window.save(window.with(|s| {
        let dpi = steps.clone().map(|dpi| DpiSettings { active: 1, ..dpi });
        s.change(&model, &"game".into()).dpi = dpi;
    }));
    shows(by_hand("game"), 1600);
}

/// The one of the native mouse that goes through profiles.
fn profile_button(window: &Watcher) -> ButtonId {
    let mouse = window.mouse(Path::Native).mouse;
    let spec = mouse.spec.expect("it has a device file");
    let is_it = |b: &&ratonera_model::device::ButtonSpec| b.stock() == Action::NextProfile;
    spec.buttons.iter().find(is_it).unwrap().id.clone()
}

pub fn the_button_for_profiles_goes_through_ours_when_there_are_two(world: impl World) {
    let window = client(&world);
    let native = window.mouse(Path::Native);
    assert!(native.own_profiles && !window.mouse(Path::Generic).own_profiles);
    let is_ours = |m: &MouseState| m.configured && m.in_use.is_some() && !m.own_profiles;
    let is_free = |m: &MouseState| !m.configured && m.in_use.is_none() && m.own_profiles;
    // Nothing is set for it.
    window.save(window.with(add_a_game));
    window.until_mouse(native.key, "ours", is_ours);
    assert!(!window.mouse(Path::Generic).configured);
    let button = profile_button(&window);
    for id in ["game".into(), DESKTOP] {
        for down in [true, false] {
            world.button(native.key, &button, down);
        }
        window.until("the next one", |s| s.profile == by_hand(id.clone()));
    }
    window.pause().unwrap();
    window.until_mouse(native.key, "paused", |m| m.own_profiles);
    window.resume().unwrap();
    window.until_mouse(native.key, "ours again", is_ours);
    window.give_back(native.key).unwrap();
    window.until_mouse(native.key, "given back", is_free);
    let settings = window.with_part(native.key, copies());
    window.save(settings);
    window.until_mouse(native.key, "something is set", is_ours);
    window.save(window.with(|s| {
        s.mice.clear();
        s.remove_profile(&"game".into());
    }));
    window.until_mouse(native.key, "nothing left", is_free);
}

pub fn listening_hears_the_buttons_instead_of_their_work(world: impl World) {
    let (window, other) = (client(&world), client(&world));
    for path in [Path::Native, Path::Generic] {
        let mouse = window.begin(path, copies());
        window.until_mouse(mouse, "taken over", |m| m.in_use == Some(path));
        other.state().unwrap();
        let name = window.mouse(path).mouse.canonical(&back());
        let heard = |down| {
            let button = name.clone();
            Event::Heard(ButtonEvent { button, down })
        };
        world.button(mouse, &back(), true);
        world.button(mouse, &back(), false);
        assert!(world.has_acted());
        window.listen(mouse).unwrap();
        assert_eq!(other.listen(mouse), Err(Error::Busy));
        for down in [true, false, true] {
            world.button(mouse, &back(), down);
            assert_eq!(window.event(), heard(down));
        }
        assert!(!world.has_acted());
        // The left one always works, and is nobody's business.
        for down in [true, false] {
            world.button(mouse, &ButtonId::Linux(BTN_LEFT), down);
        }
        window.heard_nothing();
        world.has_acted();
        // Its press did nothing, so its release does nothing.
        window.end_listening(mouse).unwrap();
        world.button(mouse, &back(), false);
        assert!(!world.has_acted());
        world.button(mouse, &back(), true);
        world.button(mouse, &back(), false);
        assert!(world.has_acted());
        window.heard_nothing();
        other.heard_nothing();
        window.end_listening(mouse).unwrap();
    }
}

pub fn listening_ends_by_itself(world: impl World) {
    let (window, other) = (client(&world), client(&world));
    let mouse = window.begin(Path::Native, copies());
    window.until_mouse(mouse, "taken over", |m| m.in_use.is_some());

    window.listen(mouse).unwrap();
    world.pass(LISTENING);
    assert_eq!(window.event(), Event::ListeningEnded);

    window.listen(mouse).unwrap();
    world.switch(mouse, false);
    assert_eq!(window.event(), Event::ListeningEnded);
    window.until_mouse(mouse, "away", |m| m.link == Link::Away);
    assert!(is_refused(window.listen(mouse)));
    world.switch(mouse, true);
    let is_back = |m: &MouseState| m.link == Link::Connected && m.in_use.is_some();
    window.until_mouse(mouse, "back", is_back);

    window.listen(mouse).unwrap();
    window.give_back(mouse).unwrap();
    assert_eq!(window.event(), Event::ListeningEnded);

    window.begin(Path::Native, copies());
    window.until_mouse(mouse, "taken over", |m| m.in_use.is_some());
    window.listen(mouse).unwrap();
    assert_eq!(other.listen(mouse), Err(Error::Busy));
    drop(window);
    // The service hears of it a moment later, and no event is due.
    let start = std::time::Instant::now();
    while other.listen(mouse) == Err(Error::Busy) {
        assert!(
            start.elapsed() < PATIENCE,
            "a client that left still listens"
        );
        std::thread::yield_now();
    }
    other.listen(mouse).unwrap();
}

fn left() -> ButtonId {
    ButtonId::Linux(BTN_LEFT)
}

/// Down and up. Whether it did anything.
fn press(world: &impl World, mouse: MouseKey, button: &ButtonId) -> bool {
    world.has_acted();
    world.button(mouse, button, true);
    world.button(mouse, button, false);
    world.has_acted()
}

/// What `find_buttons` tells of such a press.
fn has_heard(client: &Watcher, button: &ButtonId) {
    for down in [true, false] {
        let button = button.clone();
        assert_eq!(client.event(), Event::Heard(ButtonEvent { button, down }));
    }
}

/// The left, the right and the back button.
fn described(name: &str) -> Description {
    let button = |button, label: &str, at| DescribedButton {
        button,
        label: label.into(),
        hint: None,
        at,
    };
    Description {
        name: name.into(),
        buttons: vec![
            button(left(), "Left click", [0.3, 0.2]),
            button(ButtonId::Linux(BTN_RIGHT), "Right click", [0.7, 0.2]),
            button(back(), "Thumb", [0.1, 0.5]),
        ],
    }
}

pub fn finding_buttons_begins_with_the_left_one(world: impl World) {
    let window = client(&world);
    let right = ButtonId::Linux(BTN_RIGHT);
    for is_configured in [false, true] {
        if is_configured {
            let mouse = window.begin(Path::Generic, copies());
            window.until_mouse(mouse, "taken over", |m| m.in_use.is_some());
        }
        let before = window.mouse(Path::Generic);
        let mouse = before.key;
        window.find_buttons(mouse).unwrap();
        // As long as nobody knows that the left one works, none is held back.
        assert!(press(&world, mouse, &back()) && press(&world, mouse, &right));
        window.heard_nothing();
        assert!(press(&world, mouse, &left()), "it clicks as always");
        has_heard(&window, &left());
        for button in [back(), right.clone(), back()] {
            assert!(!press(&world, mouse, &button), "it is only told");
            has_heard(&window, &button);
        }
        assert!(press(&world, mouse, &left()));
        window.heard_nothing();
        window.end_listening(mouse).unwrap();
        assert!(press(&world, mouse, &back()));
        window.heard_nothing();
        window.until_mouse(mouse, "as before", |m| *m == before);
    }
}

pub fn finding_buttons_ends_by_itself(world: impl World) {
    let (window, other) = (client(&world), client(&world));
    let mouse = window.mouse(Path::Generic).key;
    let begin = |client: &Watcher| {
        client.find_buttons(mouse).unwrap();
        press(&world, mouse, &left());
        has_heard(client, &left());
        assert!(!press(&world, mouse, &back()));
        has_heard(client, &back());
    };
    let has_ended = || {
        assert_eq!(window.event(), Event::ListeningEnded);
        assert!(press(&world, mouse, &back()), "given back");
    };
    // Nobody presses anything.
    window.find_buttons(mouse).unwrap();
    world.pass(LISTENING);
    has_ended();
    // Each press gives more time.
    begin(&window);
    for _ in 0..2 {
        world.pass(LISTENING * 3 / 4);
        assert!(!press(&world, mouse, &back()));
        has_heard(&window, &back());
    }
    world.pass(LISTENING);
    has_ended();

    begin(&window);
    assert_eq!(other.find_buttons(mouse), Err(Error::Busy));
    window.pause().unwrap();
    has_ended();
    assert!(is_refused(window.find_buttons(mouse)));
    window.resume().unwrap();

    begin(&window);
    other.give_back(mouse).unwrap();
    has_ended();

    begin(&window);
    other.add_mouse(mouse, described("A mouse")).unwrap();
    assert_eq!(window.event(), Event::ListeningEnded);
    other.forget_mouse(mouse).unwrap();
    let is_bare = |m: &MouseState| m.described_by == DescribedBy::Nobody;
    window.until_mouse(mouse, "as before", is_bare);

    begin(&window);
    drop(window);
    let start = std::time::Instant::now();
    while other.find_buttons(mouse) == Err(Error::Busy) {
        assert!(start.elapsed() < PATIENCE, "a client that left still looks");
        std::thread::yield_now();
    }
    other.end_listening(mouse).unwrap();
    assert!(press(&world, mouse, &back()));
}

pub fn a_mouse_is_added_and_forgotten(world: impl World) {
    let (window, other) = (client(&world), client(&world));
    let before = window.mouse(Path::Generic);
    let mouse = before.key;
    assert_eq!(before.described_by, DescribedBy::Nobody);
    assert_eq!(before.rule, None);
    assert!(is_refused(window.share_mouse(mouse)));
    assert!(is_refused(window.forget_mouse(mouse)));
    other.state().unwrap();
    for name in ["ACME One", "ACME Two"] {
        window.add_mouse(mouse, described(name)).unwrap();
        for client in [&window, &other] {
            let now = client.until_mouse(mouse, "its name", |m| m.mouse.name == name);
            let by = now.described_by;
            let DescribedBy::Person {
                file,
                replaces_ours,
            } = by
            else {
                panic!("{by:?}");
            };
            assert!(file.ends_with(".toml") && !replaces_ours);
            assert_eq!(now.mouse.canonical(&back()), "back".into());
            let spec = now.mouse.spec.unwrap();
            assert_eq!(spec.button(&"back".into()).unwrap().label, "Thumb");
            // One that nobody has named still works.
            let buttons = now.mouse.capabilities.buttons.unwrap().remappable;
            let all = before.mouse.capabilities.buttons.as_ref().unwrap();
            assert_eq!(buttons.len(), all.remappable.len());
            assert!(!now.configured && now.in_use.is_none());
        }
        // Its names are used from now on.
        window.watch(mouse).unwrap();
        world.button(mouse, &back(), true);
        world.button(mouse, &back(), false);
        for down in [true, false] {
            let button = "back".into();
            assert_eq!(window.event(), Event::Pressed(ButtonEvent { button, down }));
        }
        window.end_watching().unwrap();
        window.find_buttons(mouse).unwrap();
        press(&world, mouse, &left());
        has_heard(&window, &"left".into());
        press(&world, mouse, &back());
        has_heard(&window, &"back".into());
        window.end_listening(mouse).unwrap();
    }
    let shared = window.share_mouse(mouse).unwrap();
    assert_eq!(shared.file, "acme-two.toml");
    assert!(!shared.how.is_empty());
    let file = DeviceSpec::parse(&shared.text).unwrap();
    assert_eq!(
        (file.id.as_str(), file.name.as_str()),
        ("acme-two", "ACME Two")
    );
    assert!(file.matches.accepts(&before.mouse.id));
    window.forget_mouse(mouse).unwrap();
    for client in [&window, &other] {
        client.until_mouse(mouse, "as before", |m| *m == before);
    }
}

pub fn what_cannot_be_added_is_refused(world: impl World) {
    let window = client(&world);
    let state = window.state().unwrap();
    let native = window.mouse(Path::Native);
    assert_eq!(native.described_by, DescribedBy::Ratonera);
    assert!(is_refused(window.find_buttons(native.key)));
    assert!(is_refused(window.add_mouse(native.key, described("Mine"))));
    assert!(is_refused(window.forget_mouse(native.key)));
    assert!(is_refused(window.share_mouse(native.key)));
    let mouse = window.mouse(Path::Generic).key;
    let wrong: [fn(&mut Description); 6] = [
        |d| d.name = " ".into(),
        |d| d.buttons.clear(),
        // Without the left one.
        |d| drop(d.buttons.remove(0)),
        |d| d.buttons[1].button = "no_such_button".into(),
        |d| d.buttons[1].button = back(),
        |d| d.buttons[2].at = [1.5, 0.5],
    ];
    for (n, wrong) in wrong.into_iter().enumerate() {
        let mut description = described("A mouse");
        wrong(&mut description);
        let answer = window.add_mouse(mouse, description);
        assert!(is_refused(answer), "description {n}");
    }
    assert_eq!(window.state().unwrap(), state);
}

pub fn settings_stay_when_a_mouse_is_added(world: impl World) {
    let window = client(&world);
    let mouse = window.begin(Path::Generic, copies());
    let is_used = |m: &MouseState| m.configured && m.in_use == Some(Path::Generic);
    window.until_mouse(mouse, "taken over", is_used);
    let count = |buttons: usize| {
        let (_, settings) = window.settings().unwrap();
        let part = &settings.mice[&window.model(mouse)][&DESKTOP];
        assert_eq!(part.buttons.len(), buttons);
    };
    window.add_mouse(mouse, described("A mouse")).unwrap();
    let is_added = |m: &MouseState| is_used(m) && m.mouse.name == "A mouse";
    window.until_mouse(mouse, "still in use", is_added);
    count(1);
    // Now by its name, as a window does it that shows names.
    let id = "game".into();
    let mut part = MouseProfile::default();
    part.buttons
        .insert("back".into(), Action::SelectProfile { id });
    window.save(window.with(add_a_game));
    window.save(window.with_part(mouse, part));
    let still_does_it = || {
        press(&world, mouse, &back());
        window.until("the button's work", |s| s.profile == by_hand("game"));
        window.choose_profile(None).unwrap();
        window.until("the usual one", |s| s.profile == ActiveProfile::default());
    };
    still_does_it();
    window.forget_mouse(mouse).unwrap();
    let is_bare = |m: &MouseState| is_used(m) && m.described_by == DescribedBy::Nobody;
    let now = window.until_mouse(mouse, "still in use", is_bare);
    assert!(now.troubles.is_empty(), "{:?}", now.troubles);
    count(1);
    still_does_it();
}

/// The mouse is described, and its back button chooses "Game". It is known by the name "back", which
/// only the file of the person has.
fn set_up(world: &impl World, window: &Watcher) -> (MouseKey, AllSettings) {
    let mouse = window.begin(Path::Generic, copies());
    window.add_mouse(mouse, described("A mouse")).unwrap();
    window.until_mouse(mouse, "its name", |m| m.mouse.name == "A mouse");
    let mut part = MouseProfile::default();
    let id = "game".into();
    part.buttons
        .insert("back".into(), Action::SelectProfile { id });
    window.save(window.with(add_a_game));
    window.save(window.with_part(mouse, part));
    does_choose_the_game(world, window, mouse);
    (mouse, window.all_settings().unwrap())
}

fn does_choose_the_game(world: &impl World, window: &Watcher, mouse: MouseKey) {
    let is_used = |m: &MouseState| m.mouse.name == "A mouse" && m.in_use.is_some();
    let now = window.until_mouse(mouse, "in use, with its name", is_used);
    assert!(now.troubles.is_empty(), "{:?}", now.troubles);
    press(world, mouse, &back());
    window.until("the button's work", |s| s.profile == by_hand("game"));
    window.choose_profile(None).unwrap();
}

pub fn all_settings_are_brought_in_and_taken_back(world: impl World) {
    let (window, other) = (client(&world), client(&world));
    let nothing = window.all_settings().unwrap();
    assert_eq!(nothing, AllSettings::default());
    let (mouse, all) = set_up(&world, &window);
    assert_eq!(all.settings, window.settings().unwrap().1);
    let names: Vec<_> = all.own_files.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["A mouse"]);

    other.was_told();
    // As the text of a file, too.
    let text = window.settings_text().unwrap();
    assert_eq!(window.read_settings(&text).unwrap(), all);
    let full = text.clone() + &"#".repeat(AllSettings::MAX_BYTES - text.len());
    assert_eq!(window.read_settings(&full).unwrap(), all);
    let deep = "x = ".to_owned() + &"[".repeat(AllSettings::MAX_BYTES / 2);
    for wrong in ["", "nonsense", &text[..text.len() / 2], &deep] {
        assert!(is_refused(window.read_settings(wrong)));
    }

    let kept = window.bring_in(nothing.clone()).unwrap();
    assert!(kept.starts_with('/'), "{kept}");
    let is_bare = |m: &MouseState| {
        let is_free = !m.configured && m.in_use.is_none();
        is_free && m.described_by == DescribedBy::Nobody
    };
    other.until_mouse(mouse, "as it was before all this", is_bare);
    assert_eq!(window.all_settings().unwrap(), nothing);

    window.bring_in(all.clone()).unwrap();
    does_choose_the_game(&world, &window, mouse);
    assert_eq!(window.all_settings().unwrap(), all);
    // The same ones once more.
    window.bring_in(all.clone()).unwrap();
    does_choose_the_game(&world, &window, mouse);
    assert_eq!(window.all_settings().unwrap(), all);
}

pub fn what_cannot_be_brought_in_changes_nothing(world: impl World) {
    let window = client(&world);
    let (mouse, all) = set_up(&world, &window);
    let wrong = |change: fn(&mut AllSettings)| {
        let mut wrong = all.clone();
        wrong.settings.auto_switch = false;
        change(&mut wrong);
        assert!(is_refused(window.bring_in(wrong)));
        assert_eq!(window.all_settings().unwrap(), all);
    };
    wrong(|all| all.settings.profiles.clear());
    wrong(|all| all.settings.version += 1);
    wrong(|all| all.own_files[0].id = "../settings".into());
    wrong(|all| all.own_files.extend(all.own_files.clone()));
    does_choose_the_game(&world, &window, mouse);
}

/// From a computer with other mice, or with the same one connected in another way.
pub fn what_does_not_fit_is_left_out_and_the_rest_counts(world: impl World) {
    let window = client(&world);
    let (mouse, mut all) = set_up(&world, &window);
    let native = window.mouse(Path::Native);
    let wrong = with_dpi(copies(), 7);
    let part = |part: &MouseProfile| [(DESKTOP.to_owned(), part.clone())].into();
    let mice = &mut all.settings.mice;
    mice.insert("usb-dead-beef".into(), part(&wrong));
    mice.insert(native.mouse.model(), part(&wrong));
    all.settings.profiles[1].name = "Another name".into();
    window.bring_in(all.clone()).unwrap();
    let is_said = |m: &MouseState| !m.troubles.is_empty() && !m.configured;
    window.until_mouse(native.key, "it works by itself, and why", is_said);
    does_choose_the_game(&world, &window, mouse);
    let now = window.settings().unwrap().1;
    assert_eq!(now.profiles, all.settings.profiles);
    assert_eq!(now.mice["usb-dead-beef"], part(&wrong));
    assert!(!now.mice.contains_key(&native.mouse.model()));
}

pub fn the_profile_follows_the_program_in_front(world: impl World) {
    let window = client(&world);
    // Also without any mouse that is ours.
    window.save(window.with(add_a_game));
    let shows = |id: ProfileId, why: Why| {
        let wanted = ActiveProfile { id, why };
        window.until(&format!("{wanted:?}"), |s| s.profile == wanted);
    };
    let game = || Why::Program("The Game".into());
    shows(DESKTOP, Why::Usual);
    world.in_front("game", "The Game");
    shows("game".into(), game());
    window.begin(Path::Generic, copies());

    // By hand, until the program in front asks for another one than before.
    window.choose_profile(Some(&DESKTOP)).unwrap();
    shows(DESKTOP, Why::ByHand);
    world.in_front("desktop", "Desktop");
    shows(DESKTOP, Why::Usual);
    window.choose_profile(Some(&"game".into())).unwrap();
    shows("game".into(), Why::ByHand);
    world.in_front("mail", "Mail");
    // It asks for the usual one, as the one before did.
    let programs = || window.programs().unwrap();
    window.until("mail is known", |_| {
        programs().iter().any(|p| p.key == "mail")
    });
    shows("game".into(), Why::ByHand);
    window.choose_profile(None).unwrap();
    shows(DESKTOP, Why::Usual);

    assert!(is_refused(window.choose_profile(Some(&"nothing".into()))));
    window.save(window.with(|s| s.auto_switch = false));
    world.in_front("game", "The Game");
    window.until("game is known", |_| programs()[0].key == "game");
    shows(DESKTOP, Why::Usual);
}

pub fn a_mouse_without_its_own_in_a_profile_follows_desktop(world: impl World) {
    let window = client(&world);
    let mouse = window.begin(Path::Native, with_dpi(copies(), 800));
    let model = window.model(mouse);
    window.save(window.with(add_a_game));
    world.in_front("game", "The Game");
    window.until("in the game", |s| s.profile.id.as_str() == "game");
    let shows = |dpi| {
        let is_so = |m: &MouseState| m.speed.dpi == Some(dpi);
        window.until_mouse(mouse, &format!("{dpi} DPI"), is_so);
    };
    shows(800);
    let set = |profile: ProfileId, dpi| {
        let change = |s: &mut Settings| *s.change(&model, &profile) = with_dpi(copies(), dpi);
        window.save(window.with(change));
    };
    set(DESKTOP, 1200);
    shows(1200);
    set("game".into(), 1600);
    shows(1600);
    set(DESKTOP, 2400);
    window.save(window.with(|s| s.follow(&model, &"game".into())));
    shows(2400);
}

pub fn paused_every_mouse_works_by_itself(world: impl World) {
    let (window, other) = (client(&world), client(&world));
    let own = window.mouse(Path::Native).speed;
    let native = window.begin(Path::Native, with_dpi(copies(), 3200));
    window.begin(Path::Generic, copies());
    let is_used = |s: &State| !s.paused && s.mice.iter().all(|m| m.in_use.is_some());
    window.until("in use", is_used);
    other.state().unwrap();
    let settings = window.settings().unwrap();
    // Fine without anything to resume.
    window.resume().unwrap();
    window.listen(native).unwrap();
    for _ in 0..2 {
        window.pause().unwrap();
        for client in [&window, &other] {
            let is_free = |m: &MouseState| m.configured && m.in_use.is_none();
            let is_paused = |s: &State| s.paused && s.mice.iter().all(is_free);
            client.until("handed back", is_paused);
        }
    }
    assert_eq!(window.event(), Event::ListeningEnded);
    let is_own = |m: &MouseState| m.speed.dpi == own.dpi && m.lighting.is_none();
    window.until_mouse(native, "its own speed", is_own);
    assert_eq!(window.settings().unwrap(), settings);
    assert!(is_refused(window.listen(native)));
    assert!(is_refused(window.preview(settings.1.clone())));
    // What is changed now counts later.
    window.save(window.with_part(native, with_dpi(copies(), 1600)));
    assert!(window.mouse(Path::Native).in_use.is_none());
    window.resume().unwrap();
    other.until("in use again", is_used);
    let is_new = |m: &MouseState| m.speed.dpi == Some(1600);
    window.until_mouse(native, "the new speed", is_new);
}

pub fn programs_begin_with_the_latest(world: impl World) {
    let window = client(&world);
    window.state().unwrap();
    for (key, name) in [("game", "The Game"), ("mail", "Mail"), ("game", "The Game")] {
        world.in_front(key, name);
        let is_first = |_: &State| window.programs().unwrap()[0].key == key;
        window.until("the latest first", is_first);
    }
    let programs = window.programs().unwrap();
    assert_eq!(programs[0].name, "The Game");
    assert_eq!(programs[1].key, "mail");
    assert!(programs.is_sorted_by_key(|p| !p.recent), "{programs:?}");
    let mut keys: Vec<_> = programs.iter().map(|p| &p.key).collect();
    keys.sort();
    keys.dedup();
    assert_eq!(keys.len(), programs.len());
}

pub fn the_switch_to_start_with_the_system(world: impl World) {
    let (window, other) = (client(&world), client(&world));
    other.state().unwrap();
    assert!(window.state().unwrap().is_new, "nobody has decided yet");
    let Some(before) = window.state().unwrap().starts_with_system else {
        assert!(is_refused(window.start_with_system(true)));
        return;
    };
    for on in [!before, before] {
        window.start_with_system(on).unwrap();
        let now = window.state().unwrap().starts_with_system;
        assert_eq!(now, Some(on), "the answer comes when it is so");
        let is_so = |s: &State| s.starts_with_system == Some(on) && !s.is_new;
        other.until("switched", is_so);
    }
}

pub fn the_speed_of_the_desktop(world: impl World) {
    let (window, other) = (client(&world), client(&world));
    let generic = window.mouse(Path::Generic);
    let speed = generic.speed.desktop.expect("the desktop can change it");
    assert!(DESKTOP_SPEED.contains(&speed));
    other.state().unwrap();
    for speed in [*DESKTOP_SPEED.start(), 3, *DESKTOP_SPEED.end()] {
        window.set_desktop_speed(generic.key, speed).unwrap();
        other.until_mouse(generic.key, "faster", |m| m.speed.desktop == Some(speed));
    }
    for wrong in [DESKTOP_SPEED.start() - 1, DESKTOP_SPEED.end() + 1, i8::MAX] {
        assert!(is_refused(window.set_desktop_speed(generic.key, wrong)));
    }
    let now = window.mouse(Path::Generic);
    assert_eq!(now.speed.desktop, Some(*DESKTOP_SPEED.end()));
    assert!(!now.configured, "only the desktop has changed");
}

pub fn a_fix_leaves_the_settings_alone(world: impl World) {
    let window = client(&world);
    let mouse = window.begin(Path::Native, copies());
    let settings = window.settings().unwrap();
    let is_well = |m: &MouseState| m.link == Link::Connected && m.in_use.is_some();
    window.until_mouse(mouse, "taken over", is_well);
    for fix in [
        Fix::Reconnect(mouse),
        Fix::LookAgain,
        Fix::AskForKey,
        Fix::Close,
    ] {
        window.fix(fix).unwrap();
        window.until_mouse(mouse, "in use again", is_well);
    }
    assert_eq!(window.settings().unwrap(), settings);
    assert!(is_refused(window.fix(Fix::GivePermission)));
}

pub fn giving_back_can_be_undone(world: impl World) {
    let (window, other) = (client(&world), client(&world));
    let own = window.mouse(Path::Native).speed.dpi;
    let generic = window.begin(Path::Generic, copies());
    let mouse = window.begin(Path::Native, with_dpi(copies(), 1600));
    let model = window.model(mouse);
    window.save(window.with(|s| {
        add_a_game(s);
        s.change(&model, &"game".into()).report_rate_hz = Some(1000);
    }));
    let what = "taken over";
    window.until_mouse(mouse, what, |m| m.speed.dpi == Some(1600));
    let (_, before) = window.settings().unwrap();
    other.state().unwrap();
    let revision = window.give_back(mouse).unwrap();
    // In every profile. What is shared stays, and so does the other mouse.
    let mut after = before.clone();
    after.mice.remove(&model);
    for client in [&window, &other] {
        let is_free = |m: &MouseState| m.in_use.is_none() && m.speed.dpi == own;
        let now = client.until_mouse(mouse, "given back", is_free);
        assert!(!now.configured);
        assert_eq!(client.settings().unwrap(), (revision, after.clone()));
        client.until_mouse(generic, "not concerned", |m| m.in_use.is_some());
    }
    window.set_settings(revision, before).unwrap();
    window.until_mouse(mouse, what, |m| m.speed.dpi == Some(1600));
}

pub fn giving_back_restores_the_speed_of_the_desktop(world: impl World) {
    let window = client(&world);
    let own = window.mouse(Path::Generic);
    assert_eq!(own.speed.desktop_before, None);
    let mouse = own.key;
    // The second time begins like the first. Whether the mouse is ours makes no difference.
    for part in [None, Some(copies()), None] {
        if let Some(part) = part {
            window.begin(Path::Generic, part);
        }
        for speed in [3, 5] {
            window.set_desktop_speed(mouse, speed).unwrap();
            let is_set = |m: &MouseState| m.speed.desktop == Some(speed);
            let now = window.until_mouse(mouse, "another speed", is_set);
            assert_eq!(now.speed.desktop_before, own.speed.desktop);
        }
        window.give_back(mouse).unwrap();
        window.until_mouse(mouse, "its own speed", |m| m.speed == own.speed);
    }
}

pub fn everything_is_put_back_at_once(world: impl World) {
    let window = client(&world);
    let own = window.state().unwrap().mice;
    let native = window.begin(Path::Native, with_dpi(copies(), 1600));
    let generic = window.begin(Path::Generic, copies());
    window.set_desktop_speed(generic, 5).unwrap();
    let part = [(DESKTOP.to_owned(), copies())].into();
    window.save(window.with(|s| {
        add_a_game(s);
        s.mice.insert("usb-dead-beef".into(), part);
    }));
    let is_used = |s: &State| s.mice.iter().all(|m| m.in_use.is_some());
    let before = window.until("in use", is_used);
    assert!(before.mice.iter().any(|m| m.key == native));
    let revision = window.give_back_all().unwrap();
    let settings = window.settings().unwrap();
    assert_eq!(settings.0, revision);
    let mut only_shared = Settings::default();
    add_a_game(&mut only_shared);
    assert_eq!(settings.1, only_shared);
    let is_own = |m: &MouseState| {
        let own = own.iter().find(|o| o.key == m.key).unwrap();
        !m.configured && m.in_use.is_none() && m.speed == own.speed
    };
    window.until("all as before", |s| s.mice.iter().all(is_own));
}

pub fn one_speed_for_all_mice(world: impl OneSpeedWorld) {
    let window = client(&world);
    let native = window.mouse(Path::Native);
    let own = window.mouse(Path::Generic).speed;
    assert!(own.is_for_all && native.speed.is_for_all);
    assert_eq!(native.speed.desktop, None, "it has a DPI");
    assert!(is_refused(window.set_desktop_speed(native.key, 5)));
    assert_eq!(window.state().unwrap().changed_speed, ChangedSpeed::None);

    let generic = window.mouse(Path::Generic).key;
    window.set_desktop_speed(generic, 5).unwrap();
    let what = "another speed";
    window.until_mouse(generic, what, |m| m.speed.desktop == Some(5));
    window.give_back(native.key).unwrap();
    let now = window.state().unwrap();
    assert_eq!(
        now.changed_speed,
        ChangedSpeed::OfAll,
        "not that of this one"
    );
    // It stays for all others when that mouse has gone, and goes back without it.
    world.unplug(generic);
    let now = window.until("one mouse", |s| s.mice.len() == 1);
    assert_eq!(now.changed_speed, ChangedSpeed::OfAll);
    window.give_back_all().unwrap();
    window.until("as before", |s| s.changed_speed == ChangedSpeed::None);
}

/// What a mouse does by itself, while a client watches.
pub fn a_mouse_that_is_only_looked_at_can_be_watched(world: impl World) {
    let window = client(&world);
    let native = window.mouse(Path::Native);
    for path in [Path::Native, Path::Generic] {
        let mouse = window.mouse(path);
        window.watch(mouse.key).unwrap();
        for down in [true, false] {
            world.button(mouse.key, &back(), down);
            let button = mouse.mouse.canonical(&back());
            let pressed = Event::Pressed(ButtonEvent { button, down });
            assert_eq!(window.event(), pressed);
        }
        assert!(world.has_acted(), "it did its own work");
        assert_eq!(window.mouse(path).in_use, None);
    }
    // Its own DPI button.
    window.watch(native.key).unwrap();
    let own = native.own_dpi.expect("its own steps");
    let next = Some(own.stages[own.active + 1]);
    world.button(native.key, &"dpi_up".into(), true);
    world.button(native.key, &"dpi_up".into(), false);
    let is_next = |m: &MouseState| m.speed.dpi == next;
    let now = window.until_mouse(native.key, "its next step", is_next);
    assert_eq!(now.own_dpi.unwrap().active, own.active + 1);
    assert!(!now.configured && now.in_use.is_none());
}

fn is_no_touchpad<T>(result: Result<T>) -> bool {
    matches!(result, Err(Error::NoSuchTouchpad))
}

pub fn without_a_touchpad_there_is_nothing_about_one(world: impl World) {
    let window = client(&world);
    let before = window.state().unwrap();
    assert_eq!((&before.touchpads, &before.no_touchpads), (&vec![], &None));
    let nobody = TouchpadKey(1);
    assert!(is_no_touchpad(
        window.set_touchpad(nobody, TouchpadSettings::default())
    ));
    assert!(is_no_touchpad(window.fix(Fix::TouchpadOn(nobody))));
    assert!(is_refused(window.fix(Fix::TouchpadSettings)));
    window.look_at_desktop().unwrap();
    assert_eq!(window.state().unwrap(), before);
}

/// What it offers, each setting alone and with a value that it does not have now.
fn changes(now: &TouchpadSettings) -> Vec<TouchpadSettings> {
    let nothing = TouchpadSettings::default();
    let other = |is_on: Option<bool>| is_on.map(|on| !on);
    let last = SCROLL_SPEEDS.len() as u8 - 1;
    let all = [
        TouchpadSettings {
            speed: now.speed.map(|s| if s == 5 { 4 } else { 5 }),
            ..nothing
        },
        TouchpadSettings {
            natural_scroll: other(now.natural_scroll),
            ..nothing
        },
        TouchpadSettings {
            scroll_speed: now.scroll_speed.map(|s| if s == last { 0 } else { s + 1 }),
            ..nothing
        },
        TouchpadSettings {
            tap_to_click: other(now.tap_to_click),
            ..nothing
        },
        TouchpadSettings {
            ignore_while_typing: other(now.ignore_while_typing),
            ..nothing
        },
        TouchpadSettings {
            two_finger_right_click: other(now.two_finger_right_click),
            ..nothing
        },
    ];
    all.into_iter().filter(|s| *s != nothing).collect()
}

/// `over`, and what it leaves alone from `under`.
fn onto(over: TouchpadSettings, under: TouchpadSettings) -> TouchpadSettings {
    TouchpadSettings {
        speed: over.speed.or(under.speed),
        natural_scroll: over.natural_scroll.or(under.natural_scroll),
        scroll_speed: over.scroll_speed.or(under.scroll_speed),
        tap_to_click: over.tap_to_click.or(under.tap_to_click),
        ignore_while_typing: over.ignore_while_typing.or(under.ignore_while_typing),
        two_finger_right_click: over.two_finger_right_click.or(under.two_finger_right_click),
    }
}

/// From `all` those that `which` has.
fn only(which: TouchpadSettings, all: TouchpadSettings) -> TouchpadSettings {
    TouchpadSettings {
        speed: which.speed.and(all.speed),
        natural_scroll: which.natural_scroll.and(all.natural_scroll),
        scroll_speed: which.scroll_speed.and(all.scroll_speed),
        tap_to_click: which.tap_to_click.and(all.tap_to_click),
        ignore_while_typing: which.ignore_while_typing.and(all.ignore_while_typing),
        two_finger_right_click: { which.two_finger_right_click }.and(all.two_finger_right_click),
    }
}

pub fn a_touchpad_is_shown_beside_the_mice(world: impl TouchpadWorld) {
    let window = client(&world);
    let touchpad = window.until_touchpad("a touchpad", |_| true);
    let state = window.state().unwrap();
    assert_eq!(state.no_touchpads, None);
    assert_eq!(state.mice.len(), 2);
    assert!(touchpad.is_on && !touchpad.not_taken);
    assert_eq!(touchpad.off_with_mouse, world.has_off_with_mouse());
    assert!(!touchpad.desktop.is_empty());
    assert_eq!(
        touchpad.name.is_empty(),
        touchpad.which == WhichTouchpad::All
    );
    assert!(!changes(&touchpad.now).is_empty());
    assert_eq!(touchpad.check(&touchpad.now), Ok(()), "values that exist");
    assert_eq!(touchpad.before, TouchpadSettings::default());
}

pub fn a_touchpad_is_changed_and_put_back(world: impl TouchpadWorld) {
    let (window, other) = (client(&world), client(&world));
    let own = window.until_touchpad("a touchpad", |_| true);
    let mice = window.state().unwrap().mice;
    other.state().unwrap();
    for wanted in changes(&own.now) {
        let changed = onto(wanted, own.now);
        window.set_touchpad(own.key, wanted).unwrap();
        // A second click may come before the desktop has answered.
        assert_eq!(window.state().unwrap().touchpads[0].now, changed);
        let is_so = |t: &TouchpadState| t.now == changed && t.before == only(wanted, own.now);
        for client in [&window, &other] {
            client.until_touchpad(&format!("{wanted:?}"), is_so);
        }
        // Undo.
        let last = only(wanted, own.now);
        window.set_touchpad(own.key, last).unwrap();
        window.until_touchpad("as before", |t| *t == own);
    }

    // The oldest value counts, however often it is changed.
    let all = changes(&own.now).into_iter().rev().reduce(onto).unwrap();
    window.set_touchpad(own.key, all).unwrap();
    for speed in [-7, 2] {
        let speed = Some(speed);
        let faster = TouchpadSettings { speed, ..all };
        window.set_touchpad(own.key, faster).unwrap();
        let now = window.until_touchpad("another speed", |t| t.now.speed == speed);
        assert_eq!(now.before, own.now);
    }
    window.set_touchpad(own.key, own.now).unwrap();
    window.until_touchpad("as it was before Ratonera", |t| *t == own);
    assert_eq!(window.state().unwrap().mice, mice, "nothing to do with it");
}

pub fn what_a_touchpad_does_not_offer_is_refused(world: impl TouchpadWorld) {
    let window = client(&world);
    let own = window.until_touchpad("a touchpad", |_| true);
    let nothing = TouchpadSettings::default();
    let speed = |speed| TouchpadSettings {
        speed: Some(speed),
        ..nothing
    };
    let scroll_speed = |place| TouchpadSettings {
        scroll_speed: Some(place),
        ..nothing
    };
    let mut wrong = vec![
        speed(DESKTOP_SPEED.start() - 1),
        speed(DESKTOP_SPEED.end() + 1),
        speed(i8::MIN),
        scroll_speed(SCROLL_SPEEDS.len() as u8),
        scroll_speed(u8::MAX),
    ];
    // Such as the scroll speed on GNOME.
    if own.now.scroll_speed.is_none() {
        wrong.extend((0..SCROLL_SPEEDS.len() as u8).map(scroll_speed));
    }
    for wrong in wrong {
        // Not even what is right beside it.
        let beside = changes(&own.now).into_iter().map(|c| onto(wrong, c));
        for wanted in beside.chain([wrong]) {
            assert!(is_refused(window.set_touchpad(own.key, wanted)));
        }
    }
    let nobody = TouchpadKey(own.key.0 + 1);
    assert!(is_no_touchpad(window.set_touchpad(nobody, own.now)));
    assert!(is_no_touchpad(window.fix(Fix::TouchpadOn(nobody))));
    window.set_touchpad(own.key, nothing).unwrap();
    assert_eq!(window.state().unwrap().touchpads, [own]);
}

pub fn what_the_person_changes_in_the_desktop_is_theirs(world: impl TouchpadWorld) {
    let window = client(&world);
    let own = window.until_touchpad("a touchpad", |_| true);
    let ours = changes(&own.now);
    for theirs in changes(&own.now) {
        // It counts from the next look on. What we changed besides can still be put back.
        let all = ours.iter().copied().reduce(onto).unwrap();
        window.set_touchpad(own.key, all).unwrap();
        window.until_touchpad("all changed", |t| t.now == all && t.before == own.now);
        let back = only(theirs, own.now);
        world.change_in_desktop(own.key, back);
        window.look_at_desktop().unwrap();
        let shown = onto(back, all);
        let now = window.until_touchpad("theirs", |t| t.now == shown);
        assert_eq!(only(theirs, now.before), TouchpadSettings::default());
        assert_eq!(onto(now.before, back), own.now);
        window.set_touchpad(own.key, now.before).unwrap();
        window.until_touchpad("as before", |t| *t == own);
    }

    // We change what they have just changed, without having looked: ours counts, and theirs is what
    // was before.
    let to = |speed| TouchpadSettings {
        speed: Some(speed),
        ..TouchpadSettings::default()
    };
    window.set_touchpad(own.key, to(3)).unwrap();
    world.change_in_desktop(own.key, to(-4));
    window.set_touchpad(own.key, to(6)).unwrap();
    let is_so = |t: &TouchpadState| t.now.speed == Some(6) && t.before == to(-4);
    window.until_touchpad("the last one wins", is_so);
}

/// The window looks when it hears of a change, too: it would never end.
pub fn looking_at_a_touchpad_tells_only_what_is_new(world: impl TouchpadWorld) {
    let window = client(&world);
    let own = window.until_touchpad("a touchpad", |_| true);
    window.was_told();
    window.look_at_desktop().unwrap();
    assert!(!window.was_told(), "nothing is different");
    let change = changes(&own.now)[0];
    world.change_in_desktop(own.key, change);
    window.look_at_desktop().unwrap();
    let is_so = |t: &TouchpadState| t.now == onto(change, own.now);
    window.until_touchpad("what is different", is_so);
}

pub fn a_desktop_that_does_not_take_a_change(world: impl TouchpadWorld) {
    let window = client(&world);
    let own = window.until_touchpad("a touchpad", |_| true);
    for wanted in changes(&own.now) {
        world.takes_changes(own.key, false);
        window.set_touchpad(own.key, wanted).unwrap();
        let now = window.until_touchpad("not taken", |t| t.not_taken);
        assert_eq!((now.now, now.before), (own.now, own.before));
        world.takes_changes(own.key, true);
        window.set_touchpad(own.key, wanted).unwrap();
        let is_so = |t: &TouchpadState| t.now == onto(wanted, own.now) && !t.not_taken;
        window.until_touchpad("taken now", is_so);
        window.set_touchpad(own.key, own.now).unwrap();
        window.until_touchpad("as before", |t| *t == own);
    }
}

/// The main rule. Whatever a client asks for, in any order and with any value.
pub fn nothing_switches_a_touchpad_off(world: impl TouchpadWorld) {
    let window = client(&world);
    let own = window.until_touchpad("a touchpad", |_| true);
    let nothing = TouchpadSettings::default();
    let speeds = DESKTOP_SPEED.map(|speed| TouchpadSettings {
        speed: Some(speed),
        ..nothing
    });
    let scroll_speeds = (0..SCROLL_SPEEDS.len() as u8).map(|place| TouchpadSettings {
        scroll_speed: Some(place),
        ..nothing
    });
    let switches = [true, false].into_iter().flat_map(|on| {
        let all = [
            TouchpadSettings {
                natural_scroll: Some(on),
                ..nothing
            },
            TouchpadSettings {
                tap_to_click: Some(on),
                ..nothing
            },
            TouchpadSettings {
                ignore_while_typing: Some(on),
                ..nothing
            },
            TouchpadSettings {
                two_finger_right_click: Some(on),
                ..nothing
            },
            TouchpadSettings {
                natural_scroll: Some(on),
                tap_to_click: Some(on),
                ignore_while_typing: Some(on),
                two_finger_right_click: own.now.two_finger_right_click.and(Some(on)),
                ..nothing
            },
        ];
        all.into_iter()
    });
    let is_on = |what: &str| {
        let now = window.state().unwrap().touchpads.remove(0);
        assert!(now.is_on && world.is_touchpad_on(own.key), "{what}");
        // Another way to be left without a pointer.
        let is_set = world.has_off_with_mouse();
        assert_eq!(now.off_with_mouse, is_set, "the person's own: {what}");
        now
    };
    for wanted in speeds.chain(scroll_speeds).chain(switches) {
        if own.check(&wanted).is_err() {
            continue;
        }
        window.set_touchpad(own.key, wanted).unwrap();
        let what = format!("{wanted:?}");
        window.until_touchpad(&what, |t| onto(wanted, t.now) == t.now);
        is_on(&what);
    }
    let mouse = window.begin(Path::Generic, copies());
    window.save(window.with(add_a_game));
    let fixes = [
        Fix::TouchpadOn(own.key),
        Fix::TouchpadSettings,
        Fix::LookAgain,
        Fix::Reconnect(mouse),
        Fix::AskForKey,
        Fix::Close,
    ];
    for fix in fixes {
        let before = is_on("before a fix");
        window.fix(fix).unwrap();
        assert_eq!(is_on(&format!("{fix:?}")), before);
    }
    window.stop_macros().unwrap();
    world.in_front("game", "The Game");
    window.until("in the game", |s| s.profile.id.as_str() == "game");
    is_on("during a game");
    window.pause().unwrap();
    is_on("paused");
    window.resume().unwrap();
    window.give_back(mouse).unwrap();
    is_on("the mouse was given back");
    window.set_touchpad(own.key, own.now).unwrap();
    window.until_touchpad("as before", |t| t.now == own.now);
    is_on("as before");
}

pub fn a_touchpad_that_is_off_is_switched_on(world: impl TouchpadWorld) {
    let window = client(&world);
    let own = window.until_touchpad("a touchpad", |_| true);
    let change = changes(&own.now)[0];
    window.set_touchpad(own.key, change).unwrap();
    let is_so = |t: &TouchpadState| t.before == only(change, own.now);
    let changed = window.until_touchpad("changed by us", is_so);

    world.switch_touchpad(own.key, false);
    window.look_at_desktop().unwrap();
    let off = window.until_touchpad("off", |t| !t.is_on);
    assert_eq!((off.now, off.before), (changed.now, changed.before));
    // Its settings do not switch it on behind the person's back.
    let back = only(change, own.now);
    window.set_touchpad(own.key, back).unwrap();
    window.until_touchpad("a setting", |t| t.now == own.now);
    assert!(!world.is_touchpad_on(own.key));

    window.fix(Fix::TouchpadOn(own.key)).unwrap();
    let on = window.until_touchpad("on", |t| t.is_on);
    assert!(world.is_touchpad_on(own.key));
    assert_eq!((on.now, on.before), (own.now, own.before), "nothing else");
}

/// One `#[test]` for each part of the contract, every one with a new world.
#[macro_export]
macro_rules! contract_tests {
    ($world:expr) => {
        $crate::contract_tests! { $world =>
            mice_for_which_nothing_was_changed_are_only_shown
            a_mouse_that_is_only_looked_at_can_be_watched
            the_first_change_takes_the_mouse_over
            taking_the_last_change_back_hands_the_mouse_back
            two_writers_do_not_overwrite_each_other
            wrong_settings_change_nothing
            what_an_absent_mouse_has_is_kept
            a_mouse_that_is_not_there
            a_preview_is_applied_and_not_saved
            a_preview_ends_by_itself
            lights_that_a_mouse_cannot_do_are_left_out_and_said
            a_light_effect_is_tried_and_ends_with_the_window
            the_report_rate_of_a_game_does_not_stay_behind
            the_battery_is_told
            stopping_all_macros_changes_nothing_else
            watching_sees_the_buttons_do_their_work
            a_dpi_button_moves_the_speed
            a_button_chooses_the_profile_for_all_mice
            each_profile_keeps_the_step_that_a_button_chose
            the_button_for_profiles_goes_through_ours_when_there_are_two
            listening_hears_the_buttons_instead_of_their_work
            listening_ends_by_itself
            finding_buttons_begins_with_the_left_one
            finding_buttons_ends_by_itself
            a_mouse_is_added_and_forgotten
            what_cannot_be_added_is_refused
            settings_stay_when_a_mouse_is_added
            all_settings_are_brought_in_and_taken_back
            what_cannot_be_brought_in_changes_nothing
            what_does_not_fit_is_left_out_and_the_rest_counts
            the_profile_follows_the_program_in_front
            a_mouse_without_its_own_in_a_profile_follows_desktop
            paused_every_mouse_works_by_itself
            programs_begin_with_the_latest
            the_switch_to_start_with_the_system
            the_speed_of_the_desktop
            a_fix_leaves_the_settings_alone
            giving_back_can_be_undone
            giving_back_restores_the_speed_of_the_desktop
            everything_is_put_back_at_once
            without_a_touchpad_there_is_nothing_about_one
        }
    };
    ($world:expr => $($name:ident)*) => {
        $(#[test]
        fn $name() {
            $crate::contract::$name($world);
        })*
    };
}

/// Where the desktop has one pointer speed for all mice, with a [`OneSpeedWorld`].
#[macro_export]
macro_rules! one_speed_contract_tests {
    ($world:expr) => {
        $crate::contract_tests! { $world =>
            the_speed_of_the_desktop
            giving_back_restores_the_speed_of_the_desktop
            everything_is_put_back_at_once
            one_speed_for_all_mice
        }
    };
}

/// The same for touchpads, with a [`TouchpadWorld`].
#[macro_export]
macro_rules! touchpad_contract_tests {
    ($world:expr) => {
        $crate::contract_tests! { $world =>
            a_touchpad_is_shown_beside_the_mice
            a_touchpad_is_changed_and_put_back
            what_a_touchpad_does_not_offer_is_refused
            what_the_person_changes_in_the_desktop_is_theirs
            looking_at_a_touchpad_tells_only_what_is_new
            a_desktop_that_does_not_take_a_change
            nothing_switches_a_touchpad_off
            a_touchpad_that_is_off_is_switched_on
        }
    };
}
