//! The contract of `ratonera-ipc`, held against the core of the service with simulated mice.
//! Everything runs one after the other and on simulated time, with and without a bus in between.
use crate::common::*;
use ratonera_daemon::core::Core;
use ratonera_daemon::desktop;
use ratonera_daemon::host::Shared;
use ratonera_daemon::orders::speed::SpeedKeeper;
use ratonera_daemon::orders::touchpad::{self, Ask, Clicks, Model, Said, Setting, Value};
use ratonera_daemon::orders::{App, Order};
use ratonera_daemon::own_files;
use ratonera_daemon::simulated::Simulated;
use ratonera_daemon::store::Store;
use ratonera_daemon::{Command, MouseLoop, Notice};
use ratonera_fakes::PrivateBus;
use ratonera_fakes::desktop::{self as fake, KWin, Kind};
use ratonera_fakes::gnome::Gnome;
use ratonera_ipc::contract::{OneSpeedWorld, TouchpadWorld, World};
use ratonera_ipc::*;
use ratonera_model::clock::FakeClock;
use ratonera_model::ipc::{MouseKey, TouchpadKey};
use ratonera_model::{
    Action, AllSettings, BTN_SIDE, ButtonId, DESKTOP, Description, Macro, MacroMode, MacroStep,
    ProfileId, Settings,
};
use ratonera_sim::hidpp::{Action as Sim, Battery};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

/// The service without threads: what `shell` does, by hand.
#[derive(Clone)]
pub struct Computer {
    pub shared: Shared,
    pub desk: Arc<Mutex<Desktop>>,
}

pub struct Desktop {
    clock: FakeClock,
    pub sims: BTreeMap<String, Simulated>,
    running: BTreeMap<MouseKey, (String, u32, MouseLoop)>,
    pub launched: Vec<String>,
    pub stopped: bool,
    pub notified: Vec<String>,
    /// On the screen for a moment.
    pub shown: Vec<String>,
    touchpads: Option<Talk>,
    /// Of its files, until the end.
    pub dir: Dir,
}

impl Computer {
    pub fn new() -> Self {
        let dir = Dir::new();
        let sims = [
            ("a", g502(telling(true), &dir)),
            ("b", Simulated::any_brand()),
        ];
        Self::with(sims.map(|(p, s)| (p.to_owned(), s)).into(), dir)
    }

    /// As on GNOME.
    fn with_one_speed() -> Self {
        let world = Self::new();
        world.shared.with(|core| {
            core.speed_is_kept_by(SpeedKeeper::Gnome);
            core.desktop_speed(None, Some(0.0));
        });
        world
    }

    pub fn with(sims: BTreeMap<String, Simulated>, dir: Dir) -> Self {
        let clock = FakeClock::default();
        let store = Store::new(&dir.0.join("config"), &dir.0.join("state"));
        let core = Core::new(Arc::new(clock.clone()), store);
        let installed = || {
            let game = |key: &str, name: &str| Program {
                key: key.into(),
                name: name.into(),
                recent: false,
            };
            vec![
                game("steam_app_427520", "Factorio"),
                game("game", "The Game"),
            ]
        };
        // There is a switch, and it does what it should.
        let switch_start = |on| Ok(Ok(on));
        let world = Computer {
            shared: Shared::new(core, || {}, installed, switch_start, |_| Ok(())),
            desk: Arc::new(Mutex::new(Desktop {
                clock,
                sims,
                running: BTreeMap::new(),
                launched: vec![],
                stopped: false,
                notified: vec![],
                shown: vec![],
                touchpads: None,
                dir,
            })),
        };
        world.shared.with(|core| core.starts_with_system(Ok(false)));
        world.look();
        for key in world.state().mice.iter().map(|m| m.key) {
            let generic = |m: &&MouseState| m.key == key && m.own_dpi.is_none();
            if world.state().mice.iter().find(generic).is_some() {
                world
                    .shared
                    .with(|core| core.desktop_speed(Some(key), Some(0.0)));
            }
        }
        world.in_front("desktop", "Desktop");
        world
    }

    pub fn state(&self) -> State {
        self.shared.with(|core| core.state())
    }

    pub fn look(&self) {
        self.look_at(&mut self.desk.lock().unwrap());
        self.settle();
    }

