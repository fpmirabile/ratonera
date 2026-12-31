//! Runs the service: everything that waits, reads folders or talks to another program, around
//! `Core`, which decides. One thread, which sleeps until something happens, and besides it one for
//! each mouse and one for the clients.
use crate::battery;
use crate::core::Core;
use crate::desktop::apps::Places;
use crate::desktop::gnome::Gnome;
use crate::desktop::kwin::{self, KWin};
use crate::desktop::kwin_file;
use crate::desktop::screen;
use crate::desktop::session::{self, Session};
use crate::desktop::speed;
use crate::desktop::start::Start;
use crate::desktop::tray::Tray;
use crate::desktop::wlroots::Wlroots;
use crate::desktop::x11::X11;
use crate::desktop::{self, DISPLAY, Focus, FocusSource, GNOME, KWIN, Sources};
use crate::host::Shared;
use crate::linux::folder;
use crate::log::log;
use crate::orders::speed::{Ask, Speed, SpeedKeeper};
use crate::orders::{Order, Rest, Seen, Starts, hold_key, touchpad};
use crate::own_files;
use crate::store::Store;
use crate::{Access, End, Notice, Service, Twins};
use ratonera_input::find::Watch;
use ratonera_ipc::{Bus, Error};
use ratonera_model::clock::{Clock, SystemClock, Time};
use ratonera_model::ipc::MouseKey;
use ratonera_model::wake::Wakeup;
use ratonera_model::{DeviceSpec, printable};
use std::collections::BTreeSet;
use std::io;
use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::time::Duration;
use tokio::io::Interest;
use tokio::io::unix::AsyncFd;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::watch;
use tokio::time::timeout;
use zbus::Connection;

/// Several nodes appear when a mouse is plugged in, and a moment later the permission for each. The
/// mice are looked at when nothing more has come for this long.
const QUIET: Duration = Duration::from_millis(100);
/// But no later than this after the first of them: some device can come and go for ever.
const AT_LAST: Duration = Duration::from_secs(1);
/// For a bus that is there and says nothing.
const CONNECTING: Duration = Duration::from_secs(5);
/// For the desktop, when we end and it has not taken a speed yet. The next service knows what is left.
const LAST_SPEEDS: Duration = Duration::from_secs(3);
/// For systemd, while a client waits. The window waits for five seconds.
pub const SWITCHING: Duration = Duration::from_secs(4);

/// As packaging/ installs it.
const WINDOW: &str = "ratonera-ui";

/// How to use one mouse, and the clock that goes with it.
pub type Reached = (Box<dyn Access>, Arc<dyn Clock>);

/// The mice of this computer, or simulated ones.
pub trait Mice: Send {
    /// The person's own device files, for every `look` from now on. They come before ours.
    fn own_files(&mut self, _: Vec<DeviceSpec>) {}

    /// All that are there now.
    fn look(&mut self) -> Vec<Seen>;

    /// As of the last `look`. They belong to the desktop, and nobody opens them.
    fn touchpads(&self) -> Vec<touchpad::Found> {
        vec![]
    }

    /// Of the mice of the last `look` that do not tell it themselves. `None` if there are none.
    fn batteries(&self) -> Option<battery::Read> {
        None
    }

    /// `None` if they never change.
    fn watch(&self) -> io::Result<Option<Watch>> {
        Ok(None)
    }

    /// Other programs that run now and change mice too.
    fn rivals(&self) -> Vec<String> {
        vec![]
    }

    /// `place` is from the last `look`; `None` if it was not in it. `with_keys`: the person has
    /// agreed to use it although it has keys. The wakeup is as for `Service::start`.
    fn reach(
        &self,
        place: &str,
        with_keys: bool,
        wakeup: Arc<Wakeup>,
        twins: Twins,
    ) -> Option<Reached>;
}

/// Everything around the service. Tests have a made-up one.
pub struct Outside {
    pub mice: Box<dyn Mice>,
    pub store: Store,
    pub places: Places,
    /// The person's bus. Never the usual one in a test, and the same holds for all of `Desktop`.
    pub bus: Bus,
    /// `None` in a simulation: it leaves the desktop alone.
    pub desktop: Option<Desktop>,
}

