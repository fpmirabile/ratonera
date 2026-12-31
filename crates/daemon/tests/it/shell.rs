//! The service as it runs, with threads, real time and a bus, but with simulated mice and a made-up
//! desktop. What takes time by its nature is tested in `contract` and `core` instead.
use crate::common::*;
use ratonera_daemon::Twins;
use ratonera_daemon::battery;
use ratonera_daemon::desktop::apps::Places;
use ratonera_daemon::desktop::x11::X11;
use ratonera_daemon::orders::Seen;
use ratonera_daemon::orders::touchpad::Found;
use ratonera_daemon::shell::{self, Desktop, Mice, Outside, Reached};
use ratonera_daemon::simulated::Simulated;
use ratonera_daemon::store::Store;
use ratonera_fakes::PrivateBus;
use ratonera_fakes::desktop::{KWin, Kind, Logind, Program, Systemd};
use ratonera_fakes::gnome_shell::{Shell, json};
use ratonera_fakes::x11::{self, Computer};
use ratonera_input::find::Watch;
use ratonera_input::{InputEvent, OutputDevice};
use ratonera_ipc::{Client, Error, Fix, Link, MouseState, Session, State, Why};
use ratonera_model::ipc::Battery;
use ratonera_model::wake::Wakeup;
use ratonera_model::{
    Action, BTN_EXTRA, BTN_LEFT, BTN_SIDE, ButtonId, Config, DescribedButton, Description,
    DeviceSpec, LightEffect, Lighting, device,
};
use ratonera_sim::hidpp::{Action as Sim, Glow};
use std::fs;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub fn until(what: &str, mut is_it: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(4);
    while !is_it() {
        assert!(Instant::now() < end, "waited in vain: {what}");
        std::thread::sleep(2 * MS);
    }
}

/// Linux tells which buttons are down, so that already the first press counts.
pub fn mouse(state: &Path) -> Simulated {
    let spec = device::named("g502-x-plus").unwrap();
    Simulated::logitech(spec, telling(true), state)
}

/// Whether programs believe the key A to be down, after all that they have got until now.
fn has_a(sim: &Simulated, events: &mut Vec<(OutputDevice, InputEvent)>) -> bool {
    let frames = sim.desktop.take().into_iter();
    events.extend(frames.flat_map(|(device, f)| f.into_iter().map(move |e| (device, e))));
    still_down(events).contains(&A)
}

/// With this file in it, other programs have used up what Linux has for watching folders.
const NO_WATCH: &str = "no watch";

/// See `Plugs::batteries`.
const BATTERY: &str = "battery";

/// The mice that are plugged in.
#[derive(Clone)]
pub struct Plugs {
    mice: Arc<Mutex<Vec<(String, Simulated)>>>,
    touchpads: Vec<Found>,
    /// Stands for `/dev`.
    nodes: PathBuf,
}

impl Plugs {
    pub fn plug(&self, place: &str, sim: &Simulated) {
        self.mice.lock().unwrap().push((place.into(), sim.clone()));
        fs::write(self.nodes.join(format!("event{place}")), "").unwrap();
    }

    pub fn unplug(&self, place: &str) {
        self.mice.lock().unwrap().retain(|(p, _)| p != place);
        fs::remove_file(self.nodes.join(format!("event{place}"))).unwrap();
    }
}

impl Mice for Plugs {
    fn own_files(&mut self, own: Vec<DeviceSpec>) {
        let mut mice = self.mice.lock().unwrap();
        { mice.iter_mut() }.for_each(|(_, sim)| *sim = sim.described(&own));
    }

    fn look(&mut self) -> Vec<Seen> {
        let mice = self.mice.lock().unwrap();
        let seen = |(place, sim): &(String, Simulated)| Seen {
            nodes: vec![self.nodes.join(format!("event{place}"))],
            ..sim.seen(place)
        };
        mice.iter().map(seen).collect()
    }

    fn touchpads(&self) -> Vec<Found> {
        self.touchpads.clone()
    }

    /// All of them say what is in this file. While it is empty they are asleep.
    fn batteries(&self) -> Option<battery::Read> {
        let file = self.nodes.join(BATTERY);
        let mice = self.mice.lock().unwrap();
        let places: Vec<_> = mice.iter().map(|(place, _)| place.clone()).collect();
        file.exists().then(|| -> battery::Read {
            Box::new(move || {
                let percent = loop {
                    let text = fs::read_to_string(&file).unwrap_or("0".into());
                    if let Ok(percent) = text.parse() {
                        break Some(percent);
                    }
                    std::thread::sleep(2 * MS);
                };
                let battery = Battery {
                    percent,
                    ..Battery::default()
                };
                let all = places.into_iter().map(|place| (place, Some(battery)));
                all.collect()
            })
        })
    }

