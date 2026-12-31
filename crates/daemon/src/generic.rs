//! One mouse on the generic path. `GenericMouse` does the work; this decides when to open it.
use crate::{Access, End, Notice, Status, notice};
use ratonera_engine::{Effect, Engine, Event};
use ratonera_input::{Error, EventSource, Frame, GenericMouse, Presses};
use ratonera_model::clock::{Clock, Time};
use ratonera_model::{Config, Mouse, Path};
use std::sync::Arc;

type Result<T> = std::result::Result<T, End>;

pub(crate) struct GenericPath {
    /// As seen without opening it.
    pub mouse: Mouse,
    clock: Arc<dyn Clock>,
    state: State,
    watched: bool,
    /// See `Command::FindLeft`.
    with_left: bool,
    looks: Looks,
}

/// At the buttons, while the mouse is watched and not `Open`: that one tells them itself.
enum Looks {
    No,
    /// Again with the next one who watches.
    Failed,
    Yes(Box<dyn EventSource>, Presses),
}

enum State {
    /// The mouse works by itself: nothing is opened unless it is watched.
    Off,
    /// In use, but no profile so far has needed a button, so the mouse is not even opened. After
    /// a failure (`true`) the next profile or configuration tries again: without permission to make
    /// virtual devices, for example.
    Untouched(Box<Engine>, bool),
    /// Kept open from then on, because the desktop needs a moment to notice virtual devices.
    Open(Box<GenericMouse>),
}

impl GenericPath {
    pub fn new(
        mouse: Mouse,
        clock: Arc<dyn Clock>,
        engine: Option<Engine>,
        watched: bool,
        with_left: bool,
    ) -> Self {
        GenericPath {
            mouse,
            clock,
            state: engine.map_or(State::Off, |e| State::Untouched(Box::new(e), false)),
            watched,
            with_left,
            looks: Looks::No,
        }
    }

    pub fn has_engine(&self) -> bool {
        !matches!(self.state, State::Off)
    }

    pub fn status(&self) -> Status {
        let engine = match &self.state {
            State::Off => return Status::default(),
            State::Untouched(engine, _) => engine,
            State::Open(mouse) => mouse.engine(),
        };
        let grabbed = matches!(&self.state, State::Open(mouse) if mouse.is_grabbed());
        let chosen = Some(engine).filter(|e| e.chosen_by_button());
        Status {
            in_use: grabbed.then_some(Path::Generic),
            plays_macro: engine.is_looping(),
            chosen: chosen.map(|e| e.profile().id.clone()),
            ..Status::default()
        }
    }

    /// Nothing to wait for but commands.
    pub fn is_idle(&self) -> bool {
        match &self.state {
            State::Open(mouse) => mouse.is_idle(),
            _ => !self.must_open() && !self.can_look(),
        }
    }

    fn must_open(&self) -> bool {
        matches!(&self.state, State::Untouched(engine, false) if engine.takes_buttons())
    }

    fn can_look(&self) -> bool {
        self.watched && !matches!(self.looks, Looks::Failed)
    }

    pub fn watch(&mut self, on: bool, with_left: bool, out: &mut Vec<Notice>) -> Result<()> {
        self.watched = on;
        if with_left != self.with_left {
            self.with_left = with_left;
            self.stop_looking(out);
        }
        if !on || matches!(self.looks, Looks::Failed) {
            self.looks = Looks::No;
        }
        self.engine_does(Event::Watch(on), out)
    }

    pub fn set_engine(&mut self, engine: Option<Engine>) {
        self.stop();
        self.state = engine.map_or(State::Off, |e| State::Untouched(Box::new(e), false));
    }

    pub fn set_config(&mut self, config: Config, out: &mut Vec<Notice>) -> Result<()> {
        let now = self.clock.now();
        let done = match &mut self.state {
            State::Off => return Ok(()),
            State::Untouched(engine, failed) => {
                *failed = false;
                engine.set_config(config, now).map_err(Error::Config)
            }
            State::Open(mouse) => mouse.set_config(config),
        };
        report(done, out)
    }

