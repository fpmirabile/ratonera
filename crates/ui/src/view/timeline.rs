//! The steps of a macro as a person sees them: keys, how long each is held and what is waited
//! before it. A change moves only what comes later, so everything else keeps its rhythm.
use ratonera_model::MacroStep;

/// What happens, and how long is waited before it.
#[derive(Debug, Clone, PartialEq)]
struct Event {
    wait: u32,
    step: MacroStep,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Timeline {
    events: Vec<Event>,
    /// After the last one, which counts when the macro plays again and again.
    pub pause: u32,
}

/// One key, from its press to its release.
#[derive(Debug, Clone, PartialEq)]
pub struct Press {
    pub step: MacroStep,
    /// All in milliseconds, `start` from the beginning.
    pub start: u32,
    pub wait: u32,
    /// `None`: it is not released, or, as the wheel, cannot be held.
    pub held: Option<u32>,
}

/// Between two keys that are added one after the other, and how long each is held. As fast as a
/// quick hand, and long enough for a game that looks once in each of its pictures.
const USUAL: u32 = 50;
/// "Faster" does not go below: games miss shorter ones.
const SHORTEST: u32 = 10;

fn is_press(step: &MacroStep) -> bool {
    matches!(
        step,
        MacroStep::KeyDown { .. } | MacroStep::MouseDown { .. }
    )
}

fn releases(up: &MacroStep, down: &MacroStep) -> bool {
    match (up, down) {
        (MacroStep::KeyUp { key: a }, MacroStep::KeyDown { key: b }) => a == b,
        (MacroStep::MouseUp { button: a }, MacroStep::MouseDown { button: b }) => a == b,
        _ => false,
    }
}

impl Timeline {
    pub fn of(steps: &[MacroStep]) -> Self {
        let (mut events, mut pause) = (vec![], 0u32);
        for step in steps {
            match step {
                MacroStep::Delay { ms } => pause = pause.saturating_add(*ms),
                step => events.push(Event {
                    wait: std::mem::take(&mut pause),
                    step: step.clone(),
                }),
            }
        }
        Self { events, pause }
    }

    pub fn steps(&self) -> Vec<MacroStep> {
        let delay = |ms: u32| (ms > 0).then_some(MacroStep::Delay { ms });
        let events = self.events.iter();
        let steps = events.flat_map(|e| [delay(e.wait), Some(e.step.clone())]);
        steps.chain([delay(self.pause)]).flatten().collect()
    }

    /// Where each press and its release are in `events`.
    fn places(&self) -> Vec<(usize, Option<usize>)> {
        let mut taken = vec![];
        let presses = self.events.iter().enumerate();
        let presses = presses.filter(|(_, e)| is_press(&e.step));
        let find = |(down, e): (usize, &Event)| {
            let later = self.events.iter().enumerate().skip(down + 1);
            let mut later = later.filter(|(i, o)| releases(&o.step, &e.step) && !taken.contains(i));
            let up = later.next().map(|(i, _)| i);
            taken.extend(up);
            (down, up)
        };
        presses.map(find).collect()
    }

    /// From the beginning to this event, in milliseconds.
    fn time(&self, event: usize) -> u32 {
        let waits = self.events[..=event].iter().map(|e| e.wait);
        waits.fold(0, u32::saturating_add)
    }

    pub fn presses(&self) -> Vec<Press> {
        let press = |(down, up): (usize, Option<usize>)| Press {
            step: self.events[down].step.clone(),
            start: self.time(down),
            wait: self.events[down].wait,
            held: up.map(|up| self.time(up) - self.time(down)),
        };
        self.places().into_iter().map(press).collect()
    }

    /// Without the pause at the end.
    pub fn length(&self) -> u32 {
        self.events
            .len()
            .checked_sub(1)
            .map_or(0, |last| self.time(last))
    }

    pub fn set_wait(&mut self, press: usize, ms: u32) {
        if let Some((down, _)) = self.places().get(press) {
            self.events[*down].wait = ms;
        }
    }

    /// It cannot end before something that happens meanwhile.
    pub fn set_held(&mut self, press: usize, ms: u32) {
        if let Some((down, Some(up))) = self.places().get(press).copied() {
            let meanwhile = self.events[down + 1..up].iter().map(|e| e.wait);
            let meanwhile = meanwhile.fold(0, u32::saturating_add);
            self.events[up].wait = ms.saturating_sub(meanwhile);
        }
    }

