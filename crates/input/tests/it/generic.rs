//! The rules of agents/input.md, "The generic path".
use crate::common::*;
use ratonera_engine::{Effect, Engine, Event};
use ratonera_input::fake::{FakeMouse, FakeOutput, FakeSettings};
use ratonera_input::*;
use ratonera_model::clock::{Clock, Time};
use ratonera_model::*;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

const SIDE_IS_A: &[(u16, Action)] = &[(
    SIDE,
    Action::Key {
        key: A,
        modifiers: vec![],
    },
)];

fn changed(id: &str) -> Effect {
    Effect::ProfileChanged(id.into())
}

fn profile(id: &str) -> Event {
    Event::SelectProfile(id.into())
}

#[test]
fn a_mouse_without_changes_is_never_touched() {
    let desk = Desk::new();
    let mut m = desk.start(Config::default());
    assert!(m.is_idle());
    let click = [InputEvent::rel(REL_X, 3), down(SIDE)];
    desk.hand.script(ms(10), click.to_vec());
    desk.hand.script(ms(20), vec![up(SIDE)]);
    desk.run(&mut m, 30).unwrap();
    assert!(!desk.hand.is_grabbed());
    assert_eq!(desk.settings.copies(), 0);
    // Once each, from the real mouse.
    assert_eq!(desk.desktop.take(), [mouse(&click), mouse(&[up(SIDE)])]);
}

#[test]
fn what_we_do_not_handle_goes_on_unchanged_in_the_same_frame() {
    let desk = Desk::new();
    let mut m = desk.start(config(&[("one", SIDE_IS_A)], vec![]));
    let scan = |value| InputEvent {
        kind: EV_MSC,
        code: MSC_SCAN,
        value,
    };
    let wheels = [
        InputEvent::rel(REL_X, -4),
        InputEvent::rel(REL_WHEEL_HI_RES, 30),
        InputEvent::rel(REL_HWHEEL_HI_RES, -120),
        InputEvent::rel(REL_HWHEEL, -1),
        scan(0x90001),
        down(BTN_LEFT),
    ];
    desk.hand.script(ms(1), wheels.to_vec());
    // The handled button leaves, with its scan code; the rest of the frame stays together.
    let mixed = vec![
        scan(0x90002),
        down(BTN_RIGHT),
        scan(0x90004),
        down(SIDE),
        InputEvent::rel(REL_Y, 7),
    ];
    desk.hand.script(ms(2), mixed.clone());
    // What comes right before a handled button is not always its scan code.
    let raw = InputEvent {
        code: 0x03, // MSC_RAW
        ..scan(1)
    };
    desk.hand.script(ms(3), vec![raw, up(SIDE)]);
    assert!(desk.run(&mut m, 4).unwrap().is_empty());
    assert!(desk.hand.is_grabbed() && !m.is_idle());
    assert_eq!(desk.settings.copies(), 1);
    assert_eq!(
        desk.desktop.take(),
        [
            mouse(&wheels),
            mouse(&[mixed[0], mixed[1], mixed[4]]),
            keyboard(&[down(A)]),
            mouse(&[raw]),
            keyboard(&[up(A)]),
        ]
    );
}

#[test]
fn never_grabs_while_a_button_is_down() {
    let desk = Desk::new();
    desk.hand.script(ms(0), vec![down(BTN_LEFT)]);
    desk.hand.script(ms(10), vec![InputEvent::rel(REL_X, 1)]);
    desk.hand.script(ms(20), vec![down(SIDE)]);
    desk.hand.script(ms(30), vec![up(BTN_LEFT)]);
    desk.hand.script(ms(40), vec![up(SIDE)]);
    desk.hand.script(ms(50), vec![down(SIDE)]);
    let mut m = desk.start(config(&[("one", SIDE_IS_A)], vec![]));
    desk.run(&mut m, 35).unwrap();
    assert!(!desk.hand.is_grabbed());
    desk.run(&mut m, 45).unwrap();
    assert!(desk.hand.is_grabbed());
    assert_eq!(desk.desktop.take().len(), 5);
    desk.run(&mut m, 55).unwrap();
    assert_eq!(desk.desktop.take(), [keyboard(&[down(A)])]);
}

