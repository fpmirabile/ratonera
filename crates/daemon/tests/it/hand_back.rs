//! The mouse gets its own buttons back, also when something goes wrong on the way, and what
//! happens when trying again does not help.
use crate::common::*;
use ratonera_daemon::simulated::Simulated;
use ratonera_daemon::{Access, Command, End, MouseLoop, Notice};
use ratonera_input::{EventSource, InputEvent, OutputDevice, PointerSettings, VirtualOutput};
use ratonera_model::clock::{Clock, FakeClock, Time};
use ratonera_model::*;
use ratonera_proto::{Desired, NativeEvent, NativeMouse};
use ratonera_sim::hidpp::{Action as Sim, Fault};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::channel;

/// The side button starts and stops a macro that repeats.
fn toggling() -> Config {
    let toggle = Macro {
        id: "toggle".into(),
        name: "Toggle".into(),
        mode: MacroMode::Toggle,
        steps: vec![MacroStep::KeyDown { key: B }, MacroStep::Delay { ms: 100 }],
    };
    let macro_ = Action::Macro {
        id: "toggle".into(),
    };
    Config {
        macros: vec![toggle],
        ..config(vec![profile("one", &[(BTN_SIDE, macro_)])])
    }
}

fn side_is_a() -> Config {
    config(vec![profile("one", &[(BTN_SIDE, key(A))])])
}

/// With what to do if the mouse still has silent buttons.
fn is_advice(notice: &Notice) -> bool {
    matches!(notice, Notice::Problem(why) if why.contains("off and on"))
}

/// The virtual devices can be made, and then nothing can be sent.
struct Broken(Simulated);

struct Unwritable;

impl VirtualOutput for Unwritable {
    fn emit(&mut self, _: OutputDevice, _: &[InputEvent]) -> ratonera_input::Result<()> {
        Err(std::io::Error::other("on purpose, for a test").into())
    }
}

impl Access for Broken {
    fn native(&mut self, deadline: Time) -> Option<ratonera_proto::Result<Box<dyn NativeMouse>>> {
        self.0.native(deadline)
    }
    fn generic(&mut self) -> Option<Mouse> {
        self.0.generic()
    }
    fn source(&mut self) -> ratonera_input::Result<Box<dyn EventSource>> {
        self.0.source()
    }
    fn output(&mut self, _: &Mouse) -> ratonera_input::Result<Box<dyn VirtualOutput>> {
        Ok(Box::new(Unwritable))
    }
    fn pointer_settings(&mut self) -> Box<dyn PointerSettings> {
        self.0.pointer_settings()
    }
}

#[test]
fn a_broken_output_ends_the_loop_and_frees_the_mouse() {
    let dir = Dir::new();
    for sim in [Simulated::any_brand(), g502(telling(true), &dir)] {
        let access = Box::new(Broken(sim.clone()));
        let mouse = MouseLoop::new(access, Arc::new(sim.clock.clone()), Some(side_is_a()));
        let mut desk = Desk {
            sim,
            mouse,
            notices: vec![],
        };
        desk.wait(S);
        let path = desk.sim.path();
        assert_eq!(desk.take_notices(), [Notice::InUse(path)]);
        desk.sim.button(&ButtonId::Linux(BTN_SIDE), true);
        let end = desk.try_wait(S);
        assert!(matches!(end, Err(End::Failed(_))), "{path:?}: {end:?}");
        if path == Path::Native {
            assert_eq!(dir.owed(), 0);
        } else {
            assert!(!is_grabbed(&desk.sim));
        }
    }
}

/// Another program wins, and then the radio loses what gives the buttons back.
#[test]
fn stopped_while_the_hand_back_fails() {
    let dir = Dir::new();
    let sim = g502(telling(true), &dir);
    let found = inside(&sim);
    let mut desk = Desk::start(sim, Some(toggling()));
    logitech(&desk.sim).act(Sim::foreign_mode(1));
    desk.wait(5 * S);
    logitech(&desk.sim).fault(0x8110, 2, 0, 3, Fault::RequestLost);
    logitech(&desk.sim).act(Sim::foreign_mode(1));
    desk.wait(60 * S);
    let said = desk.take_notices();
    assert!(
        said.iter().any(|n| matches!(n, Notice::Stopped(_))),
        "{said:?}"
    );
    assert_eq!((inside(&desk.sim), dir.owed()), (found, 0));
}

