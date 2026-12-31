use crate::playback::{Run, Step, wheel};
use crate::{Effect, Event};
use ratonera_model::clock::Time;
use ratonera_model::{
    Action, ButtonEvent, ButtonId, Config, DpiSettings, LastStep, LastSteps, Lighting, MacroMode,
    Mouse, Problems, Profile, ProfileId, is_on_keyboard,
};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

/// A held scroll action repeats like the wheel tilt of a mouse does. Placeholders until the real
/// timing is measured (test T5).
const SCROLL_DELAY: Duration = Duration::from_millis(300);
const SCROLL_EVERY: Duration = Duration::from_millis(60);

/// Moved less than this, in counts of the mouse, a button that scrolls is a click. From 1000 DPI on
/// it is a hundredth of an inch, so that a fast mouse can be clicked too. A hand has to try it.
const STILL: i32 = 10;
/// How far one count scrolls, in 120ths of a wheel step: 40 counts are a step, so the page goes
/// about as far as the pointer would have. A hand has to try it.
const PER_COUNT: i32 = 3;

/// A key opens the second actions for so long without being used, because its release can be lost.
/// Longer than a hand waits with it, and short enough to wait for. A guess, to be tried by people.
pub const HELD_AT_MOST: Duration = Duration::from_secs(60);

/// What a button that is down does until it goes up. Chosen on press.
#[derive(PartialEq)]
enum Held {
    /// Everything was done on press.
    Nothing,
    /// Codes to release, in the order they were pressed.
    Keys(Vec<u16>),
    Scroll {
        x: i32,
        y: i32,
        next: Time,
    },
    /// A macro that plays while the button is held.
    Macro(String),
    GShift,
    DpiShift,
    /// Scrolls by moving the mouse, for all buttons that do it at once: `Engine::drag`.
    MoveToScroll,
    /// Told as pressed.
    Heard,
}

/// Since the first of the buttons that scroll went down.
#[derive(Default)]
struct Drag {
    /// How far the mouse is from there, until it scrolls.
    x: i32,
    y: i32,
    /// It has moved enough, so no button is a click any more.
    scrolls: bool,
    /// What is missing to whole steps of the wheel.
    rest_x: i32,
    rest_y: i32,
}

pub struct Engine {
    mouse: Mouse,
    /// Valid for `mouse`, with canonical button names.
    config: Config,
    /// Index of the active profile.
    active: usize,
    /// See "DPI steps" in the crate docs.
    steps: LastSteps,
    own_dpi: Option<DpiSettings>,
    pressed: BTreeMap<ButtonId, Held>,
    /// Keys of the keyboard that are down, and when that was last seen: told, or used.
    keys: BTreeMap<u16, Time>,
    drag: Drag,
    /// How many buttons and macros hold each code, in the order they were pressed.
    outputs: Vec<(u16, u32)>,
    /// At most one for each macro.
    runs: Vec<Run>,
    listens: bool,
    watched: bool,
    /// Told to be down while watched.
    told: BTreeSet<ButtonId>,
    locked: bool,
    by_button: bool,
}

impl Engine {
    /// Fails if `config` does not fit this mouse.
    pub fn new(mouse: &Mouse, config: Config) -> Result<Engine, Problems> {
        config.validate(mouse)?;
        Ok(Engine {
            active: index(&config, &config.default_profile).expect("validated"),
            config: canonical(config, mouse),
            mouse: mouse.clone(),
            steps: LastSteps::new(),
            own_dpi: None,
            pressed: BTreeMap::new(),
            keys: BTreeMap::new(),
            drag: Drag::default(),
            outputs: vec![],
            runs: vec![],
            listens: false,
            watched: false,
            told: BTreeSet::new(),
            locked: false,
            by_button: false,
        })
    }

    /// The DPI steps that the mouse has by itself, for the profiles that set none.
    pub fn set_own_dpi(&mut self, own: Option<DpiSettings>) {
        self.own_dpi = own;
    }

    /// What buttons have chosen, by the profile.
    pub fn last_steps(&self) -> &LastSteps {
        &self.steps
    }

    /// Those that another engine for this mouse had.
    pub fn go_on_with(&mut self, steps: LastSteps) {
        self.steps = steps;
    }

    pub fn mouse(&self) -> &Mouse {
        &self.mouse
    }