#[test]
fn a_drag_survives_the_profile_change_that_it_causes() {
    let desk = Desk::new();
    let two = &[(EXTRA, key(A)), (BTN_RIGHT, key(A))];
    let c = config(&[("one", SIDE_IS_A), ("two", two), ("three", &[])], vec![]);
    let mut m = desk.start(c);
    desk.hand.script(ms(10), vec![down(BTN_RIGHT)]);
    desk.hand.script(ms(20), vec![down(SIDE)]);
    desk.hand.script(ms(40), vec![up(BTN_RIGHT)]);
    desk.hand.script(ms(50), vec![up(SIDE)]);
    desk.run(&mut m, 30).unwrap();
    assert_eq!(m.handle(profile("two")).unwrap(), [changed("two")]);
    // Still grabbed after going on to a profile that needs nothing, because buttons are down.
    assert_eq!(m.handle(profile("three")).unwrap(), [changed("three")]);
    desk.run(&mut m, 45).unwrap();
    assert!(desk.hand.is_grabbed() && !m.is_idle());
    desk.run(&mut m, 60).unwrap();
    assert!(!desk.hand.is_grabbed() && m.is_idle());
    assert_eq!(
        desk.desktop.take(),
        [
            mouse(&[down(BTN_RIGHT)]),
            keyboard(&[down(A)]),
            mouse(&[up(BTN_RIGHT)]),
            keyboard(&[up(A)]),
        ]
    );
    // And back again.
    m.handle(profile("two")).unwrap();
    m.step(ms(61)).unwrap();
    assert!(desk.hand.is_grabbed());
    assert_eq!(desk.settings.copies(), 2);
}

#[test]
fn a_button_changes_the_profile_and_with_it_what_is_handled() {
    let desk = Desk::new();
    let one = &[(SIDE, select("two"))];
    let mut m = desk.start(config(&[("one", one), ("two", &[])], vec![]));
    desk.hand.script(ms(10), vec![down(SIDE)]);
    desk.hand.script(ms(20), vec![up(SIDE)]);
    desk.hand.script(ms(30), vec![down(SIDE)]);
    assert_eq!(desk.run(&mut m, 40).unwrap(), [changed("two")]);
    assert_eq!(m.engine().profile().id, "two".into());
    assert!(!desk.hand.is_grabbed());
    assert_eq!(desk.desktop.take(), [mouse(&[down(SIDE)])]);
}

#[test]
fn unplugging_releases_everything() {
    let desk = Desk::new();
    let mut m = desk.start(config(&[("one", SIDE_IS_A)], vec![]));
    desk.hand.script(ms(10), vec![down(BTN_RIGHT), down(SIDE)]);
    desk.run(&mut m, 20).unwrap();
    desk.desktop.take();
    desk.hand.unplug();
    assert!(matches!(m.step(ms(30)), Err(Error::Gone)));
    let ups = [keyboard(&[up(A)]), mouse(&[up(BTN_RIGHT)])];
    assert_eq!(desk.desktop.take(), ups);

    // Plugged in again, with the engine from before.
    let desk = Desk::new();
    let mut m = desk.start_with(m.stop());
    desk.hand.script(ms(1), vec![down(SIDE)]);
    desk.run(&mut m, 2).unwrap();
    assert_eq!(desk.desktop.take(), [keyboard(&[down(A)])]);
}

#[test]
fn a_crash_leaves_a_working_mouse_and_nothing_held() {
    let desk = Desk::new();
    let mut m = desk.start(config(&[("one", SIDE_IS_A)], vec![]));
    desk.hand.script(ms(10), vec![down(SIDE)]);
    desk.hand.script(ms(20), vec![up(SIDE)]);
    desk.hand.script(ms(30), vec![down(SIDE)]);
    desk.run(&mut m, 15).unwrap();
    drop(m);
    assert!(!desk.hand.is_grabbed());
    desk.clock.advance_to(ms(30));
    assert_eq!(desk.hand.open().next_frame(ms(30)).unwrap(), None);
    assert_eq!(
        desk.desktop.take(),
        [
            keyboard(&[down(A)]),
            keyboard(&[up(A)]),
            mouse(&[up(SIDE)]), // of a press that the desktop never saw: harmless
            mouse(&[down(SIDE)]),
        ]
    );
}

#[test]
fn release_all_covers_what_was_passed_on_and_late_releases_are_dropped() {
    let desk = Desk::new();
    let mut m = desk.start(config(&[("one", SIDE_IS_A)], vec![]));
    desk.hand.script(ms(10), vec![down(BTN_LEFT), down(SIDE)]);
    desk.hand.script(ms(30), vec![up(BTN_LEFT), up(SIDE)]);
    desk.hand.script(ms(40), vec![down(BTN_LEFT)]);
    desk.run(&mut m, 20).unwrap();
    desk.desktop.take();
    m.handle(Event::ReleaseAll).unwrap();
    let ups = [keyboard(&[up(A)]), mouse(&[up(BTN_LEFT)])];
    assert_eq!(desk.desktop.take(), ups);
    desk.run(&mut m, 50).unwrap();
    assert_eq!(desk.desktop.take(), [mouse(&[down(BTN_LEFT)])]);
}