/// Where the desktop is.
pub struct Desktop {
    /// The same as `Outside::bus`. zbus reads the usual address from the environment.
    pub system_bus: Option<String>,
    /// The socket of the compositor.
    pub wayland: Option<PathBuf>,
    /// Not asked where there is a compositor: then it only serves old programs.
    pub x11: Option<X11>,
    /// For the script that KWin reads.
    pub runtime: PathBuf,
    pub autostart: PathBuf,
    /// Where KDE keeps its settings.
    pub settings: PathBuf,
    /// `PATH`
    pub path: String,
    /// How long a client waits for systemd.
    pub patience: Duration,
}

impl Desktop {
    /// `runtime` is our folder for this session of the person.
    pub fn of_this_computer(runtime: PathBuf, path: String) -> Self {
        // Relative to the folder of the session, or an absolute path, which `join` keeps. Without
        // a name there is no compositor, or systemd was not told about it.
        let wayland = std::env::var_os("WAYLAND_DISPLAY").filter(|name| !name.is_empty());
        let session = folder("XDG_RUNTIME_DIR");
        let config = folder("XDG_CONFIG_HOME").or_else(|| Some(folder("HOME")?.join(".config")));
        let config = config.unwrap_or_default();
        Desktop {
            system_bus: None,
            wayland: wayland.and_then(|name| Some(session?.join(name))),
            x11: X11::of_this_computer(),
            runtime,
            autostart: config.join("autostart"),
            settings: config,
            path,
            patience: SWITCHING,
        }
    }
}

enum Input {
    /// There are orders, or the time of `Core::next_deadline` has changed.
    Poke,
    /// With the `run` of its loop.
    Mouse(MouseKey, u32, Notice),
    /// Something happened to the devices.
    Devices,
    /// As far as Linux knows them.
    Batteries(Vec<battery::Found>),
    /// The person's, if there is one.
    Bus(Option<Connection>),
    /// From this one of the sources.
    Focus(usize, Focus),
    Speed(SpeedKeeper, Speed),
    Touchpad(touchpad::Said),
    Key(hold_key::Said),
    Session(Session),
    Starts(Starts),
    /// A client waits for the answer.
    SwitchStart(bool, mpsc::Sender<Result<Starts, String>>),
    /// The same, for a program and its argument.
    Open(touchpad::Page, mpsc::Sender<Result<(), String>>),
    /// From the tray, with the token that lets the window come to the front.
    OpenWindow(Option<String>),
    /// The program, and why not.
    Launched(String, Result<(), String>),
    Stop,
}

/// Until it is told to end, and then until every mouse is handed back. Fails if it cannot begin,
/// above all when another service of this person runs already.
pub fn run(outside: Outside) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        // Its helper threads end at once instead of waking up to see whether there is more to do.
        .thread_keep_alive(Duration::from_millis(10))
        .build()
        .map_err(|e| e.to_string())?;
    let (inbox, arrives) = unbounded_channel();
    let clock = Arc::new(SystemClock::start());
    let devices = outside.store.devices().to_owned();
    let core = Core::new(clock.clone(), outside.store);
    let (poke, places) = (inbox.clone(), outside.places.clone());
    let (to_switch, to_open) = (inbox.clone(), inbox.clone());
    let patience = { outside.desktop.as_ref() }.map_or(SWITCHING, |desktop| desktop.patience);
    let shared = Shared::new(
        core,
        move || drop(poke.send(Input::Poke)),
        move || places.installed(),
        move |on| {
            let (reply, answer) = mpsc::channel();
            let _ = to_switch.send(Input::SwitchStart(on, reply));
            let answer = answer.recv_timeout(patience);
            let late = |_| Err("systemd does not answer.".into());
            answer.unwrap_or_else(late).map_err(Error::Failed)
        },
        move |page| {
            let program = page.0;
            let (reply, answer) = mpsc::channel();
            let _ = to_open.send(Input::Open(page, reply));
            let answer = answer.recv_timeout(patience);
            let late = |_| Err(format!("Nobody knows whether {program} has started."));
            answer.unwrap_or_else(late).map_err(Error::Failed)
        },
    );
    // No mouse is opened before the name is ours.
    let server = ratonera_ipc::serve(Arc::new(shared.clone()), outside.bus.clone());
    let server = server.map_err(|e| e.to_string())?;
    let (ask, asked) = unbounded_channel();
    let (ask_touchpads, asked_touchpads) = unbounded_channel();
    let (ask_keys, asked_keys) = unbounded_channel();
    let shell = Shell {
        shared,
        service: Service::default(),
        mice: outside.mice,
        clock,
        places: outside.places,
        inbox,
        ask,
        ask_touchpads,
        ask_keys,
        asked: Some((asked, asked_touchpads, asked_keys)),
        look_at: None,
        first: None,
        batteries: Batteries::default(),
        watch: None,
        devices,
        sources: Sources::default(),
        speeds: BTreeSet::new(),
        sleeps: false,
        waits: None,
        bus: None,
        at: outside.bus.clone(),
        screen: None,
        start: None,
    };
    let done = runtime.block_on(shell.run(arrives, outside.bus, outside.desktop));
    drop(server);
    done.map_err(|e| e.to_string())
}

