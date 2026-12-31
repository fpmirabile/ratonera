//! Decides about the keys that open the second actions, as part of `Core`: when the desktop is asked
//! for them, and what is remembered of its answer.
//!
//! The desktop is asked only while the profile in use has such a key, and then for those of all
//! profiles and mice: KDE forgets a key that is missing and would ask the person again. Only a key
//! that was refused is left out, because GNOME refuses all that is asked for together.
use crate::orders::hold_key::{Ask, Said};
use crate::store::{KeyNote, Store};
use ratonera_ipc::KeyToHold;
use std::collections::{BTreeMap, BTreeSet};

pub struct KeysToHold {
    /// Those of the profile in use, for the mice that are used.
    needed: BTreeSet<u16>,
    /// As on disk.
    note: KeyNote,
    /// What the desktop has said since it was asked. Never `Refused`: that is in the note.
    is: KeyToHold,
    /// What the desktop was asked for last, each with its number.
    asked: BTreeMap<u16, u32>,
    down: BTreeSet<u16>,
}

impl KeysToHold {
    pub fn new(store: &Store) -> Self {
        KeysToHold {
            needed: BTreeSet::new(),
            note: store.key_note(),
            is: KeyToHold::Unknown,
            asked: BTreeMap::new(),
            down: BTreeSet::new(),
        }
    }

    pub fn state(&self) -> KeyToHold {
        let refused = &self.note.refused;
        if !self.needed.is_empty() && self.needed.is_subset(refused) {
            return KeyToHold::Refused;
        }
        let mut is = self.is.clone();
        match &mut is {
            KeyToHold::Ready(keys) => keys.extend(refused.iter().map(|key| (*key, String::new()))),
            // Nobody says that it has a key there, but it was pressed.
            KeyToHold::ByHand(names) => names.retain(|key, _| !self.note.worked.contains(key)),
            _ => {}
        }
        is
    }

    /// `all` are the keys in the settings, and `needed` those that count now. Returns what to ask the
    /// desktop, if that is something else than before.
    pub fn follow(
        &mut self,
        store: &Store,
        all: &BTreeSet<u16>,
        needed: BTreeSet<u16>,
        is_paused: bool,
    ) -> Option<Ask> {
        self.needed = needed;
        // Whoever chooses one again wants to be asked, and KDE forgets those that are gone.
        let gone = |keys: &BTreeSet<u16>| keys.difference(all).copied().collect::<Vec<_>>();
        let (refused, worked) = (gone(&self.note.refused), gone(&self.note.worked));
        if !refused.is_empty() || !worked.is_empty() {
            self.ask_anew(&refused);
            self.note.worked.retain(|key| all.contains(key));
            self.keep_note(store);
        }

        let number = |key: &u16| self.note.rounds.get(key).copied().unwrap_or_default();
        let usable = all.difference(&self.note.refused);
        let usable: BTreeMap<_, _> = usable.map(|key| (*key, number(key))).collect();
        let is_needed = self.needed.iter().any(|key| usable.contains_key(key));
        // The question of the desktop is a window of its own, and the profile can follow it. The
        // question must not go away because of that.
        let is_open = !self.asked.is_empty() && self.is_unanswered() && !is_paused;
        let keys = match is_needed || (is_open && self.asked == usable) {
            true => usable,
            false => BTreeMap::new(),
        };
        if keys == self.asked {
            return None;
        }
        self.asked = keys.clone();
        if self.is != KeyToHold::NotHere {
            self.is = KeyToHold::Unknown;
        }
        Some(Ask::Keys(keys))
    }

    fn is_unanswered(&self) -> bool {
        matches!(self.is, KeyToHold::Unknown | KeyToHold::Asking)
    }

    /// The next question for these is a new one.
    fn ask_anew(&mut self, keys: &[u16]) {
        for key in keys {
            self.note.refused.remove(key);
            *self.note.rounds.entry(*key).or_default() += 1;
        }
    }

    /// Without the note the person is asked again after the next start of the service.
    fn keep_note(&self, store: &Store) {
        let _ = store.note_key(&self.note);
    }

    /// The person wants to be asked. `follow` comes next.
    pub fn ask_again(&mut self, store: &Store) {
        let has_none = |key: &&u16| match &self.is {
            KeyToHold::Ready(keys) => keys.get(key).is_some_and(String::is_empty),
            _ => false,
        };
        let is_refused = |key: &&u16| self.note.refused.contains(key) || has_none(key);
        let refused: Vec<u16> = self.needed.iter().filter(is_refused).copied().collect();
        if !refused.is_empty() {
            self.ask_anew(&refused);
            self.keep_note(store);
        }
        if !self.is_unanswered() {
            self.is = KeyToHold::Unknown;
            self.asked.clear();
        }
    }

    /// Returns the keys that went up or down by this. `follow` comes next.
    pub fn said(&mut self, store: &Store, said: Said) -> Vec<(u16, bool)> {
        let is = match said {
            // One that is not asked for any more was on its way.
            Said::Key(key, _) if !self.asked.contains_key(&key) => return vec![],
            Said::Key(key, down) => {
                match down {
                    true => self.down.insert(key),
                    false => self.down.remove(&key),
                };
                self.works(store, [key].into());
                return vec![(key, down)];
            }
            Said::IsHere(true) if self.is == KeyToHold::NotHere => KeyToHold::Unknown,
            Said::IsHere(false) if self.is_unanswered() => KeyToHold::NotHere,
            Said::IsHere(_) => return vec![],
            Said::Is(_) if self.asked.is_empty() => return vec![],
            Said::Is(KeyToHold::Refused) => {
                let asked: BTreeSet<u16> = self.asked.keys().copied().collect();
                // The person was not asked about those that they have allowed before.
                let mut refused = &asked - &self.note.worked;
                if refused.is_empty() {
                    refused = asked;
                }
                self.note.refused.extend(refused);
                self.keep_note(store);
                KeyToHold::Unknown
            }
            Said::Is(is) => is,
        };
        if let KeyToHold::Ready(keys) = &is {
            let with_key = keys.iter().filter(|(_, text)| !text.is_empty());
            self.works(store, with_key.map(|(key, _)| *key).collect());
        }
        self.is = is;
        self.let_go()
    }

    fn works(&mut self, store: &Store, keys: BTreeSet<u16>) {
        if !keys.is_subset(&self.note.worked) {
            self.note.worked.extend(keys);
            self.keep_note(store);
        }
    }

    /// The desktop tells nothing more about those that were down.
    pub fn let_go(&mut self) -> Vec<(u16, bool)> {
        let down = std::mem::take(&mut self.down).into_iter();
        down.map(|key| (key, false)).collect()
    }
}
