//! A real window without a screen: drawn by the renderer that people get, driven by events, and
//! connected with the simulated mice of `ratonera_ipc::fake` through the same `worker` as the
//! program. Everything happens on one thread, when `settle` is called.
#![allow(
    dead_code,
    reason = "not every program that includes this file uses all of it"
)]
use i_slint_backend_testing::{TestingBackend, TestingBackendOptions, mock_elapsed_time};
use ratonera_ipc::fake::FakeHost;
use ratonera_ipc::{Error, Fix, Host, MouseState, Result, Session};
use ratonera_model::ipc::MouseKey;
use ratonera_model::{Config, DESKTOP, MouseProfile, Settings};
use ratonera_ui::App;
use ratonera_ui::view::{self, Failure, News, Repair, Request, Truth, View};
use ratonera_ui::window::Page;
use ratonera_ui::worker::{Order, Reach, answer};
use slint::platform::WindowEvent;
use slint::{ComponentHandle, LogicalSize, Model, PhysicalSize, SharedString};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

/// Once per thread, before the first window.
pub fn no_screen() {
    let options = TestingBackendOptions {
        mock_time: true,
        renderer_name: Some("software".into()),
        ..Default::default()
    };
    // An error means that this thread has it already.
    let _ = slint::platform::set_platform(Box::new(TestingBackend::new(options)));
}

/// The way to the simulated mice. What the bus does for the real service, the fields do.
struct NoBus {
    host: FakeHost,
    session: Option<Box<dyn Session>>,
    events: Sender<Order>,
    /// Why it cannot be started.
    broken: Rc<RefCell<Option<Error>>>,
    downloads: PathBuf,
}

impl Reach for NoBus {
    fn session(&mut self) -> Result<&dyn Session> {
        if self.session.is_none() {
            let events = self.events.clone();
            let listener = Box::new(move |e| drop(events.send(Order::Event(e))));
            self.session = Some(self.host.connect(listener));
        }
        Ok(self.session.as_deref().expect("connected above"))
    }

    fn start_service(&mut self) -> Result<()> {
        match &*self.broken.borrow() {
            Some(e) => Err(e.clone()),
            None => {
                self.host.start();
                Ok(())
            }
        }
    }

    fn restart_service(&mut self) -> Result<()> {
        self.stop_service()?;
        self.start_service()
    }

    fn stop_service(&mut self) -> Result<()> {
        self.host.stop();
        Ok(())
    }

    fn apps(&mut self) -> Vec<view::App> {
        ["Calculator", "Firefox", "Steam"].map(app).into()
    }

    fn downloads(&self) -> Option<PathBuf> {
        Some(self.downloads.clone())
    }
}

/// An installed program, started by its name.
pub fn app(name: &str) -> view::App {
    view::App {
        name: name.into(),
        program: name.to_lowercase(),
        args: vec![],
    }
}

/// Not there, and nothing is saved in it before a test says so.
pub const DOWNLOADS: &str = "/home/me/Downloads";

/// As `logs::read` gives them.
pub const LOGS: &str = "\
Dec 30 09:12:04 systemd[1021]: Starting Ratonera, buttons and profiles for mice...
Dec 30 09:12:04 ratonerad[2210]: Ratonera 0.6.0, 1 mouse.
Dec 30 09:12:04 systemd[1021]: Started Ratonera, buttons and profiles for mice.
Dec 30 18:40:51 ratonerad[2210]: Handing the mice back.
Dec 30 18:40:51 ratonerad[2210]: Done.";

/// The service and the way to it, without the window.
pub struct Service {
    pub host: FakeHost,
    orders: Receiver<Order>,
    pub order: Sender<Order>,
    reach: RefCell<NoBus>,
    pub broken: Rc<RefCell<Option<Error>>>,
    /// Every request, in order.
    pub asked: RefCell<Vec<Request>>,
    /// The service has them but does not answer yet.
    pub is_late: Cell<bool>,
    /// What came of asking for the password.
    pub permission: RefCell<Result<(), Failure>>,
    /// The file that is chosen in the window of the desktop; `None` for "Cancel".
    pub chosen: RefCell<Result<Option<PathBuf>>>,
    /// What it has written down, or why nobody can read it.
    pub logs: RefCell<std::result::Result<String, String>>,
}

