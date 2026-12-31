//! The lights: what a mouse has, what it shows as far as we know, and the request that comes next.
//! What is asked, in which order and why is the contract in agents/lights.md.
//!
//! **The mouse plays every effect by itself.** One request starts it, so nothing runs here meanwhile.
//! Colours cannot be read back, so what the mouse accepted since it connected counts as shown.
//! Lights come after everything else and nothing depends on them: whatever goes wrong here ends
//! here.
//!
//! Three requests can store something in the mouse for good, each with a byte of its own that says
//! whether they do. Here they are written only with the value for "not stored", and `guard` refuses
//! every other one.
use super::feature as f;
use super::link::{Call, PING_AFTER_LIGHTS};
use super::message::Params;
use ratonera_model::clock::Time;
use ratonera_model::{LightEffect, LightKind, Lighting, Lights, MouseId, Rgb, device};
use std::collections::BTreeMap;
use std::time::Duration;

/// What a mouse is offered. Each of the three requests has a byte of its own for "not stored"
/// (below), so what is known of one says nothing about the others. If it were wrong, every change of
/// the profile would overwrite the colours that somebody stored in the mouse.
///
/// The evidence is in agents/lights.md, sections 8 and 9.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Proven {
    /// 0x8071 function 1. A test of ours on a real mouse: a fixed colour was gone after switching it
    /// off and on, in two runs. The other effects are the same request with the same byte, and it is
    /// the only value that the program of the maker sends.
    pub effects: bool,
    /// 0x8081 function 7, a colour for each light. No test of ours: three independent projects saw the
    /// mouse's own light come back afterwards. One of them sent it even with the byte for storing, and
    /// the memory of the mouse was the same as before.
    pub pictures: bool,
    /// 0x8070 function 3, on older mice. Nobody has tried it with this program, and its byte means the
    /// opposite of the one of 0x8071.
    pub zones: bool,
}

/// For the mice in `REVIEWED`.
const PROVEN: Proven = Proven {
    effects: true,
    pictures: true,
    zones: false,
};
/// The device files that come with the program and whose lights somebody has looked at: all the evidence is
/// from this one mouse. Of any other there is only the document of the maker, so a new line here needs a
/// review of its own.
const REVIEWED: [&str; 1] = ["g502-x-plus"];
const NOTHING: Proven = Proven {
    effects: false,
    pictures: false,
    zones: false,
};
/// A simulated mouse has nothing to lose.
pub const SIMULATED: Proven = Proven {
    effects: true,
    pictures: true,
    zones: true,
};

impl Proven {
    /// By what the mouse says it is. A file of the person's own can have any name, and be for any mouse.
    pub fn of(mouse: &MouseId) -> Proven {
        let model = device::find(mouse);
        match model.is_some_and(|model| REVIEWED.contains(&model.id.as_str())) {
            true => PROVEN,
            false => NOTHING,
        }
    }

    pub fn effects_of(self, maker: Maker) -> bool {
        match maker {
            Maker::Rgb => self.effects,
            Maker::Zones => self.zones,
        }
    }
}

/// Byte 12 of 0x8071 function 1: bit 0 is the memory that forgets, bit 1 the one that does not.
pub const RGB_NOT_STORED: u8 = 1;
/// Byte 12 of 0x8070 function 3: the other way round, 1 and 2 store.
pub const ZONES_NOT_STORED: u8 = 0;
/// Byte 0 of 0x8081 function 7: 1 stores.
pub const FRAME_NOT_STORED: u8 = 0;

/// 0x8071 function 5: who drives the lights, and which event the mouse sends.
pub const CLAIM: [u8; 3] = [1, 3, TELL_REST];
pub const RELEASE: [u8; 3] = [1, 0, 0];
const TELL_MOVEMENT: u8 = 2;
const TELL_REST: u8 = 4;

/// 0x8071 function 8. In any other power mode the mouse accepts an effect and does not show it.
pub const FULL_POWER: [u8; 2] = [1, FULL];
const FULL: u8 = 1;

/// The same numbers in 0x8070 and 0x8071. Source: Solaar `hidpp20.py:1217-1266`.
const DISABLED: u16 = 0x00;
const STATIC: u16 = 0x01;
const CYCLE: u16 = 0x03;
const BREATHE: u16 = 0x0A;
/// Only in the list that belongs to all lights together.
const WAVE: u16 = 0x04;
const SIGNATURE: u16 = 0x0F;
/// Not an effect to look at: with it on, the mouse shows the colours of 0x8081.
const FROM_HOST: u16 = 0x13;

/// The two directions of a wave that the program of the maker offers for this mouse.
const HORIZONTAL: u8 = 1;
const OTHER_WAY: u8 = 6;
/// In a fixed colour: change to it at once.
const NO_RAMP: u8 = 2;
/// How long one picture of `SIGNATURE` stays, as the maker has it.
const SIGNATURE_MS: u16 = 32;

/// All lights together. They have a list of effects of their own.
const TOGETHER: u8 = 0xFF;
/// More than any mouse has, so that a strange answer cannot keep us asking.
const MOST_CLUSTERS: u8 = 8;
const MOST_EFFECTS: u8 = 32;

/// So long after we took the lights they are sent once more: a mouse that has just changed its mode or
/// its profile, or woken up, paints its own light over what came early.
const SETTLED: Duration = Duration::from_secs(1);
/// If the mouse has not gone to sleep so long after it could have, it may be our claim that keeps it
/// awake.
const LATE_FOR_SLEEP: Duration = Duration::from_secs(60);
/// For a mouse that does not say when it goes to sleep. A G502 X PLUS says the same.
const USUAL_SLEEP: Duration = Duration::from_secs(300);
/// Without a click and without the word that it lies still, we ask after this time whether it moves.
/// For a mouse that already lay still when we began, and may not say so again.
const NO_SIGN: Duration = Duration::from_secs(600);
/// Before a request that failed in passing is tried again.
const AGAIN: Duration = Duration::from_secs(1);
const TRIES: u8 = 3;

