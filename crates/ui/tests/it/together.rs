//! The window and the service that people get, together: the real `ratonera_daemon::shell` with its
//! threads and files, a bus of this test's own, and the window without a screen. Only the mice, the
//! desktop and the hand are made up.
use crate::bus::Program;
use crate::common::active_profile;
use ratonera_daemon::Twins;
use ratonera_daemon::core::SETTLE;
use ratonera_daemon::desktop::apps::Places;
use ratonera_daemon::desktop::x11::X11;
use ratonera_daemon::orders::Seen;
use ratonera_daemon::shell::{self, Desktop, Mice, Outside, Reached};
use ratonera_daemon::simulated::{Device, Simulated};
use ratonera_daemon::store::Store;
use ratonera_fakes::PrivateBus;
use ratonera_fakes::desktop::{KWin, Kind, Logind, Panel, Pointer};
use ratonera_input::{EV_KEY, InputEvent};
use ratonera_ipc::{Bus, Client, Session};
use ratonera_model::wake::Wakeup;
use ratonera_model::{BTN_EXTRA, BTN_SIDE, ButtonId, DeviceSpec};
use ratonera_sim::hidpp::{Action, Glow, SimMouse};
use ratonera_ui::window::{Choice, Middle, Page, Question, SlideKind};
use slint::Model;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

mod add_mouse;
mod journeys;
mod on_x11;
mod quit;
mod stop;

const CTRL: u16 = 29;
const A: u16 = 30;
const B: u16 = 48;
const C: u16 = 46;
const V: u16 = 47;
/// The input nodes, as KWin calls them.
const NODES: [&str; 2] = ["event5", "event6"];

fn is_paused(page: &Page) -> bool {
    page.get_service().word == "Paused"
}

/// A G502 X PLUS, and one by a maker nobody knows; and the device files of the person.
#[derive(Clone)]
struct Plugged([Simulated; 2], Vec<DeviceSpec>);

impl Plugged {
    fn both(folder: &Path) -> Self {
        let g502 = Simulated::g502_x_plus(&folder.join("state"));
        Plugged([g502, Simulated::any_brand()], vec![])
    }
}

impl Mice for Plugged {
    fn own_files(&mut self, own: Vec<DeviceSpec>) {
        self.1 = own;
    }

    fn look(&mut self) -> Vec<Seen> {
        let mice = self.0.iter().zip(NODES);
        let seen = |(sim, node): (&Simulated, &str)| Seen {
            nodes: vec![node.into()],
            ..sim.described(&self.1).seen(node)
        };
        mice.map(seen).collect()
    }

    fn reach(&self, place: &str, _: bool, wakeup: Arc<Wakeup>, _: Twins) -> Option<Reached> {
        let at = NODES.iter().position(|node| *node == place)?;
        let sim = self.0[at].described(&self.1);
        Some(sim.live(wakeup, Duration::from_millis(3)))
    }
}

pub type Running = JoinHandle<Result<(), String>>;

/// The service on the buses of the session and of the system. `path` is where it finds programs.
/// There is a compositor or an X server if a test puts its socket into the folder.
pub fn run(mice: Box<dyn Mice>, folder: &Path, buses: [&PrivateBus; 2], path: String) -> Running {
    let folder = |name| folder.join(name);
    let outside = Outside {
        mice,
        store: Store::new(&folder("config"), &folder("state")).for_session(&folder("run")),
        places: Places {
            proc: folder("proc"),
            data: vec![],
            steam: vec![],
        },
        bus: buses[0].address(),
        desktop: Some(Desktop {
            system_bus: Some(buses[1].socket().into()),
            wayland: Some(folder("wayland")),
            x11: Some(X11 {
                socket: folder("X0"),
                authority: folder("Xauthority"),
                data: vec![folder("share")],
                patience: shell::SWITCHING,
            }),
            runtime: folder("run"),
            autostart: folder("autostart"),
            settings: folder("kde"),
            path,
            patience: shell::SWITCHING,
        }),
    };
    std::thread::spawn(|| shell::run(outside))
}

/// As `systemctl stop` does.
pub fn quit(bus: &PrivateBus, service: Running) {
    let person = ratonera_fakes::desktop::Program::start(bus);
    let of = "io.github.ratonera.Daemon1";
    person.call("io.github.ratonera", "/io/github/ratonera", of, "Quit", &());
    assert_eq!(service.join().unwrap(), Ok(()));
}

struct Computer {
    mice: Plugged,
    kwin: KWin,
    logind: Logind,
    bus: PrivateBus,
    system: PrivateBus,
    folder: PathBuf,
    service: Option<Running>,
}

impl Computer {
    fn start() -> Self {
        Self::with(Pointer::default())
    }

    /// The desktop has these settings for both mice.
    fn with(pointer: Pointer) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("ratonera-together-{}-{n}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        let (bus, system) = (PrivateBus::start(), PrivateBus::start());
        let mut kwin = KWin::start(&bus, Kind::Works);
        for node in NODES {
            kwin.plug(node, "Some mouse", pointer.clone());
        }
        let mut computer = Computer {
            mice: Plugged::both(&folder),
            kwin,
            logind: Logind::start(&system),
            bus,
            system,
            folder,
            service: None,
        };
        computer.start_service();
        computer
    }