    fn look_at(&self, desk: &mut Desktop) {
        let files = own_files::read_all(&desk.dir.0.join("config/devices"));
        let own = self.shared.with(|core| core.own_files(files));
        let sims = desk.sims.iter_mut();
        let all = sims.map(|(place, sim)| {
            *sim = sim.described(&own);
            sim.seen(place)
        });
        let all = all.collect();
        self.shared.with(|core| core.seen(all));
    }

    /// These are all that Linux has now.
    pub fn touchpads(&self, found: Vec<touchpad::Found>) {
        self.shared.with(|core| core.touchpads(found));
        self.settle();
    }

    /// Carries out what there is to do, and gives the mice the time for it.
    pub fn settle(&self) {
        let mut desk = self.desk.lock().unwrap();
        loop {
            let orders = self.shared.with(Core::take_orders);
            if orders.is_empty() {
                return;
            }
            for order in orders {
                self.carry_out(&mut desk, order);
            }
            self.run(&mut desk, S);
        }
    }

    fn carry_out(&self, desk: &mut Desktop, order: Order) {
        match order {
            Order::Start {
                key,
                run,
                place,
                config,
                steps,
                ..
            } => {
                if let Some((_, _, mut old)) = desk.running.remove(&key) {
                    let _ = old.handle(Command::Stop);
                }
                if let Some(sim) = desk.sims.get(&place) {
                    let mouse = sim.start(config).with_steps(steps);
                    desk.running.insert(key, (place, run, mouse));
                }
            }
            Order::Send(key, command) => {
                let (_, _, mouse) = desk.running.get_mut(&key).unwrap();
                let _ = mouse.handle(command);
            }
            Order::End(key) => {
                let ended = desk.running.remove(&key);
                let _ = ended.map(|(_, _, mut mouse)| mouse.handle(Command::Stop));
            }
            Order::Look => self.look_at(desk),
            Order::LookAtStart | Order::LookAtSpeeds | Order::HoldKey(_) => {}
            Order::Launch { program, .. } => desk.launched.push(program),
            Order::Notify { title, .. } => desk.notified.push(title),
            Order::Show(text) => desk.shown.push(text),
            Order::DesktopSpeed(key, speed) | Order::DesktopSpeedBack(key, speed) => {
                self.shared.with(|core| {
                    core.speed_order_is_done(key);
                    core.desktop_speed(key, Some(speed));
                });
            }
            Order::Touchpad(ask) => {
                let talk = desk.touchpads.as_ref().expect("nobody has a touchpad");
                talk.ask(ask, |said| {
                    self.shared.with(|core| core.touchpad_said(said));
                });
            }
            Order::Stop => {
                desk.stopped = true;
                for (_, _, mouse) in desk.running.values_mut() {
                    let _ = mouse.handle(Command::Stop);
                }
            }
        }
    }

    fn run(&self, desk: &mut Desktop, time: Duration) {
        let sims = &desk.sims;
        let mut ended = vec![];
        for (key, (place, run, mouse)) in &mut desk.running {
            let end = sims[place].run(mouse, time);
            let mut news = mouse.take_news();
            if let Err(end) = end {
                news.push(Notice::Ended(end));
                ended.push(*key);
            }
            for notice in news {
                self.shared.with(|core| core.noticed(*key, *run, notice));
            }
        }
        ended
            .into_iter()
            .for_each(|key| drop(desk.running.remove(&key)));
        desk.clock.advance(time);
        self.shared.with(Core::tick);
    }

    pub fn dir(&self) -> std::path::PathBuf {
        self.desk.lock().unwrap().dir.0.clone()
    }

    pub fn sim(&self, mouse: MouseKey) -> Simulated {
        let desk = self.desk.lock().unwrap();
        desk.sims[&desk.running[&mouse].0].clone()
    }
}

impl World for Computer {
    fn connect(&self, listener: Listener) -> Box<dyn Session> {
        Host::connect(self, listener)
    }

    fn button(&self, mouse: MouseKey, button: &ButtonId, down: bool) {
        self.sim(mouse).button(button, down);
        World::pass(self, 50 * MS);
    }

    fn has_acted(&self) -> bool {
        let desk = self.desk.lock().unwrap();
        desk.sims.values().any(|sim| {
            let frames = sim.desktop.take().into_iter();
            frames.flat_map(|(_, frame)| frame).count() > 0
        })
    }

