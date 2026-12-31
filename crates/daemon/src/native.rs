//! One mouse on the native path. The counterpart of `ratonera_input::GenericMouse`: the driver
//! sees to the mouse, the engine decides, and here the two are connected.
use crate::mouse_loop::PAUSE;
use crate::own_steps::Moved;
use crate::{Access, End, Notice, Status, notice, still_owed};
use ratonera_engine::{Effect, Engine, Event};
use ratonera_input::{Movement, PointerSettings, Presses, Scrolling, VirtualOutput, perform};
use ratonera_model::clock::{Clock, Time};
use ratonera_model::device::Factory;
use ratonera_model::{Config, DpiSettings, LastSteps, Mouse, Path};
use ratonera_proto::{Desired, Error, NativeEvent, NativeMouse};
use std::sync::Arc;
use std::time::Duration;

/// For a mouse that is asleep when it should be handed back (agents/logitech.md).
pub(crate) const HAND_BACK: Duration = Duration::from_secs(5);
/// After taking over or handing back has failed: this long, then twice as long, and so on.
const RETRY: Duration = Duration::from_secs(1);
const RETRIES: u32 = 5;
/// A mouse that moves for this long after its last word does not get through to the driver: while its
/// movement is held it is asked every second, and answers within milliseconds.
const UNHEARD: Duration = Duration::from_millis(1500);

type Result<T> = std::result::Result<T, End>;

pub(crate) struct NativePath {
    mouse: Box<dyn NativeMouse>,
    clock: Arc<dyn Clock>,
    /// `None`: only look.
    engine: Option<Engine>,
    own_dpi: Option<DpiSettings>,
    /// See `moved_alone`.
    moved_from: Option<DpiSettings>,
    /// Exists from the first time the mouse is taken over, because the desktop needs a moment to
    /// notice new devices.
    output: Option<Output>,
    /// From the first press that scrolls until the mouse is handed back or gone, and never without
    /// `output`. Dropping it gives the movement back.
    scrolling: Option<Scrolling>,
    /// False once that has failed, until the mouse is taken over again or comes back.
    can_scroll: bool,
    /// Holding the movement kept the driver from hearing the mouse, until it is taken over again.
    silences: bool,
    /// When it last moved while its movement was held.
    moved_at: Time,
    watched: bool,
    looks: Looks,
    /// See `waits_for_a_hand`. A movement before this changes nothing.
    hand_from: Time,
    want: Want,
    /// The mouse is as it should be: taken over, or handed back when it is not ours.
    settled: bool,
    /// What comes next until then.
    stage: Stage,
    settle_at: Option<Time>,
    tries: Tries,
    /// What we said last: `Notice::Offline` or `Notice::Online`.
    online: bool,
    told: Desired,
}

struct Output {
    /// Dropped before `devices`: whoever copies the settings has to know before the virtual mouse
    /// disappears.
    _settings: Box<dyn PointerSettings>,
    devices: Box<dyn VirtualOutput>,
}

/// At the input node, without taking it: for the buttons of a mouse that is not ours and works by
/// itself, while it is watched, and while the mouse waits for a hand.
enum Looks {
    No,
    /// Again when the mouse comes back, or with the next one who watches.
    Failed,
    Yes(Box<dyn Movement>, Presses),
}

/// Whether the mouse should be ours, if there is an engine.
#[derive(Clone, Copy, PartialEq)]
enum Want {
    Yes,
    /// Too much went wrong, while taking over or later. As `WhenBack`, and when somebody moves the
    /// mouse.
    WhenMoved,
    /// Taking over has failed for good. Again when the mouse comes back or with a configuration.
    WhenBack,
    /// The driver has stopped for good. Again with the next configuration.
    WhenTold,
}

/// The way to a mouse that is ours. One that is not needs all but the last.
#[derive(Clone, Copy, PartialEq)]
enum Stage {
    /// Also what another run of Ratonera left behind when it crashed.
    HandBack,
    OwnDpi,
    TakeOver,
}

/// Failed ones in a row, of taking over or of handing back.
#[derive(Default)]
struct Tries {
    failures: u32,
    told: bool,
}