    fn start_service(&mut self) {
        let mice = Box::new(self.mice.clone());
        let buses = [&self.bus, &self.system];
        let path = self.programs().display().to_string();
        self.service = Some(run(mice, &self.folder, buses, path));
    }

    /// Where the service finds programs. There are none unless a test puts some there.
    fn programs(&self) -> PathBuf {
        self.folder.join("bin")
    }

    fn stop_service(&mut self) {
        quit(&self.bus, self.service.take().unwrap());
    }

    /// On the page of the G502.
    fn window(&self) -> Window {
        self.window_of(0)
    }

    fn window_of(&self, mouse: i32) -> Window {
        let window = Window(Program::start(self.bus.address()));
        window.shows("both mice", |p| {
            p.get_cards().row_count() == 2 && p.get_has_start()
        });
        window.page().invoke_open_card(mouse);
        window.shows("its speed", |p| p.get_has_speed());
        window
    }

    /// As `ratonera pause` and `ratonera resume` do.
    fn pause(&self, pauses: bool) {
        let client = Client::connect(self.bus.address(), Box::new(|_| {})).unwrap();
        let done = if pauses {
            client.pause()
        } else {
            client.resume()
        };
        done.unwrap();
    }

    /// Waits until the service has the G502 and is done with it. A press in the middle of that can
    /// be one that nobody foresees: see `SimMouse::unforeseen`.
    fn has_taken_over(&self) {
        let client = Client::connect(self.bus.address(), Box::new(|_| {})).unwrap();
        eventually("in use", || {
            let mice = client.state().unwrap().mice;
            mice.iter()
                .any(|m| m.in_use == Some(ratonera_model::Path::Native))
        });
    }

    /// Whether we do the work of "Back" on the G502. The mouse gets it a moment after the window has
    /// said so, and a click in that moment is the other one of `SimMouse::unforeseen`.
    fn back_is_ours(&self, ours: bool) {
        let slot = 3;
        eventually("the mouse has it too", || {
            (self.g502().table()[slot] == 0) == ours
        });
    }

    fn g502(&self) -> &SimMouse {
        match &self.mice.0[0].device {
            Device::Logitech { mouse, .. } => mouse,
            Device::Generic(_) => unreachable!(),
        }
    }

    /// Clicks with this button of a mouse until programs get these keys: the mouse obeys a moment
    /// after the window says so.
    fn sends(&self, mouse: usize, button: u16, keys: &[u16]) {
        let sim = &self.mice.0[mouse];
        if let Device::Generic(mouse) = &sim.device
            && keys == [button]
        {
            // Then it is left alone, and we never see its clicks.
            return eventually("left alone", || !mouse.is_grabbed());
        }
        eventually(&format!("{keys:?}"), || {
            sim.desktop.take();
            for down in [true, false] {
                sim.button(&ButtonId::Linux(button), down);
                std::thread::sleep(Duration::from_millis(10));
            }
            let frames = sim.desktop.take().into_iter();
            let is_key = |e: &InputEvent| e.kind == EV_KEY;
            let events = frames.flat_map(|(_, frame)| frame).filter(is_key);
            let (down, up): (Vec<_>, Vec<_>) = events.partition(|e| e.value == 1);
            // What is let go later would be taken for a part of the next click.
            down.iter().map(|e| e.code).eq(keys.iter().copied()) && up.len() == down.len()
        });
    }

    /// Presses or releases this button of the G502, and gives what programs got since the last time.
    fn button(&self, id: &str, down: bool) -> Vec<(u16, bool)> {
        self.g502().act(match down {
            true => Action::press(id),
            false => Action::release(id),
        });
        std::thread::sleep(Duration::from_millis(30));
        self.received()
    }

    /// The keys that the G502 sent to programs since the last time.
    fn received(&self) -> Vec<(u16, bool)> {
        let frames = self.mice.0[0].desktop.take().into_iter();
        let keys = frames.flat_map(|(_, frame)| frame);
        keys.filter(|e| e.kind == EV_KEY)
            .map(|e| (e.code, e.value == 1))
            .collect()
    }

    /// What the lights show; `brightness` in percent of this colour.
    fn glows(&self, color: [u8; 3], brightness: u16) {
        let want = color.map(|c| (u16::from(c) * brightness / 100) as u8);
        eventually(
            &format!("{want:?}"),
            || matches!(self.g502().glow(), Glow::Effect(1, p) if p[..3] == want),
        );
    }

    /// Long enough to count.
    fn in_front(&self, class: &str) {
        self.kwin.front(class, "", "");
        std::thread::sleep(SETTLE + Duration::from_millis(30));
    }
}

