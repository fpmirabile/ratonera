use crate::{EV_KEY, Frame, InputEvent};
use std::collections::{BTreeSet, VecDeque};

/// Source: `linux/input-event-codes.h`.
const EV_SYN: u16 = 0x00;
const SYN_REPORT: u16 = 0;
const SYN_DROPPED: u16 = 3;

/// Turns the raw events of a node into frames, and repairs what the kernel dropped.
#[derive(Default)]
pub(crate) struct Frames {
    ready: VecDeque<Frame>,
    open: Frame,
    /// Between a `SYN_DROPPED` and the next `SYN_REPORT`, where events mean nothing.
    /// Source: `Documentation/input/event-codes.rst`.
    skipping: bool,
    lost: bool,
    /// Keys that are down according to the frames given out.
    held: BTreeSet<u16>,
}

impl Frames {
    pub fn new(held: BTreeSet<u16>) -> Self {
        Frames {
            held,
            ..Default::default()
        }
    }

    pub fn push(&mut self, e: InputEvent) {
        match (e.kind, e.code) {
            (EV_SYN, SYN_DROPPED) => {
                self.skipping = true;
                self.lost = true;
            }
            (EV_SYN, SYN_REPORT) => {
                self.skipping = false;
                self.close();
            }
            _ if self.skipping => {}
            (EV_KEY, code) => {
                // After a repair, events that were already on their way say what we know.
                let news = match e.value {
                    0 => self.held.remove(&code),
                    1 => self.held.insert(code),
                    _ => self.held.contains(&code),
                };
                if news {
                    self.open.push(e);
                }
            }
            _ => self.open.push(e),
        }
    }

    pub fn pop(&mut self) -> Option<Frame> {
        self.ready.pop_front()
    }

    /// The kernel dropped events: ask it which keys are down and call `repair`.
    pub fn lost(&self) -> bool {
        self.lost
    }

    /// Adds the difference between what we gave out and `down` as a frame. What was read of an
    /// unfinished frame is older and goes first; the rest of it becomes a frame of its own.
    pub fn repair(&mut self, down: &BTreeSet<u16>) {
        self.close();
        self.lost = false;
        let ups = self.held.difference(down).map(|c| (*c, false));
        let downs = down.difference(&self.held).map(|c| (*c, true));
        let missed: Frame = ups
            .chain(downs)
            .map(|(code, down)| InputEvent::key(code, down))
            .collect();
        self.held.clone_from(down);
        if !missed.is_empty() {
            self.ready.push_back(missed);
        }
    }

    fn close(&mut self) {
        let frame = std::mem::take(&mut self.open);
        if !frame.is_empty() {
            self.ready.push_back(frame);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{REL_X, REL_Y};

    const SYN: InputEvent = InputEvent {
        kind: EV_SYN,
        code: SYN_REPORT,
        value: 0,
    };
    const DROPPED: InputEvent = InputEvent {
        kind: EV_SYN,
        code: SYN_DROPPED,
        value: 0,
    };

    fn down(code: u16) -> InputEvent {
        InputEvent::key(code, true)
    }

    fn up(code: u16) -> InputEvent {
        InputEvent::key(code, false)
    }

    fn all(f: &mut Frames) -> Vec<Frame> {
        std::iter::from_fn(|| f.pop()).collect()
    }

    #[test]
    fn events_stay_together_in_order() {
        let mut f = Frames::default();
        let (x, y) = (InputEvent::rel(REL_X, 1), InputEvent::rel(REL_Y, -2));
        for e in [x, down(1), y, SYN, SYN, up(1)] {
            f.push(e);
        }
        assert_eq!(all(&mut f), [vec![x, down(1), y]]);
        f.push(SYN);
        assert_eq!(all(&mut f), [vec![up(1)]]);
    }

    #[test]
    fn a_dropped_release_comes_from_the_repair() {
        let mut f = Frames::new([1].into());
        for e in [down(2), DROPPED, up(7), SYN, down(3), SYN] {
            f.push(e);
        }
        assert!(f.lost());
        assert_eq!(all(&mut f), [vec![down(2)], vec![down(3)]]);
        // The kernel says that only 3 and 4 are down.
        f.repair(&[3, 4].into());
        assert!(!f.lost());
        assert_eq!(all(&mut f), [vec![up(1), up(2), down(4)]]);
        // These were still on their way.
        for e in [down(4), up(1), SYN, up(4), SYN] {
            f.push(e);
        }
        assert_eq!(all(&mut f), [vec![up(4)]]);
        // Lost, but only movement.
        f.repair(&[3].into());
        assert_eq!(f.pop(), None);
    }

    #[test]
    fn only_a_key_that_is_down_repeats() {
        let mut f = Frames::new([1].into());
        let repeat = |code| InputEvent {
            value: 2,
            ..down(code)
        };
        for e in [repeat(1), repeat(2), SYN] {
            f.push(e);
        }
        assert_eq!(all(&mut f), [vec![repeat(1)]]);
    }

    #[test]
    fn what_comes_between_a_loss_and_the_next_report_is_ignored() {
        let mut f = Frames::default();
        let x = |by| InputEvent::rel(REL_X, by);
        for e in [x(1), DROPPED, x(7), SYN, x(2), SYN] {
            f.push(e);
        }
        assert_eq!(all(&mut f), [vec![x(1)], vec![x(2)]]);
    }

    #[test]
    fn a_repair_in_the_middle_of_a_frame_comes_after_what_was_read_of_it() {
        let mut f = Frames::default();
        for e in [DROPPED, SYN, down(1)] {
            f.push(e);
        }
        // It went up meanwhile, and asking dropped that event.
        f.repair(&[].into());
        let x = InputEvent::rel(REL_X, 1);
        for e in [x, SYN] {
            f.push(e);
        }
        assert_eq!(all(&mut f), [vec![down(1)], vec![up(1)], vec![x]]);
    }
}
