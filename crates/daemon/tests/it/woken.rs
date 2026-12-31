//! Commands that arrive while the driver is busy with the mouse. The real transport uses up the
//! wake-up in whatever wait it meets, so the loop itself has to look at its commands afterwards.
use crate::common::*;
use ratonera_daemon::simulated::{Device, Simulated};
use ratonera_daemon::{Access, Command, End, MouseLoop, Notice};
use ratonera_input::{EventSource, InputEvent, OutputDevice, PointerSettings, VirtualOutput};
use ratonera_model::clock::{Clock, FakeClock, Time};
use ratonera_model::*;
use ratonera_proto::hidpp::{HidppMouse, PressedButtons, Transport};
use ratonera_proto::{NativeMouse, Result};
use ratonera_sim::hidpp::{Action as Sim, Fault, SimTransport};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};

/// Sends a command in the middle of a wait, which then ends early, as `Hidraw::recv` does.
struct Interrupt {
    /// Waits before it happens.
    after: u32,
    /// Not in the middle but at the very end, in a wait that nothing else ends. The clock then
    /// says that the time is over, and only `Transport::woken` that there is a command.
    at_deadline: bool,
    command: Command,
    to: Sender<Command>,
    /// When it happened.
    came: Option<Time>,
}

struct Interrupted {
    inner: SimTransport,
    clock: FakeClock,
    interrupt: Arc<Mutex<Interrupt>>,
    /// The last wait ended because of the command.
    woken: bool,
}

impl Transport for Interrupted {
    fn is_simulated(&self) -> bool {
        true
    }

    fn send(&mut self, report: &[u8]) -> Result<()> {
        self.inner.send(report)
    }

    fn recv(&mut self, deadline: Time) -> Result<Option<Vec<u8>>> {
        self.woken = false;
        let mut i = self.interrupt.lock().unwrap();
        let now = self.clock.now();
        if i.came.is_some() || deadline <= now {
            return self.inner.recv(deadline);
        }
        if i.at_deadline {
            let heard = self.inner.recv(deadline)?;
            if heard.is_some() {
                return Ok(heard);
            }
        }
        if i.after > 0 {
            i.after -= 1;
            return if i.at_deadline {
                Ok(None)
            } else {
                self.inner.recv(deadline)
            };
        }
        self.woken = true;
        i.came = Some(self.clock.now());
        i.to.send(i.command.clone()).unwrap();
        Ok(None)
    }

    fn woken(&mut self) -> bool {
        self.woken
    }

    fn pressed(&mut self) -> Option<PressedButtons> {
        self.inner.pressed()
    }
}

struct Busy {
    sim: Simulated,
    interrupt: Arc<Mutex<Interrupt>>,
}

impl Access for Busy {
    fn native(&mut self, deadline: Time) -> Option<Result<Box<dyn NativeMouse>>> {
        let Device::Logitech {
            mouse,
            spec,
            state_dir,
            ..
        } = &self.sim.device
        else {
            return None;
        };
        let transport = Interrupted {
            inner: mouse.connect(),
            clock: self.sim.clock.clone(),
            interrupt: self.interrupt.clone(),
            woken: false,
        };
        let opened = HidppMouse::open(
            Box::new(transport),
            Arc::new(self.sim.clock.clone()),
            mouse.id(),
            mouse.device(),
            Some((**spec).clone()),
            state_dir.clone(),
            deadline,
        );
        Some(opened.map(|m| Box::new(m) as Box<dyn NativeMouse>))
    }

    fn generic(&mut self) -> Option<Mouse> {
        self.sim.generic()
    }

    fn source(&mut self) -> ratonera_input::Result<Box<dyn EventSource>> {
        self.sim.source()
    }

    fn output(&mut self, mouse: &Mouse) -> ratonera_input::Result<Box<dyn VirtualOutput>> {
        self.sim.output(mouse)
    }

    fn pointer_settings(&mut self) -> Box<dyn PointerSettings> {
        self.sim.pointer_settings()
    }
}

