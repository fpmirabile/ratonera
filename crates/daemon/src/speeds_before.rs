//! Remembers, as part of `Core`, which speed the desktop had for a mouse before we changed it first.
//!
//! **That stays noted until the desktop says that it has it again.** So it is on the disk before the
//! speed is changed, or it is not changed; and giving it back only makes it owed. Whenever the service
//! is killed, the next one knows what is left to do.
//!
//! Each desktop has notes of its own: who uses two of them has a speed in each.
use crate::orders::speed::SpeedKeeper;
use crate::store::{SpeedBefore, Store};
use ratonera_ipc::Result;
use ratonera_model::ipc::MouseKey;
use std::collections::BTreeMap;

/// Takes the place of a model where a desktop has one speed for all mice.
pub const ALL_MICE: &str = "all-mice";

pub struct SpeedsBefore {
    /// The desktop that is there. KDE until one says so.
    keeper: SpeedKeeper,
    /// By desktop and model, or `ALL_MICE`, also of mice that are not connected. Two mice of one model
    /// cannot be told apart the next time, so both get the one of the mouse that was changed first.
    notes: BTreeMap<(SpeedKeeper, String), SpeedBefore>,
    /// Orders that the desktop has not carried out yet, each with its model, or `ALL_MICE`, and its
    /// mouse.
    under_way: Vec<(String, Option<MouseKey>)>,
    /// The service ends, and nobody carries out what is ordered from now on.
    is_ending: bool,
}

impl SpeedsBefore {
    /// With what earlier services have noted.
    pub fn new(store: &Store) -> Self {
        SpeedsBefore {
            keeper: SpeedKeeper::Kde,
            notes: store.speeds_before(),
            under_way: vec![],
            is_ending: false,
        }
    }

    pub fn keeper(&self) -> SpeedKeeper {
        self.keeper
    }

    pub fn is_kept_by(&mut self, keeper: SpeedKeeper) {
        self.keeper = keeper;
        self.under_way.clear();
    }

    /// `None`: we have not changed it, or it is back.
    pub fn of(&self, model: &str) -> Option<SpeedBefore> {
        self.notes.get(&(self.keeper, model.into())).cloned()
    }

    /// One that was given back, and the desktop has not confirmed it.
    pub fn is_owed(&self, model: &str) -> bool {
        self.of(model).is_some_and(|before| before.is_owed)
    }

    /// On some desktop is a speed of ours, and nobody has given it back.
    pub fn has_changed(&self) -> bool {
        self.notes.values().any(|before| !before.is_owed)
    }

    /// The model has another name now, on every desktop. `is_free`: no other mouse goes on under the old
    /// one.
    pub fn renamed(&mut self, store: &Store, old: &str, new: &str, is_free: bool) {
        if is_free {
            let its = self.under_way.iter_mut().filter(|(its, _)| its == old);
            its.for_each(|(its, _)| *its = new.into());
        }
        for keeper in SpeedKeeper::ALL.into_iter().filter(|k| !k.is_for_all()) {
            let [was, is] = [old, new].map(|model| (keeper, model.to_owned()));
            let Some(before) = self.notes.get(&was).cloned() else {
                continue;
            };
            if self.notes.contains_key(&is) {
                continue;
            }
            // If it cannot be noted, this service still knows it.
            let _ = store.remember_speed(keeper, new, &before);
            self.notes.insert(is, before);
            if is_free {
                self.notes.remove(&was);
                store.forget_speed(keeper, old);
            }
        }
    }

    /// The person has set another speed since ours, in the desktop or with another program. Then nothing
    /// has to come back. `now`: what the mice of this model have, as far as anybody knows.
    pub fn forget_if_theirs(&mut self, store: &Store, model: &str, now: &[f64]) {
        // Two of one model can have different speeds, and share the note.
        let ([now], false) = (now, self.is_busy(model)) else {
            return;
        };
        let is_it = |speed: &f64| (speed - now).abs() < 1e-6;
        let is_theirs = |b: SpeedBefore| !b.ours.is_empty() && !b.ours.iter().any(is_it);
        if (self.of(model)).is_some_and(|b| !is_it(&b.speed) && is_theirs(b)) {
            self.forget(store, model);
        }
    }

