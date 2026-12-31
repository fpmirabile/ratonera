use crate::common::*;
use ratonera_engine::{Effect, Engine, Event};
use ratonera_model::clock::Time;
use ratonera_model::*;

const A: u16 = 30;
const B: u16 = 48;
const SIDE: u16 = BTN_SIDE;
const EXTRA: u16 = BTN_EXTRA;

use MacroStep::{Delay, KeyDown, KeyUp, MouseDown, MouseUp};

fn settings(mode: MacroMode, steps: Vec<MacroStep>) -> Config {
    let base = vec![(SIDE, play("m")), (EXTRA, play("m"))];
    let one = profile("one", None, base, vec![]);
    let two = profile("two", None, vec![(EXTRA, play("m"))], vec![]);
    config(vec![one, two], vec![a_macro("m", mode, steps)])
}

fn engine(mode: MacroMode, steps: Vec<MacroStep>) -> Engine {
    Engine::new(&mouse(), settings(mode, steps)).unwrap()
}

/// Wakes exactly when asked, until `end`, and notes the milliseconds.
fn play_until(e: &mut Engine, end: u64) -> Vec<(u64, Effect)> {
    let mut out = vec![];
    while let Some(at) = e.next_deadline().filter(|at| *at <= ms(end)) {
        let effects = e.tick(at);
        out.extend(effects.into_iter().map(|x| (at.as_millis() as u64, x)));
    }
    out
}

fn tap_a() -> Vec<MacroStep> {
    vec![KeyDown { key: A }, Delay { ms: 20 }, KeyUp { key: A }]
}

fn at(n: u64) -> Time {
    ms(n)
}

#[test]
fn once_plays_to_the_end_and_ignores_a_second_press() {
    let mut e = engine(MacroMode::Once, tap_a());
    assert_eq!(e.handle(button(SIDE, true), at(0)), [down(A)]);
    assert!(e.handle(button(SIDE, false), at(1)).is_empty());
    assert!(e.handle(button(SIDE, true), at(2)).is_empty());
    assert_eq!(play_until(&mut e, 1000), [(20, up(A))]);
    assert_eq!(e.next_deadline(), None);
    e.handle(button(SIDE, false), at(1001));
    assert_eq!(e.handle(button(SIDE, true), at(1002)), [down(A)]);
}

#[test]
fn while_held_loops_and_lets_go_on_release() {
    let mut steps = tap_a();
    steps.push(Delay { ms: 30 });
    let mut e = engine(MacroMode::WhileHeld, steps);
    assert_eq!(e.handle(button(SIDE, true), at(0)), [down(A)]);
    assert_eq!(
        play_until(&mut e, 110),
        [(20, up(A)), (50, down(A)), (70, up(A)), (100, down(A))]
    );
    // A second button with the same macro joins in, and it takes both to stop.
    assert!(e.handle(button(EXTRA, true), at(111)).is_empty());
    assert!(e.handle(button(SIDE, false), at(112)).is_empty());
    assert_eq!(e.handle(button(EXTRA, false), at(113)), [up(A)]);
    assert_eq!(e.next_deadline(), None);
}

#[test]
fn toggle_stops_with_the_next_press() {
    let mut e = engine(MacroMode::Toggle, tap_a());
    e.handle(button(SIDE, true), at(0));
    assert!(e.handle(button(SIDE, false), at(1)).is_empty());
    assert_eq!(play_until(&mut e, 24), [(20, up(A)), (24, down(A))]);
    assert_eq!(e.handle(button(SIDE, true), at(25)), [up(A)]);
    assert_eq!(e.next_deadline(), None);
}

#[test]
fn a_number_of_times_and_then_it_is_over() {
    // The delay before the first step counts in every round, and not after the last one.
    let steps = [vec![Delay { ms: 100 }], tap_a()].concat();
    let mut e = engine(MacroMode::Times(3), steps.clone());
    assert!(e.handle(button(SIDE, true), at(0)).is_empty());
    assert!(e.is_looping());
    assert!(e.handle(button(SIDE, false), at(1)).is_empty());
    let rounds = [100, 224, 348];
    let wanted = rounds.map(|t| [(t, down(A)), (t + 20, up(A))]).concat();
    assert_eq!(play_until(&mut e, 5000), wanted);
    assert_eq!((e.next_deadline(), e.is_looping()), (None, false));
    let mut e = engine(MacroMode::Times(1), steps);
    e.handle(button(SIDE, true), at(0));
    assert_eq!(play_until(&mut e, 121), wanted[..2]);
    e.tick(at(124));
    assert_eq!(e.next_deadline(), None);
}