    fn watch(&self) -> std::io::Result<Option<Watch>> {
        if self.nodes.join(NO_WATCH).exists() {
            return Err(std::io::Error::from_raw_os_error(24));
        }
        Watch::new(&[&self.nodes]).map(Some)
    }

    fn reach(&self, place: &str, _: bool, wakeup: Arc<Wakeup>, _: Twins) -> Option<Reached> {
        let mice = self.mice.lock().unwrap();
        let (_, sim) = mice.iter().find(|(p, _)| p == place)?;
        Some(sim.live(wakeup, 3 * MS))
    }
}

pub struct Service {
    pub bus: PrivateBus,
    /// Without logind until somebody starts it there.
    system: PrivateBus,
    pub dir: Dir,
    pub plugs: Plugs,
    /// See `Desktop`.
    pub path: String,
    patience: Duration,
    /// The socket of an X server.
    x11: Option<PathBuf>,
    /// The socket of a compositor.
    wayland: Option<PathBuf>,
    thread: Option<JoinHandle<Result<(), String>>>,
}

impl Service {
    /// With this desktop, and one G502 X PLUS at `1`.
    pub fn start(prepare: impl FnOnce(&PrivateBus, &PrivateBus)) -> (Self, Simulated) {
        Self::with(vec![], |bus, system| {
            prepare(bus, system);
            "/usr/bin:/bin".into()
        })
    }

    /// `prepare` says the `PATH`. With touchpads and GNOME it must not lead to the real `gsettings`.
    pub fn with(
        touchpads: Vec<Found>,
        prepare: impl FnOnce(&PrivateBus, &PrivateBus) -> String,
    ) -> (Self, Simulated) {
        let (bus, system, dir) = (PrivateBus::start(), PrivateBus::start(), Dir::new());
        let path = prepare(&bus, &system);
        let nodes = dir.0.join("dev");
        for folder in [&nodes, &dir.0.join("kde")] {
            fs::create_dir_all(folder).unwrap();
        }
        let plugs = Plugs {
            mice: Arc::default(),
            touchpads,
            nodes,
        };
        let sim = mouse(&dir.0.join("state"));
        plugs.plug("1", &sim);
        let mut service = Service {
            bus,
            system,
            dir,
            plugs,
            path,
            patience: shell::SWITCHING,
            x11: None,
            wayland: None,
            thread: None,
        };
        service.run();
        (service, sim)
    }

    fn outside(&self) -> Outside {
        let folder = |name| self.dir.0.join(name);
        Outside {
            mice: Box::new(self.plugs.clone()),
            store: Store::new(&folder("config"), &folder("state")),
            places: Places {
                proc: folder("proc"),
                data: vec![],
                steam: vec![],
            },
            bus: self.bus.address(),
            desktop: Some(Desktop {
                system_bus: Some(self.system.socket().into()),
                wayland: self.wayland.clone(),
                x11: self.x11.clone().map(|socket| X11 {
                    socket,
                    authority: PathBuf::new(),
                    data: vec![],
                    patience: 4 * S,
                }),
                runtime: folder("run"),
                autostart: folder("autostart"),
                settings: folder("kde"),
                path: self.path.clone(),
                patience: self.patience,
            }),
        }
    }

    pub fn run(&mut self) {
        let outside = self.outside();
        self.thread = Some(std::thread::spawn(|| shell::run(outside)));
    }

    pub fn client(&self) -> Client {
        let mut client = None;
        until("the service", || {
            client = Client::connect(self.bus.address(), Box::new(|_| {})).ok();
            client.as_ref().is_some_and(|c| c.state().is_ok())
        });
        client.unwrap()
    }

    pub fn quit(&mut self) {
        self.is_told_to_quit();
        self.ends();
    }

    /// As the window does it.
    pub fn is_told_to_quit(&self) {
        let program = Program::start(&self.bus);
        let name = "io.github.ratonera";
        let of = "io.github.ratonera.Daemon1";
        program.call(name, "/io/github/ratonera", of, "Quit", &());
    }

