//! What there is only with a bus: other programs, other versions, and a service that comes and goes.
use crate::private_bus::PrivateBus;
use crate::{Direct, OverTheBus};
use ratonera_ipc::contract::{Watcher, World};
use ratonera_ipc::fake::{FakeHost, kde_touchpad};
use ratonera_ipc::*;
use ratonera_model::ipc::{MouseKey, TouchpadKey};
use ratonera_model::{
    Action, AllSettings, DESKTOP, Description, Macro, MacroMode, MacroStep, ProfileId, Settings,
};
use std::fs;
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};
use zbus::fdo::{DBusProxy, RequestNameFlags, RequestNameReply};

const NAME: &str = "io.github.ratonera";
const PATH: &str = "/io/github/ratonera";
const INTERFACE: &str = "io.github.ratonera.Daemon1";

/// The first change for this mouse.
fn begin(window: &Watcher, mouse: MouseKey) {
    let state = window.state().unwrap();
    let mouse = state.mice.iter().find(|m| m.key == mouse).unwrap();
    let mut settings = window.settings().unwrap().1;
    let part = settings.change(&mouse.mouse.model(), &DESKTOP);
    part.buttons.insert("linux:275".into(), Action::Disabled);
    window.set_settings(state.revision, settings).unwrap();
}

/// For what `Client` would never do.
fn as_a_stranger<T>(bus: &PrivateBus, act: impl AsyncFnOnce(zbus::Connection) -> T) -> T {
    block_on(async {
        let builder = zbus::connection::Builder::address(bus.socket()).unwrap();
        act(builder.build().await.unwrap()).await
    })
}

fn block_on<T>(act: impl Future<Output = T>) -> T {
    let mut builder = tokio::runtime::Builder::new_current_thread();
    builder.enable_all().build().unwrap().block_on(act)
}

fn client(bus: &PrivateBus) -> Watcher {
    Watcher::new(|listener| Box::new(Client::connect(bus.address(), listener).unwrap()))
}

/// `error` is the name of the D-Bus error, without what all of ours begin with.
fn assert_error(result: zbus::Result<zbus::Message>, error: &str) {
    match result {
        Err(zbus::Error::MethodError(name, Some(text), _)) => {
            assert_eq!(name.as_str(), format!("{NAME}.Error.{error}"));
            assert!(!text.is_empty());
        }
        other => panic!("{error} expected: {other:?}"),
    }
}

fn eventually(what: &str, is_so: impl Fn() -> bool) {
    let start = Instant::now();
    while !is_so() {
        assert!(start.elapsed() < Duration::from_secs(4), "never: {what}");
        std::thread::yield_now();
    }
}

#[test]
fn what_cannot_be_read_is_refused_and_does_no_harm() {
    let world = OverTheBus::of(Direct::with(kde_touchpad()));
    let window = client(&world.bus);
    let before = window.state().unwrap();
    let (mouse, touchpad) = (&before.mice[0], before.touchpads[0].key);
    let deep = "[".repeat(100_000);
    let huge = format!("\"{}\"", "x".repeat(MAX_TEXT));
    let misspelled = r#"{"version":2,"auto_switch":true,"profiles":[],"mouse":{}}"#;
    as_a_stranger(&world.bus, async |bus| {
        let call = async |method: &str, text: &str| {
            let body = (before.revision.0, text);
            let to = Some(NAME);
            match method {
                "SetSettings" => {
                    bus.call_method(to, PATH, Some(INTERFACE), method, &body)
                        .await
                }
                "SetTouchpad" => {
                    let body = (touchpad.0, text);
                    bus.call_method(to, PATH, Some(INTERFACE), method, &body)
                        .await
                }
                _ => {
                    bus.call_method(to, PATH, Some(INTERFACE), method, &text)
                        .await
                }
            }
        };
        for method in ["SetSettings", "Preview", "Fix", "SetTouchpad"] {
            for text in ["", "null", "{", &deep, &huge, misspelled] {
                assert_error(call(method, text).await, "Refused");
            }
        }
        // Not in the contract, and not left out in silence either.
        for off in ["is_on", "enabled", "off_with_mouse"] {
            for value in [true, false] {
                let text = format!("{{\"speed\":3,\"{off}\":{value}}}");
                assert_error(call("SetTouchpad", &text).await, "Refused");
            }
        }
        // Out of the range of the number that we use.
        let body = (mouse.key.0, i16::MIN);
        let speed = bus.call_method(Some(NAME), PATH, Some(INTERFACE), "SetDesktopSpeed", &body);
        assert_error(speed.await, "Refused");
    });
    assert_eq!(window.state().unwrap(), before);
}

