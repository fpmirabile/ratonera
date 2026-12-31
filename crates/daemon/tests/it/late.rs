//! Programs of the desktop that answer later than we wait, as when a slow computer starts. They hang
//! until the test lets them go on.
use crate::common::Dir;
use crate::shell::until;
use ratonera_daemon::core::Core;
use ratonera_daemon::desktop::kwin::Pointers;
use ratonera_daemon::desktop::session::{self, Session};
use ratonera_daemon::desktop::tray::Tray;
use ratonera_daemon::host::Shared;
use ratonera_daemon::orders::speed::{Ask, Speed};
use ratonera_daemon::store::Store;
use ratonera_fakes::PrivateBus;
use ratonera_fakes::desktop::{KWin, Kind, Logind, Panel, Pointer, Program};
use ratonera_model::SharedProfile;
use ratonera_model::clock::FakeClock;
use ratonera_model::ipc::MouseKey;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc::unbounded_channel;

/// Instead of the seconds of the service.
const PATIENCE: Duration = Duration::from_millis(50);

#[test]
fn a_locked_screen_is_seen_although_logind_was_slow() {
    let bus = PrivateBus::start();
    let logind = Logind::start(&bus);
    logind.session(true, true);
    logind.hangs(true);
    let us = Program::patient(&bus, PATIENCE);
    let said = Arc::new(Mutex::new((false, false)));
    let to = said.clone();
    us.spawn(session::follow(us.bus.clone(), move |session| {
        let mut said = to.lock().unwrap();
        match session {
            Session::Locked(on) => said.0 = on,
            Session::Waits(_) => said.1 = true,
            _ => {}
        }
    }));
    until("a second question for each", || {
        logind.asked().iter().all(|asked| *asked >= 2)
    });
    logind.hangs(false);
    until("both", || *said.lock().unwrap() == (true, true));
    // From here on it says so itself.
    let asked = logind.asked();
    std::thread::sleep(4 * PATIENCE);
    assert_eq!(logind.asked(), asked);
    // It wakes up as slowly: only the next moment before sleep is asked for again.
    said.lock().unwrap().1 = false;
    logind.hangs(true);
    logind.sleeps(false);
    until("a second question", || logind.asked()[1] >= asked[1] + 2);
    logind.hangs(false);
    until("a moment before sleep", || said.lock().unwrap().1);
    assert_eq!(logind.asked()[0], asked[0]);
}

/// The profile in the menu, which the core changes while the panel hangs.
#[test]
fn a_panel_that_takes_the_icon_and_does_not_say_so() {
    let bus = PrivateBus::start();
    let panel = Panel::start(&bus);
    panel.hangs.store(true, Ordering::Relaxed);
    let dir = Dir::new();
    let (us, host) = tray(&bus, &dir, PATIENCE);
    until("the icon", || panel.icons() == 1);
    std::thread::sleep(2 * PATIENCE);
    panel.hangs.store(false, Ordering::Relaxed);
    host.with(|core| core.choose_profile(Some(&"game".into())))
        .unwrap();
    until("the change", || {
        panel.menu().find("Profile: Game").is_some()
    });
    assert_eq!(panel.icons(), 1);
    drop(us);
}

/// With a second profile, "Game".
fn tray(bus: &PrivateBus, dir: &Dir, patience: impl Into<Option<Duration>>) -> (Program, Shared) {
    let store = Store::new(&dir.0.join("config"), &dir.0.join("state"));
    let mut core = Core::new(Arc::new(FakeClock::default()), store);
    let (revision, mut settings) = core.settings();
    settings.profiles.push(SharedProfile {
        id: "game".into(),
        name: "Game".into(),
        apps: vec![],
    });
    core.set_settings(revision, settings).unwrap();
    let host = Shared::new(core, || {}, Vec::new, |_| Ok(Ok(false)), |_| Ok(()));
    let us = Program::patient(bus, patience);
    let tray = Tray {
        bus: us.bus.clone(),
        host: Arc::new(host.clone()),
        open: Arc::new(|_| {}),
    };
    us.spawn(tray.run());
    (us, host)
}

/// Both wait for the tray, the change first.
#[test]
fn a_click_that_comes_together_with_a_change() {
    let bus = PrivateBus::start();
    let panel = Panel::start(&bus);
    panel.hangs.store(true, Ordering::Relaxed);
    let dir = Dir::new();
    let (_us, host) = tray(&bus, &dir, None);
    until("the icon", || panel.icons() == 1);
    host.with(|core| core.no_desktop_speed(Some("a change".into())));
    let game = panel.menu().find("Game").unwrap().id;
    panel.click(game);
    panel.hangs.store(false, Ordering::Relaxed);
    until("the other profile", || {
        host.with(|core| core.state().profile.id == "game".into())
    });
}

#[test]
fn the_virtual_mouse_gets_its_settings_from_a_slow_kwin() {
    let bus = PrivateBus::start();
    let mut kwin = KWin::start(&bus, Kind::Works);
    let mine = Pointer {
        speed: -0.4,
        flat: true,
        left_handed: true,
    };
    kwin.plug("event5", "Some mouse", mine.clone());
    let ours = "Ratonera virtual mouse (Some mouse)";
    kwin.plug("event20", ours, Pointer::default());
    kwin.seat.lock().unwrap().hangs = true;
    let us = Program::patient(&bus, PATIENCE);
    let (ask, asked) = unbounded_channel();
    let said = Arc::new(Mutex::new(vec![]));
    let to = said.clone();
    let tell = move |speed| to.lock().unwrap().push(speed);
    us.spawn(Pointers::run(us.bus.clone(), asked, tell));
    let can_change = [Speed::CanChange(true)];
    until("KWin", || *said.lock().unwrap() == can_change);
    ask.send(Ask::Mice(vec![(MouseKey(1), "event5".into())]))
        .unwrap();
    ask.send(Ask::SameAs("event5".into(), Some("event20".into())))
        .unwrap();
    let looks = || kwin.seat.lock().unwrap().looks;
    until("three questions", || looks() >= 3);
    // Not that there is no speed: nobody knows.
    assert_eq!(*said.lock().unwrap(), can_change);
    kwin.seat.lock().unwrap().hangs = false;
    until("the same settings", || kwin.pointer("event20") == mine);
}
