//! The page "Macros": those there are, which buttons play them, and one of them to change.
use super::buttons::plain_name;
use super::news::{Request, Service};
use super::sets::Placing;
use super::timeline::{Press, Timeline};
use super::{Keys, Line, Mode, Number, Panel, Slide, Tab, View, actions, keys, own_name, short};
use ratonera_model::{Action, DESKTOP, Macro, MacroMode, MacroStep, Settings};

/// Keys that a desktop may keep for itself, or that are hard to press here, first. The search finds
/// all the others.
const LIKELY: [u16; 8] = [28, 57, 15, keys::ESC, 125, 0x110, 0x111, 42];

/// One key of the macro on the page.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub name: String,
    /// When and how long, for a screen reader.
    pub hint: String,
    /// What comes before it: a time, or that the one before is still held.
    pub wait: String,
    pub is_now: bool,
}

/// What the page has that is in no setting.
#[derive(Default)]
pub(super) struct MacrosPage {
    /// By its id. `None`: the first one.
    shown: Option<String>,
    /// The chosen key of it.
    step: Option<usize>,
}

impl MacrosPage {
    fn show(&mut self, id: String) {
        (self.shown, self.step) = (Some(id), None);
    }

    pub(super) fn step(&self) -> Option<usize> {
        self.step
    }

    pub(super) fn leave_step(&mut self) {
        self.step = None;
    }
}

/// A button that plays a macro.
struct Player {
    name: String,
    /// `None`: it is on the page.
    elsewhere: Option<Elsewhere>,
}

/// With its name.
#[derive(Debug, Clone, PartialEq)]
enum Elsewhere {
    Profile(String),
    Mouse(String),
}

impl Player {
    fn is_here(&self) -> bool {
        self.elsewhere.is_none()
    }

    fn whole_name(&self) -> String {
        match &self.elsewhere {
            Some(Elsewhere::Profile(profile)) => format!("{} in {profile}", self.name),
            Some(Elsewhere::Mouse(mouse)) => format!("{} of {mouse}", self.name),
            None => self.name.clone(),
        }
    }
}

fn names<'a>(players: impl Iterator<Item = &'a Player>) -> String {
    let names: Vec<String> = players.map(Player::whole_name).collect();
    names.join(", ")
}

/// The name of what is pressed.
fn key_name(step: &MacroStep) -> String {
    match step {
        MacroStep::KeyDown { key } => keys::name(*key),
        MacroStep::MouseDown { button } => {
            let action = Action::Mouse { button: *button };
            actions::describe(&action, &Settings::default())
        }
        _ => String::new(),
    }
}

fn seconds(ms: u32) -> String {
    match ms {
        0..1000 => format!("{ms} ms"),
        _ => format!("{:.1} s", f64::from(ms) / 1000.),
    }
}

/// What the slider goes through, in milliseconds. A longer one has its handle at the end.
const DURATIONS: std::ops::RangeInclusive<u32> = 50..=30_000;

fn whole_range() -> f64 {
    (f64::from(*DURATIONS.end()) / f64::from(*DURATIONS.start())).ln()
}

/// Round enough for a hand.
fn duration_at(place: f32) -> u32 {
    let place = f64::from(place.clamp(0., 1.));
    let ms = f64::from(*DURATIONS.start()) * (place * whole_range()).exp();
    let round = if ms < 1000. { 10. } else { 100. };
    ((ms / round).round() * round) as u32
}

/// One more or one less, in steps that suit the size.
fn step_of(n: u32, more: bool) -> u32 {
    let below = if more { n } else { n.saturating_sub(1) };
    match below {
        0..10 => 1,
        10..50 => 5,
        50..200 => 10,
        _ => 100,
    }
}

impl View {
    fn all_macros(&self) -> &[Macro] {
        &self.settings().macros
    }

    /// The one on the page: the chosen one, or else the first.
    pub fn shown_macro(&self) -> Option<&Macro> {
        let all = self.all_macros();
        let chosen = all
            .iter()
            .find(|m| Some(&m.id) == self.macros_page.shown.as_ref());
        chosen.or(all.first())
    }

