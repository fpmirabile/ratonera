//! The page "Lighting": what the lights of the mouse show in the profile in use. A click is saved at
//! once. While a hand drags, the mouse shows what is under it without saving; see `Trying`.
use super::news::Request;
use super::{Line, Panel, Slide, View};
use ratonera_model::{LIGHT_ROUND_MS, Lifetime, LightEffect, LightKind, Lighting, Lights, Rgb};

pub const fn rgb(r: u8, g: u8, b: u8) -> Rgb {
    Rgb { r, g, b }
}

/// Ready-made. Pure ones, because the lights of a mouse mix them better than a screen shows.
const COLORS: [(&str, Rgb); 10] = [
    ("White", rgb(255, 255, 255)),
    ("Red", rgb(255, 0, 0)),
    ("Orange", rgb(255, 90, 0)),
    ("Yellow", rgb(255, 200, 0)),
    ("Green", rgb(0, 255, 0)),
    ("Turquoise", rgb(0, 255, 160)),
    ("Light blue", rgb(0, 180, 255)),
    ("Blue", rgb(0, 0, 255)),
    ("Purple", rgb(140, 0, 255)),
    ("Pink", rgb(255, 0, 120)),
];
/// Only for a single light; for all of them there is "Off".
const DARK: (&str, Rgb) = ("Off", rgb(0, 0, 0));

/// For lights that nobody has set yet.
const FIRST: Lighting = Lighting {
    effect: LightEffect::Off,
    // Bright enough to see by day, and kinder to a battery than all of it.
    brightness: 60,
    idle_off_s: 300,
};
const ROUND_MS: u16 = 5_000;
/// Darker than this is no choice but a riddle; that is what "Off" is for.
const DARKEST: f32 = 5.;
/// Of the slider for `Slide::Pace`.
pub(super) const ONE_SECOND: f32 = 1000. / (*LIGHT_ROUND_MS.end() - *LIGHT_ROUND_MS.start()) as f32;

/// "Turn off when idle", in seconds; 0 is never.
const DARK_AFTER: [u16; 5] = [60, 300, 600, 1800, 0];

/// One light of the mouse.
#[derive(Debug, Clone, PartialEq)]
pub struct Lamp {
    pub id: u8,
    /// On the drawing, 0 to 1. `None`: nobody has written down where it is.
    pub at: Option<[f32; 2]>,
    /// Black is dark. `None`: the mouse's own, which nobody knows.
    pub color: Option<Rgb>,
    /// For a screen reader.
    pub name: String,
}

/// A colour to choose.
#[derive(Debug, Clone, PartialEq)]
pub struct Swatch {
    pub name: &'static str,
    pub color: Rgb,
    pub is_now: bool,
}

/// What the page has that is in no setting.
pub(super) struct LightsPage {
    trying: Trying,
    /// The light that the next colour is for. `None`: all of them.
    lamp: Option<usize>,
    /// For an effect that has none yet.
    last_color: Rgb,
    /// White has no hue, and the slider should not jump when it is reached.
    last_hue: f32,
}

impl Default for LightsPage {
    fn default() -> Self {
        Self {
            trying: Trying::default(),
            lamp: None,
            last_color: rgb(255, 255, 255),
            last_hue: 0.,
        }
    }
}

impl LightsPage {
    pub(super) fn leave_lamp(&mut self) {
        self.lamp = None;
    }
}

/// While a hand drags. The mouse shows it through a preview, which ends by itself if this window
/// hangs or dies, so nothing is saved that nobody has let go of.
#[derive(Default)]
struct Trying {
    wanted: Option<Lighting>,
    /// The last one that was sent. It may still be in force.
    sent: Option<Lighting>,
    /// Its answer is not here yet.
    is_asked: bool,
    /// Calls of `try_again` since then.
    calls: u8,
}

/// A preview lasts ten seconds, and `try_again` is called ten times in each.
const REPEAT: u8 = 50;

fn color_of(effect: &LightEffect) -> Option<Rgb> {
    match effect {
        LightEffect::Static { color } | LightEffect::Breathing { color, .. } => Some(*color),
        _ => None,
    }
}