#[test]
fn the_hand_and_the_engine_hold_the_same_button() {
    let right = Action::Mouse {
        button: MouseButton::Right,
    };
    let desk = Desk::new();
    let mut m = desk.start(config(&[("one", &[(SIDE, right)])], vec![]));
    desk.hand.script(ms(10), vec![down(SIDE)]);
    desk.hand.script(ms(20), vec![down(BTN_RIGHT)]);
    desk.hand.script(ms(30), vec![up(SIDE)]);
    desk.run(&mut m, 35).unwrap();
    assert_eq!(desk.desktop.take(), [mouse(&[down(BTN_RIGHT)])]);
    desk.hand.script(ms(40), vec![down(SIDE)]);
    desk.hand.script(ms(50), vec![up(BTN_RIGHT)]);
    desk.run(&mut m, 55).unwrap();
    assert!(desk.desktop.take().is_empty());
    desk.hand.script(ms(60), vec![up(SIDE)]);
    desk.run(&mut m, 65).unwrap();
    assert_eq!(desk.desktop.take(), [mouse(&[up(BTN_RIGHT)])]);
}

#[test]
fn macros_play_between_movements() {
    let steps = vec![
        MacroStep::KeyDown { key: A },
        MacroStep::Delay { ms: 20 },
        MacroStep::KeyUp { key: A },
    ];
    let m = Macro {
        id: "m".into(),
        name: "m".into(),
        mode: MacroMode::Once,
        steps,
    };
    let desk = Desk::new();
    let play = Action::Macro { id: "m".into() };
    let mut m = desk.start(config(&[("one", &[(SIDE, play)])], vec![m]));
    let moved = [InputEvent::rel(REL_X, 1)];
    desk.hand.script(ms(10), vec![down(SIDE)]);
    desk.hand.script(ms(25), moved.to_vec());
    desk.hand.script(ms(30), moved.to_vec());
    desk.run(&mut m, 100).unwrap();
    assert_eq!(
        desk.desktop.take(),
        [
            keyboard(&[down(A)]),
            mouse(&moved),
            keyboard(&[up(A)]),
            mouse(&moved),
        ]
    );
}

#[test]
fn wheel_actions_send_both_axes_and_the_rest_is_returned() {
    let desk = Desk::new();
    let mut out = FakeOutput::new(desk.desktop.clone());
    let launch = Effect::Launch {
        program: "true".into(),
        args: vec![],
    };
    let effects = vec![
        Effect::Scroll { x: -1, y: 0 },
        launch.clone(),
        Effect::Scroll { x: 0, y: 1 },
    ];
    assert_eq!(perform(effects, &mut out).unwrap(), [launch]);
    let frame = |a, b, n| mouse(&[InputEvent::rel(a, n), InputEvent::rel(b, n * 120)]);
    assert_eq!(
        desk.desktop.take(),
        [
            frame(REL_HWHEEL, REL_HWHEEL_HI_RES, -1),
            frame(REL_WHEEL, REL_WHEEL_HI_RES, 1)
        ]
    );
}

#[test]
fn parts_of_a_step_come_with_the_whole_ones_that_they_complete() {
    let desk = Desk::new();
    let mut out = FakeOutput::new(desk.desktop.clone());
    let fine = |x, y, steps_x, steps_y| Effect::FineScroll {
        x,
        y,
        steps_x,
        steps_y,
    };
    let effects = vec![fine(0, 40, 0, 0), fine(0, 0, 0, 0), fine(-30, 90, 0, 1)];
    assert_eq!(perform(effects, &mut out).unwrap(), []);
    let rel = InputEvent::rel;
    assert_eq!(
        desk.desktop.take(),
        [
            mouse(&[rel(REL_WHEEL_HI_RES, 40)]),
            mouse(&[
                rel(REL_WHEEL, 1),
                rel(REL_WHEEL_HI_RES, 90),
                rel(REL_HWHEEL_HI_RES, -30)
            ]),
        ]
    );
}

#[test]
fn a_bad_configuration_changes_nothing() {
    let desk = Desk::new();
    let mut m = desk.start(config(&[("one", SIDE_IS_A)], vec![]));
    let bad = config(&[("one", &[(BTN_LEFT, key(A))])], vec![]);
    assert!(matches!(m.set_config(bad), Err(Error::Config(_))));
    assert_eq!(m.engine().handled(), [ButtonId::Linux(SIDE)].into());
    // A good one that needs nothing gives the mouse back.
    m.step(ms(1)).unwrap();
    assert!(desk.hand.is_grabbed());
    m.set_config(Config::default()).unwrap();
    m.step(ms(2)).unwrap();
    assert!(!desk.hand.is_grabbed());
}