impl Drop for Computer {
    fn drop(&mut self) {
        self.bus.end();
        if let Some(service) = self.service.take() {
            let _ = service.join();
        }
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

pub fn eventually(what: &str, mut is_so: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(4);
    while !is_so() {
        assert!(Instant::now() < end, "waited in vain: {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

pub struct Window(pub Program);

impl std::ops::Deref for Window {
    type Target = Program;

    fn deref(&self) -> &Program {
        &self.0
    }
}

impl Window {
    pub fn shows(&self, what: &str, is: impl Fn(&Page) -> bool) {
        self.until(what, is);
    }

    pub fn says(&self, text: &str) {
        self.shows(text, |p| p.get_said().contains(text));
    }

    /// A change is done: only a screen reader says it.
    pub fn did(&self, text: &str) {
        self.shows(text, |p| {
            p.get_announced().contains(text) && !p.get_said().contains(text)
        });
    }

    /// Clicks the button of the mouse, and then the action.
    fn give(&self, button: &str, action: &str) {
        let page = self.page();
        let at = page.get_buttons().iter().position(|b| b.name == button);
        page.invoke_open(at.unwrap_or_else(|| panic!("no button {button}")) as i32);
        let at = page.get_choices().iter().position(|c| c.name == action);
        page.invoke_choose(at.unwrap_or_else(|| panic!("no action {action}")) as i32);
    }

    fn does(&self, button: &str) -> String {
        let buttons = self.page().get_buttons();
        let button = buttons.iter().find(|b| b.name == button);
        button.map(|b| b.does.into()).unwrap_or_default()
    }

    pub fn reset_mouse(&self) {
        let page = self.page();
        // It asks once.
        page.invoke_ask(Question::ResetMouse, 0);
        assert_eq!(page.get_question(), Question::ResetMouse);
        page.invoke_reset_mouse();
    }

    /// Every mouse does in it again what it does in "Desktop".
    pub fn reset_profile(&self, name: &str) {
        self.page().invoke_show_profiles();
        self.shows("the profiles", |p| p.get_middle() == Middle::Profiles);
        let page = self.page();
        let at = page.get_profiles().iter().position(|p| p.name == name);
        let at = at.expect(name) as i32;
        page.invoke_ask(Question::ResetProfile, at);
        assert_eq!(
            (page.get_question(), page.get_asked()),
            (Question::ResetProfile, at)
        );
        page.invoke_reset_profile(at);
    }

    /// Two clicks beside the page.
    pub fn choose_profile(&self, name: &str) {
        let page = self.page();
        let at = page.get_profiles().iter().position(|p| p.name == name);
        page.invoke_activate_profile(at.expect(name) as i32);
    }

    /// Whether the mouse on the page has in this profile something of its own.
    pub fn is_on_its_own(&self) -> bool {
        let view = self.app.view();
        let mouse = view.mouse().expect("a mouse is on the page").mouse.model();
        let profile = view.profile_id();
        profile != ratonera_model::DESKTOP && !view.settings().follows(&mouse, &profile)
    }

    fn turn_to(&self, tab: &str) {
        let tabs = self.page().get_tabs();
        let at = tabs.iter().position(|t| t == tab);
        self.page().invoke_turn_to(at.expect(tab) as i32);
    }

    /// Turns the switch of a touchpad with this name around.
    pub fn switch(&self, name: &str) {
        let page = self.page();
        page.invoke_switch(row(&page.get_switches(), name));
    }

    /// The program that was in front last gets a profile, and the first mouse is shown again.
    fn add_program(&self, name: &str) {
        let page = self.page();
        page.invoke_show_profiles();
        page.invoke_new_profile();
        self.shows("the program first in the list", |p| {
            p.get_programs().row_data(0).is_some_and(|p| p.name == name)
        });
        page.invoke_add_program(0);
        self.shows("its profile", |p| {
            p.get_profiles().iter().any(|p| p.name == name && p.now)
        });
        page.invoke_open_card(0);
        self.shows("the mouse in it", |p| active_profile(p) == name);
    }

    fn color(&self, name: &str) {
        let page = self.page();
        let at = page.get_swatches().iter().position(|s| s.name == name);
        page.invoke_choose_color(at.expect(name) as i32);
    }

    fn effect(&self, name: &str) {
        let page = self.page();
        page.invoke_choose_effect(row(&page.get_effects(), name));
    }

    /// After the service was gone.
    pub fn open_again(&self, card: i32) {
        self.shows("both devices", |p| {
            p.get_middle() != Middle::Notice && self.app.view().cards().len() == 2
        });
        self.page().invoke_open_card(card);
    }

    fn faster(&self) {
        self.page().invoke_change_speed(true);
    }

    pub fn close(self) {
        self.0.close();
    }
}

/// A ruler that is not shown keeps the last speed.
fn has_speed(page: &Page, speed: &str) -> bool {
    page.get_has_speed() && page.get_speed() == speed
}

fn row(rows: &slint::ModelRc<Choice>, name: &str) -> i32 {
    let at = rows.iter().position(|c| c.name == name);
    let names = || rows.iter().map(|c| c.name.to_string()).collect::<Vec<_>>();
    at.unwrap_or_else(|| panic!("no {name} in {:?}", names())) as i32
}

#[test]
fn a_button_a_speed_and_undo() {
    let computer = Computer::start();
    let window = computer.window();
    computer.sends(0, BTN_SIDE, &[BTN_SIDE]);
    window.give("Back", "Copy");
    window.did("Back set to Copy");
    computer.sends(0, BTN_SIDE, &[CTRL, C]);
    window.faster();
    window.did("DPI set to 1600");
    eventually("faster", || computer.g502().dpi() == 1600);

    window.page().invoke_undo();
    window.did("Undone");
    eventually("slower", || computer.g502().dpi() == 1200);
    window.page().invoke_undo();
    window.did("Undone");
    computer.sends(0, BTN_SIDE, &[BTN_SIDE]);
    window.page().invoke_redo();
    window.did("Redone");
    computer.sends(0, BTN_SIDE, &[CTRL, C]);

    // The service was told to start with the computer, by its own name.
    let file = computer.folder.join("autostart/ratonerad.desktop");
    let text = std::fs::read_to_string(file).unwrap();
    assert!(text.contains("/ratonerad"), "{text}");

    // And back to how it was before all this.
    window.reset_mouse();
    window.did("PLUS reset");
    eventually("on its own", || computer.g502().is_on_its_own());
    window.close();
}

#[test]
fn any_mouse_and_the_speed_of_the_desktop() {
    let computer = Computer::start();
    let window = computer.window_of(1);
    assert_eq!(window.page().get_title(), "Some mouse");
    assert_eq!(window.page().get_speed(), "0");
    window.faster();
    window.did("Pointer speed set to +");
    eventually("KWin", || computer.kwin.pointer(NODES[1]).speed == 0.1);
    window.give("Back", "Copy");
    window.did("Back set to Copy");
    computer.sends(1, BTN_SIDE, &[CTRL, C]);
    window.page().invoke_undo();
    window.page().invoke_undo();
    window.did("Undone");
    eventually("KWin", || computer.kwin.pointer(NODES[1]).speed == 0.0);
    computer.sends(1, BTN_SIDE, &[BTN_SIDE]);
    window.close();
}

#[test]
fn restoring_the_mouse_puts_the_speed_of_the_desktop_back_too() {
    // Between two of our steps: the desktop has finer ones.
    let own = Pointer {
        speed: 0.25,
        ..Pointer::default()
    };
    let mut computer = Computer::with(own.clone());
    let speed = |computer: &Computer| computer.kwin.pointer(NODES[1]).speed;
    let window = computer.window_of(1);
    window.shows("its speed", |p| has_speed(p, "+3"));
    window.faster();
    window.did("Pointer speed set to +");
    eventually("faster", || speed(&computer) == 0.4);

    // Whoever starts the service again has not forgotten how it was.
    computer.stop_service();
    window.shows("stopped", |p| p.get_notice_button() == "Start");
    computer.start_service();
    window.open_again(1);
    window.shows("its speed", |p| has_speed(p, "+4"));
    window.faster();
    window.did("Pointer speed set to +");
    eventually("faster again", || speed(&computer) == 0.5);

    window.reset_mouse();
    window.did("Some mouse reset");
    eventually("as it was", || computer.kwin.pointer(NODES[1]) == own);
    window.page().invoke_undo();
    window.did("Undone");
    eventually("as set up", || speed(&computer) == 0.5);
    window.reset_mouse();
    window.did("Some mouse reset");
    eventually("as it was", || computer.kwin.pointer(NODES[1]) == own);
    window.close();
}

/// The buttons of the mouse and the window change the same speed.
#[test]
fn the_speed_changed_on_the_mouse_and_in_the_window() {
    let computer = Computer::start();
    let window = computer.window();
    window.faster();
    window.did("DPI set to 1600");
    eventually("faster", || computer.g502().dpi() == 1600);
    for action in [Action::press("dpi_up"), Action::release("dpi_up")] {
        computer.g502().act(action);
    }
    window.shows("the next step", |p| has_speed(p, "2400"));
    window.page().invoke_change_speed(false);
    window.did("DPI set to 2000");
    for action in [Action::press("dpi_down"), Action::release("dpi_down")] {
        computer.g502().act(action);
    }
    eventually("slower with the mouse", || computer.g502().dpi() == 1600);
    window.shows("the step before", |p| has_speed(p, "1600"));
    // This leads back to what is saved: nothing to save, but something to do.
    window.faster();
    eventually("faster again", || computer.g502().dpi() == 2000);
    window.close();
}

#[test]
fn a_game_with_settings_of_its_own() {
    let computer = Computer::start();
    let window = computer.window();
    window.give("Back", "Copy");
    window.did("Back set to Copy");
    computer.in_front("Deep Rock");
    computer.in_front("io.github.ratonera");
    window.add_program("Deep Rock");
    window.give("Back", "Paste");
    window.did("Back set to Paste in Deep Rock");
    computer.sends(0, BTN_SIDE, &[CTRL, V]);

    computer.in_front("Mail");
    window.shows("the usual one", |p| active_profile(p) == "Desktop");
    assert_eq!(window.does("Back"), "Copy");
    computer.sends(0, BTN_SIDE, &[CTRL, C]);
    computer.in_front("Deep Rock");
    window.shows("the game", |p| active_profile(p) == "Deep Rock");
    computer.sends(0, BTN_SIDE, &[CTRL, V]);
    window.choose_profile("Desktop");
    window.shows("by hand", |p| active_profile(p) == "Desktop");
    computer.sends(0, BTN_SIDE, &[CTRL, C]);
    window.close();
}

#[test]
fn the_service_ends_and_comes_back() {
    let mut computer = Computer::start();
    let window = computer.window();
    window.give("Back", "Copy");
    window.did("Back set to Copy");
    computer.stop_service();
    window.shows("stopped", |p| p.get_notice_button() == "Start");
    assert!(computer.g502().is_on_its_own());
    // Nobody can start it on this bus, and the window says so.
    window.page().invoke_act();
    window.shows("why", |p| {
        p.get_notice_title() == "Ratonera could not start" && p.get_notice_button() != ""
    });
    computer.start_service();
    window.open_again(0);
    window.shows("its speed", |p| has_speed(p, "1200"));
    assert_eq!(window.does("Back"), "Copy");
    computer.has_taken_over();
    computer.sends(0, BTN_SIDE, &[CTRL, C]);
    window.give("Back", "Paste");
    window.did("Back set to Paste");
    computer.sends(0, BTN_SIDE, &[CTRL, V]);
    window.close();
}

#[test]
fn a_change_while_the_mouse_sleeps() {
    let computer = Computer::start();
    let window = computer.window();
    window.give("Back", "Copy");
    window.did("Back set to Copy");
    computer.g502().act(Action::SwitchOff);
    window.shows("away", |p| p.get_status().starts_with("Disconnected"));
    window.give("Back", "Paste");
    window.did("Back set to Paste. Applies once connected.");
    window.faster();
    window.did("DPI set to 1600. Applies once connected.");
    computer.g502().act(Action::SwitchOn);
    window.shows("back", |p| p.get_status() == "Simulated");
    eventually("faster", || computer.g502().dpi() == 1600);
    computer.sends(0, BTN_SIDE, &[CTRL, V]);
    window.close();
}

/// The computer sleeps with the window open.
#[test]
fn the_computer_sleeps() {
    let computer = Computer::start();
    let window = computer.window();
    window.give("Back", "Copy");
    window.did("Back set to Copy");
    eventually("a moment before sleep", || computer.logind.is_held());
    computer.logind.sleeps(true);
    eventually("it may sleep", || !computer.logind.is_held());
    assert!(computer.g502().is_on_its_own());
    computer.logind.sleeps(false);
    computer.has_taken_over();
    window.shows("connected", |p| p.get_status() == "Simulated");
    computer.sends(0, BTN_SIDE, &[CTRL, C]);
    window.close();
}

#[test]
fn two_windows() {
    let computer = Computer::start();
    let one = computer.window();
    // The first change takes the mouse over.
    one.give("Forward", "Undo");
    one.did("Forward set to Undo");
    let two = computer.window();

    // The first press after the mouse was taken over is still its own.
    computer.has_taken_over();
    computer.sends(0, BTN_SIDE, &[BTN_SIDE]);

    // The buttons are told to one window at a time, and work again when it has gone away.
    // Both light up the button while it is held, and it goes on doing its work.
    one.app.set_keyboard(true);
    two.app.set_keyboard(true);
    let is_held = |window: &Window| window.page().get_buttons().iter().any(|b| b.held);
    eventually("the button", || {
        computer.button("back", false);
        computer.button("back", true);
        two.hear();
        one.hear();
        is_held(&one) && is_held(&two)
    });
    computer.button("back", false);
    for window in [&one, &two] {
        window.shows("it is released", |p| {
            !p.get_buttons().iter().any(|b| b.held)
        });
    }
    computer.sends(0, BTN_SIDE, &[BTN_SIDE]);

    one.give("Back", "Copy");
    one.did("Back set to Copy");
    two.did("The settings changed outside this window");
    assert_eq!(two.does("Back"), "Copy");
    two.faster();
    two.did("DPI set to 1600");
    one.did("The settings changed outside this window");
    one.shows("the new speed", |p| has_speed(p, "1600"));

    // Both at the same moment: neither overwrites the other unseen.
    one.give("Back", "Undo");
    two.give("Forward", "Paste");
    one.shows("an answer", |p| {
        p.get_announced().contains("Back set to Undo") || p.get_said().contains("outside")
    });
    two.shows("an answer", |p| {
        p.get_announced().contains("Forward set to Paste") || p.get_said().contains("outside")
    });

    one.close();
    two.close();
}

const BLUE: [u8; 3] = [0, 0, 255];
const RED: [u8; 3] = [255, 0, 0];

#[test]
fn a_colour_chosen_in_the_window_is_on_the_mouse() {
    let computer = Computer::start();
    let window = computer.window();
    window.turn_to("Lighting");
    assert_eq!(computer.g502().glow(), Glow::Own(0));
    window.color("Blue");
    window.did("Lighting set to blue");
    computer.glows(BLUE, 60);
    // One light by itself, and what the mouse plays alone.
    window.page().invoke_choose_lamp(2);
    window.color("Red");
    window.did("Light 3 set to red");
    let red = [153, 0, 0];
    eventually(
        "one red light",
        || matches!(computer.g502().glow(), Glow::Each(lights) if lights.values().filter(|c| **c == red).count() == 1),
    );
    window.effect("Wave");
    let is_wave = |way: u8| matches!(computer.g502().glow(), Glow::Effect(4, p) if p[7] == way);
    eventually("a wave", || is_wave(1));
    window.page().invoke_reverse();
    window.did("Wave direction reversed");
    eventually("the other way", || is_wave(6));
    window.effect("Logitech animation");
    window.did("Lighting set to Logitech animation");
    eventually("its animation", || {
        matches!(computer.g502().glow(), Glow::Effect(0x0F, _))
    });
    window.effect("Off");
    window.did("Lighting turned off");
    eventually("dark", || {
        matches!(computer.g502().glow(), Glow::Effect(0, _))
    });
    window.effect("Device default");
    window.did("Lighting reset to default");
    eventually("its own", || computer.g502().glow() == Glow::Own(0));
    assert_eq!(computer.g502().violations(), Vec::<String>::new());
    window.close();
}

/// How bright blue is, in percent of all of it.
fn is_blue(mouse: &SimMouse, percent: u16) -> bool {
    matches!(mouse.glow(), Glow::Effect(1, p) if p[..3] == [0, 0, (255 * percent / 100) as u8])
}

/// A step that a button of the mouse has chosen, and a macro that plays, have nothing to do with
/// the lights.
#[test]
fn dragging_on_the_lights_page_disturbs_nothing_else() {
    let computer = Computer::start();
    let window = computer.window();
    window.faster();
    window.did("DPI set to 1600");
    window.turn_to("Lighting");
    window.color("Blue");
    window.did("Lighting set to blue");
    computer.glows(BLUE, 60);
    for down in [true, false] {
        computer.button("dpi_up", down);
    }
    let chosen = computer.g502().dpi();
    assert_ne!(chosen, 1600);
    let page = window.page();
    // The first is where it already is.
    for places in [vec![0.6, 0.8], vec![0.4, 0.7]] {
        for place in &places {
            page.invoke_slide(SlideKind::Brightness, *place);
            let percent = (place * 100.) as u16;
            window.meanwhile("the preview", || is_blue(computer.g502(), percent));
        }
        page.invoke_slide_to(SlideKind::Brightness, *places.last().unwrap());
        window.did("Brightness set to");
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(computer.g502().dpi(), chosen);
    }
    window.close();
}

const DIES: &str = "RATONERA_TEST_BUS";

/// Not a test but the other process of the next one, where it is told a bus: a window under a hand
/// that never lets go.
#[test]
fn a_window_that_will_be_killed() {
    let Ok(bus) = std::env::var(DIES) else {
        return;
    };
    let window = Window(Program::start(Bus::At(bus)));
    window.open_again(0);
    window.turn_to("Lighting");
    window.page().invoke_slide(SlideKind::Brightness, 1.0);
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end {
        window.page().invoke_slide(SlideKind::Brightness, 1.0);
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(100));
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_preview_dies_with_its_window() {
    let computer = Computer::start();
    let window = computer.window();
    window.turn_to("Lighting");
    window.color("Blue");
    window.did("Lighting set to blue");
    computer.glows(BLUE, 60);
    let mut other = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "together::a_window_that_will_be_killed"])
        .env(DIES, computer.bus.socket())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    eventually("the preview", || is_blue(computer.g502(), 100));
    // SIGKILL: it can put nothing in order any more.
    other.kill().unwrap();
    other.wait().unwrap();
    let killed = Instant::now();
    computer.glows(BLUE, 60);
    // Not only because every preview ends after a while.
    assert!(killed.elapsed() < ratonera_ipc::PREVIEW / 5);
    // And this one can go on.
    window.color("Red");
    computer.glows(RED, 60);
    window.close();
}

#[test]
fn a_macro_is_recorded_named_and_played_by_two_buttons() {
    let computer = Computer::start();
    let window = computer.window();
    window.turn_to("Macros");
    let page = window.page();
    page.invoke_record_macro();
    window.app.key(A, true, 0);
    window.app.key(A, false, 5);
    window.app.key(B, true, 10);
    window.app.key(B, false, 15);
    page.invoke_stop();
    window.did("Recording 1 saved");
    page.invoke_typing_macro_name("Greeting".into());
    page.invoke_typed();
    window.did("renamed");
    for (at, button) in ["Back", "Forward"].into_iter().enumerate() {
        window.turn_to("Macros");
        page.invoke_put_on_button();
        assert!(page.get_placing());
        let row = page.get_buttons().iter().position(|b| b.name == button);
        page.invoke_open(row.unwrap() as i32);
        window.did(&format!("{button} set to"));
        computer.sends(0, [BTN_SIDE, BTN_EXTRA][at], &[A, B]);
        assert!(window.does(button).contains("Greeting"));
    }
    window.turn_to("Macros");
    assert_eq!(page.get_plays_it(), "Assigned to Back, Forward");
    let file = || std::fs::read_to_string(computer.folder.join("config/settings.toml")).unwrap();
    assert!(file().contains("Greeting"));

    // Both play the one macro: what is changed in it counts for both.
    page.invoke_choose_key(0);
    page.invoke_remove_key();
    window.did("Greeting: ");
    for button in [BTN_SIDE, BTN_EXTRA] {
        computer.sends(0, button, &[B]);
    }
    page.invoke_delete_macro();
    window.did("Greeting deleted");
    computer.sends(0, BTN_SIDE, &[BTN_SIDE]);
    computer.sends(0, BTN_EXTRA, &[BTN_EXTRA]);
    assert!(!file().contains("Greeting"));
    window.close();
}

/// Closing the window is one more way to go on to something else.
#[test]
fn a_name_that_was_being_typed_is_saved_when_the_window_closes() {
    let computer = Computer::start();
    let window = computer.window();
    window.turn_to("Macros");
    let page = window.page();
    page.invoke_record_macro();
    window.app.key(A, true, 0);
    window.app.key(A, false, 5);
    page.invoke_stop();
    window.did("Recording 1 saved");
    page.invoke_typing_macro_name("Greeting".into());
    window.close();
    let file = computer.folder.join("config/settings.toml");
    let file = std::fs::read_to_string(file).unwrap();
    assert!(file.contains("Greeting"), "{file}");
}

/// Its buttons belong to the recording as the keys do.
#[test]
fn a_button_of_the_mouse_is_recorded_too() {
    let computer = Computer::start();
    let window = computer.window();
    window.give("Back", "Copy");
    window.did("Back set to Copy");
    computer.sends(0, BTN_SIDE, &[CTRL, C]);
    window.turn_to("Macros");
    let page = window.page();
    window.app.set_keyboard(true);
    page.invoke_record_macro();
    std::thread::sleep(Duration::from_millis(50));
    computer.received();
    let did = [true, false].map(|down| computer.button("back", down));
    assert_eq!(did.concat(), [], "it does its work instead");
    window.shows("the recorded button", |p| p.get_heard().contains("Back"));
    page.invoke_stop();
    window.did("Recording 1 saved");
    assert_eq!(page.get_keys().row_count(), 1);
    // And then it does its work again.
    computer.sends(0, BTN_SIDE, &[CTRL, C]);
    window.close();
}

/// Makes this button the one that opens the second actions.
fn holds_the_second_set(window: &Window, button: &str) {
    let page = window.page();
    page.invoke_choose_set(1);
    assert!(page.get_second() && page.get_placing());
    let row = page.get_buttons().iter().position(|b| b.name == button);
    page.invoke_open(row.unwrap() as i32);
    window.did(&format!("{button} opens the second actions"));
    assert!(page.get_second() && !page.get_placing());
}

#[test]
fn the_second_set_while_the_profile_changes() {
    let computer = Computer::start();
    let window = computer.window();
    computer.in_front("Deep Rock");
    computer.in_front("io.github.ratonera");
    let page = window.page();
    window.add_program("Deep Rock");
    window.give("Back", "Paste");
    window.did("Back set to Paste in Deep Rock");
    // The first change takes the mouse over, and the first press after that is still its own.
    computer.has_taken_over();
    computer.sends(0, BTN_SIDE, &[BTN_SIDE]);
    window.choose_profile("Desktop");
    window.shows("the usual one", |p| active_profile(p) == "Desktop");
    computer.back_is_ours(false);

    holds_the_second_set(&window, "Thumb button");
    // The button that opens it is taken back while its set is on the page.
    page.invoke_undo();
    window.did("Undone");
    assert!(!page.get_second());
    page.invoke_redo();
    window.did("Redone");
    page.invoke_choose_set(1);
    assert!(page.get_second() && !page.get_placing());
    window.give("Back", "Copy");
    window.did("Back set to Copy as second action");
    computer.back_is_ours(true);
    computer.sends(0, BTN_SIDE, &[BTN_SIDE]);
    computer.button("dpi_shift", true);
    computer.sends(0, BTN_SIDE, &[CTRL, C]);

    // While the button is held. The game has no second actions.
    window.choose_profile("Deep Rock");
    window.shows("the game", |p| active_profile(p) == "Deep Rock");
    computer.sends(0, BTN_SIDE, &[CTRL, V]);
    // What nobody can reach is not on the page.
    assert!(!page.get_second());
    assert_eq!(window.does("Back"), "Paste");
    window.choose_profile("Desktop");
    window.shows("the usual one", |p| active_profile(p) == "Desktop");
    computer.sends(0, BTN_SIDE, &[CTRL, C]);
    computer.button("dpi_shift", false);
    computer.sends(0, BTN_SIDE, &[BTN_SIDE]);
    assert!(computer.g502().pressed().is_empty());
    window.close();
}

fn click(panel: &Panel, label: &str) {
    eventually(label, || panel.menu().find(label).is_some());
    panel.click(panel.menu().find(label).unwrap().id);
}

#[test]
fn the_menu_of_the_icon_and_the_window() {
    let computer = Computer::start();
    let panel = Panel::start(&computer.bus);
    let window = computer.window();
    eventually("the icon", || panel.icons() == 1);
    computer.in_front("Deep Rock");
    computer.in_front("io.github.ratonera");
    window.add_program("Deep Rock");
    let marked = |label: &str| {
        panel
            .menu()
            .find(label)
            .is_some_and(|l| l.is_on == Some(true))
    };
    eventually("the game in the menu", || {
        panel.menu().find("Profile: Deep Rock").is_some()
    });
    click(&panel, "Desktop");
    window.shows("the usual one", |p| active_profile(p) == "Desktop");
    eventually("the mark", || marked("Desktop"));
    click(&panel, "Automatic");
    eventually("the mark", || marked("Automatic"));

    // A macro that goes on by itself ends from there.
    window.turn_to("Macros");
    let page = window.page();
    page.invoke_record_macro();
    window.app.key(A, true, 0);
    window.app.key(A, false, 10);
    page.invoke_stop();
    window.did("Recording 1 saved");
    page.invoke_choose_mode(2);
    window.did("plays until pressed again");
    page.invoke_put_on_button();
    let row = page.get_buttons().iter().position(|b| b.name == "Back");
    page.invoke_open(row.unwrap() as i32);
    window.did("Back set to");
    computer.received();
    eventually("it plays", || {
        computer.button("back", true);
        computer.button("back", false);
        std::thread::sleep(Duration::from_millis(60));
        computer.received().len() > 2
    });
    // Neither a colour nor looking at one ends it.
    window.turn_to("Lighting");
    window.color("Blue");
    window.did("Lighting set to blue");
    computer.glows(BLUE, 60);
    page.invoke_slide(SlideKind::Brightness, 0.9);
    window.meanwhile("the preview", || is_blue(computer.g502(), 90));
    computer.received();
    std::thread::sleep(Duration::from_millis(60));
    assert!(computer.received().len() > 2, "the macro has ended");
    page.invoke_stop_sliding();
    window.meanwhile("as it was", || is_blue(computer.g502(), 60));
    click(&panel, "Stop all macros");
    eventually("silence", || {
        computer.received();
        std::thread::sleep(Duration::from_millis(60));
        computer.received().is_empty()
    });

    computer.pause(true);
    window.shows("paused", is_paused);
    eventually("its own", || computer.g502().is_on_its_own());
    assert_eq!(computer.g502().glow(), Glow::Own(0));
    window.close();
}

#[test]
fn restoring_gives_back_buttons_speed_and_lights() {
    let computer = Computer::start();
    let mouse = computer.g502();
    let table = mouse.table();
    let before = (mouse.dpi(), mouse.report_rate_hz(), mouse.glow());
    let window = computer.window();
    let page = window.page();
    window.give("Back", "Copy");
    window.did("Back set to Copy");
    window.faster();
    window.did("DPI set to 1600");
    let rates = page.get_rates();
    let other = rates.iter().position(|r| !r.now).unwrap();
    page.invoke_choose_rate(other as i32);
    window.did("Polling rate set to");
    window.turn_to("Lighting");
    window.color("Red");
    window.did("Lighting set to red");
    let is_set_up = || {
        eventually("the speed", || mouse.dpi() == 1600);
        eventually("the rate", || mouse.report_rate_hz() != before.1);
        computer.glows(RED, 60);
        computer.sends(0, BTN_SIDE, &[CTRL, C]);
    };
    is_set_up();
    for _ in 0..2 {
        // In the middle of a drag, whose colour may not stay either.
        page.invoke_slide(SlideKind::Brightness, 1.0);
        window.reset_mouse();
        window.did("PLUS reset");
        eventually("on its own", || mouse.is_on_its_own());
        assert_eq!((mouse.dpi(), mouse.report_rate_hz(), mouse.glow()), before);
        assert_eq!(mouse.table(), table);
        assert!(!mouse.lights_are_claimed());
        let clicked = [true, false].map(|down| computer.button("back", down));
        let own = [(BTN_SIDE, true), (BTN_SIDE, false)];
        assert_eq!(clicked.concat(), own);
        page.invoke_undo();
        window.did("Undone");
        is_set_up();
        window.turn_to("Lighting");
    }
    assert_eq!(mouse.violations(), Vec::<String>::new());
    window.close();
}
