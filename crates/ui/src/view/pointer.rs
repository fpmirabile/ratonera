//! How fast the pointer is, the steps that the buttons of the mouse go through, "Precision mode",
//! and how often the mouse tells where it is.
use super::memory::Thing;
use super::news::Request;
use super::typing::Owner;
use super::{Field, Line, Panel, Place, Speed, View, actions, speed};
use ratonera_ipc::{DESKTOP_SPEED, Link, MouseState};
use ratonera_model::{Action, DpiSettings, Lifetime, MAX_DPI_STAGES, device::DpiRange};

/// What a hand can take on the ruler.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grip {
    Handle,
    Step(usize),
}

/// How near the pointer has to be.
const TO_HANDLE: f32 = 14.;
const TO_STEP: f32 = 12.;

/// What the hand has taken. The mouse, the profile and the steps may change until it lets go.
pub(super) struct Held {
    of: Owner,
    is_step: bool,
    /// Of the step, or of the one in use when it is the handle. `None` where there are no steps.
    dpi: Option<u16>,
    /// Where the hand is, once it has moved.
    pub(super) place: Option<f32>,
}

/// The arrow keys take one step along and pass the others, however many presses that are.
pub(super) struct Walk {
    of: Owner,
    /// As it was before the first press.
    from: DpiSettings,
    stages: Vec<u16>,
    /// The mouse tells its speed a moment later, so any of these can be the one of now.
    seen: Vec<u16>,
}

impl View {
    /// The steps in use, if the DPI of this mouse can be read and changed.
    pub fn dpi(&self) -> Option<DpiSettings> {
        let state = self.mouse()?;
        if !actions::has_dpi(&state.mouse) {
            return None;
        }
        let mut steps = self.own().dpi.or_else(|| state.own_dpi.clone())?;
        // A button of the mouse may have chosen another step.
        let now = self.dpi_now();
        if let Some(i) = steps.stages.iter().position(|dpi| Some(*dpi) == now) {
            steps.active = i;
        }
        Some(steps)
    }

    /// As the mouse has it; not known while a change is on its way. While it sleeps, or is handed
    /// back although something is set for it, the service only knows what it has without us.
    fn dpi_now(&self) -> Option<u16> {
        let mouse = self.mouse()?;
        let is_told = mouse.in_use.is_some() || !mouse.configured;
        let is_true = is_told && mouse.link == Link::Connected && !self.is_unsettled();
        mouse.speed.dpi.filter(|_| is_true)
    }

    /// The last word of the service is from before a change.
    fn is_unsettled(&self) -> bool {
        self.document.sent.is_some() || self.document.is_unsaved() || self.goes_back.is_some()
    }

    fn dpi_ranges(&self) -> Option<&[DpiRange]> {
        let dpi = self.mouse()?.mouse.capabilities.dpi.as_ref()?;
        Some(&dpi.values)
    }

    /// For a mouse that has no DPI to change. One that has not said yet whether it has is not
    /// taken for such a mouse.
    fn desktop_speed(&self) -> Option<i8> {
        let state = self.mouse()?;
        let mouse = &state.mouse;
        if mouse.capabilities.buttons.is_none() || actions::has_dpi(mouse) {
            return None;
        }
        let wanted = self.wanted.iter().find_map(|w| match w.thing {
            Thing::Speed(key, speed) if key == state.key => Some(speed),
            _ => None,
        });
        state.speed.desktop.map(|now| wanted.unwrap_or(now))
    }

    /// Of the mouse or the touchpad on the page. `None` when neither it nor the desktop lets us
    /// change it.
    pub fn speed(&self) -> Option<Speed> {
        if self.place == Place::Touchpad {
            return self.touchpad_settings().speed.map(speed::of_desktop);
        }
        if let Some(dpi) = self.dpi() {
            let chosen = *dpi.stages.get(dpi.active)?;
            // Another one while the button for "Precision" is held.
            let now = self.dpi_now().unwrap_or(chosen);
            return speed::of_mouse(self.dpi_ranges()?, &dpi, now);
        }
        self.desktop_speed().map(speed::of_desktop)
    }

    /// The desktop has only one for all mice, and that is what the page shows.
    pub fn is_speed_for_all(&self) -> bool {
        let is_so = |m: &MouseState| m.speed.is_for_all;
        self.place == Place::Mouse && self.dpi().is_none() && self.mouse().is_some_and(is_so)
    }

