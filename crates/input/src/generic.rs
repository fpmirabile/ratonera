use crate::{
    EV_KEY, EV_MSC, Error, EventSource, Frame, InputEvent, MSC_SCAN, OutputDevice, PointerSettings,
    Presses, Result, VirtualOutput, device_for, has_press, perform, waiting,
};
use ratonera_engine::{Effect, Engine, Event};
use ratonera_model::clock::{Clock, Time};
use ratonera_model::{BTN_LEFT, ButtonEvent, ButtonId, Config};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Grab {
    /// Not since the last change in what we need.
    NotTried,
    /// Tried while a button was down. Try again when a button moves.
    Waiting,
    /// Something else is wrong. Nothing happens until the next profile or configuration.
    Failed,
    Done,
}

/// One mouse on the generic path, from its input node to the virtual devices. One thread owns it
/// and calls `step` in a loop.
///
/// Every method that returns effects has already sent those that are input. The caller does the
/// rest: profile changes and programs to launch.
///
/// After an error nothing is held and the mouse works by itself. `Error::Gone` is final; after
/// any other, go on calling `step`: the buttons are taken again with the next profile or
/// configuration. Effects from the step that failed are lost, so read `engine` again.
pub struct GenericMouse {
    source: Box<dyn EventSource>,
    /// Before `output`, because this is the order in which they are dropped: whoever copies the
    /// settings has to know before the virtual mouse disappears.
    settings: Box<dyn PointerSettings>,
    output: Box<dyn VirtualOutput>,
    clock: Arc<dyn Clock>,
    engine: Engine,
    /// The mouse buttons of this node by Linux code. `keys` are not among them, so nothing here
    /// ever acts on what is typed.
    names: BTreeMap<u16, ButtonId>,
    /// `SourceInfo::keyboard_keys`.
    keys: BTreeSet<u16>,
    /// Buttons of this node that the active profile takes over.
    handled: BTreeSet<u16>,
    grab: Grab,
    /// Physical buttons that went down as handled: the engine gets their release too.
    for_engine: BTreeSet<u16>,
    /// Physical buttons and keys that are down and were passed on.
    passed_on: BTreeSet<u16>,
    /// Told while the mouse is not grabbed, when the engine gets none of its buttons.
    seen: Presses,
    /// What the engine holds on the same virtual device to which the hand's own press of it goes.
    by_engine: BTreeSet<u16>,
}

impl GenericMouse {
    /// `output` must exist already for as long as the desktop needs to notice it. The engine must
    /// be made for the mouse of `source`; one that comes from `stop` will do.
    pub fn new(
        source: Box<dyn EventSource>,
        output: Box<dyn VirtualOutput>,
        settings: Box<dyn PointerSettings>,
        clock: Arc<dyn Clock>,
        engine: Engine,
    ) -> Self {
        let name = |code: &u16| (*code, engine.mouse().canonical(&ButtonId::Linux(*code)));
        let keys = source.info().keyboard_keys();
        let mut mouse = GenericMouse {
            names: source.info().keys.difference(&keys).map(name).collect(),
            keys,
            source,
            output,
            settings,
            clock,
            engine,
            handled: BTreeSet::new(),
            grab: Grab::NotTried,
            for_engine: BTreeSet::new(),
            passed_on: BTreeSet::new(),
            seen: Presses::default(),
            by_engine: BTreeSet::new(),
        };
        mouse.update_handled();
        mouse
    }

    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    /// Its events are held back right now.
    pub fn is_grabbed(&self) -> bool {
        self.grab == Grab::Done
    }

    /// True when `step` has nothing to do until the profile or the configuration changes. Not
    /// calling it then saves waking up for every movement; `find::Watch` tells when the mouse is
    /// gone.
    pub fn is_idle(&self) -> bool {
        let untouched = match self.grab {
            Grab::Failed => true,
            Grab::Done => false,
            Grab::NotTried | Grab::Waiting => self.handled.is_empty(),
        };
        untouched && !self.engine.is_watched() && self.engine.next_deadline().is_none()
    }

    /// Waits for the mouse, or for the engine, but not longer than `deadline`. Returns at once
    /// after giving the mouse back, because `is_idle` may then be true.
    pub fn step(&mut self, deadline: Time) -> Result<Vec<Effect>> {
        let mut others = vec![];
        let done = self.try_step(deadline, &mut others);
        self.or_let_go(done)?;
        Ok(others)
    }