/// One that is too large does not even leave the window.
#[test]
fn the_largest_settings_that_fit_get_through() {
    let world = OverTheBus::new();
    let window = client(&world.bus);
    let based_on = window.state().unwrap().revision;
    let recording = |i| Macro {
        id: format!("recording-{i}"),
        name: format!("Recording {i}"),
        mode: MacroMode::Once,
        steps: vec![MacroStep::KeyDown { key: 30 }; 500],
    };
    let with_macros = |count| Settings {
        macros: (0..count).map(recording).collect(),
        ..Settings::default()
    };
    let many = with_macros(50);
    let set = |settings| window.set_settings(based_on, settings);
    assert!(matches!(set(with_macros(100)), Err(Error::Refused(_))));
    set(many.clone()).unwrap();
    assert_eq!(window.settings().unwrap().1, many);
}

#[test]
fn strangers_hear_nothing_and_cannot_make_up_events() {
    let world = OverTheBus::new();
    let window = client(&world.bus);
    let mouse = window.state().unwrap().mice[0].clone();
    begin(&window, mouse.key);
    window.watch(mouse.key).unwrap();
    world.button(mouse.key, &"back".into(), true);
    assert!(matches!(window.event(), Event::Pressed(_)));
    world.button(mouse.key, &"back".into(), false);
    assert!(matches!(window.event(), Event::Pressed(_)));
    window.listen(mouse.key).unwrap();
    as_a_stranger(&world.bus, async |bus| {
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface(INTERFACE)
            .unwrap()
            .build();
        let heard = zbus::MessageStream::for_match_rule(rule, &bus, None).await;
        let mut heard = Box::pin(heard.unwrap());
        world.button(mouse.key, &"back".into(), true);
        assert!(matches!(window.event(), Event::Heard(_)));

        let names = DBusProxy::new(&bus).await.unwrap().list_names().await;
        for name in names.unwrap().iter().filter(|n| n.starts_with(':')) {
            let to = Some(name.as_str());
            let made_up = ("left", true);
            bus.emit_signal(to, PATH, INTERFACE, "Heard", &made_up)
                .await
                .unwrap();
        }
        // Its own signal comes back to the stranger, and nothing else did before.
        let first = std::future::poll_fn(|cx| futures_core::Stream::poll_next(heard.as_mut(), cx));
        let first = first.await.unwrap().unwrap();
        assert_eq!(
            first.header().sender(),
            bus.unique_name().map(|n| n.inner())
        );
    });
    window.heard_nothing();
}

#[test]
fn a_flood_of_changes_is_told_once_until_somebody_asks() {
    let world = OverTheBus::new();
    let told = Arc::new(AtomicUsize::new(0));
    let count = told.clone();
    let listener = Box::new(move |event| {
        assert_eq!(event, Event::Changed);
        count.fetch_add(1, Ordering::SeqCst);
    });
    let window = Client::connect(world.bus.address(), listener).unwrap();
    let mouse = window.state().unwrap().mice[0].key;
    let flood = || {
        for percent in (0..=100).cycle().take(1000) {
            world.direct.0.edit(mouse, |m| {
                m.battery.as_mut().unwrap().percent = Some(percent)
            });
        }
    };
    for times in 1..=3 {
        flood();
        eventually("told", || told.load(Ordering::SeqCst) == times);
        window.state().unwrap();
    }
    assert_eq!(told.load(Ordering::SeqCst), 3);
}

