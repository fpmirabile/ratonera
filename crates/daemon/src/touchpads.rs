//! Decides about touchpads, as part of `Core`: what is shown, what is changed, and what each setting
//! was before us. The table of agents/touchpads.md is this file.
//!
//! What is asked for is shown at once. The desktop gets one change of a setting at a time; whatever
//! is asked for until it has answered goes together into the next one.
use crate::orders::touchpad::{
    Ask, Change, Clicks, Found, Id, Keeper, Outcome, Reading, Said, Setting, Value,
};
use crate::store::{Note, Store};
use ratonera_ipc::{Error, Result, SCROLL_SPEEDS, TouchpadSettings, TouchpadState, WhichTouchpad};
use ratonera_model::ipc::TouchpadKey;
use ratonera_model::printable;
use std::collections::BTreeMap;

const NOT_HERE: &str = "Ratonera cannot change the touchpad on this desktop yet. The desktop's own \
    settings can.";

#[derive(Default)]
pub struct Touchpads {
    /// What Linux has.
    found: Vec<Found>,
    /// What the desktop lets us change. It stays while the desktop is away.
    all: Vec<Touchpad>,
    last_key: u32,
    /// The desktop has said whether it can do it.
    is_known: bool,
    /// It answered the last time.
    answers: bool,
    /// As on disk. `None` until the first touchpad.
    notes: Option<Result<Vec<Note>>>,
    asks: Vec<Ask>,
}

struct Touchpad {
    key: TouchpadKey,
    keeper: Keeper,
    id: Id,
    which: WhichTouchpad,
    is_on: bool,
    off_with_mouse: bool,
    settings: BTreeMap<Setting, Held>,
    not_taken: bool,
}

struct Held {
    /// What is shown: `has`, or what we want it to be.
    now: Value,
    /// What the desktop has, as far as we know.
    has: Value,
    asked: Option<Asked>,
    /// Nobody heard what became of an earlier change: it may have been made, or still come. One that
    /// is answered ends this, because the desktop makes them one after the other.
    is_open: bool,
}

#[derive(Clone, Copy)]
struct Asked {
    to: Value,
    /// Somebody else came in between the first time.
    is_second: bool,
}

/// In the steps of the window.
#[derive(PartialEq)]
enum Step {
    Switch(bool),
    Place(i64),
}

fn step(setting: Setting, value: Value) -> Step {
    match (setting, value) {
        (_, Value::Switch(on)) => Step::Switch(on),
        (_, Value::Clicks(clicks)) => Step::Switch(clicks == Clicks::Fingers),
        (Setting::ScrollSpeed, Value::Number(speed)) => {
            let distance = |place: &usize| (SCROLL_SPEEDS[*place] - speed).abs();
            let places = 0..SCROLL_SPEEDS.len();
            let nearest = places.min_by(|a, b| distance(a).total_cmp(&distance(b)));
            Step::Place(nearest.unwrap_or(0) as i64)
        }
        (_, Value::Number(speed)) => Step::Place(crate::core::steps(speed).into()),
    }
}

fn shown(values: impl Iterator<Item = (Setting, Value)>) -> TouchpadSettings {
    let mut all = TouchpadSettings::default();
    for (setting, value) in values {
        match (setting, step(setting, value)) {
            (Setting::NaturalScroll, Step::Switch(on)) => all.natural_scroll = Some(on),
            (Setting::TapToClick, Step::Switch(on)) => all.tap_to_click = Some(on),
            (Setting::IgnoreWhileTyping, Step::Switch(on)) => all.ignore_while_typing = Some(on),
            (Setting::TwoFingerRightClick, Step::Switch(on)) => {
                all.two_finger_right_click = Some(on);
            }
            (Setting::Speed, Step::Place(step)) => all.speed = i8::try_from(step).ok(),
            (Setting::ScrollSpeed, Step::Place(step)) => all.scroll_speed = u8::try_from(step).ok(),
            // The desktop has another type than we know.
            _ => {}
        }
    }
    all
}

/// Only after `TouchpadState::check`.
fn values(wanted: &TouchpadSettings) -> Vec<(Setting, Value)> {
    let speed = |s: i8| Value::Number(f64::from(s) / 10.0);
    let scroll_speed = |place: u8| Value::Number(SCROLL_SPEEDS[usize::from(place)]);
    let all = [
        (Setting::Speed, wanted.speed.map(speed)),
        (
            Setting::NaturalScroll,
            wanted.natural_scroll.map(Value::Switch),
        ),
        (Setting::ScrollSpeed, wanted.scroll_speed.map(scroll_speed)),
        (Setting::TapToClick, wanted.tap_to_click.map(Value::Switch)),
        (
            Setting::IgnoreWhileTyping,
            wanted.ignore_while_typing.map(Value::Switch),
        ),
        (
            Setting::TwoFingerRightClick,
            wanted.two_finger_right_click.map(Value::Switch),
        ),
    ];
    let given = |(setting, value): (_, Option<Value>)| Some((setting, value?));
    all.into_iter().filter_map(given).collect()
}

