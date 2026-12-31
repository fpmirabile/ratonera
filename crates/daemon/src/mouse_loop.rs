use crate::generic::GenericPath;
use crate::native::{HAND_BACK, NativePath};
use crate::own_steps::{Moved, Slow};
use crate::{Access, Command, End, Notice, Status, engine, still_owed};
use ratonera_engine::{Engine, Event};
use ratonera_input::EventSource;
use ratonera_model::clock::{Clock, Time};
use ratonera_model::ipc::Unavailable;
use ratonera_model::{Config, DESKTOP, LastSteps, Mouse, Path, ProfileId};
use ratonera_proto::{Error, NativeEvent, NativeMouse};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

/// For waits that only the mouse or a command should end: one needless look a day costs nothing.
const FAR: Duration = Duration::from_secs(24 * 3600);
/// A mouse that has not said anything by then is asleep. The driver waits for its first answer a
/// little over two seconds in any case.
const ASLEEP: Duration = Duration::from_secs(3);
/// How often to open a mouse that is there but does not answer as it should, before leaving it
/// alone until the next configuration, or until somebody moves it. With every answer lost, the
/// driver takes about three seconds for each, and a disturbed radio gets the better part of a minute.
const OPENINGS: u32 = 15;
/// One that we no longer ask by ourselves is asked when it is moved, but this seldom.
pub(crate) const PAUSE: Duration = Duration::from_secs(60);
/// How often to try to hand back a mouse whose buttons are not ours, before it is used without that.
const HAND_BACKS: u32 = 5;
/// Trouble that lasts longer is told while we go on trying. Together with one more opening this
/// stays within about 15 seconds.
const PATIENCE: Duration = Duration::from_secs(5);
/// logind lets the computer sleep after five seconds at the latest, and there may be many mice.
const SHORT_HAND_BACK: Duration = Duration::from_secs(1);

/// Everything for one connected mouse, from the moment it was found until it is gone.
///
/// Dropping it cleans nothing up, just as a crash. The mouse then waits for its hand-back, which
/// the next loop for it does first, with or without a configuration.
pub struct MouseLoop {
    access: Box<dyn Access>,
    clock: Arc<dyn Clock>,
    /// `None`: only look.
    config: Option<Config>,
    /// The last one chosen from outside.
    profile: Option<ProfileId>,
    locked: bool,
    watched: bool,
    /// As in `Status`, while there is no engine that knows better.
    steps: LastSteps,
    slow: Option<Slow>,
    /// See `Command::FindLeft`.
    with_left: bool,
    rests: bool,
    path: Way,
    /// A movement of a mouse that sleeps changes nothing before this.
    hand_from: Time,
    trouble: Trouble,
    /// As in the last `Notice::Unavailable`.
    limits: Vec<Unavailable>,
    notices: Vec<Notice>,
    /// Opened since `take_news` was last called.
    reached: Option<Box<Mouse>>,
    /// As in the last `Notice::Now`.
    status: Status,
}

/// Openings in a row that failed although the mouse is there.
#[derive(Default)]
struct Trouble {
    openings: u32,
    /// When the first of them began.
    since: Time,
    told: bool,
    /// The input node of a mouse that we have given up, and until when it is no news that it moves.
    /// If it cannot be read, only a command brings the mouse back.
    given_up: Option<(Box<dyn EventSource>, Time)>,
}

enum Way {
    /// Not known yet.
    Unknown {
        said_asleep: bool,
    },
    /// The driver knows the mouse but does not offer its buttons, and there is no other way to
    /// them. It listens, because that can be over once the mouse was switched off and on.
    Closed(Box<dyn NativeMouse>),
    Native(Box<NativePath>),
    Generic(Box<GenericPath>),
}

impl MouseLoop {
    pub fn new(access: Box<dyn Access>, clock: Arc<dyn Clock>, config: Option<Config>) -> Self {
        MouseLoop {
            access,
            clock,
            config,
            profile: None,
            locked: false,
            watched: false,
            steps: LastSteps::new(),
            slow: None,
            with_left: false,
            rests: false,
            path: Way::Unknown { said_asleep: false },
            hand_from: Time::ZERO,
            trouble: Trouble::default(),
            limits: vec![],
            notices: vec![],
            reached: None,
            status: Status::default(),
        }
    }

    /// Goes on with the steps that a loop before this one had.
    pub fn with_steps(self, steps: LastSteps) -> Self {
        MouseLoop { steps, ..self }
    }

