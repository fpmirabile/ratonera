use crate::common::*;
use ratonera_engine::{Effect, Engine, Event, HELD_AT_MOST};
use ratonera_model::clock::Time;
use ratonera_model::*;

const CTRL: u16 = 29;
const SHIFT: u16 = 42;
const A: u16 = 30;
const B: u16 = 48;
const RIGHT: u16 = BTN_RIGHT;
const SIDE: u16 = BTN_SIDE;
const EXTRA: u16 = BTN_EXTRA;
const SIXTH: u16 = 0x115;

fn engine(base: Layer, shifted: Layer) -> Engine {
    let p = profile("one", None, base, shifted);
    Engine::new(&mouse(), config(vec![p], vec![])).unwrap()
}

/// Everything at time zero, for what does not depend on time.
fn run(e: &mut Engine, events: &[Event]) -> Vec<Effect> {
    events
        .iter()
        .flat_map(|event| e.handle(event.clone(), ms(0)))
        .collect()
}

#[test]
fn modifiers_go_first_and_come_back_last() {
    let mut e = engine(vec![(SIDE, key(A, &[CTRL, SHIFT]))], vec![]);
    assert_eq!(
        run(&mut e, &[button(SIDE, true)]),
        [down(CTRL), down(SHIFT), down(A)]
    );
    assert_eq!(
        run(&mut e, &[button(SIDE, false)]),
        [up(A), up(SHIFT), up(CTRL)]
    );
}

#[test]
fn a_button_without_action_does_its_own_thing() {
    let mut e = engine(vec![(SIDE, Action::Disabled)], vec![]);
    let clicks = [button(BTN_LEFT, true), button(BTN_LEFT, false)];
    assert_eq!(run(&mut e, &clicks), [down(BTN_LEFT), up(BTN_LEFT)]);
    assert!(run(&mut e, &[button(SIDE, true), button(SIDE, false)]).is_empty());
}

#[test]
fn repeated_downs_and_stray_ups_do_nothing() {
    let mut e = engine(vec![(SIDE, key(A, &[]))], vec![]);
    assert!(run(&mut e, &[button(SIDE, false)]).is_empty());
    let twice = [button(SIDE, true), button(SIDE, true)];
    assert_eq!(run(&mut e, &twice), [down(A)]);
    assert_eq!(run(&mut e, &[button(SIDE, false)]), [up(A)]);
}

/// The table of agents/input.md, "The engine".
#[test]
fn the_second_set_of_buttons() {
    let new = || {
        engine(
            vec![
                (RIGHT, Action::GShift),
                (SIXTH, Action::GShift),
                (SIDE, key(A, &[])),
                (EXTRA, key(A, &[])),
            ],
            vec![(SIDE, key(B, &[])), (0x116, Action::Disabled)],
        )
    };
    // The shifted action lasts until its own button goes up.
    let mut e = new();
    run(&mut e, &[button(RIGHT, true)]);
    assert_eq!(run(&mut e, &[button(SIDE, true)]), [down(B)]);
    assert!(run(&mut e, &[button(RIGHT, false)]).is_empty());
    assert_eq!(run(&mut e, &[button(SIDE, false)]), [up(B)]);
    // And so does the base action.
    assert_eq!(run(&mut e, &[button(SIDE, true)]), [down(A)]);
    let rest = [button(RIGHT, true), button(SIDE, false)];
    assert_eq!(run(&mut e, &rest), [up(A)]);

    // Two shift buttons, one released: still shifted.
    let mut e = new();
    let both = [
        button(RIGHT, true),
        button(SIXTH, true),
        button(RIGHT, false),
    ];
    run(&mut e, &both);
    assert_eq!(run(&mut e, &[button(SIDE, true)]), [down(B)]);

    // Nothing in the shift layer: the first one counts. Disabled there means nothing at all.
    let mut e = new();
    run(&mut e, &[button(RIGHT, true)]);
    assert_eq!(run(&mut e, &[button(EXTRA, true)]), [down(A)]);
    assert!(run(&mut e, &[button(0x116, true)]).is_empty());
}

const F8: u16 = 66;
const F9: u16 = 67;

fn hold(key: u16, down: bool) -> Event {
    Event::HoldKey { key, down }
}

/// The right button and F8 open the second actions, and in the profile "two" F9 does.
fn with_a_key() -> Engine {
    Engine::new(&mouse(), settings_with_a_key()).unwrap()
}

fn settings_with_a_key() -> Config {
    let base = vec![(RIGHT, Action::GShift), (SIDE, key(A, &[]))];
    let one = Profile {
        hold_key: Some(F8),
        ..profile("one", None, base.clone(), vec![(SIDE, key(B, &[]))])
    };
    let two = Profile {
        hold_key: Some(F9),
        ..profile("two", None, base, vec![(SIDE, key(CTRL, &[]))])
    };
    config(vec![one, two], vec![])
}

/// What the side button sends now.
fn side(e: &mut Engine) -> u16 {
    let effects = run(e, &[button(SIDE, true), button(SIDE, false)]);
    let [Effect::Key { code, down: true }, _] = effects[..] else {
        panic!("{effects:?}");
    };
    code
}

