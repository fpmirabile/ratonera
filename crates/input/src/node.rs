//! What the native path does with the input node of its mouse: it scrolls with the movement, and it
//! sees the buttons of a mouse that works by itself.
use crate::{
    EV_KEY, Error, Frame, InputEvent, Movement, OutputDevice, Result, VirtualOutput, has_press,
};
use ratonera_engine::Event;
use ratonera_model::{ButtonEvent, ButtonId, Mouse};
use std::collections::BTreeSet;

/// Holds the movement of a mouse for as long as its engine says so (`Engine::holds_movement`), and
/// passes on at once everything else that is held with it.
///
/// After an error call `stop`, and drop it: that lets go in any case.
///
/// The same button from the engine and from the hand at the same moment is up when the first of them
/// lets go. [accepted: two hands on the left button while scrolling]
pub struct Scrolling {
    node: Box<dyn Movement>,
    /// Its `keyboard_keys`. The virtual mouse has all else that it can send.
    keys: BTreeSet<u16>,
    hold: Hold,
    /// Buttons and keys that are down and were passed on.
    passed_on: BTreeSet<u16>,
}

#[derive(Clone, Copy, PartialEq)]
enum Hold {
    No,
    /// Not possible while a button is down, and not tried again before the next press.
    Refused,
    Yes,
    /// No longer wanted, but the desktop has a button down from us and would never see its release.
    /// Until then the movement is passed on too.
    Ending,
}

impl Scrolling {
    pub fn new(node: Box<dyn Movement>) -> Self {
        Scrolling {
            keys: node.keyboard_keys(),
            node,
            hold: Hold::No,
            passed_on: BTreeSet::new(),
        }
    }

    /// What the engine wants now. Call it after everything that the engine did.
    pub fn follow(&mut self, wanted: bool, output: &mut dyn VirtualOutput) -> Result<()> {
        match (wanted, self.hold) {
            (true, Hold::No) => {
                self.hold = Hold::Refused;
                match self.node.hold() {
                    Ok(()) => self.hold = Hold::Yes,
                    Err(Error::ButtonHeld) => {}
                    Err(e) => return Err(e),
                }
            }
            (true, Hold::Ending) => self.hold = Hold::Yes,
            (false, Hold::Refused) => self.hold = Hold::No,
            (false, Hold::Yes) => {
                self.hold = Hold::Ending;
                self.end(output)?;
            }
            _ => {}
        }
        Ok(())
    }

    /// What has arrived: passes on what is not ours, and returns what is for the engine. Call it
    /// before and after each wait for the mouse, and before the engine gets what the wait has brought.
    pub fn read(&mut self, output: &mut dyn VirtualOutput) -> Result<Vec<Event>> {
        match self.hold {
            Hold::No | Hold::Refused => return Ok(vec![]),
            Hold::Ending => return self.end(output).map(|()| vec![]),
            Hold::Yes => {}
        }
        let mut events = vec![];
        for mut frame in self.node.frames()? {
            let (mut x, mut y) = (0, 0);
            frame.retain(|e| !e.moves(&mut x, &mut y));
            let clicks = self.pass_on(frame, output)?;
            if (x, y) != (0, 0) {
                events.push(Event::Moved { x, y });
            }
            if clicks {
                events.push(Event::EndScrolling);
            }
        }
        Ok(events)
    }

    /// Lets go now, whatever is down, because nobody is going to call `read` any more or not for a
    /// while.
    pub fn stop(&mut self, output: &mut dyn VirtualOutput) -> Result<()> {
        let is_held = matches!(self.hold, Hold::Yes | Hold::Ending);
        self.hold = Hold::No;
        let mut done = Ok(());
        if is_held {
            done = self.pass_all_on(output);
        }
        for code in std::mem::take(&mut self.passed_on) {
            let up = [InputEvent::key(code, false)];
            done = done.and(output.emit(self.device_of(code), &up));
        }
        if is_held {
            done = done.and(self.node.let_go());
        }
        done
    }

    fn end(&mut self, output: &mut dyn VirtualOutput) -> Result<()> {
        self.pass_all_on(output)?;
        if self.passed_on.is_empty() {
            self.node.let_go()?;
            self.hold = Hold::No;
        }
        Ok(())
    }

    /// The movement too.
    fn pass_all_on(&mut self, output: &mut dyn VirtualOutput) -> Result<()> {
        for frame in self.node.frames()? {
            self.pass_on(frame, output)?;
        }
        Ok(())
    }

    /// Keys first, so that Ctrl counts for a click in the same frame. True if a mouse button goes
    /// down in it.
    fn pass_on(&mut self, frame: Frame, output: &mut dyn VirtualOutput) -> Result<bool> {
        let is_typed =
            |e: &InputEvent| e.kind == EV_KEY && self.device_of(e.code) == OutputDevice::Keyboard;
        let (keys, rest): (Frame, Frame) = frame.into_iter().partition(is_typed);
        let clicks = has_press(&rest);
        for (device, frame) in [(OutputDevice::Keyboard, keys), (OutputDevice::Mouse, rest)] {
            if frame.is_empty() {
                continue;
            }
            output.emit(device, &frame)?;
            for e in frame.iter().filter(|e| e.kind == EV_KEY) {
                match e.value {
                    0 => self.passed_on.remove(&e.code),
                    _ => self.passed_on.insert(e.code),
                };
            }
        }
        Ok(clicks)
    }

    fn device_of(&self, code: u16) -> OutputDevice {
        if self.keys.contains(&code) {
            OutputDevice::Keyboard
        } else {
            OutputDevice::Mouse
        }
    }
}

/// The buttons that go down and up on a mouse that works by itself, as its input node shows them.
/// Only those that can be reassigned, so neither the left one nor what is typed on a node that is a
/// keyboard too.
#[derive(Default)]
pub struct Presses {
    down: BTreeSet<ButtonId>,
    with_left: bool,
}

impl Presses {
    /// The left one too, for whoever looks for buttons.
    pub fn with_left() -> Self {
        Presses {
            with_left: true,
            ..Presses::default()
        }
    }

    pub fn read(&mut self, frame: &Frame, mouse: &Mouse) -> Vec<ButtonEvent> {
        let buttons = mouse.capabilities.buttons.as_ref();
        let can = |button: &ButtonId| {
            self.with_left && mouse.is_left(button)
                || buttons.is_some_and(|b| b.remappable.contains(button))
        };
        let mut seen = vec![];
        for e in frame.iter().filter(|e| e.kind == EV_KEY) {
            let button = mouse.canonical(&ButtonId::Linux(e.code));
            let is_news = match e.value {
                0 => self.down.remove(&button),
                1 => can(&button) && self.down.insert(button.clone()),
                _ => false,
            };
            if is_news {
                let down = e.value == 1;
                seen.push(ButtonEvent { button, down });
            }
        }
        seen
    }

    /// Nobody sees them any more.
    pub fn end(&mut self) -> Vec<ButtonEvent> {
        let all = std::mem::take(&mut self.down).into_iter();
        all.map(|button| ButtonEvent {
            button,
            down: false,
        })
        .collect()
    }
}