/// Another program sets the mode of the mouse again and again, until it is closed. We do not go on
/// fighting for the mouse, but its silent buttons are still ours to give back.
#[test]
fn another_program_while_it_is_taken_over() {
    // The driver tries to hand it back once by itself, and does not say that it failed.
    for (linux_tells, times) in [(false, 2), (true, 2), (false, 99), (true, 99)] {
        println!("Linux tells: {linux_tells}, {times} times while it is handed back");
        let dir = Dir::new();
        let sim = g502(telling(linux_tells), &dir);
        let found = inside(&sim);
        let mut desk = Desk::start(sim, None);
        let mouse = logitech(&desk.sim).clone();
        mouse.fault(0x2201, 2, 0, 99, Fault::First(Sim::foreign_mode(1)));
        mouse.fault(0x8110, 4, 1, times, Fault::First(Sim::foreign_mode(1)));
        desk.send(Command::Config(Some(side_is_a())));
        desk.wait(10 * S);
        mouse.clear_faults();
        desk.wait(60 * S);
        let said = desk.take_notices();
        assert!(matches!(said[..], [Notice::Problem(_)]), "{said:?}");
        assert_eq!(is_advice(&said[0]), times == 99, "{said:?}");
        assert_eq!((inside(&desk.sim), dir.owed()), (found, 0));
        desk.received();
        desk.click(BTN_SIDE);
        assert_eq!(desk.received(), click_of(BTN_SIDE));

        // Not for good: a mouse that comes back is tried again.
        mouse.act(Sim::SwitchOff);
        desk.wait(5 * S);
        mouse.act(Sim::SwitchOn);
        desk.wait(5 * S);
        let expected = [Notice::Offline, Notice::Online, Notice::InUse(Path::Native)];
        assert_eq!(desk.take_notices(), expected);
    }
}

/// One kind of trouble that ends, at every request that changes or checks the mouse. Afterwards it
/// is in use, or it has its own buttons.
#[test]
fn after_any_trouble_it_is_in_use_or_handed_back() {
    let requests = [
        (0x8100, 1),
        (0x8100, 2),
        (0x8110, 1),
        (0x8110, 2),
        (0x8110, 3),
        (0x8110, 4),
        (0x2201, 2),
        (0x2201, 3),
    ];
    let faults = [
        Fault::Refused(5),
        Fault::RequestLost,
        Fault::ReplyLost,
        Fault::Ignored,
        Fault::First(Sim::foreign_mode(1)),
    ];
    let mut not_used = 0;
    for ((feature, function), fault) in requests
        .into_iter()
        .flat_map(|r| faults.iter().map(move |f| (r, f)))
    {
        for (skip, times) in [(0, 1), (0, 4), (1, 1), (1, 4), (2, 2)] {
            let what = format!("{feature:#x} function {function}, {fault:?}, {skip}, {times}");
            let dir = Dir::new();
            let sim = g502(telling(true), &dir);
            let found = inside(&sim);
            let mut desk = Desk::start(sim, None);
            logitech(&desk.sim).fault(feature, function, skip, times, fault.clone());
            desk.send(Command::Config(Some(side_is_a())));
            desk.wait(120 * S);
            let said = desk.take_notices();
            let used = said.iter().rposition(|n| *n == Notice::InUse(Path::Native));
            let stopped = said.iter().rposition(|n| matches!(n, Notice::Stopped(_)));
            if used > stopped {
                assert_eq!(dir.owed(), 1, "{what}: {said:?}");
            } else {
                not_used += 1;
                assert_eq!(
                    (inside(&desk.sim), dir.owed()),
                    (found, 0),
                    "{what}: {said:?}"
                );
            }
        }
    }
    assert!(not_used > 0);
}

