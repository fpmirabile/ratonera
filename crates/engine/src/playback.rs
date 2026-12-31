//! One macro being played. Knows when each step is due; the engine does what it says.
use ratonera_model::clock::Time;
use ratonera_model::{Macro, MacroMode, MacroStep, MouseButton};
use std::time::Duration;

/// Between two steps of a macro, and how late a step may be before the rest is moved back.
/// Same value as g502-hub `macroplayer.py`; not yet tried in games (test T11).
const GAP: Duration = Duration::from_millis(4);
const SHORTEST_ROUND: Duration = Duration::from_millis(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    Key { code: u16, down: bool },
    Scroll { x: i32, y: i32 },
}

/// Wheel steps, for the buttons that Linux reports as movement.
pub(crate) fn wheel(button: MouseButton) -> Option<(i32, i32)> {
    match button {
        MouseButton::ScrollUp => Some((0, 1)),
        MouseButton::ScrollDown => Some((0, -1)),
        MouseButton::ScrollLeft => Some((-1, 0)),
        MouseButton::ScrollRight => Some((1, 0)),
        _ => None,
    }
}

pub(crate) struct Run {
    pub id: String,
    /// Rounds still to come after this one. `None`: until a button says stop.
    left: Option<u16>,
    /// Plays more than once.
    pub repeats: bool,
    /// Codes this run holds, in the order it pressed them.
    pub held: Vec<u16>,
    pub due: Time,
    /// Each with its time since the start of the round. Leaves nothing pressed at the end.
    steps: Vec<(Duration, Step)>,
    /// Of a round. The next one begins with the delay before the first step.
    length: Duration,
    start: Time,
    next: usize,
}

impl Run {
    /// `None` when the macro does nothing.
    pub fn new(m: &Macro, now: Time) -> Option<Run> {
        let (steps, length) = round(&m.steps);
        let first = steps.first()?.0;
        let left = match m.mode {
            MacroMode::Once => Some(0),
            MacroMode::Times(times) => Some(times.saturating_sub(1)),
            MacroMode::WhileHeld | MacroMode::Toggle => None,
        };
        Some(Run {
            id: m.id.clone(),
            left,
            repeats: m.mode != MacroMode::Once,
            held: vec![],
            due: now + first,
            steps,
            length,
            start: now,
            next: 0,
        })
    }

    /// Call when `due` has come. `None` when the macro is over.
    pub fn advance(&mut self, now: Time) -> Option<Step> {
        if self.next == self.steps.len() {
            if let Some(left) = &mut self.left {
                *left = left.checked_sub(1)?;
            }
            self.next = 0;
            self.start = now - self.steps[0].0;
        }
        let (offset, step) = self.steps[self.next];
        // A little late: catch up, so that delays do not drift. Very late, for example after a
        // suspend: move the rest back, or the missed steps would come out in a burst.
        if now > self.start + offset + GAP {
            self.start = now - offset;
        }
        self.next += 1;
        let next = match self.steps.get(self.next) {
            Some((offset, _)) => *offset,
            None if self.left == Some(0) => self.length,
            None => self.length + self.steps[0].0,
        };
        self.due = (self.start + next).max(now + GAP);
        match step {
            Step::Key { code, down: true } => self.held.push(code),
            Step::Key { code, down: false } => self.held.retain(|c| *c != code),
            Step::Scroll { .. } => {}
        }
        Some(step)
    }
}

/// Drops the steps without effect (pressing what is down, releasing what is up) and releases at
/// the end what the user forgot to release.
fn round(steps: &[MacroStep]) -> (Vec<(Duration, Step)>, Duration) {
    let mut out: Vec<(Duration, Step)> = vec![];
    let mut held: Vec<u16> = vec![];
    let mut wait = Duration::ZERO;
    let push = |out: &mut Vec<(Duration, Step)>, wait: &mut Duration, step| {
        let wait = std::mem::take(wait);
        let at = out.last().map_or(wait, |(last, _)| *last + wait.max(GAP));
        out.push((at, step));
    };
    for step in steps {
        let (code, down) = match *step {
            MacroStep::Delay { ms } => {
                wait += Duration::from_millis(ms.into());
                continue;
            }
            MacroStep::KeyDown { key } => (key, true),
            MacroStep::KeyUp { key } => (key, false),
            MacroStep::MouseDown { button } | MacroStep::MouseUp { button } => {
                let down = matches!(step, MacroStep::MouseDown { .. });
                if let Some((x, y)) = wheel(button) {
                    if down {
                        push(&mut out, &mut wait, Step::Scroll { x, y });
                    }
                    continue;
                }
                let Some(code) = button.code() else { continue };
                (code, down)
            }
        };
        if held.contains(&code) == down {
            continue;
        }
        if down {
            held.push(code);
        } else {
            held.retain(|c| *c != code);
        }
        push(&mut out, &mut wait, Step::Key { code, down });
    }
    for code in held.into_iter().rev() {
        push(&mut out, &mut wait, Step::Key { code, down: false });
    }
    let last = out.last().map_or(Duration::ZERO, |s| s.0);
    (out, (last + wait.max(GAP)).max(SHORTEST_ROUND))
}