    /// What a hand at this place would choose.
    pub fn speed_at(&self, place: f32) -> String {
        match self.dpi_ranges().filter(|_| self.has_dpi_ruler()) {
            Some(ranges) => speed::at(ranges, place).map_or(String::new(), |dpi| dpi.to_string()),
            None => speed::name(speed::of_place(place)),
        }
    }

    pub fn has_dpi_ruler(&self) -> bool {
        self.place == Place::Mouse && self.dpi().is_some()
    }

    /// The handle goes to this place on the ruler.
    pub fn set_speed(&mut self, place: f32) {
        match self.dpi().filter(|_| self.has_dpi_ruler()) {
            Some(dpi) => self.move_handle(dpi.active, place),
            None => self.set_other_speed(speed::of_place(place)),
        }
    }

    /// With this step.
    fn move_handle(&mut self, i: usize, place: f32) {
        if let Some(dpi) = self.dpi_ranges().and_then(|r| speed::at(r, place)) {
            self.use_dpi(i, dpi);
        }
    }

    /// What a hand takes `x` pixels from the beginning of a ruler of this width: on its line, or
    /// `below` it, where the numbers are.
    pub fn under_hand(&self, x: f32, below: bool, width: f32) -> Option<Grip> {
        let speed = self.speed()?;
        if below && let Some(i) = speed.label_at(x, width) {
            return Some(Grip::Step(i));
        }
        let far = |place: f32| (place * width - x).abs();
        let to_handle = far(speed.place);
        let step = self.step_at(x / width, TO_STEP / width);
        match step.filter(|i| to_handle > TO_HANDLE || far(speed.steps[*i].place) < to_handle) {
            Some(i) => Some(Grip::Step(i)),
            None => (to_handle <= TO_HANDLE).then_some(Grip::Handle),
        }
    }

    pub fn hold(&mut self, what: Grip) {
        self.walk = None;
        let dpi = self.dpi().filter(|_| self.has_dpi_ruler());
        let dpi = dpi.and_then(|d| match what {
            Grip::Handle => d.stages.get(d.active).copied(),
            Grip::Step(i) => d.stages.get(i).copied(),
        });
        self.in_hand = Some(Held {
            of: self.owner(Field::Speed),
            is_step: what != Grip::Handle,
            dpi,
            place: None,
        });
    }

    /// The hand moves.
    pub fn drag(&mut self, place: f32) {
        if let Some(held) = &mut self.in_hand {
            held.place = Some(place);
        }
    }

    /// What the hand has. `None` also when that is gone, or the page is another one by now.
    pub fn held(&self) -> Option<Grip> {
        let held = self.in_hand.as_ref()?;
        if held.of != self.owner(Field::Speed) {
            return None;
        }
        let step = held.dpi.map(|dpi| self.step_of(dpi));
        match step {
            Some(None) => None,
            Some(Some(i)) if held.is_step => Some(Grip::Step(i)),
            _ => Some(Grip::Handle),
        }
    }

    fn step_of(&self, dpi: u16) -> Option<usize> {
        self.dpi()?.stages.iter().position(|step| *step == dpi)
    }

    /// The hand lets go here. If it has not moved, it was a click.
    pub fn let_go(&mut self, place: f32, has_moved: bool) {
        let now = self.held();
        let Some(held) = self.in_hand.take() else {
            return;
        };
        match now {
            Some(Grip::Step(i)) if has_moved => self.move_dpi_step(i, place),
            Some(Grip::Step(i)) => self.use_dpi_step(i),
            _ if !has_moved && !held.is_step => {}
            None => self.explain("Not changed: the page has changed meanwhile.".into()),
            // The mouse may use another step by now.
            Some(Grip::Handle) => match held.dpi.and_then(|dpi| self.step_of(dpi)) {
                Some(i) => self.move_handle(i, place),
                None => self.set_speed(place),
            },
        }
    }

    /// An arrow key.
    pub fn change_speed(&mut self, faster: bool) {
        let end = if faster { "Maximum" } else { "Minimum" };
        let end = format!("{end} reached");
        if self.has_dpi_ruler() {
            if self.walk(faster).is_none() {
                self.tell(end);
            }
        } else if let Some(now) = self.other_speed() {
            let next = if faster { now + 1 } else { now - 1 };
            match DESKTOP_SPEED.contains(&next) {
                true => self.set_other_speed(next),
                false => self.tell(end),
            }
        }
    }