/// The mouse chooses its colours, so there is none to choose for it.
fn has_own_colors(effect: &LightEffect) -> bool {
    use LightKind::*;
    matches!(effect.kind(), Cycle | Wave | Signature)
}

/// `strength` from white, 0, to the full colour, 1.
fn mix(hue: f32, strength: f32) -> Rgb {
    let part = |shift: f32| {
        // Up, stay, down, stay: each of the three does it a third of the circle later.
        let place = (hue + shift).rem_euclid(1.) * 6.;
        let full = (2. - (place - 3.).abs()).clamp(0., 1.);
        (255. * (1. - strength * full)).round() as u8
    };
    // `full` is how much of this part is missing, so red begins where nothing of red is.
    rgb(part(0.), part(2. / 3.), part(1. / 3.))
}

/// The opposite of `mix`, for colours of any darkness. Grey has no hue: 0.
fn parts(color: Rgb) -> (f32, f32) {
    let [r, g, b] = [color.r, color.g, color.b].map(f32::from);
    let (most, least) = (r.max(g).max(b), r.min(g).min(b));
    let range = most - least;
    if range == 0. {
        return (0., 0.);
    }
    let sixths = if most == r {
        (g - b) / range
    } else if most == g {
        2. + (b - r) / range
    } else {
        4. + (r - g) / range
    };
    ((sixths / 6.).rem_euclid(1.), range / most)
}

pub fn code(color: Rgb) -> String {
    format!("#{:02X}{:02X}{:02X}", color.r, color.g, color.b)
}

/// With or without the "#", in large or small letters.
fn read(code: &str) -> Option<Rgb> {
    let code = code.trim().trim_start_matches('#');
    let part = |i: usize| u8::from_str_radix(code.get(i..i + 2)?, 16).ok();
    let is_whole = code.len() == 6 && code.bytes().all(|b| b.is_ascii_hexdigit());
    is_whole.then(|| Some(rgb(part(0)?, part(2)?, part(4)?)))?
}

fn name(color: Rgb) -> String {
    let known = { COLORS.iter() }.chain([&DARK]).find(|c| c.1 == color);
    known.map_or_else(|| code(color), |c| c.0.into())
}

/// Inside a sentence. Codes stay in large letters.
fn spoken(color: Rgb) -> String {
    let name = name(color);
    if name.starts_with('#') {
        name
    } else {
        name.to_lowercase()
    }
}

fn minutes(seconds: u16) -> String {
    match seconds {
        0 => "Never".into(),
        s if s.is_multiple_of(60) => format!("{} min", s / 60),
        s => format!("{s} s"),
    }
}

impl View {
    /// What the lights of this mouse can do, if they can belong to a profile.
    fn lights(&self) -> Option<&Lights> {
        let lights = self.mouse()?.mouse.capabilities.lights.as_ref()?;
        (lights.lifetime == Lifetime::Temporary).then_some(&lights.values)
    }

    /// Only where something can be chosen on it. `ratonera status` says why not, for a mouse that has
    /// lights all the same.
    pub fn has_lights_page(&self) -> bool {
        self.lights().is_some()
    }

    /// What the page shows. `None`: the mouse's own.
    pub fn lighting(&self) -> Option<Lighting> {
        self.lights_page
            .trying
            .wanted
            .clone()
            .or_else(|| self.own().lighting)
    }

    fn kind(&self) -> Option<LightKind> {
        self.lighting().map(|l| l.effect.kind())
    }

    /// Those that this mouse has, in the order of the page. The mouse's own comes first.
    fn kinds(&self) -> Vec<Option<LightKind>> {
        let Some(lights) = self.lights() else {
            return vec![];
        };
        use LightKind::*;
        let all = [Off, Static, Breathing, Cycle, Wave, Signature, PerLed];
        let has = |kind: &LightKind| {
            lights.effects.contains(kind) && (*kind != PerLed || !lights.each.is_empty())
        };
        let has = all.into_iter().filter(has).map(Some);
        [None].into_iter().chain(has).collect()
    }