    /// Until the mouse is gone or a command says stop. Whoever sends a command uses the `Waker`
    /// afterwards.
    pub fn run(mut self, commands: &Receiver<Command>, mut tell: impl FnMut(Notice)) -> End {
        loop {
            let idle = self.is_idle();
            let command = if idle {
                commands.recv().map_err(|_| TryRecvError::Disconnected)
            } else {
                commands.try_recv()
            };
            let done = match command {
                Ok(command) => self.handle(command),
                Err(TryRecvError::Disconnected) => self.handle(Command::Stop),
                Err(TryRecvError::Empty) => self.step(self.clock.now() + FAR),
            };
            self.take_news().into_iter().for_each(&mut tell);
            if let Err(end) = done {
                return end;
            }
        }
    }

    pub fn take_notices(&mut self) -> Vec<Notice> {
        std::mem::take(&mut self.notices)
    }

    /// The notices, and before and after them what only a `Service` tells.
    pub fn take_news(&mut self) -> Vec<Notice> {
        let reached = self.reached.take().map(Notice::Reached);
        let mut news: Vec<_> = reached.into_iter().chain(self.take_notices()).collect();
        let status = Status {
            rests: self.rests,
            steps: self.last_steps().clone(),
            ..match &self.path {
                Way::Unknown { .. } | Way::Closed(_) => Status {
                    // The last ones known.
                    battery: self.status.battery,
                    own_dpi: self.status.own_dpi.clone(),
                    ..Status::default()
                },
                Way::Native(path) => path.status(),
                Way::Generic(path) => path.status(),
            }
        };
        if status != self.status {
            self.status = status.clone();
            news.push(Notice::Now(status));
        }
        news
    }

    /// While Ratonera is paused, for example.
    fn moved_alone(&mut self, moved: &Moved) {
        let mut steps = self.last_steps().clone();
        let profile = self.profile.as_ref().unwrap_or(&DESKTOP);
        moved.note(&mut steps, profile, &mut self.slow);
        self.steps.clone_from(&steps);
        if let Way::Native(path) = &mut self.path {
            path.go_on_with(steps);
        }
    }

    /// The generic path has no DPI.
    fn last_steps(&self) -> &LastSteps {
        match &self.path {
            Way::Native(path) => path.last_steps().unwrap_or(&self.steps),
            _ => &self.steps,
        }
    }

    /// `step` has nothing to do before the next command. A mouse that is unplugged meanwhile is
    /// noticed only by whoever looks for mice, who then sends `Stop`.
    pub fn is_idle(&self) -> bool {
        match &self.path {
            Way::Unknown { .. } => self.rests || self.trouble.openings >= OPENINGS,
            Way::Closed(_) | Way::Native(_) => false,
            Way::Generic(path) => path.is_idle(),
        }
    }

    /// Waits for the mouse and does what is due, not much longer than `deadline`: taking over or
    /// handing back can take some seconds.
    pub fn step(&mut self, deadline: Time) -> Result<(), End> {
        let out = &mut self.notices;
        match &mut self.path {
            Way::Unknown { .. } if self.rests => Ok(()),
            Way::Unknown { .. } if self.trouble.given_up.is_some() => {
                self.wait_for_a_hand(deadline)
            }
            Way::Unknown { .. } => self.reach(deadline),
            Way::Closed(mouse) => match mouse.next_event(deadline) {
                // `reach` waits until it is back and opens it anew.
                Ok(Some(NativeEvent::Offline)) => {
                    self.path = Way::Unknown { said_asleep: false };
                    self.asleep();
                    Ok(())
                }
                Ok(_) => Ok(()),
                Err(Error::Gone) => Err(End::Gone),
                Err(e) => Err(End::Failed(e.to_string())),
            },
            Way::Native(path) => {
                let done = path.step(deadline, self.access.as_mut(), out);
                if let Some(moved) = path.moved_alone() {
                    self.moved_alone(&moved);
                }
                done
            }
            Way::Generic(path) => path.step(deadline, self.access.as_mut(), out),
        }
    }

    pub fn handle(&mut self, command: Command) -> Result<(), End> {
        match command {
            Command::Config(config) => {
                let is_the_same = config.is_some() && self.config == config;
                self.config = config;
                self.slow = None;
                self.apply_config()?;
                if is_the_same {
                    // Also of a mouse that sleeps, without an engine.
                    let profile = self.profile.as_ref().unwrap_or(&DESKTOP);
                    self.steps.remove(profile);
                    self.engine_does(Event::SavedDpi)?;
                }
                Ok(())
            }
            Command::Profile(id) => {
                self.profile = Some(id.clone());
                self.engine_does(Event::SelectProfile(id))
            }
            Command::StopMacros => self.engine_does(Event::StopMacros),
            Command::Listen(on) => self.engine_does(Event::Listen(on)),
            Command::Watch(on) => self.watch(on, false),
            Command::FindLeft => self.watch(true, true),
            Command::HoldKey(key, down) => self.engine_does(Event::HoldKey { key, down }),
            Command::ForgetSteps(profiles) => {
                self.steps.retain(|id, _| !profiles.contains(id));
                self.engine_does(Event::ForgetSteps(profiles))
            }
            Command::Lock(on) => {
                self.locked = on;
                self.engine_does(Event::Lock(on))
            }
            Command::Rest(on) => {
                if on && !self.rests {
                    // One that is asleep stays owed: the computer does not wait for it.
                    self.stop(SHORT_HAND_BACK);
                    self.steps = self.last_steps().clone();
                    self.path = Way::Unknown { said_asleep: false };
                    self.trouble = Trouble::default();
                }
                self.rests = on;
                Ok(())
            }
            Command::Stop => {
                self.stop(HAND_BACK);
                Err(End::Stopped)
            }
        }
    }

