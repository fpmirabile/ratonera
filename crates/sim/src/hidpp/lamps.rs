//! The lights of the simulated mouse. Behaviour and sources: agents/lights.md; what nobody knows is a
//! switch in `Unknowns`. Like the mouse, it does store a colour for good when a request says so, and
//! it says yes to an effect that it does not show.
use super::Unknowns;
use super::firmware::{BAD_FUNCTION, INVALID_ARGUMENT, NOT_ALLOWED, OUT_OF_RANGE, params};
use ratonera_model::clock::Time;
use std::collections::BTreeMap;
use std::time::Duration;

/// As read from a G502 X PLUS.
pub const RESTS_AFTER: Duration = Duration::from_secs(60);
const SLEEPS_AFTER: u16 = 300;
/// Index and id of the effects of a G502 X PLUS: disabled, static, breathe, cycle.
const EFFECTS: [u16; 4] = [0x00, 0x01, 0x0A, 0x03];
/// The list of all lights together: wave, stored animation, the one of the maker in use and at rest,
/// and the colours of 0x8081.
const TOGETHER: [u16; 5] = [0x04, 0x0C, 0x0F, 0x10, FROM_HOST];
const FROM_HOST: u16 = 0x13;
/// The power modes of the lights: full, less while the mouse lies still, and off.
const FULL: u8 = 1;
const SAVES: u8 = 2;
const DARK: u8 = 3;
/// So long after a change of its mode or profile it paints its own light. 0.02 s after the change a
/// colour was gone again, and another project sends its own after 0.7 s.
const REPAINTS_AFTER: Duration = Duration::from_millis(500);
/// The longest that an answer to letting go of the lights took.
pub const LETS_GO_IN: Duration = Duration::from_millis(510);
/// One movement is told so often (Solaar `rgb_power.py:455-463`).
const BURST: usize = 8;

/// What a person sees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Glow {
    /// What is stored in the mouse. The number changes when something is stored there.
    Own(u32),
    /// An effect of the mouse by its id, with its parameters.
    Effect(u16, [u8; 10]),
    /// Each light by its number.
    Each(BTreeMap<u8, [u8; 3]>),
    /// The mouse has switched them off by itself.
    Resting,
}

pub struct Lamps {
    unknowns: Unknowns,
    each: Vec<u8>,
    /// Zones of 0x8070; one cluster of 0x8071.
    clusters: u8,
    shows: Glow,
    /// Accepted, and not shown before the lights have full power.
    waits: Option<Glow>,
    /// Since somebody claimed them, who decides from then on.
    power: u8,
    repaints_at: Option<Time>,
    /// How often something was stored for good.
    stored: u32,
    /// Bits: 1 the lights, 2 the power.
    control: u8,
    /// Bits: 2 tell of movement, 4 of rest.
    tells: u8,
    next: BTreeMap<u8, [u8; 3]>,
    /// The last time a hand was on the mouse.
    touched: Time,
    told_rest: bool,
    /// It would be asleep if nobody held the lights.
    pub sleepy: bool,
    /// How many pictures were shown.
    pub pictures: u64,
}

type Answer = Result<[u8; 16], u8>;

impl Lamps {
    pub fn new(unknowns: Unknowns, each: Vec<u8>, clusters: u8) -> Self {
        Lamps {
            unknowns,
            each,
            clusters,
            shows: Glow::Own(0),
            waits: None,
            power: FULL,
            repaints_at: None,
            stored: 0,
            control: 0,
            tells: 0,
            next: BTreeMap::new(),
            touched: Time::ZERO,
            told_rest: false,
            sleepy: false,
            pictures: 0,
        }
    }

    pub fn is_claimed(&self) -> bool {
        self.control != 0
    }

    /// Otherwise the mouse turns them off and on by itself, also when somebody else chose the effect.
    fn holds_power(&self) -> bool {
        self.control & 2 != 0
    }

    /// `hosted`: the mouse is in host mode.
    pub fn glow(&self, now: Time, hosted: bool) -> Glow {
        let rests = now >= self.touched + RESTS_AFTER;
        let cares = !hosted || self.unknowns.rests_alone_in_host_mode;
        if rests && cares && !self.holds_power() {
            return Glow::Resting;
        }
        if !hosted && !self.unknowns.stored_shows_onboard && matches!(self.shows, Glow::Own(_)) {
            return Glow::Own(0);
        }
        self.shows.clone()
    }

