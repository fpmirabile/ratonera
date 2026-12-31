//! The program without its screen: the thread that talks to the service, a bus of this test's own,
//! and simulated mice behind it.
use crate::common::{FIRST, in_our_hands, no_screen, with_mouse};
use ratonera_fakes::PrivateBus;
use ratonera_ipc::fake::FakeHost;
use ratonera_ipc::{Bus, CLOSING, Error, Host, Listener, OnlyWindow, Session, serve};
use ratonera_model::DESKTOP;
use ratonera_ui::view::News;
use ratonera_ui::window::Page;
use ratonera_ui::worker::{OnBus, Order, end, work};
use ratonera_ui::{App, demo};
use slint::ComponentHandle;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// As `main` puts it together.
pub struct Program {
    pub app: Rc<App>,
    orders: Sender<Order>,
    /// The event loop of a real window would be told instead.
    arrived: Receiver<()>,
    worker: Option<JoinHandle<()>>,
    bus: Bus,
}

impl Program {
    pub fn start(bus: Bus) -> Self {
        no_screen();
        let (orders, to_do) = channel();
        let (tell, news) = channel::<News>();
        let (arrive, arrived) = channel();
        let ask = orders.clone();
        let app = App::new(news, move |r| ask.send(Order::Ask(r)).unwrap()).unwrap();
        let service = OnBus::new(bus.clone(), orders.clone(), None);
        let again = orders.clone();
        let choose = |_| Err(Error::Failed("There is no portal here.".into()));
        let tell = move |news| {
            let _ = tell.send(news);
            let _ = arrive.send(());
        };
        let worker = thread::spawn(move || work(service, to_do, again, || Ok(()), choose, tell));
        Self {
            app,
            orders,
            arrived,
            worker: Some(worker),
            bus,
        }
    }

    /// The first page is there, with the first mouse.
    pub fn until_there(&self) {
        self.until("a card", |p| slint::Model::row_count(&p.get_cards()) > 0);
    }

    pub fn page(&self) -> Page<'_> {
        self.app.window.global::<Page>()
    }

    /// Reacts to what arrives until this is true.
    pub fn until(&self, what: &str, is: impl Fn(&Page) -> bool) {
        while !is(&self.page()) {
            let arrived = self.arrived.recv_timeout(Duration::from_secs(10));
            arrived.unwrap_or_else(|_| panic!("{what}: {}", self.page().get_said()));
            self.page().invoke_news();
        }
    }

    /// Reacts to what has arrived, without waiting for more.
    pub fn hear(&self) {
        while self.arrived.try_recv().is_ok() {
            self.page().invoke_news();
        }
    }

    /// The same for what is not on the page. The time of the window goes on meanwhile.
    pub fn meanwhile(&self, what: &str, is: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(4);
        while !is() {
            assert!(Instant::now() < end, "{what}: {}", self.page().get_said());
            if self.arrived.recv_timeout(Duration::from_millis(5)).is_ok() {
                self.page().invoke_news();
            }
            i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(5));
        }
    }

    /// As `main` does it once the window is away.
    pub fn close(self) {
        self.end(None, false);
    }

    /// See `worker::end`.
    pub fn end(mut self, only: Option<OnlyWindow>, is_over: bool) {
        let worker = self.worker.take().unwrap();
        let bus = self.bus.clone();
        end(&self.app, &self.orders, worker, only, is_over, bus);
    }
}

