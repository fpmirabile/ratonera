//! Drag to scroll on a Logitech mouse, whose movement does not come through us: it is held
//! back for as long as the button is down, and on no way out is the mouse left without it.
use crate::common::*;
use crate::shell::until;
use ratonera_daemon::simulated::{Device, Simulated};
use ratonera_daemon::{Access, Command, End, MouseLoop, Notice};
use ratonera_input::fake::FakeMouse;
use ratonera_input::{
    Error, EventSource, Frame, InputEvent, Movement, OutputDevice, PointerSettings, REL_HWHEEL,
    REL_HWHEEL_HI_RES, REL_WHEEL, REL_WHEEL_HI_RES, REL_X, REL_Y, Result, VirtualOutput,
};
use ratonera_model::clock::{Clock, Time};
use ratonera_model::*;
use ratonera_proto::NativeMouse;
use ratonera_sim::hidpp::{Action as Sim, Asleep, Fault, Setup, Unknowns, WhileGrabbed};
use rustix::fs::{FlockOperation, flock};
use rustix::process::{Pid, Signal, kill_process};
use std::collections::BTreeSet;
use std::fs::File;
use std::process::Command as Process;
use std::sync::Arc;

pub type Event = (OutputDevice, InputEvent);

pub fn rel(events: &[(u16, i32)]) -> Vec<Event> {
    let event = |(axis, by): &(u16, i32)| (OutputDevice::Mouse, InputEvent::rel(*axis, *by));
    events.iter().map(event).collect()
}

/// The side button scrolls, and the other one types.
fn side_scrolls() -> Config {
    config(vec![
        profile(
            "one",
            &[(BTN_SIDE, Action::MoveToScroll), (BTN_EXTRA, key(A))],
        ),
        profile("two", &[(BTN_EXTRA, key(B))]),
    ])
}

fn node(desk: &Desk) -> FakeMouse {
    let (Device::Generic(node) | Device::Logitech { node, .. }) = &desk.sim.device;
    node.clone()
}

fn is_held(desk: &Desk) -> bool {
    is_grabbed(&desk.sim)
}

/// What programs get of it.
fn moves(desk: &mut Desk, x: i32, y: i32) -> Vec<Event> {
    desk.received();
    desk.sim.moves(x, y);
    desk.wait(20 * MS);
    desk.received()
}

fn in_use(setup: Setup, dir: &Dir) -> Desk {
    let mut desk = Desk::start(g502(setup, dir), Some(side_scrolls()));
    desk.click_first();
    desk.take_notices();
    desk
}

/// The page has moved already.
fn scrolling(setup: Setup, dir: &Dir) -> Desk {
    let mut desk = in_use(setup, dir);
    desk.button(BTN_SIDE, true);
    assert!(is_held(&desk));
    let one = rel(&[(REL_WHEEL, -1), (REL_WHEEL_HI_RES, -120)]);
    assert_eq!(moves(&mut desk, 0, 40), one);
    desk
}

/// The desktop gets the movement from the mouse itself.
fn is_free(desk: &mut Desk) {
    assert!(!is_held(desk));
    desk.received();
    desk.sim.moves(5, 7);
    assert_eq!(desk.received(), rel(&[(REL_X, 5), (REL_Y, 7)]));
}

#[test]
fn the_page_moves_and_the_pointer_stands_still() {
    for linux_tells in LINUX_TELLS {
        let dir = Dir::new();
        let mut desk = in_use(telling(linux_tells), &dir);
        is_free(&mut desk);
        desk.button(BTN_SIDE, true);
        assert_eq!(moves(&mut desk, 3, -4), []);
        let step = [(REL_WHEEL, 1), (REL_WHEEL_HI_RES, 120)];
        assert_eq!(moves(&mut desk, 0, -40), rel(&step));
        let step = [(REL_HWHEEL, 1), (REL_HWHEEL_HI_RES, 120)];
        assert_eq!(moves(&mut desk, 40, 0), rel(&step));
        // The left click comes from the node that is held, and the other button from the driver.
        desk.click(BTN_LEFT);
        assert_eq!(desk.received(), click_of(BTN_LEFT));
        desk.click(BTN_EXTRA);
        let typed = [on_keyboard(A, true), on_keyboard(A, false)];
        assert_eq!(desk.received(), typed);
        desk.button(BTN_SIDE, false);
        assert_eq!(desk.received(), [], "not a click");
        is_free(&mut desk);
        // Without movement it is one.
        desk.button(BTN_SIDE, true);
        assert!(is_held(&desk));
        assert_eq!(moves(&mut desk, 2, 2), []);
        desk.button(BTN_SIDE, false);
        assert_eq!(desk.received(), click_of(BTN_SIDE));
        is_free(&mut desk);
        assert_eq!(desk.take_notices(), []);
        desk.stop();
        assert!(logitech(&desk.sim).violations().is_empty());
    }
}