    pub fn ends(&mut self) {
        let thread = self.thread.take().unwrap();
        until("the end", || thread.is_finished());
        assert_eq!(thread.join().unwrap(), Ok(()));
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        self.bus.end();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

pub fn when(client: &Client, what: &str, is_it: impl Fn(&State) -> bool) -> State {
    let mut state = None;
    until(what, || {
        state = client.state().ok().filter(&is_it);
        state.is_some()
    });
    state.unwrap()
}

/// The first mouse, once its buttons are known.
fn known(client: &Client) -> MouseState {
    let known =
        |s: &State| (s.mice.first()).is_some_and(|m| m.mouse.capabilities.buttons.is_some());
    when(client, "a mouse", known).mice.remove(0)
}

/// Two profiles, the second for a game.
pub fn settings() -> Config {
    let game = profile("game", &[(BTN_EXTRA, key(B))]);
    config(vec![profile("default", &[(BTN_SIDE, key(A))]), game])
}

pub fn use_it(client: &Client, config: Config) -> MouseState {
    let mouse = known(client);
    let revision = client.state().unwrap().revision;
    let settings = asked_by("game", document(&mouse.mouse.model(), config));
    client.set_settings(revision, settings).unwrap();
    let used = |s: &State| s.mice[0].in_use.is_some();
    when(client, "the mouse in use", used).mice.remove(0)
}

fn active(state: &State) -> &str {
    state.profile.id.as_str()
}

#[test]
fn nothing_changes_until_the_person_does() {
    let (mut service, sim) = Service::start(|_, _| {});
    let client = service.client();
    let mouse = known(&client);
    assert_eq!(mouse.link, Link::Connected);
    assert!(!mouse.configured && mouse.in_use.is_none());
    assert_eq!(client.state().unwrap().starts_with_system, Some(false));
    let mouse_in = logitech(&sim);
    assert!(mouse_in.is_on_its_own());
    assert_eq!(mouse_in.table(), mouse_in.stock_table());
    service.quit();
    for folder in ["config", "autostart"] {
        assert!(!service.dir.0.join(folder).exists());
    }
    assert_eq!(
        ratonera_proto::hidpp::restores_owed(&service.dir.0.join("state")).unwrap(),
        0
    );
}

/// Nobody restarts anything, also if there was no folder for it when the service started.
#[test]
fn a_device_file_of_the_person_counts_at_once() {
    for has_folder in [false, true] {
        let (mut service, _first) = Service::start(|_, _| {});
        let client = service.client();
        service.plugs.plug("2", &Simulated::any_brand());
        when(&client, "the second", |s| s.mice.len() == 2);
        let folder = service.dir.0.join("config/devices");
        if has_folder {
            fs::create_dir_all(&folder).unwrap();
        } else {
            // There is a folder as soon as anything was changed.
            use_it(&client, settings());
            fs::create_dir(&folder).unwrap();
        }
        client.fix(Fix::LookAgain).unwrap();
        let mouse = client.state().unwrap().mice.remove(1).mouse;
        let button = |code, label: &str| DescribedButton {
            button: ButtonId::Linux(code),
            label: label.into(),
            hint: None,
            at: [0.5, 0.5],
        };
        let description = Description {
            name: "By hand".into(),
            buttons: vec![button(BTN_LEFT, "Left"), button(BTN_SIDE, "Thumb")],
        };
        let file = description.file(&mouse).unwrap();
        let path = folder.join(format!("{}.toml", file.id));
        fs::write(&path, file.text()).unwrap();
        let name = |s: &State| s.mice[1].mouse.name.clone();
        when(&client, "the name", |s| name(s) == "By hand");
        fs::write(&path, "nonsense").unwrap();
        let state = when(&client, "the mistake", |s| name(s) == "Some mouse");
        assert_eq!(state.troubles.len(), 1);
        fs::remove_file(&path).unwrap();
        when(&client, "no trouble", |s| s.troubles.is_empty());
        service.quit();
    }
}

/// Linux may have to ask the mouse by radio. Meanwhile everything else goes on.
#[test]
fn a_battery_that_takes_its_time() {
    let (mut service, _first) = Service::start(|_, _| {});
    let client = service.client();
    let file = service.plugs.nodes.join(BATTERY);
    fs::write(&file, "").unwrap();
    service.plugs.plug("2", &Simulated::any_brand());
    when(&client, "the second", |s| s.mice.len() == 2);
    use_it(&client, settings());
    assert_eq!(client.state().unwrap().mice[1].battery, None);
    // One more look, for which the first reader is still on its way.
    client.fix(Fix::LookAgain).unwrap();
    fs::write(&file, "61").unwrap();
    let percent = |s: &State| s.mice[1].battery.and_then(|b| b.percent);
    when(&client, "its battery", |s| percent(s) == Some(61));
    fs::write(&file, "60").unwrap();
    client.fix(Fix::LookAgain).unwrap();
    when(&client, "the next one", |s| percent(s) == Some(60));

    // The service does not wait for one that never answers.
    fs::write(&file, "").unwrap();
    client.fix(Fix::LookAgain).unwrap();
    service.quit();
}

/// Whoever asked learns when all have been looked for, and what is new is there by then.
#[test]
fn a_look_that_was_asked_for_ends() {
    let (mut service, _first) = Service::start(|_, _| {});
    let client = service.client();
    when(&client, "the first", |s| s.mice.len() == 1 && !s.is_looking);
    for (count, place) in [(2, "2"), (3, "3")] {
        service.plugs.plug(place, &Simulated::any_brand());
        client.fix(Fix::LookAgain).unwrap();
        let state = when(&client, "the end of the look", |s| !s.is_looking);
        assert_eq!(state.mice.len(), count);
    }
    service.quit();
}

#[test]
fn mice_come_and_go() {
    let (mut service, first) = Service::start(|_, _| {});
    let client = service.client();
    use_it(&client, settings());
    assert!(!logitech(&first).is_on_its_own());
    let second = Simulated::any_brand();
    service.plugs.plug("2", &second);
    let state = when(&client, "the second", |s| s.mice.len() == 2);
    assert_eq!(state.mice[1].mouse.name, "Some mouse");
    service.plugs.unplug("1");
    let state = when(&client, "the first gone", |s| s.mice.len() == 1);
    assert_eq!(state.mice[0].mouse.name, "Some mouse");
    // Its settings are still there.
    service.plugs.plug("3", &first);
    let back = |s: &State| s.mice.get(1).is_some_and(|m| m.in_use.is_some());
    let state = when(&client, "the first again", back);
    assert!(state.mice[1].configured);
    first.button(&ButtonId::Linux(BTN_SIDE), true);
    let mut events = vec![];
    until("a key", || has_a(&first, &mut events));
    service.quit();
    assert!(logitech(&first).is_on_its_own());
}

/// Something else with a loose cable comes and goes all the time.
#[test]
fn a_mouse_is_found_while_other_devices_come_and_go() {
    let (mut service, _sim) = Service::start(|_, _| {});
    let client = service.client();
    let other = service.plugs.nodes.join("event99");
    let is_over = AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            while !is_over.load(Ordering::Relaxed) {
                fs::write(&other, "").unwrap();
                std::thread::sleep(20 * MS);
                fs::remove_file(&other).unwrap();
            }
        });
        // However this ends, the other thread has to end too.
        struct Ends<'a>(&'a AtomicBool);
        impl Drop for Ends<'_> {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Relaxed);
            }
        }
        let _ends = Ends(&is_over);
        std::thread::sleep(50 * MS);
        let second = mouse(&service.dir.0.join("second"));
        service.plugs.plug("2", &second);
        when(&client, "the second", |s| s.mice.len() == 2);
    });
    service.quit();
}