#[test]
fn there_is_room_for_so_many_clients() {
    let world = OverTheBus::new();
    let mut all: Vec<_> = (0..MAX_CLIENTS).map(|_| client(&world.bus)).collect();
    for one in &all {
        one.state().unwrap();
    }
    let late = client(&world.bus);
    assert!(matches!(late.state(), Err(Error::Refused(_))));
    all.pop();
    eventually("room again", || late.state().is_ok());
}

#[test]
fn nobody_takes_the_name_from_a_running_service() {
    let world = OverTheBus::new();
    let second = serve(Arc::new(FakeHost::new()), world.bus.address());
    assert!(matches!(second, Err(Error::Failed(_))));
    as_a_stranger(&world.bus, async |bus| {
        let flags = RequestNameFlags::ReplaceExisting | RequestNameFlags::DoNotQueue;
        let taken = bus.request_name_with_flags(NAME, flags).await;
        assert!(!matches!(taken, Ok(RequestNameReply::PrimaryOwner)));
    });
    assert_eq!(client(&world.bus).state().unwrap().mice.len(), 2);
}

#[test]
fn a_client_sees_the_service_go_and_come_back() {
    let bus = PrivateBus::start();
    let host = Direct::new().0;
    let window = client(&bus);
    assert_eq!(window.state(), Err(Error::NotRunning));
    for _ in 0..2 {
        let server = serve(Arc::new(host.clone()), bus.address()).unwrap();
        eventually("there", || window.state().is_ok());
        // What it had begun is over with the service, and it is known to the next one.
        let mouse = window.state().unwrap().mice[0].key;
        begin(&window, mouse);
        window.listen(mouse).unwrap();
        drop(server);
        assert_eq!(window.event(), Event::Stopped);
        assert_eq!(window.state(), Err(Error::NotRunning));
        assert_eq!(window.listen(mouse), Err(Error::NotRunning));
    }
    let _server = serve(Arc::new(host), bus.address()).unwrap();
    // Without asking first: that it is back is news too.
    window.until("two mice", |s| s.mice.len() == 2);
    window.heard_nothing();
}

#[test]
fn only_the_button_starts_the_service() {
    let bus = PrivateBus::start();
    let window = Client::connect(bus.address(), Box::new(drop)).unwrap();
    assert_eq!(window.state(), Err(Error::NotRunning));
    assert!(bus.services().is_empty());
    window.start_service().unwrap();
    assert_eq!(window.state().unwrap().mice.len(), 2);
    let [first] = bus.services()[..] else {
        panic!("one service");
    };
    // It sleeps in one thread that is ours; the helpers of zbus are gone or never came.
    eventually("no helper threads", || {
        let tasks = fs::read_dir(format!("/proc/{first}/task")).unwrap();
        let name = |t: std::io::Result<fs::DirEntry>| fs::read_to_string(t?.path().join("comm"));
        let names: Vec<_> = tasks.filter_map(|t| name(t).ok()).collect();
        names.len() == 2 && names.contains(&"bus\n".to_owned())
    });

    window.restart_service().unwrap();
    assert_eq!(window.state().unwrap().mice.len(), 2);
    let [second] = bus.services()[..] else {
        panic!("one service again");
    };
    assert_ne!(first, second);
}

/// It is gone when "Stop" is done, and nothing that a window asks afterwards brings it back.
#[test]
fn a_service_that_was_stopped_stays_away() {
    let bus = PrivateBus::start();
    let window = Client::connect(bus.address(), Box::new(drop)).unwrap();
    // Nobody is there to end.
    window.stop_service().unwrap();
    assert!(bus.services().is_empty());
    window.start_service().unwrap();
    // Or somebody in a terminal is faster.
    window.quit(Duration::ZERO).unwrap();
    window.stop_service().unwrap();
    window.stop_service().unwrap();
    assert_eq!(window.state(), Err(Error::NotRunning));
    assert_eq!(window.settings(), Err(Error::NotRunning));
    assert_eq!(window.resume(), Err(Error::NotRunning));
    let another = Client::connect(bus.address(), Box::new(drop)).unwrap();
    assert_eq!(another.state(), Err(Error::NotRunning));
    drop(another);
    eventually("the end", || bus.services().is_empty());
    window.start_service().unwrap();
    assert_eq!(window.state().unwrap().mice.len(), 2);
}

