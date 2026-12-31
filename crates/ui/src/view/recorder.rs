//! Listens to the keyboard of the window, only after a click on "Assign key" or "Record macro".
//! Nothing heard here is ever logged.
use super::keys;
use ratonera_model::{Action, MAX_MACRO_MS, MAX_MACRO_STEPS, MacroStep};

/// "Assign key": one key, or one with others held.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Combination {
    held: Vec<u16>,
}

impl Combination {
    /// The finished combination, if this was its last event. A modifier alone counts when it is
    /// released.
    pub fn key(&mut self, code: u16, down: bool) -> Option<Action> {
        let modifiers = |held: &[u16]| held.iter().copied().filter(|c| *c != code).collect();
        if down && !keys::is_modifier(code) {
            let modifiers = modifiers(&self.held);
            return Some(Action::Key {
                key: code,
                modifiers,
            });
        }
        if down {
            if !self.held.contains(&code) {
                self.held.push(code);
            }
            return None;
        }
        if !self.held.contains(&code) {
            // The key that started the listening goes up.
            return None;
        }
        let modifiers = modifiers(&self.held);
        Some(Action::Key {
            key: code,
            modifiers,
        })
    }

    /// What is held so far, to show that it arrives.
    pub fn heard(&self) -> String {
        let held = self.held.iter().map(|code| keys::name(*code) + " + ");
        held.collect::<String>() + if self.held.is_empty() { "" } else { "..." }
    }

    /// Whether it saw this key go down.
    pub fn holds(&self, code: u16) -> bool {
        self.held.contains(&code)
    }
}

/// "Record macro": what is pressed and when, until "Stop".
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Recording {
    events: Vec<(u64, u16, bool)>,
    held: Vec<u16>,
}

/// Room for a delay before each event and for letting go of what is still held.
const MAX_EVENTS: usize = MAX_MACRO_STEPS / 2;

impl Recording {
    /// Returns false when there is no room for more. Repeats of a held key are not events.
    pub fn key(&mut self, code: u16, down: bool, now_ms: u64) -> bool {
        if down == self.holds(code) {
            return true;
        }
        let start = self.events.first().map_or(now_ms, |e| e.0);
        let full = self.events.len() + self.held.len() + 2 > MAX_EVENTS
            || now_ms.saturating_sub(start) > MAX_MACRO_MS;
        if down && full {
            return false;
        }
        // Letting go is always recorded, at the last moment there is room for.
        self.events
            .push((now_ms.min(start + MAX_MACRO_MS), code, down));
        if down {
            self.held.push(code);
        } else {
            self.held.retain(|c| *c != code);
        }
        true
    }

    pub fn holds(&self, code: u16) -> bool {
        self.held.contains(&code)
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    /// Esc held to stop is not part of the recording.
    pub fn forget_held(&mut self, code: u16) {
        if self.holds(code) {
            let last = self.events.iter().rposition(|e| e.1 == code);
            self.events.remove(last.expect("a held key went down"));
            self.held.retain(|c| *c != code);
        }
    }

    /// Lets go of whatever is still held. Empty if nothing was pressed.
    pub fn finish(self) -> Vec<MacroStep> {
        let end = self.events.last().map_or(0, |e| e.0);
        let open = self.held.into_iter().rev().map(|code| (end, code, false));
        let mut steps = vec![];
        let mut last = None;
        for (time, key, down) in self.events.into_iter().chain(open) {
            let waited = time - last.unwrap_or(time);
            if waited > 0 {
                // Bounded by `MAX_MACRO_MS`.
                steps.push(MacroStep::Delay { ms: waited as u32 });
            }
            last = Some(time);
            steps.push(if down {
                MacroStep::KeyDown { key }
            } else {
                MacroStep::KeyUp { key }
            });
        }
        steps
    }

    /// Every key so far.
    pub fn heard(&self) -> Vec<String> {
        let downs = self.events.iter().filter(|e| e.2);
        downs.map(|e| keys::name(e.1)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn key(key: u16, modifiers: &[u16]) -> Option<Action> {
        let modifiers = modifiers.to_vec();
        Some(Action::Key { key, modifiers })
    }

    #[test]
    fn one_combination() {
        let mut c = Combination::default();
        assert_eq!(c.key(28, false), None, "the Enter that started it");
        assert_eq!(c.key(keys::CTRL, true), None);
        assert_eq!(c.key(keys::CTRL, true), None, "a repeat");
        assert_eq!(c.heard(), "Ctrl + ...");
        assert_eq!(c.key(keys::SHIFT, true), None);
        assert_eq!(c.key(46, true), key(46, &[keys::CTRL, keys::SHIFT]));

        let mut alone = Combination::default();
        assert_eq!(alone.key(keys::SHIFT, true), None);
        assert_eq!(alone.key(keys::SHIFT, false), key(keys::SHIFT, &[]));
    }

    #[test]
    fn records_order_and_time_and_lets_go_at_the_end() {
        let mut r = Recording::default();
        r.key(28, false, 5);
        r.key(29, true, 1000);
        r.key(29, true, 1010);
        r.key(46, true, 1050);
        r.key(46, false, 1130);
        r.key(keys::ESC, true, 1200);
        r.forget_held(keys::ESC);
        assert_eq!(r.heard(), ["Ctrl", "C"]);
        assert_eq!(
            r.finish(),
            [
                MacroStep::KeyDown { key: 29 },
                MacroStep::Delay { ms: 50 },
                MacroStep::KeyDown { key: 46 },
                MacroStep::Delay { ms: 80 },
                MacroStep::KeyUp { key: 46 },
                MacroStep::KeyUp { key: 29 },
            ]
        );
        assert_eq!(Recording::default().finish(), []);
    }

    proptest! {
        /// Whatever is typed, the result is within the limits of the model and holds nothing.
        #[test]
        fn never_too_long_and_never_stuck(
            typed in prop::collection::vec((1u16..60, any::<bool>(), 0u64..900), 0..900),
        ) {
            let mut r = Recording::default();
            let mut now = 0;
            for (code, down, wait) in typed {
                now += wait;
                r.key(code, down, now);
            }
            let steps = r.finish();
            prop_assert!(steps.len() <= MAX_MACRO_STEPS);
            let mut held = vec![];
            let mut ms = 0;
            for step in steps {
                match step {
                    MacroStep::KeyDown { key } => held.push(key),
                    MacroStep::KeyUp { key } => held.retain(|k| *k != key),
                    MacroStep::Delay { ms: wait } => ms += u64::from(wait),
                    _ => {}
                }
            }
            prop_assert!(held.is_empty());
            prop_assert!(ms <= MAX_MACRO_MS);
        }
    }
}