/// The feature that has the ready-made effects; a mouse has one of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Maker {
    /// 0x8071
    Rgb,
    /// 0x8070
    Zones,
}

/// Where the mouse keeps each effect, by its id.
type Effects = BTreeMap<u16, u8>;

/// Lights that change together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cluster {
    number: u8,
    /// It says that it could keep an effect for good. Of the older feature nobody knows where it says so.
    can_store: bool,
    effects: Effects,
}

/// What a mouse has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leds {
    maker: Maker,
    clusters: Vec<Cluster>,
    /// 0x8071: those that all lights play together.
    together: Effects,
    /// 0x8081: the lights that can have a colour of their own.
    each: Vec<u8>,
    /// How long the mouse lies still until it says so, and until it sleeps.
    rest: Option<(Duration, Duration)>,
}

impl Maker {
    pub const ALL: [Maker; 2] = [Maker::Rgb, Maker::Zones];

    pub fn feature(self) -> u16 {
        match self {
            Maker::Rgb => f::RGB,
            Maker::Zones => f::LED_ZONES,
        }
    }

    pub fn release(self) -> Call {
        match self {
            Maker::Rgb => Call::new(f::RGB, 5, &RELEASE),
            Maker::Zones => Call::new(f::LED_ZONES, 8, &[0, 0]),
        }
    }

    pub fn claim(self) -> Call {
        match self {
            Maker::Rgb => Call::new(f::RGB, 5, &CLAIM),
            Maker::Zones => Call::new(f::LED_ZONES, 8, &[1, 1]),
        }
    }

    fn show(self, cluster: u8, effect: u8, params: [u8; 10]) -> Call {
        let (feature, function, stored) = match self {
            Maker::Rgb => (f::RGB, 1, RGB_NOT_STORED),
            Maker::Zones => (f::LED_ZONES, 3, ZONES_NOT_STORED),
        };
        let start = [&[cluster, effect][..], &params, &[stored]].concat();
        Call::new(feature, function, &start)
    }

    /// Asks with `ask` what there is: the clusters, and the effects of all lights together. `None` from
    /// it: the mouse does not say.
    fn effects<E>(
        self,
        ask: &mut impl FnMut(Call) -> Result<Option<Params>, E>,
    ) -> Result<Option<(Vec<Cluster>, Effects)>, E> {
        // Both count the same things, at other places.
        let (whole, count_at) = match self {
            Maker::Rgb => (&[TOGETHER, 0xFF][..], 2),
            Maker::Zones => (&[][..], 0),
        };
        let Some(reply) = ask(Call::new(self.feature(), 0, whole))? else {
            return Ok(None);
        };
        let together = match self {
            Maker::Rgb => self.list(TOGETHER, reply[7], ask)?,
            Maker::Zones => Effects::new(),
        };
        let mut clusters = vec![];
        for number in 0..reply[count_at].min(MOST_CLUSTERS) {
            let (one, count_at) = match self {
                Maker::Rgb => (Call::new(f::RGB, 0, &[number, 0xFF]), 4),
                Maker::Zones => (Call::new(f::LED_ZONES, 1, &[number]), 3),
            };
            let Some(reply) = ask(one)? else { continue };
            let effects = self.list(number, reply[count_at], ask)?;
            clusters.push(Cluster {
                number,
                can_store: self == Maker::Rgb && reply[6] != 0,
                effects,
            });
        }
        Ok(Some((clusters, together)))
    }

    /// The effects of one cluster by their id. A request takes the place in this list, which is another
    /// one on other mice.
    fn list<E>(
        self,
        cluster: u8,
        count: u8,
        ask: &mut impl FnMut(Call) -> Result<Option<Params>, E>,
    ) -> Result<Effects, E> {
        let function = match self {
            Maker::Rgb => 0,
            Maker::Zones => 2,
        };
        let mut effects = Effects::new();
        for index in 0..count.min(MOST_EFFECTS) {
            let call = Call::new(self.feature(), function, &[cluster, index]);
            if let Some(r) = ask(call)? {
                let id = u16::from_be_bytes([r[2], r[3]]);
                effects.entry(id).or_insert(index);
            }
        }
        Ok(effects)
    }
}

impl Leds {
    /// Asks with `ask` what the mouse has. `None` from it: the mouse does not say.
    pub fn find<E>(
        mut ask: impl FnMut(Call) -> Result<Option<Params>, E>,
    ) -> Result<Option<Leds>, E> {
        for maker in Maker::ALL {
            let Some((clusters, together)) = maker.effects(&mut ask)? else {
                continue;
            };
            let mut leds = Leds {
                maker,
                clusters,
                together,
                each: vec![],
                rest: None,
            };
            if maker == Maker::Rgb {
                let mut first = None;
                for page in 0..3u8 {
                    let Some(bits) = ask(Call::new(f::PER_LED, 0, &[0, 0, page]))? else {
                        break;
                    };
                    // The G502 X PLUS gives its first page for every one. A colour for a light that it
                    // does not have would have the whole request refused.
                    if first == Some(bits) {
                        break;
                    }
                    leds.each.extend(numbers(page, &bits));
                    first.get_or_insert(bits);
                }
                let reply = ask(Call::new(f::RGB, 7, &[]))?;
                leds.rest = reply.and_then(|r| {
                    let seconds = |at| u64::from(u16::from_be_bytes([r[at], r[at + 1]]));
                    let (rest, sleep) = (seconds(3), seconds(5));
                    let known = rest > 0 && u16::try_from(rest).is_ok();
                    known.then(|| (Duration::from_secs(rest), Duration::from_secs(sleep)))
                });
            }
            return Ok(Some(leds));
        }
        Ok(None)
    }