/// Whether it is over then, the loop goes on, and the mouse is there to be moved.
struct After {
    goes_on: bool,
    is_there: bool,
}

const GOES_ON: After = After {
    goes_on: true,
    is_there: true,
};
const ENDS: After = After {
    goes_on: false,
    is_there: true,
};
const AWAY: After = After {
    goes_on: true,
    is_there: false,
};

/// Each of them alone, and while the left button is down, which goes the same way as the movement:
/// afterwards it must not be down for ever.
#[test]
fn every_end_on_the_native_path() {
    type How = fn(&mut Desk) -> After;
    let ends: [(&str, How); 13] = [
        ("the button goes up", |desk| {
            desk.button(BTN_SIDE, false);
            GOES_ON
        }),
        ("the screen is locked", |desk| {
            desk.send(Command::Lock(true));
            GOES_ON
        }),
        ("a pause, or the last change is taken back", |desk| {
            desk.send(Command::Config(None));
            GOES_ON
        }),
        ("the computer goes to sleep", |desk| {
            desk.mouse.handle(Command::Rest(true)).unwrap();
            GOES_ON
        }),
        ("stopped", |desk| {
            desk.stop();
            ENDS
        }),
        ("switched off", |desk| {
            logitech(&desk.sim).act(Sim::SwitchOff);
            desk.wait(S);
            AWAY
        }),
        ("switched off, and the receiver does not say so", |desk| {
            logitech(&desk.sim).link_messages(false);
            logitech(&desk.sim).act(Sim::SwitchOff);
            desk.wait(4 * S);
            AWAY
        }),
        ("asleep", |desk| {
            logitech(&desk.sim).act(Sim::Sleep);
            desk.wait(4 * S);
            AWAY
        }),
        ("unplugged", |desk| {
            desk.sim.unplug();
            assert_eq!(desk.try_wait(S), Err(End::Gone));
            After {
                goes_on: false,
                is_there: false,
            }
        }),
        ("another program, twice", |desk| {
            logitech(&desk.sim).act(Sim::foreign_mode(1));
            desk.wait(5 * S);
            desk.button(BTN_SIDE, false);
            desk.button(BTN_SIDE, true);
            assert!(is_held(desk));
            logitech(&desk.sim).act(Sim::foreign_mode(1));
            desk.wait(5 * S);
            let said = desk.take_notices();
            assert!(said.iter().any(|n| matches!(n, Notice::Stopped(_))));
            GOES_ON
        }),
        ("another program stops the reports", |desk| {
            logitech(&desk.sim).act(Sim::Foreign {
                feature: 0x8110,
                function: 2,
                params: vec![],
                software: 1,
            });
            desk.wait(100 * MS);
            GOES_ON
        }),
        ("a crash", |desk| {
            let clock = Arc::new(desk.sim.clock.clone());
            let other = MouseLoop::new(desk.sim.access(), clock, None);
            drop(std::mem::replace(&mut desk.mouse, other));
            ENDS
        }),
        ("a panic", |desk| {
            let clock = Arc::new(desk.sim.clock.clone());
            let other = MouseLoop::new(desk.sim.access(), clock, None);
            let mouse = std::mem::replace(&mut desk.mouse, other);
            let gone = std::thread::spawn(move || {
                let _mouse = mouse;
                std::panic::resume_unwind(Box::new("on purpose"));
            });
            assert!(gone.join().is_err());
            ENDS
        }),
    ];
    let unreachable = Unknowns {
        asleep: Asleep::Unreachable,
        ..Unknowns::default()
    };
    for (name, end) in ends {
        for setup in [telling(false), telling(true), unreachable.into()] {
            for with_left in [false, true] {
                println!("{name}, left: {with_left}");
                let dir = Dir::new();
                let mut desk = scrolling(setup.clone(), &dir);
                let mut all = vec![];
                if with_left {
                    desk.button(BTN_LEFT, true);
                    all = desk.received();
                    assert_eq!(all, [on_mouse(BTN_LEFT, true)]);
                }
                let after = end(&mut desk);
                all.extend(desk.received());
                let is_down = still_down(&all).contains(&BTN_LEFT);
                if with_left && after.goes_on && after.is_there && is_down {
                    // Its release still has to come through us, and so does the movement.
                    assert!(is_held(&desk));
                    let moved = rel(&[(REL_X, 5), (REL_Y, 7)]);
                    assert_eq!(moves(&mut desk, 5, 7), moved);
                    desk.button(BTN_LEFT, false);
                    assert_eq!(desk.received(), [on_mouse(BTN_LEFT, false)]);
                } else {
                    assert!(!is_down, "{all:?}");
                }
                assert!(!is_held(&desk));
                if after.is_there {
                    is_free(&mut desk);
                }
                if after.goes_on {
                    desk.wait(S);
                    assert!(!is_held(&desk));
                }
                assert!(logitech(&desk.sim).violations().is_empty());
            }
        }
    }
}