    fn forget(&mut self, store: &Store, model: &str) {
        self.notes.remove(&(self.keeper, model.into()));
        store.forget_speed(self.keeper, model);
    }

    /// To be called before the speed is changed from `now` to `wanted`. If this fails, it must not be
    /// changed.
    pub fn about_to_change(
        &mut self,
        store: &Store,
        model: &str,
        now: f64,
        wanted: f64,
    ) -> Result<()> {
        let known = self.of(model);
        // What is owed is the older one, and still the person's own.
        let speed = known.as_ref().map_or(now, |before| before.speed);
        // The desktop still has the one of now if we end before it is changed, or it refuses.
        let mut ours = match &known {
            Some(before) if self.is_busy(model) => before.ours.clone(),
            _ => vec![now],
        };
        ours.retain(|ours| *ours != speed && *ours != wanted);
        ours.push(wanted);
        let before = SpeedBefore {
            speed,
            is_owed: false,
            ours,
        };
        if known.as_ref() != Some(&before) {
            store.remember_speed(self.keeper, model, &before)?;
            self.notes.insert((self.keeper, model.into()), before);
        }
        Ok(())
    }

    /// The mouse was given back, and the desktop is to get `of` for it. Fails if a service that ends
    /// before the desktop has taken it leaves no note for the next one.
    pub fn owe(&mut self, store: &Store, model: &str) -> Result<()> {
        let Some(before) = self.notes.get_mut(&(self.keeper, model.into())) else {
            return Ok(());
        };
        before.is_owed = true;
        store.owe_speed(self.keeper, model, before)
    }

    /// All, connected or not, on every desktop. They get it when the desktop offers it for them. Goes on
    /// after one that fails.
    pub fn owe_all(&mut self, store: &Store) -> Result<()> {
        let mut done = Ok(());
        for ((keeper, model), before) in &mut self.notes {
            before.is_owed = true;
            done = done.and(store.owe_speed(*keeper, model, before));
        }
        done
    }

    /// The desktop is told to change the speed of this mouse. `None`: of all.
    pub fn is_ordered(&mut self, model: &str, whose: Option<MouseKey>) {
        if !self.is_ending {
            self.under_way.push((model.into(), whose));
        }
    }

    /// Whoever quits waits for what is under way, and for nothing that comes later. The next service
    /// knows by the note what is left.
    pub fn ends(&mut self) {
        self.is_ending = true;
    }

    /// The desktop is changing the speed of a mouse of this model. Those of others say nothing about it.
    fn is_busy(&self, model: &str) -> bool {
        self.under_way.iter().any(|(its, _)| its == model)
    }

    /// What the desktop has now is not the last word.
    pub fn is_under_way(&self, whose: Option<MouseKey>) -> bool {
        self.under_way.iter().any(|(_, its)| *its == whose)
    }

    pub fn is_any_under_way(&self) -> bool {
        !self.under_way.is_empty()
    }

    pub fn is_done(&mut self, whose: Option<MouseKey>) {
        if let Some(i) = self.under_way.iter().position(|(_, its)| *its == whose) {
            self.under_way.remove(i);
        }
    }

    /// It has gone, with all that it was told.
    pub fn nothing_is_under_way(&mut self) {
        self.under_way.clear();
    }

    /// The desktop says that a mouse of this model has the speed `now`, and `last` the time before.
    /// `None`: it does not offer it. Returns what it has to be told now.
    pub fn heard(
        &mut self,
        store: &Store,
        model: &str,
        last: Option<f64>,
        now: Option<f64>,
    ) -> Option<f64> {
        let owed = self.of(model).filter(|before| before.is_owed)?.speed;
        if now? == owed {
            // It has it for a moment, and gets another one.
            if self.is_busy(model) {
                return None;
            }
            self.forget(store, model);
            return None;
        }
        // It did not offer the speed then, so now is the time. No second try after a refusal: that
        // could go on for ever.
        last.is_none().then_some(owed)
    }
}