    /// In this order from now on, and then those that are not in it.
    pub fn sort(&mut self, order: &[u8]) {
        let place = |id: &u8| order.iter().position(|o| o == id).unwrap_or(order.len());
        self.each.sort_by_key(place);
    }

    /// Without what this mouse may keep for good. `None` if nothing is left.
    pub fn only(mut self, proven: Proven) -> Option<Self> {
        if !proven.pictures {
            self.each.clear();
        }
        proven.effects_of(self.maker).then_some(self)
    }

    /// What was seen to be forgotten was seen on a mouse that says it cannot keep it.
    pub fn can_store(&self) -> bool {
        self.clusters.iter().any(|c| c.can_store)
    }

    /// `None` for a mouse in which we find nothing to set.
    pub fn offer(&self) -> Option<Lights> {
        let all = |id| {
            let has = |c: &Cluster| c.effects.contains_key(&id);
            !self.clusters.is_empty() && self.clusters.iter().all(has)
        };
        if !all(STATIC) {
            return None;
        }
        let together = |id| self.together.contains_key(&id);
        let effects = [
            // Black is off too.
            (LightKind::Off, true),
            (LightKind::Static, true),
            (LightKind::Breathing, all(BREATHE)),
            (LightKind::Cycle, all(CYCLE)),
            (LightKind::Wave, together(WAVE)),
            (LightKind::Signature, together(SIGNATURE)),
            (LightKind::PerLed, self.has_pictures()),
        ];
        let effects = { effects.into_iter() }.filter_map(|(kind, can)| can.then_some(kind));
        Some(Lights {
            effects: effects.collect(),
            each: self.each.clone(),
            idle_off_from_s: self.rest.map(|(rest, _)| rest.as_secs() as u16),
        })
    }

    fn has_pictures(&self) -> bool {
        !self.each.is_empty() && self.together.contains_key(&FROM_HOST)
    }

    /// The requests that make the mouse show this, in their order. `anew`: it may show anything now,
    /// and not only another `Picture::Each`.
    pub fn calls(&self, picture: &Picture, anew: bool) -> Vec<Call> {
        match picture {
            Picture::Effect(effect, brightness) => self.effect(effect, *brightness),
            Picture::Each(colors) if self.has_pictures() => {
                let index = self.together[&FROM_HOST];
                let prepare = anew.then(|| self.maker.show(TOGETHER, index, [0; 10]));
                prepare.into_iter().chain(self.frame(colors)).collect()
            }
            Picture::Each(_) => self.effect(&LightEffect::Off, 0),
        }
    }

    /// Ten parameters for each effect: agents/lights.md, section 4.
    fn effect(&self, effect: &LightEffect, brightness: u8) -> Vec<Call> {
        let of_all = |id, params: [u8; 10]| match self.together.get(&id) {
            Some(index) => vec![self.maker.show(TOGETHER, *index, params)],
            // Nobody offers it on such a mouse.
            None => self.effect(&LightEffect::Off, 0),
        };
        match *effect {
            LightEffect::Off | LightEffect::PerLed { .. } => self.on_each(DISABLED, [0; 10]),
            LightEffect::Static { color } => {
                let Rgb { r, g, b } = scaled(color, brightness);
                // Of the older feature nobody has seen this byte.
                let ramp = match self.maker {
                    Maker::Rgb => NO_RAMP,
                    Maker::Zones => 0,
                };
                self.on_each(STATIC, [r, g, b, ramp, 0, 0, 0, 0, 0, 0])
            }
            LightEffect::Breathing { color, period_ms } => {
                let Rgb { r, g, b } = color;
                let [high, low] = period_ms.to_be_bytes();
                self.on_each(BREATHE, [r, g, b, high, low, 0, brightness, 0, 0, 0])
            }
            LightEffect::Cycle { period_ms } => {
                let [high, low] = period_ms.to_be_bytes();
                self.on_each(CYCLE, [0, 0, 0, 0, 0, high, low, brightness, 0, 0])
            }
            LightEffect::Wave { period_ms, reverse } => {
                let [high, low] = period_ms.to_be_bytes();
                let way = if reverse { OTHER_WAY } else { HORIZONTAL };
                // The two halves of the time are not side by side.
                of_all(WAVE, [0, 0, 0, 0, 0, 0, low, way, brightness, high])
            }
            LightEffect::Signature => {
                let [high, low] = SIGNATURE_MS.to_be_bytes();
                of_all(SIGNATURE, [0, 0, 0, 0, 0, high, low, brightness, 0, 0])
            }
        }
    }

    /// One request for each cluster. One that cannot be switched off gets black instead.
    fn on_each(&self, id: u16, params: [u8; 10]) -> Vec<Call> {
        let show = |c: &Cluster| match (c.effects.get(&id), c.effects.get(&STATIC)) {
            (Some(index), _) => self.maker.show(c.number, *index, params),
            (None, black) => { self.maker }.show(c.number, black.copied().unwrap_or(0), [0; 10]),
        };
        self.clusters.iter().map(show).collect()
    }

    fn frame(&self, colors: &[Rgb]) -> Vec<Call> {
        let lights: Vec<_> = { self.each.iter().zip(colors) }
            .map(|(id, c)| [*id, c.r, c.g, c.b])
            .collect();
        let part = |lights: &[[u8; 4]]| {
            // An empty place would be a light with the number 0.
            let last = lights[lights.len() - 1];
            let four = [0, 1, 2, 3].map(|at| lights.get(at).copied().unwrap_or(last));
            Call::new(f::PER_LED, 1, four.as_flattened())
        };
        let show = Call::new(f::PER_LED, 7, &[FRAME_NOT_STORED]);
        lights.chunks(4).map(part).chain([show]).collect()
    }
}

