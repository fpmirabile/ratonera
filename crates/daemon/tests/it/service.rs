//! Several mice at once, each in a thread of its own. The threads really run at the same time, but
//! each mouse has its own simulated clock, so the result is always the same.
use crate::common::*;
use ratonera_daemon::simulated::{Device, Simulated};
use ratonera_daemon::{Access, Command, End, MouseLoop, Notice, Service};
use ratonera_input::{EventSource, InputEvent, PointerSettings, VirtualOutput};
use ratonera_model::clock::{Clock, FakeClock, Time};
use ratonera_model::ipc::MouseKey;
use ratonera_model::wake::Wakeup;
use ratonera_model::*;
use ratonera_proto::NativeMouse;
use ratonera_sim::hidpp::{Action as Sim, Setup};
use std::io::Read;
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

type Notices = Receiver<(MouseKey, Notice)>;

/// Real time, only so that a broken test ends.
const TOO_LONG: Duration = Duration::from_secs(20);

/// Ignores what the other mice say.
fn wait_for(notices: &Notices, from: MouseKey, what: Notice) {
    loop {
        let (key, notice) = notices.recv_timeout(TOO_LONG).expect("a notice");
        if (key, &notice) == (from, &what) {
            return;
        }
    }
}

/// Gives out the keys, as the core does.
struct Mice {
    service: Service,
    last: u32,
    tell: Sender<(MouseKey, Notice)>,
}

impl Mice {
    fn new() -> (Self, Notices) {
        let (tell, notices) = channel();
        let (service, last) = (Service::default(), 0);
        let mice = Mice {
            service,
            last,
            tell,
        };
        (mice, notices)
    }

    fn add(&mut self, sim: &Simulated, config: Option<Config>) -> MouseKey {
        let clock = Arc::new(sim.clock.clone());
        self.reach(|_| sim.access(), clock, config)
    }

    fn reach(
        &mut self,
        access: impl FnOnce(Arc<Wakeup>) -> Box<dyn Access>,
        clock: Arc<dyn Clock>,
        config: Option<Config>,
    ) -> MouseKey {
        self.last += 1;
        let (key, tell) = (MouseKey(self.last), self.tell.clone());
        // Nobody listens any more when a test is over.
        let tell = move |notice| drop(tell.send((key, notice)));
        let reach = |wakeup| Some((access(wakeup), clock));
        let started = (self.service).start(key, reach, config, LastSteps::new(), tell);
        started.unwrap();
        key
    }
}

/// Side button, then the front one, which says that all is done. The left one comes first for the
/// same reason as in `Desk::click_first`.
fn script(sim: &Simulated) {
    let buttons = [
        (BTN_LEFT, "left"),
        (BTN_SIDE, "back"),
        (BTN_EXTRA, "forward"),
    ];
    for (n, (code, id)) in (0..).zip(buttons) {
        for (at, down) in [(1000, true), (1050, false)] {
            let at = (at + n * 1000) * MS;
            match &sim.device {
                Device::Generic(mouse) => mouse.script(at, vec![InputEvent::key(code, down)]),
                Device::Logitech { mouse, .. } => mouse.script(
                    at,
                    if down {
                        Sim::press(id)
                    } else {
                        Sim::release(id)
                    },
                ),
            }
        }
    }
}

fn done() -> (Action, Notice) {
    let (program, args) = ("done".to_string(), vec![]);
    let action = Action::Launch {
        program: program.clone(),
        args: args.clone(),
    };
    (action, Notice::Launch { program, args })
}

fn side_does(action: Action, dpi: Option<u16>) -> Config {
    let one = profile("one", &[(BTN_SIDE, action), (BTN_EXTRA, done().0)]);
    let dpi = dpi.map(|dpi| DpiSettings {
        stages: vec![dpi],
        active: 0,
        shift: dpi,
    });
    config(vec![Profile { dpi, ..one }])
}

#[test]
fn every_mouse_has_its_own_settings() {
    let dir = Dir::new();
    let g502 = |seed, linux_tells| {
        let setup = Setup {
            seed,
            ..telling(linux_tells)
        };
        g502(setup, &dir)
    };
    // Two of the same model among them.
    let mice = [
        (Simulated::any_brand(), side_does(key(A), None), A),
        (g502(1, false), side_does(key(B), Some(800)), B),
        (g502(2, true), side_does(key(C), Some(3200)), C),
        (Simulated::any_brand(), side_does(key(CTRL), None), CTRL),
    ];
    let found: Vec<_> = mice.iter().map(|(sim, ..)| sim).collect();
    let found = [inside(found[1]), inside(found[2])];
    let (mut all, notices) = Mice::new();
    let keys = mice.each_ref().map(|(sim, config, _)| {
        script(sim);
        all.add(sim, Some(config.clone()))
    });
    let mut left = keys.to_vec();
    while !left.is_empty() {
        let (key, notice) = notices.recv_timeout(TOO_LONG).expect("a notice");
        let is_bad = matches!(notice, Notice::Problem(_) | Notice::DoesNotFit(_));
        assert!(!is_bad, "{notice:?}");
        if notice == done().1 {
            left.retain(|k| *k != key);
        }
    }
    for (sim, _, code) in &mice {
        let frames = sim.desktop.take();
        let events = frames.into_iter().flat_map(|(_, frame)| frame);
        let expected = [BTN_LEFT, *code]
            .map(|code| [InputEvent::key(code, true), InputEvent::key(code, false)])
            .concat();
        assert_eq!(events.collect::<Vec<_>>(), expected);
    }
    assert_eq!(logitech(&mice[1].0).dpi(), 800);
    assert_eq!(logitech(&mice[2].0).dpi(), 3200);
    assert_eq!(dir.owed(), 2);

    drop(all);
    assert_eq!([inside(&mice[1].0), inside(&mice[2].0)], found);
    assert_eq!(dir.owed(), 0);
    let ended = notices
        .iter()
        .filter(|(_, n)| *n == Notice::Ended(End::Stopped));
    assert_eq!(ended.count(), 4);
}