struct Shell {
    shared: Shared,
    service: Service,
    mice: Box<dyn Mice>,
    clock: Arc<SystemClock>,
    places: Places,
    inbox: UnboundedSender<Input>,
    ask: UnboundedSender<Ask>,
    ask_touchpads: UnboundedSender<touchpad::Ask>,
    ask_keys: UnboundedSender<hold_key::Ask>,
    /// For `speed::run`, `touchpad::run` and `hold_key::run`, once there is a bus.
    asked: Option<(
        UnboundedReceiver<Ask>,
        UnboundedReceiver<touchpad::Ask>,
        UnboundedReceiver<hold_key::Ask>,
    )>,
    /// Look for mice at this time.
    look_at: Option<Time>,
    /// The first thing that happened to the devices since the last look.
    first: Option<Time>,
    batteries: Batteries,
    watch: Option<Watch>,
    /// The folder with the person's own device files.
    devices: PathBuf,
    /// Of the window in front.
    sources: Sources,
    /// Desktops that can change the speed of the pointer. The first one does.
    speeds: BTreeSet<SpeedKeeper>,
    sleeps: bool,
    /// The computer waits for us before it sleeps.
    waits: Option<OwnedFd>,
    bus: Option<Connection>,
    /// Where that is.
    at: Bus,
    /// To `screen::run`, once there is a bus.
    screen: Option<watch::Sender<String>>,
    start: Option<Arc<Start>>,
}

/// When to read what Linux knows about batteries.
#[derive(Default)]
struct Batteries {
    at: Option<Time>,
    /// A thread does it now. Another one has to wait: the mouse may be asleep.
    is_reading: bool,
    /// Since the last look for mice.
    has_read: bool,
}

impl Batteries {
    fn deadline(&self) -> Option<Time> {
        self.at.filter(|_| !self.is_reading)
    }

    /// Some mice get theirs in Linux only once they have moved, so there is always a second time.
    /// Where there is no battery nobody wakes up after that.
    fn were_read(&mut self, found: bool, now: Time) {
        self.is_reading = false;
        let again = found || !std::mem::replace(&mut self.has_read, true);
        if again {
            self.at.get_or_insert(now + BATTERIES);
        }
    }
}

/// Between two looks at the batteries. Linux does not say when one has changed.
const BATTERIES: Duration = Duration::from_secs(5 * 60);

const SIMULATION: &str = "This is a simulation: it does not look at your desktop.";
const NO_SPEED: &str = "Pointer speed cannot be changed on this desktop";