impl NativePath {
    pub fn new(
        mouse: Box<dyn NativeMouse>,
        clock: Arc<dyn Clock>,
        engine: Option<Engine>,
        watched: bool,
    ) -> Self {
        NativePath {
            settle_at: Some(clock.now()),
            mouse,
            clock,
            engine,
            own_dpi: None,
            moved_from: None,
            output: None,
            scrolling: None,
            can_scroll: true,
            silences: false,
            moved_at: Time::ZERO,
            watched,
            looks: Looks::No,
            hand_from: Time::ZERO,
            want: Want::Yes,
            settled: false,
            stage: Stage::HandBack,
            tries: Tries::default(),
            online: true,
            told: Desired::default(),
        }
    }

    pub fn mouse(&self) -> &Mouse {
        self.mouse.mouse()
    }

    pub fn has_engine(&self) -> bool {
        self.engine.is_some()
    }

    /// A button has changed its DPI while the mouse worked by itself. Said once.
    pub fn moved_alone(&mut self) -> Option<Moved> {
        let before = self.moved_from.take()?;
        let spec = self.mouse().spec.as_ref();
        Some(Moved {
            before,
            now: self.own_dpi.clone()?,
            goes_round: spec.is_some_and(|spec| spec.has(Factory::DpiCycle)),
        })
    }

    pub fn go_on_with(&mut self, steps: LastSteps) {
        if let Some(engine) = &mut self.engine {
            engine.go_on_with(steps);
        }
    }

    pub fn last_steps(&self) -> Option<&LastSteps> {
        self.engine.as_ref().map(Engine::last_steps)
    }

    pub fn status(&self) -> Status {
        let own = self.own_dpi.as_ref();
        let ours = self.engine.as_ref().filter(|_| self.is_ours());
        let settled = ours.filter(|_| self.settled);
        let dpi = settled.and_then(Engine::dpi);
        let rate = settled.and_then(|e| e.profile().report_rate_hz);
        let own_rate = || self.mouse.own_report_rate_hz();
        let chosen = ours.filter(|e| e.chosen_by_button());
        Status {
            in_use: settled.map(|_| Path::Native),
            dpi: dpi.or_else(|| own.and_then(|d| d.stages.get(d.active).copied())),
            is_precise: settled.is_some_and(Engine::is_precise),
            own_dpi: self.own_dpi.clone(),
            report_rate_hz: rate.or_else(own_rate),
            lighting: settled.and_then(Engine::lighting).cloned(),
            battery: self.mouse.battery(),
            plays_macro: ours.is_some_and(Engine::is_looping),
            chosen: chosen.map(|e| e.profile().id.clone()),
            ..Status::default()
        }
    }

    /// Starts using the mouse, or stops with `None`.
    pub fn set_engine(&mut self, engine: Option<Engine>, out: &mut Vec<Notice>) -> Result<()> {
        self.engine_does(Event::ReleaseAll, out)?;
        self.engine = engine;
        self.start_over();
        Ok(())
    }

    /// Only with an engine.
    pub fn set_config(&mut self, config: Config, out: &mut Vec<Notice>) -> Result<()> {
        let now = self.clock.now();
        let Some(engine) = &mut self.engine else {
            return Ok(());
        };
        match engine.set_config(config, now) {
            Ok(effects) => self.carry_out(effects, out)?,
            Err(problems) => out.push(Notice::DoesNotFit(problems)),
        }
        if !self.settled || !self.is_ours() {
            self.start_over();
        } else {
            // Also if nothing has changed: a mouse that is silent is asked again.
            self.mouse.set_desired(self.told.clone());
        }
        Ok(())
    }

    fn start_over(&mut self) {
        self.want = Want::Yes;
        self.tries = Tries::default();
        self.settle_soon();
    }

    fn settle_soon(&mut self) {
        self.settled = false;
        self.stage = Stage::HandBack;
        self.settle_at = Some(self.clock.now());
    }

    /// Taken over, or to be taken over next.
    fn is_ours(&self) -> bool {
        self.engine.is_some() && self.want == Want::Yes
    }

