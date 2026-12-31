//! The ruler of the pointer speed: what is where on it, and what a hand can choose there.
use ratonera_ipc::DESKTOP_SPEED;
use ratonera_model::{DpiSettings, device::DpiRange};

/// Where the speed is on its ruler. Places go from 0 to 1.
#[derive(Debug, Clone, PartialEq)]
pub struct Speed {
    pub text: String,
    pub place: f32,
    /// Those that the buttons of the mouse go through, ascending.
    pub steps: Vec<Mark>,
    /// Only to read: the slowest and the fastest.
    pub ends: [Mark; 2],
}

#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    pub place: f32,
    pub label: String,
    pub is_now: bool,
}

/// What an arrow key goes through: values that can be felt and that people know from the boxes of
/// mice.
const LADDER: [u16; 22] = [
    100, 150, 200, 300, 400, 600, 800, 1000, 1200, 1600, 2000, 2400, 3200, 4000, 4800, 6400, 8000,
    9600, 12800, 16000, 19200, 25600,
];

/// The slowest and the fastest that the mouse offers.
fn ends(ranges: &[DpiRange]) -> Option<(u16, u16)> {
    let min = ranges.iter().map(|r| r.min).min()?;
    Some((min, ranges.iter().map(DpiRange::last).max()?))
}

/// The one that the mouse offers and that is nearest to this.
pub fn nearest(ranges: &[DpiRange], wanted: u16) -> Option<u16> {
    let near = ranges.iter().filter(|r| r.step > 0).map(|r| {
        let steps = (wanted.clamp(r.min, r.last()) - r.min + r.step / 2) / r.step;
        let dpi = u32::from(r.min) + u32::from(steps) * u32::from(r.step);
        u16::try_from(dpi).unwrap_or(r.last())
    });
    near.min_by_key(|dpi| dpi.abs_diff(wanted))
}

/// Where every doubling has the same length.
fn place((min, max): (u16, u16), dpi: u16) -> f32 {
    let log = |v: u16| f32::from(v.max(1)).log2();
    let whole = log(max) - log(min);
    if whole <= 0. {
        return 0.;
    }
    ((log(dpi) - log(min)) / whole).clamp(0., 1.)
}

/// The value under a hand: round ones, because nobody means 1637.
pub fn at(ranges: &[DpiRange], to: f32) -> Option<u16> {
    let (min, max) = ends(ranges)?;
    let to = to.clamp(0., 1.);
    if to == 0. || to == 1. {
        return Some(if to == 0. { min } else { max });
    }
    let dpi = f32::from(min) * (f32::from(max) / f32::from(min.max(1))).powf(to);
    // About as fine as a hand can point.
    let round = [1000., 500., 200., 100., 50.];
    let round = round.into_iter().find(|r| r * 16. <= dpi).unwrap_or(10.);
    nearest(ranges, ((dpi / round).round() * round) as u16)
}

/// One press of an arrow key. `None` at the end.
pub fn next(ranges: &[DpiRange], now: u16, faster: bool) -> Option<u16> {
    let (min, max) = ends(ranges)?;
    let offered = |dpi: &u16| ranges.iter().any(|r| r.step > 0 && r.accepts(*dpi));
    let all = LADDER.into_iter().filter(offered).chain([min, max]);
    if faster {
        all.filter(|dpi| *dpi > now).min()
    } else {
        all.filter(|dpi| *dpi < now).max()
    }
}

/// Gives the step at `i` another value. The steps stay sorted and different: one in use that comes
/// to a value which is a step already goes there and leaves its own. `None`: another one is there.
pub fn set(now: &DpiSettings, i: usize, dpi: u16) -> Option<DpiSettings> {
    let mut next = now.clone();
    match now.stages.iter().position(|s| *s == dpi) {
        Some(there) if there == i || i == now.active => next.active = there,
        Some(_) => return None,
        None => {
            let used = now.stages.get(now.active).copied();
            *next.stages.get_mut(i)? = dpi;
            let used = if i == now.active { Some(dpi) } else { used };
            next.stages.sort_unstable();
            next.active = next.stages.iter().position(|s| Some(*s) == used)?;
        }
    }
    Some(next)
}