/// The lights in one page of 0x8081 function 0.
fn numbers(page: u8, reply: &Params) -> Vec<u8> {
    let first = usize::from(page) * 14 * 8;
    let bits = { reply[2..].iter() }.flat_map(|byte| (0..8).map(move |bit| byte >> bit & 1 == 1));
    let on = bits.enumerate().filter(|(_, on)| *on);
    // 0 and 255 are no lights. Source: Solaar `settings_templates.py:4013-4176`.
    { on.filter_map(|(at, _)| u8::try_from(first + at).ok()) }
        .filter(|id| (1..=254).contains(id))
        .collect()
}

fn scaled(color: Rgb, brightness: u8) -> Rgb {
    let scale = |c: u8| (u16::from(c) * u16::from(brightness.min(100)) / 100) as u8;
    Rgb {
        r: scale(color.r),
        g: scale(color.g),
        b: scale(color.b),
    }
}

/// What the lights look like.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Picture {
    /// With its brightness. The mouse draws it.
    Effect(LightEffect, u8),
    /// One colour for each of `Leds::each`.
    Each(Vec<Rgb>),
}

/// One request about the lights.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LightStep {
    Claim,
    /// After it: whether the mouse would show an effect now.
    ReadPower,
    FullPower,
    Release,
    /// While the hand is on the mouse, its rest is news; while it lies still, movement is.
    Tell {
        rest: bool,
    },
    Show(Sending),
}

/// One of the requests for a picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sending {
    picture: Picture,
    /// See `Leds::calls`.
    anew: bool,
    part: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Claim {
    No,
    TellsRest,
    TellsMovement,
}

/// What we want, and from what else it depends.
#[derive(Clone, Copy)]
pub struct Wish<'a> {
    pub leds: &'a Leds,
    /// `None`: the mouse's own lights.
    pub lighting: Option<&'a Lighting>,
    /// Some connection of ours may have claimed them since the mouse was last its own.
    pub claimed_before: bool,
}

/// What the mouse shows as far as we know. Starts again with every connection.
#[derive(Debug, Default)]
pub struct Shown {
    /// `None`: nobody knows.
    claim: Option<Claim>,
    /// Of the lights, since we took them. `None`: not asked yet.
    power: Option<u8>,
    /// `None` also while only a part of it was sent.
    picture: Option<Picture>,
    /// The next request for the next one.
    drawing: Option<Sending>,
    /// The last picture had a colour for each light.
    prepared: bool,
    /// When the picture is sent once more: `SETTLED`.
    again_at: Option<Time>,
    /// Since when it lies still, as the mouse said.
    still_since: Option<Time>,
    /// The last time something moved it, or that we began.
    sign: Time,
    refused: Option<Lighting>,
    /// `refused` was not refused by the mouse, but left to another program.
    yielded: bool,
    tries: u8,
    hold_until: Time,
    /// The mouse may be busy with a release whose answer nobody waits for. A claim that comes before it
    /// is done could end with it.
    lets_go_until: Time,
}

impl Shown {
    /// `None` when there is nothing to do; `next_look` says when that may change.
    pub fn next(&self, wish: &Wish, now: Time) -> Option<LightStep> {
        if now < self.quiet_until() {
            return None;
        }
        let Some(picture) = self.goal(wish, now) else {
            let ours = match self.claim {
                Some(claim) => claim != Claim::No,
                None => wish.claimed_before,
            };
            return ours.then_some(LightStep::Release);
        };
        let claim = match self.claim {
            None | Some(Claim::No) => return Some(LightStep::Claim),
            Some(claim) => claim,
        };
        if wish.leds.maker == Maker::Rgb {
            match self.power {
                None => return Some(LightStep::ReadPower),
                Some(FULL) => {}
                Some(_) => return Some(LightStep::FullPower),
            }
            let rests = self.lies_since(wish, now).is_some();
            if rests != (claim == Claim::TellsMovement) {
                return Some(LightStep::Tell { rest: !rests });
            }
        }
        if let Some(sending) = self.drawing.as_ref().filter(|s| s.picture == picture) {
            return Some(LightStep::Show(sending.clone()));
        }
        let is_painted_over = self.is_painted_over(now);
        let is_shown = self.picture.as_ref() == Some(&picture) && !is_painted_over;
        let next = Sending {
            picture,
            anew: is_painted_over || !self.prepared,
            part: 0,
        };
        (!is_shown).then_some(LightStep::Show(next))
    }

    /// By the mouse itself, or perhaps so: `SETTLED`.
    fn is_painted_over(&self, now: Time) -> bool {
        self.again_at.is_some_and(|at| now >= at)
    }

    /// The next moment at which `next` may say something new by itself.
    pub fn next_look(&self, wish: &Wish, now: Time) -> Option<Time> {
        if now < self.quiet_until() {
            return Some(self.quiet_until());
        }
        let wanted = self.wanted(wish)?;
        let mut moments: Vec<_> = self.again_at.into_iter().collect();
        if let Some(since) = self.lies_since(wish, now) {
            moments.extend(dark_at(wish, wanted, since));
            moments.extend(lets_go_at(wish, wanted, since));
        } else if wish.leds.maker == Maker::Rgb {
            moments.push(self.sign + NO_SIGN);
        }
        moments.into_iter().filter(|at| *at > now).min()
    }

    fn quiet_until(&self) -> Time {
        self.hold_until.max(self.lets_go_until)
    }

    /// We have let go of them while the mouse lies still, and nothing that we asked for tells when it is
    /// used again.
    pub fn waits_for_a_hand(&self, wish: &Wish, now: Time) -> bool {
        let is_wanted = self.wanted(wish).is_some() && self.goal(wish, now).is_none();
        self.claim == Some(Claim::No) && is_wanted
    }