impl Service {
    pub fn new(host: FakeHost) -> Self {
        let (order, orders) = channel();
        let broken = Rc::default();
        let reach = NoBus {
            host: host.clone(),
            session: None,
            events: order.clone(),
            broken: Rc::clone(&broken),
            downloads: DOWNLOADS.into(),
        };
        Self {
            host,
            orders,
            order,
            reach: RefCell::new(reach),
            broken,
            asked: RefCell::default(),
            is_late: Cell::default(),
            permission: RefCell::new(Ok(())),
            chosen: RefCell::new(Ok(None)),
            logs: RefCell::new(Ok(LOGS.into())),
        }
    }

    /// Asking for the password will end with this, and with what does the same by hand.
    pub fn refuse_permission(&self, why: &str, by_hand: &str) {
        *self.permission.borrow_mut() = Err(Failure {
            why: why.into(),
            command: by_hand.into(),
        });
    }

    /// Does what was ordered so far, as `worker::work` does.
    pub fn answers(&self) -> Vec<News> {
        let mut all = vec![];
        while !self.is_late.get()
            && let Ok(order) = self.orders.try_recv()
        {
            let order = match order {
                Order::Ask(request) => {
                    self.asked.borrow_mut().push(request.clone());
                    match request {
                        Request::Repair(Repair::Fix(Fix::GivePermission)) => {
                            Order::Permission(self.permission.borrow().clone())
                        }
                        Request::OneFile(way, None) => {
                            Order::Chosen(way, self.chosen.borrow().clone())
                        }
                        Request::Logs => Order::Logs(self.logs.borrow().clone()),
                        other => Order::Ask(other),
                    }
                }
                other => other,
            };
            all.extend(answer(&mut *self.reach.borrow_mut(), order));
        }
        all
    }

    /// Takes the last request away from the service, which never sees it.
    pub fn take_last(&self) -> Request {
        let orders = self.orders.try_iter();
        let asked = orders.filter_map(|o| match o {
            Order::Ask(request) => Some(request),
            _ => None,
        });
        let last = asked.last().expect("something was asked");
        self.asked.borrow_mut().push(last.clone());
        last
    }

    /// What it would answer now.
    pub fn look(&self) -> Truth {
        let news = answer(&mut *self.reach.borrow_mut(), Order::Ask(Request::Look));
        match news.into_iter().next() {
            Some(News::Now(Ok(truth))) => truth,
            other => panic!("{other:?}"),
        }
    }

    /// Another program changes the settings.
    pub fn outside(&self, edit: impl FnOnce(&mut Settings)) {
        change(&self.host, edit);
    }

    pub fn saved(&self) -> Settings {
        let (_, settings) = self.host.connect(Box::new(|_| {})).settings().unwrap();
        settings
    }

    /// What this mouse has in "Desktop".
    pub fn own(&self, mouse: MouseKey) -> MouseProfile {
        self.saved().mouse_profile(&self.model(mouse), &DESKTOP)
    }

    /// What the engine gets for this mouse; `None` while nothing is changed for it.
    pub fn config(&self, mouse: MouseKey) -> Option<Config> {
        self.saved().config_of(&self.model(mouse))
    }

    fn model(&self, mouse: MouseKey) -> String {
        let mice = self.look().state.mice;
        let mouse = mice.iter().find(|m| m.key == mouse).unwrap();
        mouse.mouse.model()
    }
}

/// As another program does it.
pub fn change(host: &FakeHost, edit: impl FnOnce(&mut Settings)) {
    let other = host.connect(Box::new(|_| {}));
    let (revision, mut settings) = other.settings().unwrap();
    edit(&mut settings);
    other.set_settings(revision, settings).unwrap();
}

/// The name of the profile that counts now.
pub fn active_profile(page: &Page) -> String {
    let active = page
        .get_profiles()
        .row_data(page.get_active_profile() as usize);
    active.map_or(String::new(), |p| p.name.into())
}

/// The number that `FakeHost` gives to the first mouse.
pub const FIRST: MouseKey = MouseKey(1);

/// This mouse, with nothing changed, for somebody who has opened the window before.
pub fn with_mouse(mouse: MouseState) -> FakeHost {
    let host = no_mouse();
    host.plug(mouse);
    host
}

pub fn no_mouse() -> FakeHost {
    let host = FakeHost::new();
    host.edit_general(|s| (s.is_new, s.starts_with_system) = (false, Some(true)));
    host
}

/// The same with something changed, so that the service has its buttons.
pub fn in_our_hands(mouse: MouseState) -> FakeHost {
    let model = mouse.mouse.model();
    let host = with_mouse(mouse);
    change(&host, |s| {
        s.change(&model, &DESKTOP).report_rate_hz = Some(500);
    });
    host
}