    pub fn effects(&self) -> Vec<Line> {
        let now = self.kind();
        let line = |kind: Option<LightKind>| {
            let name = match kind {
                None => "Device default",
                Some(LightKind::Off) => "Off",
                Some(LightKind::Static) => "Static",
                Some(LightKind::Breathing) => "Breathing",
                Some(LightKind::Cycle) => "Color cycle",
                Some(LightKind::Wave) => "Wave",
                Some(LightKind::Signature) => "Logitech animation",
                Some(LightKind::PerLed) => "Per light",
            };
            Line {
                is_now: kind == now,
                ..Line::hinted(name, "")
            }
        };
        self.kinds().into_iter().map(line).collect()
    }

    /// Goes on with the colour and the speed that were chosen last.
    fn effect(&self, kind: LightKind, lamps: usize) -> LightEffect {
        let now = self.lighting().map(|l| l.effect);
        let now = now.as_ref();
        let color = now
            .and_then(color_of)
            .unwrap_or(self.lights_page.last_color);
        let period_ms = now.and_then(LightEffect::period_ms).unwrap_or(ROUND_MS);
        match kind {
            LightKind::Off => LightEffect::Off,
            LightKind::Static => LightEffect::Static { color },
            LightKind::Breathing => LightEffect::Breathing { color, period_ms },
            LightKind::Cycle => LightEffect::Cycle { period_ms },
            LightKind::Wave => LightEffect::Wave {
                period_ms,
                reverse: matches!(now, Some(LightEffect::Wave { reverse: true, .. })),
            },
            LightKind::Signature => LightEffect::Signature,
            // Whoever asks for more colour does not get a dark mouse.
            LightKind::PerLed if matches!(now, None | Some(LightEffect::Off)) => {
                let colors = vec![color; lamps];
                LightEffect::PerLed { colors }
            }
            LightKind::PerLed => LightEffect::PerLed {
                colors: self.shown_colors(lamps),
            },
        }
    }

    /// Of each light, as the drawing shows them; dark where nobody knows it.
    fn shown_colors(&self, lamps: usize) -> Vec<Rgb> {
        let now = self.lighting().map(|l| l.effect);
        let color = |i: usize| match now.as_ref()? {
            LightEffect::Off => None,
            LightEffect::PerLed { colors } => colors.get(i).copied(),
            // Standing still: the page says in words what moves.
            LightEffect::Cycle { .. } | LightEffect::Wave { .. } => {
                Some(mix(i as f32 / lamps as f32, 1.))
            }
            // From purple on the left to blue: agents/lights.md, section 4.
            LightEffect::Signature => Some(mix(0.77 - 0.1 * i as f32 / lamps as f32, 1.)),
            effect => color_of(effect),
        };
        (0..lamps).map(|i| color(i).unwrap_or(DARK.1)).collect()
    }

    pub fn lamps(&self) -> Vec<Lamp> {
        let (Some(lights), Some(state)) = (self.lights(), self.mouse()) else {
            return vec![];
        };
        let places = state.mouse.spec.iter().flat_map(|s| &s.leds);
        let places: Vec<_> = places.collect();
        let colors = self.shown_colors(lights.each.len());
        let is_own = self.lighting().is_none();
        let lamps = lights.each.iter().zip(colors).enumerate();
        let lamp = |(i, (id, color)): (usize, (&u8, Rgb))| Lamp {
            id: *id,
            at: places.iter().find(|p| p.id == *id).map(|p| p.at),
            color: (!is_own).then_some(color),
            name: if is_own {
                format!("Light {}", i + 1)
            } else {
                format!("Light {}, {}", i + 1, name(color))
            },
        };
        lamps.map(lamp).collect()
    }

    /// The colour that all of them have, for a mouse on whose drawing they are not.
    pub fn glow(&self) -> Option<Rgb> {
        let lamps = self.lamps();
        let color = lamps.first()?.color.filter(|c| *c != DARK.1)?;
        lamps
            .iter()
            .all(|l| l.color == Some(color))
            .then_some(color)
    }