/// The mouse is out of reach, and Linux never heard that its left button went up.
#[test]
fn a_release_that_never_comes() {
    let dir = Dir::new();
    let mut desk = scrolling(telling(true), &dir);
    node(&desk).show(vec![InputEvent::key(BTN_LEFT, true)]);
    desk.wait(20 * MS);
    assert_eq!(desk.received(), [on_mouse(BTN_LEFT, true)]);
    logitech(&desk.sim).act(Sim::SwitchOff);
    desk.wait(S);
    assert!(!is_held(&desk));
    assert_eq!(desk.received(), [on_mouse(BTN_LEFT, false)]);
}

/// Whoever holds the input node may keep the driver from hearing the buttons (libratbag issue 1831),
/// so it never learns that the button went up. A click, which is what one tries first, ends it.
#[test]
fn a_grab_that_silences_the_buttons() {
    for linux_tells in LINUX_TELLS {
        let dir = Dir::new();
        let unknowns = Unknowns {
            while_grabbed: WhileGrabbed::Answers,
            ..Unknowns::default()
        };
        let setup = Setup {
            kernel_tells: linux_tells,
            ..unknowns.into()
        };
        let mut desk = in_use(setup, &dir);
        for _ in 0..2 {
            desk.button(BTN_SIDE, true);
            assert_eq!(moves(&mut desk, 0, 40).len(), 2);
            desk.button(BTN_SIDE, false);
            desk.wait(60 * S);
            assert!(is_held(&desk), "nobody has said that it is up");
            desk.received();
            desk.click(BTN_LEFT);
            assert_eq!(desk.received(), click_of(BTN_LEFT));
            is_free(&mut desk);
            assert_eq!(desk.take_notices(), []);
            // The next report of any button says what is up.
            desk.click(BTN_LEFT);
        }
        desk.stop();
        assert_eq!(dir.owed(), 0);
    }
}

/// Then the pointer stands still once for some two seconds, and not again at every press.
#[test]
fn a_grab_that_silences_everything() {
    let dir = Dir::new();
    let unknowns = Unknowns {
        while_grabbed: WhileGrabbed::Nothing,
        ..Unknowns::default()
    };
    let mut desk = in_use(unknowns.into(), &dir);
    desk.button(BTN_SIDE, true);
    assert!(is_held(&desk));
    for _ in 0..25 {
        desk.sim.moves(0, 5);
        desk.wait(100 * MS);
    }
    is_free(&mut desk);
    desk.button(BTN_SIDE, false);
    desk.wait(5 * S);
    let said = desk.take_notices();
    let [Notice::Offline, Notice::Problem(_), Notice::Online] = &said[..] else {
        panic!("{said:?}");
    };
    desk.click_first();
    desk.button(BTN_SIDE, true);
    is_free(&mut desk);
    desk.button(BTN_SIDE, false);
    assert_eq!(desk.received(), click_of(BTN_SIDE));
    assert_eq!(desk.take_notices(), []);
    // Tried again with the next take-over.
    desk.send(Command::Config(None));
    desk.send(Command::Config(Some(side_scrolls())));
    desk.wait(S);
    desk.click_first();
    desk.button(BTN_SIDE, true);
    assert!(is_held(&desk));
}