#[test]
fn two_mice_of_the_same_model_do_not_mix() {
    let first = Desk::new();
    let mut second = Desk::new();
    second.clock = first.clock.clone();
    second.hand = FakeMouse::new(info(), first.clock.clone(), second.desktop.clone());
    let mut a = first.start(config(&[("one", SIDE_IS_A)], vec![]));
    let mut b = second.start(config(&[("one", &[(SIDE, key(48))])], vec![]));
    for desk in [&first, &second] {
        desk.hand.script(ms(10), vec![down(SIDE)]);
    }
    // One thread for each in the real program; here they take turns.
    for t in 1..20 {
        a.step(ms(t)).unwrap();
        b.step(ms(t)).unwrap();
    }
    assert_eq!(first.desktop.take(), [keyboard(&[down(A)])]);
    assert_eq!(second.desktop.take(), [keyboard(&[down(48)])]);
    first.hand.unplug();
    assert!(a.step(ms(30)).is_err());
    assert_eq!(first.desktop.take(), [keyboard(&[up(A)])]);
    b.step(ms(30)).unwrap();
    assert!(second.desktop.take().is_empty() && second.hand.is_grabbed());
}

/// A source that another program has grabbed, and an output that stops working.
struct Broken<T>(T);

impl EventSource for Broken<fake::FakeSource> {
    fn info(&self) -> &SourceInfo {
        self.0.info()
    }
    fn next_frame(&mut self, deadline: Time) -> Result<Option<Frame>> {
        self.0.next_frame(deadline)
    }
    fn grab(&mut self) -> Result<()> {
        Err(Error::Refused("taken".into()))
    }
    fn ungrab(&mut self) -> Result<()> {
        self.0.ungrab()
    }
}

impl VirtualOutput for Broken<()> {
    fn emit(&mut self, _: OutputDevice, _: &[InputEvent]) -> Result<()> {
        Err(Error::Gone)
    }
}

#[test]
fn after_an_error_the_mouse_works_by_itself() {
    let desk = Desk::new();
    let engine = || {
        Engine::new(
            &info().mouse(None),
            config(&[("one", SIDE_IS_A), ("two", SIDE_IS_A)], vec![]),
        )
    };
    let mut m = GenericMouse::new(
        Box::new(Broken(desk.hand.open())),
        Box::new(FakeOutput::new(desk.desktop.clone())),
        Box::new(FakeSettings::default()),
        Arc::new(desk.clock.clone()),
        engine().unwrap(),
    );
    assert!(matches!(m.step(ms(1)), Err(Error::Refused(_))));
    m.step(ms(1)).unwrap(); // reported once
    m.handle(profile("two")).unwrap();
    assert!(m.step(ms(2)).is_err()); // tried again
    drop(m);

    let mut m = GenericMouse::new(
        Box::new(desk.hand.open()),
        Box::new(Broken(())),
        Box::new(FakeSettings::default()),
        Arc::new(desk.clock.clone()),
        engine().unwrap(),
    );
    let now = desk.clock.now();
    desk.hand.script(now + ms(1), vec![down(BTN_LEFT)]);
    desk.hand.script(now + ms(2), vec![up(BTN_LEFT)]);
    desk.hand.script(now + ms(3), vec![down(BTN_LEFT)]);
    assert!(m.step(now + ms(1)).is_err());
    assert!(!desk.hand.is_grabbed());
    m.step(now + ms(2)).unwrap();
    m.step(now + ms(3)).unwrap();
    let left = [mouse(&[up(BTN_LEFT)]), mouse(&[down(BTN_LEFT)])];
    assert_eq!(desk.desktop.take(), left);
}

#[test]
fn a_known_mouse_keeps_the_names_of_its_device_file() {
    let mut known = info();
    known.id.vendor = 0x046d;
    known.id.product = 0xc095;
    let mouse = known.mouse(device::find(&known.id));
    assert_eq!(mouse.name, "Logitech G502 X PLUS");
    let buttons = mouse.capabilities.buttons.unwrap();
    assert_eq!(buttons.path, Path::Generic);
    let names = ["right", "middle", "back", "forward"].map(ButtonId::from);
    assert_eq!(buttons.remappable, names);
}

#[test]
fn a_step_ends_when_it_gives_the_mouse_back() {
    let desk = Desk::new();
    let mut m = desk.start(config(&[("one", SIDE_IS_A), ("two", &[])], vec![]));
    m.step(ms(1)).unwrap();
    assert!(desk.hand.is_grabbed());
    m.handle(profile("two")).unwrap();
    // The caller looks for the next command only after the step, so it must not wait here.
    m.step(ms(1000)).unwrap();
    assert!(!desk.hand.is_grabbed());
    assert_eq!(desk.clock.now(), ms(1));
}

