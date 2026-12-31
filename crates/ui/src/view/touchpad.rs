//! The page of a touchpad. Its settings belong to the desktop, so they are in no document and in no
//! profile: see "Touchpads" in `ratonera-ipc`. Nothing here can switch a touchpad off.
use super::memory::Thing;
use super::news::{Repair, Request, Service, not_changed};
use super::{Line, Place, Slide, View, short};
use ratonera_ipc::{
    Error, Fix, Result, SCROLL_SPEEDS, TouchpadSettings, TouchpadState, WhichTouchpad,
};
use ratonera_model::ipc::TouchpadKey;

/// One touchpad as this window has changed it.
pub(super) struct Touched {
    /// With the changes that are still on their way.
    shown: TouchpadSettings,
    /// The last word of the service.
    truth: TouchpadSettings,
    /// What each switch goes back to with "Mac-style touchpad" off: what it was before that was
    /// turned on, or what somebody has made of it since. `None`: not turned on here.
    before_mac: Option<TouchpadSettings>,
    /// The same without the changes that are on their way.
    true_before_mac: Option<TouchpadSettings>,
    /// On its way to the service.
    sent: Option<TouchpadSettings>,
    /// What came of it. What the touchpad has then is still to be heard.
    answer: Option<(TouchpadSettings, Result<()>)>,
}

/// What there is to say after the service has spoken.
enum Said {
    /// Somebody else changed it.
    Nothing,
    NotTaken,
    NotChanged(Error),
    Stale,
}

/// Those that are on or off, in the order of the page.
#[derive(Clone, Copy, PartialEq)]
enum Switch {
    Follow,
    Tap,
    TwoFingers,
    Typing,
}

impl Switch {
    const ALL: [Switch; 4] = [
        Switch::Follow,
        Switch::Tap,
        Switch::TwoFingers,
        Switch::Typing,
    ];

    fn of(self, settings: &mut TouchpadSettings) -> &mut Option<bool> {
        match self {
            Switch::Follow => &mut settings.natural_scroll,
            Switch::Tap => &mut settings.tap_to_click,
            Switch::TwoFingers => &mut settings.two_finger_right_click,
            Switch::Typing => &mut settings.ignore_while_typing,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Switch::Follow => "Natural scrolling",
            Switch::Tap => "Tap to click",
            Switch::TwoFingers => "Two-finger right click",
            Switch::Typing => "Disable while typing",
        }
    }
}

/// Its name, if there are several.
fn kind(all: &[TouchpadState], i: usize) -> String {
    let name = |t: &TouchpadState| match t.which {
        WhichTouchpad::BuiltIn => "Built-in touchpad".to_owned(),
        WhichTouchpad::External if t.name.is_empty() => "External touchpad".into(),
        WhichTouchpad::External => t.name.clone(),
        WhichTouchpad::All => "All touchpads".into(),
    };
    let own = name(&all[i]);
    let same = |t: &&TouchpadState| name(t) == own;
    match all.iter().filter(same).count() {
        1 => own,
        _ => format!("{own} ({})", all[..=i].iter().filter(same).count()),
    }
}

/// The one number after another on the slider.
pub(super) const SCROLL_STEP: f32 = 1. / (SCROLL_SPEEDS.len() - 1) as f32;

/// As the page shows it.
fn times(speed: f64) -> String {
    format!("{speed}×")
}

/// `over` where it says something, and `under` elsewhere.
fn onto(over: TouchpadSettings, under: TouchpadSettings) -> TouchpadSettings {
    TouchpadSettings {
        speed: over.speed.or(under.speed),
        natural_scroll: over.natural_scroll.or(under.natural_scroll),
        scroll_speed: over.scroll_speed.or(under.scroll_speed),
        tap_to_click: over.tap_to_click.or(under.tap_to_click),
        ignore_while_typing: over.ignore_while_typing.or(under.ignore_while_typing),
        two_finger_right_click: over.two_finger_right_click.or(under.two_finger_right_click),
    }
}