#[test]
fn the_profile_follows_the_program_in_front() {
    let mut kwin = None;
    let (mut service, _sim) = Service::start(|bus, _| kwin = Some(KWin::start(bus, Kind::Works)));
    let mut kwin = kwin.unwrap();
    let client = service.client();
    use_it(&client, settings());
    let state = when(&client, "the script", |s| {
        s.no_automatic_profiles.is_none() && kwin.has_the_script()
    });
    assert_eq!(active(&state), "default");
    kwin.front("Game", "", "");
    let state = when(&client, "the game", |s| active(s) == "game");
    let why = &state.profile.why;
    assert!(
        matches!(why, Why::Program(name) if name == "Game"),
        "{why:?}"
    );
    // KWin crashes in the middle of the game.
    kwin = kwin.restarts(&service.bus);
    until("the script again", || kwin.has_the_script());
    assert_eq!(active(&client.state().unwrap()), "game");
    kwin.front("Mail", "", "");
    let state = when(&client, "the mail", |s| active(s) == "default");
    assert_eq!(state.no_automatic_profiles, None);
    let recent = client.programs().unwrap();
    assert!(recent.iter().any(|p| p.key == "mail" && p.recent));
    let unloaded = kwin.seat.lock().unwrap().unloaded;
    service.quit();
    until("the script unloaded", || !kwin.has_the_script());
    assert_eq!(kwin.seat.lock().unwrap().unloaded, unloaded + 1);
}

#[test]
fn a_desktop_that_says_nothing() {
    let (service, _sim) = Service::start(|_, _| {});
    let client = service.client();
    let state = when(&client, "a word", |s| s.no_automatic_profiles.is_some());
    let why = state.no_automatic_profiles.unwrap();
    assert!(
        why.starts_with("Profiles cannot switch automatically"),
        "{why}"
    );
    use_it(&client, settings());
    client.choose_profile(Some(&"game".into())).unwrap();
    when(&client, "the choice", |s| active(s) == "game");
}