    pub fn macros(&self) -> Vec<Line> {
        let now = self.shown_macro().map(|m| &m.id);
        let line = |m: &Macro| Line {
            name: m.name.clone(),
            hint: match &self.used_by(&m.id)[..] {
                [] => "No button yet".into(),
                [one] => one.whole_name(),
                [first, others @ ..] => {
                    format!("{} and {} more", first.whole_name(), others.len())
                }
            },
            is_now: Some(&m.id) == now,
            is_removable: false,
        };
        self.all_macros().iter().map(line).collect()
    }

    /// The buttons that play it, on any mouse, in any profile, and as a second action too: first those
    /// of the page. The list of macros is the same for all of them.
    fn used_by(&self, id: &str) -> Vec<Player> {
        let settings = self.settings();
        let here = (self.model(), self.profile_id());
        let mut buttons = vec![];
        for (model, part) in &settings.mice {
            let state = self.state.mice.iter().find(|m| m.mouse.model() == *model);
            let mouse = state.map(|m| &m.mouse);
            for (profile, own) in part {
                let is_followed = *profile == DESKTOP && settings.follows(model, &here.1);
                for (layer, set) in [(&own.buttons, ""), (&own.shift_buttons, " (second action)")] {
                    let plays = |a: &Action| matches!(a, Action::Macro { id: m } if m == id);
                    for (button, _) in layer.iter().filter(|(_, a)| plays(a)) {
                        let button = mouse.map_or(button.clone(), |m| m.canonical(button));
                        let known = mouse.and_then(|m| m.spec.as_ref()?.button(&button));
                        let name = known.map_or_else(|| plain_name(&button), |b| b.label.clone());
                        let elsewhere = match mouse {
                            _ if *model != here.0 => {
                                let name = mouse.map_or("another mouse", |m| &m.name);
                                Some(Elsewhere::Mouse(short(name)))
                            }
                            _ if *profile == here.1 || is_followed => None,
                            _ => {
                                let name = super::profile_name(settings, profile);
                                Some(Elsewhere::Profile(short(name)))
                            }
                        };
                        buttons.push(Player {
                            name: format!("{name}{set}"),
                            elsewhere,
                        });
                    }
                }
            }
        }
        buttons.sort_by_key(|b| !b.is_here());
        buttons
    }

    fn players(&self) -> Vec<Player> {
        let shown = self.shown_macro().map(|m| self.used_by(&m.id));
        shown.unwrap_or_default()
    }

    /// In a sentence, for the macro on the page.
    pub fn plays_it(&self) -> String {
        match &self.players()[..] {
            [] => "Not assigned to a button".into(),
            all => format!("Assigned to {}", names(all.iter())),
        }
    }

    /// Before `played_by`: a button belongs to a profile, and the macro to none.
    pub fn button_title(&self) -> String {
        match self.settings().profiles.len() {
            0 | 1 => "Button".into(),
            _ => format!("Button in {}", short(self.profile_name())),
        }
    }

    /// The buttons of the profile in use, or where there is one if not here.
    pub fn played_by(&self) -> String {
        let players = self.players();
        let here = names(players.iter().filter(|p| p.is_here()));
        if !here.is_empty() {
            return here;
        }
        let mut places: Vec<(&Elsewhere, Vec<&str>)> = vec![];
        for player in &players {
            let Some(place) = &player.elsewhere else {
                continue;
            };
            match places.iter_mut().find(|(other, _)| other == &place) {
                Some((_, names)) => names.push(&player.name),
                None => places.push((place, vec![&player.name])),
            }
        }
        if places.is_empty() {
            return "None".into();
        }
        let places = places.into_iter().map(|(place, names)| match place {
            Elsewhere::Profile(profile) => format!("In {profile}: {}", names.join(", ")),
            Elsewhere::Mouse(mouse) => format!("On {mouse}: {}", names.join(", ")),
        });
        let places: Vec<String> = places.collect();
        format!("None here. {}", places.join(". "))
    }

    /// For whoever deletes it: the buttons that are not on the page and would lose it too.
    pub fn also_played_by(&self) -> String {
        let players = self.players();
        let others = names(players.iter().filter(|p| !p.is_here()));
        match (others.is_empty(), players.iter().any(Player::is_here)) {
            (true, _) => String::new(),
            (false, true) => format!("Also used by {others}"),
            (false, false) => format!("Used by {others}"),
        }
    }

