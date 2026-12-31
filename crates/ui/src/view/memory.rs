//! What this window has changed, for Ctrl+Z, next to what the service says is so.
use ratonera_ipc::{Revision, TouchpadSettings};
use ratonera_model::ipc::{MouseKey, TouchpadKey};
use ratonera_model::{AllSettings, Description, DeviceSpec, MouseId, ProfileId, Settings};
use std::collections::BTreeMap;
use std::mem::discriminant;

/// Everything that a person can change here and take back. The service keeps each of them apart, so
/// one can be refused, or changed by somebody else, without the others.
#[derive(Debug, Clone, PartialEq)]
pub enum Thing {
    /// The whole document.
    Settings(Settings),
    /// The document together with the person's own device files: what one file has. As the document
    /// it is the same thing.
    All(Box<AllSettings>),
    /// The pointer speed that the desktop has for this mouse.
    Speed(MouseKey, i8),
    /// The last one is what it had when "Mac-style touchpad" was turned on, which only this window
    /// knows.
    Touchpad(TouchpadKey, TouchpadSettings, Option<TouchpadSettings>),
    /// The profile chosen by hand. `None`: the one that the program in front asks for.
    Profile(Option<ProfileId>),
    StartWithSystem(bool),
    /// What the person says about this mouse. `None`: nothing.
    Description(MouseKey, Option<Description>),
}

impl Thing {
    fn document(&self) -> Option<&Settings> {
        match self {
            Thing::Settings(settings) => Some(settings),
            Thing::All(all) => Some(&all.settings),
            _ => None,
        }
    }

    /// The service tells the document without the files.
    fn is_as(&self, truth: &Thing) -> bool {
        match (self.document(), truth.document()) {
            (Some(this), Some(truth)) => this == truth,
            _ => match (self, truth) {
                (Thing::Touchpad(a, this, _), Thing::Touchpad(b, truth, _)) => {
                    (a, this) == (b, truth)
                }
                _ => self == truth,
            },
        }
    }

    /// Two values of the same thing.
    pub fn is_same(&self, other: &Thing) -> bool {
        match (self, other) {
            (Thing::Speed(a, _), Thing::Speed(b, _))
            | (Thing::Description(a, _), Thing::Description(b, _)) => a == b,
            (Thing::Touchpad(a, ..), Thing::Touchpad(b, ..)) => a == b,
            _ if self.document().is_some() => other.document().is_some(),
            _ => discriminant(self) == discriminant(other),
        }
    }
}

/// Before and after, each thing once.
type Step = Vec<[Thing; 2]>;

/// One for the whole window. Ctrl+Z goes back in it, Ctrl+Shift+Z forward.
#[derive(Default)]
pub struct History {
    steps: Vec<Step>,
    /// How many of them are done and not taken back.
    at: usize,
    /// Every mouse that this service has shown.
    numbers: BTreeMap<MouseKey, MouseId>,
}

const MAX_UNDO: usize = 100;

impl History {
    pub fn add(&mut self, step: Step) {
        self.steps.truncate(self.at);
        self.steps.push(step);
        if self.steps.len() > MAX_UNDO {
            self.steps.remove(0);
        }
        self.at = self.steps.len();
    }

    pub fn can_undo(&self) -> bool {
        self.at > 0
    }

    /// What has to be so again.
    pub fn undo(&mut self) -> Option<Vec<Thing>> {
        self.at = self.at.checked_sub(1)?;
        let before = self.steps[self.at].iter();
        Some(before.map(|[before, _]| before.clone()).collect())
    }

    pub fn redo(&mut self) -> Option<Vec<Thing>> {
        let after = self.steps.get(self.at)?.iter();
        self.at += 1;
        Some(after.map(|[_, after]| after.clone()).collect())
    }