/// GNOME on Wayland, whose compositor lists no windows. Without the extension it says what it said
/// before, and with it the profile follows. Of the title nothing is left anywhere.
#[test]
fn the_profile_follows_on_gnome_with_the_extension() {
    const TITLE: &str = "Letter to Anna";
    let (mut service, _sim) = Service::start(|_, _| {});
    service.client();
    service.quit();
    // It accepts, and has nothing for us.
    let socket = service.dir.0.join("wayland-0");
    let listener = UnixListener::bind(&socket).unwrap();
    std::thread::spawn(move || while listener.accept().is_ok() {});
    service.wayland = Some(socket);
    let gnome = Shell::start(&service.bus);
    service.run();
    let client = service.client();
    use_it(&client, settings());
    when(&client, "no extension", |s| {
        s.no_automatic_profiles.is_some()
    });
    gnome.front(&json("Game", 1, TITLE));
    gnome.switch(true);
    let state = when(&client, "the game", |s| active(s) == "game");
    assert_eq!(state.no_automatic_profiles, None);
    let mut seen = format!("{state:?} {:?}", client.programs().unwrap());
    gnome.front(&json("Mail", 1, TITLE));
    let state = when(&client, "the mail", |s| active(s) == "default");
    seen += &format!("{state:?} {:?}", client.programs().unwrap());
    service.quit();
    assert!(seen.contains("Mail") && !seen.contains("Anna"), "{seen}");
    let mut folders = vec![service.dir.0.clone()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap().flatten() {
            let kind = entry.file_type().unwrap();
            if kind.is_dir() {
                folders.push(entry.path());
            } else if kind.is_file() {
                let file = fs::read(entry.path()).unwrap();
                let file = String::from_utf8_lossy(&file).into_owned();
                assert!(!file.contains("Anna"), "{:?}", entry.path());
            }
        }
    }
}

/// Sway and i3 do not end what they have started when the person logs out. A service that stayed would
/// know no window of the next session, and keep that one's from starting.
#[test]
fn it_ends_with_the_desktop() {
    let (mut service, sim) = Service::start(|_, _| {});
    service.client();
    service.quit();
    let socket = service.dir.0.join("X0");
    let listener = UnixListener::bind(&socket).unwrap();
    service.x11 = Some(socket);
    let computer = Arc::new(Mutex::new(Computer::default()));
    computer.lock().unwrap().window_manager();
    let server = computer.clone();
    let server = std::thread::spawn(move || x11::serve(&listener, &server));
    service.run();
    let client = service.client();
    use_it(&client, settings());
    let mouse = logitech(&sim);
    until("our mouse", || !mouse.is_on_its_own());
    until("the window in front", || {
        !computer.lock().unwrap().heard.is_empty()
    });
    // Another window manager, as after "restart" in i3: the desktop is still there.
    let change = |atoms: &[u8]| {
        let mut computer = computer.lock().unwrap();
        computer.change(x11::ROOT, "_NET_SUPPORTED", atoms);
    };
    change(&[]);
    std::thread::sleep(50 * MS);
    computer.lock().unwrap().window_manager();
    std::thread::sleep(50 * MS);
    assert!(client.state().is_ok() && !mouse.is_on_its_own());
    // Now the X server.
    let ended = computer.lock().unwrap().client.take().unwrap();
    ended.shutdown(std::net::Shutdown::Both).unwrap();
    service.ends();
    assert!(mouse.is_on_its_own());
    server.join().unwrap();
}

/// Neither the mice nor the end of the service wait for it.
#[test]
fn a_desktop_that_hangs() {
    let mut kwin = None;
    let (mut service, sim) =
        Service::start(|bus, _| kwin = Some(KWin::start(bus, Kind::NeverAnswers)));
    let client = service.client();
    use_it(&client, settings());
    let start = Instant::now();
    service.quit();
    assert!(start.elapsed() < S, "{:?}", start.elapsed());
    assert!(logitech(&sim).is_on_its_own());
}

