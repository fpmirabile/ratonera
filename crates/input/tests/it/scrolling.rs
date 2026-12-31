//! Drag to scroll. A mouse must never be left without its movement.
use crate::common::*;
use ratonera_engine::{Effect, Engine, Event};
use ratonera_input::fake::{FakeOutput, FakeSettings, FakeSource};
use ratonera_input::*;
use ratonera_model::clock::{Clock, Time};
use ratonera_model::*;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

fn moves(x: i32, y: i32) -> Frame {
    vec![InputEvent::rel(REL_X, x), InputEvent::rel(REL_Y, y)]
}

/// One step of the wheel, towards the hand.
fn one_down() -> (OutputDevice, Frame) {
    mouse(&[
        InputEvent::rel(REL_WHEEL, -1),
        InputEvent::rel(REL_WHEEL_HI_RES, -120),
    ])
}

fn side_scrolls() -> Config {
    config(
        &[("one", &[(SIDE, Action::MoveToScroll)]), ("two", &[])],
        vec![],
    )
}

/// The hand does this now, and Ratonera gets the time for it.
fn hand(desk: &Desk, m: &mut GenericMouse, frame: Frame) -> Vec<(OutputDevice, Frame)> {
    let now = desk.clock.now();
    desk.hand.script(now, frame);
    m.step(now + ms(1)).unwrap();
    desk.clock.advance_to(now + ms(1));
    desk.desktop.take()
}

#[test]
fn the_page_moves_and_the_pointer_stands_still() {
    let desk = Desk::new();
    let mut m = desk.start(side_scrolls());
    m.step(ms(1)).unwrap();
    assert_eq!(hand(&desk, &mut m, moves(5, 5)), [mouse(&moves(5, 5))]);
    // What moves together with the press still moves the pointer.
    let press = [moves(1, 1), vec![down(SIDE)]].concat();
    assert_eq!(hand(&desk, &mut m, press), [mouse(&moves(1, 1))]);
    assert_eq!(hand(&desk, &mut m, moves(2, 3)), []);
    assert_eq!(hand(&desk, &mut m, moves(0, 40)), [one_down()]);
    // All the rest goes on at once, and before what we make of the movement.
    let wheel = InputEvent::rel(REL_WHEEL, 1);
    let all = [moves(0, 40), vec![wheel]].concat();
    assert_eq!(hand(&desk, &mut m, all), [mouse(&[wheel]), one_down()]);
    // What moves together with the release still scrolls.
    let release = [moves(0, 40), vec![up(SIDE)]].concat();
    assert_eq!(hand(&desk, &mut m, release), [one_down()]);
    assert_eq!(hand(&desk, &mut m, moves(5, 5)), [mouse(&moves(5, 5))]);
}

/// Until the next press of the button that scrolls, which is no click then.
#[test]
fn a_click_ends_it() {
    let desk = Desk::with(mixed());
    let mut m = desk.start(side_scrolls());
    m.step(ms(1)).unwrap();
    for with in [vec![], moves(0, 40)] {
        hand(&desk, &mut m, vec![down(SIDE)]);
        let typed = hand(&desk, &mut m, vec![down(A), up(A)]);
        assert_eq!(typed, [keyboard(&[down(A), up(A)])]);
        assert_eq!(hand(&desk, &mut m, moves(0, 40)), [one_down()], "a key");
        let press = [with.clone(), vec![down(BTN_LEFT)]].concat();
        let mut expected = vec![mouse(&[down(BTN_LEFT)])];
        expected.extend((!with.is_empty()).then(one_down));
        assert_eq!(hand(&desk, &mut m, press), expected);
        assert_eq!(hand(&desk, &mut m, moves(5, 5)), [mouse(&moves(5, 5))]);
        let left = hand(&desk, &mut m, vec![up(BTN_LEFT)]);
        assert_eq!(left, [mouse(&[up(BTN_LEFT)])]);
        assert_eq!(hand(&desk, &mut m, vec![up(SIDE)]), []);
    }
}

#[test]
fn without_movement_it_is_the_normal_click() {
    let desk = Desk::new();
    let mut m = desk.start(side_scrolls());
    m.step(ms(1)).unwrap();
    assert_eq!(hand(&desk, &mut m, vec![down(SIDE)]), []);
    assert_eq!(hand(&desk, &mut m, moves(-4, 4)), []);
    let click = [mouse(&[down(SIDE)]), mouse(&[up(SIDE)])];
    assert_eq!(hand(&desk, &mut m, vec![up(SIDE)]), click);
}

