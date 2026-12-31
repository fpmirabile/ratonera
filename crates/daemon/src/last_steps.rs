//! Remembers, as part of `Core`, which DPI step a button chose last on each model of mouse and in each
//! profile: for a mouse that is opened anew, and for the next service. `Core` decides which of them
//! still count.
//!
//! They are written down late, because somebody may go through them all: when nobody has chosen one for
//! a while, and before the service may end.
use crate::store::Store;
use ratonera_model::clock::Time;
use ratonera_model::{LastStep, LastSteps, ProfileId};
use std::collections::BTreeMap;
use std::time::Duration;

/// Nobody goes through the DPI steps any more, so where they ended can be written down.
const QUIET: Duration = Duration::from_secs(10);

pub struct StepsByModel {
    /// By `Mouse::model`, never an empty one: it would keep the place of those that come with a rename.
    steps: BTreeMap<String, LastSteps>,
    /// As they are on the disk.
    noted: BTreeMap<String, LastSteps>,
    /// Since when `steps` may differ from that. Nothing wakes up because of it.
    since: Option<Time>,
}

impl StepsByModel {
    pub fn new(store: &Store) -> Self {
        let mut steps = store.last_steps();
        let noted = steps.clone();
        steps.retain(|_, steps| !steps.is_empty());
        StepsByModel {
            noted,
            steps,
            since: None,
        }
    }

    pub fn of(&self, model: &str) -> LastSteps {
        self.steps.get(model).cloned().unwrap_or_default()
    }

    /// One mouse of this model has said `now`, and `before` the last time.
    pub fn heard(&mut self, model: &str, before: &LastSteps, now: &LastSteps, at: Time) {
        if before == now {
            return;
        }
        // Only what this mouse has changed: another one of its model may have chosen the others.
        let known = self.steps.entry(model.into()).or_default();
        known.retain(|id, _| now.contains_key(id) || !before.contains_key(id));
        let new = now.iter();
        let new = new.filter(|(id, last)| before.get(*id) != Some(last));
        known.extend(new.map(|(id, last)| (id.clone(), *last)));
        self.steps.retain(|_, steps| !steps.is_empty());
        self.since = Some(at);
    }

    /// The model has another name now. What is there already for the new one stays, and another mouse
    /// may go on under the old one.
    pub fn renamed(&mut self, old: &str, new: &str, at: Time) {
        if let Some(steps) = self.steps.get(old).cloned() {
            self.steps.entry(new.into()).or_insert(steps);
            self.since = Some(at);
        }
    }

    /// Those for which this is true, by model and profile.
    pub fn those(
        &self,
        is_it: impl Fn(&str, &ProfileId, &LastStep) -> bool,
    ) -> Vec<(String, Vec<ProfileId>)> {
        let all = self.steps.iter().map(|(model, steps)| {
            let steps = steps.iter().filter(|(id, last)| is_it(model, id, last));
            (model.clone(), steps.map(|(id, _)| id.clone()).collect())
        });
        all.filter(|(_, profiles): &(_, Vec<_>)| !profiles.is_empty())
            .collect()
    }

    /// What was chosen last with any mouse of this model in these profiles.
    pub fn forget(&mut self, model: &str, profiles: &[ProfileId], at: Time) {
        if let Some(steps) = self.steps.get_mut(model) {
            steps.retain(|id, _| !profiles.contains(id));
        }
        self.steps.retain(|_, steps| !steps.is_empty());
        self.since = Some(at);
    }

    /// If there is one.
    pub fn forget_one(&mut self, model: &str, profile: &ProfileId, at: Time) {
        let steps = self.steps.get_mut(model);
        if steps.is_some_and(|steps| steps.remove(profile).is_some()) {
            self.steps.retain(|_, steps| !steps.is_empty());
            self.since = Some(at);
        }
    }

    pub fn tick(&mut self, store: &Store, now: Time) {
        if self.since.is_some_and(|at| at + QUIET <= now) {
            self.note(store);
        }
    }

    /// While nobody presses anything, or before the service may end. What fails is no news: the step is
    /// still known, and the next change is another chance.
    pub fn note(&mut self, store: &Store) {
        self.since = None;
        if self.steps != self.noted && store.note_steps(&self.steps).is_ok() {
            self.noted = self.steps.clone();
        }
    }
}
