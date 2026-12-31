//! The Logitech driver against the simulated mouse: buttons that are down while something else
//! happens. What counts is what the user's programs believe at the end.
use crate::common::*;
use ratonera_input::InputEvent;
use ratonera_model::{BTN_EXTRA, BTN_RIGHT, BTN_SIDE};
use ratonera_proto::hidpp::HidppMouse;
use ratonera_proto::{Desired, NativeEvent, NativeMouse};
use ratonera_sim::hidpp::{Action, Fault, Model, Setup};
use std::collections::BTreeSet;

/// Each with a kernel that says which buttons are down and with one that does not.
fn each_unknown() -> impl Iterator<Item = (String, Setup)> {
    let all = Setup::each().into_iter();
    all.filter(|(_, s)| s.model.table_readable_onboard)
        .flat_map(|(name, setup)| {
            [true, false].map(|kernel_tells| {
                let setup = Setup {
                    kernel_tells,
                    ..setup.clone()
                };
                (format!("{name}, kernel tells: {kernel_tells}"), setup)
            })
        })
}

fn talking_kernel() -> Setup {
    Setup {
        kernel_tells: true,
        ..Setup::default()
    }
}

fn click_is_ours(b: &Bench, m: &mut HidppMouse, id: &str) {
    assert_eq!(b.press(m, id, true), [button(id, true)]);
    assert_eq!(b.press(m, id, false), [button(id, false)]);
}

#[test]
fn held_while_we_take_over() {
    for (name, setup) in each_unknown() {
        println!("{name}");
        let b = Bench::new(&g502(), setup);
        let mut m = b.open().unwrap();
        b.sim.act(Action::press("right"));
        b.sim.act(Action::press("back"));
        m.take_over(handle(&["right", "back"])).unwrap();
        assert_eq!(b.events(&mut m, 2 * S), []);
        // The mouse pressed them, so the mouse releases them.
        assert_eq!(b.press(&mut m, "right", false), []);
        assert_eq!(b.sim.pressed(), BTreeSet::from([BTN_SIDE]));
        click_is_ours(&b, &mut m, "right");
        assert_eq!(b.press(&mut m, "back", false), []);
        assert_eq!(still_down(&b.received()), BTreeSet::new());
        click_is_ours(&b, &mut m, "back");
        assert_eq!(b.received(), []);
        b.finish();
    }
}

/// The table may be lost, so for a moment the mouse clicks by itself.
#[test]
fn held_while_the_mouse_comes_back() {
    for (name, setup) in each_unknown() {
        for (down, up) in [
            (Action::Sleep, Action::Wake),
            (Action::SwitchOff, Action::SwitchOn),
        ] {
            for after in [0, 50, 100, 150, 300] {
                println!("{name}, {down:?}, pressed after {after} ms");
                let b = Bench::new(&g502(), setup.clone());
                let mut m = b.taken(handle(&["right"]));
                b.sim.act(down.clone());
                b.events(&mut m, 10 * S);
                b.sim.act(up.clone());
                b.events(&mut m, after * MS);
                b.sim.act(Action::press("right"));
                b.events(&mut m, 3 * S);
                b.press(&mut m, "right", false);
                assert_eq!(still_down(&b.received()), BTreeSet::new());
                click_is_ours(&b, &mut m, "right");
                assert_eq!(b.received(), []);
                b.finish();
            }
        }
    }
}

/// Without the kernel, an ordinary button is silenced only once the mouse has said which buttons
/// are down, which it does with the next press or release of any. What that costs: if a reassigned
/// button is the first one, that press still does what it does in the mouse.
#[test]
fn when_the_kernel_does_not_tell() {
    for (name, setup) in each_unknown().filter(|(_, s)| !s.kernel_tells) {
        println!("{name}");
        let b = Bench::new(&g502(), setup.clone());
        let mut m = b.taken(handle(&["back", "forward"]));
        for id in ["back", "forward"] {
            if !setup.model.spy_tells_at_once && id == "back" {
                b.press(&mut m, id, true);
                assert_eq!(b.press(&mut m, id, false), []);
                let click = [true, false].map(|down| InputEvent::key(BTN_SIDE, down));
                assert_eq!(b.received(), click, "exactly one, and the right one");
            }
            click_is_ours(&b, &mut m, id);
            assert_eq!(b.received(), []);
        }
        b.finish();

        // Any other click will do.
        let b = Bench::new(&g502(), setup.clone());
        let mut m = b.taken(handle(&["back", "forward"]));
        b.press(&mut m, "left", true);
        b.press(&mut m, "left", false);
        b.received();
        click_is_ours(&b, &mut m, "back");
        assert_eq!(b.received(), []);

        // If the mouse still has our table after sleeping, nothing was given back meanwhile.
        if setup.unknowns.sleep_keeps_table {
            b.sim.act(Action::Sleep);
            b.events(&mut m, S);
            b.sim.act(Action::Wake);
            b.events(&mut m, S);
            click_is_ours(&b, &mut m, "back");
            assert_eq!(b.received(), []);
        }
        b.finish();

        // Linux never sees this one, so it cannot be stuck there and is ours at once.
        let b = Bench::new(&g502(), setup);
        let mut m = b.taken(handle(&["back"]));
        click_is_ours(&b, &mut m, "dpi_up");
        b.finish();
    }
}