    /// One that has no name yet: nothing on its page is about another one.
    pub fn records_new_macro(&self) -> bool {
        matches!(self.panel, Panel::Macro(Keys::New, _))
    }

    pub fn open_macro(&mut self, i: usize) {
        if let Some(id) = self.all_macros().get(i).map(|m| m.id.clone()) {
            self.show_macro(id);
        }
    }

    fn show_macro(&mut self, id: String) {
        self.macros_page.show(id);
        if let Panel::Macro(..) = self.panel {
            self.close_panel();
        }
    }

    /// From the panel of a button: change the macro that it plays.
    pub(super) fn go_to_macro(&mut self) {
        if let Some(Action::Macro { id }) = self.does() {
            self.turn_to(Tab::Macros);
            self.show_macro(id);
        }
    }

    /// The next button that is clicked plays it.
    pub fn put_on_button(&mut self) {
        if let Some(id) = self.shown_macro().map(|m| m.id.clone()) {
            self.turn_to(Tab::Buttons);
            self.placing = Placing::Macro(id);
            self.hide_toast();
        }
    }

    // One macro

    fn timeline(&self) -> Option<Timeline> {
        Some(Timeline::of(&self.shown_macro()?.steps))
    }

    pub fn steps(&self) -> Vec<Step> {
        let presses = self.timeline().map_or(vec![], |t| t.presses());
        // Up to when any of those before is held.
        let mut held_until = 0;
        let step = |(i, p): (usize, Press)| {
            let is_held = p.start < held_until;
            held_until = held_until.max(p.start + p.held.unwrap_or(0));
            Step {
                name: key_name(&p.step),
                hint: match p.held {
                    Some(held) => format!("after {}, held {}", seconds(p.start), seconds(held)),
                    None => format!("after {}", seconds(p.start)),
                },
                wait: match p.wait {
                    _ if is_held => "+".into(),
                    0 => String::new(),
                    wait => seconds(wait),
                },
                is_now: self.macros_page.step == Some(i),
            }
        };
        presses.into_iter().enumerate().map(step).collect()
    }

    /// Whether its panel has something that is not on the page.
    pub fn has_timing(&self) -> bool {
        let is_here = self.place == super::Place::Mouse && self.tab == Tab::Macros;
        is_here && (self.steps().len() > 1 || self.macro_number(Number::Pause).is_some())
    }

    pub fn show_timing(&mut self) {
        if self.has_timing() {
            self.open_panel(Panel::Timing);
        }
    }

    /// How long it takes. Every doubling has the same length on the slider.
    pub(super) fn duration_slider(&self) -> Option<(f32, String)> {
        let now = self.timeline()?.length();
        // Nothing to stretch.
        if now == 0 {
            return None;
        }
        let place = self.is_in_hand(Slide::Duration);
        let shown = place.map_or(now, duration_at);
        let place = place.unwrap_or_else(|| {
            let part = (f64::from(now) / f64::from(*DURATIONS.start())).ln() / whole_range();
            part.clamp(0., 1.) as f32
        });
        Some((place, seconds(shown)))
    }

    pub(super) fn set_duration_place(&mut self, place: f32) {
        let Some(now) = self.timeline().map(|t| t.length()).filter(|now| *now > 0) else {
            return;
        };
        let next = duration_at(place);
        let what = format!("duration set to {}", seconds(next));
        self.edit_macro(&what, |m| {
            let mut timeline = Timeline::of(&m.steps);
            timeline.scale(f64::from(next) / f64::from(now));
            m.steps = timeline.steps();
        });
    }

    /// The same one again: none.
    pub fn choose_step(&mut self, i: usize) {
        self.macros_page.step = (self.macros_page.step != Some(i)).then_some(i);
    }

    fn chosen_press(&self) -> Option<Press> {
        self.timeline()?
            .presses()
            .into_iter()
            .nth(self.macros_page.step?)
    }

    /// The name of the chosen key.
    pub fn chosen_step(&self) -> Option<String> {
        self.chosen_press().map(|p| key_name(&p.step))
    }