#[test]
fn a_key_opens_the_second_actions_as_a_button_does() {
    let mut e = with_a_key();
    assert!(run(&mut e, &[hold(F8, true)]).is_empty());
    // The action lasts until its own button goes up, in both directions.
    assert_eq!(run(&mut e, &[button(SIDE, true)]), [down(B)]);
    assert!(run(&mut e, &[hold(F8, false)]).is_empty());
    assert_eq!(run(&mut e, &[button(SIDE, false)]), [up(B)]);
    assert_eq!(run(&mut e, &[button(SIDE, true)]), [down(A)]);
    run(&mut e, &[hold(F8, true)]);
    assert_eq!(run(&mut e, &[button(SIDE, false)]), [up(A)]);
    assert_eq!(side(&mut e), B);

    // Both held, and one let go: whichever it is.
    for (first, second) in [
        (hold(F8, false), button(RIGHT, false)),
        (button(RIGHT, false), hold(F8, false)),
    ] {
        run(&mut e, &[hold(F8, true), button(RIGHT, true)]);
        run(&mut e, &[first]);
        assert_eq!(side(&mut e), B);
        run(&mut e, &[second]);
        assert_eq!(side(&mut e), A);
    }
    // Told twice, as GNOME may, it is up at once all the same.
    run(&mut e, &[hold(F8, true), hold(F8, true), hold(F8, false)]);
    assert_eq!(side(&mut e), A);
}

#[test]
fn a_held_key_and_another_profile() {
    let mut e = with_a_key();
    run(&mut e, &[hold(F9, true)]);
    assert_eq!(side(&mut e), A, "the key of another profile");
    run(&mut e, &[select("two")]);
    assert_eq!(side(&mut e), CTRL);
    run(&mut e, &[hold(F8, true), hold(F9, false)]);
    assert_eq!(side(&mut e), A);
    run(&mut e, &[select("one")]);
    assert_eq!(side(&mut e), B);
    // Other settings do not cut it, and without the key in them it says nothing.
    let mut without = settings_with_a_key();
    without.profiles[0].hold_key = None;
    e.set_config(without, Time::ZERO).unwrap();
    assert_eq!(side(&mut e), A);
}

#[test]
fn a_key_whose_release_is_lost() {
    let last = HELD_AT_MOST - ms(1);
    let click = |e: &mut Engine, code: u16, at: Time| {
        let effects = e.handle(button(code, true), at);
        e.handle(button(code, false), at);
        effects
    };
    let press = |e: &mut Engine, at: Time| click(e, SIDE, at);
    let mut e = with_a_key();
    e.handle(hold(F8, true), Time::ZERO);
    assert_eq!(e.next_deadline(), None, "nothing wakes up for it");
    // Whoever uses them holds it: nobody is cut off in a game.
    let mut at = Time::ZERO;
    for _ in 0..5 {
        at += last;
        assert_eq!(press(&mut e, at), [down(B)]);
    }
    // A button without a second action says nothing about the key.
    click(&mut e, EXTRA, at + last);
    assert_eq!(press(&mut e, at + HELD_AT_MOST), [down(A)]);
    // Too late is too late, and the key told once more begins anew.
    assert_eq!(press(&mut e, at + HELD_AT_MOST + ms(1)), [down(A)]);
    e.handle(hold(F8, true), at + HELD_AT_MOST + ms(2));
    assert_eq!(press(&mut e, at + HELD_AT_MOST + last), [down(B)]);
    // Pressed and let go once more it is up at once, and so it is with everything that lets go.
    for ends in [hold(F8, false), Event::ReleaseAll, Event::Lock(true)] {
        let mut e = with_a_key();
        e.handle(hold(F8, true), Time::ZERO);
        e.handle(ends, Time::ZERO);
        e.handle(Event::Lock(false), Time::ZERO);
        assert_eq!(press(&mut e, ms(1)), [down(A)]);
    }
}

#[test]
fn an_explicit_default_in_the_second_set_is_the_stock_function() {
    let mut e = engine(
        vec![(RIGHT, Action::GShift), (SIDE, key(A, &[]))],
        vec![(SIDE, Action::Default)],
    );
    let events = [button(RIGHT, true), button(SIDE, true)];
    assert_eq!(run(&mut e, &events), [down(SIDE)]);
}

#[test]
fn outputs_are_counted() {
    let back = Action::Mouse {
        button: MouseButton::Right,
    };
    let mut e = engine(
        vec![
            (SIDE, key(CTRL, &[])),
            (EXTRA, key(A, &[CTRL])),
            (SIXTH, back),
        ],
        vec![],
    );
    let start = [button(SIDE, true), button(EXTRA, true)];
    assert_eq!(run(&mut e, &start), [down(CTRL), down(A)]);
    assert_eq!(run(&mut e, &[button(EXTRA, false)]), [up(A)]);
    assert_eq!(run(&mut e, &[button(SIDE, false)]), [up(CTRL)]);
    // The same for a mouse button that another button also sends.
    let two = [button(SIXTH, true), button(RIGHT, true)];
    assert_eq!(run(&mut e, &two), [down(RIGHT)]);
    assert!(run(&mut e, &[button(SIXTH, false)]).is_empty());
    assert_eq!(run(&mut e, &[button(RIGHT, false)]), [up(RIGHT)]);
}