/// With and without the left button down at that moment.
#[test]
fn every_end_on_the_generic_path() {
    type End = fn(&Desk, GenericMouse) -> Option<GenericMouse>;
    let ends: [(&str, End); 7] = [
        ("up", |desk, mut m| {
            hand(desk, &mut m, vec![up(SIDE)]);
            Some(m)
        }),
        ("release all", |_, mut m| {
            m.handle(Event::ReleaseAll).unwrap();
            Some(m)
        }),
        ("locked", |_, mut m| {
            m.handle(Event::Lock(true)).unwrap();
            Some(m)
        }),
        ("stopped", |_, m| {
            m.stop();
            None
        }),
        ("crashed", |_, m| {
            drop(m);
            None
        }),
        ("a panic", |_, m| {
            let gone = std::thread::spawn(move || {
                let _m = m;
                std::panic::resume_unwind(Box::new("on purpose"));
            });
            assert!(gone.join().is_err());
            None
        }),
        ("unplugged", |desk, mut m| {
            desk.hand.unplug();
            assert!(matches!(m.step(ms(1000)), Err(Error::Gone)));
            desk.hand.plug_in();
            None
        }),
    ];
    for (name, end) in ends {
        for with_left in [false, true] {
            let desk = Desk::new();
            let mut m = desk.start(side_scrolls());
            m.step(ms(1)).unwrap();
            hand(&desk, &mut m, vec![down(SIDE)]);
            assert_eq!(hand(&desk, &mut m, moves(0, 40)), [one_down()]);
            if with_left {
                hand(&desk, &mut m, vec![down(BTN_LEFT)]);
            }
            let m = end(&desk, m);
            let seen = desk.desktop.take();
            let is_up = seen.contains(&mouse(&[up(BTN_LEFT)]));
            assert_eq!(is_up, with_left && name != "up", "{name}: {seen:?}");
            let expected = [mouse(&moves(5, 5))];
            match m {
                Some(mut m) => assert_eq!(hand(&desk, &mut m, moves(5, 5)), expected, "{name}"),
                None => {
                    assert!(!desk.hand.is_grabbed(), "{name}");
                    desk.hand.script(desk.clock.now(), moves(5, 5));
                    desk.hand.catch_up();
                    assert_eq!(desk.desktop.take(), expected, "{name}");
                }
            }
        }
    }
}

/// Another profile or other settings do not cut it, and with the button it is over.
#[test]
fn other_settings_while_it_scrolls() {
    type Change = fn(&mut GenericMouse);
    let changes: [Change; 2] = [
        |m| drop(m.handle(Event::SelectProfile("two".into())).unwrap()),
        |m| drop(m.set_config(Config::default()).unwrap()),
    ];
    for change in changes {
        let desk = Desk::new();
        let mut m = desk.start(side_scrolls());
        m.step(ms(1)).unwrap();
        hand(&desk, &mut m, vec![down(SIDE)]);
        change(&mut m);
        assert_eq!(hand(&desk, &mut m, moves(0, 40)), [one_down()]);
        assert_eq!(hand(&desk, &mut m, vec![up(SIDE)]), []);
        m.step(ms(1000)).unwrap();
        assert!(!desk.hand.is_grabbed() && m.is_idle());
    }
}

/// It works until the scroll wheel is to be turned.
struct NoWheel(FakeOutput);

impl VirtualOutput for NoWheel {
    fn emit(&mut self, device: OutputDevice, frame: &[InputEvent]) -> Result<()> {
        if frame.iter().any(|e| e.code == REL_WHEEL_HI_RES) {
            return Err(Error::Io(std::io::Error::other("on purpose, for a test")));
        }
        self.0.emit(device, frame)
    }
}

#[test]
fn an_output_that_breaks_while_it_scrolls() {
    let desk = Desk::new();
    let mut m = GenericMouse::new(
        Box::new(desk.hand.open()),
        Box::new(NoWheel(FakeOutput::new(desk.desktop.clone()))),
        Box::new(FakeSettings::default()),
        Arc::new(desk.clock.clone()),
        Engine::new(&info().mouse(None), side_scrolls()).unwrap(),
    );
    m.step(ms(1)).unwrap();
    hand(&desk, &mut m, vec![down(SIDE)]);
    desk.hand.script(ms(10), moves(0, 40));
    assert!(m.step(ms(10)).is_err());
    assert!(!desk.hand.is_grabbed() && !m.engine().holds_movement());
}

