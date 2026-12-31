//! The pointer speed on the desktops that have one for all mice, against made-up ones.
use crate::kwin::{Said, ear, hears};
use crate::shell::{Service, until, when};
use ratonera_daemon::desktop::speed;
use ratonera_daemon::orders::speed::{Ask, Speed, SpeedKeeper};
use ratonera_daemon::simulated::Simulated;
use ratonera_fakes::PrivateBus;
use ratonera_fakes::desktop::{KWin, Kind, Program};
use ratonera_fakes::gnome::Gnome;
use ratonera_ipc::{MouseState, Session, State};
use ratonera_model::ipc::MouseKey;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

type Heard = Said<(SpeedKeeper, Speed)>;

fn follow(bus: &PrivateBus, path: String) -> (Program, UnboundedSender<Ask>, Heard) {
    let us = Program::start(bus);
    let (tell, said) = ear();
    let (ask, asked) = unbounded_channel();
    let tell = move |keeper, speed| tell((keeper, speed));
    us.spawn(speed::run(us.bus.clone(), path, asked, tell));
    (us, ask, said)
}

/// The numbers that the desktop has for -0.4 and 0.5.
fn one(gnome: &Gnome, keeper: SpeedKeeper, bus: &PrivateBus, [slow, fast]: [&str; 2]) {
    let (_us, ask, said) = follow(bus, gnome.path());
    let is = |speed| (keeper, Speed::Is(None, Some(speed)));
    let delivered = gnome.speed();
    let can = (keeper, Speed::CanChange(true));
    until("that it can", || said.lock().unwrap().contains(&can));
    hears(&said, &is(0.0));
    assert_eq!(gnome.speed_calls().len(), 1);

    // In the settings of the desktop.
    gnome.write_speed(slow);
    gnome.tells_speed();
    hears(&said, &is(-0.4));
    // In ours.
    ask.send(Ask::Speed(None, 0.5)).unwrap();
    hears(&said, &is(0.5));
    assert_eq!(gnome.speed(), fast);
    // Back to something that the person had chosen, and then to what they never touched.
    ask.send(Ask::Back(None, -0.4)).unwrap();
    hears(&said, &is(-0.4));
    assert_eq!(gnome.speed(), slow);
    ask.send(Ask::Back(None, 0.0)).unwrap();
    hears(&said, &is(0.0));
    assert_eq!(gnome.speed(), delivered);
    let is_reset = |call: &String| call.starts_with("reset ");
    assert!(gnome.speed_calls().iter().any(is_reset));
}

#[test]
fn one_speed_for_all_mice() {
    let bus = PrivateBus::start();
    one(
        &Gnome::start(&bus),
        SpeedKeeper::Gnome,
        &bus,
        ["-0.4", "0.5"],
    );
    let bus = PrivateBus::start();
    one(
        &Gnome::cinnamon(&bus),
        SpeedKeeper::Cinnamon,
        &bus,
        ["-0.4", "0.5"],
    );
    let bus = PrivateBus::start();
    one(&Gnome::mate(&bus), SpeedKeeper::Mate, &bus, ["3.7", "7.75"]);
}

/// By the mice that come and go, or a change of something else.
#[test]
fn what_is_not_asked() {
    let bus = PrivateBus::start();
    let gnome = Gnome::start(&bus);
    let (_us, ask, said) = follow(&bus, gnome.path());
    let is = (SpeedKeeper::Gnome, Speed::Is(None, Some(0.0)));
    hears(&said, &is);
    let mouse = (MouseKey(1), "event1".into());
    ask.send(Ask::Mice(vec![mouse])).unwrap();
    ask.send(Ask::SameAs("event1".into(), Some("event9".into())))
        .unwrap();
    gnome.tells("/org/gnome/desktop/interface/font");
    ask.send(Ask::Look).unwrap();
    hears(&said, &is);
    assert_eq!(gnome.speed_calls(), ["get speed", "get speed"]);
}