    /// To the next speed that people know. `None` at the end.
    fn walk(&mut self, faster: bool) -> Option<()> {
        let now = self.dpi()?;
        let is_at = *now.stages.get(now.active)?;
        let to = speed::next(self.dpi_ranges()?, is_at, faster)?;
        let of = self.owner(Field::Speed);
        let walk = self.walk.take();
        let walk = walk
            .filter(|w| w.of == of && w.stages == now.stages && w.seen.contains(&is_at))
            .unwrap_or_else(|| Walk {
                of,
                from: now.clone(),
                stages: vec![],
                seen: vec![is_at],
            });
        let from = DpiSettings {
            shift: now.shift,
            ..walk.from
        };
        let next = speed::set(&from, from.active, to)?;
        let mut seen = walk.seen;
        seen.push(to);
        self.walk = Some(Walk {
            from,
            stages: next.stages.clone(),
            seen,
            ..walk
        });
        self.set_dpi(next);
        Some(())
    }

    /// Of a touchpad, or of a mouse whose DPI cannot be changed.
    fn other_speed(&self) -> Option<i8> {
        match self.place {
            Place::Touchpad => self.touchpad_settings().speed,
            _ => self.desktop_speed(),
        }
    }

    fn set_other_speed(&mut self, next: i8) {
        if self.other_speed().is_none() {
            return;
        }
        let said = format!("Pointer speed set to {}", speed::name(next));
        if self.place == Place::Touchpad {
            self.change_touchpad(&said, |s| s.speed = Some(next));
        } else if let Some(key) = self.shown {
            self.change(said, vec![Thing::Speed(key, next)]);
        }
    }

    /// Typed: "1650", "1650 DPI", or "+3" where the speed is that of the desktop.
    pub(super) fn type_speed(&mut self, text: &str) {
        self.words.stop_explaining();
        let shown = self.speed().map(|s| s.text);
        let text = text.trim();
        if text.is_empty() || shown.as_deref() == Some(text) {
            return;
        }
        let number = text.to_lowercase();
        let number = number.trim_end_matches("dpi").trim();
        if !self.has_dpi_ruler() {
            let number = number.trim_start_matches('+').parse::<i8>();
            let number = number.ok().filter(|n| DESKTOP_SPEED.contains(n));
            return match number {
                Some(speed) => self.set_other_speed(speed),
                None => self.do_not_use(text, "Enter a number from -10 to 10."),
            };
        }
        // As many digits as anybody writes.
        let wanted = number.parse::<u32>().ok();
        let wanted = wanted.map(|n| u16::try_from(n).unwrap_or(u16::MAX));
        let near = wanted.and_then(|n| speed::nearest(self.dpi_ranges()?, n));
        let Some(near) = near else {
            return self.do_not_use(text, "Enter a number such as 1600.");
        };
        if let Some(now) = self.dpi() {
            self.use_dpi(now.active, near);
        }
        if wanted != Some(near) {
            let what = super::shorter(number, 14);
            self.tell(format!(
                "{what} DPI is not available. The nearest is {near}."
            ));
        }
    }

    /// The step at `i` gets this value and is the one in use, unless another one has the value.
    fn use_dpi(&mut self, i: usize, dpi: u16) {
        let next = self.dpi().and_then(|mut now| {
            now.active = i;
            speed::set(&now, i, dpi)
        });
        if let Some(next) = next {
            self.set_dpi(next);
        }
    }

    fn set_dpi(&mut self, next: DpiSettings) {
        let said = format!("DPI set to {}", next.stages[next.active]);
        self.change_dpi(next, said);
    }

    fn change_dpi(&mut self, next: DpiSettings, said: String) {
        // A button of the mouse had moved it away from what is saved, and this goes back: nothing
        // to save, but still something to do.
        let now = next.stages.get(next.active).copied();
        let was_moved = self.dpi_now().is_some_and(|dpi| Some(dpi) != now);
        let whole = self.in_profile(said.clone());
        let is_new = self.change_mouse(said, |own| own.dpi = Some(next));
        if !is_new && was_moved && self.mouse().is_some_and(|m| m.configured) {
            self.goes_back = self.shown;
            self.requests.extend(self.shown.map(Request::UseSavedDpi));
            self.hide_toast();
            self.announce_when_saved(whole);
        }
    }