#[test]
fn locked_asleep_and_another_person() {
    let mut logind = None;
    let (mut service, sim) = Service::start(|_, system| logind = Some(Logind::start(system)));
    let logind = logind.unwrap();
    let client = service.client();
    use_it(&client, settings());
    let mouse = logitech(&sim);
    until("a moment before sleep", || logind.is_held());

    logind.sleeps(true);
    until("the computer may sleep", || !logind.is_held());
    // Only then, and nothing of ours is left in the mouse.
    assert!(mouse.is_on_its_own());
    logind.sleeps(false);
    until("the mouse again", || !mouse.is_on_its_own());
    until("the next moment", || logind.is_held());

    logind.session(false, false);
    until("the other person's mouse", || mouse.is_on_its_own());
    logind.session(false, true);
    until("ours again", || !mouse.is_on_its_own());
    when(&client, "in use", |s| s.mice[0].in_use.is_some());

    // A key that is held when the screen locks does not stay down.
    let side = ButtonId::Linux(BTN_SIDE);
    sim.button(&side, true);
    let mut events = vec![];
    let mut down = |sim: &Simulated| has_a(sim, &mut events);
    until("the key", || down(&sim));
    logind.session(true, true);
    until("no key", || !down(&sim));
    sim.button(&side, false);
    sim.button(&side, true);
    std::thread::sleep(50 * MS);
    assert!(!down(&sim), "the password field got a key");
    sim.button(&side, false);
    logind.session(false, true);
    std::thread::sleep(50 * MS);
    sim.button(&side, true);
    until("the key after the lock", || down(&sim));
    service.quit();
    assert!(!down(&sim));
}

/// The mouse plays it by itself, also while nobody can see the screen.
#[test]
fn a_wave_goes_on_behind_a_locked_screen() {
    let mut logind = None;
    let (mut service, sim) = Service::start(|_, system| logind = Some(Logind::start(system)));
    let logind = logind.unwrap();
    let client = service.client();
    let mut waves = settings();
    waves.profiles[0].lighting = Some(Lighting {
        effect: LightEffect::Wave {
            period_ms: 5000,
            reverse: false,
        },
        brightness: 100,
        idle_off_s: 0,
    });
    use_it(&client, waves);
    let mouse = logitech(&sim);
    let is_wave = || matches!(mouse.glow(), Glow::Effect(4, _));
    until("a wave", is_wave);
    // And once more, after the mouse has painted its own.
    until("the mouse's own light", || !is_wave());
    until("the wave again", is_wave);
    let requests = mouse.requests();
    logind.session(true, true);
    std::thread::sleep(200 * MS);
    assert!(is_wave());
    assert_eq!(mouse.requests(), requests);
    service.quit();
    assert!(!mouse.lights_are_claimed());
}

/// A run that was killed has silenced some of its buttons, and nothing says any more what they did.
/// Until the mouse was switched off and on the driver offers no buttons.
#[test]
fn settings_outlast_a_mouse_that_offers_no_buttons() {
    let (mut service, first) = Service::start(|_, _| {});
    let client = service.client();
    use_it(&client, settings());
    service.plugs.unplug("1");
    when(&client, "it is gone", |s| s.mice.is_empty());
    let state = service.dir.0.join("state");
    let mut killed = first.start(Some(settings()));
    first.run(&mut killed, S).unwrap();
    drop(killed);
    assert_eq!(ratonera_proto::hidpp::restores_owed(&state).unwrap(), 1);
    fs::remove_dir_all(&state).unwrap();

    service.plugs.plug("2", &first);
    let is_said = |m: &MouseState| m.unavailable.iter().any(|u| u.why.contains("off and on"));
    let state = when(&client, "the reason", |s| {
        s.mice.first().is_some_and(is_said)
    });
    let mouse = &state.mice[0];
    assert!(mouse.configured && mouse.troubles.is_empty(), "{mouse:?}");
    logitech(&first).act(Sim::SwitchOff);
    when(&client, "off", |s| s.mice[0].link == Link::Away);
    logitech(&first).act(Sim::SwitchOn);
    when(&client, "in use again", |s| s.mice[0].in_use.is_some());
    service.quit();
}

/// An idle mouse sleeps long before an idle computer does, and wakes up together with it.
#[test]
fn a_mouse_that_was_asleep_before_the_computer() {
    let mut logind = None;
    let (mut service, sim) = Service::start(|_, system| logind = Some(Logind::start(system)));
    let logind = logind.unwrap();
    let client = service.client();
    let key = use_it(&client, settings()).key;
    until("a moment before sleep", || logind.is_held());
    logitech(&sim).act(Sim::Sleep);
    when(&client, "asleep", |s| s.mice[0].link == Link::Away);
    logind.sleeps(true);
    until("the computer may sleep", || !logind.is_held());
    logitech(&sim).act(Sim::Wake);
    logind.sleeps(false);
    let is_back = |s: &State| s.mice[0].link == Link::Connected && s.mice[0].in_use.is_some();
    when(&client, "in use again", is_back);
    client.listen(key).unwrap();
    service.quit();
}