#[test]
fn a_number_of_times_ends_sooner_with_another_press() {
    let mut e = engine(MacroMode::Times(1000), tap_a());
    e.handle(button(SIDE, true), at(0));
    e.handle(button(SIDE, false), at(1));
    // Of any button that plays it.
    assert_eq!(e.handle(button(EXTRA, true), at(2)), [up(A)]);
    assert_eq!(e.next_deadline(), None);
    // And the next one begins anew.
    assert_eq!(e.handle(button(SIDE, true), at(3)), [down(A)]);
}

#[test]
fn all_macros_stop_and_buttons_hold_on() {
    let base = vec![
        (SIDE, play("once")),
        (EXTRA, play("held")),
        (BTN_RIGHT, key(B, &[])),
    ];
    let macros = vec![
        a_macro("once", MacroMode::Once, tap_a()),
        a_macro("held", MacroMode::WhileHeld, tap_a()),
    ];
    let c = config(vec![profile("one", None, base, vec![])], macros);
    let mut e = Engine::new(&mouse(), c).unwrap();
    for b in [SIDE, EXTRA, BTN_RIGHT] {
        e.handle(button(b, true), at(0));
    }
    assert_eq!(e.handle(Event::StopMacros, at(1)), [up(A)]);
    assert_eq!(e.next_deadline(), None);
    assert_eq!(e.handle(Event::StopMacros, at(2)), []);
    assert_eq!(e.handle(button(BTN_RIGHT, false), at(3)), [up(B)]);
    // The one that was held has nothing more to say: another button plays the same macro now.
    e.handle(button(SIDE, false), at(4));
    assert_eq!(e.handle(button(SIDE, true), at(5)), [down(A)]);
    assert_eq!(e.handle(button(EXTRA, false), at(6)), []);
}

#[test]
fn a_profile_change_stops_loops_but_not_once() {
    let changed = Effect::ProfileChanged("two".into());
    for mode in [MacroMode::Toggle, MacroMode::WhileHeld, MacroMode::Times(9)] {
        let mut e = engine(mode, tap_a());
        e.handle(button(SIDE, true), at(0));
        let effects = e.handle(select("two"), at(1));
        assert_eq!(effects, [up(A), changed.clone()]);
        assert_eq!(e.next_deadline(), None);
        // The button from before the change does not keep the new run alive.
        assert_eq!(e.handle(button(EXTRA, true), at(2)), [down(A)]);
        let released = e.handle(button(EXTRA, false), at(3));
        let expected = match mode {
            MacroMode::WhileHeld => vec![up(A)],
            _ => vec![],
        };
        assert_eq!(released, expected);
    }
    let mut e = engine(MacroMode::Once, tap_a());
    e.handle(button(SIDE, true), at(0));
    assert_eq!(e.handle(select("two"), at(1)), [changed]);
    assert_eq!(play_until(&mut e, 1000), [(20, up(A))]);
}

#[test]
fn a_lost_mouse_stops_every_macro() {
    for mode in [MacroMode::Once, MacroMode::Toggle, MacroMode::WhileHeld] {
        let mut e = engine(mode, tap_a());
        e.handle(button(SIDE, true), at(0));
        assert_eq!(e.handle(Event::ReleaseAll, at(1)), [up(A)]);
        assert_eq!(e.next_deadline(), None);
    }
}

#[test]
fn keys_come_at_least_4_ms_apart_and_rounds_last_at_least_10() {
    let steps = vec![KeyDown { key: A }, KeyDown { key: B }];
    let mut e = engine(MacroMode::Toggle, steps);
    assert_eq!(e.handle(button(SIDE, true), at(0)), [down(A)]);
    // Nobody released them in the macro, so the end of the round does.
    assert_eq!(
        play_until(&mut e, 16),
        [(4, down(B)), (8, up(B)), (12, up(A)), (16, down(A))]
    );
    let wheel = MouseButton::ScrollDown;
    let steps = vec![MouseDown { button: wheel }, MouseUp { button: wheel }];
    let mut e = engine(MacroMode::Toggle, steps);
    let step = Effect::Scroll { x: 0, y: -1 };
    e.handle(button(SIDE, true), at(0));
    assert_eq!(
        play_until(&mut e, 20),
        [(10, step.clone()), (20, step.clone())]
    );
}