/// The driver gives up while the movement is ours only because a button that was passed on is still
/// down. That release and the movement must not wait until the mouse is handed back.
#[test]
fn handed_back_while_a_button_is_still_down() {
    let dir = Dir::new();
    let mut desk = in_use(telling(true), &dir);
    let mouse = logitech(&desk.sim).clone();
    mouse.act(Sim::foreign_mode(1));
    desk.wait(5 * S);
    desk.button(BTN_SIDE, true);
    desk.button(BTN_LEFT, true);
    desk.button(BTN_SIDE, false);
    assert!(is_held(&desk));
    mouse.act(Sim::foreign_mode(1));
    for function in [1, 2] {
        mouse.fault(0x8100, function, 0, 1000, Fault::RequestLost);
    }
    // Some milliseconds until the message is here, and then nothing that takes long.
    let start = desk.sim.clock.now();
    while is_held(&desk) {
        desk.mouse.step(start + S).unwrap();
    }
    let took = desk.sim.clock.now() - start;
    assert!(took < 20 * MS, "{took:?}");
    assert_eq!(still_down(&desk.received()), [].into());
}

/// Clicks, the wheel and movement come from it, and the desktop has settings for each device.
#[test]
fn the_virtual_mouse_has_the_settings_of_the_real_one() {
    let dir = Dir::new();
    let mut desk = Desk::start(g502(telling(true), &dir), None);
    assert_eq!(desk.sim.settings.copies(), 0);
    for copies in 1..3 {
        desk.send(Command::Config(Some(side_scrolls())));
        desk.wait(S);
        assert_eq!(desk.sim.settings.copies(), copies);
        // It is a new one each time.
        desk.send(Command::Config(None));
    }
}

/// Like everything that a button holds, until it goes up.
#[test]
fn what_does_not_end_it() {
    let changes = [
        Command::Profile("two".into()),
        Command::Config(Some(config(vec![profile("one", &[(BTN_EXTRA, key(B))])]))),
        Command::StopMacros,
        Command::Listen(true),
        Command::Watch(true),
    ];
    for change in changes {
        println!("{change:?}");
        let dir = Dir::new();
        let mut desk = scrolling(telling(true), &dir);
        desk.send(change);
        let step = [(REL_WHEEL, -1), (REL_WHEEL_HI_RES, -120)];
        assert_eq!(moves(&mut desk, 0, 40), rel(&step));
        desk.button(BTN_SIDE, false);
        is_free(&mut desk);
    }
}

/// After it came back, and after another take-over.
#[test]
fn it_works_again_afterwards() {
    let dir = Dir::new();
    let mut desk = scrolling(telling(true), &dir);
    let mouse = logitech(&desk.sim).clone();
    mouse.act(Sim::SwitchOff);
    desk.wait(5 * S);
    desk.sim.button(&ButtonId::Linux(BTN_SIDE), false);
    mouse.act(Sim::SwitchOn);
    desk.wait(5 * S);
    let step = rel(&[(REL_WHEEL, -1), (REL_WHEEL_HI_RES, -120)]);
    desk.button(BTN_SIDE, true);
    assert_eq!(moves(&mut desk, 0, 40), step);
    desk.button(BTN_SIDE, false);
    is_free(&mut desk);
    // Silent and out of reach while it scrolls, but it does not move any more either.
    mouse.link_messages(false);
    desk.button(BTN_SIDE, true);
    moves(&mut desk, 0, 40);
    mouse.act(Sim::SwitchOff);
    desk.wait(5 * S);
    desk.sim.button(&ButtonId::Linux(BTN_SIDE), false);
    mouse.act(Sim::SwitchOn);
    desk.wait(5 * S);
    desk.button(BTN_SIDE, true);
    assert_eq!(moves(&mut desk, 0, 40), step);
    desk.button(BTN_SIDE, false);
    is_free(&mut desk);
    desk.send(Command::Config(None));
    is_free(&mut desk);
    desk.send(Command::Config(Some(side_scrolls())));
    desk.wait(S);
    desk.button(BTN_SIDE, true);
    assert_eq!(moves(&mut desk, 0, 40), step);
    desk.button(BTN_SIDE, false);
    is_free(&mut desk);
}