#[test]
fn a_mouse_that_cannot_be_taken_is_left_alone_until_something_changes() {
    let desk = Desk::new();
    let two = config(&[("one", SIDE_IS_A), ("two", SIDE_IS_A)], vec![]);
    let mut m = GenericMouse::new(
        Box::new(Broken(desk.hand.open())),
        Box::new(FakeOutput::new(desk.desktop.clone())),
        Box::new(FakeSettings::default()),
        Arc::new(desk.clock.clone()),
        Engine::new(&info().mouse(None), two).unwrap(),
    );
    assert!(!m.is_idle());
    assert!(matches!(m.step(ms(1)), Err(Error::Refused(_))));
    assert!(m.is_idle());
    m.handle(profile("two")).unwrap();
    assert!(!m.is_idle());
}

#[test]
fn a_button_with_a_code_that_no_keyboard_has_keeps_its_function() {
    // Neither a `BTN_*` code nor one that the virtual keyboard offers.
    const ODD: u16 = 0x247;
    let mut desk = Desk::new();
    let mut odd = info();
    odd.keys.insert(ODD);
    desk.hand = FakeMouse::new(odd.clone(), desk.clock.clone(), desk.desktop.clone());
    let mut c = config(&[("one", &[(SIDE, key(ODD))])], vec![]);
    c.profiles[0].shift_buttons = [(ButtonId::Linux(ODD), key(A))].into();
    let mut m = desk.start_with(Engine::new(&odd.mouse(None), c).unwrap());
    let press = |code, at| {
        desk.hand.script(ms(at), vec![down(code)]);
        desk.hand.script(ms(at + 1), vec![up(code)]);
    };
    press(ODD, 10);
    press(SIDE, 20);
    desk.run(&mut m, 30).unwrap();
    let click = [mouse(&[down(ODD)]), mouse(&[up(ODD)])];
    assert_eq!(desk.desktop.take(), [click.clone(), click].concat());
}

/// What is typed on a node that is a keyboard too arrives as it was typed, from the virtual
/// keyboard, whatever the buttons do.
#[test]
fn keys_of_a_mouse_go_on_through_the_virtual_keyboard() {
    let desk = Desk::with(mixed());
    let mut m = desk.start(config(&[("one", SIDE_IS_A)], vec![]));
    let scan = |value| InputEvent {
        kind: EV_MSC,
        code: MSC_SCAN,
        value,
    };
    let repeat = InputEvent {
        value: 2,
        ..down(48)
    };
    let moved = InputEvent::rel(REL_X, 1);
    desk.hand.script(ms(1), vec![scan(0x70005), down(48)]);
    desk.hand.script(ms(2), vec![repeat]);
    desk.hand.script(ms(3), vec![scan(0x70005), up(48)]);
    for (at, code) in [(4, POWER), (6, RARE)] {
        desk.hand.script(ms(at), vec![down(code)]);
        desk.hand.script(ms(at + 1), vec![up(code)]);
    }
    // All in one frame: movement, Ctrl, a click and the button that is reassigned.
    let all = [scan(1), down(29), moved, scan(2), down(BTN_LEFT)];
    desk.hand
        .script(ms(8), [&all[..], &[scan(3), down(SIDE)]].concat());
    desk.run(&mut m, 9).unwrap();
    assert!(desk.hand.is_grabbed());
    assert_eq!(
        desk.desktop.take(),
        [
            keyboard(&[scan(0x70005), down(48)]),
            keyboard(&[repeat]),
            keyboard(&[scan(0x70005), up(48)]),
            keyboard(&[down(POWER)]),
            keyboard(&[up(POWER)]),
            keyboard(&[down(RARE)]),
            keyboard(&[up(RARE)]),
            keyboard(&all[..2]),
            mouse(&all[2..]),
            keyboard(&[down(A)]),
        ]
    );
}