    fn switch(&self, mouse: MouseKey, on: bool) {
        let action = if on { Sim::SwitchOn } else { Sim::SwitchOff };
        logitech(&self.sim(mouse)).act(action);
        World::pass(self, 5 * S);
    }

    fn battery(&self, mouse: MouseKey, percent: u8, charging: bool) {
        let battery = Battery { percent, charging };
        logitech(&self.sim(mouse)).act(Sim::Battery(battery));
        World::pass(self, 50 * MS);
    }

    fn in_front(&self, key: &str, name: &str) {
        let app = App {
            keys: vec![key.into()],
            name: name.into(),
            is_ours: false,
        };
        self.shared.with(|core| core.front(Some(app)));
        World::pass(self, 200 * MS);
    }

    /// In steps, because what one mouse does can concern another.
    fn pass(&self, time: Duration) {
        let mut left = time;
        while !left.is_zero() {
            let step = left.min(S);
            self.run(&mut self.desk.lock().unwrap(), step);
            self.settle();
            left -= step;
        }
    }
}

/// Every session of it lets the service work after each call.
impl Host for Computer {
    fn connect(&self, listener: Listener) -> Box<dyn Session> {
        Box::new(Settled {
            session: Some(Host::connect(&self.shared, listener)),
            world: self.clone(),
        })
    }

    fn stop(&self) {
        self.shared.stop();
        self.settle();
    }
}

struct Settled {
    session: Option<Box<dyn Session>>,
    world: Computer,
}

impl Settled {
    fn then<T>(&self, act: impl FnOnce(&dyn Session) -> T) -> T {
        let result = act(self.session.as_deref().unwrap());
        self.world.settle();
        result
    }
}

impl Drop for Settled {
    fn drop(&mut self) {
        drop(self.session.take());
        self.world.settle();
    }
}

impl Session for Settled {
    fn state(&self) -> Result<State> {
        self.then(|s| s.state())
    }
    fn settings(&self) -> Result<(Revision, Settings)> {
        self.then(|s| s.settings())
    }
    fn set_settings(&self, on: Revision, settings: Settings) -> Result<Revision> {
        self.then(|s| s.set_settings(on, settings))
    }
    fn all_settings(&self) -> Result<AllSettings> {
        self.then(|s| s.all_settings())
    }
    fn bring_in(&self, all: AllSettings) -> Result<String> {
        self.then(|s| s.bring_in(all))
    }
    fn use_saved_dpi(&self, mouse: MouseKey) -> Result<()> {
        self.then(|s| s.use_saved_dpi(mouse))
    }
    fn set_desktop_speed(&self, mouse: MouseKey, speed: i8) -> Result<()> {
        self.then(|s| s.set_desktop_speed(mouse, speed))
    }
    fn preview(&self, settings: Settings) -> Result<()> {
        self.then(|s| s.preview(settings))
    }
    fn end_preview(&self) -> Result<()> {
        self.then(|s| s.end_preview())
    }
    fn watch(&self, mouse: MouseKey) -> Result<()> {
        self.then(|s| s.watch(mouse))
    }
    fn end_watching(&self) -> Result<()> {
        self.then(|s| s.end_watching())
    }
    fn listen(&self, mouse: MouseKey) -> Result<()> {
        self.then(|s| s.listen(mouse))
    }
    fn end_listening(&self, mouse: MouseKey) -> Result<()> {
        self.then(|s| s.end_listening(mouse))
    }
    fn find_buttons(&self, mouse: MouseKey) -> Result<()> {
        self.then(|s| s.find_buttons(mouse))
    }
    fn add_mouse(&self, mouse: MouseKey, description: Description) -> Result<()> {
        self.then(|s| s.add_mouse(mouse, description))
    }
    fn forget_mouse(&self, mouse: MouseKey) -> Result<()> {
        self.then(|s| s.forget_mouse(mouse))
    }
    fn share_mouse(&self, mouse: MouseKey) -> Result<SharedMouse> {
        self.then(|s| s.share_mouse(mouse))
    }
    fn choose_profile(&self, profile: Option<&ProfileId>) -> Result<()> {
        self.then(|s| s.choose_profile(profile))
    }
    fn pause(&self) -> Result<()> {
        self.then(|s| s.pause())
    }
    fn resume(&self) -> Result<()> {
        self.then(|s| s.resume())
    }
    fn stop_macros(&self) -> Result<()> {
        self.then(|s| s.stop_macros())
    }
    fn programs(&self) -> Result<Vec<Program>> {
        self.then(|s| s.programs())
    }
    fn start_with_system(&self, on: bool) -> Result<()> {
        self.then(|s| s.start_with_system(on))
    }
    fn fix(&self, fix: Fix) -> Result<()> {
        self.then(|s| s.fix(fix))
    }
    fn give_back(&self, mouse: MouseKey) -> Result<Revision> {
        self.then(|s| s.give_back(mouse))
    }
    fn give_back_all(&self) -> Result<Revision> {
        self.then(|s| s.give_back_all())
    }
    fn set_touchpad(&self, touchpad: TouchpadKey, wanted: TouchpadSettings) -> Result<()> {
        self.then(|s| s.set_touchpad(touchpad, wanted))
    }
    fn look_at_desktop(&self) -> Result<()> {
        self.then(|s| s.look_at_desktop())
    }
}