#[test]
fn catching_up_never_goes_below_4_ms() {
    let mut e = engine(
        MacroMode::Once,
        vec![KeyDown { key: A }, KeyDown { key: B }],
    );
    e.handle(button(SIDE, true), at(0));
    assert_eq!(e.tick(at(7)), [down(B)]); // was due at 4
    assert_eq!(e.next_deadline(), Some(at(11)));
}

#[test]
fn a_leading_delay_counts_in_every_round() {
    let mut steps = vec![Delay { ms: 100 }];
    steps.extend(tap_a());
    let mut e = engine(MacroMode::Toggle, steps);
    assert!(e.handle(button(SIDE, true), at(0)).is_empty());
    assert_eq!(
        play_until(&mut e, 250),
        [(100, down(A)), (120, up(A)), (224, down(A)), (244, up(A))]
    );
}

#[test]
fn small_delays_in_waking_up_do_not_add_up() {
    let mut steps = vec![];
    for _ in 0..50 {
        steps.extend(tap_a());
        steps.push(Delay { ms: 20 });
    }
    let mut e = engine(MacroMode::Once, steps);
    e.handle(button(SIDE, true), at(0));
    let mut last = at(0);
    while let Some(due) = e.next_deadline() {
        last = due + ms(1);
        e.tick(last);
    }
    // 100 waits of 20 ms, and only the last one is late.
    assert_eq!(last, at(2001));
}

#[test]
fn waking_up_very_late_keeps_order_and_gaps() {
    let steps = [tap_a(), vec![Delay { ms: 20 }], tap_a()].concat();
    let mut e = engine(MacroMode::Once, steps);
    e.handle(button(SIDE, true), at(0));
    assert_eq!(e.tick(at(60_000)), [up(A)]);
    assert_eq!(
        play_until(&mut e, 70_000),
        [(60_020, down(A)), (60_040, up(A))]
    );
}

#[test]
fn a_macro_and_a_button_share_a_key() {
    let base = vec![(SIDE, play("m")), (EXTRA, key(A, &[]))];
    let macros = vec![a_macro("m", MacroMode::Once, tap_a())];
    let c = config(vec![profile("one", None, base, vec![])], macros);
    let mut e = Engine::new(&mouse(), c).unwrap();
    assert_eq!(e.handle(button(EXTRA, true), at(0)), [down(A)]);
    assert!(e.handle(button(SIDE, true), at(1)).is_empty());
    assert!(play_until(&mut e, 1000).is_empty());
    assert_eq!(e.handle(button(EXTRA, false), at(1001)), [up(A)]);
}

#[test]
fn stopping_a_macro_does_not_release_what_a_button_holds() {
    let base = vec![(SIDE, play("m")), (EXTRA, key(A, &[]))];
    let steps = vec![KeyDown { key: A }, KeyUp { key: A }, Delay { ms: 500 }];
    let macros = vec![a_macro("m", MacroMode::Toggle, steps)];
    let c = config(vec![profile("one", None, base, vec![])], macros);
    let mut e = Engine::new(&mouse(), c).unwrap();
    e.handle(button(SIDE, true), at(0));
    e.handle(button(SIDE, false), at(50));
    assert_eq!(e.handle(button(EXTRA, true), at(100)), [down(A)]);
    assert_eq!(e.handle(button(SIDE, true), at(200)), []);
    assert_eq!(e.next_deadline(), None);
    assert_eq!(e.handle(button(EXTRA, false), at(300)), [up(A)]);
}

#[test]
fn delays_in_a_row_add_up() {
    // Releasing what is not pressed does nothing, so it does not separate two delays either.
    let steps = vec![
        KeyDown { key: A },
        Delay { ms: 100 },
        Delay { ms: 30 },
        KeyUp { key: B },
        Delay { ms: 20 },
        KeyUp { key: A },
    ];
    let mut e = engine(MacroMode::Once, steps);
    assert_eq!(e.handle(button(SIDE, true), at(0)), [down(A)]);
    assert_eq!(play_until(&mut e, 1000), [(150, up(A))]);
}