pub fn of_mouse(ranges: &[DpiRange], dpi: &DpiSettings, now: u16) -> Option<Speed> {
    let ends = ends(ranges)?;
    let mark = |v: u16, is_now| Mark {
        place: place(ends, v),
        label: v.to_string(),
        is_now,
    };
    let steps = dpi.stages.iter().enumerate();
    Some(Speed {
        text: now.to_string(),
        place: place(ends, now),
        steps: steps.map(|(i, v)| mark(*v, i == dpi.active)).collect(),
        ends: [ends.0, ends.1].map(|v| mark(v, false)),
    })
}

/// See `ratonera_ipc::DESKTOP_SPEED`.
pub fn of_desktop(now: i8) -> Speed {
    let place = |v: i8| (f32::from(v) + 10.) / 20.;
    let end = |place, label: &str| Mark {
        place,
        label: label.into(),
        is_now: false,
    };
    Speed {
        text: name(now),
        place: place(now),
        steps: vec![],
        ends: [end(0., "Slow"), end(1., "Fast")],
    }
}

pub fn name(desktop_speed: i8) -> String {
    match desktop_speed {
        0 => "0".into(),
        n => format!("{n:+}"),
    }
}

/// The speed at this place on the ruler of `of_desktop`.
pub fn of_place(place: f32) -> i8 {
    // A cast takes care of what lies outside.
    let speed = (place * 20. - 10.).round() as i8;
    speed.clamp(*DESKTOP_SPEED.start(), *DESKTOP_SPEED.end())
}

/// Something under the line of the ruler.
#[derive(Debug, Clone, PartialEq)]
pub struct Tick {
    pub place: f32,
    /// The middle of its label.
    pub x: f32,
    pub label: String,
}

/// Of one letter in small letters, and between two labels. Measured on Noto Sans by the test
/// `labels_on_the_ruler_do_not_touch`.
const LETTER: f32 = 7.;
const GAP: f32 = 8.;
/// How far a label may stand over the ends.
pub const OVER: f32 = 28.;

/// With the room around it.
fn wide(label: &str) -> f32 {
    label.len() as f32 * LETTER + GAP
}

impl Speed {
    /// The step whose number is there, on a ruler of this width.
    pub fn label_at(&self, x: f32, width: f32) -> Option<usize> {
        let far = |t: &Tick| (t.x - x).abs();
        let (steps, _) = self.labels(width);
        let near = { steps.iter().enumerate() }.filter(|(_, t)| far(t) <= wide(&t.label) / 2.);
        near.min_by(|(_, a), (_, b)| far(a).total_cmp(&far(b)))
            .map(|(i, _)| i)
    }