/// It starts after us, ends, and is another one in the end: Budgie has the name of GNOME's shell too.
#[test]
fn a_desktop_that_comes_and_goes() {
    let elsewhere = PrivateBus::start();
    let gnome = Gnome::start(&elsewhere);
    let bus = PrivateBus::start();
    let (_us, ask, said) = follow(&bus, gnome.path());
    let can = |can| (SpeedKeeper::Gnome, Speed::CanChange(can));
    hears(&said, &(SpeedKeeper::Kde, Speed::CanChange(false)));
    assert!(gnome.speed_calls().is_empty());
    let shell = Program::start(&bus).has_the_name("org.gnome.Shell");
    hears(&said, &can(true));
    drop(shell);
    until("that it has gone", || {
        said.lock().unwrap().contains(&can(false))
    });
    hears(&said, &(SpeedKeeper::Gnome, Speed::Is(None, None)));
    let _shell = Program::start(&bus).has_the_name("org.gnome.Shell");
    hears(&said, &can(true));
    let budgie = Program::start(&bus).has_the_name("org.budgie_desktop.BudgieWM");
    hears(&said, &can(false));
    ask.send(Ask::Speed(None, 0.5)).unwrap();
    // It says nothing about what it leaves out, and has to hear this before Budgie goes.
    std::thread::sleep(std::time::Duration::from_millis(200));
    drop(budgie);
    hears(&said, &can(true));
    assert_eq!(gnome.speed(), "0.0", "nobody has set it for Budgie");
}

/// An administrator may have locked it: the program says that all went well.
#[test]
fn a_change_that_is_not_taken() {
    let bus = PrivateBus::start();
    let gnome = Gnome::start(&bus);
    let (_us, ask, said) = follow(&bus, gnome.path());
    let is = |speed| (SpeedKeeper::Gnome, Speed::Is(None, Some(speed)));
    hears(&said, &is(0.0));
    gnome.takes_changes(false);
    ask.send(Ask::Speed(None, 0.5)).unwrap();
    hears(&said, &is(0.0));
    assert_eq!(gnome.speed(), "0.0");
}

/// The person has chosen what the schema says, and an administrator something else.
#[test]
fn a_default_of_an_administrator() {
    let bus = PrivateBus::start();
    let gnome = Gnome::start(&bus);
    gnome.has_default_speed("0.2");
    gnome.write_speed("0.5");
    let (_us, ask, said) = follow(&bus, gnome.path());
    let is = |speed| (SpeedKeeper::Gnome, Speed::Is(None, Some(speed)));
    hears(&said, &is(0.5));
    ask.send(Ask::Back(None, 0.0)).unwrap();
    hears(&said, &is(0.0));
    assert_eq!(gnome.speed(), "0.0");
}

/// It is not written then: from then on it would count as the person's own.
#[test]
fn a_reset_without_an_answer() {
    let bus = PrivateBus::start();
    let gnome = Gnome::start(&bus);
    gnome.write_speed("0.5");
    let (_us, ask, said) = follow(&bus, gnome.path());
    let is = |speed| (SpeedKeeper::Gnome, Speed::Is(None, Some(speed)));
    hears(&said, &is(0.5));
    gnome.is_slow(true);
    ask.send(Ask::Back(None, 0.0)).unwrap();
    hears(&said, &is(0.5));
    gnome.is_slow(false);
    gnome.arrives();
    hears(&said, &is(0.0));
    let calls = gnome.speed_calls();
    let is_write = |call: &&String| call.starts_with("set") || call.starts_with("reset");
    let writes: Vec<_> = calls.iter().filter(is_write).collect();
    assert_eq!(writes, ["reset speed"]);
}

/// Older drivers of X take numbers that the page of MATE does not have, and nobody could put them back.
#[test]
fn a_speed_that_nobody_can_put_back() {
    let bus = PrivateBus::start();
    let mate = Gnome::mate(&bus);
    mate.write_speed("0.5");
    let (_us, ask, said) = follow(&bus, mate.path());
    until("a look", || !mate.speed_calls().is_empty());
    ask.send(Ask::Speed(None, 1.0)).unwrap();
    mate.write_speed("1.0");
    mate.tells_speed();
    hears(&said, &(SpeedKeeper::Mate, Speed::Is(None, Some(-1.0))));
    assert_eq!(mate.speed(), "1.0");
}