impl Shell {
    async fn run(
        mut self,
        mut arrives: UnboundedReceiver<Input>,
        bus: Bus,
        mut desktop: Option<Desktop>,
    ) -> io::Result<()> {
        for kind in [
            SignalKind::terminate(),
            SignalKind::interrupt(),
            SignalKind::hangup(),
        ] {
            let (mut signal, inbox) = (signal(kind)?, self.inbox.clone());
            tokio::spawn(async move {
                while signal.recv().await.is_some() {
                    let _ = inbox.send(Input::Stop);
                }
            });
        }
        // Other programs may have used up what the system has for this. The mice that are here work.
        let watch = self.mice.watch().unwrap_or_else(|e| {
            log(&format!(
                "New mice are not noticed: {e}. \"Refresh\" in the window finds them."
            ));
            None
        });
        if let Some(watch) = watch {
            self.watch = Some(watch.clone());
            #[expect(
                deprecated,
                reason = "its successor is unsafe, for types whose descriptor can change, and this one owns its own"
            )]
            let watch = AsyncFd::with_interest(watch, Interest::READABLE)?;
            tokio::spawn(devices(watch, self.inbox.clone()));
        }
        match &desktop {
            Some(desktop) => {
                let inbox = self.inbox.clone();
                tokio::spawn(async move {
                    let _ = inbox.send(Input::Bus(person(&bus).await));
                });
                self.follow_session(desktop.system_bus.clone());
            }
            None => self.shared.with(|core| {
                core.no_automatic_profiles(Some(SIMULATION.into()));
                core.no_desktop_speed(Some(SIMULATION.into()));
                core.key_said(hold_key::Said::IsHere(false));
            }),
        }
        self.look();
        loop {
            while let Ok(input) = arrives.try_recv() {
                self.handle(input, &mut desktop);
            }
            let now = self.clock.now();
            if self.look_at.take_if(|at| *at <= now).is_some() {
                self.look();
            }
            if self.batteries.deadline().is_some_and(|at| at <= now) {
                self.read_batteries();
            }
            self.say_no_focus();
            let (orders, next) = self.shared.with(|core| {
                core.tick();
                (core.take_orders(), core.next_deadline())
            });
            let is_new = !orders.is_empty();
            for order in orders {
                if order == Order::Stop {
                    self.stop(arrives).await;
                    return Ok(());
                }
                self.carry_out(order);
            }
            if self.sleeps && self.shared.with(|core| core.all_rest()) {
                self.waits = None;
            }
            if is_new {
                continue;
            }
            let (sources, batteries) = (self.sources.deadline(), self.batteries.deadline());
            let next = [next, self.look_at, sources, batteries]
                .into_iter()
                .flatten()
                .min();
            let input = match next {
                Some(at) => timeout(at.saturating_sub(self.clock.now()), arrives.recv())
                    .await
                    .ok()
                    .flatten(),
                None => arrives.recv().await,
            };
            if let Some(input) = input {
                self.handle(input, &mut desktop);
            }
        }
    }

    fn handle(&mut self, input: Input, desktop: &mut Option<Desktop>) {
        match input {
            Input::Poke => {}
            Input::Mouse(key, run, notice) => {
                if let Some(line) = line(key, &notice) {
                    log(&line);
                }
                self.shared.with(|core| core.noticed(key, run, notice));
            }
            Input::Devices => {
                let now = self.clock.now();
                let first = *self.first.get_or_insert(now);
                self.look_at = Some((now + QUIET).min(first + AT_LAST));
            }
            Input::Batteries(found) => {
                let now = self.clock.now();
                self.batteries.were_read(!found.is_empty(), now);
                self.shared.with(|core| core.batteries(found));
            }
            Input::Bus(bus) => {
                if let Some(desktop) = desktop.take() {
                    self.follow_desktop(bus, desktop);
                }
            }
            Input::Focus(source, focus) => self.focus(source, focus),
            Input::Speed(keeper, speed) => self.speed(keeper, speed),
            Input::Touchpad(said) => self.shared.with(|core| core.touchpad_said(said)),
            Input::Key(said) => self.shared.with(|core| core.key_said(said)),
            Input::Session(session) => self.session(session),
            Input::Starts(starts) => self.shared.with(|core| core.starts_with_system(starts)),
            Input::SwitchStart(on, reply) => {
                let (start, inbox) = (self.start.clone(), self.inbox.clone());
                tokio::spawn(async move {
                    let done = match start {
                        Some(start) => start.switch(on).await,
                        None => Err("It is too early. Try again.".into()),
                    };
                    // The client may have given up, and what came of it is to be shown all the same.
                    if let Ok(starts) = &done {
                        let _ = inbox.send(Input::Starts(starts.clone()));
                    }
                    let _ = reply.send(done);
                });
            }
            Input::Open((program, args), reply) => {
                let start = self.start.clone();
                let args: Vec<String> = args.iter().map(ToString::to_string).collect();
                tokio::spawn(async move {
                    let _ = reply.send(launch(start, program, &args, None).await);
                });
            }
            Input::OpenWindow(token) => {
                // Next to this one, wherever that is.
                let beside = std::env::current_exe().ok();
                let beside = beside.map(|file| file.with_file_name(WINDOW));
                let window = beside.filter(|file| file.is_file());
                let program = window.map_or(WINDOW.into(), |file| file.display().to_string());
                self.launch(program, vec![], token);
            }
            Input::Launched(program, result) => {
                if result.is_err() {
                    // Not which one: the names of programs are the person's.
                    log("An app could not be started. ratonera status says which.");
                }
                self.shared.with(|core| core.launched(program, result));
            }
            Input::Stop => self.shared.with(Core::stop),
        }
    }

    fn look(&mut self) {
        self.first = None;
        // First of all, so that no change comes in between. It may have been made meanwhile. Without
        // it a change counts from the next look on.
        if let Some(watch) = &self.watch {
            let _ = watch.also_files(&self.devices);
        }
        // Nobody waits while they are read.
        let own = own_files::read_all(&self.devices);
        let own = self.shared.with(|core| core.own_files(own));
        self.mice.own_files(own);
        let seen = self.mice.look();
        let touchpads = self.mice.touchpads();
        let mice = self.shared.with(|core| {
            core.seen(seen);
            core.touchpads(touchpads);
            core.input_nodes()
        });
        let _ = self.ask.send(Ask::Mice(mice));
        let rivals = self.mice.rivals();
        self.shared.with(|core| core.rivals(rivals));
        self.batteries.at = Some(self.clock.now());
        self.batteries.has_read = false;
    }

    fn read_batteries(&mut self) {
        self.batteries.at = None;
        if let Some(read) = self.mice.batteries() {
            let inbox = self.inbox.clone();
            // Not one of tokio's: the service would wait for it at its end.
            let thread = std::thread::Builder::new().name("batteries".into());
            let started = thread.spawn(move || drop(inbox.send(Input::Batteries(read()))));
            self.batteries.is_reading = started.is_ok();
        }
    }

    fn carry_out(&mut self, order: Order) {
        match order {
            Order::Start {
                key,
                run,
                place,
                config,
                steps,
                with_keys,
            } => {
                let ask = self.ask.clone();
                let twins: Twins = Arc::new(move |real, twin| {
                    let _ = ask.send(Ask::SameAs(real.into(), twin.map(Into::into)));
                });
                let inbox = self.inbox.clone();
                let tell = move |notice| drop(inbox.send(Input::Mouse(key, run, notice)));
                let reach = |wakeup| self.mice.reach(&place, with_keys, wakeup, twins);
                if let Err(e) = self.service.start(key, reach, config, steps, tell) {
                    let ended = Notice::Ended(End::Failed(e.to_string()));
                    self.shared.with(|core| core.noticed(key, run, ended));
                }
            }
            Order::Send(key, command) => {
                self.service.send(key, command);
            }
            Order::End(key) => self.service.remove(key),
            Order::Look => self.look_at = Some(self.clock.now()),
            Order::Launch { program, args } => self.launch(program, args, None),
            Order::Notify { title, text } => {
                if let Some(bus) = self.bus.clone() {
                    tokio::spawn(async move { desktop::notify(&bus, &title, &text).await });
                }
            }
            Order::Show(text) => {
                if let Some(screen) = &self.screen {
                    screen.send_replace(text);
                }
            }
            Order::DesktopSpeed(key, speed) => {
                let _ = self.ask.send(Ask::Speed(key, speed));
            }
            Order::DesktopSpeedBack(key, speed) => {
                let _ = self.ask.send(Ask::Back(key, speed));
            }
            Order::LookAtSpeeds => drop(self.ask.send(Ask::Look)),
            Order::Touchpad(ask) => drop(self.ask_touchpads.send(ask)),
            Order::HoldKey(ask) => drop(self.ask_keys.send(ask)),
            Order::LookAtStart => {
                self.look_at_start();
                let _ = self.ask_keys.send(hold_key::Ask::Look);
            }
            Order::Stop => {}
        }
    }

    fn launch(&self, program: String, args: Vec<String>, token: Option<String>) {
        let (start, inbox) = (self.start.clone(), self.inbox.clone());
        tokio::spawn(async move {
            let done = launch(start, &program, &args, token.as_deref()).await;
            let _ = inbox.send(Input::Launched(program, done));
        });
    }

    fn look_at_start(&self) {
        // Without it: it is too early, and `follow_desktop` looks.
        if let Some(start) = self.start.clone() {
            let inbox = self.inbox.clone();
            tokio::spawn(async move {
                // Without an answer everything stays as it was known.
                if let Ok(starts) = start.look().await {
                    let _ = inbox.send(Input::Starts(starts));
                }
            });
        }
    }

    /// Every mouse is handed back before anything else ends.
    async fn stop(mut self, mut arrives: UnboundedReceiver<Input>) {
        log("Handing the mice back.");
        drop(std::mem::take(&mut self.service));
        let speeds = async {
            let is_under_way = |shell: &Self| shell.shared.with(|core| core.is_speed_under_way());
            let mut waits = is_under_way(&self);
            while waits && let Some(input) = arrives.recv().await {
                if let Input::Speed(keeper, speed) = input {
                    // What the desktop has now comes next, and takes the note away.
                    let is_done = matches!(speed, Speed::Done(_));
                    self.speed(keeper, speed);
                    waits = is_done || is_under_way(&self);
                }
            }
        };
        let _ = timeout(LAST_SPEEDS, speeds).await;
        if let Some(bus) = &self.bus {
            kwin::unload(bus).await;
        }
        log("Done.");
    }

    fn follow_desktop(&mut self, bus: Option<Connection>, desktop: Desktop) {
        let path = desktop.path.clone();
        let start = Arc::new(Start {
            bus: bus.clone(),
            autostart: desktop.autostart,
            // Not the file itself, which has another name when it is installed. See `program`.
            program: { std::env::current_exe().unwrap_or_default() }.with_file_name("ratonerad"),
            path: desktop.path,
        });
        self.start = Some(start);
        self.look_at_start();
        // systemd may still have the name of a compositor from the session before.
        let wayland = desktop.wayland.filter(|socket| socket.exists());
        match (wayland, desktop.x11) {
            (Some(socket), _) => {
                self.follow_focus(
                    DISPLAY,
                    Wlroots {
                        socket,
                        patience: desktop::ANSWER,
                    },
                );
                match bus.clone() {
                    Some(bus) => self.follow_focus(GNOME, Gnome { bus }),
                    None => self.focus(GNOME, Focus::NotHere),
                }
            }
            // GNOME on X11 needs no extension.
            (None, x11) => {
                self.focus(GNOME, Focus::NotHere);
                match x11 {
                    Some(x11) => self.follow_focus(DISPLAY, x11),
                    None => self.focus(DISPLAY, Focus::NotHere),
                }
            }
        }
        self.bus = bus.clone();
        let (Some(bus), Some((asked, asked_touchpads, asked_keys))) = (bus, self.asked.take())
        else {
            self.focus(KWIN, Focus::NotHere);
            return self.shared.with(|core| {
                core.no_desktop_speed(Some(NO_SPEED.into()));
                core.touchpad_said(touchpad::Said::Nobody);
                core.key_said(hold_key::Said::IsHere(false));
            });
        };
        let (screen, texts) = watch::channel(String::new());
        self.screen = Some(screen);
        tokio::spawn(screen::run(bus.clone(), texts));
        let folder = desktop.runtime;
        let kwin = KWin {
            bus: bus.clone(),
            folder,
            first_word: kwin::FIRST_WORD,
            patience: kwin::PATIENCE,
        };
        self.follow_focus(KWIN, kwin);
        let inbox = self.inbox.clone();
        let tell = move |keeper, speed| drop(inbox.send(Input::Speed(keeper, speed)));
        tokio::spawn(speed::run(bus.clone(), path.clone(), asked, tell));
        let inbox = self.inbox.clone();
        let tell = move |said| drop(inbox.send(Input::Touchpad(said)));
        tokio::spawn(desktop::touchpad::run(
            bus.clone(),
            path,
            asked_touchpads,
            tell,
        ));
        let (inbox, at) = (self.inbox.clone(), self.at.clone());
        let tell = move |said| drop(inbox.send(Input::Key(said)));
        let own = move || {
            let at = at.clone();
            async move { person(&at).await }
        };
        tokio::spawn(desktop::hold_key::run(bus.clone(), own, asked_keys, tell));
        let (ask, ask_touchpads) = (self.ask.clone(), self.ask_touchpads.clone());
        let to_kwin = bus.clone();
        tokio::spawn(async move {
            let changed = || {
                let _ = ask.send(Ask::Look);
                let _ = ask_touchpads.send(touchpad::Ask::Look);
            };
            kwin_file::follow(to_kwin, &desktop.settings, changed).await;
        });
        let inbox = self.inbox.clone();
        let tray = Tray {
            bus,
            host: Arc::new(self.shared.clone()),
            open: Arc::new(move |token| drop(inbox.send(Input::OpenWindow(token)))),
        };
        tokio::spawn(tray.run());
    }

    fn follow_focus(&self, number: usize, source: impl FocusSource) {
        let inbox = self.inbox.clone();
        tokio::spawn(source.run(move |focus| drop(inbox.send(Input::Focus(number, focus)))));
    }

    fn follow_session(&self, system_bus: Option<String>) {
        let inbox = self.inbox.clone();
        tokio::spawn(async move {
            let builder = match system_bus {
                Some(address) => zbus::connection::Builder::address(address.as_str()),
                None => zbus::connection::Builder::system(),
            };
            let Some(bus) = connect(builder).await else {
                return log(
                    "The system bus does not answer: Ratonera does not notice the lock screen, \
                     sleep or another user.",
                );
            };
            let tell = move |session| drop(inbox.send(Input::Session(session)));
            session::follow(bus, tell).await;
        });
    }

    fn focus(&mut self, number: usize, focus: Focus) {
        if let Focus::Front(window) = focus {
            let app = window.map(|window| self.places.app_of(&window));
            return self.shared.with(|core| core.front(app));
        }
        if focus == Focus::Works {
            self.shared.with(|core| core.no_automatic_profiles(None));
        }
        if focus == Focus::Ended {
            // The person has logged out. Not every desktop ends us then, and the next one starts
            // another service, which cannot begin while this one is there.
            log("The desktop has ended, and Ratonera with it.");
            return self.shared.with(Core::stop);
        }
        self.sources.said(number, focus, self.clock.now());
        self.say_no_focus();
    }

    fn speed(&mut self, from: SpeedKeeper, speed: Speed) {
        match speed {
            Speed::Is(whose, speed) => self.shared.with(|core| core.desktop_speed(whose, speed)),
            Speed::Done(whose) => self.shared.with(|core| core.speed_order_is_done(whose)),
            Speed::CanChange(can) => {
                let before = self.speeds.first().copied();
                match can {
                    true => self.speeds.insert(from),
                    false => self.speeds.remove(&from),
                };
                let now = self.speeds.first().copied();
                self.shared.with(|core| match now {
                    Some(keeper) => core.speed_is_kept_by(keeper),
                    None => core.no_desktop_speed(Some(NO_SPEED.into())),
                });
                // What it has said before counted for the other one.
                if now.is_some() && now != Some(from) && now != before {
                    let _ = self.ask.send(Ask::Look);
                }
            }
        }
    }

    fn say_no_focus(&mut self) {
        if let Some(why) = self.sources.trouble(self.clock.now()) {
            log(why);
            self.shared
                .with(|core| core.no_automatic_profiles(Some(why.into())));
        }
    }

    fn session(&mut self, session: Session) {
        match session {
            Session::Locked(on) => self.shared.with(|core| core.lock(on)),
            Session::Active(on) => self.shared.with(|core| core.rest(Rest::Away, !on)),
            Session::Sleeps(on) => {
                self.sleeps = on;
                self.shared.with(|core| core.rest(Rest::Sleep, on));
            }
            Session::Waits(waits) => self.waits = Some(waits),
        }
    }
}