    /// The one that the next colour is for. `None`: all of them.
    pub fn lamp(&self) -> Option<usize> {
        self.lights_page.lamp
    }

    pub fn can_choose_lamps(&self) -> bool {
        let moves = self.lighting().is_some_and(|l| has_own_colors(&l.effect));
        !moves && self.kinds().contains(&Some(LightKind::PerLed))
    }

    /// The same one again: all of them.
    pub fn choose_lamp(&mut self, i: usize) {
        if self.can_choose_lamps() && i < self.lamps().len() {
            self.lights_page.lamp = (self.lights_page.lamp != Some(i)).then_some(i);
        }
    }

    /// The light on the drawing under this place, which is in the coordinates of the drawing.
    pub fn lamp_at(&self, x: f32, y: f32) -> Option<usize> {
        let id = self.drawn.drawing.light_at(x, y)?;
        self.lamps().iter().position(|l| l.id == id)
    }

    pub fn choose_effect(&mut self, i: usize) {
        let Some(kind) = self.kinds().get(i).copied() else {
            return;
        };
        let lamps = self.lamps().len();
        self.lights_page.lamp = None;
        let Some(kind) = kind else {
            self.set_lighting(None, "Lighting reset to default");
            return;
        };
        let next = Lighting {
            effect: self.effect(kind, lamps),
            ..self.lighting().unwrap_or(self.first_lighting())
        };
        let said = match kind {
            LightKind::Off => "Lighting turned off",
            LightKind::Static => "Lighting set to Static",
            LightKind::Breathing => "Lighting set to Breathing",
            LightKind::Cycle => "Lighting set to Color cycle",
            LightKind::Wave => "Lighting set to Wave",
            LightKind::Signature => "Lighting set to Logitech animation",
            LightKind::PerLed => "Lighting set to Per light",
        };
        self.set_lighting(Some(next), said);
        if kind == LightKind::PerLed {
            // The colours are for this one now, so it is plain how to go on.
            self.lights_page.lamp = Some(0);
        }
    }

    pub fn can_reverse(&self) -> bool {
        self.kind() == Some(LightKind::Wave)
    }

    /// Nobody has seen yet which way is which, so no word here says it.
    pub fn reverse(&mut self) {
        let mut next = self.lighting();
        if let Some(LightEffect::Wave { reverse, .. }) = next.as_mut().map(|l| &mut l.effect) {
            *reverse = !*reverse;
            self.set_lighting(next, "Wave direction reversed");
        }
    }

    fn first_lighting(&self) -> Lighting {
        let from = self.lights().and_then(|l| l.idle_off_from_s);
        Lighting {
            idle_off_s: from.map_or(0, |from| from.max(FIRST.idle_off_s)),
            ..FIRST
        }
    }

    /// Any colour there is.
    pub fn show_light_options(&mut self) {
        if !self.swatches().is_empty() {
            self.open_panel(Panel::Lights);
        }
    }

    /// The colour that the choices change now.
    fn color(&self) -> Option<Rgb> {
        match self.lights_page.lamp {
            Some(i) => self.lamps().get(i)?.color,
            None => color_of(&self.lighting()?.effect),
        }
    }

    /// The name of that one, as it stands inside a sentence. Empty when there is none.
    pub fn color_name(&self) -> String {
        self.color().map_or_else(String::new, spoken)
    }

    pub fn swatches(&self) -> Vec<Swatch> {
        if self.with_color(DARK.1).is_none() {
            return vec![];
        }
        let now = self.color();
        let dark = self.lights_page.lamp.map(|_| &DARK);
        let all = COLORS.iter().chain(dark);
        all.map(|(name, color)| Swatch {
            name,
            color: *color,
            is_now: now == Some(*color),
        })
        .collect()
    }