/// What remains wrong as long as Linux does not tell, stated here so that nobody is surprised. The
/// numbers are those of the simulator, which takes as long as the real mouse (P4); whether a release
/// gets lost at all is not known yet (T8).
#[test]
fn the_known_limits_when_linux_does_not_tell() {
    // The second press comes while the report about the first one is on its way to us, and our new
    // table reaches the mouse before we hear of it, so its release gets lost.
    for (setup, bad) in [(Setup::default(), 1..9), (talking_kernel(), 0..0)] {
        for gap in 0..20 {
            let b = Bench::new(&g502(), setup.clone());
            let mut m = b.taken(handle(&["back"]));
            b.sim.act(Action::press("right"));
            b.events(&mut m, gap * MS);
            b.press(&mut m, "back", true);
            b.press(&mut m, "back", false);
            b.press(&mut m, "right", false);
            let stuck = b.sim.pressed().contains(&BTN_SIDE);
            assert_eq!(stuck, bad.contains(&gap), "{gap} ms, {bad:?}");
            b.finish();
        }
    }
    // Two are down when the reports start, and one of them is a button that Linux never sees. When
    // the other goes up, it looks like a press of this one.
    for (setup, expected) in [
        (Setup::default(), vec![button("dpi_up", true)]),
        (talking_kernel(), vec![]),
    ] {
        let b = Bench::new(&g502(), setup);
        let mut m = b.open().unwrap();
        b.sim.act(Action::press("right"));
        b.sim.act(Action::press("dpi_up"));
        m.take_over(handle(&["back"])).unwrap();
        assert_eq!(b.press(&mut m, "right", false), expected);
        assert_eq!(b.press(&mut m, "dpi_up", false).len(), expected.len());
        b.finish();
    }
}

/// After a crash with two reassigned buttons down, nobody is left who knows: the mouse tells only
/// about changes, and Linux never heard of them. Letting go of one then says exactly the same as a
/// first press of the other, and that one must work. If the mouse tells the state when the reports
/// start (test T2), there is nothing to guess.
#[test]
fn the_known_limit_after_a_crash_with_two_buttons_down() {
    let guessed = vec![button("forward", true)];
    let tells = Model {
        spy_tells_at_once: true,
        ..Model::default()
    };
    for (model, expected) in [(Model::default(), guessed), (tells, vec![])] {
        let setup = Setup {
            model,
            ..talking_kernel()
        };
        let b = Bench::new(&g502(), setup);
        let mut m = b.taken(handle(&["back", "forward"]));
        b.press(&mut m, "back", true);
        b.press(&mut m, "forward", true);
        drop(m);
        let mut m = b.taken(handle(&["back", "forward"]));
        assert_eq!(b.press(&mut m, "back", false), expected);
        // With one of them down there is no doubt.
        assert_eq!(b.press(&mut m, "forward", false).len(), expected.len());
        click_is_ours(&b, &mut m, "back");
        b.finish();
    }
}

/// Linux is asked only about mouse buttons, so nobody says that this one is down.
#[test]
fn a_button_that_acts_as_a_key() {
    const KEY_F13: u16 = 183;
    let mut spec = g502();
    let forward = spec.buttons.iter_mut().find(|b| b.id == "forward".into());
    let forward = forward.unwrap();
    (forward.native, forward.linux_code) = (None, Some(KEY_F13));
    for (name, setup) in each_unknown() {
        println!("{name}");
        let b = Bench::new(&spec, setup);
        let mut m = b.open().unwrap();
        b.sim.act(Action::press("forward"));
        assert_eq!(b.sim.pressed(), BTreeSet::from([KEY_F13]));
        m.take_over(handle(&["forward"])).unwrap();
        b.press(&mut m, "forward", false);
        assert_eq!(b.sim.pressed(), BTreeSet::new());
        click_is_ours(&b, &mut m, "forward");
        b.finish();
    }
}