#[test]
fn the_window_talks_to_the_service_over_a_bus() {
    let bus = PrivateBus::start();
    let host = in_our_hands(demo::known("g502-x-plus").unwrap());
    let service = serve(Arc::new(host.clone()), bus.address()).unwrap();
    let program = Program::start(bus.address());
    program.until_there();
    program.page().invoke_open_card(0);
    assert_eq!(program.page().get_title(), "Logitech G502 X PLUS");

    // The buttons light up while they are held, as soon as the service knows that somebody looks.
    program.app.set_keyboard(true);
    let is_held = |p: &Page| slint::Model::iter(&p.get_buttons()).any(|b| b.held);
    program.meanwhile("the button", || {
        host.button(FIRST, &"back".into(), true);
        is_held(&program.page())
    });
    host.button(FIRST, &"back".into(), false);
    program.until("it is released", |p| !is_held(p));
    program.app.set_keyboard(false);

    program.page().invoke_change_speed(true);
    program.until("saved", |p| p.get_announced() == "DPI set to 1600");

    // What happens elsewhere arrives by itself.
    host.in_front("deep.exe", "Deep Rock");
    program.page().invoke_show_profiles();
    program.page().invoke_new_profile();
    let first = |p: &Page| slint::Model::row_data(&p.get_programs(), 0);
    let is_first = move |p: &Page| first(p).is_some_and(|p| p.name == "Deep Rock");
    program.until("the program in front", is_first);
    program.page().invoke_add_program(0);
    let is_there =
        |p: &Page| slint::Model::iter(&p.get_profiles()).any(|p| p.name == "Deep Rock" && p.now);
    program.until("its profile", is_there);

    // The service ends, and comes back.
    drop(service);
    program.page().invoke_show_settings();
    program.until("stopped", |p| p.get_service().button == "Start");
    let service = serve(Arc::new(host.clone()), bus.address()).unwrap();
    program.page().invoke_act_on_service();
    program.until("started", |p| p.get_service().word == "Running");
    program.close();
    drop(service);
}

/// From the settings of one computer to those of the next. No portal here, so the path is typed.
#[test]
fn all_settings_go_to_a_file_and_back() {
    let folder = ratonera_sim::temp::folder("ui-bus-one-file");
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("mine.toml").display().to_string();
    let bus = PrivateBus::start();
    let host = in_our_hands(demo::known("g502-x-plus").unwrap());
    host.in_front("deep.exe", "Deep Rock");
    let service = serve(Arc::new(host.clone()), bus.address()).unwrap();
    let program = Program::start(bus.address());
    program.until_there();
    let page = program.page();
    let profiles = |p: &Page| slint::Model::row_count(&p.get_profiles());
    page.invoke_show_profiles();
    page.invoke_new_profile();
    program.until("a program", |p| {
        slint::Model::row_count(&p.get_programs()) > 0
    });
    page.invoke_add_program(0);
    program.until("its profile", |p| profiles(p) == 2);

    page.invoke_show_settings();
    page.invoke_save_to_file();
    program.until("a path", |p| p.get_types_path() && p.get_path_saves());
    page.invoke_typing_path(path.as_str().into());
    page.invoke_use_path();
    program.until("saved", |p| p.get_file_said() == format!("Saved as {path}"));

    page.invoke_undo();
    program.until("no profile", |p| profiles(p) == 1);
    page.invoke_bring_from_file();
    program.until("a path", |p| p.get_types_path() && !p.get_path_saves());
    page.invoke_typing_path(path.as_str().into());
    page.invoke_use_path();
    program.until("the question", |p| p.get_file_inside() != "");
    assert_eq!(profiles(&page), 1);
    page.invoke_use_file();
    program.until("the copy", |p| p.get_file_said().contains("before.toml"));
    program.until("the profile of the file", |p| profiles(p) == 2);
    page.invoke_undo();
    program.until("taken back", |p| profiles(p) == 1);
    program.close();
    drop(service);
    std::fs::remove_dir_all(folder).unwrap();
}

/// The program alone, without the rest of the package.
#[test]
fn a_service_that_is_not_installed_is_said() {
    let bus = PrivateBus::start();
    let program = Program::start(bus.address());
    program.until("the answer", |p| {
        p.get_notice_title() == "Ratonera could not start"
    });
    let text = program.page().get_notice_text();
    assert!(text.contains("install Ratonera again"), "{text}");
    assert_eq!(program.page().get_notice_button(), "Try again");
    // It has no log either.
    assert_eq!(program.page().get_notice_command(), "");
    program.close();
}

/// The window is closed while changes wait for the one before them.
#[test]
fn closing_the_window_loses_no_change() {
    let bus = PrivateBus::start();
    let host = with_mouse(demo::known("g502-x-plus").unwrap());
    let service = serve(Arc::new(host.clone()), bus.address()).unwrap();
    let program = Program::start(bus.address());
    program.until_there();
    program.page().invoke_open_card(0);
    for _ in 0..4 {
        program.page().invoke_change_speed(true);
    }
    program.close();
    let person = host.connect(Box::new(|_| {}));
    let (_, settings) = person.settings().unwrap();
    let dpi = settings.mouse_profile("g502-x-plus", &DESKTOP).dpi.unwrap();
    assert_eq!(dpi.stages[dpi.active], 3200);
    drop(service);
}

