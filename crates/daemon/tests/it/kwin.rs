//! Our side of KDE's window manager, against a made-up one.
use crate::common::*;
use crate::shell::until;
use ratonera_daemon::desktop::kwin::{KWin, Pointers};
use ratonera_daemon::desktop::{Focus, FocusSource, Window};
use ratonera_daemon::orders::speed::{Ask, Speed};
use ratonera_fakes::PrivateBus;
use ratonera_fakes::desktop::{KWin as Fake, Kind, Pointer, Program};
use ratonera_model::ipc::MouseKey;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc::unbounded_channel;

pub type Said<T> = Arc<Mutex<Vec<T>>>;

/// Where a task tells, and what it has told.
pub fn ear<T: Send + 'static>() -> (impl Fn(T) + Send + Sync + 'static, Said<T>) {
    let said = Said::default();
    let to = said.clone();
    (move |what| to.lock().unwrap().push(what), said)
}

pub fn hears<T: PartialEq + std::fmt::Debug>(said: &Said<T>, what: &T) {
    until(&format!("{what:?}"), || said.lock().unwrap().contains(what));
    said.lock().unwrap().clear();
}

struct Follows {
    us: Program,
    said: Said<Focus>,
    _dir: Dir,
}

fn follow(bus: &PrivateBus, patience: Duration) -> Follows {
    let (us, dir) = (Program::start(bus), Dir::new());
    let (tell, said) = ear();
    let source = KWin {
        bus: us.bus.clone(),
        folder: dir.0.clone(),
        first_word: 50 * MS,
        patience,
    };
    us.spawn(source.run(tell));
    let _dir = dir;
    Follows { us, said, _dir }
}

pub fn window(class: &str, desktop_file: &str, pid: Option<u32>) -> Focus {
    Focus::Front(Some(Window {
        class: class.into(),
        desktop_file: desktop_file.into(),
        pid,
    }))
}

#[test]
fn what_the_script_says() {
    let bus = PrivateBus::start();
    let follows = follow(&bus, S);
    hears(&follows.said, &Focus::NotHere);
    // KWin starts later than we do.
    let kwin = Fake::start(&bus, Kind::Works);
    hears(&follows.said, &Focus::Works);
    kwin.front("Factorio", "factorio.desktop", "77");
    hears(
        &follows.said,
        &window("Factorio", "factorio.desktop", Some(77)),
    );
    kwin.front("Mail", "", "");
    hears(&follows.said, &window("Mail", "", None));
    kwin.front("", "", "");
    hears(&follows.said, &Focus::Front(None));

    // Another program that pretends to be the script.
    let liar = Program::start(&bus);
    let to = follows.us.bus.unique_name().unwrap().to_string();
    let of = "io.github.ratonera.Focus1";
    liar.call(
        &to,
        "/io/github/ratonera/Focus",
        of,
        "Focused",
        &("Lie", "", ""),
    );
    kwin.front("Truth", "", "");
    until("the truth", || {
        follows
            .said
            .lock()
            .unwrap()
            .contains(&window("Truth", "", None))
    });
    assert!(
        !follows
            .said
            .lock()
            .unwrap()
            .contains(&window("Lie", "", None))
    );
}

/// We were killed, and KWin still has the script of that time.
#[test]
fn a_script_that_is_left_over() {
    let bus = PrivateBus::start();
    let kwin = Fake::start(&bus, Kind::Works);
    let first = follow(&bus, S);
    hears(&first.said, &Focus::Works);
    drop(first);
    assert!(kwin.has_the_script());
    let second = follow(&bus, S);
    hears(&second.said, &Focus::Works);
    kwin.front("Mail", "", "");
    hears(&second.said, &window("Mail", "", None));
}

#[test]
fn a_script_that_says_nothing() {
    let bus = PrivateBus::start();
    let _kwin = Fake::start(&bus, Kind::Mute);
    hears(&follow(&bus, 300 * MS).said, &Focus::Silent);
}