#[test]
fn a_profile_change_does_not_cut_what_is_held() {
    let one = profile("one", None, vec![(SIDE, key(A, &[]))], vec![]);
    let two = profile("two", None, vec![(SIDE, key(B, &[]))], vec![]);
    let mut e = Engine::new(&mouse(), config(vec![one, two], vec![])).unwrap();
    assert_eq!(
        run(&mut e, &[button(SIDE, true), select("two")]),
        [down(A), Effect::ProfileChanged("two".into())]
    );
    assert_eq!(run(&mut e, &[button(SIDE, false)]), [up(A)]);
    assert_eq!(run(&mut e, &[button(SIDE, true)]), [down(B)]);
    // Unknown, or active already.
    assert!(run(&mut e, &[select("three"), select("two")]).is_empty());
    assert_eq!(e.profile().id, "two".into());
}

#[test]
fn next_profile_goes_around() {
    let list = ["one", "two", "three"]
        .map(|id| profile(id, None, vec![(SIDE, Action::NextProfile)], vec![]));
    let mut e = Engine::new(&mouse(), config(list.to_vec(), vec![])).unwrap();
    for id in ["two", "three", "one"] {
        assert_eq!(
            run(&mut e, &[button(SIDE, true), button(SIDE, false)]),
            [Effect::ProfileChanged(id.into())]
        );
    }
}

#[test]
fn a_lost_mouse_releases_everything() {
    let mut e = engine(
        vec![(SIDE, key(A, &[CTRL])), (RIGHT, Action::GShift)],
        vec![(EXTRA, key(B, &[]))],
    );
    run(&mut e, &[button(SIDE, true), button(RIGHT, true)]);
    assert_eq!(run(&mut e, &[Event::ReleaseAll]), [up(A), up(CTRL)]);
    // The ups that never came, or came too late, and no shift layer left behind.
    assert!(run(&mut e, &[button(SIDE, false)]).is_empty());
    assert_eq!(run(&mut e, &[button(EXTRA, true)]), [down(EXTRA)]);
}

#[test]
fn everything_is_released_in_reverse_order() {
    let base = vec![(RIGHT, key(CTRL, &[])), (SIDE, key(SHIFT, &[]))];
    let mut e = engine([base, vec![(EXTRA, key(A, &[]))]].concat(), vec![]);
    let press = [RIGHT, SIDE, EXTRA].map(|b| button(b, true));
    run(&mut e, &press);
    assert_eq!(run(&mut e, &[button(RIGHT, false)]), [up(CTRL)]);
    assert_eq!(run(&mut e, &[Event::ReleaseAll]), [up(A), up(SHIFT)]);
}

#[test]
fn wheel_directions() {
    for (wheel, x, y) in [
        (MouseButton::ScrollUp, 0, 1),
        (MouseButton::ScrollDown, 0, -1),
        (MouseButton::ScrollLeft, -1, 0),
        (MouseButton::ScrollRight, 1, 0),
    ] {
        let mut e = engine(vec![(SIDE, Action::Mouse { button: wheel })], vec![]);
        assert_eq!(
            run(&mut e, &[button(SIDE, true)]),
            [Effect::Scroll { x, y }]
        );
    }
}

#[test]
fn scroll_actions_repeat_while_held_and_never_in_a_burst() {
    let tilt = Action::Mouse {
        button: MouseButton::ScrollLeft,
    };
    let left = [Effect::Scroll { x: -1, y: 0 }];
    let mut e = engine(vec![(SIDE, tilt)], vec![]);
    assert_eq!(e.handle(button(SIDE, true), ms(0)), left);
    assert_eq!(e.next_deadline(), Some(ms(300)));
    assert!(e.tick(ms(299)).is_empty());
    assert_eq!(e.tick(ms(300)), left);
    assert_eq!(e.tick(ms(361)), left);
    assert_eq!(e.next_deadline(), Some(ms(420)));
    assert_eq!(e.tick(ms(5000)), left);
    assert_eq!(e.next_deadline(), Some(ms(5060)));
    assert!(e.handle(button(SIDE, false), ms(5001)).is_empty());
    assert_eq!(e.next_deadline(), None);
}