/// What was said, and when.
type Said = Vec<(Time, Notice)>;

/// Runs a whole loop, as `Service` does, and gives back when it said what, without how the mouse is.
/// `after`: the command comes in this wait, at the last of these times; `None` if there were fewer.
fn run(
    sim: &Simulated,
    config: Option<Config>,
    after: u32,
    command: Command,
) -> (End, Said, Option<Time>) {
    run_with(sim, config, after, command, false)
}

fn run_with(
    sim: &Simulated,
    config: Option<Config>,
    after: u32,
    command: Command,
    at_deadline: bool,
) -> (End, Said, Option<Time>) {
    let (to, commands) = channel();
    let interrupt = Arc::new(Mutex::new(Interrupt {
        after,
        at_deadline,
        command,
        to: to.clone(),
        came: None,
    }));
    let access = Busy {
        sim: sim.clone(),
        interrupt: interrupt.clone(),
    };
    let clock = Arc::new(sim.clock.clone());
    let mouse = MouseLoop::new(Box::new(access), clock, config);
    let mut said = vec![];
    let end = mouse.run(&commands, |notice| {
        if !matches!(notice, Notice::Reached(_) | Notice::Now(_)) {
            said.push((sim.clock.now(), notice));
        }
    });
    let came = interrupt.lock().unwrap().came;
    (end, said, came)
}

fn two_profiles() -> Config {
    config(vec![
        profile("desktop", &[(BTN_SIDE, key(A))]),
        profile("game", &[(BTN_SIDE, key(B))]),
    ])
}

/// At every moment while a mouse is opened and taken over, and some time after. An earlier run
/// has crashed, so that handing it back is among them.
#[test]
fn told_to_stop_at_any_moment() {
    let mut taken_over = 0;
    for crashed in [false, true] {
        for after in 0..150 {
            let dir = Dir::new();
            let sim = Simulated::g502_x_plus(&dir.0);
            let found = inside(&sim);
            if crashed {
                drop(Desk::start(sim.clone(), Some(two_profiles())));
            }
            let start = sim.clock.now();
            // Only so that a loop that missed the command ends.
            logitech(&sim).script(start + 600 * S, Sim::Unplug);
            let (end, said, came) = run(&sim, Some(two_profiles()), after, Command::Stop);
            if came.is_none() {
                assert_eq!(end, End::Gone);
                break;
            }
            assert_eq!(end, End::Stopped, "in wait {after}, crashed: {crashed}");
            assert!(sim.clock.now() < start + 5 * S, "in wait {after}");
            if said.iter().any(|(_, n)| *n == Notice::InUse(Path::Native)) {
                taken_over += 1;
            }
            // A crash is settled only once the mouse was opened.
            if !crashed || !said.is_empty() {
                assert_eq!((inside(&sim), dir.owed()), (found, 0), "in wait {after}");
            }
        }
    }
    assert!(taken_over > 10, "{taken_over}");
}

/// Exactly when a wait would have ended anyway. With a button held, the loop waits a second at a
/// time; a command that is missed there is seen only when the mouse has something to say.
#[test]
fn told_to_stop_at_a_deadline() {
    for after in 0..10 {
        let dir = Dir::new();
        let sim = Simulated::g502_x_plus(&dir.0);
        for (at, action) in [
            (10, Sim::press("left")),
            (11, Sim::release("left")),
            (12, Sim::press("back")),
            // Only so that a loop that missed the command ends.
            (600, Sim::Unplug),
        ] {
            logitech(&sim).script(at * S, action);
        }
        let (end, said, came) = run_with(&sim, Some(two_profiles()), after, Command::Stop, true);
        assert!(came.is_some());
        assert_eq!(end, End::Stopped, "in wait {after}: {said:?}");
        let last = sim.clock.now();
        assert!(last < (17 + after) * S, "in wait {after}: {last:?}");
        assert!(still_down(&events(&sim)).is_subset(&[BTN_SIDE].into()));
        assert_eq!(dir.owed(), 0);
    }
}