#[test]
fn no_key_of_a_mouse_stays_pressed() {
    let c = || config(&[("one", SIDE_IS_A), ("two", &[])], vec![]);
    // Not taken while a key is down, and not given back either.
    let desk = Desk::with(mixed());
    desk.hand.script(ms(0), vec![down(48)]);
    desk.hand.script(ms(10), vec![up(48)]);
    desk.hand.script(ms(20), vec![down(48)]);
    desk.hand.script(ms(30), vec![up(48)]);
    let mut m = desk.start(c());
    desk.run(&mut m, 5).unwrap();
    assert!(!desk.hand.is_grabbed());
    desk.run(&mut m, 25).unwrap();
    assert!(desk.hand.is_grabbed());
    m.handle(profile("two")).unwrap();
    desk.run(&mut m, 28).unwrap();
    assert!(desk.hand.is_grabbed());
    desk.desktop.take();
    desk.run(&mut m, 35).unwrap();
    assert!(!desk.hand.is_grabbed());
    assert_eq!(desk.desktop.take(), [keyboard(&[up(48)])]);

    // Unplugged, or everything released from outside.
    for unplug in [true, false] {
        let desk = Desk::with(mixed());
        let mut m = desk.start(c());
        desk.hand.script(ms(1), vec![down(RARE)]);
        desk.run(&mut m, 2).unwrap();
        desk.desktop.take();
        if unplug {
            desk.hand.unplug();
            assert!(matches!(m.step(ms(3)), Err(Error::Gone)));
        } else {
            m.handle(Event::ReleaseAll).unwrap();
        }
        assert_eq!(desk.desktop.take(), [keyboard(&[up(RARE)])]);
    }
}

/// The virtual keyboard can press a key only once, so it stays down until both let go.
#[test]
fn a_button_presses_a_key_that_is_held_on_the_mouse() {
    let desk = Desk::with(mixed());
    let mut m = desk.start(config(&[("one", SIDE_IS_A)], vec![]));
    for (at, event) in [(1, down(A)), (2, down(SIDE)), (3, up(A)), (4, down(A))] {
        desk.hand.script(ms(at), vec![event]);
    }
    desk.run(&mut m, 5).unwrap();
    assert_eq!(desk.desktop.take(), [keyboard(&[down(A)])]);
    desk.hand.script(ms(6), vec![up(SIDE)]);
    desk.run(&mut m, 7).unwrap();
    assert_eq!(desk.desktop.take(), []);
    desk.hand.script(ms(8), vec![up(A)]);
    desk.run(&mut m, 9).unwrap();
    assert_eq!(desk.desktop.take(), [keyboard(&[up(A)])]);
}

/// Validation refuses to reassign a key already. Even if it did not, a key would stay a key.
#[test]
fn a_key_of_a_mouse_is_never_taken_for_a_button() {
    let desk = Desk::with(mixed());
    let mut wrong = mixed().mouse(None);
    let buttons = wrong.capabilities.buttons.as_mut().unwrap();
    buttons.remappable.push(ButtonId::Linux(48));
    let c = config(&[("one", &[(SIDE, key(A)), (48, key(29))])], vec![]);
    let mut m = desk.start_with(Engine::new(&wrong, c).unwrap());
    desk.hand.script(ms(1), vec![down(48)]);
    desk.run(&mut m, 2).unwrap();
    assert!(desk.hand.is_grabbed());
    assert_eq!(desk.desktop.take(), [keyboard(&[down(48)])]);
}

#[test]
fn a_new_configuration_of_the_same_profile_is_used_at_once() {
    let desk = Desk::new();
    let mut m = desk.start(config(&[("one", SIDE_IS_A)], vec![]));
    m.step(ms(1)).unwrap();
    let other = config(&[("one", &[(EXTRA, key(A))])], vec![]);
    assert_eq!(m.set_config(other).unwrap(), []);
    desk.hand.script(ms(2), vec![down(SIDE)]);
    desk.hand.script(ms(3), vec![down(EXTRA)]);
    desk.run(&mut m, 4).unwrap();
    let expected = [mouse(&[down(SIDE)]), keyboard(&[down(A)])];
    assert_eq!(desk.desktop.take(), expected);
}

#[test]
fn a_macro_ends_after_the_mouse_was_given_back() {
    let steps = vec![
        MacroStep::KeyDown { key: A },
        MacroStep::Delay { ms: 500 },
        MacroStep::KeyUp { key: A },
    ];
    let once = Macro {
        id: "m".into(),
        name: "m".into(),
        mode: MacroMode::Once,
        steps,
    };
    let desk = Desk::new();
    let play = [(SIDE, Action::Macro { id: "m".into() })];
    let mut m = desk.start(config(&[("one", &play), ("two", &[])], vec![once]));
    desk.hand.script(ms(10), vec![down(SIDE)]);
    desk.hand.script(ms(20), vec![up(SIDE)]);
    desk.run(&mut m, 30).unwrap();
    m.handle(profile("two")).unwrap();
    m.step(ms(31)).unwrap();
    assert!(!desk.hand.is_grabbed() && !m.is_idle());
    assert_eq!(desk.desktop.take(), [keyboard(&[down(A)])]);
    desk.run(&mut m, 600).unwrap();
    assert_eq!(desk.desktop.take(), [keyboard(&[up(A)])]);
    assert!(m.is_idle());
}