#[test]
fn a_stopped_macro_lets_go_in_reverse_order() {
    let steps = vec![KeyDown { key: A }, KeyDown { key: B }, Delay { ms: 500 }];
    let mut e = engine(MacroMode::WhileHeld, steps);
    assert_eq!(e.handle(button(SIDE, true), at(0)), [down(A)]);
    assert_eq!(play_until(&mut e, 10), [(4, down(B))]);
    assert_eq!(e.handle(button(SIDE, false), at(20)), [up(B), up(A)]);
}

#[test]
fn a_new_configuration_stops_loops_and_first_does_what_is_due() {
    for mode in [MacroMode::Toggle, MacroMode::WhileHeld, MacroMode::Times(9)] {
        let mut e = engine(mode, tap_a());
        e.handle(button(SIDE, true), at(0));
        let effects = e.set_config(settings(mode, tap_a()), at(1)).unwrap();
        assert_eq!(effects, [up(A)]);
        assert_eq!(e.next_deadline(), None);
    }
    let mut e = engine(MacroMode::Once, tap_a());
    e.handle(button(SIDE, true), at(0));
    let same = || settings(MacroMode::Once, tap_a());
    assert_eq!(e.set_config(same(), at(1)).unwrap(), []);
    assert_eq!(e.set_config(same(), at(25)).unwrap(), [up(A)]);
}

/// They are changed ten times a second while a hand drags.
#[test]
fn other_lights_stop_no_macro() {
    let mut e = engine(MacroMode::Toggle, tap_a());
    e.handle(button(SIDE, true), at(0));
    let mut lit = settings(MacroMode::Toggle, tap_a());
    lit.profiles[0].lighting = Some(Lighting {
        effect: LightEffect::Off,
        brightness: 60,
        idle_off_s: 0,
    });
    assert_eq!(e.set_config(lit.clone(), at(1)).unwrap(), []);
    assert!(e.is_looping());
    // Anything else besides them does.
    lit.profiles[0].lighting = None;
    lit.profiles[0].buttons.clear();
    assert_eq!(e.set_config(lit, at(2)).unwrap(), [up(A)]);
}

#[test]
fn only_a_macro_that_repeats_is_looping() {
    for (mode, looping) in [
        (MacroMode::Once, false),
        (MacroMode::Toggle, true),
        (MacroMode::WhileHeld, true),
    ] {
        let mut e = engine(mode, tap_a());
        assert!(!e.is_looping());
        e.handle(button(SIDE, true), at(0));
        assert_eq!(e.is_looping(), looping, "{mode:?}");
        e.handle(Event::ReleaseAll, at(1));
        assert!(!e.is_looping());
    }
}

#[test]
fn the_next_deadline_is_that_of_the_first_of_two_macros() {
    let slow = vec![KeyDown { key: B }, Delay { ms: 100 }, KeyUp { key: B }];
    let macros = vec![
        a_macro("slow", MacroMode::Once, slow),
        a_macro("m", MacroMode::Once, tap_a()),
    ];
    let base = vec![(SIDE, play("slow")), (EXTRA, play("m"))];
    let c = config(vec![profile("one", None, base, vec![])], macros);
    let mut e = Engine::new(&mouse(), c).unwrap();
    assert_eq!(e.handle(button(SIDE, true), at(0)), [down(B)]);
    assert_eq!(e.handle(button(EXTRA, true), at(1)), [down(A)]);
    assert_eq!(play_until(&mut e, 1000), [(21, up(A)), (100, up(B))]);
}

/// Pressing what the macro holds already, and releasing what it does not hold.
#[test]
fn steps_without_effect_are_left_out() {
    let base = vec![(SIDE, play("m")), (EXTRA, key(B, &[]))];
    let steps = vec![
        KeyDown { key: A },
        KeyDown { key: A },
        Delay { ms: 20 },
        KeyUp { key: A },
        KeyUp { key: B },
        Delay { ms: 100 },
        KeyDown { key: A },
    ];
    let macros = vec![a_macro("m", MacroMode::Once, steps)];
    let c = config(vec![profile("one", None, base, vec![])], macros);
    let mut e = Engine::new(&mouse(), c).unwrap();
    assert_eq!(e.handle(button(EXTRA, true), at(0)), [down(B)]);
    assert_eq!(e.handle(button(SIDE, true), at(0)), [down(A)]);
    assert_eq!(
        play_until(&mut e, 1000),
        [(20, up(A)), (120, down(A)), (124, up(A))]
    );
    assert_eq!(e.handle(button(EXTRA, false), at(1001)), [up(B)]);
}