/// Linux sees one down, so taking the movement would lose its release.
#[test]
fn a_button_that_is_down_already() {
    let dir = Dir::new();
    let mut desk = in_use(telling(true), &dir);
    desk.button(BTN_LEFT, true);
    desk.button(BTN_SIDE, true);
    assert!(!is_held(&desk));
    let moved = rel(&[(REL_X, 5), (REL_Y, 7)]);
    assert_eq!(moves(&mut desk, 5, 7), moved);
    desk.button(BTN_LEFT, false);
    assert_eq!(desk.received(), [on_mouse(BTN_LEFT, false)]);
    desk.button(BTN_SIDE, false);
    assert_eq!(desk.received(), click_of(BTN_SIDE));
    assert_eq!(desk.take_notices(), []);
    desk.button(BTN_SIDE, true);
    assert!(is_held(&desk));
}

/// A button that was passed on keeps the node ours after the scrolling, and the next press goes on
/// with it.
#[test]
fn pressed_again_with_the_left_button_down() {
    let dir = Dir::new();
    let mut desk = scrolling(telling(true), &dir);
    desk.button(BTN_LEFT, true);
    desk.button(BTN_SIDE, false);
    let moved = rel(&[(REL_X, 5), (REL_Y, 7)]);
    assert_eq!(moves(&mut desk, 5, 7), moved);
    desk.button(BTN_SIDE, true);
    let step = [(REL_WHEEL, -1), (REL_WHEEL_HI_RES, -120)];
    assert_eq!(moves(&mut desk, 0, 40), rel(&step));
    desk.button(BTN_LEFT, false);
    assert_eq!(desk.received(), [on_mouse(BTN_LEFT, false)]);
    desk.button(BTN_SIDE, false);
    is_free(&mut desk);
}

/// Both are here at the same moment, and the hand moved the mouse before it let go.
#[test]
fn moved_just_before_the_release() {
    let dir = Dir::new();
    let mut desk = in_use(telling(true), &dir);
    desk.button(BTN_SIDE, true);
    let mouse = logitech(&desk.sim).clone();
    mouse.act(Sim::release("back"));
    // As long as the report of the release is on its way.
    let arrives = mouse.next().unwrap();
    mouse.script(arrives, Sim::Move { x: 0, y: 40 });
    desk.wait(50 * MS);
    let step = [(REL_WHEEL, -1), (REL_WHEEL_HI_RES, -120)];
    assert_eq!(desk.received(), rel(&step), "and no click");
    is_free(&mut desk);
}

pub type Opens = Box<dyn FnMut(&mut Simulated) -> Option<Box<dyn Movement>> + Send>;

/// A simulated mouse with another input node.
pub struct With(pub Simulated, pub Opens);

impl Access for With {
    fn native(&mut self, deadline: Time) -> Option<ratonera_proto::Result<Box<dyn NativeMouse>>> {
        self.0.native(deadline)
    }
    fn generic(&mut self) -> Option<Mouse> {
        self.0.generic()
    }
    fn source(&mut self) -> Result<Box<dyn EventSource>> {
        self.0.source()
    }
    fn output(&mut self, mouse: &Mouse) -> Result<Box<dyn VirtualOutput>> {
        self.0.output(mouse)
    }
    fn pointer_settings(&mut self) -> Box<dyn PointerSettings> {
        self.0.pointer_settings()
    }
    fn movement(&mut self) -> Option<Box<dyn Movement>> {
        self.1(&mut self.0)
    }
}

fn with(sim: Simulated, opens: Opens) -> Desk {
    let clock = Arc::new(sim.clock.clone());
    let access = Box::new(With(sim.clone(), opens));
    let mut desk = Desk {
        mouse: MouseLoop::new(access, clock, Some(side_scrolls())),
        sim,
        notices: vec![],
    };
    desk.wait(START);
    desk.click_first();
    desk.take_notices();
    desk
}

/// It holds, and then nothing can be read, or not even that.
struct Fails(Box<dyn Movement>, bool);

impl Movement for Fails {
    fn keyboard_keys(&self) -> BTreeSet<u16> {
        self.0.keyboard_keys()
    }
    fn hold(&mut self) -> Result<()> {
        if self.1 {
            return Err(Error::Refused("another app has taken this mouse".into()));
        }
        self.0.hold()
    }
    fn frames(&mut self) -> Result<Vec<Frame>> {
        Err(Error::Io(std::io::Error::other("on purpose, for a test")))
    }
    fn let_go(&mut self) -> Result<()> {
        self.frames().map(drop)
    }
    fn look(&mut self) -> Result<()> {
        self.0.look()
    }
}