    /// Everything but the buttons, which come from the mouse.
    pub fn handle(&mut self, event: Event) -> Result<Vec<Effect>> {
        let release = match event {
            Event::ReleaseAll => true,
            // The engine releases nothing the second time.
            Event::Lock(on) => on && !self.engine.is_locked(),
            _ => false,
        };
        let changes_handled = matches!(event, Event::Listen(_) | Event::Watch(_));
        if matches!(event, Event::Watch(_)) {
            self.seen = Presses::default();
            if self.is_idle() {
                // Nobody has read what the mouse did until now. If this fails, `step` says so.
                let _ = waiting(self.source.as_mut());
            }
        }
        let mut others = vec![];
        let effects = self.engine.handle(event, self.clock.now());
        if changes_handled {
            self.update_handled();
        }
        let mut done = self.send(effects, &mut others);
        if release && done.is_ok() {
            done = self.release_passed_on();
        }
        self.or_let_go(done)?;
        Ok(others)
    }

    /// `Error::Config` changes nothing at all.
    pub fn set_config(&mut self, config: Config) -> Result<Vec<Effect>> {
        let effects = self.engine.set_config(config, self.clock.now())?;
        self.update_handled();
        let mut others = vec![];
        let done = self.send(effects, &mut others);
        self.or_let_go(done)?;
        Ok(others)
    }

    /// Releases everything and gives the mouse back. The engine remembers the profile and the DPI
    /// steps, for when the mouse returns.
    pub fn stop(mut self) -> Engine {
        if self.is_grabbed() {
            // Nobody else gets what the hand did last, and it can be a left click.
            let frames = waiting(self.source.as_mut()).unwrap_or_default();
            let mut others = vec![];
            let _ = { frames.into_iter() }.try_for_each(|frame| self.frame(frame, &mut others));
        }
        self.let_go();
        self.engine
    }

    fn or_let_go(&mut self, done: Result<()>) -> Result<()> {
        if done.is_err() {
            self.let_go();
            self.grab = Grab::Failed;
        }
        done
    }

    /// Cannot fail halfway: what does not work here is done by the kernel when we close.
    fn let_go(&mut self) {
        let now = self.clock.now();
        let effects = self.engine.handle(Event::ReleaseAll, now);
        let _ = self.send(effects, &mut vec![]);
        let _ = self.release_passed_on();
        let _ = self.source.ungrab();
    }

    fn try_step(&mut self, deadline: Time, others: &mut Vec<Effect>) -> Result<()> {
        if self.settle_grab(others)? {
            return Ok(());
        }
        let due = self.engine.next_deadline();
        let frame = self
            .source
            .next_frame(due.map_or(deadline, |due| due.min(deadline)))?;
        let effects = self.engine.tick(self.clock.now());
        self.send(effects, others)?;
        let Some(frame) = frame else { return Ok(()) };
        if self.grab == Grab::Done {
            return self.frame(frame, others);
        }
        // The desktop has this frame already.
        if self.engine.is_watched() {
            let seen = self.seen.read(&frame, self.engine.mouse());
            others.extend(seen.into_iter().map(Effect::Pressed));
        }
        // It tells when to try again.
        if self.grab == Grab::Waiting && frame.iter().any(|e| e.kind == EV_KEY) {
            self.grab = Grab::NotTried;
        }
        Ok(())
    }