struct OverTheBus {
    world: Computer,
    _server: Server,
    bus: PrivateBus,
}

impl OverTheBus {
    fn new() -> Self {
        let (world, bus) = (Computer::new(), PrivateBus::start());
        let _server = serve(Arc::new(world.clone()), bus.address()).unwrap();
        OverTheBus {
            world,
            _server,
            bus,
        }
    }
}

impl World for OverTheBus {
    fn connect(&self, listener: Listener) -> Box<dyn Session> {
        Box::new(Client::connect(self.bus.address(), listener).unwrap())
    }
    fn button(&self, mouse: MouseKey, button: &ButtonId, down: bool) {
        World::button(&self.world, mouse, button, down);
    }
    fn has_acted(&self) -> bool {
        self.world.has_acted()
    }
    fn switch(&self, mouse: MouseKey, on: bool) {
        self.world.switch(mouse, on);
    }
    fn battery(&self, mouse: MouseKey, percent: u8, charging: bool) {
        self.world.battery(mouse, percent, charging);
    }
    fn in_front(&self, key: &str, name: &str) {
        self.world.in_front(key, name);
    }
    fn pass(&self, time: Duration) {
        World::pass(&self.world, time);
    }
}

mod direct {
    ratonera_ipc::contract_tests!(super::Computer::new());
}

mod over_the_bus {
    ratonera_ipc::contract_tests!(super::OverTheBus::new());
}

mod one_speed {
    ratonera_ipc::one_speed_contract_tests!(super::Computer::with_one_speed());
}

impl OneSpeedWorld for Computer {
    fn unplug(&self, mouse: MouseKey) {
        let mut desk = self.desk.lock().unwrap();
        let place = desk.running[&mouse].0.clone();
        desk.sims.remove(&place);
        drop(desk);
        self.look();
    }
}

/// Only here, because no macro plays in the made-up service.
#[test]
fn a_macro_goes_on_when_nothing_is_different_for_its_mouse() {
    type Change = fn(&mut Settings);
    let back = ButtonId::Linux(BTN_SIDE);
    for which in [0, 1] {
        let world = Computer::new();
        let session = World::connect(&world, Box::new(|_| {}));
        let mouse = session.state().unwrap().mice.remove(which);
        let save = |change: &dyn Fn(&mut Settings)| {
            let (revision, mut settings) = session.settings().unwrap();
            change(&mut settings);
            session.set_settings(revision, settings).unwrap();
            World::pass(&world, 5 * S);
        };
        save(&|s| {
            s.macros.push(Macro {
                id: "again".into(),
                name: "Again".into(),
                mode: MacroMode::Toggle,
                steps: vec![MacroStep::KeyDown { key: A }, MacroStep::Delay { ms: 100 }],
            });
            let desktop = s.change(&mouse.mouse.model(), &DESKTOP);
            let plays = Action::Macro { id: "again".into() };
            desktop.buttons.insert(back.clone(), plays);
        });
        let plays = || session.state().unwrap().plays_macro;
        for down in [true, false] {
            World::button(&world, mouse.key, &back, down);
        }
        assert!(plays());
        let changes: [(&str, Change); 5] = [
            ("automatic profiles", |s| s.auto_switch = false),
            ("on the screen", |s| s.on_screen = false),
            ("an app", |s| s.profiles[0].apps.push("mail".into())),
            ("a profile", |s| s.profiles[0].name = "Home".into()),
            ("a macro", |s| s.macros[0].name = "Often".into()),
        ];
        for (what, change) in changes {
            save(&change);
            assert!(plays(), "{}: {what}", mouse.mouse.name);
        }
        save(&|s| s.macros[0].steps.truncate(1));
        assert!(!plays(), "these are other steps");
    }
}