    /// This is so now, whatever was done here. If that is not where the history stands, it goes to
    /// the nearest step where it was so, and forgets the steps after that one as far as they are
    /// about this thing. Ctrl+Z would otherwise take back what others did.
    pub fn go_to(&mut self, truth: &Thing) {
        // Its values one after the other: before the first change of it, and after each.
        let places: Vec<(usize, [Thing; 2])> = { self.steps.iter().enumerate() }
            .filter_map(|(i, s)| Some((i, s.iter().find(|c| c[0].is_same(truth))?.clone())))
            .collect();
        let Some((_, [first, _])) = places.first() else {
            return;
        };
        let values: Vec<&Thing> = [first]
            .into_iter()
            .chain(places.iter().map(|(_, [_, after])| after))
            .collect();
        let now = places.iter().filter(|(i, _)| *i < self.at).count();
        if values[now].is_as(truth) {
            return;
        }
        let same = { values.iter().enumerate() }.filter(|(_, v)| v.is_as(truth));
        let nearest = same.map(|(i, _)| i).min_by_key(|i| i.abs_diff(now));
        // If it never was so, none of them can be taken back.
        let first = places[nearest.unwrap_or(0)..].first().map(|(i, _)| *i);
        self.forget_from(first.unwrap_or(self.steps.len()), truth);
    }

    /// The service has made this of the document, and not quite what it was asked for.
    pub fn now_is(&mut self, truth: &Settings) {
        let (done, undone) = self.steps.split_at_mut(self.at);
        let is_it = |c: &&mut [Thing; 2]| c[0].document().is_some();
        let before = done.iter_mut().rev().flatten();
        let before = before.filter(is_it).take(1).map(|[_, after]| after);
        let next = undone.iter_mut().flatten();
        let next = next.filter(is_it).take(1).map(|[before, _]| before);
        for thing in before.chain(next) {
            match thing {
                Thing::Settings(settings) => *settings = truth.clone(),
                Thing::All(all) => all.settings = truth.clone(),
                _ => {}
            }
        }
    }

    /// These files were there when the last file with all settings, `new`, took their place. Returns
    /// what `undo` had for that until now, and what it has instead.
    pub fn had_files(
        &mut self,
        new: &AllSettings,
        files: &[DeviceSpec],
    ) -> Option<[Box<AllSettings>; 2]> {
        let mut changes = self.steps.iter_mut().flatten().rev();
        let [Thing::All(before), Thing::All(after)] =
            changes.find(|c| matches!(c, [Thing::All(_), _]))?
        else {
            return None;
        };
        if **after != *new || before.own_files == files {
            return None;
        }
        let old = before.clone();
        before.own_files = files.to_vec();
        Some([old, before.clone()])
    }

    /// It is not offered here any more.
    pub fn forget(&mut self, thing: &Thing) {
        self.forget_from(0, thing);
    }

    /// These mice are here now. One that is plugged in again has another number, and Ctrl+Z is still
    /// about it. Of several of the same model nobody knows which one is back, so nothing can be taken
    /// back for them.
    pub fn hear_numbers(&mut self, mice: &[(MouseKey, MouseId)]) {
        for (new, id) in mice {
            if self.numbers.insert(*new, *id).is_some() {
                continue;
            }
            let is_gone = |(key, of): &(&MouseKey, &MouseId)| {
                *of == id && !mice.iter().any(|(there, _)| there == *key)
            };
            let gone = self.numbers.iter().filter(is_gone);
            let gone: Vec<_> = gone.map(|(key, _)| *key).collect();
            let is_sure = gone.len() == 1;
            for old in gone {
                self.numbers.remove(&old);
                self.renumber(old, is_sure.then_some(*new));
            }
        }
    }

    /// The mouse has another number now. `None`: nobody knows which one.
    fn renumber(&mut self, old: MouseKey, new: Option<MouseKey>) {
        let Some(new) = new else {
            self.forget(&Thing::Speed(old, 0));
            return self.forget(&Thing::Description(old, None));
        };
        let changes = self.steps.iter_mut().flatten();
        for thing in changes.flatten() {
            if let Thing::Speed(key, _) | Thing::Description(key, _) = thing
                && *key == old
            {
                *key = new;
            }
        }
    }