    /// The active one.
    pub fn profile(&self) -> &Profile {
        &self.config.profiles[self.active]
    }

    /// A button of the mouse chose this profile, and not an `Event::SelectProfile` since then.
    pub fn chosen_by_button(&self) -> bool {
        self.by_button
    }

    /// The buttons to hold back from the desktop. See the rules in the crate docs.
    pub fn handled(&self) -> BTreeSet<ButtonId> {
        let can = self.mouse.capabilities.buttons.iter();
        let is_told = self.listens || self.watched;
        let all = can.flat_map(|b| &b.remappable).filter(|_| is_told);
        self.reassigned().chain(all).cloned().collect()
    }

    /// Someone wants `Effect::Pressed`.
    pub fn is_watched(&self) -> bool {
        self.watched
    }

    /// A button has to be held back for what it does, and not only so that its presses are told.
    pub fn takes_buttons(&self) -> bool {
        self.listens || self.reassigned().next().is_some()
    }

    fn reassigned(&self) -> impl Iterator<Item = &ButtonId> {
        let p = self.profile();
        let layers = p.buttons.iter().chain(&p.shift_buttons);
        let ours = layers.filter(|(_, action)| **action != Action::Default);
        ours.map(|(id, _)| id)
    }

    /// Something repeats, which a button can stop, so a mouse that went away must be noticed.
    pub fn is_looping(&self) -> bool {
        self.runs.iter().any(|run| run.repeats)
    }

    /// See "Drag to scroll" in the crate docs.
    pub fn holds_movement(&self) -> bool {
        self.pressed.values().any(|h| *h == Held::MoveToScroll)
    }

    pub fn is_locked(&self) -> bool {
        self.locked
    }

    /// What must be in force now. `None` when the lights are the mouse's own: the active profile
    /// sets none, or some that this mouse cannot do.
    pub fn lighting(&self) -> Option<&Lighting> {
        let wanted = self.profile().lighting.as_ref();
        wanted.filter(|wanted| self.mouse.cannot_light(wanted).is_none())
    }

    /// Whether a button for "Precision mode" is held.
    pub fn is_precise(&self) -> bool {
        self.pressed.values().any(|h| *h == Held::DpiShift)
    }

    /// What must be in force now. `None` when the active profile leaves the DPI alone and nobody
    /// knows what the mouse has by itself.
    pub fn dpi(&self) -> Option<u16> {
        let (dpi, stage) = self.stage()?;
        match self.is_precise() {
            true => Some(dpi.shift),
            false => dpi.stages.get(stage).copied(),
        }
    }

    /// The steps of the active profile, and which one is in use.
    fn stage(&self) -> Option<(&DpiSettings, usize)> {
        let (set, own) = (self.profile().dpi.as_ref(), self.own_dpi.as_ref());
        let dpi = set.or(own)?;
        let last = self.steps.get(&self.profile().id);
        let last = last.and_then(|last| last.stage(set, own));
        Some((dpi, last.unwrap_or(dpi.active)))
    }

    /// Held keys are not cut, repeating macros stop, and the active profile stays if it still
    /// exists. For the chosen DPI steps see the crate docs.
    pub fn set_config(&mut self, config: Config, now: Time) -> Result<Vec<Effect>, Problems> {
        config.validate(&self.mouse)?;
        let config = canonical(config, &self.mouse);
        let mut out = self.tick(now);
        if !only_the_lights_differ(&self.config, &config) {
            self.stop_macros(|run| run.repeats, &mut out);
        }
        let same = index(&config, &self.profile().id);
        self.config = config;
        self.active = same
            .or_else(|| index(&self.config, &self.config.default_profile))
            .expect("validated");
        if same.is_none() {
            out.push(self.changed());
        }
        Ok(out)
    }