/// Handing back has its own tries after the last one of taking over.
#[test]
fn trouble_with_both_until_long_after_the_last_try() {
    let dir = Dir::new();
    let sim = g502(telling(true), &dir);
    let found = inside(&sim);
    let mut desk = Desk::start(sim, None);
    // The driver cannot even begin to put the table back.
    logitech(&desk.sim).fault(0x8110, 2, 0, 100_000, Fault::Refused(5));
    logitech(&desk.sim).fault(0x8110, 1, 0, 100_000, Fault::Refused(5));
    desk.send(Command::Config(Some(side_is_a())));
    desk.wait(40 * S);
    assert_eq!(dir.owed(), 1);
    logitech(&desk.sim).clear_faults();
    logitech(&desk.sim).fault(0x8110, 1, 0, 100_000, Fault::Refused(5));
    desk.wait(60 * S);
    assert_eq!((inside(&desk.sim), dir.owed()), (found, 0));
    let said = desk.take_notices();
    assert!(said.len() == 1 && is_advice(&said[0]), "{said:?}");
}

/// After a crash. The first try finds it asleep, which is no problem, but what follows is one.
#[test]
fn a_problem_after_a_short_sleep_while_it_is_handed_back() {
    let dir = Dir::new();
    let sim = g502(telling(true), &dir);
    drop(Desk::start(sim.clone(), Some(side_is_a())));
    let mouse = logitech(&sim).clone();
    mouse.fault(0x8110, 4, 0, 1, Fault::First(Sim::Sleep));
    mouse.fault(0x8110, 4, 1, 100_000, Fault::Refused(5));
    mouse.script(sim.clock.now() + 8 * S, Sim::Wake);
    let mut desk = Desk::start(sim, None);
    desk.wait(120 * S);
    let said = desk.take_notices();
    assert!(said.iter().any(is_advice), "{said:?}");
    assert_eq!(dir.owed(), 1);
}

/// It came back, so what failed before says nothing about now: all the tries again.
#[test]
fn handing_back_again_after_a_sleep() {
    let dir = Dir::new();
    let sim = g502(telling(true), &dir);
    let found = inside(&sim);
    drop(Desk::start(sim.clone(), Some(side_is_a())));
    let mouse = logitech(&sim).clone();
    mouse.fault(0x8110, 4, 0, 100_000, Fault::Refused(5));
    let mut desk = Desk::start(sim, None);
    desk.wait(120 * S);
    let said = desk.take_notices();
    assert!(said.len() == 1 && is_advice(&said[0]), "{said:?}");
    mouse.act(Sim::Sleep);
    desk.wait(5 * S);
    mouse.clear_faults();
    mouse.fault(0x8110, 4, 0, 3, Fault::Refused(5));
    mouse.act(Sim::Wake);
    desk.wait(60 * S);
    assert_eq!((inside(&desk.sim), dir.owed()), (found, 0));
}

/// A driver that refuses to hand the mouse back this many times. Ours has no known reason to.
struct Refusing {
    mouse: Mouse,
    clock: FakeClock,
    left: Arc<AtomicU32>,
}

impl NativeMouse for Refusing {
    fn mouse(&self) -> &Mouse {
        &self.mouse
    }
    fn take_over(&mut self, _: Desired) -> ratonera_proto::Result<()> {
        unreachable!("there is no configuration")
    }
    fn set_desired(&mut self, _: Desired) {}
    fn next_event(&mut self, deadline: Time) -> ratonera_proto::Result<Option<NativeEvent>> {
        self.clock.advance_to(deadline);
        Ok(None)
    }
    fn hand_back(&mut self, _: Time) -> ratonera_proto::Result<Vec<String>> {
        match self.left.load(Ordering::Relaxed) {
            0 => Ok(vec![]),
            n => {
                self.left.store(n - 1, Ordering::Relaxed);
                Err(ratonera_proto::Error::Refused("for a test".into()))
            }
        }
    }
}

struct Refuses(Simulated, Arc<AtomicU32>);