/// With the task for touchpads, which is the real one and has a private bus.
struct Talk {
    ask: UnboundedSender<Ask>,
    said: mpsc::Receiver<Said>,
    _us: fake::Program,
}

impl Talk {
    fn start(bus: &PrivateBus, path: String) -> Self {
        let us = fake::Program::start(bus);
        let (ask, asked) = unbounded_channel();
        let (tell, said) = mpsc::channel();
        let tell = move |what| drop(tell.send(what));
        us.spawn(desktop::touchpad::run(us.bus.clone(), path, asked, tell));
        Talk { ask, said, _us: us }
    }

    /// Waits for the answer. What the desktop says by itself can come before it, and looks the same
    /// as the answer to `Look`. So a question that nobody else asks comes after that one.
    fn ask(&self, ask: Ask, mut tell: impl FnMut(Said)) {
        self.ask.send(ask.clone()).unwrap();
        let nobodys = Some(Model {
            vendor: 0,
            product: 0,
            name: "The end".into(),
        });
        let is_look = matches!(ask, Ask::Found(_) | Ask::Look);
        if is_look {
            self.ask.send(Ask::SwitchOn(nobodys.clone())).unwrap();
        }
        loop {
            let said = self.said.recv_timeout(4 * S).expect("no answer");
            if is_look && said == Said::SwitchedOn(nobodys.clone(), None) {
                return;
            }
            let is_answer = match (&ask, &said) {
                (Ask::Change(asked), Said::Changed(change, _)) => asked == change,
                (Ask::SwitchOn(asked), Said::SwitchedOn(id, _)) => asked == id,
                _ => false,
            };
            tell(said);
            if is_answer {
                return;
            }
        }
    }
}

pub enum Desk {
    Kde(KWin),
    Gnome(Gnome),
    Mate(Gnome),
}

impl Desk {
    /// With `gsettings`.
    pub fn gnome(&self) -> Option<&Gnome> {
        match self {
            Desk::Kde(_) => None,
            Desk::Gnome(gnome) | Desk::Mate(gnome) => Some(gnome),
        }
    }
}

/// A laptop.
pub struct Laptop {
    pub world: Computer,
    pub desk: Desk,
    _bus: PrivateBus,
}

pub const TOUCHPAD: &str = "event9";

pub fn found(event: &str, touchpad: &fake::Touchpad) -> touchpad::Found {
    touchpad::Found {
        event: event.into(),
        model: Model {
            vendor: touchpad.vendor as u16,
            product: touchpad.product as u16,
            name: touchpad.name.clone(),
        },
    }
}

impl Laptop {
    pub fn kde() -> Self {
        Self::with(|bus| {
            let kwin = KWin::start(bus, Kind::Works);
            kwin.plug_touchpad(TOUCHPAD, fake::Touchpad::default());
            Desk::Kde(kwin)
        })
    }

    pub fn gnome() -> Self {
        Self::with(|bus| Desk::Gnome(Gnome::start(bus)))
    }

    pub fn cinnamon() -> Self {
        Self::with(|bus| Desk::Gnome(Gnome::cinnamon(bus)))
    }

    pub fn mate() -> Self {
        Self::with(|bus| Desk::Mate(Gnome::mate(bus)))
    }

    fn with(desk: impl FnOnce(&PrivateBus) -> Desk) -> Self {
        let (world, bus) = (Computer::new(), PrivateBus::start());
        let desk = desk(&bus);
        let path = desk.gnome().map_or_else(String::new, Gnome::path);
        world.desk.lock().unwrap().touchpads = Some(Talk::start(&bus, path));
        world.touchpads(vec![found(TOUCHPAD, &fake::Touchpad::default())]);
        Laptop {
            world,
            desk,
            _bus: bus,
        }
    }