    pub fn handle(&mut self, event: Event, now: Time) -> Vec<Effect> {
        let mut out = self.tick(now);
        match event {
            Event::Button(b) if b.down => {
                if !self.pressed.contains_key(&b.button) {
                    if self.watched && !self.listens {
                        self.told.insert(b.button.clone());
                        out.push(Effect::Pressed(b.clone()));
                    }
                    self.press(b.button, now, &mut out);
                }
            }
            Event::Button(b) => {
                if self.told.remove(&b.button) {
                    out.push(Effect::Pressed(b.clone()));
                }
                match self.pressed.remove(&b.button) {
                    Some(Held::Heard) => out.push(Effect::Heard(b)),
                    Some(Held::MoveToScroll) if self.drag.scrolls => {}
                    Some(Held::MoveToScroll) => {
                        let held = self.start(self.mouse.stock(&b.button), now, &mut out);
                        self.release(held, &mut out);
                    }
                    Some(held) => self.release(held, &mut out),
                    None => {}
                }
            }
            Event::SelectProfile(id) => {
                self.select(&id, &mut out);
                self.by_button = false;
            }
            Event::ReleaseAll => self.release_all(&mut out),
            Event::StopMacros => self.stop_macros(|_| true, &mut out),
            Event::Listen(on) => {
                self.listens = on;
                for held in self.pressed.values_mut().filter(|h| **h == Held::Heard) {
                    *held = Held::Nothing;
                }
            }
            Event::HoldKey { key, down: true } => drop(self.keys.insert(key, now)),
            Event::HoldKey { key, down: false } => drop(self.keys.remove(&key)),
            Event::Lock(on) => {
                if on && !self.locked {
                    self.release_all(&mut out);
                }
                self.locked = on;
            }
            Event::Watch(on) => {
                self.watched = on;
                if !on {
                    self.told.clear();
                }
            }
            Event::SavedDpi => {
                let active = self.profile().id.clone();
                self.steps.remove(&active);
            }
            Event::ForgetSteps(profiles) => {
                self.steps.retain(|id, _| !profiles.contains(id));
            }
            Event::Moved { x, y } if self.holds_movement() => out.extend(self.scroll(x, y)),
            Event::Moved { .. } => {}
            Event::EndScrolling => {
                let scrolls = |h: &&mut Held| **h == Held::MoveToScroll;
                for held in self.pressed.values_mut().filter(scrolls) {
                    *held = Held::Nothing;
                }
            }
        }
        out
    }

    /// The page goes as with the wheel when it is turned the same way: down when the mouse moves
    /// towards the hand, and right when it moves right.
    fn scroll(&mut self, x: i32, y: i32) -> Option<Effect> {
        // More than any mouse can say at once, and far from where the sums would overflow.
        let [x, y] = [x, y].map(|n| n.clamp(-0x7fff, 0x7fff));
        let still = STILL.max(self.dpi().unwrap_or(0) as i32 / 100);
        let drag = &mut self.drag;
        if !drag.scrolls {
            // Ends at the latest when one of them is `still`, so they stay small.
            (drag.x, drag.y) = (drag.x + x, drag.y + y);
            drag.scrolls = drag.x.abs().max(drag.y.abs()) >= still;
        }
        if !drag.scrolls || (x, y) == (0, 0) {
            return None;
        }
        let (x, y) = (x * PER_COUNT, -y * PER_COUNT);
        let whole = |rest: &mut i32, part: i32| {
            let sum = *rest + part;
            *rest = sum % 120;
            sum / 120
        };
        Some(Effect::FineScroll {
            x,
            y,
            steps_x: whole(&mut drag.rest_x, x),
            steps_y: whole(&mut drag.rest_y, y),
        })
    }

    fn release_all(&mut self, out: &mut Vec<Effect>) {
        self.pressed.clear();
        self.keys.clear();
        self.told.clear();
        self.runs.clear();
        for (code, _) in std::mem::take(&mut self.outputs).into_iter().rev() {
            out.push(Effect::Key { code, down: false });
        }
    }

    /// When `tick` has work to do.
    pub fn next_deadline(&self) -> Option<Time> {
        let runs = self.runs.iter().map(|r| r.due);
        let scrolls = self.pressed.values().filter_map(|h| match h {
            Held::Scroll { next, .. } => Some(*next),
            _ => None,
        });
        runs.chain(scrolls).min()
    }

