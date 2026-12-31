//! DPI steps for a mouse that does not say which ones it has. Only here: everyone else gets them
//! from `NativeMouse::own_dpi`.
use ratonera_model::device::DpiRange;
use ratonera_model::{DpiSettings, MAX_DPI_STAGES};

/// Our choice. One less than a profile may have, because the DPI in force may come between them.
const STEPS: [u16; MAX_DPI_STAGES - 1] = [400, 800, 1600, 3200];

/// Steps that this mouse offers, with the DPI in force as the active one. With two values to choose
/// from, every DPI button does something. `None` only without `ranges`.
pub(crate) fn ready_made(in_force: u16, ranges: &[DpiRange]) -> Option<DpiSettings> {
    let in_force = nearest(in_force, ranges)?;
    let mut stages: Vec<u16> = STEPS.iter().filter_map(|s| nearest(*s, ranges)).collect();
    stages.push(in_force);
    if stages.iter().all(|s| *s == in_force) {
        // All of them are at one end of what it offers.
        stages.extend([0, u16::MAX].iter().filter_map(|s| nearest(*s, ranges)));
    }
    stages.sort_unstable();
    stages.dedup();
    let others = stages.iter().filter(|s| **s != in_force);
    Some(DpiSettings {
        active: stages.iter().position(|s| *s == in_force)?,
        shift: others.min().copied().unwrap_or(in_force),
        stages,
    })
}

fn nearest(dpi: u16, ranges: &[DpiRange]) -> Option<u16> {
    let inside = |r: &DpiRange| {
        let above = dpi.clamp(r.min, r.max) - r.min;
        r.min + above - above % r.step
    };
    ranges
        .iter()
        .map(inside)
        .min_by_key(|near| near.abs_diff(dpi))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn range(min: u16, max: u16, step: u16) -> DpiRange {
        DpiRange { min, max, step }
    }

    #[test]
    fn steps_around_the_dpi_in_force() {
        let made = |dpi, ranges: &[DpiRange]| {
            let s = ready_made(dpi, ranges).unwrap();
            (s.stages, s.active, s.shift)
        };
        let g502 = [range(100, 25600, 50)];
        let usual = vec![400, 800, 1600, 3200];
        assert_eq!(made(1600, &g502), (usual.clone(), 2, 400));
        assert_eq!(made(400, &g502), (usual, 0, 800));
        let between = vec![400, 800, 1200, 1600, 3200];
        assert_eq!(made(1200, &g502), (between, 2, 400));
        // An office mouse with two values, and one that starts where ours end.
        let two = [range(1000, 1000, 1), range(1750, 1750, 1)];
        assert_eq!(made(1000, &two), (vec![1000, 1750], 0, 1750));
        let fast = [range(4000, 8000, 100)];
        assert_eq!(made(4000, &fast), (vec![4000, 8000], 0, 8000));
        assert_eq!(ready_made(800, &[]), None);
    }

    proptest! {
        #[test]
        fn no_dpi_button_is_dead(
            dpi: u16,
            ranges in proptest::collection::vec((1u16..30000, 0u16..30000, 1u16..500), 1..5),
        ) {
            let ranges: Vec<_> = ranges.iter().map(|(min, more, step)| range(*min, min + more, *step)).collect();
            let offered = |dpi: u16| ranges.iter().any(|r| r.accepts(dpi));
            let s = ready_made(dpi, &ranges).unwrap();
            prop_assert!(s.stages.iter().all(|s| offered(*s)) && offered(s.shift));
            prop_assert!(s.stages.is_sorted_by(|a, b| a < b) && s.stages.len() <= MAX_DPI_STAGES);
            let in_force = s.stages[s.active];
            prop_assert!(!offered(dpi) || in_force == dpi);
            let choice = ranges.iter().any(|r| r.min != in_force || r.max - r.min >= r.step);
            prop_assert!(!choice || s.stages.len() > 1 && s.shift != in_force);
        }
    }
}
