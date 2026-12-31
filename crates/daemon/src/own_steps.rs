//! Which of its own DPI steps a person chose on a mouse that works by itself, as during a pause. The
//! mouse says only which step it is on, and the button for "Precision mode" is told like the others.
use ratonera_model::{DpiSettings, LastStep, LastSteps, ProfileId};

/// The mouse went from one of its steps to another.
pub(crate) struct Moved {
    pub before: DpiSettings,
    pub now: DpiSettings,
    /// It has a button that goes from the last step to the first one.
    pub goes_round: bool,
}

/// It went to the step of "Precision mode". Coming back from there undoes that.
pub(crate) struct Slow {
    from: usize,
    profile: ProfileId,
    last: LastStep,
}

impl Moved {
    /// The later choice, if there was one in this profile with the mouse's own steps.
    pub fn note(&self, steps: &mut LastSteps, profile: &ProfileId, slow: &mut Option<Slow>) {
        let is_back = |slow: &Slow| is_slow(&self.before) && slow.from == self.now.active;
        if let Some(slow) = slow.take().filter(is_back) {
            // The person may have chosen something else in the window since then.
            if let Some(last) = own(steps, &slow.profile) {
                *last = slow.last;
            }
            return;
        }
        let Some(last) = own(steps, profile) else {
            return;
        };
        if is_slow(&self.now) {
            *slow = Some(Slow {
                from: self.before.active,
                profile: profile.clone(),
                last: *last,
            });
            if !self.can_be_a_step() {
                return;
            }
        }
        if let Some(dpi) = self.now.stages.get(self.now.active) {
            *last = LastStep {
                stage: self.now.active,
                dpi: *dpi,
                instead_of: None,
            };
        }
    }

    /// The buttons for the steps go one at a time.
    fn can_be_a_step(&self) -> bool {
        let (from, to) = (self.before.active, self.now.active);
        let last = self.now.stages.len().saturating_sub(1);
        from.abs_diff(to) == 1 || self.goes_round && (from, to) == (last, 0)
    }
}

fn is_slow(own: &DpiSettings) -> bool {
    own.stages.get(own.active) == Some(&own.shift)
}

fn own<'a>(steps: &'a mut LastSteps, profile: &ProfileId) -> Option<&'a mut LastStep> {
    let last = steps.get_mut(profile);
    last.filter(|last| last.instead_of.is_none())
}