/// Watched or not, a mouse of which no button is reassigned works by itself.
#[test]
fn watching_takes_nothing() {
    let desk = Desk::with(mixed());
    let two = config(&[("one", &[]), ("two", &[(SIDE, key(A))])], vec![]);
    let mut m = desk.start(two);
    let click = |code| [vec![down(code)], vec![up(code)]];
    assert!(m.is_idle());
    // Nobody was looking.
    desk.hand.script(Time::ZERO, click(EXTRA).concat());
    desk.hand.catch_up();
    desk.desktop.take();
    m.handle(Event::Watch(true)).unwrap();
    assert!(!m.is_idle());
    let mut told = |desk: &Desk, frame: Frame| {
        let now = desk.clock.now();
        desk.hand.script(now, frame);
        let told = m.step(now + ms(1)).unwrap();
        desk.clock.advance_to(now + ms(1));
        (told, desk.hand.is_grabbed())
    };
    for frame in [vec![], click(A).concat(), click(BTN_LEFT).concat()] {
        assert_eq!(told(&desk, frame), (vec![], false));
    }
    for (frame, is_down) in click(SIDE).into_iter().zip([true, false]) {
        let button = ButtonId::Linux(SIDE);
        let pressed = Effect::Pressed(ButtonEvent {
            button,
            down: is_down,
        });
        assert_eq!(told(&desk, frame), (vec![pressed], false));
    }
    let all = [
        mouse(&click(A).concat()),
        mouse(&click(BTN_LEFT).concat()),
        mouse(&[down(SIDE)]),
        mouse(&[up(SIDE)]),
    ];
    let seen = desk.desktop.take();
    let seen: Vec<_> = seen.into_iter().filter(|(_, f)| !f.is_empty()).collect();
    assert_eq!(seen, all, "each click did its own work, once");
    m.handle(Event::Watch(false)).unwrap();
    assert!(m.is_idle());
}

// ---- The native path: `Scrolling` ----

/// Its node can be asked to fail.
struct Node(FakeSource, Arc<AtomicBool>);

impl Node {
    fn works(&self) -> Result<()> {
        if self.1.load(Relaxed) {
            return Err(Error::Io(std::io::Error::other("on purpose, for a test")));
        }
        Ok(())
    }
}

impl Movement for Node {
    fn keyboard_keys(&self) -> BTreeSet<u16> {
        self.0.keyboard_keys()
    }
    fn hold(&mut self) -> Result<()> {
        self.works()?;
        self.0.hold()
    }
    fn frames(&mut self) -> Result<Vec<Frame>> {
        self.works()?;
        self.0.frames()
    }
    fn let_go(&mut self) -> Result<()> {
        self.works()?;
        self.0.let_go()
    }
    fn look(&mut self) -> Result<()> {
        self.0.look()
    }
}

struct Native {
    desk: Desk,
    scrolling: Scrolling,
    output: FakeOutput,
    fails: Arc<AtomicBool>,
}

impl Native {
    fn new() -> Self {
        Self::with(mixed())
    }

    fn with(info: SourceInfo) -> Self {
        let desk = Desk::with(info);
        let fails = Arc::default();
        let node = Node(desk.hand.open(), Arc::clone(&fails));
        let keys = desk.hand.info().keyboard_keys();
        Native {
            scrolling: Scrolling::new(Box::new(node)),
            output: FakeOutput::with_keys(desk.desktop.clone(), keys),
            fails,
            desk,
        }
    }

    fn follow(&mut self, wanted: bool) -> bool {
        self.scrolling.follow(wanted, &mut self.output).unwrap();
        self.desk.hand.is_grabbed()
    }

    /// The hand does this now. What is for the engine, and what the desktop gets.
    fn hand(&mut self, frame: Frame) -> (Vec<Event>, Vec<(OutputDevice, Frame)>) {
        self.desk.hand.script(self.desk.clock.now(), frame);
        self.desk.hand.catch_up();
        let moved = self.scrolling.read(&mut self.output).unwrap();
        (moved, self.desk.desktop.take())
    }
}

#[test]
fn everything_but_the_movement_is_passed_on() {
    let mut n = Native::new();
    assert!(!n.follow(false));
    let own = (vec![], vec![mouse(&moves(1, 2))]);
    assert_eq!(n.hand(moves(1, 2)), own, "from the mouse itself");
    assert!(n.follow(true));
    let mixed = [moves(3, 4), vec![down(A), down(BTN_LEFT), down(RARE)]].concat();
    let passed = vec![keyboard(&[down(A), down(RARE)]), mouse(&[down(BTN_LEFT)])];
    let events = vec![Event::Moved { x: 3, y: 4 }, Event::EndScrolling];
    assert_eq!(n.hand(mixed), (events, passed));
    let wheel = vec![InputEvent::rel(REL_WHEEL, 1)];
    assert_eq!(n.hand(wheel.clone()), (vec![], vec![mouse(&wheel)]));
    // The desktop would never see these releases.
    assert!(n.follow(false));
    assert_eq!(n.hand(moves(1, 2)), own, "now through us");
    n.hand(vec![up(A), up(RARE)]);
    assert!(n.desk.hand.is_grabbed());
    let release = vec![up(BTN_LEFT)];
    assert_eq!(n.hand(release.clone()), (vec![], vec![mouse(&release)]));
    assert!(!n.desk.hand.is_grabbed());
    assert_eq!(n.hand(moves(1, 2)), own);
}