    /// The person changes it there. Nobody is told.
    pub fn person(&self, setting: Setting, to: Value) {
        match (&self.desk, to) {
            (Desk::Kde(kwin), Value::Number(number)) => {
                kwin.touchpad(TOUCHPAD, |t| match setting {
                    Setting::Speed => t.speed = number,
                    _ => t.scroll_factor = number,
                });
            }
            (Desk::Kde(kwin), Value::Switch(on)) => {
                kwin.touchpad(TOUCHPAD, |t| match setting {
                    Setting::NaturalScroll => t.natural_scroll = on,
                    Setting::TapToClick => t.tap_to_click = on,
                    Setting::IgnoreWhileTyping => t.ignore_while_typing = Some(on),
                    _ => t.two_finger_right_click = Some(on),
                });
            }
            (Desk::Kde(_), Value::Clicks(_)) => panic!("KDE has a switch"),
            (Desk::Gnome(gnome), Value::Clicks(clicks)) => {
                let name = CLICKS.iter().find(|(c, _)| *c == clicks).unwrap().1;
                gnome.write(key_of(setting), name);
            }
            (Desk::Gnome(gnome), Value::Number(number)) => {
                gnome.write(key_of(setting), &format!("{number:?}"));
            }
            (Desk::Mate(mate), Value::Clicks(clicks)) => {
                let button = if clicks == Clicks::Fingers { "3" } else { "0" };
                mate.write("two-finger-click", button);
            }
            (Desk::Mate(mate), Value::Number(number)) => {
                let number = (number + 1.0) * 4.5 + 1.0;
                mate.write("motion-acceleration", &format!("{number:?}"));
            }
            (Desk::Gnome(gnome) | Desk::Mate(gnome), Value::Switch(on)) => {
                gnome.write(key_of(setting), &on.to_string());
            }
        }
    }

    /// What the desktop has.
    pub fn has(&self, setting: Setting) -> Value {
        match &self.desk {
            Desk::Kde(kwin) => {
                let now = kwin.touchpad(TOUCHPAD, |_| {});
                match setting {
                    Setting::Speed => Value::Number(now.speed),
                    Setting::ScrollSpeed => Value::Number(now.scroll_factor),
                    Setting::NaturalScroll => Value::Switch(now.natural_scroll),
                    Setting::TapToClick => Value::Switch(now.tap_to_click),
                    Setting::IgnoreWhileTyping => {
                        Value::Switch(now.ignore_while_typing == Some(true))
                    }
                    Setting::TwoFingerRightClick => {
                        Value::Switch(now.two_finger_right_click == Some(true))
                    }
                }
            }
            Desk::Gnome(gnome) => match gnome.read(key_of(setting)).as_str() {
                "true" => Value::Switch(true),
                "false" => Value::Switch(false),
                other => match CLICKS.iter().find(|(_, name)| *name == other) {
                    Some((clicks, _)) => Value::Clicks(*clicks),
                    None => Value::Number(other.parse().unwrap()),
                },
            },
            Desk::Mate(mate) => match setting {
                Setting::Speed => {
                    let number: f64 = mate.read("motion-acceleration").parse().unwrap();
                    let is_untouched = number == -1.0;
                    let speed = (number - 1.0) / 4.5 - 1.0;
                    Value::Number(if is_untouched { 0.0 } else { speed })
                }
                Setting::TwoFingerRightClick => {
                    let is_right = mate.read("two-finger-click") == "3";
                    Value::Clicks([Clicks::Areas, Clicks::Fingers][usize::from(is_right)])
                }
                _ => Value::Switch(mate.read(key_of(setting)) == "true"),
            },
        }
    }

    /// Everything that was written, as `name value`.
    pub fn writes(&self) -> Vec<String> {
        match &self.desk {
            Desk::Kde(kwin) => kwin.writes(),
            Desk::Gnome(gnome) | Desk::Mate(gnome) => gnome.writes(),
        }
    }
}

const CLICKS: [(Clicks, &str); 4] = [
    (Clicks::Default, "'default'"),
    (Clicks::None, "'none'"),
    (Clicks::Areas, "'areas'"),
    (Clicks::Fingers, "'fingers'"),
];

