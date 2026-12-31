//! The same configuration does the same on any brand and on a Logitech mouse, although one goes
//! through a grab and the other through the protocol of the maker.
use crate::common::*;
use proptest::prelude::*;
use ratonera_daemon::Notice;
use ratonera_daemon::simulated::Simulated;
use ratonera_input::{InputEvent, OutputDevice, REL_X, REL_Y};
use ratonera_model::*;
use std::time::Duration;

fn macros() -> Vec<Macro> {
    let press = |key| [MacroStep::KeyDown { key }, MacroStep::KeyUp { key }];
    let steps = [&press(A)[..], &[MacroStep::Delay { ms: 40 }], &press(B)].concat();
    let make = |id: &str, mode| Macro {
        id: id.into(),
        name: id.into(),
        mode,
        steps: steps.clone(),
    };
    vec![
        make("once", MacroMode::Once),
        make("held", MacroMode::WhileHeld),
        make("toggle", MacroMode::Toggle),
        make("times", MacroMode::Times(3)),
    ]
}

/// Past the first press, which is the known difference when Linux does not tell: see
/// `recovery::the_first_press_is_still_its_own`.
fn both(dir: &Dir, config: &Config, linux_tells: bool) -> [Desk; 2] {
    [Simulated::any_brand(), g502(telling(linux_tells), dir)].map(|sim| {
        let path = sim.path();
        let mut desk = Desk::start(sim, Some(config.clone()));
        let expected = if desk.mouse.is_idle() {
            vec![]
        } else {
            vec![Notice::InUse(path)]
        };
        assert_eq!(desk.take_notices(), expected);
        desk.click_first();
        desk
    })
}