    /// Everything that is due by `now`.
    pub fn tick(&mut self, now: Time) -> Vec<Effect> {
        let mut out = vec![];
        // Ends because everything done here is next due after `now`.
        while let Some(due) = self.next_deadline().filter(|due| *due <= now) {
            if let Some(i) = self.runs.iter().position(|r| r.due == due) {
                match self.runs[i].advance(now) {
                    Some(Step::Key { code, down }) => self.key(code, down, &mut out),
                    Some(Step::Scroll { x, y }) => out.push(Effect::Scroll { x, y }),
                    None => drop(self.runs.remove(i)),
                }
                continue;
            }
            for held in self.pressed.values_mut() {
                if let Held::Scroll { x, y, next } = held
                    && *next == due
                {
                    out.push(Effect::Scroll { x: *x, y: *y });
                    *next += SCROLL_EVERY;
                    if *next <= now {
                        *next = now + SCROLL_EVERY;
                    }
                }
            }
        }
        out
    }

    /// The shift layer falls through to the first where it says nothing.
    fn action(&mut self, button: &ButtonId, now: Time) -> Action {
        let p = &self.config.profiles[self.active];
        let last = p.hold_key.and_then(|key| self.keys.get_mut(&key));
        let last = last.filter(|last| now.saturating_sub(**last) < HELD_AT_MOST);
        let shifted = last.is_some() || self.pressed.values().any(|h| *h == Held::GShift);
        let second = p.shift_buttons.get(button).filter(|_| shifted);
        if let (Some(last), Some(_)) = (last, second) {
            *last = now;
        }
        let action = second.or_else(|| p.buttons.get(button));
        match action {
            None | Some(Action::Default) => self.mouse.stock(button),
            Some(action) => action.clone(),
        }
    }

    fn press(&mut self, button: ButtonId, now: Time, out: &mut Vec<Effect>) {
        if self.listens {
            let event = ButtonEvent {
                button: button.clone(),
                down: true,
            };
            out.push(Effect::Heard(event));
            self.pressed.insert(button, Held::Heard);
            return;
        }
        let action = self.action(&button, now);
        let held = self.start(action, now, out);
        self.pressed.insert(button, held);
    }

    fn start(&mut self, action: Action, now: Time, out: &mut Vec<Effect>) -> Held {
        let mut held = Held::Nothing;
        let before = self.active;
        match action {
            action if self.locked && reaches_the_password_field(&action) => {}
            Action::Default | Action::Disabled => {}
            Action::MoveToScroll => {
                if !self.holds_movement() {
                    self.drag = Drag::default();
                }
                held = Held::MoveToScroll;
            }
            Action::Mouse { button } => {
                if let Some((x, y)) = wheel(button) {
                    out.push(Effect::Scroll { x, y });
                    let next = now + SCROLL_DELAY;
                    held = Held::Scroll { x, y, next };
                } else {
                    held = self.press_keys(button.code().into_iter().collect(), out);
                }
            }
            Action::Key { key, modifiers } => {
                let mut codes = modifiers;
                codes.push(key);
                held = self.press_keys(codes, out);
            }
            Action::Macro { id } => held = self.press_macro(id, now, out),
            Action::GShift => held = Held::GShift,
            Action::DpiShift => held = Held::DpiShift,
            Action::DpiUp => self.change_stage(|i, n| (i + 1).min(n - 1)),
            Action::DpiDown => self.change_stage(|i, _| i.saturating_sub(1)),
            Action::DpiCycle => self.change_stage(|i, n| (i + 1) % n),
            Action::NextProfile => {
                self.switch((self.active + 1) % self.config.profiles.len(), out);
            }
            Action::SelectProfile { id } => self.select(&id, out),
            Action::Launch { program, args } => out.push(Effect::Launch { program, args }),
        }
        self.by_button |= self.active != before;
        held
    }

    fn release(&mut self, held: Held, out: &mut Vec<Effect>) {
        match &held {
            Held::Keys(codes) => {
                for code in codes.iter().rev() {
                    self.key(*code, false, out);
                }
            }
            // Another button may be holding the same macro.
            Held::Macro(id) if !self.pressed.values().any(|h| *h == held) => {
                self.cancel(|run| run.id == *id, out);
            }
            _ => {}
        }
    }

    fn press_keys(&mut self, codes: Vec<u16>, out: &mut Vec<Effect>) -> Held {
        for code in &codes {
            self.key(*code, true, out);
        }
        Held::Keys(codes)
    }