/// It is replaced while we still wait for the first word of the script.
#[test]
fn another_one_takes_over() {
    let bus = PrivateBus::start();
    let silent = Fake::start(&bus, Kind::Mute);
    let follows = follow(&bus, 4 * S);
    until("the script", || silent.has_the_script());
    let kwin = silent.restarts(&bus);
    kwin.front("Mail", "", "");
    hears(&follows.said, &Focus::Works);
    assert!(!follows.said.lock().unwrap().contains(&Focus::Silent));
    assert!(kwin.has_the_script());
}

const REAL: &str = "event5";
const VIRTUAL: &str = "event20";
/// What the virtual mouse calls itself.
const OURS: &str = "Ratonera virtual mouse (Some mouse)";

#[test]
fn the_virtual_mouse_feels_like_the_real_one() {
    let bus = PrivateBus::start();
    let mut kwin = Fake::start(&bus, Kind::Works);
    let mine = Pointer {
        speed: -0.4,
        flat: true,
        left_handed: true,
    };
    kwin.plug(REAL, "Some mouse", mine.clone());
    let us = Program::start(&bus);
    let (tell, said) = ear();
    let (ask, asked) = unbounded_channel();
    us.spawn(Pointers::run(us.bus.clone(), asked, tell));
    let key = MouseKey(1);
    ask.send(Ask::Mice(vec![(key, REAL.into())])).unwrap();
    hears(&said, &Speed::Is(Some(key), Some(-0.4)));

    // KWin notices the virtual mouse after we have made it.
    ask.send(Ask::SameAs(REAL.into(), Some(VIRTUAL.into())))
        .unwrap();
    hears(&said, &Speed::Is(Some(key), Some(-0.4)));
    kwin.plug(VIRTUAL, OURS, Pointer::default());
    until("the same settings", || kwin.pointer(VIRTUAL) == mine);

    // And now a change by the person, for both.
    ask.send(Ask::Speed(Some(key), 0.7)).unwrap();
    hears(&said, &Speed::Is(Some(key), Some(0.7)));
    assert_eq!(
        (kwin.pointer(REAL).speed, kwin.pointer(VIRTUAL).speed),
        (0.7, 0.7)
    );

    // Ours goes, and nothing is changed under its number any more.
    ask.send(Ask::SameAs(REAL.into(), None)).unwrap();
    ask.send(Ask::Speed(Some(key), 0.2)).unwrap();
    hears(&said, &Speed::Is(Some(key), Some(0.2)));
    assert_eq!(kwin.pointer(VIRTUAL).speed, 0.7);
    ask.send(Ask::SameAs(REAL.into(), Some(VIRTUAL.into())))
        .unwrap();

    // KWin starts again and has forgotten the virtual one.
    kwin.seat
        .lock()
        .unwrap()
        .devices
        .insert(VIRTUAL.into(), Pointer::default());
    let kwin = kwin.restarts(&bus);
    until("the same again", || {
        kwin.pointer(VIRTUAL) == kwin.pointer(REAL)
    });

    // It is unplugged: nothing is known of it any more, and whoever quits waits for this answer.
    ask.send(Ask::Mice(vec![])).unwrap();
    ask.send(Ask::Speed(Some(key), 0.1)).unwrap();
    let answer = [Speed::Done(Some(key)), Speed::Is(Some(key), None)];
    until("the answer", || said.lock().unwrap().ends_with(&answer));
    drop(kwin);
    hears(&said, &Speed::CanChange(false));
}