/// Counts how often it was asked to look for new files. From the second time on there are some.
struct Systemd(Arc<AtomicUsize>, Arc<PrivateBus>);

#[zbus::interface(name = "org.freedesktop.systemd1.Manager")]
impl Systemd {
    fn reload(&self) {
        if self.0.fetch_add(1, Ordering::Relaxed) == 1 {
            self.1.installed();
        }
    }
}

/// The person has installed the program and starts it, without a new session in between. The bus of
/// this test finds new files by itself, unlike dbus-broker, so they come at the last moment.
#[test]
fn the_first_start_after_the_installation() {
    let bus = Arc::new(PrivateBus::before_the_installation());
    let window = Client::connect(bus.address(), Box::new(drop)).unwrap();
    // Also without any systemd.
    let why = window.start_service().unwrap_err().to_string();
    assert!(why.contains("not provided by any .service"), "{why}");
    let asked = Arc::new(AtomicUsize::new(0));
    let (done, is_done) = tokio::sync::oneshot::channel::<()>();
    let (ready, is_ready) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            as_a_stranger(&bus, async |systemd| {
                let place = "/org/freedesktop/systemd1";
                let object = Systemd(asked.clone(), bus.clone());
                systemd.object_server().at(place, object).await.unwrap();
                let name = "org.freedesktop.systemd1";
                systemd.request_name(name).await.unwrap();
                ready.send(()).unwrap();
                let _ = is_done.await;
            });
        });
        is_ready.recv().unwrap();
        // Dropped also when something fails here, or nobody would end the other thread.
        let _done = done;
        assert!(window.start_service().is_err());
        assert_eq!(asked.load(Ordering::Relaxed), 1, "once, and not for ever");
        window.start_service().unwrap();
        assert_eq!(window.state().unwrap().mice.len(), 2);
        // Known now, so nobody is asked.
        window.start_service().unwrap();
        assert_eq!(asked.load(Ordering::Relaxed), 2);
    });
}

struct Other(&'static str);

#[zbus::interface(name = "io.github.ratonera.Daemon1")]
impl Other {
    async fn state(&self) -> (String, String) {
        if self.0.is_empty() {
            std::future::pending::<()>().await;
        }
        (self.0.into(), "{\"mice\":\"in another way\"}".into())
    }
}

#[test]
fn another_version_and_a_service_that_hangs() {
    let bus = PrivateBus::start();
    let patience = Duration::from_millis(50);
    let window = Client::with_patience(bus.address(), Box::new(drop), patience).unwrap();
    let ask = |version: &'static str| {
        let (ready, is_ready) = std::sync::mpsc::channel();
        let (done, is_done) = tokio::sync::oneshot::channel::<()>();
        std::thread::scope(|scope| {
            let bus = &bus;
            scope.spawn(move || {
                as_a_stranger(bus, async |service| {
                    service
                        .object_server()
                        .at(PATH, Other(version))
                        .await
                        .unwrap();
                    service.request_name(NAME).await.unwrap();
                    ready.send(()).unwrap();
                    let _ = is_done.await;
                });
            });
            is_ready.recv().unwrap();
            let answer = window.state();
            drop(done);
            eventually("gone", || window.state() == Err(Error::NotRunning));
            answer.unwrap_err()
        })
    };
    assert_eq!(ask("0.0.1"), Error::OtherVersion("0.0.1".into()));
    // Ours, and still not to be understood.
    assert!(matches!(ask(env!("CARGO_PKG_VERSION")), Error::Failed(_)));
    // Does not answer.
    assert!(matches!(ask(""), Error::Failed(_)));
}

/// At the end of the person's session: hand the mice back, and end.
#[test]
fn a_bus_that_is_gone_stops_the_service() {
    let mut bus = PrivateBus::start();
    let host = FakeHost::with_two_mice();
    let _server = serve(Arc::new(host.clone()), bus.address()).unwrap();
    assert!(!host.is_stopped());
    bus.end();
    eventually("stopped", || host.is_stopped());
}

struct Broken;