fn speed_of(state: &State, i: usize) -> Option<i8> {
    state.mice.get(i).and_then(|m: &MouseState| m.speed.desktop)
}

/// The whole service on GNOME, with a mouse that has no DPI to change beside the one that has.
#[test]
fn what_was_there_before_comes_back() {
    let gnome = Arc::new(Mutex::new(None));
    let made = gnome.clone();
    let (mut service, _sim) = Service::with(vec![], |bus, _| {
        let gnome = Gnome::start(bus);
        gnome.write_speed("-0.25");
        let path = gnome.path();
        *made.lock().unwrap() = Some(gnome);
        path
    });
    let gnome = gnome.lock().unwrap().take().unwrap();
    service.plugs.plug("2", &Simulated::any_brand());
    let client = service.client();
    let state = when(&client, "its speed", |s| speed_of(s, 1).is_some());
    // It counts for the other one too, but nobody would look for it beside a DPI.
    assert_eq!((speed_of(&state, 0), speed_of(&state, 1)), (None, Some(-3)));
    assert!(state.mice[1].speed.is_for_all);
    let key = state.mice[1].key;
    assert!(client.set_desktop_speed(state.mice[0].key, 3).is_err());
    client.set_desktop_speed(key, 5).unwrap();
    until("the change", || gnome.speed() == "0.5");
    // KWin is not there, so nothing of this is under the name of KDE.
    let notes = service.dir.0.join("state");
    assert!(notes.join("speeds-gnome/all-mice").exists() && !notes.join("speeds").exists());

    // The service ends, and the next one still knows it.
    service.quit();
    service.run();
    let client = service.client();
    let state = when(&client, "the note", |s| speed_of(s, 1) == Some(5));
    assert_eq!(state.mice[1].speed.desktop_before, Some(-3));
    assert_eq!(state.mice[0].speed.desktop_before, None);
    // The other one has nothing to do with it.
    client.give_back(state.mice[0].key).unwrap();
    assert_eq!(client.state().unwrap().mice[1].speed.desktop, Some(5));
    client.give_back(state.mice[1].key).unwrap();
    when(&client, "all as it was", |s| {
        s.mice[1].speed.desktop_before.is_none() && speed_of(s, 1) == Some(-3)
    });
    assert_eq!(gnome.speed(), "-0.25");
    assert!(!notes.join("speeds-gnome/all-mice").exists());

    // What the person never touched is untouched again.
    gnome.write_speed("0.0");
    gnome.tells_speed();
    when(&client, "the default", |s| speed_of(s, 1) == Some(0));
    client.set_desktop_speed(key, 5).unwrap();
    until("the change", || gnome.speed() == "0.5");
    client.give_back_all().unwrap();
    until("the default again", || {
        gnome.speed() == "0.0" && gnome.speed_calls().contains(&"reset speed".into())
    });

    // It counts for the other mouse too, so it does not go away with this one.
    client.set_desktop_speed(key, 5).unwrap();
    until("the change", || gnome.speed() == "0.5");
    service.plugs.unplug("2");
    when(&client, "one mouse", |s| s.mice.len() == 1);
    client.give_back_all().unwrap();
    until("the default again", || gnome.speed() == "0.0");
    service.quit();
}