fn key_of(setting: Setting) -> &'static str {
    match setting {
        Setting::Speed => "speed",
        Setting::NaturalScroll => "natural-scroll",
        Setting::ScrollSpeed => "scroll-speed",
        Setting::TapToClick => "tap-to-click",
        Setting::IgnoreWhileTyping => "disable-while-typing",
        Setting::TwoFingerRightClick => "click-method",
    }
}

impl World for Laptop {
    fn connect(&self, listener: Listener) -> Box<dyn Session> {
        World::connect(&self.world, listener)
    }
    fn button(&self, mouse: MouseKey, button: &ButtonId, down: bool) {
        World::button(&self.world, mouse, button, down);
    }
    fn has_acted(&self) -> bool {
        self.world.has_acted()
    }
    fn switch(&self, mouse: MouseKey, on: bool) {
        self.world.switch(mouse, on);
    }
    fn battery(&self, mouse: MouseKey, percent: u8, charging: bool) {
        self.world.battery(mouse, percent, charging);
    }
    fn in_front(&self, key: &str, name: &str) {
        self.world.in_front(key, name);
    }
    fn pass(&self, time: Duration) {
        World::pass(&self.world, time);
    }
}

impl TouchpadWorld for Laptop {
    fn change_in_desktop(&self, _: TouchpadKey, settings: TouchpadSettings) {
        let speed = settings.speed.map(|speed| f64::from(speed) / 10.0);
        let factor = settings.scroll_speed.map(|p| SCROLL_SPEEDS[usize::from(p)]);
        let clicks = |two: bool| match (&self.desk, two) {
            (Desk::Kde(_), two) => Value::Switch(two),
            (_, true) => Value::Clicks(Clicks::Fingers),
            (_, false) => Value::Clicks(Clicks::Areas),
        };
        let all = [
            (Setting::Speed, speed.map(Value::Number)),
            (
                Setting::NaturalScroll,
                settings.natural_scroll.map(Value::Switch),
            ),
            (Setting::ScrollSpeed, factor.map(Value::Number)),
            (
                Setting::TapToClick,
                settings.tap_to_click.map(Value::Switch),
            ),
            (
                Setting::IgnoreWhileTyping,
                settings.ignore_while_typing.map(Value::Switch),
            ),
            (
                Setting::TwoFingerRightClick,
                settings.two_finger_right_click.map(clicks),
            ),
        ];
        for (setting, value) in all {
            if let Some(value) = value {
                self.person(setting, value);
            }
        }
    }

    fn switch_touchpad(&self, _: TouchpadKey, on: bool) {
        match &self.desk {
            Desk::Kde(kwin) => drop(kwin.touchpad(TOUCHPAD, |t| t.is_on = on)),
            Desk::Gnome(gnome) | Desk::Mate(gnome) => gnome.switch_touchpads(on),
        }
    }

    fn is_touchpad_on(&self, _: TouchpadKey) -> bool {
        match &self.desk {
            Desk::Kde(kwin) => kwin.touchpad(TOUCHPAD, |_| {}).is_on,
            Desk::Gnome(gnome) | Desk::Mate(gnome) => gnome.are_touchpads_on(),
        }
    }

    fn takes_changes(&self, _: TouchpadKey, takes: bool) {
        match &self.desk {
            Desk::Kde(kwin) => drop(kwin.touchpad(TOUCHPAD, |t| t.takes_changes = takes)),
            Desk::Gnome(gnome) | Desk::Mate(gnome) => gnome.takes_changes(takes),
        }
    }

    fn has_off_with_mouse(&self) -> bool {
        !matches!(self.desk, Desk::Mate(_))
    }
}

mod touchpad_on_kde {
    ratonera_ipc::touchpad_contract_tests!(super::Laptop::kde());
}

mod touchpad_on_gnome {
    ratonera_ipc::touchpad_contract_tests!(super::Laptop::gnome());
}

mod touchpad_on_cinnamon {
    ratonera_ipc::touchpad_contract_tests!(super::Laptop::cinnamon());
}

mod touchpad_on_mate {
    ratonera_ipc::touchpad_contract_tests!(super::Laptop::mate());
}