    pub fn step(
        &mut self,
        deadline: Time,
        access: &mut dyn Access,
        out: &mut Vec<Notice>,
    ) -> Result<()> {
        if self.settle_at.is_some_and(|at| at <= self.clock.now()) {
            // It can take seconds, and its waits use up the wake-up of a command sent meanwhile. So
            // back to `MouseLoop::run` after each stage, which looks there before the next wait.
            return self.settle(access, out);
        }
        self.read_node(access, out)?;
        let due = self.engine.as_ref().and_then(Engine::next_deadline);
        // Not read before that, or a mouse that is moved would wake us each time.
        let now = self.clock.now();
        let hand = Some(self.hand_from).filter(|at| now < *at && self.waits_for_a_hand());
        let wake = [due, self.settle_at, hand].into_iter().flatten().min();
        let event = match self
            .mouse
            .next_event(wake.map_or(deadline, |at| at.min(deadline)))
        {
            Ok(event) => event,
            Err(e) => return Err(self.broken(e, out)),
        };
        // It happened before a button went up.
        self.read_node(access, out)?;
        match event {
            None => {
                let now = self.clock.now();
                let effects = self.engine.as_mut().map(|e| e.tick(now));
                self.carry_out(effects.unwrap_or_default(), out)?;
            }
            Some(NativeEvent::Button(b)) => self.engine_does(Event::Button(b), out)?,
            Some(NativeEvent::Offline) => {
                let was_held = self.engine.as_ref().is_some_and(Engine::holds_movement);
                self.engine_does(Event::ReleaseAll, out)?;
                self.let_go();
                self.tell_online(false, out);
                if was_held && self.moved_unheard() {
                    self.silences = true;
                    let what = "this mouse cannot be heard while its movement is held back, so a \
                                button that scrolls while the mouse moves is only a click";
                    out.push(Notice::Problem(what.into()));
                }
            }
            Some(NativeEvent::Online) => {
                self.tell_online(true, out);
                if matches!(self.want, Want::WhenBack | Want::WhenMoved) {
                    self.start_over();
                } else if !self.settled {
                    self.settle_soon();
                }
            }
            Some(NativeEvent::Failed(why)) => out.push(Notice::Problem(why)),
            Some(NativeEvent::Interfered) => out.push(Notice::OtherProgram),
            // One that is ours is asked before each time it is taken over.
            Some(NativeEvent::OwnDpi) if self.is_ours() => {}
            Some(NativeEvent::OwnDpi) => {
                let before = self.own_dpi.clone();
                if let Err(e @ Error::Gone) = self.show_own_dpi() {
                    return Err(self.broken(e, out));
                }
                if self.own_dpi != before {
                    self.moved_from = before;
                }
            }
            Some(NativeEvent::Stopped { why, for_good }) => {
                self.want = match for_good {
                    true => Want::WhenTold,
                    false => Want::WhenMoved,
                };
                self.engine_does(Event::ReleaseAll, out)?;
                self.let_go();
                self.tries = Tries::default();
                self.settle_soon();
                out.push(Notice::Stopped(why));
            }
        }
        self.open_scrolling(access, out);
        Ok(())
    }

    /// What the input node of the mouse has for us, if there is anything that we want from it.
    fn read_node(&mut self, access: &mut dyn Access, out: &mut Vec<Notice>) -> Result<()> {
        if let (Some(scrolling), Some(output)) = (&mut self.scrolling, &mut self.output) {
            match scrolling.read(output.devices.as_mut()) {
                Ok(events) => {
                    for event in events {
                        if matches!(event, Event::Moved { .. }) {
                            self.moved_at = self.clock.now();
                        }
                        self.engine_does(event, out)?;
                    }
                }
                Err(e) => self.cannot_scroll(&e, out),
            }
        }
        let hand = self.waits_for_a_hand() && self.clock.now() >= self.hand_from;
        if hand || self.is_followed() {
            let seen = self.look(access, out);
            if hand && seen {
                self.try_again();
            }
        } else if matches!(self.looks, Looks::Yes(..)) {
            self.stop_looking(out);
        }
        Ok(())
    }