async fn launch(
    start: Option<Arc<Start>>,
    program: &str,
    args: &[String],
    token: Option<&str>,
) -> Result<(), String> {
    match start {
        Some(start) => start.launch(program, args, token).await,
        None => Err(format!("{program} was not started: it was too early.")),
    }
}

/// A connection to the bus of the person.
async fn person(bus: &Bus) -> Option<Connection> {
    connect(match bus {
        Bus::At(address) => zbus::connection::Builder::address(address.as_str()),
        Bus::Session => zbus::connection::Builder::session(),
    })
    .await
}

async fn connect(builder: zbus::Result<zbus::connection::Builder<'static>>) -> Option<Connection> {
    let connection = async { builder?.build().await };
    timeout(CONNECTING, connection).await.ok()?.ok()
}

async fn devices(watch: AsyncFd<Watch>, inbox: UnboundedSender<Input>) {
    while let Ok(mut ready) = watch.readable().await {
        let happened = watch.get_ref().happened();
        ready.clear_ready();
        match happened {
            Ok(true) => drop(inbox.send(Input::Devices)),
            Ok(false) => {}
            // Those that are there go on, and "look again" still finds the others.
            Err(e) => return log(&format!("New mice are not noticed any more: {e}.")),
        }
    }
}

/// For the log.
fn line(key: MouseKey, notice: &Notice) -> Option<String> {
    let what = match notice {
        Notice::Reached(mouse) => format!("{} answers", mouse.name),
        Notice::Problem(what) => what.replace('\n', "; "),
        Notice::DoesNotFit(_) => "its settings do not fit it; ratonera status says why".into(),
        Notice::Stopped(why) => format!("works by itself again: {why}"),
        Notice::OtherProgram => "another app has changed it".into(),
        Notice::Ended(End::Gone) => "it is gone".into(),
        Notice::Ended(End::Failed(why)) => format!("cannot be used: {why}"),
        _ => return None,
    };
    // The mouse says its name itself.
    Some(printable(&format!("Mouse {}: {what}.", key.0)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::simulated::Simulated;

    #[test]
    fn a_mouse_that_gives_orders_to_the_terminal() {
        let mut mouse = Simulated::any_brand().seen("1").mouse;
        mouse.name = "Mouse\u{1b}[2J\u{202e}\nx".into();
        let line = line(MouseKey(1), &Notice::Reached(Box::new(mouse)));
        assert_eq!(
            line.unwrap(),
            "Mouse 1: Mouse\\u{1b}[2J\\u{202e}\\nx answers."
        );
    }

    /// "No polling": a mouse with a cable costs two looks and then nothing.
    #[test]
    fn nobody_wakes_up_for_a_battery_that_is_not_there() {
        let mut batteries = Batteries::default();
        let now = Time::from_secs(9);
        let read = |batteries: &mut Batteries, found| {
            (batteries.at, batteries.is_reading) = (None, true);
            assert_eq!(batteries.deadline(), None);
            batteries.were_read(found, now);
            batteries.deadline()
        };
        let later = Some(now + BATTERIES);
        assert_eq!(read(&mut batteries, false), later);
        assert_eq!(read(&mut batteries, false), None);
        assert_eq!([(); 3].map(|()| read(&mut batteries, true)), [later; 3]);

        // A look for mice while a thread still reads: it is not forgotten.
        (batteries.at, batteries.is_reading) = (Some(now), true);
        batteries.were_read(true, now);
        assert_eq!(batteries.deadline(), Some(now));
    }
}