impl Host for Broken {
    fn connect(&self, _: Listener) -> Box<dyn Session> {
        Box::new(Broken)
    }
    fn stop(&self) {}
}

/// Every call that is not here panics as well.
impl Session for Broken {
    fn state(&self) -> Result<State> {
        Ok(State::default())
    }
    fn settings(&self) -> Result<(Revision, Settings)> {
        panic!("a mistake, for this test")
    }
    fn set_settings(&self, _: Revision, _: Settings) -> Result<Revision> {
        unimplemented!()
    }
    fn all_settings(&self) -> Result<AllSettings> {
        unimplemented!()
    }
    fn bring_in(&self, _: AllSettings) -> Result<String> {
        unimplemented!()
    }
    fn use_saved_dpi(&self, _: MouseKey) -> Result<()> {
        unimplemented!()
    }
    fn set_desktop_speed(&self, _: MouseKey, _: i8) -> Result<()> {
        unimplemented!()
    }
    fn preview(&self, _: Settings) -> Result<()> {
        unimplemented!()
    }
    fn end_preview(&self) -> Result<()> {
        unimplemented!()
    }
    fn watch(&self, _: MouseKey) -> Result<()> {
        unimplemented!()
    }
    fn end_watching(&self) -> Result<()> {
        unimplemented!()
    }
    fn listen(&self, _: MouseKey) -> Result<()> {
        unimplemented!()
    }
    fn end_listening(&self, _: MouseKey) -> Result<()> {
        unimplemented!()
    }
    fn find_buttons(&self, _: MouseKey) -> Result<()> {
        unimplemented!()
    }
    fn add_mouse(&self, _: MouseKey, _: Description) -> Result<()> {
        unimplemented!()
    }
    fn forget_mouse(&self, _: MouseKey) -> Result<()> {
        unimplemented!()
    }
    fn share_mouse(&self, _: MouseKey) -> Result<SharedMouse> {
        unimplemented!()
    }
    fn choose_profile(&self, _: Option<&ProfileId>) -> Result<()> {
        unimplemented!()
    }
    fn pause(&self) -> Result<()> {
        unimplemented!()
    }
    fn resume(&self) -> Result<()> {
        unimplemented!()
    }
    fn stop_macros(&self) -> Result<()> {
        unimplemented!()
    }
    fn programs(&self) -> Result<Vec<Program>> {
        unimplemented!()
    }
    fn start_with_system(&self, _: bool) -> Result<()> {
        unimplemented!()
    }
    fn fix(&self, _: Fix) -> Result<()> {
        unimplemented!()
    }
    fn give_back(&self, _: MouseKey) -> Result<Revision> {
        unimplemented!()
    }
    fn give_back_all(&self) -> Result<Revision> {
        unimplemented!()
    }
    fn set_touchpad(&self, _: TouchpadKey, _: TouchpadSettings) -> Result<()> {
        unimplemented!()
    }
    fn look_at_desktop(&self) -> Result<()> {
        unimplemented!()
    }
}

#[test]
fn a_mistake_in_the_service_costs_one_answer() {
    let bus = PrivateBus::start();
    let _server = serve(Arc::new(Broken), bus.address()).unwrap();
    let window = client(&bus);
    for _ in 0..2 {
        assert!(matches!(window.settings(), Err(Error::Failed(_))));
        window.state().unwrap();
    }
}

#[test]
fn nothing_is_left_of_a_server_that_ended() {
    let bus = PrivateBus::start();
    let host = Arc::new(FakeHost::with_two_mice());
    let left = Arc::downgrade(&host);
    let server = serve(host, bus.address()).unwrap();
    let client = Client::connect(bus.address(), Box::new(|_| {})).unwrap();
    client.state().unwrap();
    drop(server);
    assert!(left.upgrade().is_none());
}