/// What has to be asked for to get from one to the other.
fn difference(now: &TouchpadSettings, wanted: &TouchpadSettings) -> TouchpadSettings {
    fn other<T: PartialEq>(now: Option<T>, wanted: Option<T>) -> Option<T> {
        if wanted == now { None } else { wanted }
    }
    TouchpadSettings {
        speed: other(now.speed, wanted.speed),
        natural_scroll: other(now.natural_scroll, wanted.natural_scroll),
        scroll_speed: other(now.scroll_speed, wanted.scroll_speed),
        tap_to_click: other(now.tap_to_click, wanted.tap_to_click),
        ignore_while_typing: other(now.ignore_while_typing, wanted.ignore_while_typing),
        two_finger_right_click: other(now.two_finger_right_click, wanted.two_finger_right_click),
    }
}

impl Touched {
    fn new(truth: TouchpadSettings) -> Self {
        Self {
            shown: truth,
            truth,
            before_mac: None,
            true_before_mac: None,
            sent: None,
            answer: None,
        }
    }

    pub(super) fn shown(&self) -> &TouchpadSettings {
        &self.shown
    }

    pub(super) fn thing(&self, key: TouchpadKey) -> Thing {
        Thing::Touchpad(key, self.shown, self.before_mac)
    }

    pub(super) fn want(&mut self, wanted: TouchpadSettings, before_mac: Option<TouchpadSettings>) {
        (self.shown, self.before_mac) = (wanted, before_mac);
    }

    pub(super) fn is_unsettled(&self) -> bool {
        self.sent.is_some() || self.answer.is_some() || self.shown != self.truth
    }

    /// The service has this now.
    fn hear(&mut self, now: &TouchpadState, was_not_taken: bool) -> Option<Said> {
        let Some((wanted, result)) = self.answer.take() else {
            let is_refused = now.not_taken && !was_not_taken;
            if is_refused || now.now != self.truth {
                self.changed_elsewhere(now.now, TouchpadSettings::default());
                self.go_to(now.now);
                return Some(match is_refused {
                    true => Said::NotTaken,
                    false => Said::Nothing,
                });
            }
            return None;
        };
        let is_as_wanted = now.now == onto(wanted, self.truth);
        if is_as_wanted {
            (self.truth, self.true_before_mac) = (now.now, self.before_mac);
        } else {
            self.changed_elsewhere(now.now, wanted);
            self.go_to(now.now);
        }
        match result {
            // An error may come too late to be true.
            Err(e) if !is_as_wanted => Some(Said::NotChanged(e)),
            _ if now.not_taken => Some(Said::NotTaken),
            // Something else may have been changed in the desktop meanwhile.
            _ if onto(wanted, now.now) == now.now => None,
            _ => Some(Said::Stale),
        }
    }

    fn go_to(&mut self, truth: TouchpadSettings) {
        (self.shown, self.truth) = (truth, truth);
        self.before_mac = self.true_before_mac;
    }

    /// The last word counts, also that of others. `ours` is what we have asked for.
    fn changed_elsewhere(&mut self, now: TouchpadSettings, ours: TouchpadSettings) {
        if let Some(before) = &mut self.true_before_mac {
            *before = with_changes(*before, self.truth, now, ours);
        }
    }
}

/// `kept` with every switch that is another in `new` than in `old`, except for those in `without`.
fn with_changes(
    mut kept: TouchpadSettings,
    mut old: TouchpadSettings,
    mut new: TouchpadSettings,
    mut without: TouchpadSettings,
) -> TouchpadSettings {
    for switch in Switch::ALL {
        let now = *switch.of(&mut new);
        if now.is_some() && now != *switch.of(&mut old) && switch.of(&mut without).is_none() {
            *switch.of(&mut kept) = now;
        }
    }
    kept
}

/// The place in `SCROLL_SPEEDS` under a hand.
fn scroll_at(place: f32) -> u8 {
    (place.clamp(0., 1.) / SCROLL_STEP).round() as u8
}

impl View {
    /// Not every desktop tells what the person has changed there, so it is asked when they come back
    /// to the window: they may have been there.
    pub(super) fn look_at_desktop(&mut self) {
        if self.service == Service::Running {
            self.requests.push(Request::LookAtDesktop);
        }
    }

    /// The one on the page.
    pub fn touchpad(&self) -> Option<&TouchpadState> {
        let mut all = self.state.touchpads.iter();
        all.find(|t| Some(t.key) == self.chosen_touchpad)
            .filter(|_| self.place == Place::Touchpad)
    }