impl Touchpads {
    pub fn take_asks(&mut self) -> Vec<Ask> {
        std::mem::take(&mut self.asks)
    }

    /// The built-in ones first.
    pub fn state(&self) -> Vec<TouchpadState> {
        let mut all: Vec<_> = self.all.iter().map(|t| self.show(t)).collect();
        all.sort_by_key(|t| (t.which != WhichTouchpad::BuiltIn, t.key));
        all
    }

    pub fn why_none(&self) -> Option<&'static str> {
        let is_none = self.is_known && self.all.is_empty() && !self.found.is_empty();
        is_none.then_some(NOT_HERE)
    }

    /// The program with the settings of the desktop.
    pub fn page(&self) -> Option<[&'static str; 2]> {
        Some(self.all.first()?.keeper.page())
    }

    fn show(&self, touchpad: &Touchpad) -> TouchpadState {
        let settings = touchpad.settings.iter();
        let before = settings.clone().filter_map(|(setting, held)| {
            let before = self.before(touchpad, *setting)?;
            (!held.now.is(before)).then_some((*setting, before))
        });
        TouchpadState {
            key: touchpad.key,
            which: touchpad.which,
            name: { touchpad.id.as_ref() }.map_or(String::new(), |model| printable(&model.name)),
            desktop: touchpad.keeper.name().into(),
            is_on: touchpad.is_on,
            off_with_mouse: touchpad.off_with_mouse,
            before: shown(before),
            now: shown(settings.map(|(setting, held)| (*setting, held.now))),
            not_taken: touchpad.not_taken,
        }
    }

    /// All that Linux has now.
    pub fn found(&mut self, found: Vec<Found>) {
        if self.found == found {
            return;
        }
        self.all.retain(|touchpad| match &touchpad.id {
            Some(model) => found.iter().any(|f| f.model == *model),
            None => !found.is_empty(),
        });
        self.is_known = false;
        self.found = found.clone();
        self.asks.push(Ask::Found(found));
    }

    pub fn look(&mut self) {
        if !self.found.is_empty() {
            self.asks.push(Ask::Look);
        }
    }

    fn at(&self, key: TouchpadKey) -> Result<usize> {
        let at = self.all.iter().position(|t| t.key == key);
        at.ok_or(Error::NoSuchTouchpad)
    }

    /// What we believe can be old: KDE does not say when the person presses the touchpad key. So
    /// the desktop is asked in any case.
    pub fn switch_on(&mut self, key: TouchpadKey) -> Result<()> {
        let id = self.all[self.at(key)?].id.clone();
        self.asks.push(Ask::SwitchOn(id));
        Ok(())
    }

    pub fn set(&mut self, store: &Store, key: TouchpadKey, wanted: TouchpadSettings) -> Result<()> {
        let at = self.at(key)?;
        self.show(&self.all[at]).check(&wanted)?;
        if !self.answers {
            self.look();
            let why = "The desktop does not answer right now. Try again in a moment.";
            return Err(Error::Refused(why.into()));
        }
        let mut notes = self.notes.clone().unwrap_or(Ok(vec![]))?;
        let touchpad = &self.all[at];
        let mut changes = vec![];
        for (setting, value) in values(&wanted) {
            let now = touchpad.settings[&setting].now;
            let value = match (now, value) {
                (Value::Clicks(_), Value::Switch(true)) => Value::Clicks(Clicks::Fingers),
                (Value::Clicks(_), Value::Switch(false)) => Value::Clicks(Clicks::Areas),
                (_, value) => value,
            };
            let before = self.before(touchpad, setting);
            // Exactly as it was, which can be finer than the steps of the window.
            let same = |other: &Value| step(setting, *other) == step(setting, value);
            let to = before.filter(same);
            let to = to.unwrap_or(if same(&now) { now } else { value });
            if to.is(now) {
                continue;
            }
            match notes.iter_mut().find(|n| touchpad.is_noted(n, setting)) {
                Some(note) => note.ours.push(to),
                None => notes.push(Note {
                    desktop: touchpad.keeper,
                    touchpad: touchpad.id.clone(),
                    setting,
                    before: now,
                    ours: vec![to],
                }),
            }
            changes.push((setting, to));
        }
        if changes.is_empty() {
            return Ok(());
        }
        store.note_touchpads(&notes)?;
        self.notes = Some(Ok(notes));
        self.all[at].not_taken = false;
        for (setting, to) in changes {
            let held = self.all[at].settings.get_mut(&setting).expect("checked");
            held.now = to;
            if held.asked.is_none() {
                self.send(at, setting, false);
            }
        }
        Ok(())
    }

    /// Asks the desktop for what is shown.
    fn send(&mut self, at: usize, setting: Setting, is_second: bool) {
        let before = self.before(&self.all[at], setting);
        let touchpad = &mut self.all[at];
        let held = touchpad.settings.get_mut(&setting).expect("one of them");
        let to = held.now;
        held.asked = Some(Asked { to, is_second });
        self.asks.push(Ask::Change(Change {
            id: touchpad.id.clone(),
            setting,
            from: held.has,
            to,
            is_back: before.is_some_and(|before| before.is(to)),
        }));
    }

    pub fn said(&mut self, store: &Store, said: Said) {
        match said {
            Said::Nobody => {
                self.is_known = true;
                self.answers = false;
            }
            Said::AnotherDesktop => {
                self.is_known = true;
                self.answers = false;
                self.all.clear();
            }
            Said::Read(keeper, readings) => {
                self.is_known = true;
                self.answers = true;
                // Another desktop has taken over.
                self.all.retain(|touchpad| touchpad.keeper == keeper);
                for reading in readings {
                    self.read(store, keeper, reading);
                }
            }
            Said::Changed(change, outcome) => self.changed(store, &change, outcome),
            Said::SwitchedOn(id, is_on) => {
                if let Some(touchpad) = self.all.iter_mut().find(|t| t.id == id) {
                    touchpad.is_on = is_on.unwrap_or(touchpad.is_on);
                    touchpad.not_taken = is_on != Some(true);
                }
            }
        }
    }

    fn read(&mut self, store: &Store, keeper: Keeper, reading: Reading) {
        // It may have been unplugged since.
        let is_there = |id: &Id| {
            let mut found = self.found.iter();
            found.any(|f| id.as_ref().is_none_or(|model| f.model == *model))
        };
        if !is_there(&reading.id) {
            return;
        }
        self.notes.get_or_insert_with(|| store.touchpad_notes());
        let known = self.all.iter().position(|t| t.id == reading.id);
        let at = known.unwrap_or_else(|| {
            self.last_key += 1;
            self.all.push(Touchpad {
                key: TouchpadKey(self.last_key),
                keeper,
                id: reading.id,
                which: reading.which,
                is_on: true,
                off_with_mouse: false,
                settings: BTreeMap::new(),
                not_taken: false,
            });
            self.all.len() - 1
        });
        let touchpad = &mut self.all[at];
        touchpad.is_on = reading.is_on;
        touchpad.off_with_mouse = reading.off_with_mouse;
        // Until its answer comes, a setting that we change stays.
        let values = &reading.values;
        touchpad
            .settings
            .retain(|setting, held| values.contains_key(setting) || held.asked.is_some());
        for (setting, value) in reading.values {
            let held = self.all[at].settings.get(&setting);
            if held.is_none_or(|held| held.asked.is_none()) {
                self.is_now(store, at, setting, value);
            }
        }
    }

    /// The desktop has this, and we want nothing else.
    fn settle(&mut self, at: usize, setting: Setting, value: Value) {
        let held = Held {
            now: value,
            has: value,
            asked: None,
            is_open: self.is_open(at, setting),
        };
        self.all[at].settings.insert(setting, held);
    }

    fn is_open(&self, at: usize, setting: Setting) -> bool {
        let held = self.all[at].settings.get(&setting);
        held.is_some_and(|held| held.is_open)
    }

    /// The same, and nobody knows from whom. If it is not from us, the person chose it.
    fn is_now(&mut self, store: &Store, at: usize, setting: Setting, value: Value) {
        self.settle(at, setting, value);
        let is_open = self.is_open(at, setting);
        self.change_note(store, at, setting, |mut note| {
            let is_ours = note.is_ours(value);
            if is_open {
                // One of ours can still come after it.
                note.before = if is_ours { note.before } else { value };
                return Some(note);
            }
            note.ours = vec![value];
            is_ours.then_some(note)
        });
    }

    /// The same, and we met it when we came to change it. So it is the person's, unless an earlier
    /// change of ours was still on its way.
    fn is_theirs(&mut self, store: &Store, at: usize, setting: Setting, value: Value) {
        if self.is_open(at, setting) {
            return self.is_now(store, at, setting, value);
        }
        self.settle(at, setting, value);
        self.change_note(store, at, setting, |_| None);
    }

    fn changed(&mut self, store: &Store, change: &Change, outcome: Outcome) {
        let Some(at) = self.all.iter().position(|t| t.id == change.id) else {
            return;
        };
        let touchpad = &mut self.all[at];
        let Some(held) = touchpad.settings.get_mut(&change.setting) else {
            return;
        };
        let Some(asked) = held.asked.take() else {
            return;
        };
        let (setting, now) = (change.setting, held.now);
        // Somebody has clicked again since.
        let is_newer = !now.is(asked.to);
        match outcome {
            // Those before it have been made too, or never will be.
            Outcome::Done | Outcome::NotTaken => held.is_open = false,
            Outcome::Unknown => held.is_open = true,
            Outcome::Was(_) => {}
        }
        // One of ours that has come in the meantime.
        let is_late = |theirs| {
            let note = self.note(&self.all[at], setting);
            self.is_open(at, setting) && note.is_some_and(|note| note.is_ours(theirs))
        };
        let is_late = matches!(outcome, Outcome::Was(theirs) if is_late(theirs));
        let touchpad = &mut self.all[at];
        let held = touchpad.settings.get_mut(&setting).expect("one of them");
        match outcome {
            Outcome::Done => {
                held.has = asked.to;
                // The desktop has nothing older of ours any more.
                self.change_note(store, at, setting, |mut note| {
                    let last = note.ours.iter().rposition(|ours| ours.is(asked.to));
                    note.ours.drain(..last.unwrap_or(0));
                    let is_over = !is_newer && note.before.is(asked.to);
                    (!is_over).then_some(note)
                });
                if is_newer {
                    self.send(at, setting, false);
                }
            }
            // To put something back that is not there any more would undo what the person did.
            Outcome::Was(theirs)
                if asked.is_second || (change.is_back && !is_newer && !is_late) =>
            {
                touchpad.not_taken = asked.is_second;
                self.is_theirs(store, at, setting, theirs);
            }
            Outcome::Was(theirs) if theirs.is(now) => self.is_theirs(store, at, setting, theirs),
            Outcome::Was(theirs) => {
                held.has = theirs;
                let before = |note| {
                    Some(Note {
                        before: theirs,
                        ..note
                    })
                };
                if is_late || self.change_note(store, at, setting, before) {
                    self.send(at, setting, true);
                } else {
                    self.all[at].not_taken = true;
                    self.is_theirs(store, at, setting, theirs);
                }
            }
            Outcome::NotTaken if is_newer => self.send(at, setting, false),
            Outcome::NotTaken => {
                touchpad.not_taken = true;
                let has = held.has;
                self.is_now(store, at, setting, has);
            }
            Outcome::Unknown => {
                // The note stays: nobody knows which of the two the desktop has. The next look does.
                held.now = held.has;
                touchpad.not_taken = true;
                self.answers = false;
                self.look();
            }
        }
    }

    fn note(&self, touchpad: &Touchpad, setting: Setting) -> Option<&Note> {
        let notes = self.notes.as_ref()?.as_ref().ok()?;
        notes.iter().find(|n| touchpad.is_noted(n, setting))
    }

    fn before(&self, touchpad: &Touchpad, setting: Setting) -> Option<Value> {
        Some(self.note(touchpad, setting)?.before)
    }

    /// `None` forgets it. False if there is none, or if it is not on disk.
    fn change_note(
        &mut self,
        store: &Store,
        at: usize,
        setting: Setting,
        change: impl FnOnce(Note) -> Option<Note>,
    ) -> bool {
        let Some(Ok(notes)) = &mut self.notes else {
            return false;
        };
        let touchpad = &self.all[at];
        let Some(place) = notes.iter().position(|n| touchpad.is_noted(n, setting)) else {
            return false;
        };
        match change(notes[place].clone()) {
            Some(note) if note == notes[place] => return true,
            Some(note) => notes[place] = note,
            None => drop(notes.remove(place)),
        }
        // What is there too much on disk would take a later choice of the person for ours, after a new
        // start. If this fails that can happen, and nothing worse.
        store.note_touchpads(notes).is_ok()
    }
}

impl Touchpad {
    fn is_noted(&self, note: &Note, setting: Setting) -> bool {
        note.desktop == self.keeper && note.touchpad == self.id && note.setting == setting
    }
}