    fn watch(&mut self, on: bool, with_left: bool) -> Result<(), End> {
        (self.watched, self.with_left) = (on, with_left);
        match &mut self.path {
            Way::Unknown { .. } | Way::Closed(_) => Ok(()),
            Way::Native(path) => path.watch(on, &mut self.notices),
            Way::Generic(path) => path.watch(on, with_left, &mut self.notices),
        }
    }

    fn stop(&mut self, patience: Duration) {
        match &mut self.path {
            Way::Unknown { .. } | Way::Closed(_) => {}
            Way::Native(path) => path.stop(patience, &mut self.notices),
            Way::Generic(path) => path.stop(),
        }
    }

    fn engine_does(&mut self, event: Event) -> Result<(), End> {
        match &mut self.path {
            Way::Unknown { .. } | Way::Closed(_) => Ok(()),
            Way::Native(path) => path.engine_does(event, &mut self.notices),
            Way::Generic(path) => path.engine_does(event, &mut self.notices),
        }
    }

    fn apply_config(&mut self) -> Result<(), End> {
        let (mouse, running) = match &self.path {
            Way::Unknown { .. } => {
                self.trouble = Trouble::default();
                return Ok(());
            }
            Way::Closed(_) => {
                self.path = Way::Unknown { said_asleep: false };
                return Ok(());
            }
            Way::Native(path) => (path.mouse().clone(), path.has_engine()),
            Way::Generic(path) => (path.mouse.clone(), path.has_engine()),
        };
        if let (true, Some(config)) = (running, self.config.clone()) {
            return match &mut self.path {
                Way::Unknown { .. } | Way::Closed(_) => Ok(()),
                Way::Native(path) => path.set_config(config, &mut self.notices),
                Way::Generic(path) => path.set_config(config, &mut self.notices),
            };
        }
        self.steps = self.last_steps().clone();
        let engine = self.new_engine(&mouse);
        match &mut self.path {
            Way::Unknown { .. } | Way::Closed(_) => {}
            Way::Native(path) => path.set_engine(engine, &mut self.notices)?,
            Way::Generic(path) => path.set_engine(engine),
        }
        Ok(())
    }

    /// `None` without a configuration, or with one that does not fit this mouse.
    fn new_engine(&mut self, mouse: &Mouse) -> Option<Engine> {
        let config = self.config.clone()?;
        let profile = self.profile.as_ref();
        match engine(mouse, config, profile, self.locked, self.watched) {
            Ok(mut engine) => {
                engine.go_on_with(self.steps.clone());
                Some(engine)
            }
            Err(problems) => {
                self.notices.push(Notice::DoesNotFit(problems));
                None
            }
        }
    }

    /// Somebody moves the mouse that we have given up, so it is awake, and worth another opening.
    fn wait_for_a_hand(&mut self, deadline: Time) -> Result<(), End> {
        let Some((node, pause)) = &mut self.trouble.given_up else {
            return Ok(());
        };
        match node.next_frame(deadline) {
            Ok(Some(_)) if self.clock.now() >= *pause => {
                self.trouble.given_up = None;
                self.reach(deadline)
            }
            Ok(_) => Ok(()),
            Err(ratonera_input::Error::Gone) => Err(End::Gone),
            Err(_) => {
                self.trouble.given_up = None;
                self.trouble.openings = OPENINGS;
                Ok(())
            }
        }
    }