#[test]
fn dpi_steps_and_slow_pointer() {
    let base = || {
        vec![
            (SIDE, Action::DpiDown),
            (EXTRA, Action::DpiUp),
            (RIGHT, Action::DpiShift),
            (SIXTH, Action::DpiCycle),
        ]
    };
    let one = profile("one", dpi(&[800, 1600, 3200], 400), base(), vec![]);
    let two = profile("two", dpi(&[1000], 200), base(), vec![]);
    let desk = profile("desk", None, vec![], vec![]);
    let mut e = Engine::new(&mouse(), config(vec![one, two, desk], vec![])).unwrap();
    let tap = |e: &mut Engine, code| run(e, &[button(code, true), button(code, false)]);
    let changed = |id: &str| Effect::ProfileChanged(id.into());

    assert_eq!(e.dpi(), Some(800));
    let steps = [
        (SIDE, 800), // stops at the end
        (EXTRA, 1600),
        (EXTRA, 3200),
        (EXTRA, 3200),
        (SIDE, 1600),
        (SIXTH, 3200),
        (SIXTH, 800),
    ];
    for (code, dpi) in steps {
        assert!(tap(&mut e, code).is_empty());
        assert_eq!(e.dpi(), Some(dpi));
    }

    // A step during the slow pointer shows on release.
    run(&mut e, &[button(RIGHT, true)]);
    assert_eq!(e.dpi(), Some(400));
    tap(&mut e, EXTRA);
    assert_eq!(e.dpi(), Some(400));
    run(&mut e, &[button(RIGHT, false)]);
    assert_eq!(e.dpi(), Some(1600));

    // It stays on through a profile change, with the value of the new one; the step is remembered.
    run(&mut e, &[button(RIGHT, true)]);
    assert_eq!(run(&mut e, &[select("two")]), [changed("two")]);
    assert_eq!(e.dpi(), Some(200));
    run(&mut e, &[button(RIGHT, false)]);
    assert_eq!(e.dpi(), Some(1000));
    assert_eq!(run(&mut e, &[select("one")]), [changed("one")]);
    assert_eq!(e.dpi(), Some(1600));

    // A profile that leaves the DPI alone has no slow pointer.
    run(&mut e, &[button(RIGHT, true)]);
    assert_eq!(run(&mut e, &[select("desk")]), [changed("desk")]);
    assert_eq!(e.dpi(), None);
    run(&mut e, &[button(RIGHT, false)]);
    assert_eq!(e.dpi(), None);

    // A lost mouse does not leave the slow pointer on either.
    run(&mut e, &[select("two"), button(RIGHT, true)]);
    assert_eq!(e.dpi(), Some(200));
    assert_eq!(run(&mut e, &[Event::ReleaseAll]), []);
    assert_eq!(e.dpi(), Some(1000));
}

/// The steps of the mouse itself stand in wherever the configuration says nothing.
#[test]
fn a_profile_without_dpi_settings_uses_the_mouse_s_own() {
    let base = || vec![(SIDE, Action::Default), (EXTRA, Action::Default)];
    let desk = profile("desk", None, base(), vec![]);
    let mail = profile("mail", None, base(), vec![]);
    let game = profile("game", dpi(&[400, 3200], 200), base(), vec![]);
    let all = config(vec![desk, mail, game], vec![]);
    let mut mouse = dpi_mouse();
    let buttons = &mut mouse.spec.as_mut().unwrap().buttons;
    let cycle = { buttons.iter_mut() }.find(|b| b.id == "profile_cycle".into());
    cycle.unwrap().factory = Some(device::Factory::DpiCycle);
    let mut e = Engine::new(&mouse, all.clone()).unwrap();
    assert_eq!(e.dpi(), None);
    let own = DpiSettings {
        stages: vec![800, 1200, 1600],
        active: 1,
        shift: 600,
    };
    e.set_own_dpi(Some(own));
    assert_eq!(e.dpi(), Some(1200));
    let named = |id: &str, down| {
        let button = id.into();
        Event::Button(ButtonEvent { button, down })
    };
    let tap = |e: &mut Engine, id| run(e, &[named(id, true), named(id, false)]);
    let changed = |id: &str| Effect::ProfileChanged(id.into());

    assert_eq!(tap(&mut e, "back"), [down(BTN_SIDE), up(BTN_SIDE)]);
    assert_eq!(e.dpi(), Some(1200));
    for (id, dpi) in [
        ("dpi_down", 800),
        ("dpi_down", 800),
        ("dpi_up", 1200),
        ("dpi_up", 1600),
        ("dpi_up", 1600),
        ("profile_cycle", 800),
        ("profile_cycle", 1200),
        ("profile_cycle", 1600),
    ] {
        assert!(tap(&mut e, id).is_empty());
        assert_eq!(e.dpi(), Some(dpi));
    }
    run(&mut e, &[named("dpi_shift", true)]);
    assert_eq!(e.dpi(), Some(600));
    run(&mut e, &[named("dpi_shift", false)]);
    assert_eq!(e.dpi(), Some(1600));

    // Each profile has its own last step, also the two that say nothing. A new configuration takes
    // none away.
    assert_eq!(e.set_config(all, ms(1)).unwrap(), []);
    assert_eq!(e.dpi(), Some(1600));
    assert_eq!(run(&mut e, &[select("mail")]), [changed("mail")]);
    assert_eq!(e.dpi(), Some(1200));
    tap(&mut e, "dpi_down");
    assert_eq!(e.dpi(), Some(800));
    assert_eq!(run(&mut e, &[select("game")]), [changed("game")]);
    assert_eq!(e.dpi(), Some(400));
    tap(&mut e, "dpi_up");
    assert_eq!(e.dpi(), Some(3200));
    for _ in 0..10 {
        for (id, dpi) in [("desk", 1600), ("mail", 800), ("game", 3200)] {
            assert_eq!(run(&mut e, &[select(id)]), [changed(id)]);
            assert_eq!(e.dpi(), Some(dpi));
        }
    }
    // Only in the profile that is in use.
    run(&mut e, &[Event::SavedDpi]);
    assert_eq!(e.dpi(), Some(400));
    run(&mut e, &[select("desk")]);
    assert_eq!(e.dpi(), Some(1600));
}