    pub(super) fn macro_number(&self, which: Number) -> Option<u32> {
        match which {
            Number::Times => match self.shown_macro()?.mode {
                MacroMode::Times(n) => Some(n.into()),
                _ => None,
            },
            // The first one has nothing to wait for.
            Number::Wait => self
                .chosen_press()
                .filter(|p| p.start > 0 || p.wait > 0)
                .map(|p| p.wait),
            Number::Held => self.chosen_press()?.held,
            Number::Pause => {
                let repeats = self.shown_macro()?.mode != MacroMode::Once;
                self.timeline().filter(|_| repeats).map(|t| t.pause)
            }
            Number::Precision => None,
        }
    }

    pub(super) fn set_macro_number(&mut self, which: Number, n: u32) {
        let step = self.macros_page.step.unwrap_or(usize::MAX);
        match which {
            Number::Times => {
                let n = u16::try_from(n).unwrap_or(u16::MAX);
                let n = n.clamp(1, ratonera_model::MAX_MACRO_TIMES);
                self.edit_macro(&format!("repeats {n} times"), |m| {
                    m.mode = MacroMode::Times(n)
                });
            }
            Number::Wait => self.edit_time(|t| t.set_wait(step, n)),
            Number::Held => self.edit_time(|t| t.set_held(step, n)),
            Number::Pause => self.edit_time(|t| t.pause = n),
            Number::Precision => {}
        }
    }

    pub(super) fn nudge_macro_number(&mut self, which: Number, more: bool) {
        if let Some(n) = self.macro_number(which) {
            let by = match which {
                Number::Times => step_of(n, more),
                _ => 10,
            };
            let next = match more {
                true => n.saturating_add(by),
                false => n.saturating_sub(by),
            };
            self.set_macro_number(which, next);
        }
    }

    /// One plays that does not end by itself soon.
    pub fn plays_macro(&self) -> bool {
        self.service == Service::Running && self.state.plays_macro
    }

    pub fn stop_macros(&mut self) {
        self.requests.push(Request::StopMacros);
    }

    /// Every change of the macro on the page.
    fn edit_macro(&mut self, what: &str, edit: impl FnOnce(&mut Macro)) {
        let Some(old) = self.shown_macro().cloned() else {
            return;
        };
        let mut new = old.clone();
        edit(&mut new);
        let name = short(&new.name);
        self.change_settings(format!("{name}: {what}"), |s| {
            if let Some(m) = s.macros.iter_mut().find(|m| m.id == old.id) {
                *m = new;
            }
        });
    }

    fn edit_time(&mut self, edit: impl FnOnce(&mut Timeline)) {
        self.edit_macro("timing changed", |m| {
            let mut timeline = Timeline::of(&m.steps);
            edit(&mut timeline);
            m.steps = timeline.steps();
        });
    }

    pub fn even_out_macro(&mut self) {
        let mut timeline = self.timeline();
        if let Some(timeline) = &mut timeline
            && let Some(wait) = timeline.even_out()
        {
            let what = format!("{wait} ms before each key");
            self.edit_macro(&what, |m| m.steps = timeline.steps());
        }
    }

    pub fn remove_step(&mut self) {
        let Some(step) = self.macros_page.step else {
            return;
        };
        let steps = self.steps().len();
        if steps < 2 {
            self.tell("A macro needs at least one key");
            return;
        }
        self.edit_macro("key removed", |m| {
            let mut timeline = Timeline::of(&m.steps);
            timeline.remove(step);
            m.steps = timeline.steps();
        });
        self.macros_page.step = Some(step.min(steps - 2));
    }

    pub fn rename_macro(&mut self, name: &str) {
        self.words.stop_explaining();
        let name = own_name(name);
        let is_new = self.shown_macro().is_some_and(|m| m.name != name);
        if !name.is_empty() && is_new {
            self.edit_macro("renamed", |m| m.name = name);
        }
    }

    /// In the order of the page.
    pub fn modes(&self) -> Vec<Line> {
        let Some(shown) = self.shown_macro() else {
            return vec![];
        };
        let line = |name: &str, is_now| Line {
            name: name.into(),
            is_now,
            ..Line::default()
        };
        vec![
            line("Once", shown.mode == MacroMode::Once),
            line("While held", shown.mode == MacroMode::WhileHeld),
            line("Toggle", shown.mode == MacroMode::Toggle),
            line("Repeat", matches!(shown.mode, MacroMode::Times(_))),
        ]
    }