    fn forget_from(&mut self, first: usize, thing: &Thing) {
        for i in (first..self.steps.len()).rev() {
            let step = &mut self.steps[i];
            step.retain(|c| !c[0].is_same(thing));
            if step.is_empty() {
                self.steps.remove(i);
                self.at -= usize::from(self.at > i);
            }
        }
    }

    /// A new service gives its own numbers to mice and touchpads, so nothing can be taken back.
    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

/// The settings with the changes that are still on their way.
#[derive(Default)]
pub struct Document {
    pub shown: Settings,
    /// The last word of the service.
    pub truth: Settings,
    pub revision: Revision,
    /// On its way to the service.
    pub sent: Option<Settings>,
    /// It was sent and nobody knows what became of it.
    pub in_doubt: bool,
    /// All settings of a file, which take its place as soon as nothing else is on its way.
    pub brings_in: Option<Box<AllSettings>>,
    /// The service has told it. Before that, no difference is a change from outside.
    pub is_known: bool,
}

impl Document {
    pub fn is_unsaved(&self) -> bool {
        self.shown != self.truth
    }

    /// The service has these now. What is shown stays, and is sent if it differs.
    pub fn confirm(&mut self, truth: Settings, revision: Revision) {
        self.truth = truth;
        self.revision = revision;
        self.in_doubt = false;
    }

    /// The service has these now, and what is shown was not accepted or is old.
    pub fn go_to(&mut self, truth: Settings, revision: Revision) {
        self.shown = truth.clone();
        self.confirm(truth, revision);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn speed(n: i8) -> Thing {
        Thing::Speed(MouseKey(1), n)
    }

    fn start(on: bool) -> Thing {
        Thing::StartWithSystem(on)
    }

    fn history() -> History {
        let mut history = History::default();
        history.add(vec![[speed(0), speed(1)]]);
        history.add(vec![[speed(1), speed(2)], [start(false), start(true)]]);
        history.add(vec![[speed(2), speed(3)]]);
        history
    }

    #[test]
    fn what_others_change_is_forgotten_and_the_rest_stays() {
        let mut all = history();
        all.go_to(&speed(3));
        assert_eq!(all.undo(), Some(vec![speed(2)]));
        all.go_to(&speed(2));
        assert_eq!(all.redo(), Some(vec![speed(3)]));

        // It was refused: the last one is gone.
        let mut all = history();
        all.go_to(&speed(2));
        assert_eq!(all.redo(), None);
        let both = vec![speed(1), start(false)];
        assert_eq!(all.undo(), Some(both));

        // Never like this before, so only the other thing can be taken back.
        let mut all = history();
        all.go_to(&speed(7));
        assert_eq!(all.undo(), Some(vec![start(false)]));
        assert_eq!(all.undo(), None);
    }

    #[test]
    fn only_a_hundred_steps() {
        let mut all = History::default();
        for n in 0..=MAX_UNDO {
            all.add(vec![[speed(n as i8), speed(n as i8 + 1)]]);
        }
        let mut last = None;
        while let Some(before) = all.undo() {
            last = Some(before);
        }
        assert_eq!(last, Some(vec![speed(1)]));
    }

    #[test]
    fn a_new_change_forgets_what_was_taken_back() {
        let mut all = History::default();
        all.add(vec![[speed(0), speed(1)]]);
        all.add(vec![[speed(1), speed(2)]]);
        assert!(all.undo().is_some() && all.undo().is_some());
        all.add(vec![[start(false), start(true)]]);
        assert_eq!(all.redo(), None);
        assert_eq!(all.undo(), Some(vec![start(false)]));
        assert_eq!(all.undo(), None);
    }
}