/// What a button chose counts until the person chooses something else in the settings.
#[test]
fn the_last_step_and_other_settings() {
    let with = |dpi| {
        let game = profile("game", dpi, vec![(EXTRA, Action::DpiUp)], vec![]);
        config(vec![game], vec![])
    };
    let begins = |stages: &[u16], active| {
        let shift = 100;
        let stages = stages.to_vec();
        Some(DpiSettings {
            stages,
            active,
            shift,
        })
    };
    let first = begins(&[800, 1600, 3200], 0);
    let at_1600 = || {
        let mut e = Engine::new(&mouse(), with(first.clone())).unwrap();
        run(&mut e, &[button(EXTRA, true), button(EXTRA, false)]);
        assert_eq!(e.dpi(), Some(1600));
        e
    };
    let last = at_1600().last_steps().clone();
    for (settings, dpi) in [
        // More steps, or fewer, and it is still there.
        (begins(&[400, 800, 1600], 1), 1600),
        (begins(&[800, 1600], 0), 1600),
        // It is gone.
        (begins(&[800, 1700, 3200], 0), 800),
        // Another one is in use now.
        (begins(&[800, 1600, 3200], 2), 3200),
    ] {
        let mut e = at_1600();
        e.set_config(with(settings.clone()), ms(1)).unwrap();
        assert_eq!(e.dpi(), Some(dpi), "{settings:?}");
        // The same for an engine that begins with these settings.
        let mut new = Engine::new(&mouse(), with(settings.clone())).unwrap();
        new.go_on_with(last.clone());
        assert_eq!(new.dpi(), Some(dpi), "{settings:?}");
        // As after a preview.
        e.set_config(with(first.clone()), ms(2)).unwrap();
        assert_eq!(e.dpi(), Some(1600));
        run(&mut e, &[Event::ForgetSteps(vec!["game".into()])]);
        assert_eq!(e.dpi(), Some(800));
    }
    // Two steps of one speed are two steps.
    let twice = with(begins(&[800, 1600, 800, 3200], 0));
    let mut e = Engine::new(&mouse(), twice).unwrap();
    for dpi in [1600, 800, 3200, 3200] {
        run(&mut e, &[button(EXTRA, true), button(EXTRA, false)]);
        assert_eq!(e.dpi(), Some(dpi));
    }
}

#[test]
fn a_new_configuration() {
    let base = || vec![(SIDE, key(A, &[])), (EXTRA, Action::DpiUp)];
    let one = profile("one", dpi(&[800, 1600], 400), base(), vec![]);
    let two = profile("two", dpi(&[800], 400), vec![], vec![]);
    let both = config(vec![one.clone(), two.clone()], vec![]);
    let mut e = Engine::new(&mouse(), both.clone()).unwrap();
    run(&mut e, &[button(EXTRA, true), button(SIDE, true)]);

    // The same settings keep the chosen step; broken ones change nothing.
    assert!(e.set_config(both.clone(), ms(1)).unwrap().is_empty());
    let mut broken = both.clone();
    broken.default_profile = "gone".into();
    assert!(Engine::new(&mouse(), broken.clone()).is_err());
    assert!(e.set_config(broken, ms(1)).is_err());
    assert_eq!(e.dpi(), Some(1600));

    let mut edited = both;
    edited.profiles[0].dpi = dpi(&[600, 1200], 400);
    edited.profiles[0].buttons.clear();
    let effects = e.set_config(edited, ms(2)).unwrap();
    assert_eq!((effects, e.dpi()), (vec![], Some(600)));
    assert!(e.handled().is_empty());
    assert_eq!(e.handle(button(SIDE, false), ms(3)), [up(A)]);

    // The active profile was deleted.
    let effects = e.set_config(config(vec![two], vec![]), ms(4)).unwrap();
    let now = Effect::ProfileChanged("two".into());
    assert_eq!((effects, e.dpi()), (vec![now], Some(800)));
}

/// One with a device file, which names the buttons that Linux never sees.
fn dpi_mouse() -> Mouse {
    let mut m = mouse();
    m.id.vendor = 0x046d;
    m.id.product = 0xc095;
    m.spec = device::find(&m.id);
    let names = ["back", "forward", "dpi_up"].map(ButtonId::from);
    m.capabilities.buttons.as_mut().unwrap().remappable = names.into();
    m
}