/// The settings of KDE list both, and the person changes one of them. Then somebody looks.
#[test]
fn a_change_in_kde_counts_for_both() {
    let bus = PrivateBus::start();
    let mut kwin = Fake::start(&bus, Kind::Works);
    kwin.plug(REAL, "Some mouse", Pointer::default());
    kwin.plug(VIRTUAL, OURS, Pointer::default());
    let us = Program::start(&bus);
    let (tell, said) = ear();
    let (ask, asked) = unbounded_channel();
    us.spawn(Pointers::run(us.bus.clone(), asked, tell));
    let key = MouseKey(1);
    ask.send(Ask::Mice(vec![(key, REAL.into())])).unwrap();
    hears(&said, &Speed::Is(Some(key), Some(0.0)));
    ask.send(Ask::SameAs(REAL.into(), Some(VIRTUAL.into())))
        .unwrap();
    hears(&said, &Speed::Is(Some(key), Some(0.0)));
    for (changed, other, speed) in [
        (REAL, VIRTUAL, 0.3),
        (VIRTUAL, REAL, -0.6),
        (REAL, VIRTUAL, 0.0),
    ] {
        kwin.change_pointer(changed, |p| p.speed = speed);
        ask.send(Ask::Look).unwrap();
        hears(&said, &Speed::Is(Some(key), Some(speed)));
        assert_eq!(kwin.pointer(other).speed, speed);
        assert_eq!(kwin.pointer(changed).speed, speed);
    }
    // KWin has them again, and this is what it remembers for ours: nobody has chosen that now.
    kwin.unplug(VIRTUAL);
    let old = Pointer {
        speed: 0.9,
        ..Pointer::default()
    };
    kwin.plug(VIRTUAL, OURS, old);
    until("the same again", || kwin.pointer(VIRTUAL).speed == 0.0);
    assert_eq!(kwin.pointer(REAL).speed, 0.0);
}

/// Linux gives the number of our virtual mouse to the next device after ours has gone. Its settings
/// are its own, and KWin would remember ours for it for ever.
#[test]
fn another_device_gets_the_number_of_the_virtual_mouse() {
    let bus = PrivateBus::start();
    let mut kwin = Fake::start(&bus, Kind::Works);
    let mine = Pointer {
        speed: -0.4,
        flat: true,
        left_handed: true,
    };
    let its_own = Pointer {
        speed: 0.9,
        ..Pointer::default()
    };
    kwin.plug(REAL, "Some mouse", mine.clone());
    kwin.plug(VIRTUAL, OURS, Pointer::default());
    let us = Program::start(&bus);
    let (tell, said) = ear();
    let (ask, asked) = unbounded_channel();
    us.spawn(Pointers::run(us.bus.clone(), asked, tell));
    let (first, second) = (MouseKey(1), MouseKey(2));
    ask.send(Ask::Mice(vec![(first, REAL.into())])).unwrap();
    ask.send(Ask::SameAs(REAL.into(), Some(VIRTUAL.into())))
        .unwrap();
    until("the same settings", || kwin.pointer(VIRTUAL) == mine);

    kwin.unplug(VIRTUAL);
    said.lock().unwrap().clear();
    kwin.plug(VIRTUAL, "Another mouse", its_own.clone());
    // Before anybody has looked for mice, and afterwards.
    ask.send(Ask::Speed(Some(first), 0.3)).unwrap();
    hears(&said, &Speed::Is(Some(first), Some(0.3)));
    assert_eq!(kwin.pointer(VIRTUAL), its_own);
    let mice = vec![(first, REAL.into()), (second, VIRTUAL.into())];
    ask.send(Ask::Mice(mice)).unwrap();
    hears(&said, &Speed::Is(Some(second), Some(0.9)));
    ask.send(Ask::Speed(Some(first), 0.5)).unwrap();
    hears(&said, &Speed::Is(Some(first), Some(0.5)));
    assert_eq!(kwin.pointer(VIRTUAL), its_own);
}

#[test]
fn a_desktop_without_pointer_settings() {
    let bus = PrivateBus::start();
    let us = Program::start(&bus);
    let (tell, said) = ear();
    let (ask, asked) = unbounded_channel();
    us.spawn(Pointers::run(us.bus.clone(), asked, tell));
    ask.send(Ask::Mice(vec![(MouseKey(1), REAL.into())]))
        .unwrap();
    hears(&said, &Speed::CanChange(false));
}