/// The first press after it must already do what the new profile says.
#[test]
fn a_profile_chosen_at_any_moment() {
    for linux_tells in LINUX_TELLS {
        // With a radio that loses so much that the mouse is opened twice, too.
        for lost in [0, 12] {
            let mut chosen = 0;
            for after in 0..250 {
                if !chosen_in_wait(after, lost, linux_tells) {
                    break;
                }
                chosen += 1;
            }
            assert!(chosen > 30, "{chosen}");
        }
    }
}

/// False if there are fewer waits before the presses.
fn chosen_in_wait(after: u32, lost: u32, linux_tells: bool) -> bool {
    let dir = Dir::new();
    let sim = g502(telling(linux_tells), &dir);
    logitech(&sim).fault(0x0003, 0, 0, lost, Fault::RequestLost);
    for (at, action) in [
        (58, Sim::press("left")),
        (59, Sim::release("left")),
        (60, Sim::press("back")),
        (61, Sim::release("back")),
        (62, Sim::Unplug),
    ] {
        logitech(&sim).script(at * S, action);
    }
    let game = Command::Profile("game".into());
    let (end, said, came) = run(&sim, Some(two_profiles()), after, game);
    assert_eq!(end, End::Gone);
    let is_late = |at: &Time| *at >= 58 * S;
    assert!(
        !said.iter().any(|(at, _)| is_late(at)),
        "in wait {after}: {said:?}"
    );
    // Later waits belong to the presses themselves.
    if came.as_ref().is_none_or(is_late) {
        return false;
    }
    let expected = [on_keyboard(B, true), on_keyboard(B, false)];
    let expected = [click_of(BTN_LEFT), expected.into()].concat();
    assert_eq!(events(&sim), expected, "in wait {after}");
    // An awake mouse is not called asleep because someone woke us.
    let offline = said.iter().any(|(_, n)| *n == Notice::Offline);
    assert!(!offline, "in wait {after}: {said:?}");
    // It is said to answer only after it was said not to.
    let problems = said.iter().filter(|(_, n)| matches!(n, Notice::Problem(_)));
    let online = said.iter().filter(|(_, n)| *n == Notice::Online);
    let problems = problems.count();
    assert_eq!(problems, online.count(), "in wait {after}: {said:?}");
    assert!(
        problems <= usize::from(lost > 0),
        "in wait {after}: {said:?}"
    );
    true
}

fn events(sim: &Simulated) -> Vec<(OutputDevice, InputEvent)> {
    let frames = sim.desktop.take().into_iter();
    frames
        .flat_map(|(device, frame)| frame.into_iter().map(move |e| (device, e)))
        .collect()
}

/// Not when the mouse next has something to say.
#[test]
fn news_is_told_at_once() {
    let dir = Dir::new();
    let sim = Simulated::g502_x_plus(&dir.0);
    logitech(&sim).script(600 * S, Sim::Unplug);
    let (_, said, _) = run(&sim, Some(two_profiles()), u32::MAX, Command::Stop);
    let [(at, Notice::InUse(Path::Native))] = said[..] else {
        panic!("{said:?}");
    };
    assert!(at < 5 * S, "{at:?}");

    // Also that it is asleep, although the loop then waits for a day.
    let dir = Dir::new();
    let sim = Simulated::g502_x_plus(&dir.0);
    logitech(&sim).act(Sim::Sleep);
    logitech(&sim).script(600 * S, Sim::Wake);
    logitech(&sim).script(700 * S, Sim::Unplug);
    let (_, said, _) = run(&sim, Some(two_profiles()), u32::MAX, Command::Stop);
    let [
        (asleep, Notice::Offline),
        (awake, Notice::Online),
        (in_use, Notice::InUse(Path::Native)),
    ] = said[..]
    else {
        panic!("{said:?}");
    };
    assert!(asleep < 5 * S, "{asleep:?}");
    assert!(awake >= 600 * S && in_use < 605 * S, "{awake:?} {in_use:?}");
}