#[derive(Debug, Clone)]
enum Do {
    Button(u16, bool),
    Move(i32, i32),
    Profile(&'static str),
    Wait(Duration),
}

type Seen = (Vec<(OutputDevice, InputEvent)>, Vec<Notice>);

/// What came out of each step. The hand is late by what `late` says about a step.
fn play_late(desk: &mut Desk, script: &[Do], late: impl Fn(usize) -> Duration) -> Vec<Seen> {
    let step = |(at, step): (usize, &Do)| {
        match step {
            Do::Button(code, down) => {
                desk.wait(late(at));
                desk.sim.button(&ButtonId::Linux(*code), *down);
                desk.wait(50 * MS - late(at));
            }
            Do::Move(x, y) => {
                desk.sim.moves(*x, *y);
                desk.wait(50 * MS);
            }
            Do::Profile(id) => desk.select(id),
            Do::Wait(time) => desk.wait(*time),
        }
        (desk.received(), desk.take_notices())
    };
    script.iter().enumerate().map(step).collect()
}

fn play(desk: &mut Desk, script: &[Do]) -> Vec<Seen> {
    play_late(desk, script, |_| Duration::ZERO)
}

/// The simulated radio needs some time to tell us about a button, but not for a click that stays
/// with the mouse. With the hand as late on the other mouse, even a repeating macro must do the
/// same at every moment.
fn play_both(generic: &mut Desk, native: &mut Desk, script: &[Do]) -> [Vec<Seen>; 2] {
    let b = play(native, script);
    let late = |at: usize| match &script[at] {
        Do::Button(code, down) if b[at].0.first() == Some(&on_mouse(*code, *down)) => {
            Duration::ZERO
        }
        _ => 9 * MS,
    };
    [play_late(generic, script, late), b]
}

#[test]
fn every_kind_of_action() {
    let macro_ = |id: &str| Action::Macro { id: id.into() };
    let scroll = Action::Mouse {
        button: MouseButton::ScrollDown,
    };
    let launch = Action::Launch {
        program: "calculator".into(),
        args: vec!["--now".into()],
    };
    let mut first = profile(
        "first",
        &[
            (BTN_SIDE, copy()),
            (BTN_EXTRA, Action::GShift),
            (BTN_MIDDLE, launch),
        ],
    );
    let shifted = [(BTN_SIDE, macro_("once")), (BTN_RIGHT, scroll)];
    let shifted = shifted.map(|(b, a)| (ButtonId::Linux(b), a));
    first.shift_buttons = shifted.into();
    let second = profile(
        "second",
        &[
            (BTN_SIDE, macro_("held")),
            (BTN_EXTRA, macro_("toggle")),
            (BTN_RIGHT, Action::Disabled),
            (BTN_MIDDLE, Action::NextProfile),
        ],
    );
    let config = Config {
        macros: macros(),
        ..config(vec![first, second])
    };

    let press = |code| [Do::Button(code, true), Do::Button(code, false)];
    let mut script = vec![];
    for id in ["first", "second"] {
        script.push(Do::Profile(id));
        for shift in [false, true] {
            if shift {
                script.push(Do::Button(BTN_EXTRA, true));
            }
            for code in [BTN_LEFT, BTN_RIGHT, BTN_SIDE] {
                script.push(Do::Button(code, true));
                script.push(Do::Wait(500 * MS));
                script.push(Do::Button(code, false));
                script.push(Do::Wait(500 * MS));
            }
            if shift {
                script.push(Do::Button(BTN_EXTRA, false));
            }
        }
        script.extend(press(BTN_MIDDLE));
        script.push(Do::Wait(S));
    }

    for linux_tells in LINUX_TELLS {
        let dir = Dir::new();
        let [mut generic, mut native] = both(&dir, &config, linux_tells);
        let [a, b] = play_both(&mut generic, &mut native, &script);
        for (step, (a, b)) in script.iter().zip(a.iter().zip(&b)) {
            assert_eq!(a, b, "{step:?}");
        }
        // And it is not the same because nothing happens.
        let events: usize = a.iter().map(|(events, _)| events.len()).sum();
        assert!(events > 100, "{events}");
        let launches = a.iter().flat_map(|(_, n)| n).filter(|n| {
            let (program, args) = ("calculator".to_string(), vec!["--now".to_string()]);
            **n == Notice::Launch { program, args }
        });
        assert_eq!(launches.count(), 1);
        assert!(logitech(&native.sim).violations().is_empty());
    }
}

#[test]
fn a_held_button_keeps_its_action_across_a_profile_change() {
    let config = config(vec![
        profile("desktop", &[(BTN_SIDE, key(A))]),
        profile("game", &[(BTN_SIDE, key(B))]),
        profile("nothing", &[]),
    ]);
    let dirs = LINUX_TELLS.map(|tells| (Dir::new(), tells));
    for mut desk in dirs.iter().flat_map(|(d, tells)| both(d, &config, *tells)) {
        for (next, after) in [
            ("game", vec![on_keyboard(B, true), on_keyboard(B, false)]),
            ("nothing", click_of(BTN_SIDE)),
        ] {
            desk.select("desktop");
            desk.received();
            desk.button(BTN_SIDE, true);
            assert_eq!(desk.received(), [on_keyboard(A, true)]);
            desk.select(next);
            assert_eq!(desk.received(), [], "it was cut");
            desk.button(BTN_SIDE, false);
            assert_eq!(desk.received(), [on_keyboard(A, false)]);
            desk.wait(100 * MS);
            desk.click(BTN_SIDE);
            assert_eq!(desk.received(), after, "in {next}");
        }
    }
}

/// Held and moved it scrolls, and clicked it is the button. The left one works meanwhile and ends it.
#[test]
fn moving_to_scroll() {
    let scrolls = [
        (BTN_SIDE, Action::MoveToScroll),
        (BTN_EXTRA, Action::MoveToScroll),
        (BTN_MIDDLE, key(A)),
    ];
    let config = config(vec![profile("one", &scrolls), profile("two", &[])]);
    let press = |code| [Do::Button(code, true), Do::Button(code, false)];
    let moves = [Do::Move(2, 3), Do::Move(30, -70), Do::Move(-90, 200)];
    let mut script = press(BTN_SIDE).to_vec();
    script.extend(moves.clone());
    for code in [BTN_SIDE, BTN_EXTRA] {
        script.push(Do::Button(code, true));
        script.extend(moves.clone());
        script.extend(press(BTN_MIDDLE));
    }
    script.extend(press(BTN_LEFT));
    script.extend(moves.clone());
    for code in [BTN_SIDE, BTN_EXTRA] {
        script.extend([Do::Button(code, false), Do::Button(code, true)]);
        script.extend(moves.clone());
    }
    script.extend([Do::Profile("two"), Do::Button(BTN_SIDE, false)]);
    script.extend(moves.clone());
    script.push(Do::Button(BTN_EXTRA, false));
    script.extend(moves);
    script.extend(press(BTN_SIDE));
    for linux_tells in LINUX_TELLS {
        let dir = Dir::new();
        let [mut generic, mut native] = both(&dir, &config, linux_tells);
        let [a, b] = play_both(&mut generic, &mut native, &script);
        for (step, (a, b)) in script.iter().zip(a.iter().zip(&b)) {
            assert_eq!(a, b, "{step:?}");
        }
        assert!(!is_grabbed(&generic.sim) && !is_grabbed(&native.sim));
        assert!(logitech(&native.sim).violations().is_empty());
    }
}

/// The one known difference. The click of a button that stays with the Logitech mouse comes from
/// the real device and the reassigned one from ours, so the desktop has to count them. On the
/// generic path all comes from one device, which can press a button only once.
#[test]
fn the_same_button_from_two_places() {
    let middle = Action::Mouse {
        button: MouseButton::Middle,
    };
    let config = config(vec![profile("one", &[(BTN_SIDE, middle)])]);
    let (down, up) = (on_mouse(BTN_MIDDLE, true), on_mouse(BTN_MIDDLE, false));
    for linux_tells in LINUX_TELLS {
        let dir = Dir::new();
        for (mut desk, expected) in both(&dir, &config, linux_tells)
            .into_iter()
            .zip([vec![down, up], vec![down, down, up, up]])
        {
            desk.button(BTN_SIDE, true);
            desk.button(BTN_MIDDLE, true);
            desk.button(BTN_SIDE, false);
            desk.button(BTN_MIDDLE, false);
            assert_eq!(desk.received(), expected);
        }
    }
}

const BUTTONS: [u16; 4] = [BTN_RIGHT, BTN_MIDDLE, BTN_SIDE, BTN_EXTRA];

/// `scrolls`: also by moving the mouse, which a Logitech one cannot begin while Linux sees a button
/// down.
fn some_config(scrolls: bool) -> impl Strategy<Value = Config> {
    let action = prop_oneof![
        2 => Just(if scrolls { Action::MoveToScroll } else { key(A) }),
        3 => Just(Action::Default),
        1 => Just(Action::Disabled),
        3 => prop_oneof![Just(A), Just(B)].prop_map(key),
        1 => Just(copy()),
        // A mouse button that neither mouse has: see `the_same_button_from_two_places`.
        1 => Just(key(277)),
        1 => Just(Action::Mouse { button: MouseButton::ScrollUp }),
        1 => Just(Action::GShift),
        1 => Just(Action::NextProfile),
        2 => proptest::sample::select(vec!["once", "held", "toggle", "times"])
            .prop_map(|id| Action::Macro { id: id.into() }),
    ];
    let layer = || proptest::collection::vec(action.clone(), 4);
    proptest::collection::vec((layer(), layer()), 2).prop_map(|layers| {
        let named = ["one", "two"].into_iter().zip(layers);
        let profiles = named.map(|(id, (first, second))| {
            let first: Vec<_> = BUTTONS.into_iter().zip(first).collect();
            let second = BUTTONS.map(ButtonId::Linux).into_iter().zip(second);
            Profile {
                shift_buttons: second.filter(|(_, a)| *a != Action::GShift).collect(),
                ..profile(id, &first)
            }
        });
        Config {
            macros: macros(),
            ..config(profiles.collect())
        }
    })
}

fn some_step() -> impl Strategy<Value = Do> {
    let button = prop_oneof![
        1 => Just(BTN_LEFT),
        4 => proptest::sample::select(BUTTONS.to_vec()),
    ];
    prop_oneof![
        8 => (button, any::<bool>()).prop_map(|(b, down)| Do::Button(b, down)),
        1 => prop_oneof![Just("one"), Just("two")].prop_map(Do::Profile),
        2 => (1u32..600).prop_map(|ms| Do::Wait(ms * MS)),
        2 => (-50..50, -50..50).prop_map(|(x, y)| Do::Move(x, y)),
    ]
}

/// A button moves only from up to down and back, and profiles change with all buttons up: with one
/// down, each path has to wait for something else before it can change what a button does.
fn possible(script: Vec<Do>) -> Vec<Do> {
    let mut down = std::collections::BTreeSet::new();
    let mut out = vec![];
    for step in script {
        match &step {
            Do::Button(code, true) if !down.insert(*code) => continue,
            Do::Button(code, false) if !down.remove(code) => continue,
            Do::Profile(_) => out.extend(
                std::mem::take(&mut down)
                    .into_iter()
                    .map(|c| Do::Button(c, false)),
            ),
            _ => {}
        }
        out.push(step);
    }
    out.extend(down.into_iter().map(|c| Do::Button(c, false)));
    out
}

/// In order for each key and axis, but not between them: a button that stays with the Logitech
/// mouse clicks at once and passes a macro step that is already due.
fn by_key((events, notices): &Seen) -> Seen {
    let mut events = events.clone();
    events.sort_by_key(|(device, e)| (*device == OutputDevice::Mouse, e.kind, e.code));
    (events, notices.clone())
}

/// Fewer than usual, because each is a long one. `PROPTEST_CASES` wins, as everywhere.
fn cases() -> u32 {
    match std::env::var_os("PROPTEST_CASES") {
        Some(_) => ProptestConfig::default().cases,
        None => 150,
    }
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: cases(),
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    /// Programs believe the same to be down after every step, and nothing stays down.
    #[test]
    fn any_configuration(
        config in some_config(false),
        linux_tells: bool,
        script in proptest::collection::vec(some_step(), 1..40).prop_map(possible),
    ) {
        let dir = Dir::new();
        let [mut generic, mut native] = both(&dir, &config, linux_tells);
        let [a, b] = play_both(&mut generic, &mut native, &script);
        for (step, (a, b)) in script.iter().zip(a.iter().zip(&b)) {
            prop_assert_eq!(by_key(a), by_key(b), "{:?}", step);
        }
        for desk in [&mut generic, &mut native] {
            desk.stop();
            desk.received();
        }
        prop_assert_eq!(dir.owed(), 0);
        prop_assert!(logitech(&native.sim).violations().is_empty());
    }

    /// Whatever happens, also changing profile with buttons down, nothing stays down on either, and
    /// with every button up the pointer moves.
    #[test]
    fn nothing_stays_down(
        config in some_config(true),
        linux_tells: bool,
        script in proptest::collection::vec(some_step(), 1..40),
    ) {
        let dir = Dir::new();
        for mut desk in both(&dir, &config, linux_tells) {
            let events = play(&mut desk, &script);
            for code in [BTN_LEFT].into_iter().chain(BUTTONS) {
                desk.sim.button(&ButtonId::Linux(code), false);
            }
            desk.wait(100 * MS);
            let mut events: Vec<_> = events.into_iter().flat_map(|(e, _)| e).collect();
            events.extend(desk.received());
            desk.sim.moves(3, 4);
            desk.wait(MS);
            let moved = [(REL_X, 3), (REL_Y, 4)].map(|(axis, by)| InputEvent::rel(axis, by));
            let seen = desk.received();
            for e in moved {
                prop_assert!(seen.contains(&(OutputDevice::Mouse, e)), "{:?}", seen);
            }
            events.extend(seen);
            desk.stop();
            prop_assert!(!is_grabbed(&desk.sim));
            let all = [events, desk.received()].concat();
            prop_assert!(still_down(&all).is_empty(), "{:?}", still_down(&all));
        }
        prop_assert_eq!(dir.owed(), 0);
    }
}