/// Two quick clicks on the icon start the program twice.
#[test]
fn there_is_only_one_window() {
    let mut bus = PrivateBus::start();
    let open = |token| {
        let (tell, told) = std::sync::mpsc::channel();
        let called = move |call| match call {
            Call::Show(token) => drop(tell.send(token)),
            Call::Quit => panic!("nobody quits here"),
        };
        let window = only_window(bus.address(), token, Box::new(called)).unwrap();
        (window, told)
    };
    let (first, shown) = open(Some("the first"));
    assert!(first.is_some());
    for token in [Some("a token"), None] {
        assert!(open(token).0.is_none());
        assert_eq!(shown.try_recv().unwrap().as_deref(), token);
    }
    assert!(shown.try_recv().is_err());
    drop(first);
    let both = std::thread::scope(|scope| {
        let starts = [scope.spawn(|| open(None)), scope.spawn(|| open(None))];
        starts.map(|start| start.join().unwrap())
    });
    assert_eq!(
        both.iter().filter(|(window, _)| window.is_some()).count(),
        1
    );
    // A program that has the name and does not know what a window is.
    drop(both);
    let (end, ended) = tokio::sync::oneshot::channel::<()>();
    let (tell, has_it) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            as_a_stranger(&bus, async |stranger| {
                let name = "io.github.ratonera.Window";
                stranger.request_name(name).await.unwrap();
                tell.send(()).unwrap();
                let _ = ended.await;
                stranger.release_name(name).await.unwrap();
                tell.send(()).unwrap();
            });
        });
        has_it.recv().unwrap();
        let (second, shown) = open(None);
        assert!(second.is_some());
        // When the other one has ended, this is the only window.
        end.send(()).unwrap();
        has_it.recv().unwrap();
        assert!(open(Some("a token")).0.is_none());
        assert_eq!(shown.try_recv().unwrap().as_deref(), Some("a token"));
    });
    bus.end();
    assert!(only_window(bus.address(), None, Box::new(|_| {})).is_err());
}

/// The person ends Ratonera and starts it again at once. The old window still saves something, and
/// would show nothing any more.
#[test]
fn a_window_that_quits_leaves_its_place_to_the_next_one() {
    let bus = PrivateBus::start();
    let host = FakeHost::with_two_mice();
    let _server = serve(Arc::new(host), bus.address()).unwrap();
    let open = || {
        let (tell, told) = std::sync::mpsc::channel();
        let called = move |call| drop(tell.send(call));
        let window = only_window(bus.address(), Some("again"), Box::new(called));
        (window.unwrap(), told)
    };
    let quits_here = |first: &OnlyWindow, _: &Receiver<Call>| first.ends();
    let quits_elsewhere = |_: &OnlyWindow, told: &Receiver<Call>| {
        let client = Client::connect(bus.address(), Box::new(drop)).unwrap();
        client.quit_all().unwrap();
        assert_eq!(told.recv_timeout(4 * CLOSING), Ok(Call::Quit));
    };
    type Way<'a> = &'a dyn Fn(&OnlyWindow, &Receiver<Call>);
    let ways: [Way; 2] = [&quits_here, &quits_elsewhere];
    for quits in ways {
        let (first, told) = open();
        let first = first.expect("no other");
        quits(&first, &told);
        std::thread::scope(|scope| {
            let next = scope.spawn(|| {
                let (window, told) = open();
                // Kept until here, so that it is really the only one.
                (window.is_some(), told.try_iter().collect::<Vec<_>>())
            });
            std::thread::sleep(Duration::from_millis(100));
            assert!(!next.is_finished(), "it waits for the end of the first");
            drop(first);
            assert_eq!(next.join().unwrap(), (true, vec![]));
        });
        assert_eq!(told.try_iter().count(), 0, "nobody has shown the old one");
    }
}

/// Quits as the window does, with a window that needs so long to close; `None`: it hangs. Returns how
/// long the service was still there.
fn quit_with_a_window(closes_after: Option<Duration>) -> Duration {
    let bus = PrivateBus::start();
    let host = FakeHost::with_two_mice();
    let _server = serve(Arc::new(host.clone()), bus.address()).unwrap();
    let (tell, told) = std::sync::mpsc::channel();
    let called = move |call| tell.send(call).unwrap();
    let window = only_window(bus.address(), None, Box::new(called)).unwrap();
    let client = Client::connect(bus.address(), Box::new(drop)).unwrap();
    client.state().unwrap();
    let start = Instant::now();
    client.quit_all().unwrap();
    assert_eq!(told.recv_timeout(4 * CLOSING), Ok(Call::Quit));
    if let Some(time) = closes_after {
        std::thread::sleep(time);
        // What was changed at the last moment still arrives.
        assert!(!host.is_stopped() && client.state().is_ok());
        drop(window);
    }
    eventually("stopped", || host.is_stopped());
    start.elapsed()
}