    fn press_macro(&mut self, id: String, now: Time, out: &mut Vec<Effect>) -> Held {
        let running = self.runs.iter().any(|r| r.id == id);
        let m = self.config.macros.iter().find(|m| m.id == id);
        let m = m.expect("validated");
        let mode = m.mode;
        if running {
            if matches!(mode, MacroMode::Toggle | MacroMode::Times(_)) {
                self.cancel(|run| run.id == id, out);
            }
        } else {
            self.runs.extend(Run::new(m, now));
            out.extend(self.tick(now));
        }
        match mode {
            MacroMode::WhileHeld => Held::Macro(id),
            _ => Held::Nothing,
        }
    }

    fn cancel(&mut self, which: impl Fn(&Run) -> bool, out: &mut Vec<Effect>) {
        while let Some(i) = self.runs.iter().position(&which) {
            for code in self.runs.remove(i).held.into_iter().rev() {
                self.key(code, false, out);
            }
        }
    }

    fn stop_macros(&mut self, which: impl Fn(&Run) -> bool, out: &mut Vec<Effect>) {
        self.cancel(which, out);
        // The buttons that held them have no more say: the same macro may start again from
        // another button before they are released.
        for held in self.pressed.values_mut() {
            if matches!(held, Held::Macro(_)) {
                *held = Held::Nothing;
            }
        }
    }

    /// Down on the first press of a code, up on the last release.
    fn key(&mut self, code: u16, down: bool, out: &mut Vec<Effect>) {
        let at = self.outputs.iter().position(|(c, _)| *c == code);
        match (at, down) {
            (Some(i), true) => self.outputs[i].1 += 1,
            (None, true) => {
                self.outputs.push((code, 1));
                out.push(Effect::Key { code, down });
            }
            (Some(i), false) => {
                self.outputs[i].1 -= 1;
                if self.outputs[i].1 == 0 {
                    self.outputs.remove(i);
                    out.push(Effect::Key { code, down });
                }
            }
            (None, false) => {}
        }
    }

    /// `choose` gets the current stage and how many there are.
    fn change_stage(&mut self, choose: impl Fn(usize, usize) -> usize) {
        let Some((dpi, now)) = self.stage() else {
            return;
        };
        let stage = choose(now, dpi.stages.len());
        if stage == now {
            return;
        }
        let p = self.profile();
        let last = LastStep {
            stage,
            dpi: dpi.stages[stage],
            instead_of: p.dpi.as_ref().map(|set| set.stages[set.active]),
        };
        self.steps.insert(p.id.clone(), last);
    }

    fn select(&mut self, id: &ProfileId, out: &mut Vec<Effect>) {
        if let Some(i) = index(&self.config, id) {
            self.switch(i, out);
        }
    }

    fn switch(&mut self, to: usize, out: &mut Vec<Effect>) {
        if to == self.active {
            return;
        }
        self.stop_macros(|run| run.repeats, out);
        self.active = to;
        out.push(self.changed());
    }

    fn changed(&self) -> Effect {
        Effect::ProfileChanged(self.profile().id.clone())
    }
}

fn reaches_the_password_field(action: &Action) -> bool {
    match action {
        Action::Key { key, modifiers } => modifiers.iter().chain([key]).any(|k| is_on_keyboard(*k)),
        Action::Macro { .. } | Action::Launch { .. } => true,
        // None left out with `_`: a new one has to be decided here.
        Action::Default
        | Action::Disabled
        | Action::Mouse { .. }
        | Action::GShift
        | Action::DpiUp
        | Action::DpiDown
        | Action::DpiCycle
        | Action::DpiShift
        | Action::NextProfile
        | Action::SelectProfile { .. }
        | Action::MoveToScroll => false,
    }
}

/// False for the same settings again, which begin anew.
fn only_the_lights_differ(one: &Config, other: &Config) -> bool {
    let without = |config: &Config| {
        let mut config = config.clone();
        config.profiles.iter_mut().for_each(|p| p.lighting = None);
        config
    };
    one != other && without(one) == without(other)
}

fn index(config: &Config, id: &ProfileId) -> Option<usize> {
    config.profiles.iter().position(|p| p.id == *id)
}

fn canonical(mut config: Config, mouse: &Mouse) -> Config {
    for p in &mut config.profiles {
        for layer in [&mut p.buttons, &mut p.shift_buttons] {
            *layer = std::mem::take(layer)
                .into_iter()
                .map(|(id, action)| (mouse.canonical(&id), action))
                .collect();
        }
    }
    config
}