    // The steps

    /// The one at this place on the ruler, or as near as this.
    pub fn step_at(&self, place: f32, reach: f32) -> Option<usize> {
        let speed = self.speed()?;
        let far = |m: &speed::Mark| (m.place - place).abs();
        let steps = speed.steps.iter().enumerate();
        let near = steps.filter(|(_, m)| far(m) <= reach);
        near.min_by(|(_, a), (_, b)| far(a).total_cmp(&far(b)))
            .map(|(i, _)| i)
    }

    pub fn dpi_steps(&self) -> Vec<Line> {
        let Some(dpi) = self.dpi() else {
            return vec![];
        };
        let line = |(i, step): (usize, &u16)| Line {
            is_removable: dpi.stages.len() > 1,
            ..Line::new(&step.to_string(), i == dpi.active)
        };
        dpi.stages.iter().enumerate().map(line).collect()
    }

    pub fn use_dpi_step(&mut self, i: usize) {
        self.walk = None;
        if let Some(mut dpi) = self.dpi().filter(|d| i < d.stages.len()) {
            dpi.active = i;
            self.set_dpi(dpi);
        }
    }

    /// To this place on the ruler.
    pub fn move_dpi_step(&mut self, i: usize, place: f32) {
        let to = self.dpi_ranges().and_then(|r| speed::at(r, place));
        if let Some(to) = to {
            self.set_dpi_step(i, to);
        }
    }

    /// An arrow key on it: to the next speed that is no step, past its neighbours. Returns where
    /// it is in the row then.
    pub fn nudge_dpi_step(&mut self, i: usize, faster: bool) -> usize {
        let step = self.dpi().and_then(|d| d.stages.get(i).copied());
        let Some(step) = step else {
            return i;
        };
        let Some(to) = self.next_free_dpi(step, faster) else {
            self.tell(if faster {
                "Maximum reached"
            } else {
                "Minimum reached"
            });
            return i;
        };
        self.set_dpi_step(i, to);
        self.step_of(to).unwrap_or(i)
    }

    /// Of those that people know, the next one that is no step yet.
    fn next_free_dpi(&self, mut from: u16, faster: bool) -> Option<u16> {
        let (dpi, ranges) = (self.dpi()?, self.dpi_ranges()?);
        loop {
            from = speed::next(ranges, from, faster)?;
            if !dpi.stages.contains(&from) {
                return Some(from);
            }
        }
    }

    fn set_dpi_step(&mut self, i: usize, to: u16) {
        let Some(now) = self.dpi().filter(|d| i < d.stages.len()) else {
            return;
        };
        match speed::set(&now, i, to) {
            // It may only have gone to another one.
            Some(next) if i == now.active => {
                self.set_dpi(next);
            }
            Some(next) => {
                let said = format!("DPI step {} set to {to}", now.stages[i]);
                self.change_dpi(next, said);
            }
            None => self.tell(format!("There is a step at {to} DPI already")),
        }
    }

    pub fn can_add_dpi_step(&self) -> bool {
        self.next_dpi_step().is_some()
    }

    /// The first free place above the fastest one, or else the first below it.
    fn next_dpi_step(&self) -> Option<u16> {
        let dpi = self.dpi().filter(|d| d.stages.len() < MAX_DPI_STAGES)?;
        let fastest = *dpi.stages.iter().max()?;
        let above = self.next_free_dpi(fastest, true);
        above.or_else(|| self.next_free_dpi(fastest, false))
    }

    /// The speed stays: the new one waits for its button, or for a hand that moves it.
    pub fn add_dpi_step(&mut self) {
        let (Some(new), Some(mut dpi)) = (self.next_dpi_step(), self.dpi()) else {
            return;
        };
        let place = { dpi.stages.iter() }.position(|s| *s > new);
        let place = place.unwrap_or(dpi.stages.len());
        dpi.stages.insert(place, new);
        dpi.active += usize::from(dpi.active >= place);
        self.change_dpi(dpi, format!("DPI step {new} added"));
    }