    /// True when it gave the mouse back.
    fn settle_grab(&mut self, others: &mut Vec<Effect>) -> Result<bool> {
        if !self.handled.is_empty() && self.grab == Grab::NotTried {
            match self.source.grab() {
                Ok(()) => {
                    self.grab = Grab::Done;
                    others.extend(self.seen.end().into_iter().map(Effect::Pressed));
                    self.settings.copy_to_virtual();
                }
                Err(Error::ButtonHeld) => self.grab = Grab::Waiting,
                Err(e) => return Err(e),
            }
        }
        // Give the mouse back, with no button down and nothing left to read.
        while self.handled.is_empty()
            && self.grab == Grab::Done
            && self.for_engine.is_empty()
            && self.passed_on.is_empty()
        {
            match self.source.next_frame(Time::ZERO)? {
                Some(frame) => self.frame(frame, others)?,
                None => {
                    self.source.ungrab()?;
                    self.grab = Grab::NotTried;
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    fn frame(&mut self, frame: Frame, others: &mut Vec<Effect>) -> Result<()> {
        let mut to_mouse = Frame::with_capacity(frame.len());
        let mut to_keyboard = vec![];
        let mut buttons = vec![];
        // Decided before the buttons of this frame, which moved while they were as before.
        let mut moved = self.engine.holds_movement().then_some((0, 0));
        for e in frame {
            if moved.as_mut().is_some_and(|(x, y)| e.moves(x, y)) {
                continue;
            }
            if e.kind != EV_KEY {
                to_mouse.push(e);
                continue;
            }
            let scan = to_mouse.pop_if(|e| (e.kind, e.code) == (EV_MSC, MSC_SCAN));
            if self.passes(e, &mut buttons) {
                let pass = match self.device_of(e.code) {
                    OutputDevice::Mouse => &mut to_mouse,
                    OutputDevice::Keyboard => &mut to_keyboard,
                };
                pass.extend(scan);
                pass.push(e);
            }
        }
        // Keys first, so that Ctrl counts for a click in the same frame.
        let clicks = moved.is_some() && has_press(&to_mouse);
        for (device, pass) in [
            (OutputDevice::Keyboard, to_keyboard),
            (OutputDevice::Mouse, to_mouse),
        ] {
            if !pass.is_empty() {
                self.output.emit(device, &pass)?;
            }
        }
        if let Some((x, y)) = moved.filter(|moved| *moved != (0, 0)) {
            let effects = self.engine.handle(Event::Moved { x, y }, self.clock.now());
            self.send(effects, others)?;
        }
        if clicks {
            let effects = self.engine.handle(Event::EndScrolling, self.clock.now());
            self.send(effects, others)?;
        }
        for button in buttons {
            let now = self.clock.now();
            let effects = self.engine.handle(Event::Button(button), now);
            self.send(effects, others)?;
        }
        Ok(())
    }

    /// Where a button or key of the hand is passed on to.
    fn device_of(&self, code: u16) -> OutputDevice {
        if self.keys.contains(&code) {
            OutputDevice::Keyboard
        } else {
            OutputDevice::Mouse
        }
    }

    /// Whether a key event goes on. If it is for the engine, it is added to `buttons`.
    fn passes(&mut self, e: InputEvent, buttons: &mut Vec<ButtonEvent>) -> bool {
        // 0 is up, 1 is down and 2 is the kernel repeating a held key, which the engine never gets.
        let ours = match e.value {
            0 => self.for_engine.remove(&e.code),
            1 if self.handled.contains(&e.code) => {
                self.for_engine.insert(e.code);
                true
            }
            _ => false,
        };
        if ours {
            buttons.push(ButtonEvent {
                button: self.names[&e.code].clone(),
                down: e.value == 1,
            });
            return false;
        }
        let known = match e.value {
            0 => self.passed_on.remove(&e.code),
            1 => self.passed_on.insert(e.code),
            _ => self.passed_on.contains(&e.code),
        };
        known && !self.by_engine.contains(&e.code)
    }

    fn send(&mut self, effects: Vec<Effect>, others: &mut Vec<Effect>) -> Result<()> {
        let mut send = Vec::with_capacity(effects.len());
        for effect in effects {
            match effect {
                Effect::Key { code, down } if device_for(code) == self.device_of(code) => {
                    if down {
                        self.by_engine.insert(code);
                    } else {
                        self.by_engine.remove(&code);
                    }
                    // The hand holds the same one: it stays down until both let go.
                    if self.passed_on.contains(&code) {
                        continue;
                    }
                }
                Effect::ProfileChanged(_) => self.update_handled(),
                _ => {}
            }
            send.push(effect);
        }
        others.extend(perform(send, self.output.as_mut())?);
        Ok(())
    }

    fn release_passed_on(&mut self) -> Result<()> {
        self.for_engine.clear();
        for code in std::mem::take(&mut self.passed_on) {
            let up = InputEvent::key(code, false);
            self.output.emit(self.device_of(code), &[up])?;
        }
        Ok(())
    }

    fn update_handled(&mut self) {
        // One is not taken from the desktop only to tell what it does.
        let mut wanted = self.engine.handled();
        if !self.engine.takes_buttons() {
            wanted.clear();
        }
        let ours = self.names.iter().filter(|(_, id)| wanted.contains(id));
        self.handled = ours.map(|(code, _)| *code).collect();
        // Validation refuses this already, but a lost left click is the one unforgivable mistake.
        self.handled.remove(&BTN_LEFT);
        if self.grab != Grab::Done {
            self.grab = Grab::NotTried;
        }
    }
}