    fn wanted<'a>(&self, wish: &Wish<'a>) -> Option<&'a Lighting> {
        wish.lighting.filter(|l| self.refused.as_ref() != Some(*l))
    }

    fn lies_since(&self, wish: &Wish, now: Time) -> Option<Time> {
        let silent = self.sign + NO_SIGN;
        let can_tell = wish.leds.maker == Maker::Rgb && self.claim.is_some();
        self.still_since
            .or_else(|| (can_tell && now >= silent).then_some(silent))
    }

    /// What should be seen now. `None`: the mouse's own.
    fn goal(&self, wish: &Wish, now: Time) -> Option<Picture> {
        let wanted = self.wanted(wish)?;
        let off = Picture::Effect(LightEffect::Off, 0);
        if let Some(since) = self.lies_since(wish, now) {
            if lets_go_at(wish, wanted, since).is_some_and(|at| now >= at) {
                return None;
            }
            if dark_at(wish, wanted, since).is_some_and(|at| now >= at) {
                return Some(off);
            }
        }
        Some(match &wanted.effect {
            // To the mouse 0 means its usual brightness, which is all of it.
            _ if wanted.brightness == 0 => off,
            LightEffect::Off => off,
            LightEffect::PerLed { colors } => {
                let colors = colors.iter().map(|c| scaled(*c, wanted.brightness));
                Picture::Each(colors.collect())
            }
            effect => Picture::Effect(effect.clone(), wanted.brightness),
        })
    }

    // ---- What happened ----

    /// It may have forgotten everything.
    pub fn doubt(&mut self) {
        *self = Shown {
            refused: self.refused.take(),
            yielded: self.yielded,
            tries: self.tries,
            hold_until: self.hold_until,
            lets_go_until: self.lets_go_until,
            ..Shown::default()
        };
    }

    /// The mouse went away. What it refused is asked again when it is back, but what was left to another
    /// program stays with it.
    pub fn went_away(&mut self) {
        *self = Shown {
            refused: self.refused.take().filter(|_| self.yielded),
            yielded: self.yielded,
            ..Shown::default()
        };
    }

    /// Nobody waits for the answer to a release that was sent. It is sent again later.
    pub fn abandoned(&mut self, wish: &Wish, now: Time) {
        self.still_since = self.lies_since(wish, now);
        self.let_go();
        self.claim = None;
        self.lets_go_until = now + PING_AFTER_LIGHTS;
    }

    /// Something else is wanted: what the mouse refused before says nothing about it.
    pub fn changed(&mut self, now: Time) {
        self.sign = now;
        // Shown for a while also when the mouse lies still: somebody is choosing.
        let still_told = self.claim == Some(Claim::TellsMovement);
        self.still_since = self.still_since.filter(|_| still_told).map(|_| now);
        self.drawing = None;
        self.tries = 0;
        self.hold_until = Time::ZERO;
    }

    /// The mouse says so. That need not be a hand.
    pub fn moved(&mut self, now: Time) {
        self.sign = now;
        self.still_since = None;
    }

    /// The mouse says that it has been lying still for the time that it always waits.
    pub fn rests(&mut self, wish: &Wish, now: Time) {
        let waited = wish.leds.rest.map_or(Duration::ZERO, |(rest, _)| rest);
        self.still_since.get_or_insert(now.saturating_sub(waited));
    }

    /// Whether it is about lights that are ours now.
    pub fn is_claimed(&self) -> bool {
        self.claim.is_some_and(|claim| claim != Claim::No)
    }

    /// The mouse has accepted this, and answered `reply`.
    pub fn done(&mut self, step: LightStep, reply: &Params, wish: &Wish, now: Time) {
        match step {
            LightStep::Claim => {
                self.let_go();
                if std::mem::take(&mut self.yielded) {
                    // Somebody has chosen since, so nothing is left to others any more.
                    self.refused = None;
                }
                self.claim = Some(Claim::TellsRest);
                self.again_at = Some(now + SETTLED);
                self.sign = now;
                self.still_since = None;
            }
            LightStep::ReadPower => self.power = Some(reply[1]),
            LightStep::FullPower => self.power = Some(FULL),
            LightStep::Release => self.let_go(),
            LightStep::Tell { rest } => self.tells(rest),
            LightStep::Show(sending) => {
                // The first of them: what is only the rest of an older picture repeats nothing.
                if sending.part == 0 && sending.anew && self.is_painted_over(now) {
                    self.again_at = None;
                }
                let part = sending.part + 1;
                if part < wish.leds.calls(&sending.picture, sending.anew).len() {
                    self.picture = None;
                    self.drawing = Some(Sending { part, ..sending });
                    return;
                }
                self.drawing = None;
                self.prepared = matches!(sending.picture, Picture::Each(_));
                self.picture = Some(sending.picture);
                self.tries = 0;
            }
        }
    }

    /// The lights are not ours.
    fn let_go(&mut self) {
        self.claim = Some(Claim::No);
        self.power = None;
        self.again_at = None;
        self.nothing_is_shown();
    }

    fn nothing_is_shown(&mut self) {
        self.picture = None;
        self.drawing = None;
        self.prepared = false;
    }

    fn tells(&mut self, rest: bool) {
        // They may have been left to another program while the answer was on its way.
        if !self.is_claimed() {
            return;
        }
        self.claim = Some(match rest {
            true => Claim::TellsRest,
            false => Claim::TellsMovement,
        });
    }

    /// `passing`: it says nothing about whether the mouse would take it. Returns true when we stop
    /// trying, which has to be said.
    pub fn failed(&mut self, step: &LightStep, wish: &Wish, passing: bool, now: Time) -> bool {
        if passing && self.tries < TRIES {
            self.tries += 1;
            self.hold_until = now + AGAIN;
            if matches!(step, LightStep::Show(_)) {
                // Its answer may be all that got lost.
                self.nothing_is_shown();
            }
            return false;
        }
        self.tries = 0;
        match step {
            // `hand_back` tries again, and says it if that fails too.
            LightStep::Release => self.let_go(),
            LightStep::Tell { rest } => self.tells(*rest),
            // The effect may be seen all the same.
            LightStep::ReadPower | LightStep::FullPower => self.power = Some(FULL),
            LightStep::Claim | LightStep::Show(_) => {
                self.nothing_is_shown();
                self.refused = wish.lighting.cloned();
                self.yielded = false;
                return true;
            }
        }
        false
    }

    /// Another program drives them now. Two that draw at once would only flicker.
    pub fn yielded(&mut self, wish: &Wish) {
        self.let_go();
        self.refused = wish.lighting.cloned();
        self.yielded = true;
    }
}