#[test]
fn a_click_right_before_we_stop_is_not_lost() {
    let desk = Desk::new();
    let mut m = desk.start(config(&[("one", SIDE_IS_A)], vec![]));
    desk.run(&mut m, 5).unwrap();
    assert!(desk.hand.is_grabbed());
    desk.hand.script(ms(10), vec![down(BTN_LEFT)]);
    desk.hand.script(ms(11), vec![up(BTN_LEFT)]);
    desk.clock.advance_to(ms(12));
    m.stop();
    let click = [mouse(&[down(BTN_LEFT)]), mouse(&[up(BTN_LEFT)])];
    assert_eq!(desk.desktop.take(), click);
    assert!(!desk.hand.is_grabbed());
}

#[test]
fn what_waits_unread_is_sent_on_before_the_mouse_is_given_back() {
    let desk = Desk::new();
    let mut m = desk.start(config(&[("one", SIDE_IS_A), ("two", &[])], vec![]));
    m.step(ms(1)).unwrap();
    let moved = [InputEvent::rel(REL_X, 5)];
    desk.hand.script(ms(5), moved.to_vec());
    desk.clock.advance_to(ms(5));
    desk.hand.catch_up();
    m.handle(profile("two")).unwrap();
    m.step(ms(6)).unwrap();
    assert!(!desk.hand.is_grabbed());
    assert_eq!(desk.desktop.take(), [mouse(&moved)]);
}

/// The kernel repeats what is held on a node that is a keyboard too, buttons included.
#[test]
fn a_held_button_that_the_kernel_repeats_stays_held() {
    let desk = Desk::with(mixed());
    let mut m = desk.start(config(&[("one", SIDE_IS_A)], vec![]));
    let repeat = InputEvent {
        value: 2,
        ..down(SIDE)
    };
    desk.hand.script(ms(1), vec![down(SIDE)]);
    desk.hand.script(ms(2), vec![repeat]);
    desk.run(&mut m, 3).unwrap();
    assert_eq!(desk.desktop.take(), [keyboard(&[down(A)])]);
}

#[test]
fn a_button_goes_up_where_it_went_down() {
    let desk = Desk::new();
    let two = &[(EXTRA, key(A))];
    let mut m = desk.start(config(&[("one", SIDE_IS_A), ("two", two)], vec![]));
    desk.hand.script(ms(1), vec![down(EXTRA), down(SIDE)]);
    desk.hand.script(ms(5), vec![up(EXTRA), up(SIDE)]);
    desk.run(&mut m, 2).unwrap();
    m.handle(profile("two")).unwrap();
    desk.run(&mut m, 6).unwrap();
    assert_eq!(
        desk.desktop.take(),
        [
            mouse(&[down(EXTRA)]),
            keyboard(&[down(A)]),
            mouse(&[up(EXTRA)]),
            keyboard(&[up(A)]),
        ]
    );
}

#[test]
fn stopping_leaves_nothing_held_in_the_engine() {
    let desk = Desk::new();
    let mut m = desk.start(config(&[("one", SIDE_IS_A)], vec![]));
    desk.hand.script(ms(1), vec![down(SIDE)]);
    desk.run(&mut m, 2).unwrap();
    let engine = m.stop();
    assert_eq!(
        desk.desktop.take(),
        [keyboard(&[down(A)]), keyboard(&[up(A)])]
    );
    let desk = Desk::new();
    let mut m = desk.start_with(engine);
    desk.hand.script(ms(3), vec![down(SIDE)]);
    desk.run(&mut m, 4).unwrap();
    assert_eq!(desk.desktop.take(), [keyboard(&[down(A)])]);
}

/// The virtual mouse has the volume button of the real one, and the virtual keyboard has the key.
#[test]
fn the_hand_and_the_engine_hold_the_same_code_on_different_devices() {
    const VOLUME_UP: u16 = 115;
    let mut with_volume = info();
    with_volume.keys.insert(VOLUME_UP);
    let desk = Desk::with(with_volume);
    let mut m = desk.start(config(&[("one", &[(SIDE, key(VOLUME_UP))])], vec![]));
    let events = [down(VOLUME_UP), down(SIDE), up(VOLUME_UP), up(SIDE)];
    for (at, event) in (1..).zip(events) {
        desk.hand.script(ms(at), vec![event]);
    }
    desk.run(&mut m, 5).unwrap();
    assert_eq!(
        desk.desktop.take(),
        [
            mouse(&[down(VOLUME_UP)]),
            keyboard(&[down(VOLUME_UP)]),
            mouse(&[up(VOLUME_UP)]),
            keyboard(&[up(VOLUME_UP)]),
        ]
    );
}