/// Everything takes it longer than the window has.
struct Slow(FakeHost);

impl Host for Slow {
    fn connect(&self, listener: Listener) -> Box<dyn Session> {
        thread::sleep(CLOSING + Duration::from_millis(200));
        self.0.connect(listener)
    }

    fn stop(&self) {
        self.0.stop();
    }
}

/// The window waits for its answer, and what it asks is not all that it has to say.
#[test]
fn a_service_that_does_not_answer_is_ended_too() {
    let bus = PrivateBus::start();
    let host = with_mouse(demo::known("g502-x-plus").unwrap());
    let service = serve(Arc::new(Slow(host.clone())), bus.address()).unwrap();
    let program = Program::start(bus.address());
    program.page().invoke_quit();
    let start = Instant::now();
    program.close();
    assert!(start.elapsed() < 3 * CLOSING, "{:?}", start.elapsed());
    crate::together::eventually("the end", || host.is_stopped());
    drop(service);
}

/// It hangs while it gives the mice back.
struct Hanging(FakeHost);

impl Host for Hanging {
    fn connect(&self, listener: Listener) -> Box<dyn Session> {
        self.0.connect(listener)
    }

    fn stop(&self) {
        thread::sleep(Duration::from_millis(700));
        self.0.stop();
    }
}

/// "Stop" waits for it, and the window goes on meanwhile.
#[test]
fn a_service_that_hangs_is_stopped_all_the_same() {
    let bus = PrivateBus::start();
    let host = with_mouse(demo::known("g502-x-plus").unwrap());
    let service = serve(Arc::new(Hanging(host.clone())), bus.address()).unwrap();
    // As the program of the service does.
    let stopped = host.clone();
    let ends = thread::spawn(move || {
        crate::together::eventually("the call", || stopped.is_stopped());
        drop(service);
    });
    let program = Program::start(bus.address());
    program.until_there();
    program.page().invoke_show_settings();
    program.page().invoke_act_on_service();
    for _ in 0..2 {
        assert_eq!(program.page().get_service().button, "One moment...");
        // Nothing more, however often it is clicked.
        program.page().invoke_act_on_service();
    }
    program.until("the end", |p| p.get_service().word == "Stopped");
    assert_eq!(program.page().get_service().button, "Start");
    program.close();
    ends.join().unwrap();
}

/// The person closes the window again at once. The service comes up a moment later, when nobody would
/// be there to end it.
#[test]
fn a_service_that_is_still_starting_is_ended_too() {
    let bus = PrivateBus::start();
    // The bus takes this for the service, until somebody has its name.
    let folder = bus.socket().strip_prefix("unix:path=").unwrap();
    let folder = Path::new(folder.split_once("/bus").unwrap().0);
    let service = "[D-BUS Service]\nName=io.github.ratonera\nExec=/bin/sleep 3\n";
    std::fs::write(folder.join("io.github.ratonera.service"), service).unwrap();
    let host = with_mouse(demo::known("g502-x-plus").unwrap());
    let program = Program::start(bus.address());
    let is_asked = || program.app.view().is_starting_service();
    program.meanwhile("the start", is_asked);
    program.page().invoke_quit();
    let (address, late) = (bus.address(), host.clone());
    let starts = thread::spawn(move || {
        thread::sleep(CLOSING + Duration::from_millis(500));
        serve(Arc::new(late), address).unwrap()
    });
    program.close();
    // The process is gone now, so whatever has not reached the service never will.
    assert!(host.is_stopped());
    drop(starts.join().unwrap());
}

/// Nobody to talk to: the window says so instead of standing still, and ends when it is closed.
#[test]
fn without_a_bus_the_window_still_opens_and_closes() {
    let program = Program::start(Bus::At("unix:path=/nowhere/ratonera".into()));
    program.until("a notice", |p| !p.get_notice_title().is_empty());
    program.close();
}