/// The bus and the service of the person go on, as with a session over SSH or on a desktop that
/// systemd knows nothing about.
#[test]
fn the_person_logs_out_and_in_again() {
    let mut logind = None;
    let (mut service, sim) = Service::start(|_, system| logind = Some(Logind::start(system)));
    let logind = logind.unwrap();
    let client = service.client();
    use_it(&client, settings());
    let mouse = logitech(&sim);
    // First as when the login screen comes to the front before the session has ended.
    logind.session(true, false);
    until("handed back", || mouse.is_on_its_own());
    logind.logs_out();
    std::thread::sleep(50 * MS);
    assert!(mouse.is_on_its_own());
    logind.logs_in(4);
    until("ours again", || !mouse.is_on_its_own());
    // And then all at once.
    logind.logs_out();
    until("handed back", || mouse.is_on_its_own());
    logind.logs_in(5);
    until("ours again", || !mouse.is_on_its_own());
    logind.session(false, false);
    until("the new one counts", || mouse.is_on_its_own());
    service.quit();
}

/// The end of the person's session.
#[test]
fn without_a_bus_there_is_nobody_to_serve() {
    let (mut service, sim) = Service::start(|_, _| {});
    let client = service.client();
    use_it(&client, settings());
    service.bus.end();
    service.ends();
    assert!(logitech(&sim).is_on_its_own());
}

#[test]
fn only_one_at_a_time() {
    let (mut service, sim) = Service::start(|_, _| {});
    let client = service.client();
    use_it(&client, settings());
    let second = shell::run(service.outside()).unwrap_err();
    assert!(second.starts_with("Ratonera's service is already running"));
    assert!(!logitech(&sim).is_on_its_own());
    service.quit();
    // And when that one has ended the next one can begin, with the settings of before.
    service.run();
    let client = service.client();
    when(&client, "in use again", |s| {
        s.mice.first().is_some_and(|m| m.in_use.is_some())
    });
}

#[test]
fn starts_programs_through_systemd() {
    let mut systemd = None;
    let (mut service, sim) = Service::start(|bus, _| systemd = Some(Systemd::start(bus)));
    let asked = systemd.as_ref().unwrap().asked.clone();
    let client = service.client();
    // Nothing in it is for systemd.
    const LINE: [&str; 5] = ["a b", "$HOME", "x${HOME}", "$$", "5$ %h"];
    let launch = |program: &str| Action::Launch {
        program: program.into(),
        args: LINE.map(str::to_owned).into(),
    };
    let buttons = [
        (BTN_SIDE, launch("true")),
        (BTN_EXTRA, launch("no-such-program")),
    ];
    use_it(&client, config(vec![profile("default", &buttons)]));
    when(&client, "systemd", |s| s.starts_with_system == Some(false));
    sim.button(&ButtonId::Linux(BTN_SIDE), true);
    until("the program", || !asked.lock().unwrap().started.is_empty());
    let line = asked.lock().unwrap().started.remove(0);
    assert!(
        line[0].ends_with("/bin/true") && line[1..] == LINE,
        "{line:?}"
    );
    sim.button(&ButtonId::Linux(BTN_EXTRA), true);
    let state = when(&client, "the trouble", |s| !s.troubles.is_empty());
    let what = &state.troubles[0].found;
    assert_eq!(
        what,
        "no-such-program could not be started: there is no such app."
    );

    // It goes away when the person has read it, or when the same one works.
    assert_eq!(state.troubles[0].fix, Some(Fix::Close));
    client.fix(Fix::Close).unwrap();
    assert_eq!(client.state().unwrap().troubles, []);

    let starts = || client.state().unwrap().starts_with_system;
    client.start_with_system(true).unwrap();
    assert!(starts() == Some(true) && asked.lock().unwrap().enabled);
    client.start_with_system(false).unwrap();
    assert_eq!(starts(), Some(false));
    assert!(!asked.lock().unwrap().enabled);
    assert!(!service.dir.0.join("autostart").exists());
    service.quit();
}

/// The client is told that it did not work out, and then it does.
#[test]
fn a_systemd_that_is_slow() {
    let mut systemd = None;
    let (mut service, _sim) = Service::start(|bus, _| systemd = Some(Systemd::start(bus)));
    let asked = systemd.as_ref().unwrap().asked.clone();
    when(&service.client(), "off", |s| {
        s.starts_with_system == Some(false)
    });
    service.quit();
    service.patience = 50 * MS;
    service.run();
    let client = service.client();
    when(&client, "off", |s| s.starts_with_system == Some(false));
    asked.lock().unwrap().is_slow = true;
    let late = client.start_with_system(true);
    assert!(
        matches!(&late, Err(Error::Failed(why)) if why == "systemd does not answer."),
        "{late:?}"
    );
    asked.lock().unwrap().is_slow = false;
    when(&client, "on", |s| s.starts_with_system == Some(true));
    service.quit();
}