/// Then the button is only its click, and that is said once.
#[test]
fn where_the_movement_cannot_be_held() {
    let ways: [Opens; 3] = [
        Box::new(|_| None),
        Box::new(|sim| Some(Box::new(Fails(sim.movement()?, true)))),
        Box::new(|sim| Some(Box::new(Fails(sim.movement()?, false)))),
    ];
    for opens in ways {
        let dir = Dir::new();
        let mut desk = with(g502(telling(true), &dir), opens);
        for said in [1, 0] {
            desk.button(BTN_SIDE, true);
            let moved = rel(&[(REL_X, 0), (REL_Y, 40)]);
            assert_eq!(moves(&mut desk, 0, 40), moved[1..]);
            desk.button(BTN_SIDE, false);
            assert_eq!(desk.received(), click_of(BTN_SIDE));
            let notices = desk.take_notices();
            assert!(notices.iter().all(|n| matches!(n, Notice::Problem(_))));
            assert_eq!(notices.len(), said, "{notices:?}");
        }
        is_free(&mut desk);
    }
}

/// What went wrong with it once says nothing about the mouse that comes back.
#[test]
fn held_again_after_the_mouse_was_away() {
    let mut opened = 0;
    let opens: Opens = Box::new(move |sim| {
        opened += 1;
        (opened > 1).then(|| sim.movement())?
    });
    let dir = Dir::new();
    let mut desk = with(g502(telling(true), &dir), opens);
    for works in [false, true] {
        for _ in 0..2 {
            desk.button(BTN_SIDE, true);
            assert_eq!(is_held(&desk), works);
            desk.button(BTN_SIDE, false);
        }
        for action in [Sim::SwitchOff, Sim::SwitchOn] {
            logitech(&desk.sim).act(action);
            desk.wait(5 * S);
        }
    }
}

/// Holds a file as well, which Linux gives back in the same way as a grabbed node: when the last
/// program that has it open is gone.
struct Locks(Box<dyn Movement>, File);

impl Movement for Locks {
    fn keyboard_keys(&self) -> BTreeSet<u16> {
        self.0.keyboard_keys()
    }
    fn hold(&mut self) -> Result<()> {
        self.0.hold()?;
        flock(&self.1, FlockOperation::NonBlockingLockExclusive).unwrap();
        Ok(())
    }
    fn frames(&mut self) -> Result<Vec<Frame>> {
        self.0.frames()
    }
    fn let_go(&mut self) -> Result<()> {
        self.0.let_go()?;
        flock(&self.1, FlockOperation::Unlock).unwrap();
        Ok(())
    }
    fn look(&mut self) -> Result<()> {
        self.0.look()
    }
}

const FILE: &str = "RATONERA_TEST_HOLDS";

/// Not a test: the process that `killed_while_it_scrolls` starts and kills.
#[test]
fn the_process_that_is_killed() {
    let Some(path) = std::env::var_os(FILE) else {
        return;
    };
    let dir = Dir(std::path::PathBuf::from(&path).with_extension("state"));
    let opens: Opens = Box::new(move |sim| {
        let file = File::open(&path).unwrap();
        Some(Box::new(Locks(sim.movement()?, file)))
    });
    let mut desk = with(g502(telling(true), &dir), opens);
    // A program that somebody started with a button lives on.
    let mut started = Process::new("sleep").arg("3").spawn().unwrap();
    desk.button(BTN_SIDE, true);
    assert!(is_held(&desk));
    started.wait().unwrap();
}

/// Without a chance to do anything. Nothing of ours is needed for the way back: only what this one
/// process has open holds the movement. That Linux ends a grab with the open node is in
/// `evdev_release` in `drivers/input/evdev.c`, and to be tried on a real mouse.
#[test]
fn killed_while_it_scrolls() {
    let dir = Dir::new();
    std::fs::create_dir_all(&dir.0).unwrap();
    let path = dir.0.join("held");
    let file = File::create(&path).unwrap();
    let test = "loops::scrolling::the_process_that_is_killed";
    let mut process = Process::new(std::env::current_exe().unwrap())
        .args(["--exact", test])
        .env(FILE, &path)
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let is_free = || {
        let free = flock(&file, FlockOperation::NonBlockingLockExclusive).is_ok();
        if free {
            flock(&file, FlockOperation::Unlock).unwrap();
        }
        free
    };
    until("the movement held", || !is_free());
    kill_process(Pid::from_child(&process), Signal::KILL).unwrap();
    process.wait().unwrap();
    assert!(is_free());
}