    /// Somebody wants to see the buttons of a mouse that works by itself.
    fn is_followed(&self) -> bool {
        self.watched && !self.is_ours()
    }

    /// The mouse is not as it should be, and nothing more is planned. Asking it for ever would keep it
    /// awake, but whoever moves it wants to use it.
    fn waits_for_a_hand(&self) -> bool {
        let given_up = !self.settled || self.want == Want::WhenMoved;
        self.mouse.is_silent() || self.online && self.settle_at.is_none() && given_up
    }

    /// Once: `tries` goes on where it was, and what was told is not told again.
    fn try_again(&mut self) {
        self.hand_from = self.clock.now() + PAUSE;
        if self.mouse.is_silent() {
            return self.mouse.moved();
        }
        if self.want == Want::WhenMoved {
            self.want = Want::Yes;
            self.tries.failures = RETRIES;
        }
        self.settle_soon();
    }

    fn moved_unheard(&self) -> bool {
        let heard = self.mouse.last_heard();
        heard.is_some_and(|heard| self.moved_at > heard + UNHEARD)
    }

    /// Whether the mouse did anything since the last time.
    fn look(&mut self, access: &mut dyn Access, out: &mut Vec<Notice>) -> bool {
        if matches!(self.looks, Looks::No) {
            let node = access.movement();
            let node = node.and_then(|mut node| node.look().ok().map(|()| node));
            self.looks = node.map_or(Looks::Failed, |node| Looks::Yes(node, Presses::default()));
        }
        let is_followed = self.is_followed();
        let Looks::Yes(node, presses) = &mut self.looks else {
            return false;
        };
        match node.frames() {
            Ok(frames) => {
                if is_followed {
                    let seen = frames.iter();
                    let seen = seen.flat_map(|frame| presses.read(frame, self.mouse.mouse()));
                    out.extend(seen.map(Notice::Pressed));
                }
                !frames.is_empty()
            }
            Err(_) => {
                self.stop_looking(out);
                self.looks = Looks::Failed;
                false
            }
        }
    }

    fn stop_looking(&mut self, out: &mut Vec<Notice>) {
        if let Looks::Yes(_, mut presses) = std::mem::replace(&mut self.looks, Looks::No) {
            out.extend(presses.end().into_iter().map(Notice::Pressed));
        }
    }

    pub fn watch(&mut self, on: bool, out: &mut Vec<Notice>) -> Result<()> {
        self.watched = on;
        if !on || matches!(self.looks, Looks::Failed) {
            self.looks = Looks::No;
        }
        self.engine_does(Event::Watch(on), out)
    }

    /// With the first press that needs it: most people never do.
    fn open_scrolling(&mut self, access: &mut dyn Access, out: &mut Vec<Notice>) {
        let wanted = self.engine.as_ref().is_some_and(Engine::holds_movement);
        let can = self.can_scroll && !self.silences;
        if !wanted || !can || self.scrolling.is_some() || self.output.is_none() {
            return;
        }
        match access.movement() {
            Some(node) => {
                self.scrolling = Some(Scrolling::new(node));
                self.follow_movement(out);
            }
            None => {
                self.can_scroll = false;
                let what = "the movement of this mouse cannot be held back here, so a button that \
                            scrolls while the mouse moves is only a click";
                out.push(Notice::Problem(what.into()));
            }
        }
    }

    /// See "Drag to scroll" in `ratonera_engine`.
    fn follow_movement(&mut self, out: &mut Vec<Notice>) {
        let wanted = self.engine.as_ref().is_some_and(Engine::holds_movement);
        if let (Some(scrolling), Some(output)) = (&mut self.scrolling, &mut self.output)
            && let Err(e) = scrolling.follow(wanted, output.devices.as_mut())
        {
            self.cannot_scroll(&e, out);
        }
    }

    /// The mouse moves the pointer again, and until further notice the button is only a click.
    fn cannot_scroll(&mut self, e: &ratonera_input::Error, out: &mut Vec<Notice>) {
        self.let_go();
        self.can_scroll = false;
        // The driver notices by itself that the mouse is gone.
        if !matches!(e, ratonera_input::Error::Gone) {
            let what = format!("scrolling by moving the mouse does not work: {e}");
            out.push(Notice::Problem(what));
        }
    }