/// systemd would start the service together with the desktop, but this one does not tell it.
#[test]
fn a_desktop_that_starts_no_services() {
    let mut systemd = None;
    let (service, _sim) = Service::start(|bus, _| {
        let made_up = Systemd::start(bus);
        made_up.asked.lock().unwrap().no_target = true;
        // For another desktop of this person.
        made_up.asked.lock().unwrap().enabled = true;
        systemd = Some(made_up);
    });
    let asked = systemd.as_ref().unwrap().asked.clone();
    let client = service.client();
    // Known before anybody clicks, so nobody is offered a switch that does nothing.
    let state = when(&client, "why", |s| s.start_by_hand.is_some());
    let by_hand = state.start_by_hand.unwrap();
    let lines: Vec<_> = by_hand.lines.iter().map(|l| l.line.as_str()).collect();
    assert_eq!(
        lines,
        [
            "exec ratonerad",
            "exec --no-startup-id ratonerad",
            "exec-once = ratonerad"
        ]
    );
    assert_eq!((state.starts_with_system, state.troubles), (None, vec![]));
    asked.lock().unwrap().enabled = false;
    let refused = client.start_with_system(true);
    assert_eq!(refused, Err(Error::Refused(by_hand.why)));
    assert!(!asked.lock().unwrap().enabled);

    // Now it does, as the desktop of somebody who has set that up. The next window sees it.
    asked.lock().unwrap().no_target = false;
    let client = service.client();
    let state = when(&client, "a switch", |s| s.starts_with_system == Some(false));
    assert_eq!(state.start_by_hand, None);
    // It is taken away between the look and the click.
    asked.lock().unwrap().no_target = true;
    let refused = client.start_with_system(true);
    assert!(matches!(refused, Err(Error::Refused(_))), "{refused:?}");
    assert!(!asked.lock().unwrap().enabled);
    let state = client.state().unwrap();
    assert!(state.starts_with_system.is_none() && state.start_by_hand.is_some());
}

/// The folder for it cannot be made.
#[test]
fn a_switch_that_fails_says_so() {
    let (service, _sim) = Service::start(|_, _| {});
    let client = service.client();
    when(&client, "off", |s| s.starts_with_system == Some(false));
    fs::write(service.dir.0.join("autostart"), "in the way").unwrap();
    let failed = client.start_with_system(true);
    assert!(
        matches!(&failed, Err(Error::Failed(why)) if why.contains("cannot start when the computer turns on")),
        "{failed:?}"
    );
    let state = client.state().unwrap();
    assert_eq!(
        (state.starts_with_system, state.troubles),
        (Some(false), vec![])
    );
}

#[test]
fn starts_with_a_system_without_systemd() {
    let (service, _sim) = Service::start(|_, _| {});
    let client = service.client();
    let file = service.dir.0.join("autostart/ratonerad.desktop");
    when(&client, "off", |s| s.starts_with_system == Some(false));
    client.start_with_system(true).unwrap();
    assert_eq!(client.state().unwrap().starts_with_system, Some(true));
    let text = fs::read_to_string(&file).unwrap();
    assert!(text.contains("\nExec=\"/"), "{text}");
    client.start_with_system(false).unwrap();
    assert_eq!(client.state().unwrap().starts_with_system, Some(false));
    assert!(!file.exists());
}

#[test]
fn mice_work_when_nothing_can_be_watched() {
    let (mut service, _sim) = Service::start(|_, _| {});
    known(&service.client());
    service.quit();
    fs::write(service.plugs.nodes.join(NO_WATCH), "").unwrap();
    service.run();
    use_it(&service.client(), settings());
    service.quit();
}

#[test]
fn twenty_mice() {
    let (mut service, first) = Service::start(|_, _| {});
    let mut sims = vec![first];
    for n in 2..=20 {
        let sim = mouse(&service.dir.0.join(format!("state{n}")));
        service.plugs.plug(&n.to_string(), &sim);
        sims.push(sim);
    }
    let client = service.client();
    when(&client, "all", |s| {
        s.mice.len() == 20
            && s.mice
                .iter()
                .all(|m| m.mouse.capabilities.buttons.is_some())
    });
    // All are the same model, so they share their settings.
    use_it(&client, settings());
    when(&client, "all in use", |s| {
        s.mice.iter().all(|m| m.in_use.is_some())
    });
    for sim in &sims {
        logitech(sim).act(Sim::press("back"));
    }
    for sim in &sims {
        let mut events = vec![];
        until("its key", || has_a(sim, &mut events));
    }
    service.quit();
    for sim in &sims {
        assert!(logitech(sim).is_on_its_own());
    }
}