    /// What the page shows, a change that is on its way included. All `None` elsewhere.
    pub fn touchpad_settings(&self) -> TouchpadSettings {
        let touched = self.touchpad().and_then(|t| self.touched.get(&t.key));
        touched.map(|t| *t.shown()).unwrap_or_default()
    }

    pub(super) fn touchpad_name(&self, i: usize) -> String {
        match self.state.touchpads.len() {
            1 => "Touchpad".into(),
            _ => kind(&self.state.touchpads, i),
        }
    }

    pub(super) fn touchpad_title(&self) -> String {
        let key = self.touchpad().map(|t| t.key);
        let place = { self.state.touchpads.iter() }.position(|t| Some(t.key) == key);
        place.map_or(String::new(), |i| self.touchpad_name(i))
    }

    /// What it is, and whether it is on.
    pub(super) fn state_of_touchpad(touchpad: &TouchpadState) -> &'static str {
        match touchpad.which {
            _ if !touchpad.is_on => "Off",
            WhichTouchpad::BuiltIn => "Built-in",
            WhichTouchpad::External => "External",
            WhichTouchpad::All => "",
        }
    }

    // The words of the page

    /// Who keeps the settings.
    pub fn touchpad_desktop(&self) -> &str {
        self.touchpad().map_or("", |t| &t.desktop)
    }

    /// `None` where it is not offered.
    pub(super) fn scroll_slider(&self) -> Option<(f32, String)> {
        let now = self.touchpad_settings().scroll_speed?;
        let now = self.is_in_hand(Slide::ScrollSpeed).map_or(now, scroll_at);
        let speed = SCROLL_SPEEDS.get(usize::from(now))?;
        Some((f32::from(now) * SCROLL_STEP, times(*speed)))
    }

    /// Those that this touchpad and its desktop offer.
    fn offered_switches(&self) -> Vec<(Switch, bool)> {
        let mut now = self.touchpad_settings();
        let is = |s: Switch| s.of(&mut now).map(|is| (s, is));
        Switch::ALL.into_iter().filter_map(is).collect()
    }

    pub fn switches(&self) -> Vec<Line> {
        let keyboard = match self.touchpad().map(|t| t.which) {
            Some(WhichTouchpad::External) => "Its own keyboard",
            // Nobody says which kind it is.
            Some(WhichTouchpad::All) => "The keyboard built together with it",
            _ => "The laptop's keyboard",
        };
        let line = |(s, is): (Switch, bool)| Line {
            hint: match s {
                Switch::Follow => "Content moves with your fingers".into(),
                Switch::Tap => String::new(),
                Switch::TwoFingers => "Off: click in the lower right corner".into(),
                Switch::Typing => format!("{keyboard} only"),
            },
            ..Line::new(s.name(), is)
        };
        self.offered_switches().into_iter().map(line).collect()
    }

    /// The person's choice in the desktop, and no fault. Nobody can tell whether it is off now.
    pub fn about_off_with_mouse(&self) -> String {
        match self.touchpad().filter(|t| t.off_with_mouse) {
            None => String::new(),
            Some(t) => format!(
                "{} turns the touchpad off while a mouse is connected",
                t.desktop
            ),
        }
    }

    // Changes

    /// As `View::change`, for the one on the page.
    pub(super) fn change_touchpad(&mut self, said: &str, edit: impl FnOnce(&mut TouchpadSettings)) {
        let now = self.touchpad_settings();
        let mut next = now;
        edit(&mut next);
        let before = self
            .touchpad()
            .and_then(|t| self.touched[&t.key].before_mac);
        let nothing = TouchpadSettings::default();
        let before = before.map(|before| with_changes(before, now, next, nothing));
        self.change_touchpad_to(said, next, before);
    }

    fn change_touchpad_to(
        &mut self,
        said: &str,
        next: TouchpadSettings,
        before_mac: Option<TouchpadSettings>,
    ) {
        let Some(key) = self.touchpad().map(|t| t.key) else {
            return;
        };
        let wanted = vec![Thing::Touchpad(key, next, before_mac)];
        self.change(said.into(), wanted);
    }

    pub fn switch(&mut self, i: usize) {
        let Some((switch, is)) = self.offered_switches().get(i).copied() else {
            return;
        };
        let name = switch.name();
        let said = format!("{name} {}", if is { "off" } else { "on" });
        self.change_touchpad(&said, |s| *switch.of(s) = Some(!is));
    }

    /// Whether everything of it that is offered here is on. `None`: nothing is offered.
    pub fn is_mac_style(&self) -> Option<bool> {
        let offered = self.offered_switches();
        (!offered.is_empty()).then(|| offered.iter().all(|(_, is)| *is))
    }

    pub fn switch_mac_style(&mut self) {
        let (Some(is), Some(touchpad)) = (self.is_mac_style(), self.touchpad()) else {
            return;
        };
        let now = self.touchpad_settings();
        let (said, next, before) = match is {
            true => {
                let kept = self.touched[&touchpad.key].before_mac;
                let next = self.without_mac_style(now, kept, touchpad.before);
                ("Mac-style touchpad off", next, kept)
            }
            false => {
                let mut next = now;
                for (switch, _) in self.offered_switches() {
                    *switch.of(&mut next) = Some(true);
                }
                ("Mac-style touchpad on", next, Some(now))
            }
        };
        self.change_touchpad_to(said, next, before);
    }

    /// `kept` where that is known. Otherwise only without what is unlike other touchpads, of that
    /// what Ratonera has turned on: `changed` is what those were before that it has changed. The
    /// rest could be the person's own.
    fn without_mac_style(
        &self,
        now: TouchpadSettings,
        kept: Option<TouchpadSettings>,
        mut changed: TouchpadSettings,
    ) -> TouchpadSettings {
        let offered: Vec<Switch> = self.offered_switches().iter().map(|s| s.0).collect();
        let without = |switches: &[Switch]| {
            let mut next = now;
            for switch in switches.iter().filter(|s| offered.contains(s)) {
                *switch.of(&mut next) = Some(false);
            }
            next
        };
        let unlike = [Switch::Follow, Switch::TwoFingers];
        let mut ours = unlike.to_vec();
        ours.retain(|s| *s.of(&mut changed) == Some(false));
        let kept = kept.map(|mut kept| {
            // MATE can stop offering one meanwhile, and the service refuses that with all the others.
            for switch in Switch::ALL.iter().filter(|s| !offered.contains(s)) {
                *switch.of(&mut kept) = None;
            }
            with_changes(now, now, kept, TouchpadSettings::default())
        });
        let ways = [
            kept.unwrap_or(now),
            without(&ours),
            without(&unlike),
            without(&offered),
        ];
        ways.into_iter().find(|next| *next != now).unwrap_or(now)
    }

    pub(super) fn set_scroll_place(&mut self, place: f32) {
        self.set_scroll_speed(scroll_at(place));
    }

    fn set_scroll_speed(&mut self, next: u8) {
        if self.touchpad_settings().scroll_speed.is_some()
            && let Some(speed) = SCROLL_SPEEDS.get(usize::from(next))
        {
            let said = format!("Scroll speed set to {}", times(*speed));
            self.change_touchpad(&said, |s| s.scroll_speed = Some(next));
        }
    }

    /// The nearest one that there is.
    pub(super) fn type_scroll_speed(&mut self, text: &str) {
        self.words.stop_explaining();
        let number = text.trim().trim_end_matches(['x', 'X', '×']).trim_end();
        let wanted = number.replace(',', ".").parse::<f64>();
        let Some(wanted) = wanted.ok().filter(|n| n.is_finite() && *n > 0.) else {
            if !text.trim().is_empty() {
                self.do_not_use(text, "Enter a number such as 1.5.");
            }
            return;
        };
        let far = |i: &usize| (SCROLL_SPEEDS[*i] - wanted).abs();
        let near = (0..SCROLL_SPEEDS.len()).min_by(|a, b| far(a).total_cmp(&far(b)));
        self.set_scroll_speed(near.unwrap_or_default() as u8);
    }

    /// As it was before Ratonera, except for what the person has changed elsewhere since then.
    fn touchpad_before(&self) -> Option<TouchpadSettings> {
        let touchpad = self.touchpad()?;
        // The last word of the service and not what is shown: a change that is on its way is not
        // in `before` yet.
        Some(onto(
            touchpad.before,
            self.touched.get(&touchpad.key)?.truth,
        ))
    }

    pub fn can_reset_touchpad(&self) -> bool {
        self.service == Service::Running
            && self.place == Place::Touchpad
            && self
                .touchpad_before()
                .is_some_and(|before| before != self.touchpad_settings())
    }

    pub fn reset_touchpad(&mut self) {
        if let Some(before) = self.touchpad_before() {
            let said = "Original touchpad settings restored";
            self.change_touchpad(said, |s| *s = before);
        }
    }

    /// For what this page does not have.
    pub fn open_touchpad_settings(&mut self) {
        if self.touchpad().is_some() {
            self.repair(Repair::Fix(Fix::TouchpadSettings));
        }
    }

    // The service

    /// One at a time for each touchpad, so that clicks that are faster than the service travel
    /// together.
    pub(super) fn save_touchpads(&mut self) {
        for (key, touched) in &mut self.touched {
            let is_free = touched.sent.is_none() && touched.answer.is_none();
            if is_free && touched.shown != touched.truth {
                let wanted = difference(&touched.truth, &touched.shown);
                touched.sent = Some(wanted);
                self.requests.push(Request::SetTouchpad(*key, wanted));
            }
        }
    }

    pub(super) fn touchpad_answered(
        &mut self,
        key: TouchpadKey,
        wanted: TouchpadSettings,
        result: Result<()>,
    ) {
        if let Some(touched) = self.touched.get_mut(&key)
            && touched.sent == Some(wanted)
        {
            touched.sent = None;
            touched.answer = Some((wanted, result));
        }
    }

    /// `Fix::TouchpadOn` was accepted. Whether the touchpad took it is still to be heard.
    pub(super) fn touchpad_switched_on(&mut self, key: TouchpadKey) {
        if let Some(touched) = self.touched.get_mut(&key).filter(|t| t.sent.is_none()) {
            touched.answer = Some((TouchpadSettings::default(), Ok(())));
        }
    }

    /// The state is new. `old` is what the touchpads were.
    pub(super) fn hear_touchpads(&mut self, old: &[TouchpadState]) {
        let all = self.state.touchpads.clone();
        let is_gone = |t: &&TouchpadState| !all.iter().any(|now| now.key == t.key);
        for gone in old.iter().filter(is_gone) {
            self.touched.remove(&gone.key);
            self.history
                .forget(&Thing::Touchpad(gone.key, gone.now, None));
        }
        if self.place == Place::Touchpad && self.touchpad().is_none() {
            (self.chosen_touchpad, self.is_chosen) = (None, false);
            self.go_to(Place::Nothing);
            self.announce("Touchpad: Disconnected");
        }
        let shown = self.touchpad().map(|t| t.key);
        for (i, t) in all.iter().enumerate() {
            let Some(touched) = self.touched.get_mut(&t.key) else {
                self.touched.insert(t.key, Touched::new(t.now));
                continue;
            };
            // It may be from before the change that is on its way.
            if touched.sent.is_some() {
                continue;
            }
            let old = old.iter().find(|o| o.key == t.key);
            let was_asked = touched.answer.is_some();
            let is_back = t.is_on && old.is_some_and(|o| !o.is_on);
            let said = touched.hear(t, old.is_some_and(|o| o.not_taken));
            if !touched.is_unsettled() {
                self.history.go_to(&Thing::Touchpad(t.key, t.now, None));
            }
            let is_shown = shown == Some(t.key);
            let name = self.touchpad_name(i);
            match said {
                // Not if somebody has only pressed its key.
                _ if is_back && (is_shown || was_asked) => self.announce(format!("{name} on")),
                Some(Said::NotTaken) => {
                    self.fail(format!("{} did not accept the change", short(&name)))
                }
                Some(Said::NotChanged(e)) => {
                    let name = (!is_shown).then_some(&*name);
                    self.fail(not_changed(name, &e.to_string()));
                }
                Some(Said::Stale) => self.fail(Error::Stale.to_string()),
                Some(Said::Nothing) | None => {}
            }
        }
    }
}