/// A mouse that cannot type has its odd keys as buttons, and they are on the virtual mouse.
#[test]
fn an_odd_button_of_a_mouse_without_keys() {
    let mut odd = info();
    odd.keys.insert(RARE);
    let mut n = Native::with(odd);
    n.follow(true);
    let (_, passed) = n.hand(vec![down(RARE)]);
    assert_eq!(passed, [mouse(&[down(RARE)])]);
    n.scrolling.stop(&mut n.output).unwrap();
    assert_eq!(n.desk.desktop.take(), [mouse(&[up(RARE)])]);
}

/// What has arrived and nobody has read yet when it is over.
#[test]
fn nothing_is_lost_at_the_end() {
    let click = [vec![down(BTN_LEFT)], moves(1, 2), vec![up(BTN_LEFT)]];
    for stops in [false, true] {
        let mut n = Native::new();
        n.follow(true);
        for frame in click.clone() {
            n.desk.hand.script(n.desk.clock.now(), frame);
        }
        n.desk.hand.catch_up();
        if stops {
            n.scrolling.stop(&mut n.output).unwrap();
        } else {
            n.follow(false);
        }
        assert!(!n.desk.hand.is_grabbed());
        let all: Vec<_> = click.iter().map(|frame| mouse(frame)).collect();
        assert_eq!(n.desk.desktop.take(), all);
    }
}

#[test]
fn stopped_with_a_button_down() {
    let mut n = Native::new();
    n.follow(true);
    n.hand(vec![down(BTN_LEFT), down(A)]);
    n.scrolling.stop(&mut n.output).unwrap();
    assert!(!n.desk.hand.is_grabbed());
    let ups = [keyboard(&[up(A)]), mouse(&[up(BTN_LEFT)])];
    assert_eq!(n.desk.desktop.take(), ups);
}

/// Linux sees a button down, so the desktop would never see its release. Once for each press.
#[test]
fn not_while_another_button_is_down() {
    let mut n = Native::new();
    n.hand(vec![down(BTN_LEFT)]);
    assert!(!n.follow(true));
    let own = |frame: Frame| (vec![], vec![mouse(&frame)]);
    assert_eq!(n.hand(vec![up(BTN_LEFT)]), own(vec![up(BTN_LEFT)]));
    assert!(!n.follow(true));
    assert_eq!(n.hand(moves(1, 2)), own(moves(1, 2)));
    assert!(!n.follow(false));
    assert!(n.follow(true));
}

/// Dropping it is what counts then.
#[test]
fn a_node_that_fails() {
    let mut n = Native::new();
    n.fails.store(true, Relaxed);
    assert!(n.scrolling.follow(true, &mut n.output).is_err());
    assert!(!n.desk.hand.is_grabbed());
    for wanted in [false, true] {
        let mut n = Native::new();
        n.follow(true);
        n.hand(vec![down(BTN_LEFT)]);
        n.fails.store(true, Relaxed);
        if wanted {
            assert!(n.scrolling.read(&mut n.output).is_err());
        } else {
            assert!(n.scrolling.follow(false, &mut n.output).is_err());
        }
        assert!(n.scrolling.stop(&mut n.output).is_err());
        assert_eq!(n.desk.desktop.take(), [mouse(&[up(BTN_LEFT)])]);
        drop(n.scrolling);
        assert!(!n.desk.hand.is_grabbed());
    }
}

/// Nothing is released a second time, so whatever is down by then still needs its release: here the
/// left button of a password field, and one that began to scroll before.
#[test]
fn locked_twice() {
    let desk = Desk::new();
    let mut m = desk.start(side_scrolls());
    m.step(ms(1)).unwrap();
    m.handle(Event::Lock(true)).unwrap();
    hand(&desk, &mut m, vec![down(SIDE)]);
    hand(&desk, &mut m, vec![down(BTN_LEFT)]);
    m.handle(Event::Lock(true)).unwrap();
    assert_eq!(desk.desktop.take(), []);
    let left = [mouse(&[up(BTN_LEFT)])];
    assert_eq!(hand(&desk, &mut m, vec![up(BTN_LEFT)]), left);
    hand(&desk, &mut m, vec![up(SIDE)]);
    m.handle(Event::Lock(false)).unwrap();
    assert_eq!(hand(&desk, &mut m, moves(5, 5)), [mouse(&moves(5, 5))]);
}