    pub fn remove_dpi_step(&mut self, i: usize) {
        let dpi = self.dpi().filter(|d| d.stages.len() > 1);
        let Some(mut dpi) = dpi.filter(|d| i < d.stages.len()) else {
            return;
        };
        let was_used = dpi.active == i;
        let gone = dpi.stages.remove(i);
        if dpi.active > i || dpi.active == dpi.stages.len() {
            dpi.active -= 1;
        }
        let mut said = format!("DPI step {gone} removed");
        if was_used {
            said += &format!(". DPI set to {}", dpi.stages[dpi.active]);
        }
        self.change_dpi(dpi, said);
    }

    /// Whether the profile has steps of its own, and not those of the mouse.
    pub fn sets_dpi(&self) -> bool {
        let of_mouse = self.mouse().and_then(|m| m.own_dpi.as_ref());
        let is_other = |own: &DpiSettings| {
            of_mouse.is_none_or(|m| (&m.stages, m.shift) != (&own.stages, own.shift))
        };
        self.own().dpi.as_ref().is_some_and(is_other)
    }

    pub fn own_dpi(&mut self) {
        let own = self.own();
        let set = own.buttons.values().chain(own.shift_buttons.values());
        // Buttons that change the DPI need steps to change between.
        let needs_steps = set.into_iter().any(Action::changes_dpi);
        let of_mouse = self.mouse().and_then(|m| m.own_dpi.clone());
        let next = of_mouse.filter(|_| needs_steps);
        let said = "DPI steps reset to default".into();
        self.change_mouse(said, |own| own.dpi = next);
    }

    // The panel

    /// Whether there is something in it for this mouse.
    pub fn has_pointer_options(&self) -> bool {
        self.dpi().is_some() || !self.offered_rates().is_empty()
    }

    pub fn show_pointer_options(&mut self) {
        if self.has_pointer_options() {
            self.open_panel(Panel::Pointer);
        }
    }

    /// While the button for it is held.
    pub(super) fn precision(&self) -> Option<u16> {
        self.dpi().map(|d| d.shift)
    }

    pub(super) fn nudge_precision(&mut self, more: bool) {
        let next = self.precision();
        if let Some(next) = next.and_then(|dpi| speed::next(self.dpi_ranges()?, dpi, more)) {
            self.set_precision(next);
        }
    }

    /// To the nearest speed that the mouse offers.
    pub(super) fn set_precision(&mut self, wanted: u16) {
        let near = self.dpi_ranges().and_then(|r| speed::nearest(r, wanted));
        let (Some(mut dpi), Some(near)) = (self.dpi(), near) else {
            return;
        };
        dpi.shift = near;
        self.change_dpi(dpi, format!("Precision mode set to {near} DPI"));
    }

    /// Those that can belong to a profile.
    fn offered_rates(&self) -> &[u16] {
        let mouse = self.mouse();
        let rates = mouse.and_then(|m| m.mouse.capabilities.report_rates_hz.as_ref());
        let rates = rates.filter(|s| s.lifetime == Lifetime::Temporary);
        rates.map_or(&[], |s| &s.values)
    }

    /// Whether the profile has one of its own, and not that of the mouse.
    pub fn sets_rate(&self) -> bool {
        self.own().report_rate_hz.is_some()
    }

    /// None is marked while nobody knows which one is in force.
    pub fn rates(&self) -> Vec<Line> {
        let of_mouse = self.mouse().and_then(|m| m.report_rate_hz);
        let of_mouse = of_mouse.filter(|_| !self.is_unsettled());
        let now = self.own().report_rate_hz.or(of_mouse);
        let line = |rate: &u16| Line::new(&format!("{rate} Hz"), Some(*rate) == now);
        self.offered_rates().iter().map(line).collect()
    }

    pub fn choose_rate(&mut self, i: usize) {
        if let Some(rate) = self.offered_rates().get(i).copied() {
            let said = format!("Polling rate set to {rate} Hz");
            self.set_rate(Some(rate), said);
        }
    }

    pub fn own_rate(&mut self) {
        self.set_rate(None, "Polling rate reset to device default".into());
    }

    fn set_rate(&mut self, rate: Option<u16>, said: String) {
        self.change_mouse(said, |own| own.report_rate_hz = rate);
    }
}