    pub fn power_on(&mut self) {
        self.let_go();
        self.paint_own();
    }

    fn paint_own(&mut self) {
        self.shows = Glow::Own(self.stored);
        self.waits = None;
        self.repaints_at = None;
    }

    /// It has changed its mode or profile, or was away.
    pub fn repaints_soon(&mut self, now: Time) {
        if self.unknowns.repaints_its_own {
            self.repaints_at = Some(now + REPAINTS_AFTER);
        }
    }

    pub fn repaints_at(&self) -> Option<Time> {
        self.repaints_at
    }

    /// Also over what somebody else has set, who still holds the lights.
    pub fn repaint(&mut self) {
        self.paint_own();
    }

    fn power(&self, now: Time) -> u8 {
        let still = now.saturating_sub(self.touched);
        match still {
            _ if self.holds_power() => self.power,
            _ if still < RESTS_AFTER => FULL,
            _ if still < RESTS_AFTER + Duration::from_secs(SLEEPS_AFTER.into()) => SAVES,
            _ => DARK,
        }
    }

    pub fn doze(&mut self) {
        self.sleepy = false;
        if !self.unknowns.sleep_keeps_lights {
            self.power_on();
        }
    }

    pub fn wake(&mut self, now: Time) {
        self.touch(now);
        if !self.unknowns.sleep_keeps_lights {
            self.repaints_soon(now);
        }
    }

    pub fn load_profile(&mut self) {
        if !self.is_claimed() {
            self.shows = Glow::Own(self.stored);
        }
    }

    fn let_go(&mut self) {
        self.control = 0;
        self.tells = 0;
        self.waits = None;
        self.next.clear();
    }

    /// The hand. True for an event that tells of movement, for each of a burst.
    pub fn touch(&mut self, now: Time) -> usize {
        let rested = self.told_rest || now >= self.touched + RESTS_AFTER;
        self.touched = now;
        self.told_rest = false;
        self.sleepy = false;
        if !self.holds_power() {
            self.shows_what_waits();
        }
        if self.tells & 2 != 0 && rested {
            BURST
        } else {
            0
        }
    }

    /// When the mouse will say that it lies still.
    pub fn rest_at(&self) -> Option<Time> {
        let waits = self.tells & 4 != 0 && !self.told_rest;
        waits.then(|| self.touched + RESTS_AFTER)
    }

    pub fn rest(&mut self) {
        self.told_rest = true;
    }