impl Access for Refuses {
    fn native(&mut self, deadline: Time) -> Option<ratonera_proto::Result<Box<dyn NativeMouse>>> {
        let real = self.0.native(deadline)?;
        Some(real.map(|real| {
            Box::new(Refusing {
                mouse: real.mouse().clone(),
                clock: self.0.clock.clone(),
                left: self.1.clone(),
            }) as Box<dyn NativeMouse>
        }))
    }
    fn generic(&mut self) -> Option<Mouse> {
        None
    }
    fn source(&mut self) -> ratonera_input::Result<Box<dyn EventSource>> {
        Err(ratonera_input::Error::Gone)
    }
    fn output(&mut self, _: &Mouse) -> ratonera_input::Result<Box<dyn VirtualOutput>> {
        Err(ratonera_input::Error::Gone)
    }
    fn pointer_settings(&mut self) -> Box<dyn PointerSettings> {
        self.0.pointer_settings()
    }
}

/// Taking over ends with a refusal, handing back does not: the buttons are owed whatever the reason.
#[test]
fn a_refusal_is_no_reason_not_to_hand_back() {
    let dir = Dir::new();
    let sim = Simulated::g502_x_plus(&dir.0);
    let left = Arc::new(AtomicU32::new(3));
    let access = Box::new(Refuses(sim.clone(), left.clone()));
    let mut mouse = MouseLoop::new(access, Arc::new(sim.clock.clone()), None);
    sim.run(&mut mouse, 60 * S).unwrap();
    assert_eq!(left.load(Ordering::Relaxed), 0);
    let said = mouse.take_notices();
    assert!(said.len() == 1 && is_advice(&said[0]), "{said:?}");
}

#[test]
fn a_mouse_that_wakes_while_we_stop() {
    let dir = Dir::new();
    let mut desk = Desk::start(g502(telling(true), &dir), Some(toggling()));
    logitech(&desk.sim).act(Sim::Sleep);
    desk.wait(S);
    logitech(&desk.sim).script(desk.sim.clock.now() + 2 * S, Sim::Wake);
    desk.stop();
    assert_eq!(dir.owed(), 0);
}

/// Whoever sent the commands is gone without a word.
#[test]
fn a_closed_channel_means_stop() {
    let dir = Dir::new();
    let desk = Desk::start(g502(telling(true), &dir), Some(side_is_a()));
    assert_eq!(dir.owed(), 1);
    let (commands, receiver) = channel();
    drop(commands);
    // Only so that a loop that does not see it ends.
    logitech(&desk.sim).script(desk.sim.clock.now() + 600 * S, Sim::Unplug);
    assert_eq!(desk.mouse.run(&receiver, |_| {}), End::Stopped);
    assert_eq!(dir.owed(), 0);
}

/// A receiver after the computer woke up, for example.
#[test]
fn trouble_for_twenty_seconds_is_not_the_end() {
    let dir = Dir::new();
    let mut desk = Desk::start(g502(telling(true), &dir), None);
    logitech(&desk.sim).fault(0x8100, 1, 0, 100_000, Fault::RequestLost);
    desk.send(Command::Config(Some(side_is_a())));
    desk.wait(20 * S);
    let said = desk.take_notices();
    assert!(matches!(said[..], [Notice::Problem(_)]), "{said:?}");
    logitech(&desk.sim).clear_faults();
    desk.wait(20 * S);
    assert_eq!(desk.take_notices(), [Notice::InUse(Path::Native)]);
}

/// Each time the user says "go on", there is an answer.
#[test]
fn trying_again_after_the_last_try() {
    let dir = Dir::new();
    let mut desk = Desk::start(g502(telling(true), &dir), None);
    logitech(&desk.sim).fault(0x8100, 1, 0, 100_000, Fault::Refused(5));
    for _ in 0..2 {
        desk.send(Command::Config(Some(side_is_a())));
        desk.wait(600 * S);
        let said = desk.take_notices();
        assert!(matches!(said[..], [Notice::Problem(_)]), "{said:?}");
        // It has stopped trying.
        let asked = logitech(&desk.sim).requests();
        desk.wait(3600 * S);
        assert_eq!(logitech(&desk.sim).requests(), asked);
    }
}
