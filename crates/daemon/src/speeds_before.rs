//! Remembers, as part of `Core`, which speed the desktop had for a mouse before we changed it first.
//!
//! **That stays noted until the desktop says that it has it again.** So it is on the disk before the
//! speed is changed, or it is not changed; and giving it back only makes it owed. Whenever the service
//! is killed, the next one knows what is left to do.
use crate::store::{SpeedBefore, Store};
use ratonera_ipc::Result;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub struct SpeedsBefore {
    /// By `Mouse::model`, of those that are there. Two mice of one model cannot be told apart the next
    /// time, so both get the one of the mouse that was changed first.
    by_model: BTreeMap<String, SpeedBefore>,
}

impl SpeedsBefore {
    /// `None`: we have not changed it, or it is back.
    pub fn of(&self, model: &str) -> Option<SpeedBefore> {
        self.by_model.get(model).copied()
    }

    pub fn models(&self) -> Vec<String> {
        self.by_model.keys().cloned().collect()
    }

    /// The models whose mice were given back, and the desktop has not confirmed the speed.
    pub fn owed(&self) -> Vec<String> {
        let owed = self.by_model.iter().filter(|(_, before)| before.is_owed);
        owed.map(|(model, _)| model.clone()).collect()
    }

    /// A mouse of this model has come. An earlier service may have changed its speed.
    pub fn came(&mut self, store: &Store, model: &str) {
        if let Some(before) = store.speed_before(model) {
            self.by_model.insert(model.into(), before);
        }
    }

    /// No others are there any more. Their notes stay on the disk.
    pub fn only(&mut self, models: &BTreeSet<String>) {
        self.by_model.retain(|model, _| models.contains(model));
    }

    /// The model has another name now. `is_free`: no other mouse goes on under the old one.
    pub fn renamed(&mut self, store: &Store, old: &str, new: &str, is_free: bool) {
        let known = |model: &str| self.of(model).or_else(|| store.speed_before(model));
        if let (Some(before), None) = (known(old), known(new)) {
            // If it cannot be noted, this service still knows it.
            let _ = store.remember_speed(new, before);
            self.by_model.insert(new.into(), before);
            if is_free {
                store.forget_speed(old);
            }
        }
    }

    /// To be called before the speed is changed, which is `now`. If this fails, it must not be changed.
    pub fn about_to_change(&mut self, store: &Store, model: &str, now: f64) -> Result<()> {
        // What is owed is the older one, and still the person's own.
        let before = SpeedBefore {
            speed: self.of(model).map_or(now, |before| before.speed),
            is_owed: false,
        };
        if self.of(model) != Some(before) {
            store.remember_speed(model, before)?;
            self.by_model.insert(model.into(), before);
        }
        Ok(())
    }

    /// The mouse was given back, and the desktop is to get `of` for it. Fails if a service that ends
    /// before the desktop has taken it leaves no note for the next one.
    pub fn owe(&mut self, store: &Store, model: &str) -> Result<()> {
        let Some(before) = self.by_model.get_mut(model) else {
            return Ok(());
        };
        before.is_owed = true;
        store.owe_speed(model, before.speed)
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
            self.by_model.remove(model);
            store.forget_speed(model);
            return None;
        }
        // It did not offer the speed then, so now is the time. No second try after a refusal: that
        // could go on for ever.
        last.is_none().then_some(owed)
    }
}