    /// The labels on a ruler of this width: those of the steps move apart until each can be read,
    /// and an end has none where a step needs the room.
    pub fn labels(&self, width: f32) -> (Vec<Tick>, Vec<Tick>) {
        let longest = self.steps.iter().map(|m| wide(&m.label)).fold(0., f32::max);
        let wanted: Vec<f32> = self.steps.iter().map(|m| m.place * width + OVER).collect();
        let middles = super::labels::spread(&wanted, width + 2. * OVER, longest);
        let steps = self.steps.iter().zip(middles).map(|(m, x)| Tick {
            place: m.place,
            x: x - OVER,
            label: m.label.clone(),
        });
        let steps: Vec<Tick> = steps.collect();
        let has_room = |end: &Tick| {
            let far = |s: &Tick| (s.x - end.x).abs() >= (wide(&s.label) + wide(&end.label)) / 2.;
            steps.iter().all(far)
        };
        let ends = self.ends.iter().map(|m| Tick {
            place: m.place,
            x: m.place * width,
            label: m.label.clone(),
        });
        let ends = ends.filter(has_room).collect();
        (steps, ends)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const G502: [DpiRange; 1] = [DpiRange {
        min: 100,
        max: 25600,
        step: 50,
    }];

    fn own() -> DpiSettings {
        DpiSettings {
            stages: vec![800, 1200, 1600, 2400, 3200],
            active: 1,
            shift: 400,
        }
    }

    #[test]
    fn a_step_goes_past_its_neighbours_and_never_doubles_one() {
        let past = set(&own(), 1, 2000).unwrap();
        assert_eq!(
            (past.stages, past.active),
            (vec![800, 1600, 2000, 2400, 3200], 2)
        );
        let there = set(&own(), 1, 2400).unwrap();
        assert_eq!((there.stages, there.active), (own().stages, 3));
        assert_eq!(set(&own(), 0, 2400), None, "another step is there");
        let other = set(&own(), 4, 500).unwrap();
        assert_eq!(
            (other.stages, other.active),
            (vec![500, 800, 1200, 1600, 2400], 2)
        );
        assert_eq!(set(&own(), 9, 500), None);
    }

    #[test]
    fn the_arrows_stop_at_both_ends_and_keep_to_what_the_mouse_offers() {
        let odd = [DpiRange {
            min: 250,
            max: 3000,
            step: 125,
        }];
        for (now, faster, then) in [
            (250, false, None),
            (250, true, Some(1000)),
            (1000, true, Some(2000)),
            (2000, true, Some(3000)),
            (3000, true, None),
            (3000, false, Some(2000)),
        ] {
            assert_eq!(next(&odd, now, faster), then, "{now} {faster}");
        }
        assert_eq!(next(&[], 800, true), None);
    }

    #[test]
    fn a_hand_finds_round_values_that_the_mouse_offers() {
        let mut last = 0;
        for i in 0..=1000 {
            let dpi = at(&G502, i as f32 / 1000.).unwrap();
            assert!(G502[0].accepts(dpi) && dpi >= last, "{dpi} after {last}");
            last = dpi;
        }
        assert_eq!((at(&G502, -1.), at(&G502, 2.)), (Some(100), Some(25600)));
        // Where a value is drawn, a hand finds it.
        for dpi in LADDER {
            let place = place((100, 25600), dpi);
            let found = at(&G502, place).unwrap();
            assert!(found.abs_diff(dpi) <= dpi / 16, "{dpi}: {found}");
        }
        let single = |v| DpiRange {
            min: v,
            max: v,
            step: 1,
        };
        let three = [single(400), single(800), single(1600)];
        assert_eq!(at(&three, 0.45), Some(800));
        assert_eq!(nearest(&three, 1000), Some(800));
        assert_eq!(nearest(&G502, 1630), Some(1650));
        assert_eq!(nearest(&G502, 60000), Some(25600));
        for (place, speed) in [(-1., -10), (0., -10), (0.49, 0), (0.56, 1), (2., 10)] {
            assert_eq!(of_place(place), speed);
        }
    }

    #[test]
    fn every_doubling_has_the_same_length() {
        let at = |dpi| place((100, 25600), dpi);
        assert_eq!((at(100), at(25600)), (0., 1.));
        assert!((at(400) - at(200) - (at(3200) - at(1600))).abs() < 1e-5);
        assert_eq!(place((800, 800), 800), 0.);
    }

    #[test]
    fn labels_that_have_no_room_are_left_out() {
        let speed = of_mouse(&G502, &own(), 1200).unwrap();
        for width in [400., 560., 900., 1200.] {
            let (steps, scale) = speed.labels(width);
            assert!(steps.iter().all(|t| !t.label.is_empty()));
            assert!(
                steps
                    .windows(2)
                    .all(|w| w[1].x - w[0].x >= 4. * LETTER + GAP - 0.1)
            );
            let ends = [scale.first(), scale.last()].map(|t| t.unwrap().label.clone());
            assert_eq!(ends, ["100", "25600"], "{width}");
        }
        // The first step says it.
        let mut own = own();
        own.stages[0] = 100;
        let (_, ends) = of_mouse(&G502, &own, 1200).unwrap().labels(560.);
        assert_eq!(ends[0].label, "25600");
    }
}