    /// The lights as they are now, in this colour. Lights that are off, or the mouse's own, become
    /// still ones. `None`: there is no colour to choose.
    fn with_color(&self, color: Rgb) -> Option<Lighting> {
        let kinds = self.kinds();
        let lamps = self.lamps().len();
        let has = |kind| kinds.contains(&Some(kind));
        let effect = match (self.lights_page.lamp, self.lighting().map(|l| l.effect)) {
            (_, Some(effect)) if has_own_colors(&effect) => return None,
            (Some(lamp), _) => {
                let mut colors = self.shown_colors(lamps);
                *colors.get_mut(lamp)? = color;
                LightEffect::PerLed { colors }
            }
            (None, Some(LightEffect::Breathing { period_ms, .. })) => {
                LightEffect::Breathing { color, period_ms }
            }
            _ if has(LightKind::Static) => LightEffect::Static { color },
            _ if has(LightKind::Breathing) => LightEffect::Breathing {
                color,
                period_ms: ROUND_MS,
            },
            _ if has(LightKind::PerLed) => LightEffect::PerLed {
                colors: vec![color; lamps],
            },
            _ => return None,
        };
        Some(Lighting {
            effect,
            ..self.lighting().unwrap_or(self.first_lighting())
        })
    }

    pub fn choose_color(&mut self, i: usize) {
        if let Some(swatch) = self.swatches().get(i) {
            self.set_color(swatch.color);
        }
    }

    fn set_color(&mut self, color: Rgb) {
        let Some(next) = self.with_color(color) else {
            return;
        };
        let what = if color == DARK.1 {
            "off".into()
        } else {
            spoken(color)
        };
        let said = match self.lights_page.lamp {
            Some(i) => format!("Light {} set to {what}", i + 1),
            None => format!("Lighting set to {what}"),
        };
        self.set_lighting(Some(next), &said);
    }

    /// As it is written, such as "#008CFF"; empty when there is no colour.
    pub fn color_code(&self) -> String {
        self.color().map_or_else(String::new, code)
    }

    pub fn type_color(&mut self, text: &str) {
        self.words.stop_explaining();
        match read(text) {
            Some(color) => self.set_color(color),
            None if text.trim().is_empty() => {}
            None => self.do_not_use(text, "Enter a code such as #008CFF."),
        }
    }

    pub(super) fn light_slider(&self, slide: Slide) -> Option<(f32, String)> {
        let now = self.lighting().filter(|l| l.effect != LightEffect::Off);
        match slide {
            Slide::Brightness => {
                let now = now?.brightness.min(100);
                Some((f32::from(now) / 100., format!("{now}%")))
            }
            Slide::Pace => {
                let ms = now?.effect.period_ms()?;
                let (least, most) = (*LIGHT_ROUND_MS.start(), *LIGHT_ROUND_MS.end());
                let place = f32::from(most.saturating_sub(ms)) / f32::from(most - least);
                Some((
                    place.min(1.),
                    format!("{} s", (f32::from(ms) / 1000.).round()),
                ))
            }
            _ => {
                self.with_color(DARK.1)?;
                let (hue, strength) = self.color().map_or((0., 0.), parts);
                Some(match slide {
                    // White has none: the handle stays where the hand has left it.
                    Slide::Hue if strength == 0. => (self.lights_page.last_hue, String::new()),
                    Slide::Hue => (hue, String::new()),
                    _ => (strength, format!("{}%", (strength * 100.).round())),
                })
            }
        }
    }

    fn slid(&mut self, slide: Slide, place: f32) -> Option<Lighting> {
        let place = place.clamp(0., 1.);
        let mut next = self.lighting();
        match slide {
            Slide::Brightness => {
                next.as_mut()?.brightness = (place * 100.).round().max(DARKEST) as u8;
            }
            Slide::Pace => {
                let (least, most) = (*LIGHT_ROUND_MS.start(), *LIGHT_ROUND_MS.end());
                let seconds = f32::from(most) - place * f32::from(most - least);
                let ms = ((seconds / 1000.).round() as u16 * 1000).clamp(least, most);
                match &mut next.as_mut()?.effect {
                    LightEffect::Breathing { period_ms, .. }
                    | LightEffect::Cycle { period_ms }
                    | LightEffect::Wave { period_ms, .. } => *period_ms = ms,
                    LightEffect::Off
                    | LightEffect::Static { .. }
                    | LightEffect::PerLed { .. }
                    | LightEffect::Signature => return None,
                }
            }
            Slide::Hue => {
                let strength = self.color().map_or(0., |c| parts(c).1);
                self.lights_page.last_hue = place;
                // On white it would change nothing.
                let strength = if strength == 0. { 1. } else { strength };
                next = Some(self.with_color(mix(place, strength))?);
            }
            Slide::Strength => {
                let (hue, _) = self.slider(Slide::Hue)?;
                self.lights_page.last_hue = hue;
                next = Some(self.with_color(mix(hue, place))?);
            }
            Slide::ScrollSpeed | Slide::Duration => return None,
        }
        next
    }