#[test]
fn handled_uses_one_name_per_button_and_leaves_out_default() {
    let m = dpi_mouse();
    let p = profile(
        "one",
        None,
        vec![(SIDE, key(A, &[])), (BTN_LEFT, Action::Default)],
        vec![],
    );
    let mut c = config(vec![p], vec![]);
    let shifted = &mut c.profiles[0].shift_buttons;
    shifted.insert("dpi_up".into(), key(B, &[]));
    shifted.insert(ButtonId::Linux(EXTRA), key(B, &[]));
    let mut e = Engine::new(&m, c).unwrap();
    let handled = ["back", "dpi_up", "forward"].map(ButtonId::from);
    assert_eq!(e.handled(), handled.into());
    let back = ButtonEvent {
        button: "back".into(),
        down: true,
    };
    assert_eq!(run(&mut e, &[Event::Button(back)]), [down(A)]);
}

fn heard(code: u16, down: bool) -> Effect {
    Effect::Heard(ButtonEvent {
        button: ButtonId::Linux(code),
        down,
    })
}

#[test]
fn while_listening_buttons_only_tell() {
    let mut e = engine(vec![(SIDE, key(A, &[])), (EXTRA, key(B, &[]))], vec![]);
    assert_eq!(run(&mut e, &[button(SIDE, true)]), [down(A)]);
    assert!(run(&mut e, &[Event::Listen(true)]).is_empty());
    let can = mouse().capabilities.buttons.unwrap().remappable;
    assert!(
        e.handled().iter().eq(can.iter()),
        "all, and not the left one"
    );
    // It was down before: it finishes what it did.
    assert_eq!(run(&mut e, &[button(SIDE, false)]), [up(A)]);
    for code in [SIDE, SIXTH] {
        let click = [button(code, true), button(code, false)];
        assert_eq!(run(&mut e, &click), [heard(code, true), heard(code, false)]);
    }
    assert_eq!(run(&mut e, &[button(EXTRA, true)]), [heard(EXTRA, true)]);
    // Told as pressed, and the end came before the release. Also if somebody listens again.
    let again = [
        Event::Listen(false),
        Event::Listen(true),
        button(EXTRA, false),
    ];
    assert!(run(&mut e, &again).is_empty());
    let after = [
        Event::Listen(false),
        button(EXTRA, true),
        button(EXTRA, false),
    ];
    assert_eq!(run(&mut e, &after), [down(B), up(B)]);
    assert_eq!(e.handled().len(), 2);
}

fn pressed(code: u16, down: bool) -> Effect {
    Effect::Pressed(ButtonEvent {
        button: ButtonId::Linux(code),
        down,
    })
}

#[test]
fn while_watched_buttons_tell_and_do_their_work() {
    let mut e = engine(vec![(SIDE, key(A, &[]))], vec![]);
    run(&mut e, &[button(SIDE, true), Event::Watch(true)]);
    let can = mouse().capabilities.buttons.unwrap().remappable;
    assert!(
        e.handled().iter().eq(can.iter()),
        "all, and not the left one"
    );
    // It was down before.
    assert_eq!(run(&mut e, &[button(SIDE, false)]), [up(A)]);
    for (code, does) in [(SIDE, A), (EXTRA, EXTRA)] {
        let click = [button(code, true), button(code, true), button(code, false)];
        let told = [
            pressed(code, true),
            down(does),
            pressed(code, false),
            up(does),
        ];
        assert_eq!(run(&mut e, &click), told);
    }
    // Whoever listens is the only one.
    run(&mut e, &[Event::Listen(true)]);
    let click = [button(SIDE, true), button(SIDE, false)];
    assert_eq!(run(&mut e, &click), [heard(SIDE, true), heard(SIDE, false)]);
    run(&mut e, &[Event::Listen(false), button(SIDE, true)]);
    let end = [Event::Watch(false), button(SIDE, false)];
    assert_eq!(run(&mut e, &end), [up(A)]);
    assert_eq!(e.handled().len(), 1);
    // Nobody could tell its release.
    run(&mut e, &[Event::Watch(true), button(SIDE, true)]);
    assert_eq!(run(&mut e, &[Event::ReleaseAll]), [up(A)]);
    assert!(run(&mut e, &[button(SIDE, false)]).is_empty());
}

fn moved(x: i32, y: i32) -> Event {
    Event::Moved { x, y }
}

fn fine(x: i32, y: i32, steps_x: i32, steps_y: i32) -> Effect {
    Effect::FineScroll {
        x,
        y,
        steps_x,
        steps_y,
    }
}

const DRAG: Action = Action::MoveToScroll;

#[test]
fn hold_and_move_to_scroll() {
    let mut e = engine(vec![(SIDE, DRAG)], vec![]);
    assert_eq!(e.handled().len(), 1);
    assert!(run(&mut e, &[moved(0, 500)]).is_empty() && !e.holds_movement());
    assert!(run(&mut e, &[button(SIDE, true)]).is_empty());
    assert!(e.holds_movement());
    // The hand trembles, and then goes down: so does the page.
    assert!(run(&mut e, &[moved(3, 0), moved(-6, 9)]).is_empty());
    let page = [moved(0, 1), moved(0, 39), moved(40, 0), moved(0, -80)];
    let scrolled = [
        fine(0, -3, 0, 0),
        fine(0, -117, 0, -1),
        fine(120, 0, 1, 0),
        fine(0, 240, 0, 2),
    ];
    assert_eq!(run(&mut e, &page), scrolled);
    assert!(run(&mut e, &[moved(0, 0)]).is_empty());
    // Not a click, and the next one begins anew.
    assert!(run(&mut e, &[button(SIDE, false)]).is_empty() && !e.holds_movement());
    assert!(run(&mut e, &[button(SIDE, true), moved(9, 9)]).is_empty());
    assert_eq!(run(&mut e, &[button(SIDE, false)]), [down(SIDE), up(SIDE)]);
    assert!(run(&mut e, &[moved(500, 500)]).is_empty());
}