#[test]
fn quitting_waits_for_the_window_but_not_for_long() {
    let quick = quit_with_a_window(Some(Duration::from_millis(100)));
    assert!(quick < CLOSING, "{quick:?}");
    let hangs = quit_with_a_window(None);
    assert!(hangs >= CLOSING, "{hangs:?}");
}

/// Nobody has a window open, and none is opened for it.
#[test]
fn quitting_without_a_window() {
    let bus = PrivateBus::start();
    let host = FakeHost::with_two_mice();
    let _server = serve(Arc::new(host.clone()), bus.address()).unwrap();
    let client = Client::connect(bus.address(), Box::new(drop)).unwrap();
    client.state().unwrap();
    // Twice in a row is once.
    client.quit_all().unwrap();
    client.quit_all().unwrap();
    eventually("stopped", || host.is_stopped());
    assert_eq!(client.state(), Err(Error::NotRunning));
}

/// A window that is still open for a moment asks it things, and the bus could start it for that.
#[test]
fn what_the_bus_has_started_stays_away_after_quitting() {
    let bus = PrivateBus::start();
    let client = Client::connect(bus.address(), Box::new(drop)).unwrap();
    client.start_service().unwrap();
    assert_eq!(bus.services().len(), 1);
    client.quit_all().unwrap();
    eventually("gone", || bus.services().is_empty());
    assert_eq!(client.state(), Err(Error::NotRunning));
    client.quit_all().unwrap();
    assert!(bus.services().is_empty());
    // Opening the window again starts it.
    client.start_service().unwrap();
    assert!(client.state().is_ok());
}

/// The person quits and opens the window again at once, while the mice are still handed back.
#[test]
fn the_next_start_waits_for_the_end() {
    let bus = PrivateBus::start();
    let host = FakeHost::with_two_mice();
    let server = serve(Arc::new(host.clone()), bus.address()).unwrap();
    let client = Client::connect(bus.address(), Box::new(drop)).unwrap();
    client.state().unwrap();
    host.stop();
    std::thread::scope(|scope| {
        let started = scope.spawn(|| client.start_service());
        std::thread::sleep(Duration::from_millis(50));
        assert!(!started.is_finished() && bus.services().is_empty());
        drop(server);
        started.join().unwrap().unwrap();
    });
    assert!(client.state().is_ok());
    assert_eq!(bus.services().len(), 1);
}

/// The most that a client can set is still less than a file can have.
#[test]
fn the_largest_settings_fit_into_a_file() {
    let world = OverTheBus::of(Direct::with(kde_touchpad()));
    let window = client(&world.bus);
    let (revision, mut settings) = window.settings().unwrap();
    let size = |settings: &Settings| serde_json::to_string(settings).unwrap().len();
    loop {
        settings.macros.push(Macro {
            id: format!("m{}", settings.macros.len()),
            name: "Long".into(),
            mode: MacroMode::Once,
            steps: vec![MacroStep::Delay { ms: 1 }; 500],
        });
        // Beside the settings there is room for the names of what is in the file.
        if size(&settings) > MAX_TEXT - 100 {
            settings.macros.pop();
            break;
        }
    }
    window.set_settings(revision, settings).unwrap();
    let text = window.settings_text().unwrap();
    let all = window.read_settings(&text).unwrap();
    assert_eq!(all, window.all_settings().unwrap());
    window.bring_in(all).unwrap();
    let far_too_large = "#".repeat(AllSettings::MAX_BYTES + 1);
    let refused = window.read_settings(&(text + &far_too_large));
    assert!(matches!(refused, Err(Error::Refused(why)) if why.contains("too large")));
}