    /// The drawing and the mouse show it, and nothing is saved yet.
    pub(super) fn try_light(&mut self, slide: Slide, place: f32) {
        if let Some(next) = self.slid(slide, place) {
            let is_first = self.lights_page.trying.wanted.replace(next).is_none();
            if is_first {
                self.lights_page.trying.calls = 0;
                self.send_trying();
            }
        }
    }

    pub(super) fn set_light_place(&mut self, slide: Slide, place: f32) {
        let Some(next) = self.slid(slide, place) else {
            return self.stop_trying();
        };
        self.lights_page.trying.wanted = None;
        let said = match slide {
            Slide::Brightness => format!("Brightness set to {}%", next.brightness),
            Slide::Pace => {
                let seconds = next.effect.period_ms().unwrap_or(ROUND_MS) / 1000;
                format!("Speed set to {seconds} s per cycle")
            }
            _ => "Lighting color changed".into(),
        };
        if !self.set_lighting(Some(next), &said) {
            // Nothing to save, which would have ended it.
            self.stop_trying();
        }
    }

    /// The hand has gone without letting go.
    pub(super) fn stop_trying(&mut self) {
        self.lights_page.trying.wanted = None;
        if self.lights_page.trying.sent.take().is_some() {
            self.requests.push(Request::Try(None));
        }
    }

    pub fn is_trying(&self) -> bool {
        self.lights_page.trying.wanted.is_some()
    }

    /// To be called ten times a second meanwhile: more often would only be work for the mouse.
    pub fn try_again(&mut self) {
        self.lights_page.trying.calls = self.lights_page.trying.calls.saturating_add(1);
        if self.lights_page.trying.wanted != self.lights_page.trying.sent
            || self.lights_page.trying.calls >= REPEAT
        {
            self.send_trying();
        }
    }

    fn send_trying(&mut self) {
        // One at a time, so that a slow service does not get a queue of old colours.
        if self.lights_page.trying.is_asked || self.lights_page.trying.wanted.is_none() {
            return;
        }
        let mut settings = self.settings().clone();
        settings
            .change(&self.model(), &self.profile_id())
            .lighting
            .clone_from(&self.lights_page.trying.wanted);
        self.lights_page
            .trying
            .sent
            .clone_from(&self.lights_page.trying.wanted);
        (
            self.lights_page.trying.is_asked,
            self.lights_page.trying.calls,
        ) = (true, 0);
        self.requests.push(Request::Try(Some(Box::new(settings))));
    }

    /// The service has answered `Request::Try`.
    pub(super) fn tried_lights(&mut self, result: Result<(), ratonera_ipc::Error>) {
        self.lights_page.trying.is_asked = false;
        // Not again for the same one: ten times a second it would be refused too.
        if let Err(e) = result {
            self.tell(e.to_string());
        }
    }

    /// The service has answered a change, which ends a preview if it was saved.
    pub(super) fn tried_is_over(&mut self, is_saved: bool) {
        if is_saved {
            self.lights_page.trying.sent = None;
        } else {
            self.stop_trying();
        }
    }

    pub(super) fn forget_trying(&mut self) {
        self.lights_page.trying = Trying::default();
        self.lights_page.lamp = None;
    }

