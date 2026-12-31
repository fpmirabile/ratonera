//! What is known about which buttons are down. One bit for each slot.
use ratonera_model::clock::Time;
use std::time::Duration;

/// How long buttons that were down when we lost sight of them may still be. A wrong guess costs a
/// click: too short, and letting go of one presses the other; too long, and a press is taken for
/// letting go.
const STILL_HELD: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Down {
    Unknown(Hidden),
    /// Slots whose click the desktop had received and not seen end when we read the table. Stands
    /// in for the mouse until that tells, so only while the button reports are on.
    Linux {
        clicking: u16,
        hidden: Hidden,
    },
    /// The last state that the mouse reported.
    Mouse(u16),
}

/// Slots that were down when we lost sight of the buttons, with a click that only we knew of. They
/// may still be, and nobody but the mouse can tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Hidden {
    slots: u16,
    since: Time,
}

impl Hidden {
    fn at(self, now: Time) -> u16 {
        if now < self.since + STILL_HELD {
            self.slots
        } else {
            0
        }
    }
}

impl Default for Down {
    fn default() -> Self {
        Down::Unknown(Hidden::default())
    }
}

impl Down {
    pub fn told_by_mouse(self) -> bool {
        matches!(self, Down::Mouse(_))
    }

    pub fn slots(self) -> Option<u16> {
        match self {
            Down::Unknown(_) => None,
            Down::Linux {
                clicking: slots, ..
            }
            | Down::Mouse(slots) => Some(slots),
        }
    }

    /// Nobody tells us about the buttons any more. `silent`: those of which the desktop hears
    /// nothing.
    pub fn lose_sight(&mut self, silent: u16, now: Time) {
        *self = Down::Unknown(match *self {
            Down::Mouse(held) => Hidden {
                slots: held & silent,
                since: now,
            },
            Down::Unknown(hidden) | Down::Linux { hidden, .. } => hidden,
        });
    }

    /// `None` when Linux cannot be asked. The mouse knows better.
    pub fn linux_says(&mut self, clicking: Option<u16>) {
        if let Down::Unknown(hidden) | Down::Linux { hidden, .. } = *self {
            *self = match clicking {
                Some(clicking) => Down::Linux { clicking, hidden },
                None => Down::Unknown(hidden),
            };
        }
    }

    /// The mouse says that these are down now. Returns the ones that were before.
    ///
    /// It tells only about changes, one at a time, so some of what the very first one shows may have
    /// been down before we listened. What Linux knew of was. If it is all still down and there is
    /// one more, that one is new, unless it was `hidden` with another one: then the other went up.
    /// Otherwise there is no telling, or it was a release.
    pub fn mouse_says(&mut self, held: u16, now: Time) -> u16 {
        let (clicking, hidden) = match std::mem::replace(self, Down::Mouse(held)) {
            Down::Mouse(before) => return before,
            Down::Linux { clicking, hidden } => (clicking, hidden.at(now)),
            Down::Unknown(hidden) => (0, hidden.at(now)),
        };
        let more = held & !clicking;
        let is_release = more & hidden != 0 && hidden & !held != 0;
        if clicking & !held == 0 && more.count_ones() == 1 && !is_release {
            clicking
        } else {
            held
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// All sets of four buttons.
    const SETS: std::ops::Range<u16> = 0..16;
    const SOON: Time = Duration::from_secs(5);

    /// These were down, silent for the desktop, when we lost sight of them.
    fn hidden(slots: u16) -> Down {
        let mut down = Down::Mouse(slots);
        down.lose_sight(u16::MAX, Time::ZERO);
        down
    }

    fn new_ones(mut down: Down, held: u16, now: Time) -> u16 {
        held & !down.mouse_says(held, now)
    }

    #[test]
    fn letting_go_presses_nothing() {
        for held in SETS {
            for slot in (0..4).map(|n| 1 << n).filter(|slot| held & slot != 0) {
                let left = held & !slot;
                assert_eq!(
                    new_ones(hidden(held), left, SOON),
                    0,
                    "{held:b} to {left:b}"
                );
                let mut down = Down::default();
                down.linux_says(Some(held));
                assert_eq!(new_ones(down, left, SOON), 0, "{held:b} to {left:b}");
                assert_eq!(new_ones(Down::Mouse(held), left, SOON), 0);
            }
        }
    }

    #[test]
    fn a_press_is_new() {
        for held in SETS {
            for slot in (0..4).map(|n| 1 << n).filter(|slot| held & slot == 0) {
                let more = held | slot;
                let mut down = Down::default();
                down.linux_says(Some(held));
                assert_eq!(new_ones(down, more, SOON), slot, "{held:b} to {more:b}");
                assert_eq!(new_ones(Down::Mouse(held), more, SOON), slot);
            }
            // The first thing we ever hear.
            let first = if held.count_ones() == 1 { held } else { 0 };
            assert_eq!(new_ones(Down::default(), held, SOON), first, "{held:b}");
        }
    }

    /// Both went up unseen. Nobody holds them for ever, so one day a press is a press again.
    #[test]
    fn what_was_hidden_is_forgotten() {
        for slot in [0b01, 0b10] {
            assert_eq!(new_ones(hidden(0b11), slot, SOON), 0);
            assert_eq!(new_ones(hidden(0b11), slot, STILL_HELD), slot);
        }
        // Losing sight again of what we never saw does not make it younger.
        let mut down = hidden(0b11);
        down.linux_says(Some(0));
        down.lose_sight(u16::MAX, STILL_HELD);
        assert_eq!(new_ones(down, 0b01, STILL_HELD), 0b01);
    }

    /// The desktop has seen it, and sees it end.
    #[test]
    fn only_silent_ones_are_hidden() {
        let mut down = Down::Mouse(0b11);
        down.lose_sight(0b01, Time::ZERO);
        assert_eq!(new_ones(down, 0b10, SOON), 0b10);
    }
}