    pub fn remove(&mut self, press: usize) {
        let Some((down, up)) = self.places().get(press).copied() else {
            return;
        };
        if let Some(up) = up {
            self.events.remove(up);
        }
        self.events.remove(down);
        // Nobody wants to wait for a macro to begin.
        if down == 0
            && let Some(first) = self.events.first_mut()
        {
            first.wait = 0;
        }
    }

    /// After this press, or at the end: the key alone, or with others held around it. Returns which
    /// press it is.
    pub fn add(&mut self, after: Option<usize>, modifiers: &[u16], press: MacroStep) -> usize {
        let place = after.and_then(|p| self.places().get(p).copied());
        let place = place.map_or(self.events.len(), |(down, up)| up.unwrap_or(down) + 1);
        let release = match &press {
            MacroStep::KeyDown { key } => Some(MacroStep::KeyUp { key: *key }),
            // The wheel turns once, and nothing holds it.
            MacroStep::MouseDown { button } if button.code().is_none() => None,
            MacroStep::MouseDown { button } => Some(MacroStep::MouseUp { button: *button }),
            _ => None,
        };
        let down = modifiers.iter().map(|key| MacroStep::KeyDown { key: *key });
        let up = modifiers
            .iter()
            .rev()
            .map(|key| MacroStep::KeyUp { key: *key });
        let event = |step| Event { wait: 0, step };
        let mut new: Vec<Event> = down.chain([press]).map(event).collect();
        let main = place + new.len() - 1;
        if place > 0 {
            new[0].wait = USUAL;
        }
        new.extend(release.map(|step| Event { wait: USUAL, step }));
        new.extend(up.map(event));
        self.events.splice(place..place, new);
        let presses = self.places();
        presses
            .iter()
            .position(|(down, _)| *down == main)
            .unwrap_or(0)
    }

    /// Everything takes this many times as long.
    pub fn scale(&mut self, times: f64) {
        for wait in self.waits() {
            // A cast stops at the largest number there is.
            let next = (f64::from(*wait) * times).round() as u32;
            *wait = next.max(SHORTEST.min(*wait));
        }
    }

    /// The same wait before every key but the first: the average, in round numbers. Returns it, or
    /// `None` when there is only one key. How long each is held stays, except that one held around
    /// others ends when they do.
    pub fn even_out(&mut self) -> Option<u32> {
        let later = self.events.iter_mut().skip(1);
        let waits = later.filter(|e| is_press(&e.step)).map(|e| &mut e.wait);
        let waits: Vec<&mut u32> = waits.collect();
        let sum: u64 = waits.iter().map(|w| u64::from(**w)).sum();
        let average = sum.checked_div(waits.len() as u64)?;
        let wait = u32::try_from((average + 5) / 10 * 10).unwrap_or(u32::MAX);
        let wait = wait.max(SHORTEST);
        waits.into_iter().for_each(|w| *w = wait);
        Some(wait)
    }