/// Older programs know only whole steps. They get as many, whichever way and however slowly.
#[test]
fn whole_steps_are_the_sum_of_the_fine_ones() {
    let mut e = engine(vec![(SIDE, DRAG)], vec![]);
    run(&mut e, &[button(SIDE, true), moved(0, 10)]);
    let (mut fine, mut steps) = (-30, 0);
    for y in [1; 100]
        .into_iter()
        .chain([-7; 60])
        .chain([i32::MAX, i32::MIN])
    {
        for effect in run(&mut e, &[moved(0, y)]) {
            let Effect::FineScroll { y, steps_y, .. } = effect else {
                panic!("{effect:?}")
            };
            (fine, steps) = (fine + y, steps + steps_y);
            assert!((fine - steps * 120).abs() < 120, "{fine} {steps}");
        }
    }
}

#[test]
fn a_fast_mouse_can_be_clicked_too() {
    let profile = profile("p", dpi(&[3200], 400), vec![(SIDE, DRAG)], vec![]);
    let mut e = Engine::new(&mouse(), config(vec![profile], vec![])).unwrap();
    assert!(run(&mut e, &[button(SIDE, true), moved(0, 31)]).is_empty());
    assert_eq!(run(&mut e, &[moved(0, 1)]), [fine(0, -3, 0, 0)]);
}

/// With what the button does out of the box, whatever that is.
#[test]
fn the_click_of_a_button_that_scrolls() {
    let mut all = profile("one", dpi(&[800, 1600], 400), vec![], vec![]);
    for name in ["dpi_up", "dpi_shift", "tilt_left"] {
        all.buttons.insert(ButtonId::Named(name.into()), DRAG);
    }
    let mut mouse = dpi_mouse();
    let can = mouse.capabilities.buttons.as_mut().unwrap();
    can.remappable = all.buttons.keys().cloned().collect();
    let mut e = Engine::new(&mouse, config(vec![all], vec![])).unwrap();
    let mut click = |name: &str| {
        let button = ButtonId::Named(name.into());
        let event = |down| {
            let button = button.clone();
            Event::Button(ButtonEvent { button, down })
        };
        (run(&mut e, &[event(true), event(false)]), e.dpi())
    };
    assert_eq!(click("dpi_up"), (vec![], Some(1600)));
    // Slow only while it is held, so a click of it is nothing.
    assert_eq!(click("dpi_shift"), (vec![], Some(1600)));
    assert_eq!(click("tilt_left").0, [Effect::Scroll { x: -1, y: 0 }]);
    assert_eq!(e.next_deadline(), None);
}

#[test]
fn two_buttons_that_scroll() {
    let mut e = engine(vec![(SIDE, DRAG), (EXTRA, DRAG)], vec![]);
    run(&mut e, &[button(SIDE, true), button(EXTRA, true)]);
    assert_eq!(run(&mut e, &[button(SIDE, false)]), [down(SIDE), up(SIDE)]);
    assert!(e.holds_movement(), "the other one is still down");
    run(&mut e, &[moved(0, 50), button(SIDE, true)]);
    assert_eq!(run(&mut e, &[moved(0, 1)]).len(), 1);
    assert!(run(&mut e, &[button(EXTRA, false)]).is_empty() && e.holds_movement());
    assert!(run(&mut e, &[button(SIDE, false)]).is_empty() && !e.holds_movement());
}

/// The mouse gets its movement back on each of them.
#[test]
fn every_end_of_scrolling() {
    let ends = [
        button(SIDE, false),
        Event::ReleaseAll,
        Event::Lock(true),
        Event::EndScrolling,
    ];
    for end in ends {
        for moves in [0, 50] {
            let mut e = engine(vec![(SIDE, DRAG)], vec![]);
            run(&mut e, &[button(SIDE, true), moved(0, moves)]);
            let effects = run(&mut e, std::slice::from_ref(&end));
            assert!(!e.holds_movement(), "{end:?}");
            let is_click = moves == 0 && end == button(SIDE, false);
            assert_eq!(effects.len(), if is_click { 2 } else { 0 }, "{end:?}");
            assert!(run(&mut e, &[moved(0, 50), button(SIDE, false)]).is_empty());
            run(&mut e, &[button(SIDE, true)]);
            assert!(e.holds_movement(), "again with the next press");
        }
    }
}