    /// `None` where the mouse does not tell when it lies still, or there is nothing to turn off.
    pub fn dark_after(&self) -> Vec<Line> {
        let now = self.lighting().filter(|l| l.effect != LightEffect::Off);
        let from = self.lights().and_then(|l| l.idle_off_from_s);
        let (Some(now), Some(from)) = (now, from) else {
            return vec![];
        };
        let times = dark_times(now.idle_off_s, from);
        let line = |s: u16| Line {
            name: minutes(s),
            is_now: s == effective(now.idle_off_s, from),
            ..Line::default()
        };
        times.into_iter().map(line).collect()
    }

    pub fn choose_dark_after(&mut self, i: usize) {
        let from = self.lights().and_then(|l| l.idle_off_from_s);
        let (Some(mut next), Some(from)) = (self.lighting(), from) else {
            return;
        };
        let Some(seconds) = dark_times(next.idle_off_s, from).get(i).copied() else {
            return;
        };
        next.idle_off_s = seconds;
        let said = match seconds {
            0 => "Lighting stays on until the mouse sleeps".into(),
            s => format!("Lighting turns off after {} idle", minutes(s)),
        };
        self.set_lighting(Some(next), &said);
    }

    /// Returns whether it changes anything.
    fn set_lighting(&mut self, next: Option<Lighting>, said: &str) -> bool {
        self.lights_page.trying.wanted = None;
        let color = next.as_ref().and_then(|l| color_of(&l.effect));
        if let Some(color) = color.filter(|c| *c != DARK.1) {
            self.lights_page.last_color = color;
        }
        // One light alone, on a mouse that had all of them as it liked.
        let turns_others_off = self.lights_page.lamp.is_some() && self.lighting().is_none();
        let others = turns_others_off && self.lamps().len() > 1;
        let said = match others {
            true => format!("{said}, the others are off"),
            false => said.into(),
        };
        self.change_mouse(said, |own| own.lighting = next)
    }
}

/// A shorter time counts as the shortest that the mouse can do.
fn effective(seconds: u16, from: u16) -> u16 {
    if seconds == 0 { 0 } else { seconds.max(from) }
}

/// With the one in use, wherever it comes from.
fn dark_times(now: u16, from: u16) -> Vec<u16> {
    let mut times: Vec<u16> = DARK_AFTER.into_iter().filter(|s| *s >= from).collect();
    times.push(effective(now, from));
    times.push(0);
    // "Never" is the longest.
    times.sort_unstable_by_key(|s| s.wrapping_sub(1));
    times.dedup();
    times
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_go_there_and_back() {
        for (hue, color) in [
            (0., rgb(255, 0, 0)),
            (1. / 6., rgb(255, 255, 0)),
            (1. / 3., rgb(0, 255, 0)),
            (0.5, rgb(0, 255, 255)),
            (2. / 3., rgb(0, 0, 255)),
            (5. / 6., rgb(255, 0, 255)),
        ] {
            assert_eq!(mix(hue, 1.), color, "{hue}");
            let (back, strength) = parts(color);
            assert!((back - hue).abs() < 1e-3 && strength == 1., "{color:?}");
        }
        assert_eq!(mix(0.3, 0.), rgb(255, 255, 255));
        for (_, color) in COLORS {
            assert_eq!(read(&code(color)), Some(color));
        }
    }

    #[test]
    fn a_written_colour() {
        assert_eq!(read(" 008cff "), Some(rgb(0, 0x8c, 255)));
        for wrong in [
            "", "#", "#fff", "#12345", "#1234567", "+12345", "#ä1234", "blue",
        ] {
            assert_eq!(read(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn times_are_what_the_mouse_can_do() {
        assert_eq!(dark_times(300, 60), [60, 300, 600, 1800, 0]);
        assert_eq!(dark_times(0, 400), [600, 1800, 0]);
        // Written by hand, and one that is too short for this mouse.
        assert_eq!(dark_times(120, 60), [60, 120, 300, 600, 1800, 0]);
        assert_eq!(dark_times(10, 90), [90, 300, 600, 1800, 0]);
    }
}