    fn waits(&mut self) -> impl Iterator<Item = &mut u32> {
        let events = self.events.iter_mut().map(|e| &mut e.wait);
        events.chain([&mut self.pause])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use ratonera_model::MouseButton;

    fn down(key: u16) -> MacroStep {
        MacroStep::KeyDown { key }
    }

    fn up(key: u16) -> MacroStep {
        MacroStep::KeyUp { key }
    }

    fn wait(ms: u32) -> MacroStep {
        MacroStep::Delay { ms }
    }

    /// Ctrl + C, then Enter.
    fn copy() -> Timeline {
        let steps = [
            down(29),
            wait(50),
            down(46),
            wait(80),
            up(46),
            wait(20),
            up(29),
        ];
        let more = [wait(100), down(28), wait(60), up(28)];
        Timeline::of(&[&steps[..], &more].concat())
    }

    fn shown(t: &Timeline) -> Vec<(u32, u32, Option<u32>)> {
        let presses = t.presses().into_iter();
        presses.map(|p| (p.start, p.wait, p.held)).collect()
    }

    #[test]
    fn a_change_moves_only_what_comes_later() {
        let mut t = copy();
        let before = [(0, 0, Some(150)), (50, 50, Some(80)), (250, 100, Some(60))];
        assert_eq!((shown(&t), t.length()), (before.to_vec(), 310));
        t.set_held(1, 180);
        // Ctrl is held around it, and the gap before Enter is the same.
        let after = [(0, 0, Some(250)), (50, 50, Some(180)), (350, 100, Some(60))];
        assert_eq!(shown(&t), after);
        t.set_held(1, 80);
        t.set_wait(2, 0);
        assert_eq!(shown(&t)[2], (150, 0, Some(60)));
        // Not shorter than what happens meanwhile.
        t.set_held(0, 10);
        assert_eq!(shown(&t)[0], (0, 0, Some(130)));
    }

    #[test]
    fn a_key_goes_with_its_own_time() {
        let mut t = copy();
        t.remove(1);
        assert_eq!(shown(&t), [(0, 0, Some(20)), (120, 100, Some(60))]);
        t.remove(0);
        assert_eq!(shown(&t), [(0, 0, Some(60))], "it begins at once");
        t.remove(0);
        t.remove(0);
        assert_eq!((t.steps(), t.length()), (vec![], 0));
    }

    #[test]
    fn a_key_comes_after_the_chosen_one_or_at_the_end() {
        let mut t = copy();
        assert_eq!(t.add(Some(1), &[], down(30)), 2);
        assert_eq!(shown(&t)[2], (180, 50, Some(50)));
        assert_eq!(shown(&t)[0].2, Some(250), "Ctrl still ends last");
        assert_eq!(t.add(None, &[29, 42], down(31)), 6, "both around it");
        let steps = t.steps();
        let end = [
            wait(50),
            down(29),
            down(42),
            down(31),
            wait(50),
            up(31),
            up(42),
            up(29),
        ];
        assert_eq!(steps[steps.len() - 8..], end);
        let mut empty = Timeline::of(&[]);
        let wheel = |button| MacroStep::MouseDown { button };
        assert_eq!(empty.add(None, &[], wheel(MouseButton::ScrollUp)), 0);
        assert_eq!(empty.steps(), [wheel(MouseButton::ScrollUp)]);
    }

    #[test]
    fn longer_shorter_and_even() {
        let mut t = copy();
        t.pause = 30;
        t.scale(2.);
        assert_eq!((t.length(), t.pause), (620, 60));
        t.scale(0.5);
        t.scale(0.5);
        assert_eq!((t.length(), t.pause), (155, 15));
        for _ in 0..9 {
            t.scale(0.5);
        }
        assert_eq!((t.length(), t.pause), (50, 10), "each pause is still there");
        let mut t = copy();
        assert_eq!(t.even_out(), Some(80));
        // Ctrl is held around C, whose wait is longer now.
        let even = [(0, 0, Some(180)), (80, 80, Some(80)), (260, 80, Some(60))];
        assert_eq!(shown(&t), even);
        let mut one = Timeline::of(&[down(30), wait(700), up(30)]);
        assert_eq!((one.even_out(), one.length()), (None, 700));
    }

    fn any_step() -> impl Strategy<Value = MacroStep> {
        prop_oneof![
            (1u16..4).prop_map(down),
            (1u16..4).prop_map(up),
            (1u32..300).prop_map(wait),
            Just(MacroStep::MouseDown {
                button: MouseButton::ScrollUp
            }),
            Just(MacroStep::MouseUp {
                button: MouseButton::Left
            }),
        ]
    }

    proptest! {
        /// Whatever somebody wrote by hand: looking changes nothing, and no edit loses a release or
        /// makes one come first.
        #[test]
        fn nothing_is_lost(
            steps in prop::collection::vec(any_step(), 0..30),
            press in 0usize..12, ms in 0u32..500,
        ) {
            let t = Timeline::of(&steps);
            let sum = |steps: &[MacroStep]| -> u32 {
                let ms = |s: &MacroStep| if let MacroStep::Delay { ms } = s { *ms } else { 0 };
                steps.iter().map(ms).sum()
            };
            let keys = |steps: &[MacroStep]| -> Vec<MacroStep> {
                let is_key = |s: &&MacroStep| !matches!(s, MacroStep::Delay { .. });
                steps.iter().filter(is_key).cloned().collect()
            };
            prop_assert_eq!(sum(&t.steps()), sum(&steps));
            prop_assert_eq!(keys(&t.steps()), keys(&steps));
            prop_assert_eq!(Timeline::of(&t.steps()), t.clone());
            let mut edited = t.clone();
            edited.set_wait(press, ms);
            edited.set_held(press, ms);
            edited.scale(f64::from(ms) / 100.);
            edited.even_out();
            prop_assert_eq!(keys(&edited.steps()), keys(&steps));
            edited.remove(press);
            let count = |t: &Timeline| t.presses().len();
            prop_assert_eq!(count(&edited), count(&t) - usize::from(press < count(&t)));
            let new = edited.add(Some(press), &[29], down(99));
            prop_assert_eq!(&edited.presses()[new].step, &down(99));
        }
    }
}