/// Counts the attempts to take the mouse.
struct Counting(fake::FakeSource, Arc<AtomicU32>);

impl EventSource for Counting {
    fn info(&self) -> &SourceInfo {
        self.0.info()
    }
    fn next_frame(&mut self, deadline: Time) -> Result<Option<Frame>> {
        self.0.next_frame(deadline)
    }
    fn grab(&mut self) -> Result<()> {
        self.1.fetch_add(1, Relaxed);
        self.0.grab()
    }
    fn ungrab(&mut self) -> Result<()> {
        self.0.ungrab()
    }
}

#[test]
fn a_drag_does_not_make_us_try_again_with_every_movement() {
    let desk = Desk::new();
    let engine = Engine::new(&info().mouse(None), config(&[("one", SIDE_IS_A)], vec![]));
    let tries = Arc::new(AtomicU32::new(0));
    desk.hand.script(ms(0), vec![down(BTN_LEFT)]);
    let mut m = GenericMouse::new(
        Box::new(Counting(desk.hand.open(), tries.clone())),
        Box::new(FakeOutput::new(desk.desktop.clone())),
        Box::new(FakeSettings::default()),
        Arc::new(desk.clock.clone()),
        engine.unwrap(),
    );
    for at in 1..10 {
        desk.hand.script(ms(at), vec![InputEvent::rel(REL_X, 1)]);
    }
    desk.hand.script(ms(10), vec![up(BTN_LEFT)]);
    desk.run(&mut m, 9).unwrap();
    assert_eq!(tries.load(Relaxed), 1);
    desk.run(&mut m, 11).unwrap();
    assert_eq!(tries.load(Relaxed), 2);
    assert!(desk.hand.is_grabbed());
}

/// Says when it goes.
struct Last(&'static str, Arc<Mutex<Vec<&'static str>>>);

impl Drop for Last {
    fn drop(&mut self) {
        self.1.lock().unwrap().push(self.0);
    }
}

impl VirtualOutput for Last {
    fn emit(&mut self, _: OutputDevice, _: &[InputEvent]) -> Result<()> {
        Ok(())
    }
}

impl PointerSettings for Last {
    fn copy_to_virtual(&mut self) {}
}

/// Whoever copies the settings has to stop before the next device gets the number of ours.
#[test]
fn the_settings_go_before_the_virtual_mouse() {
    for stops in [true, false] {
        let desk = Desk::new();
        let gone = Arc::default();
        let engine = Engine::new(&info().mouse(None), config(&[("one", SIDE_IS_A)], vec![]));
        let m = GenericMouse::new(
            Box::new(desk.hand.open()),
            Box::new(Last("output", Arc::clone(&gone))),
            Box::new(Last("settings", Arc::clone(&gone))),
            Arc::new(desk.clock.clone()),
            engine.unwrap(),
        );
        if stops {
            m.stop();
        } else {
            drop(m);
        }
        assert_eq!(*gone.lock().unwrap(), ["settings", "output"]);
    }
}

/// Refuses the first frame.
struct FailsOnce(FakeOutput, bool);

impl VirtualOutput for FailsOnce {
    fn emit(&mut self, device: OutputDevice, frame: &[InputEvent]) -> Result<()> {
        if !std::mem::replace(&mut self.1, true) {
            return Err(Error::Refused("once".into()));
        }
        self.0.emit(device, frame)
    }
}

/// The button of the failure went up while nobody was listening.
#[test]
fn after_an_error_the_mouse_can_be_taken_and_given_back_again() {
    let desk = Desk::new();
    let c = config(
        &[("one", SIDE_IS_A), ("two", SIDE_IS_A), ("three", &[])],
        vec![],
    );
    let mut m = GenericMouse::new(
        Box::new(desk.hand.open()),
        Box::new(FailsOnce(FakeOutput::new(desk.desktop.clone()), false)),
        Box::new(FakeSettings::default()),
        Arc::new(desk.clock.clone()),
        Engine::new(&info().mouse(None), c).unwrap(),
    );
    desk.hand.script(ms(1), vec![down(SIDE)]);
    desk.hand.script(ms(2), vec![up(SIDE)]);
    assert!(m.step(ms(1)).is_err());
    m.step(ms(2)).unwrap();
    m.handle(profile("two")).unwrap();
    m.step(ms(3)).unwrap();
    assert!(desk.hand.is_grabbed());
    m.handle(profile("three")).unwrap();
    m.step(ms(4)).unwrap();
    assert!(!desk.hand.is_grabbed() && m.is_idle());
}