    /// The desktop gets everything from the mouse itself again, whatever is down. Before anything
    /// that takes long, because the left click goes the same way.
    fn let_go(&mut self) {
        if let (Some(mut scrolling), Some(output)) = (self.scrolling.take(), &mut self.output) {
            // What does not work here is done by the kernel when it is dropped.
            let _ = scrolling.stop(output.devices.as_mut());
        }
    }

    /// One stage on the way to a mouse that is as it should be.
    fn settle(&mut self, access: &mut dyn Access, out: &mut Vec<Notice>) -> Result<()> {
        self.settle_at = None;
        self.let_go();
        let ours = self.is_ours();
        if ours {
            self.stop_looking(out);
        } else {
            self.output = None;
            if self.stage == Stage::TakeOver {
                self.stage = Stage::HandBack;
            }
        }
        let (done, next) = match self.stage {
            Stage::HandBack => (self.hand_back(out, HAND_BACK), Some(Stage::OwnDpi)),
            Stage::OwnDpi if !ours => (self.show_own_dpi(), None),
            Stage::OwnDpi => (self.learn_own_dpi(), Some(Stage::TakeOver)),
            Stage::TakeOver => (self.take_over(access), None),
        };
        // A failed one says only here that the mouse went away meanwhile, or came back.
        match &done {
            Err(Error::Gone | Error::Io(_)) => {}
            Err(Error::Offline) => self.tell_online(false, out),
            // Perhaps there was nothing to do, and then nobody has asked the mouse.
            Ok(()) if self.stage != Stage::TakeOver => {}
            _ => self.tell_online(true, out),
        }
        if let (Ok(()), Some(next)) = (&done, next) {
            self.stage = next;
            self.settle_at = Some(self.clock.now());
            return Ok(());
        }
        let error = match done {
            Ok(()) => {
                self.settled = true;
                let failures = std::mem::take(&mut self.tries.failures);
                // If not, it was only given back after it could not be taken over.
                if matches!(self.want, Want::Yes | Want::WhenTold) {
                    self.tries.told = false;
                    let was_given_up = failures > RETRIES;
                    if ours {
                        out.push(Notice::InUse(Path::Native));
                    } else if was_given_up {
                        out.push(Notice::Online);
                    }
                }
                return Ok(());
            }
            Err(e @ Error::Gone) => return Err(self.broken(e, out)),
            Err(e) => e,
        };
        self.stage = Stage::HandBack;
        self.tries.failures += 1;
        // While it is out of reach `Online` brings us back, but it may be back already.
        let away = matches!(error, Error::Offline);
        if !away && !std::mem::replace(&mut self.tries.told, true) {
            // The driver has tried this after its error, but does not say whether it worked.
            let owed = !ours || self.hand_back(out, HAND_BACK).is_err();
            out.push(if owed {
                still_owed(&error)
            } else {
                Notice::Problem(error.to_string())
            });
        }
        // No reason not to hand it back: that is owed, whatever the error.
        let hopeless = ours && matches!(error, Error::Refused(_) | Error::Unsupported(_));
        if !hopeless && self.tries.failures <= RETRIES {
            let wait = RETRY * 2u32.pow(self.tries.failures - 1);
            self.settle_at = Some(self.clock.now() + wait);
        } else if ours && !away {
            // Something may still be owed, which gets tries of its own.
            self.want = if hopeless {
                Want::WhenBack
            } else {
                Want::WhenMoved
            };
            self.tries.failures = 0;
            self.settle_soon();
        }
        Ok(())
    }

    fn tell_online(&mut self, online: bool, out: &mut Vec<Notice>) {
        if self.online != online {
            self.online = online;
            if online {
                self.tries = Tries::default();
                self.can_scroll = true;
                if matches!(self.looks, Looks::Failed) {
                    self.looks = Looks::No;
                }
                out.push(Notice::Online);
            } else {
                out.push(Notice::Offline);
            }
        }
    }