/// The desktop is slow, or says nothing at all.
#[test]
fn whoever_quits_right_after_a_reset() {
    let gnome = Arc::new(Mutex::new(None));
    let made = gnome.clone();
    let (mut service, _sim) = Service::with(vec![], |bus, _| {
        let gnome = Gnome::start(bus);
        gnome.write_speed("-0.25");
        let path = gnome.path();
        *made.lock().unwrap() = Some(gnome);
        path
    });
    let gnome = gnome.lock().unwrap().take().unwrap();
    service.plugs.plug("2", &Simulated::any_brand());
    let note = service.dir.0.join("state/speeds-gnome/all-mice");
    let changed = |service: &Service| {
        let client = service.client();
        let state = when(&client, "its speed", |s| speed_of(s, 1).is_some());
        client.set_desktop_speed(state.mice[1].key, 5).unwrap();
        // It looks once by itself and once more when dconf says so, and rests then.
        let calls = ["set speed 0.5", "get speed", "get speed"].map(String::from);
        until("the change", || gnome.speed_calls().ends_with(&calls));
        client
    };
    let client = changed(&service);
    gnome.while_it_waits(|| {
        client.give_back_all().unwrap();
        service.is_told_to_quit();
    });
    service.ends();
    assert_eq!(gnome.speed(), "-0.25");
    assert!(!note.exists());

    service.run();
    let client = changed(&service);
    gnome.while_it_waits(|| {
        client.give_back_all().unwrap();
        service.quit();
    });
    assert!(note.exists(), "for the next one");
}

/// Two are there for a while, as when KWin runs in a window of GNOME. The other one is asked once more.
#[test]
fn the_desktop_that_is_left() {
    let mut fakes = None;
    let (service, _sim) = {
        let made = &mut fakes;
        Service::with(vec![], move |bus, _| {
            let mut kwin = KWin::start(bus, Kind::Works);
            let pointer = ratonera_fakes::desktop::Pointer::default();
            kwin.plug("event2", "Some mouse", pointer);
            let gnome = Gnome::start(bus);
            gnome.write_speed("0.5");
            let path = gnome.path();
            *made = Some((kwin, gnome));
            path
        })
    };
    let (kwin, gnome) = fakes.unwrap();
    service.plugs.plug("2", &Simulated::any_brand());
    let client = service.client();
    when(&client, "KDE", |s| speed_of(s, 1) == Some(0));
    // It looks when it is there, and when somebody begins to follow the file of KWin. Both have ended, so
    // only another look can find what the person sets now.
    until("GNOME", || gnome.speed_calls().len() == 2);
    gnome.write_speed("0.7");
    drop(kwin);
    let state = when(&client, "GNOME", |s| speed_of(s, 1) == Some(7));
    assert!(state.mice[1].speed.is_for_all);
}

/// Somebody uses KDE too, on the same computer. Each desktop has a speed of its own.
#[test]
fn each_desktop_has_its_own_note() {
    let mut kwin = None;
    let (mut service, _sim) = Service::start(|bus, _| {
        let mut fake = KWin::start(bus, Kind::Works);
        fake.plug(
            "event1",
            "Some mouse",
            ratonera_fakes::desktop::Pointer::default(),
        );
        kwin = Some(fake);
    });
    let client = service.client();
    let state = when(&client, "KDE", |s| speed_of(s, 0) == Some(0));
    assert!(!state.mice[0].speed.is_for_all);
    client.set_desktop_speed(state.mice[0].key, 4).unwrap();
    let on_kde = kwin.unwrap();
    until("the change", || on_kde.pointer("event1").speed == 0.4);
    service.quit();
    drop(on_kde);

    let gnome = Gnome::start(&service.bus);
    service.path = gnome.path();
    service.plugs.plug("2", &Simulated::any_brand());
    service.run();
    let client = service.client();
    let state = when(&client, "GNOME", |s| speed_of(s, 1) == Some(0));
    assert!(state.mice.iter().all(|m| m.speed.desktop_before.is_none()));
    // All mice go back, also what KDE is owed for them. It gets it when it is there.
    client.give_back_all().unwrap();
    service.quit();
    let note = |place: &str| std::fs::read_to_string(service.dir.0.join("state").join(place));
    let of_kde = note("speeds/g502-x-plus").unwrap();
    assert!(of_kde.starts_with("0\n") && of_kde.len() > 2, "{of_kde:?}");
    assert!(note("speeds-gnome/all-mice").is_err());
}