impl LightStep {
    pub fn call(&self, leds: &Leds) -> Option<Call> {
        match self {
            LightStep::Claim => Some(leds.maker.claim()),
            LightStep::ReadPower => Some(read_power()),
            LightStep::FullPower => Some(full_power()),
            LightStep::Release => Some(leds.maker.release()),
            LightStep::Tell { rest } => {
                let what = if *rest { TELL_REST } else { TELL_MOVEMENT };
                Some(Call::new(f::RGB, 5, &[1, 3, what]))
            }
            LightStep::Show(s) => leds.calls(&s.picture, s.anew).get(s.part).copied(),
        }
    }
}

fn read_power() -> Call {
    Call::new(f::RGB, 8, &[])
}

/// On a mouse whose lights are claimed. This is their power now, and nothing that it keeps.
fn full_power() -> Call {
    Call::new(f::RGB, 8, &FULL_POWER)
}

/// `None`: they stay on.
fn dark_at(wish: &Wish, wanted: &Lighting, since: Time) -> Option<Time> {
    let (earliest, _) = wish.leds.rest?;
    let off = Duration::from_secs(wanted.idle_off_s.into());
    (wanted.idle_off_s > 0).then(|| since + off.max(earliest))
}

/// When we let go of the lights, in case it is that what keeps the mouse awake. Not before they are
/// dark, and `None` for somebody who wants them on for as long as the mouse is.
fn lets_go_at(wish: &Wish, wanted: &Lighting, since: Time) -> Option<Time> {
    let sleep = wish.leds.rest.map(|(_, sleep)| sleep);
    let sleep = sleep.filter(|s| !s.is_zero()).unwrap_or(USUAL_SLEEP);
    let off = Duration::from_secs(wanted.idle_off_s.into());
    (wanted.idle_off_s > 0).then(|| since + off.max(sleep) + LATE_FOR_SLEEP)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hidpp::Transport;
    use crate::hidpp::guard::{Guard, Level};
    use proptest::prelude::*;
    use ratonera_model::DeviceSpec;

    struct Nothing;
    impl Transport for Nothing {
        fn send(&mut self, _: &[u8]) -> crate::Result<()> {
            panic!("nothing is sent here")
        }
        fn recv(&mut self, _: Time) -> crate::Result<Option<Vec<u8>>> {
            Ok(None)
        }
    }

    /// As a G502 X PLUS answers.
    fn ours() -> Leds {
        let effects = [(DISABLED, 0), (STATIC, 1), (BREATHE, 2), (CYCLE, 3)];
        Leds {
            maker: Maker::Rgb,
            clusters: vec![Cluster {
                number: 0,
                can_store: false,
                effects: effects.into(),
            }],
            together: [
                (WAVE, 0),
                (0x0C, 1),
                (SIGNATURE, 2),
                (0x10, 3),
                (FROM_HOST, 4),
            ]
            .into(),
            each: (1..=8).collect(),
            rest: Some((Duration::from_secs(60), Duration::from_secs(300))),
        }
    }

    fn params(call: &Call) -> (u16, u8, Vec<u8>) {
        (call.feature, call.function, call.params.to_vec())
    }

    #[test]
    fn requests_byte_by_byte() {
        let leds = ours();
        let color = Rgb {
            r: 255,
            g: 100,
            b: 1,
        };
        let one = |effect| {
            let calls = leds.calls(&Picture::Effect(effect, 50), true);
            assert_eq!(calls.len(), 1);
            params(&calls[0])
        };
        let full = |start: &[u8], end: &[u8]| {
            let mut p = start.to_vec();
            p.resize(12, 0);
            p.extend(end);
            p.resize(16, 0);
            p
        };
        let still = full(&[0, 1, 127, 50, 0, 2], &[1]);
        assert_eq!(one(LightEffect::Static { color }), (0x8071, 1, still));
        assert_eq!(one(LightEffect::Off), (0x8071, 1, full(&[0, 0], &[1])));
        let breathes = full(&[0, 2, 255, 100, 1, 0x0B, 0xB8, 0, 50], &[1]);
        let period_ms = 3000;
        let effect = LightEffect::Breathing { color, period_ms };
        assert_eq!(one(effect), (0x8071, 1, breathes));
        let cycles = full(&[0, 3, 0, 0, 0, 0, 0, 0x0B, 0xB8, 50], &[1]);
        assert_eq!(one(LightEffect::Cycle { period_ms }), (0x8071, 1, cycles));
        // As the program of the maker was recorded: 5000 ms are 13 88, and stand apart.
        for (reverse, way) in [(false, 1), (true, 6)] {
            let period_ms = 5000;
            let wave = [0xFF, 0, 0, 0, 0, 0, 0, 0, 0x88, way, 50, 0x13, 1, 0, 0, 0];
            let sent = one(LightEffect::Wave { period_ms, reverse });
            assert_eq!(sent, (0x8071, 1, wave.into()));
        }
        let animation = [0xFF, 2, 0, 0, 0, 0, 0, 0, 32, 50, 0, 0, 1, 0, 0, 0];
        assert_eq!(one(LightEffect::Signature), (0x8071, 1, animation.into()));
        // Before any of them.
        let start = |call: Call| (call.feature, call.function, call.params[..4].to_vec());
        assert_eq!(start(leds.maker.claim()), (0x8071, 5, vec![1, 3, 4, 0]));
        assert_eq!(start(read_power()), (0x8071, 8, vec![0; 4]));
        assert_eq!(start(full_power()), (0x8071, 8, vec![1, 1, 0, 0]));
        assert_eq!(start(leds.maker.release()), (0x8071, 5, vec![1, 0, 0, 0]));

        let zones = Leds {
            maker: Maker::Zones,
            together: BTreeMap::new(),
            ..leds.clone()
        };
        let still = Picture::Effect(LightEffect::Static { color }, 100);
        let sent = params(&zones.calls(&still, true)[0]);
        assert_eq!(sent, (0x8070, 3, full(&[0, 1, 255, 100, 1], &[0])));

        // Eight lights are two requests and the one that shows them.
        let each = Picture::Each((1..=8).map(|n| Rgb { r: n, g: 0, b: 9 }).collect());
        let calls = leds.calls(&each, false);
        assert_eq!(calls.len(), 3);
        let four = |n: u8| (n..n + 4).flat_map(|n| [n, n, 0, 9]).collect::<Vec<u8>>();
        assert_eq!(params(&calls[0]), (0x8081, 1, four(1)));
        assert_eq!(params(&calls[1]), (0x8081, 1, four(5)));
        assert_eq!(params(&calls[2]), (0x8081, 7, vec![0; 16]));
        // The first time the mouse has to be told that colours will come.
        let first = leds.calls(&each, true);
        assert_eq!(params(&first[0]), (0x8071, 1, full(&[0xFF, 4], &[1])));
        assert_eq!(first[1..], calls);
    }

    /// The place of an effect is asked, and never taken for its number or for how many there are.
    #[test]
    fn another_mouse_has_other_lists() {
        let mut leds = ours();
        leds.together = [(FROM_HOST, 1), (WAVE, 6)].into();
        let place = |effect| leds.calls(&effect, true)[0].params[..2].to_vec();
        let (period_ms, reverse) = (2000, false);
        let wave = LightEffect::Wave { period_ms, reverse };
        assert_eq!(place(Picture::Effect(wave.clone(), 9)), [0xFF, 6]);
        assert_eq!(place(Picture::Each(vec![Rgb::default(); 8])), [0xFF, 1]);
        // What it lacks is not offered, and would be dark: never another effect by chance.
        assert_eq!(place(Picture::Effect(LightEffect::Signature, 9)), [0, 0]);
        let kinds = leds.offer().unwrap().effects;
        assert!(kinds.contains(&LightKind::Wave) && !kinds.contains(&LightKind::Signature));
        leds.together.clear();
        let kinds = leds.offer().unwrap().effects;
        assert!(!kinds.contains(&LightKind::Wave) && !kinds.contains(&LightKind::PerLed));
        for picture in [
            Picture::Effect(wave, 9),
            Picture::Each(vec![Rgb::default(); 8]),
        ] {
            let calls = leds.calls(&picture, true);
            assert_eq!(calls.len(), 1);
            assert_eq!(calls[0].params[..2], [0, 0]);
        }
    }

    /// In the order of the device file, and one that it does not name comes last.
    #[test]
    fn the_order_of_the_lights() {
        let mut leds = ours();
        leds.sort(&[3, 4, 8, 7, 9, 6, 5, 2]);
        assert_eq!(leds.offer().unwrap().each, [3, 4, 8, 7, 6, 5, 2, 1]);
        let colors = (1..=8).map(|r| Rgb { r, g: 0, b: 0 }).collect();
        let calls = leds.calls(&Picture::Each(colors), false);
        assert_eq!(
            calls[0].params,
            [3, 1, 0, 0, 4, 2, 0, 0, 8, 3, 0, 0, 7, 4, 0, 0]
        );
        assert_eq!(
            calls[1].params,
            [6, 5, 0, 0, 5, 6, 0, 0, 2, 7, 0, 0, 1, 8, 0, 0]
        );
    }

    /// Each of the three requests has to be proven by itself.
    #[test]
    fn what_a_real_mouse_is_offered() {
        let zones = Leds {
            maker: Maker::Zones,
            together: BTreeMap::new(),
            each: vec![],
            ..ours()
        };
        let nothing = NOTHING;
        let effects = Proven {
            effects: true,
            ..nothing
        };
        let pictures = Proven {
            pictures: true,
            ..nothing
        };
        let kinds = |leds: &Leds, proven| {
            let offer = leds.clone().only(proven).and_then(|leds| leds.offer());
            offer.map(|lights| lights.effects.into_iter().collect::<Vec<_>>())
        };
        use LightKind::*;
        let both = [Off, Static, Breathing, Cycle];
        let by_effect = [Off, Static, Breathing, Cycle, Wave, Signature];
        let all = [Off, Static, PerLed, Breathing, Cycle, Wave, Signature];
        assert_eq!(kinds(&ours(), effects), Some(by_effect.into()));
        assert_eq!(kinds(&ours(), SIMULATED), Some(all.into()));
        let only_zones = Proven {
            zones: true,
            ..nothing
        };
        assert_eq!(kinds(&zones, only_zones), Some(both.into()));
        for (leds, proven) in [
            (&ours(), nothing),
            // Before the first picture comes a request of the other kind.
            (&ours(), pictures),
            (&ours(), only_zones),
            (&zones, effects),
            (&zones, pictures),
        ] {
            assert_eq!(kinds(leds, proven), None);
        }
        // As it is now. Written out, so that nobody changes it in passing.
        assert_eq!(kinds(&ours(), PROVEN), Some(all.into()));
        assert_eq!(kinds(&zones, PROVEN), None);
        // Nor does a second model get in with the first.
        let reviewed = |d: &&DeviceSpec| REVIEWED.contains(&d.id.as_str());
        let reviewed = device::builtin().iter().filter(reviewed);
        let ids: Vec<_> = reviewed.flat_map(|d| d.matches.ids()).collect();
        assert_eq!(ids, ["046d:c095", "046d:4099"]);
    }

    fn colour() -> impl Strategy<Value = Rgb> {
        any::<[u8; 3]>().prop_map(|[r, g, b]| Rgb { r, g, b })
    }

    /// Also what no configuration would let through.
    fn effect() -> impl Strategy<Value = LightEffect> {
        let period = any::<u16>();
        prop_oneof![
            Just(LightEffect::Off),
            colour().prop_map(|color| LightEffect::Static { color }),
            proptest::collection::vec(colour(), 0..40)
                .prop_map(|colors| LightEffect::PerLed { colors }),
            (colour(), period)
                .prop_map(|(color, period_ms)| LightEffect::Breathing { color, period_ms }),
            period.prop_map(|period_ms| LightEffect::Cycle { period_ms }),
            (period, any::<bool>())
                .prop_map(|(period_ms, reverse)| LightEffect::Wave { period_ms, reverse }),
            Just(LightEffect::Signature),
        ]
    }

    proptest! {
        /// Whatever a mouse says it has and whatever is wanted: every request that comes out passes
        /// the guard, which never lets one through that stores something. And it ends, also when requests
        /// fail; and once they do not, the lights were sent once more after `SETTLED`, from the start.
        #[test]
        fn nothing_gets_past_the_guard(
            answers in proptest::collection::vec(any::<Option<Params>>(), 1..60),
            effect in effect(),
            brightness: u8,
            idle_off_s: u16,
            power: u8,
            events in proptest::collection::vec((0u8..9, 0u64..100_000), 0..60),
            // `None`: it works. Or else whether it failed only in passing.
            fails in proptest::collection::vec(any::<Option<bool>>(), 1..20),
            // How long each request takes.
            takes in 0u64..400,
        ) {
            let mut guard = Guard::new(Box::new(Nothing), 1);
            let mut answers = answers.iter().cycle();
            let found = Leds::find(|call| {
                prop_assert!(guard.check(call.feature, call.function, &call.params).is_ok());
                Ok::<_, TestCaseError>(*answers.next().unwrap())
            })?;
            guard.level = Level::Lights;
            let lighting = Lighting { effect, brightness, idle_off_s };
            // One without any lights is never used: `offer`.
            let found = found.filter(|leds| !leds.clusters.is_empty());
            for leds in found.into_iter().chain([ours()]) {
                let mut shown = Shown::default();
                let mut now = Time::ZERO;
                let mut fails = fails.iter().cycle();
                // When we took them, and whether all was sent again since `SETTLED`.
                let (mut claimed, mut is_repeated) = (now, false);
                // At the end somebody touches the mouse, and nothing fails any more.
                let end = [(0, 10_000), (4, 10_000), (4, 10_000), (4, 0)];
                for (at, (event, ms)) in events.iter().chain(&end).enumerate() {
                    let wish = Wish {
                        leds: &leds,
                        lighting: (*event != 5).then_some(&lighting),
                        claimed_before: true,
                    };
                    match event {
                        0 => shown.moved(now),
                        1 => shown.rests(&wish, now),
                        2 => shown.doubt(),
                        3 => shown.changed(now),
                        6 => shown.yielded(&wish),
                        7 => shown.abandoned(&wish, now),
                        8 => shown.went_away(),
                        _ => {}
                    }
                    let mut steps = 0;
                    while let Some(step) = shown.next(&wish, now) {
                        let call = step.call(&leds).unwrap();
                        let checked = guard.check(call.feature, call.function, &call.params);
                        prop_assert!(checked.is_ok(), "{step:?}: {call:?}");
                        let stored = match (call.feature, call.function) {
                            (0x8071, 1) => call.params[12] != 1,
                            (0x8070, 3) => call.params[12] != 0,
                            (0x8081, 7) => call.params[0] != 0,
                            // Read, or full power now.
                            (0x8071, 8) => !matches!(call.params[..3], [0, 0, 0] | [1, 1, 0]),
                            _ => false,
                        };
                        prop_assert!(!stored);
                        now += Duration::from_millis(takes);
                        match fails.next().filter(|_| at < events.len()) {
                            Some(Some(passing)) => {
                                shown.failed(&step, &wish, *passing, now);
                            }
                            _ => {
                                match &step {
                                    LightStep::Claim => (claimed, is_repeated) = (now, false),
                                    LightStep::Show(s) if s.part == 0 && s.anew => {
                                        is_repeated |= now >= claimed + SETTLED;
                                    }
                                    _ => {}
                                }
                                let mut reply = [0; 16];
                                reply[1] = power;
                                shown.done(step, &reply, &wish, now);
                            }
                        }
                        steps += 1;
                        prop_assert!(steps < 100, "it never ends");
                    }
                    // When nothing is to be done now, the next look is later.
                    prop_assert!(shown.next_look(&wish, now).is_none_or(|at| at > now));
                    now += Duration::from_millis(*ms);
                }
                prop_assert!(is_repeated || !shown.is_claimed());
            }
        }
    }
}