/// The first thing the mouse says can be that a button went up while another stays down.
#[test]
fn letting_go_of_one_button_does_not_press_another() {
    // Nobody but the mouse knows about `dpi_up`, so it is silent from the start. Without the
    // kernel its press cannot be told from a release of `right`.
    for (setup, other) in [
        (talking_kernel(), "forward"),
        (talking_kernel(), "dpi_up"),
        (Setup::default(), "forward"),
    ] {
        println!("{other}, kernel tells: {}", setup.kernel_tells);
        let b = Bench::new(&g502(), setup);
        let mut m = b.taken(handle(&["forward"]));
        b.sim.act(Action::SwitchOff);
        b.events(&mut m, S);
        b.sim.act(Action::SwitchOn);
        b.sim.act(Action::press("right"));
        b.sim.act(Action::press(other));
        assert_eq!(b.events(&mut m, 5 * S), [NativeEvent::Online]);
        assert_eq!(b.press(&mut m, "right", false), []);
        assert_eq!(b.press(&mut m, other, false), []);
        assert_eq!(still_down(&b.received()), BTreeSet::new());
        click_is_ours(&b, &mut m, other);
        b.finish();
    }
}

/// With a button already down, the first press that we hear of shows both.
#[test]
fn pressed_while_another_was_already_down() {
    for (kernel_tells, held, code) in [
        (true, "right", Some(BTN_RIGHT)),
        (false, "right", Some(BTN_RIGHT)),
        // The kernel knows nothing about this one, and nobody can tell which came first.
        (true, "dpi_up", None),
    ] {
        let setup = Setup {
            kernel_tells,
            ..Setup::default()
        };
        let b = Bench::new(&g502(), setup);
        let mut m = b.open().unwrap();
        b.sim.act(Action::press(held));
        m.take_over(handle(&["forward"])).unwrap();
        assert_eq!(b.sim.pressed().into_iter().next(), code);
        let known = kernel_tells && code.is_some();
        let expected = if known {
            vec![button("forward", true)]
        } else {
            vec![]
        };
        assert_eq!(b.press(&mut m, "forward", true), expected);
        let up = b.press(&mut m, "forward", false);
        assert_eq!(up.len(), expected.len());
        assert_eq!(b.press(&mut m, held, false), []);
        click_is_ours(&b, &mut m, "forward");
        assert!(!b.sim.pressed().contains(&BTN_EXTRA));
        b.finish();
    }
}

/// G HUB and OpenLogi do this when they quit. For a second nobody would hear the release.
#[test]
fn another_program_stops_the_button_reports() {
    let b = Bench::new(&g502(), Setup::default());
    let mut m = b.in_use(handle(&["back"]));
    assert_eq!(b.press(&mut m, "back", true), [button("back", true)]);
    b.sim.act(Action::Foreign {
        feature: 0x8110,
        function: 2,
        params: vec![],
        software: 1,
    });
    let events = b.events(&mut m, 100 * MS);
    assert_eq!(events, [button("back", false), NativeEvent::Interfered]);
    assert_eq!(b.press(&mut m, "back", false), []);
    assert_eq!(b.events(&mut m, 600 * S), []);
    click_is_ours(&b, &mut m, "back");
    b.finish();
}

/// A click can start a macro that repeats, and only `Offline` stops it when the mouse is gone.
#[test]
fn a_whole_click_before_it_was_set_up_and_lost_again() {
    for watch in [false, true] {
        let b = Bench::new(&g502(), Setup::default());
        let wish = |watch| Desired {
            dpi: Some(3200),
            watch,
            ..handle(&["back"])
        };
        let mut m = b.in_use(wish(false));
        b.sim.act(Action::Sleep);
        assert_eq!(b.events(&mut m, S), [NativeEvent::Offline]);
        b.sim.fault(0x2201, 2, 0, 1, Fault::RequestLost);
        b.sim.act(Action::Wake);
        assert_eq!(b.events(&mut m, 500 * MS), []);
        click_is_ours(&b, &mut m, "back");
        m.set_desired(wish(watch));
        b.sim.act(Action::SwitchOff);
        assert_eq!(b.events(&mut m, 60 * S), [NativeEvent::Offline]);
        b.finish();
    }
}