    pub fn call(
        &mut self,
        feature: u16,
        function: u8,
        p: &[u8; 16],
        now: Time,
        hosted: bool,
    ) -> Answer {
        let word = |at: usize, value: u16, r: &mut [u8; 16]| {
            r[at..at + 2].copy_from_slice(&value.to_be_bytes());
        };
        let (count, together) = (EFFECTS.len() as u8, TOGETHER.len() as u8);
        let mut r = [0; 16];
        match (feature, function) {
            (0x8071, 0) => match (p[0], p[1]) {
                (0xFF, 0xFF) => {
                    r[..8].copy_from_slice(&[0xFF, 0, self.clusters, 0, 0x33, 0, 4, together]);
                }
                (0xFF, e) if e < together => {
                    r[..2].copy_from_slice(&[0xFF, e]);
                    word(2, TOGETHER[usize::from(e)], &mut r);
                }
                (c, 0xFF) if c < self.clusters => {
                    r[..5].copy_from_slice(&[c, 0xFF, 0, 1, count]);
                }
                (c, e) if c < self.clusters && e < count => {
                    r[..2].copy_from_slice(&[c, e]);
                    word(2, EFFECTS[usize::from(e)], &mut r);
                }
                _ => return Err(OUT_OF_RANGE),
            },
            (0x8070, 0) => r[0] = self.clusters,
            (0x8070, 1) if p[0] < self.clusters => r[..4].copy_from_slice(&[p[0], 0, 1, count]),
            (0x8070, 2) if p[0] < self.clusters && p[1] < count => {
                r[..2].copy_from_slice(&[p[0], p[1]]);
                word(2, EFFECTS[usize::from(p[1])], &mut r);
            }
            (0x8070, 1 | 2) => return Err(OUT_OF_RANGE),
            (0x8071, 1) => {
                self.may_change(hosted)?;
                let list = match p[0] {
                    0xFF => &TOGETHER[..],
                    c if c < self.clusters => &EFFECTS,
                    _ => return Err(OUT_OF_RANGE),
                };
                let id = *list.get(usize::from(p[1])).ok_or(OUT_OF_RANGE)?;
                self.effect(id, p, p[12] & 2 != 0, now);
                r = *p;
            }
            (0x8070, 3) => {
                self.may_change(hosted)?;
                if p[0] >= self.clusters || p[1] >= count || p[12] > 2 {
                    return Err(OUT_OF_RANGE);
                }
                self.effect(EFFECTS[usize::from(p[1])], p, p[12] != 0, now);
                r = *p;
            }
            (0x8071, 5) if p[0] == 0 => r[..3].copy_from_slice(&[0, self.control, self.tells]),
            (0x8071, 5) => {
                if p[1] == 0 {
                    self.release();
                } else {
                    self.power = self.power(now);
                    self.control = p[1];
                    self.tells = p[2];
                    // Lying still is told once, unless the mouse tells it to whoever asks.
                    let late = now >= self.touched + RESTS_AFTER;
                    self.told_rest = late && !self.unknowns.tells_rest_late;
                }
            }
            (0x8071, 7) if p[0] == 0 => {
                word(3, RESTS_AFTER.as_secs() as u16, &mut r);
                word(5, SLEEPS_AFTER, &mut r);
            }
            (0x8071, 8) if p[0] == 0 => r[1] = self.power(now),
            (0x8071, 8) if !self.holds_power() => return Err(NOT_ALLOWED),
            (0x8071, 8) => {
                self.may_change(hosted)?;
                self.power = p[1];
                if self.power == FULL {
                    self.shows_what_waits();
                }
            }
            (0x8070, 8) if p[0] == 0 => self.release(),
            (0x8070, 8) => self.control = 3,
            (0x8081, 0) => {
                // The same for every page, as the real one: it does not look at `p[2]`.
                for id in &self.each {
                    r[2 + usize::from(*id) / 8] |= 1 << (id % 8);
                }
            }
            (0x8081, 1) => {
                self.may_change(hosted)?;
                for light in p.as_chunks::<4>().0 {
                    if !self.each.contains(&light[0]) {
                        return Err(INVALID_ARGUMENT);
                    }
                    self.next.insert(light[0], [light[1], light[2], light[3]]);
                }
            }
            (0x8081, 7) => {
                self.may_change(hosted)?;
                self.store(p[0] != 0 || self.unknowns.picture_survives_power_off);
                let picture = std::mem::take(&mut self.next);
                let is_ready = matches!(self.shows, Glow::Effect(FROM_HOST, _) | Glow::Each(_));
                if is_ready || !self.unknowns.lights_need_readying {
                    self.pictures += 1;
                    let mut all = match &self.shows {
                        Glow::Each(lights) => lights.clone(),
                        _ => self.each.iter().map(|id| (*id, [0; 3])).collect(),
                    };
                    all.extend(picture);
                    self.shows = Glow::Each(all);
                }
            }
            _ => return Err(BAD_FUNCTION),
        }
        Ok(r)
    }

    /// Whether whoever has not claimed the lights gets an error is not documented; here they do.
    fn may_change(&self, hosted: bool) -> Result<(), u8> {
        let can = self.is_claimed() && (hosted || !self.unknowns.lights_need_host_mode);
        can.then_some(()).ok_or(NOT_ALLOWED)
    }

    /// The word of the maker: shown at once if the lights have the power that the request names, or
    /// else when they get it. We name full power, and so do all others.
    fn effect(&mut self, id: u16, p: &[u8; 16], stores: bool, now: Time) {
        let values = params(&p[2..12]);
        let glow = Glow::Effect(id, std::array::from_fn(|at| values[at]));
        if self.power(now) == FULL || !self.unknowns.waits_for_power {
            self.shows = glow;
            self.waits = None;
        } else {
            self.waits = Some(glow);
        }
        self.store(stores || self.unknowns.colour_survives_power_off);
    }

    fn shows_what_waits(&mut self) {
        if let Some(glow) = self.waits.take() {
            self.shows = glow;
        }
    }

    /// For good: what is stored is what the mouse shows by itself from then on.
    fn store(&mut self, stores: bool) {
        self.stored += u32::from(stores);
    }

    fn release(&mut self) {
        self.let_go();
        if !self.unknowns.release_keeps_colour {
            self.shows = Glow::Own(self.stored);
        }
    }
}