    /// Native if the mouse offers it. The driver only reads until then.
    fn reach(&mut self, deadline: Time) -> Result<(), End> {
        let start = self.clock.now();
        let mut hand = None;
        let until = match self.path {
            // It may have been silent for so long that nobody asks it any more. Whoever moves it ends
            // the wait, and it is opened anew.
            Way::Unknown { said_asleep: true } if start >= self.hand_from => {
                hand = self.access.movement();
                hand = hand.and_then(|mut node| node.look().ok().map(|()| node));
                deadline
            }
            Way::Unknown { said_asleep: true } => deadline.min(self.hand_from),
            // Short, so that a mouse that is asleep is reported.
            _ => deadline.min(start + ASLEEP),
        };
        let opened = self.access.native(until);
        let moved = hand.is_some_and(|mut node| node.frames().is_ok_and(|all| !all.is_empty()));
        if moved {
            self.hand_from = self.clock.now() + PAUSE;
        }
        let mut native = match opened {
            None | Some(Err(Error::Unsupported(_))) => {
                if self.use_generic() {
                    return Ok(());
                }
                let what = "the buttons of this mouse cannot be changed yet";
                return Err(End::Failed(what.into()));
            }
            Some(Ok(mouse)) => mouse,
            Some(Err(Error::Offline)) => {
                self.asleep();
                return Ok(());
            }
            // By a hand, or by a command, which `run` looks at now.
            Some(Err(Error::Woken)) => return Ok(()),
            Some(Err(Error::Gone)) => return Err(End::Gone),
            Some(Err(e)) if is_passing(&e) => {
                self.failed(start, Notice::Problem(e.to_string()));
                return Ok(());
            }
            Some(Err(e)) => return Err(End::Failed(e.to_string())),
        };
        if native.limits() != self.limits {
            self.limits = native.limits().to_vec();
            self.notices.push(Notice::Unavailable(self.limits.clone()));
        }
        self.reached = Some(Box::new(native.mouse().clone()));
        if matches!(self.path, Way::Unknown { said_asleep: true }) {
            // Said now, because it can go away again before it is ready.
            self.path = Way::Unknown { said_asleep: false };
            self.trouble.told = false;
            self.notices.push(Notice::Online);
        }
        let buttons = &native.mouse().capabilities.buttons;
        if buttons.as_ref().is_some_and(|b| b.path == Path::Native) {
            let mouse = native.mouse().clone();
            let engine = self.new_engine(&mouse);
            self.awake();
            let path = NativePath::new(native, self.clock.clone(), engine, self.watched);
            self.path = Way::Native(Box::new(path));
            return Ok(());
        }
        // An earlier run may have used it natively, perhaps with a device file that is gone.
        match native.hand_back(self.clock.now() + HAND_BACK) {
            Ok(lost) => self.notices.extend(lost.into_iter().map(Notice::Problem)),
            Err(Error::Offline) => {
                self.asleep();
                return Ok(());
            }
            Err(Error::Gone) => return Err(End::Gone),
            Err(e) if is_passing(&e) => {
                self.failed(start, still_owed(&e));
                if self.trouble.openings < HAND_BACKS {
                    return Ok(());
                }
                // They can fail quickly.
                if !self.trouble.told {
                    self.notices.push(still_owed(&e));
                }
                // The restore stays owed, so no `Online` may follow as if this was over.
                self.trouble = Trouble::default();
            }
            Err(e) => self.notices.push(still_owed(&e)),
        }
        if !self.use_generic() {
            self.awake();
            self.path = Way::Closed(native);
        }
        Ok(())
    }

    /// False when that path may not have this mouse.
    fn use_generic(&mut self) -> bool {
        let Some(mouse) = self.access.generic() else {
            return false;
        };
        self.reached = Some(Box::new(mouse.clone()));
        let engine = self.new_engine(&mouse);
        self.awake();
        let path = GenericPath::new(
            mouse,
            self.clock.clone(),
            engine,
            self.watched,
            self.with_left,
        );
        self.path = Way::Generic(Box::new(path));
        true
    }

    /// An opening that began at `start`. The user hears of it once.
    fn failed(&mut self, start: Time, problem: Notice) {
        let trouble = &mut self.trouble;
        if trouble.openings == 0 {
            trouble.since = start;
        }
        trouble.openings += 1;
        let lasted = self.clock.now().saturating_sub(trouble.since);
        if !trouble.told && (lasted >= PATIENCE || trouble.openings >= OPENINGS) {
            trouble.told = true;
            self.notices.push(problem);
        }
        if trouble.openings >= OPENINGS
            && let Ok(node) = self.access.source()
        {
            trouble.given_up = Some((node, self.clock.now() + PAUSE));
            // One more, whenever that is.
            trouble.openings = OPENINGS - 1;
        }
    }

    fn asleep(&mut self) {
        self.trouble = Trouble::default();
        if matches!(self.path, Way::Unknown { said_asleep: false }) {
            self.path = Way::Unknown { said_asleep: true };
            self.notices.push(Notice::Offline);
        }
    }

    fn awake(&mut self) {
        if self.trouble.told || matches!(self.path, Way::Unknown { said_asleep: true }) {
            self.notices.push(Notice::Online);
        }
    }
}

/// A lost or garbled message, or a mouse that is busy, says nothing about the next time.
fn is_passing(e: &Error) -> bool {
    matches!(e, Error::Timeout | Error::Device { .. } | Error::Invalid(_))
}