#[test]
fn commands_reach_a_mouse_that_is_left_alone() {
    let (mut mice, notices) = Mice::new();
    let sim = Simulated::any_brand();
    let profiles = vec![
        profile("desktop", &[]),
        profile("game", &[(BTN_SIDE, key(A))]),
    ];
    let mouse = mice.add(&sim, Some(config(profiles)));
    assert!(mice.service.send(mouse, Command::Profile("game".into())));
    wait_for(&notices, mouse, Notice::InUse(Path::Generic));
    mice.service.remove(mouse);
    wait_for(&notices, mouse, Notice::Ended(End::Stopped));
    assert!(!is_grabbed(&sim));
    assert!(!mice.service.send(mouse, Command::StopMacros));
}

/// Our own mistake, for example. `Access` is where a test can make one.
struct Panics;

impl Access for Panics {
    fn native(&mut self, _: Time) -> Option<ratonera_proto::Result<Box<dyn NativeMouse>>> {
        panic!("on purpose, for a test")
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
        unreachable!()
    }
}

#[test]
fn one_that_ends_does_not_take_the_others_along() {
    let dir = Dir::new();
    let (mut mice, notices) = Mice::new();
    let clock = Arc::new(FakeClock::default());
    let broken = mice.reach(|_| Box::new(Panics), clock, None);
    let gone = Simulated::g502_x_plus(&dir.0);
    logitech(&gone).script(5 * S, Sim::Unplug);
    let gone = mice.add(&gone, Some(side_does(key(A), None)));
    // Whichever ends first, both are told.
    let mut ends = std::collections::BTreeMap::new();
    while ends.len() < 2 {
        if let (key, Notice::Ended(end)) = notices.recv_timeout(TOO_LONG).expect("a notice") {
            ends.insert(key, end);
        }
    }
    assert!(matches!(&ends[&broken], End::Failed(_)));
    assert_eq!(ends[&gone], End::Gone);

    let sim = Simulated::any_brand();
    script(&sim);
    let good = mice.add(&sim, Some(side_does(key(A), None)));
    wait_for(&notices, good, done().1);
}

/// Whoever removes a mouse may end the program right afterwards.
#[test]
fn removing_a_mouse_waits_until_it_is_handed_back() {
    // Without the wait only some of the rounds would notice.
    for _ in 0..20 {
        let dir = Dir::new();
        let sim = g502(telling(true), &dir);
        let (mut mice, notices) = Mice::new();
        let mouse = mice.add(&sim, Some(side_does(key(A), None)));
        wait_for(&notices, mouse, Notice::InUse(Path::Native));
        assert_eq!(dir.owed(), 1);
        mice.service.remove(mouse);
        assert_eq!(dir.owed(), 0);
    }
}

/// Otherwise a command would lie there until the mouse next has something to say.
#[test]
fn a_command_ends_the_wait_for_the_mouse() {
    let (mut mice, _notices) = Mice::new();
    let sim = Simulated::any_brand();
    let mut wakeup: Option<Arc<Wakeup>> = None;
    let reach = |w| {
        wakeup = Some(w);
        sim.access()
    };
    let clock = Arc::new(sim.clock.clone());
    let mouse = mice.reach(reach, clock, None);
    // It does not block, and the simulated mouse does not look at it.
    let fd = wakeup.unwrap().as_fd().try_clone_to_owned().unwrap();
    let mut signal = UnixStream::from(fd);
    assert!(signal.read(&mut [0; 8]).is_err());
    assert!(mice.service.send(mouse, Command::StopMacros));
    assert_eq!(signal.read(&mut [0; 8]).unwrap(), 1);
}

/// Counts how often it is asked.
struct Watched(FakeClock, Arc<AtomicU64>);

impl Clock for Watched {
    fn now(&self) -> Time {
        self.1.fetch_add(1, Ordering::Relaxed);
        self.0.now()
    }
}

/// The one thing that simulated time hides: a loop with nothing to do that runs all the same. So
/// this waits for real, for a moment.
#[test]
fn an_idle_loop_does_not_run() {
    for config in [None, Some(Config::default())] {
        let sim = Simulated::any_brand();
        let looks = Arc::new(AtomicU64::new(0));
        let clock = Arc::new(Watched(sim.clock.clone(), looks.clone()));
        let mouse = MouseLoop::new(sim.access(), clock, config);
        let (commands, receiver) = channel();
        let thread = std::thread::spawn(move || mouse.run(&receiver, |_| {}));
        std::thread::sleep(100 * MS);
        let looks = looks.load(Ordering::Relaxed);
        commands.send(Command::Stop).unwrap();
        assert_eq!(thread.join().unwrap(), End::Stopped);
        assert!(looks < 20, "looked at the clock {looks} times");
    }
}