    fn hand_back(
        &mut self,
        out: &mut Vec<Notice>,
        patience: Duration,
    ) -> ratonera_proto::Result<()> {
        let lost = self.mouse.hand_back(self.clock.now() + patience)?;
        out.extend(lost.into_iter().map(Notice::Problem));
        Ok(())
    }

    fn take_over(&mut self, access: &mut dyn Access) -> ratonera_proto::Result<()> {
        if self.output.is_none() {
            // Before the first change in the mouse: without them its buttons would do nothing.
            let devices = access.output(self.mouse.mouse()).map_err(|e| match e {
                ratonera_input::Error::Io(e) => Error::Io(e),
                e => Error::Refused(e.to_string()),
            })?;
            let mut settings = access.pointer_settings();
            settings.copy_to_virtual();
            self.output = Some(Output {
                _settings: settings,
                devices,
            });
        }
        self.can_scroll = true;
        self.silences = false;
        self.told = self.desired();
        self.mouse.take_over(self.told.clone())
    }

    /// Each time, because the mouse was on its own until now and has DPI buttons.
    fn learn_own_dpi(&mut self) -> ratonera_proto::Result<()> {
        self.own_dpi = self.mouse.own_dpi()?;
        if let Some(engine) = &mut self.engine {
            engine.set_own_dpi(self.own_dpi.clone());
        }
        Ok(())
    }

    /// Only to be shown, so the mouse is well without it too.
    fn show_own_dpi(&mut self) -> ratonera_proto::Result<()> {
        match self.learn_own_dpi() {
            Err(e @ (Error::Gone | Error::Offline)) => Err(e),
            _ => Ok(()),
        }
    }

    fn desired(&self) -> Desired {
        self.engine
            .as_ref()
            .map_or_else(Desired::default, |engine| Desired {
                handled: engine.handled(),
                dpi: engine.dpi(),
                report_rate_hz: engine.profile().report_rate_hz,
                lighting: engine.lighting().cloned(),
                watch: engine.is_looping(),
            })
    }

    pub fn engine_does(&mut self, event: Event, out: &mut Vec<Notice>) -> Result<()> {
        let now = self.clock.now();
        match &mut self.engine {
            Some(engine) => {
                let effects = engine.handle(event, now);
                self.carry_out(effects, out)
            }
            None => Ok(()),
        }
    }

    fn carry_out(&mut self, effects: Vec<Effect>, out: &mut Vec<Notice>) -> Result<()> {
        let others = match &mut self.output {
            Some(output) => perform(effects, output.devices.as_mut()),
            // Not in use yet, so nothing can be pressed.
            None => Ok(effects),
        };
        let others = match others {
            Ok(others) => others,
            Err(e) => {
                // Without it nothing can be pressed or released; dropping it releases everything.
                self.let_go();
                self.output = None;
                return Err(self.broken(Error::Refused(e.to_string()), out));
            }
        };
        out.extend(others.into_iter().filter_map(notice));
        let desired = self.desired();
        if self.settled && self.is_ours() && desired != self.told {
            self.mouse.set_desired(desired.clone());
            self.told = desired;
        }
        self.follow_movement(out);
        Ok(())
    }

    /// Releases everything and hands the mouse back. If that fails it stays owed.
    pub fn stop(&mut self, patience: Duration, out: &mut Vec<Notice>) {
        let now = self.clock.now();
        if let (Some(engine), Some(output)) = (&mut self.engine, &mut self.output) {
            let effects = engine.handle(Event::ReleaseAll, now);
            // If this fails, the kernel does it when the output is dropped.
            let _ = perform(effects, output.devices.as_mut());
        }
        self.let_go();
        self.output = None;
        if let Err(e) = self.hand_back(out, patience) {
            out.push(still_owed(&e));
        }
    }

    fn broken(&mut self, e: Error, out: &mut Vec<Notice>) -> End {
        if matches!(e, Error::Gone) {
            // The hand-back needs a new connection.
            self.let_go();
            self.output = None;
            return End::Gone;
        }
        self.stop(HAND_BACK, out);
        End::Failed(e.to_string())
    }
}
