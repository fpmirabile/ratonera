//! A mouse that did not answer for minutes, and then does again. Nobody asks it for ever, but
//! whoever moves it or changes its settings gets it back, without switching it off and on.
use crate::common::*;
use proptest::prelude::*;
use ratonera_daemon::simulated::Simulated;
use ratonera_daemon::{Command, Notice};
use ratonera_model::clock::Clock;
use ratonera_model::*;
use ratonera_sim::hidpp::{Action as Sim, Fault};
use std::time::Duration;

fn ours() -> Config {
    config(vec![profile("a", &[(BTN_SIDE, key(A))])])
}

/// It hears nothing of what it is asked.
fn falls_silent(sim: &Simulated) {
    for (feature, functions) in [
        (0x0000, 0..2),
        (0x0001, 1..2),
        (0x0003, 0..1),
        (0x8100, 0..6),
        (0x8110, 0..5),
        (0x2201, 0..4),
        (0x8060, 0..3),
        (0x1004, 0..2),
    ] {
        for function in functions {
            logitech(sim).fault(feature, function, 0, u32::MAX, Fault::RequestLost);
        }
    }
}

type Person = (&'static str, fn(&mut Desk));

const PEOPLE: [Person; 3] = [
    ("the same settings again", |desk| {
        desk.send(Command::Config(Some(ours())))
    }),
    ("moved", |desk| desk.sim.moves(1, 0)),
    ("clicked", |desk| desk.click(BTN_LEFT)),
];

fn is_ours(desk: &mut Desk, what: &str) {
    desk.click_first();
    desk.click(BTN_SIDE);
    let a_click = [on_keyboard(A, true), on_keyboard(A, false)];
    assert_eq!(desk.received(), a_click, "{what}");
}

fn ends_well(mut desk: Desk, dir: &Dir, found: &(bool, bool, Vec<u8>, u16, u16), what: &str) {
    desk.stop();
    assert_eq!((&inside(&desk.sim), dir.owed()), (found, 0), "{what}");
    assert_eq!(logitech(&desk.sim).violations(), Vec::<String>::new());
}

#[test]
fn one_that_is_ours() {
    for (who, does) in PEOPLE {
        for (switched_off, silent) in [(false, 60), (false, 300), (true, 60), (true, 300)] {
            let what = format!("{who}, silent for {silent} s, switched off: {switched_off}");
            let dir = Dir::new();
            let sim = g502(telling(true), &dir);
            let found = inside(&sim);
            let mut desk = Desk::start(sim, Some(ours()));
            falls_silent(&desk.sim);
            if switched_off {
                logitech(&desk.sim).act(Sim::SwitchOff);
                logitech(&desk.sim).act(Sim::SwitchOn);
            } else {
                desk.select("a");
                // Something has to be asked for anybody to notice.
                logitech(&desk.sim).act(Sim::LinkUp);
            }
            desk.wait(silent * S);
            assert!(desk.take_notices().contains(&Notice::Offline), "{what}");
            logitech(&desk.sim).clear_faults();
            does(&mut desk);
            desk.wait(5 * S);
            assert_eq!(desk.take_notices(), [Notice::Online], "{what}");
            is_ours(&mut desk, &what);
            ends_well(desk, &dir, &found, &what);
        }
    }
}

/// So many answers to one question get lost that the driver stops. Every other answer comes, so the
/// mouse is not called away.
#[test]
fn one_that_stops_in_the_middle() {
    let again: Person = ("switched off and on", |desk| {
        logitech(&desk.sim).act(Sim::SwitchOff);
        desk.wait(S);
        logitech(&desk.sim).act(Sim::SwitchOn);
    });
    for (feature, function) in [(0x8110, 3), (0x8100, 2)] {
        for (who, does) in PEOPLE.into_iter().chain([again]) {
            let what = format!("{who}, {feature:#06x} {function}");
            let dir = Dir::new();
            let sim = g502(telling(true), &dir);
            let found = inside(&sim);
            let mut desk = Desk::start(sim, Some(ours()));
            desk.take_notices();
            logitech(&desk.sim).fault(feature, function, 0, 9, Fault::RequestLost);
            logitech(&desk.sim).act(Sim::LinkUp);
            desk.wait(60 * S);
            logitech(&desk.sim).clear_faults();
            let said = desk.take_notices();
            assert!(
                matches!(&said[..], [Notice::Stopped(_)]),
                "{what}: {said:?}"
            );
            // Nobody asks it for ever.
            let asked = logitech(&desk.sim).requests();
            desk.wait(3600 * S);
            assert_eq!(logitech(&desk.sim).requests(), asked, "{what}");
            assert_eq!((inside(&desk.sim), dir.owed()), (found.clone(), 0));
            does(&mut desk);
            desk.wait(10 * S);
            let said = desk.take_notices();
            assert_eq!(said.last(), Some(&Notice::InUse(Path::Native)), "{what}");
            is_ours(&mut desk, &what);
            ends_well(desk, &dir, &found, &what);
        }
    }
}

/// It was away before, so it is announced once it has its own buttons again, and that is enough.
#[test]
fn one_that_stops_when_it_comes_back() {
    for (feature, function) in [(0x8100, 1), (0x8100, 2), (0x8110, 3)] {
        let what = format!("{feature:#06x} {function}");
        let dir = Dir::new();
        let sim = g502(telling(true), &dir);
        let found = inside(&sim);
        let mut desk = Desk::start(sim, Some(ours()));
        desk.take_notices();
        logitech(&desk.sim).fault(feature, function, 0, 9, Fault::RequestLost);
        logitech(&desk.sim).act(Sim::SwitchOff);
        logitech(&desk.sim).act(Sim::SwitchOn);
        desk.wait(60 * S);
        let said = desk.take_notices();
        let is_stopped = matches!(said[..], [Notice::Offline, Notice::Stopped(_), ..]);
        assert!(is_stopped, "{what}: {said:?}");
        assert_eq!(said.last(), Some(&Notice::InUse(Path::Native)), "{what}");
        is_ours(&mut desk, &what);
        ends_well(desk, &dir, &found, &what);
    }
}

/// Otherwise the two would go on for as long as somebody uses the mouse.
#[test]
fn one_that_was_left_to_another_program() {
    let dir = Dir::new();
    let sim = g502(telling(true), &dir);
    let found = inside(&sim);
    let mut desk = Desk::start(sim, Some(ours()));
    for _ in 0..2 {
        logitech(&desk.sim).act(Sim::foreign_mode(1));
        desk.wait(5 * S);
    }
    let said = desk.take_notices();
    assert!(matches!(said.last(), Some(Notice::Stopped(_))), "{said:?}");
    for (who, does) in &PEOPLE[1..] {
        desk.wait(61 * S);
        does(&mut desk);
        desk.wait(10 * S);
        assert_eq!(desk.take_notices(), [], "{who}");
        assert_eq!((inside(&desk.sim), dir.owed()), (found.clone(), 0), "{who}");
    }
}

/// The silence begins in the middle of the hand-back, or only one kind of message gets lost.
#[test]
fn one_that_is_handed_back() {
    for (feature, function) in [
        (0x8110, 2),
        (0x8110, 3),
        (0x8110, 4),
        (0x8100, 1),
        (0x8100, 2),
    ] {
        for (who, does) in &PEOPLE[1..] {
            let what = format!("{who}, {feature:#06x} {function}");
            let dir = Dir::new();
            let sim = g502(telling(true), &dir);
            let found = inside(&sim);
            let mut desk = Desk::start(sim, Some(ours()));
            logitech(&desk.sim).fault(feature, function, 0, u32::MAX, Fault::RequestLost);
            desk.send(Command::Config(None));
            desk.wait(300 * S);
            assert_eq!(dir.owed(), 1, "{what}");
            let said = desk.take_notices();
            let told = said.iter().filter(|n| matches!(n, Notice::Problem(_)));
            assert_eq!(told.count(), 1, "{what}: {said:?}");
            // Left alone, however long it takes.
            let asked = logitech(&desk.sim).requests();
            desk.wait(3600 * S);
            assert_eq!(logitech(&desk.sim).requests(), asked, "{what}");

            logitech(&desk.sim).clear_faults();
            does(&mut desk);
            desk.wait(5 * S);
            assert_eq!(
                (inside(&desk.sim), dir.owed()),
                (found.clone(), 0),
                "{what}"
            );
            // So that nobody goes on reading that a button may not respond.
            assert_eq!(desk.take_notices(), [Notice::Online], "{what}");
            desk.received();
            desk.click(BTN_SIDE);
            assert_eq!(desk.received(), click_of(BTN_SIDE), "{what}");
            ends_well(desk, &dir, &found, &what);
        }
    }
}

/// Every answer comes, but so late that taking over never gets to its end.
#[test]
fn one_that_could_not_be_taken_over() {
    for (who, does) in PEOPLE {
        for lag in [1328, 1553, 2119, 2615] {
            let what = format!("{who}, {lag} ms late");
            let dir = Dir::new();
            let sim = g502(telling(true), &dir);
            let found = inside(&sim);
            let mut desk = Desk::start(sim, None);
            logitech(&desk.sim).lag(lag * MS);
            desk.send(Command::Config(Some(ours())));
            desk.wait(600 * S);
            logitech(&desk.sim).lag(Duration::ZERO);
            desk.wait(60 * S);
            desk.take_notices();
            does(&mut desk);
            desk.wait(10 * S);
            let said = desk.take_notices();
            assert!(
                said.contains(&Notice::InUse(Path::Native)),
                "{what}: {said:?}"
            );
            is_ours(&mut desk, &what);
            ends_well(desk, &dir, &found, &what);
        }
    }
}

/// It did not answer when we started, so nobody has seen yet what it is.
#[test]
fn one_that_was_silent_from_the_start() {
    for (who, does) in PEOPLE {
        let dir = Dir::new();
        let sim = g502(telling(true), &dir);
        let found = inside(&sim);
        falls_silent(&sim);
        let mut desk = Desk::start(sim, Some(ours()));
        desk.wait(600 * S);
        assert_eq!(desk.take_notices(), [Notice::Offline], "{who}");
        logitech(&desk.sim).clear_faults();
        does(&mut desk);
        desk.wait(10 * S);
        let said = [Notice::Online, Notice::InUse(Path::Native)];
        assert_eq!(desk.take_notices(), said, "{who}");
        is_ours(&mut desk, who);
        ends_well(desk, &dir, &found, who);
    }
}

/// The same in one long wait, as the service waits for a mouse that sleeps: nothing ends it but the
/// mouse. After a crash too, with silent buttons.
#[test]
fn silent_from_the_start_and_then_moved() {
    for crashed in [false, true] {
        let desk = |lost: u32, moved: bool| {
            let dir = Dir::new();
            let sim = g502(telling(true), &dir);
            let found = inside(&sim);
            if crashed {
                drop(Desk::start(sim.clone(), Some(ours())));
            }
            logitech(&sim).fault(0x0000, 1, 0, lost, Fault::RequestLost);
            let before = logitech(&sim).requests();
            let mut desk = Desk::start(sim, Some(ours()));
            desk.wait(5 * S);
            if moved {
                let at = desk.sim.clock.now() + 3000 * S;
                logitech(&desk.sim).script(at, Sim::Move { x: 1, y: 0 });
            }
            desk.wait(3600 * S);
            let asked = logitech(&desk.sim).requests() - before;
            (desk, dir, found, asked)
        };
        // It lies there. So many questions get lost until nobody asks any more.
        let (mut silent, dir, _, asked) = desk(u32::MAX, false);
        assert!(asked < 40, "{asked}");
        assert_eq!(silent.take_notices(), [Notice::Offline]);
        assert_eq!(dir.owed(), usize::from(crashed));

        let (mut desk, dir, found, _) = desk(asked as u32, true);
        let said = [Notice::Offline, Notice::Online, Notice::InUse(Path::Native)];
        assert_eq!(desk.take_notices(), said, "crashed: {crashed}");
        is_ours(&mut desk, "moved");
        ends_well(desk, &dir, &found, "moved");
    }
}

/// Moved all the time while nothing gets better, it is asked now and then, and says nothing new.
#[test]
fn moved_all_the_time() {
    let silent: fn(&Desk) = |desk| {
        falls_silent(&desk.sim);
        logitech(&desk.sim).act(Sim::LinkUp);
    };
    let owed: fn(&Desk) = |desk| {
        logitech(&desk.sim).fault(0x8110, 4, 0, u32::MAX, Fault::RequestLost);
    };
    let slow: fn(&Desk) = |desk| logitech(&desk.sim).lag(1328 * MS);
    for (what, before, config, trouble) in [
        ("silent", Some(ours()), Some(ours()), silent),
        ("owed", Some(ours()), None, owed),
        ("slow", None, Some(ours()), slow),
    ] {
        let dir = Dir::new();
        let mut desk = Desk::start(g502(telling(true), &dir), before);
        trouble(&desk);
        desk.send(Command::Config(config));
        desk.wait(600 * S);
        desk.take_notices();
        let asked = logitech(&desk.sim).requests();
        for _ in 0..1200 {
            desk.sim.moves(1, 0);
            desk.wait(500 * MS);
        }
        let asked = logitech(&desk.sim).requests() - asked;
        assert!((10..3000).contains(&asked), "{what}: {asked}");
        let mut said = desk.take_notices();
        said.retain(|n| !matches!(n, Notice::Offline | Notice::Online));
        assert_eq!(said, [], "{what}");
    }
}

/// It answers, but does not say who it is. It was called out of reach while the driver thought that
/// it was there, and then nobody said that it was back. Found by `whoever_moves_it_gets_it_back`.
#[test]
fn one_that_does_not_say_who_it_is() {
    use Luck::*;
    let nobody = Lost(0, u32::MAX);
    let link_up = Does(Sim::LinkUp);
    for (ops, ours_at_last) in [
        (
            vec![nobody.clone(), link_up.clone(), Settings(false), Lag(978)],
            true,
        ),
        (vec![Settings(true), nobody.clone(), link_up.clone()], false),
        (vec![Settings(true), link_up, nobody], false),
    ] {
        moved_after(ops, ours_at_last).unwrap();
    }
}

#[derive(Debug, Clone)]
enum Luck {
    /// Whether the mouse should be ours.
    Settings(bool),
    Silent,
    /// So many of these get lost.
    Lost(usize, u32),
    Lag(u32),
    Better,
    Does(Sim),
    Moved,
    Clicked,
    Wait(u32),
}

const ASKED: [(u16, u8); 8] = [
    (0x0000, 0),
    (0x0000, 1),
    (0x8100, 1),
    (0x8100, 2),
    (0x8110, 3),
    (0x8110, 4),
    (0x2201, 2),
    (0x2201, 3),
];

fn luck() -> impl Strategy<Value = Luck> {
    let hand = [
        Sim::LinkUp,
        Sim::Sleep,
        Sim::Wake,
        Sim::SwitchOff,
        Sim::SwitchOn,
    ];
    let seconds = prop_oneof![0u32..3, 0u32..20, 0u32..400];
    prop_oneof![
        3 => any::<bool>().prop_map(Luck::Settings),
        2 => Just(Luck::Silent),
        2 => (0..ASKED.len(), prop_oneof![1u32..9, Just(u32::MAX)]).prop_map(|(at, n)| Luck::Lost(at, n)),
        1 => (0u32..2700).prop_map(Luck::Lag),
        1 => Just(Luck::Better),
        3 => proptest::sample::select(hand.to_vec()).prop_map(Luck::Does),
        1 => Just(Luck::Moved),
        1 => Just(Luck::Clicked),
        4 => seconds.prop_map(Luck::Wait),
    ]
}

fn cases() -> u32 {
    std::env::var("PROPTEST_CASES").map_or(100, |n| n.parse().unwrap())
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: cases(),
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    /// Whatever went wrong before: once the radio is good, somebody moves the mouse, and it is as it
    /// should be. Handed back it is as it was, or what is not was named.
    #[test]
    fn whoever_moves_it_gets_it_back(ops in proptest::collection::vec(luck(), 1..30), ours_at_last: bool) {
        moved_after(ops, ours_at_last)?;
    }
}

fn moved_after(ops: Vec<Luck>, ours_at_last: bool) -> Result<(), TestCaseError> {
    let dir = Dir::new();
    let sim = g502(telling(true), &dir);
    let found = inside(&sim);
    let mut desk = Desk::start(sim, Some(ours()));
    let wish = |is_ours: bool| Command::Config(is_ours.then(ours));
    let better = |desk: &Desk| {
        logitech(&desk.sim).clear_faults();
        logitech(&desk.sim).lag(Duration::ZERO);
    };
    desk.send(wish(ours_at_last));
    for op in ops {
        match op {
            Luck::Settings(is_ours) => desk.send(wish(is_ours)),
            Luck::Silent => falls_silent(&desk.sim),
            Luck::Lost(at, times) => {
                let (feature, function) = ASKED[at];
                logitech(&desk.sim).fault(feature, function, 0, times, Fault::RequestLost);
            }
            Luck::Lag(ms) => logitech(&desk.sim).lag(ms * MS),
            Luck::Better => better(&desk),
            Luck::Does(action) => logitech(&desk.sim).act(action),
            Luck::Moved => desk.sim.moves(1, 0),
            Luck::Clicked => desk.click(BTN_LEFT),
            Luck::Wait(seconds) => desk.wait(seconds * S),
        }
    }
    // Everything else may have gone wrong after the last settings.
    desk.send(wish(ours_at_last));
    desk.wait(400 * S);
    better(&desk);
    for wake in [Sim::SwitchOn, Sim::Wake] {
        logitech(&desk.sim).act(wake);
    }
    desk.wait(61 * S);
    let mut said = desk.take_notices();
    desk.sim.moves(1, 0);
    desk.wait(10 * S);
    said.extend(desk.take_notices());
    let last = said
        .iter()
        .rfind(|n| matches!(n, Notice::Offline | Notice::Online));
    prop_assert!(!matches!(last, Some(Notice::Offline)), "{said:?}");
    desk.received();
    desk.click(BTN_SIDE);
    let here = match ours_at_last {
        true => vec![on_keyboard(A, true), on_keyboard(A, false)],
        false => click_of(BTN_SIDE),
    };
    prop_assert_eq!(desk.received(), here, "{:?}", said);
    prop_assert_eq!(dir.owed(), usize::from(ours_at_last), "{:?}", said);
    desk.stop();
    said.extend(desk.take_notices());
    let named =
        |what: &str| { said.iter() }.any(|n| matches!(n, Notice::Problem(p) if p.contains(what)));
    let now = inside(&desk.sim);
    prop_assert_eq!((now.0, now.1, &now.2), (found.0, found.1, &found.2));
    prop_assert!(now.3 == found.3 || named("DPI:"), "{} DPI, {said:?}", now.3);
    prop_assert!(
        now.4 == found.4 || named("polling rate:"),
        "{} Hz, {said:?}",
        now.4
    );
    prop_assert_eq!(dir.owed(), 0);
    prop_assert_eq!(logitech(&desk.sim).violations(), Vec::<String>::new());
    Ok(())
}