    /// What the chosen one does, where the name does not say all of it.
    pub fn about_mode(&self) -> &'static str {
        match self.shown_macro().map(|m| m.mode) {
            None => "",
            Some(MacroMode::Once) => "Plays once each time you press the button",
            Some(MacroMode::WhileHeld) => "Repeats until you let go",
            Some(MacroMode::Toggle) => "Repeats until you press again",
            Some(MacroMode::Times(_)) => "Press again to stop early",
        }
    }

    pub fn choose_mode(&mut self, i: usize) {
        let (mode, what) = match i {
            0 => (MacroMode::Once, "plays once"),
            1 => (MacroMode::WhileHeld, "plays while held"),
            2 => (MacroMode::Toggle, "plays until pressed again"),
            _ => (MacroMode::Times(3), "repeats 3 times"),
        };
        if self.modes().get(i).is_some_and(|line| !line.is_now) {
            self.edit_macro(what, |m| m.mode = mode);
        }
    }

    /// Its buttons go back to their defaults.
    pub fn delete_macro(&mut self) {
        let Some(gone) = self.shown_macro() else {
            return;
        };
        let (id, name) = (gone.id.clone(), short(&gone.name));
        let said = match names(self.used_by(&id).iter()) {
            all if all.is_empty() => format!("{name} deleted"),
            all => format!("{name} deleted. {all} reset to default."),
        };
        self.close_panel();
        self.macros_page = MacrosPage::default();
        self.change_settings(said, |s| s.remove_macro(&id));
    }

    // Its keys

    pub fn record_macro(&mut self, again: bool) {
        let keys = if again { Keys::Again } else { Keys::New };
        self.open_panel(Panel::Macro(keys, Mode::Choose));
        self.record();
    }

    pub fn add_step(&mut self) {
        self.open_panel(Panel::Macro(Keys::Add, Mode::Choose));
    }

    /// Keys for the macro by their name, for those that do not arrive when they are pressed.
    pub fn keys_to_add(&self) -> Vec<(String, u16)> {
        let Some(state) = self.mouse() else {
            return vec![];
        };
        let text = self.find.trim().to_lowercase();
        let named = |code: u16| (keys::name(code), code);
        if text.is_empty() {
            return LIKELY.into_iter().map(named).collect();
        }
        let codes = (1..=248).chain(0x110..=0x114);
        let codes = codes.filter(|code| state.mouse.can_send(*code));
        let has_name = |(name, code): &(String, u16)| *name != format!("Key {code}");
        let mut found: Vec<_> = codes.map(named).filter(has_name).collect();
        found.retain(|(name, _)| name.to_lowercase().contains(&text));
        found.sort_by_key(|(name, _)| !name.to_lowercase().starts_with(&text));
        found
    }

    pub(super) fn add_key(&mut self, key: u16, modifiers: &[u16]) {
        let (name, after) = (keys::combination(modifiers, key), self.macros_page.step);
        let mut added = None;
        self.edit_macro(&format!("{name} added"), |m| {
            let mut timeline = Timeline::of(&m.steps);
            added = Some(timeline.add(after, modifiers, MacroStep::KeyDown { key }));
            m.steps = timeline.steps();
        });
        // The next one comes after it.
        self.macros_page.step = added;
        self.find.clear();
    }

    pub(super) fn recorded(&mut self, keys: Keys, steps: Vec<MacroStep>) {
        self.close_panel();
        self.macros_page.leave_step();
        if keys == Keys::Again {
            return self.edit_macro("new keys recorded", |m| m.steps = steps);
        }
        let new = self.new_macro(steps);
        self.macros_page.show(new.id.clone());
        let said = format!("{} saved", new.name);
        self.change_settings(said, |s| s.macros.push(new));
    }

    /// With the next free name.
    pub(super) fn new_macro(&self, steps: Vec<MacroStep>) -> Macro {
        let all = self.all_macros();
        let is_free = |n: &usize| {
            let (id, name) = (format!("recording-{n}"), format!("Recording {n}"));
            all.iter().all(|m| m.id != id && m.name != name)
        };
        let n = (1..)
            .find(is_free)
            .expect("there are more numbers than macros");
        Macro {
            id: format!("recording-{n}"),
            name: format!("Recording {n}"),
            mode: MacroMode::Once,
            steps,
        }
    }
}