    pub fn engine_does(&mut self, event: Event, out: &mut Vec<Notice>) -> Result<()> {
        let now = self.clock.now();
        let done = match &mut self.state {
            State::Off => return Ok(()),
            State::Untouched(engine, failed) => {
                *failed = false;
                Ok(engine.handle(event, now))
            }
            State::Open(mouse) => mouse.handle(event),
        };
        report(done, out)
    }

    pub fn step(
        &mut self,
        deadline: Time,
        access: &mut dyn Access,
        out: &mut Vec<Notice>,
    ) -> Result<()> {
        if self.is_idle() {
            return Ok(());
        }
        if self.must_open() {
            self.stop_looking(out);
            return self.open(access, out);
        }
        match &mut self.state {
            State::Open(mouse) => report(mouse.step(deadline), out),
            _ => self.look(deadline, access, out),
        }
    }

    fn stop_looking(&mut self, out: &mut Vec<Notice>) {
        if let Looks::Yes(_, mut presses) = std::mem::replace(&mut self.looks, Looks::No) {
            out.extend(presses.end().into_iter().map(Notice::Pressed));
        }
    }

    /// The mouse works by itself, so nothing depends on this, and a failure is no news.
    fn look(
        &mut self,
        deadline: Time,
        access: &mut dyn Access,
        out: &mut Vec<Notice>,
    ) -> Result<()> {
        if matches!(self.looks, Looks::No) {
            let source = access.source();
            let presses = match self.with_left {
                true => Presses::with_left(),
                false => Presses::default(),
            };
            self.looks = source.map_or(Looks::Failed, |s| Looks::Yes(s, presses));
        }
        let Looks::Yes(source, presses) = &mut self.looks else {
            return Ok(());
        };
        let mut told = |frame: Frame| {
            let seen = presses.read(&frame, &self.mouse);
            out.extend(seen.into_iter().map(Notice::Pressed));
        };
        match source.next_frame(deadline) {
            Ok(frame) => frame.into_iter().for_each(&mut told),
            Err(Error::Gone) => return Err(End::Gone),
            Err(_) => {
                out.extend(presses.end().into_iter().map(Notice::Pressed));
                self.looks = Looks::Failed;
            }
        }
        Ok(())
    }

    fn open(&mut self, access: &mut dyn Access, out: &mut Vec<Notice>) -> Result<()> {
        let opened = match access.source() {
            // Permission for a new node arrives a moment after the node. Whoever looks for mice
            // sees that, and we do not.
            Err(Error::Io(e)) => return Err(End::Failed(e.to_string())),
            source => source.and_then(|source| Ok((source, access.output(&self.mouse)?))),
        };
        match (opened, std::mem::replace(&mut self.state, State::Off)) {
            (Ok((source, output)), State::Untouched(engine, _)) => {
                let settings = access.pointer_settings();
                let clock = self.clock.clone();
                let mouse = GenericMouse::new(source, output, settings, clock, *engine);
                self.state = State::Open(Box::new(mouse));
                out.push(Notice::InUse(Path::Generic));
                Ok(())
            }
            (Err(Error::Gone), _) => Err(End::Gone),
            (Err(e), State::Untouched(engine, _)) => {
                self.state = State::Untouched(engine, true);
                out.push(Notice::Problem(e.to_string()));
                Ok(())
            }
            (_, state) => {
                self.state = state;
                Ok(())
            }
        }
    }

    pub fn stop(&mut self) {
        if let State::Open(mouse) = std::mem::replace(&mut self.state, State::Off) {
            mouse.stop();
        }
    }
}

/// After any error `GenericMouse` has let go of the mouse already.
fn report(done: ratonera_input::Result<Vec<Effect>>, out: &mut Vec<Notice>) -> Result<()> {
    match done {
        Ok(effects) => out.extend(effects.into_iter().filter_map(notice)),
        Err(Error::Gone) => return Err(End::Gone),
        // A broken device would fail again at once, for ever.
        Err(Error::Io(e)) => return Err(End::Failed(e.to_string())),
        Err(Error::Config(problems)) => out.push(Notice::DoesNotFit(problems)),
        Err(e) => out.push(Notice::Problem(e.to_string())),
    }
    Ok(())
}