/// `View` and the service, without a window.
pub struct Talk {
    pub view: View,
    pub service: Service,
}

impl Talk {
    pub fn new(host: FakeHost) -> Self {
        let mut talk = Self {
            view: View::default(),
            service: Service::new(host),
        };
        talk.settle();
        talk
    }

    /// On the page of the first mouse.
    pub fn at_mouse(host: FakeHost) -> Self {
        let mut talk = Self::new(host);
        talk.act(|v| v.open_card(0));
        talk
    }

    /// Something is done, and the service answers.
    pub fn act<T>(&mut self, act: impl FnOnce(&mut View) -> T) -> T {
        let result = act(&mut self.view);
        self.settle();
        result
    }

    /// What a screen reader heard of the last change. Nobody else is told, because they see it.
    #[track_caller]
    pub fn done(&self) -> &str {
        assert_eq!(self.view.said(), "", "only what cannot be seen is told");
        self.view.announced()
    }

    pub fn settle(&mut self) {
        loop {
            for request in self.view.take_requests() {
                self.service.order.send(Order::Ask(request)).unwrap();
            }
            let news = self.service.answers();
            if news.is_empty() {
                break;
            }
            news.into_iter().for_each(|n| self.view.hear(n, 0));
        }
    }
}

/// The window and the service.
pub struct Desk {
    pub app: Rc<App>,
    pub service: Rc<Service>,
    news: Sender<News>,
}

impl std::ops::Deref for Desk {
    type Target = Rc<App>;

    fn deref(&self) -> &Rc<App> {
        &self.app
    }
}

impl Desk {
    pub fn new(host: FakeHost, [width, height]: [u16; 2], scale: f32) -> Self {
        no_screen();
        let service = Rc::new(Service::new(host));
        let (tell, news) = channel();
        let order = service.order.clone();
        let app = App::new(news, move |r| order.send(Order::Ask(r)).unwrap()).unwrap();
        let window = app.window.window();
        window.dispatch_event(WindowEvent::ScaleFactorChanged {
            scale_factor: scale,
        });
        let [width, height] = [width, height].map(f32::from);
        // The backend keeps this size in pixels but hands it on as if the scale were 1.
        window.set_size(PhysicalSize::new(
            (width * scale) as u32,
            (height * scale) as u32,
        ));
        window.dispatch_event(WindowEvent::Resized {
            size: LogicalSize::new(width, height),
        });
        app.window.show().unwrap();
        app.set_keyboard(true);
        let desk = Self {
            app,
            service,
            news: tell,
        };
        desk.settle();
        desk
    }

    /// On the page of the first mouse.
    pub fn at_mouse(host: FakeHost, size: [u16; 2], scale: f32) -> Self {
        let desk = Self::new(host, size, scale);
        desk.page().invoke_open_card(0);
        desk.settle();
        desk
    }

    pub fn page(&self) -> Page<'_> {
        self.app.window.global::<Page>()
    }

    /// Lets the service answer and the window react.
    pub fn settle(&self) {
        loop {
            let news = self.service.answers();
            if news.is_empty() {
                break;
            }
            for n in news {
                self.news.send(n).unwrap();
            }
            self.page().invoke_news();
        }
        mock_elapsed_time(Duration::from_millis(1));
    }

    /// As `Talk::done`.
    #[track_caller]
    pub fn done(&self) -> SharedString {
        assert_eq!(
            self.page().get_said(),
            "",
            "only what cannot be seen is told"
        );
        self.page().get_announced()
    }

    pub fn tell(&self, news: News) {
        self.news.send(news).unwrap();
        self.page().invoke_news();
        self.settle();
    }

    /// As a service that ends does.
    pub fn stop_service(&self) {
        self.service.host.stop();
        self.settle();
    }

    /// The action with this name, for the button whose panel is open.
    pub fn choose(&self, name: &str) {
        let place = self
            .page()
            .get_choices()
            .iter()
            .position(|c| c.name == name);
        let place = place.unwrap_or_else(|| panic!("no {name}"));
        self.page().invoke_choose(place as i32);
        self.settle();
    }

    /// Presses and releases a button of the real mouse.
    pub fn press(&self, button: &str) {
        for down in [true, false] {
            self.service.host.button(FIRST, &button.into(), down);
            self.settle();
        }
    }
}