/// Like everything else that is held, until the button goes up.
#[test]
fn what_does_not_end_scrolling() {
    let other = || profile("other", None, vec![], vec![]);
    let first = profile("first", None, vec![(SIDE, DRAG)], vec![]);
    let both = config(vec![first, other()], vec![]);
    let mut e = Engine::new(&mouse(), both).unwrap();
    run(
        &mut e,
        &[button(SIDE, true), select("other"), Event::StopMacros],
    );
    e.set_config(config(vec![other()], vec![]), ms(0)).unwrap();
    run(&mut e, &[Event::Listen(true)]);
    assert_eq!(run(&mut e, &[moved(0, 40)]), [fine(0, -120, 0, -1)]);
    assert!(run(&mut e, &[button(SIDE, false)]).is_empty() && !e.holds_movement());
    // Now it only tells, and the movement is nobody's.
    assert_eq!(run(&mut e, &[button(SIDE, true)]), [heard(SIDE, true)]);
    assert!(!e.holds_movement());
    // A mouse button works on a locked screen, and so does this.
    let mut e = engine(vec![(SIDE, DRAG)], vec![]);
    run(&mut e, &[Event::Lock(true), button(SIDE, true)]);
    assert_eq!(run(&mut e, &[moved(0, 40)]), [fine(0, -120, 0, -1)]);
}

/// Told, and nothing is taken away from it.
#[test]
fn a_button_that_scrolls_is_told_while_watched() {
    let mut e = engine(vec![(SIDE, DRAG)], vec![]);
    let click = [Event::Watch(true), button(SIDE, true), button(SIDE, false)];
    let told = [
        pressed(SIDE, true),
        pressed(SIDE, false),
        down(SIDE),
        up(SIDE),
    ];
    assert_eq!(run(&mut e, &click), told);
}

#[test]
fn the_lights_follow_the_profile_where_the_mouse_can_do_them() {
    let lit = |effect| {
        Some(Lighting {
            effect,
            brightness: 80,
            idle_off_s: 0,
        })
    };
    let with = |id: &str, lighting| Profile {
        lighting,
        ..profile(id, None, vec![(SIDE, key(A, &[]))], vec![])
    };
    let red = lit(LightEffect::Static {
        color: Rgb { r: 255, g: 0, b: 0 },
    });
    let wave = lit(LightEffect::Wave {
        period_ms: 3000,
        reverse: false,
    });
    let all = config(
        vec![
            with("own", None),
            with("red", red.clone()),
            with("wave", wave),
        ],
        vec![],
    );
    let mut can = mouse();
    can.capabilities.lights = Some(Setting {
        values: Lights {
            effects: [LightKind::Static].into(),
            each: vec![],
            idle_off_from_s: None,
        },
        lifetime: Lifetime::Temporary,
    });
    for (mouse, reds) in [(can, red), (mouse(), None)] {
        let mut e = Engine::new(&mouse, all.clone()).unwrap();
        for (id, wanted) in [
            ("red", &reds),
            ("wave", &None),
            ("red", &reds),
            ("own", &None),
        ] {
            run(&mut e, &[select(id)]);
            assert_eq!(e.lighting(), wanted.as_ref(), "{id}");
            // The rest of the profile works.
            assert_eq!(run(&mut e, &[button(SIDE, true)]), [down(A)]);
            run(&mut e, &[button(SIDE, false)]);
        }
    }
}

/// What would be typed into the password field, or start something nobody sees.
#[test]
fn a_locked_screen_gets_no_keys() {
    let one = a_macro(
        "one",
        MacroMode::Toggle,
        vec![MacroStep::KeyDown { key: B }],
    );
    let launch = Action::Launch {
        program: "calculator".into(),
        args: vec![],
    };
    let right = Action::Mouse {
        button: MouseButton::Right,
    };
    let layer = vec![
        (SIDE, key(A, &[CTRL])),
        (EXTRA, play("one")),
        (SIXTH, launch),
        (0x116, right),
    ];
    let p = profile("one", None, layer, vec![]);
    let mut e = Engine::new(&mouse(), config(vec![p], vec![one])).unwrap();
    run(&mut e, &[button(SIDE, true), button(EXTRA, true)]);
    let released = run(&mut e, &[Event::Lock(true)]);
    assert_eq!(released, [up(B), up(A), up(CTRL)]);
    assert!(!e.is_looping());
    let let_go = [button(SIDE, false), button(EXTRA, false)];
    assert!(run(&mut e, &let_go).is_empty());
    for code in [SIDE, EXTRA, SIXTH] {
        assert!(run(&mut e, &[button(code, true), button(code, false)]).is_empty());
    }
    // One can still use the mouse. The middle button is stock and arrives on some mice.
    for (code, does) in [(0x116, RIGHT), (BTN_MIDDLE, BTN_MIDDLE)] {
        let click = [button(code, true), button(code, false)];
        assert_eq!(run(&mut e, &click), [down(does), up(does)]);
    }
    run(&mut e, &[Event::Lock(false)]);
    let click = [button(SIDE, true), button(SIDE, false)];
    assert_eq!(run(&mut e, &click), [down(CTRL), down(A), up(A), up(CTRL)]);
}
