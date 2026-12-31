//! The lights of a mouse: what a profile wants of them, and what this mouse can do.
use crate::config::no_fields;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::ops::RangeInclusive;

/// How long one round of a moving light may take. The program of the maker offers the same
/// (agents/lights.md, section 4).
pub const LIGHT_ROUND_MS: RangeInclusive<u16> = 1_000..=20_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

/// `period_ms`: one round, within `LIGHT_ROUND_MS`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum LightEffect {
    #[serde(deserialize_with = "no_fields")]
    Off,
    Static {
        color: Rgb,
    },
    /// One for each of `Lights::each`, in that order.
    PerLed {
        colors: Vec<Rgb>,
    },
    Breathing {
        color: Rgb,
        period_ms: u16,
    },
    Cycle {
        period_ms: u16,
    },
    /// A rainbow that runs over all lights. Its colours are those of the mouse.
    Wave {
        period_ms: u16,
        /// The other way round. Which way that is on the mouse nobody has written down.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        reverse: bool,
    },
    /// The animation of the maker, in its own colours. Logitech mice show it when they are new.
    #[serde(deserialize_with = "no_fields")]
    Signature,
}

/// A `LightEffect` without its settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LightKind {
    Off,
    Static,
    PerLed,
    Breathing,
    Cycle,
    Wave,
    Signature,
}

/// What a profile wants. Without one the lights are the mouse's own, as they were before Ratonera.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lighting {
    pub effect: LightEffect,
    /// 0..=100
    pub brightness: u8,
    /// Seconds without movement before the lights go off; 0 = never. See `Lights::idle_off_from_s`.
    pub idle_off_s: u16,
}

/// What the lights of this mouse can do. Its driver says it. The mouse plays all of it by itself:
/// once it was told, no program has to draw anything.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lights {
    /// Those to choose from, and no others.
    pub effects: BTreeSet<LightKind>,
    /// The lights that can have a colour of their own, by the number that `LedSpec::id` has too. In
    /// the order of the device file, and then those that it does not name.
    pub each: Vec<u8>,
    /// The mouse tells after so many seconds that it lies still, so its lights cannot go off sooner:
    /// a shorter `Lighting::idle_off_s` counts as this. `None`: it never tells, and they stay on.
    pub idle_off_from_s: Option<u16>,
}

impl LightEffect {
    pub fn kind(&self) -> LightKind {
        match self {
            LightEffect::Off => LightKind::Off,
            LightEffect::Static { .. } => LightKind::Static,
            LightEffect::PerLed { .. } => LightKind::PerLed,
            LightEffect::Breathing { .. } => LightKind::Breathing,
            LightEffect::Cycle { .. } => LightKind::Cycle,
            LightEffect::Wave { .. } => LightKind::Wave,
            LightEffect::Signature => LightKind::Signature,
        }
    }

    /// How long one round takes, for those that have one.
    pub fn period_ms(&self) -> Option<u16> {
        match self {
            LightEffect::Breathing { period_ms, .. }
            | LightEffect::Cycle { period_ms }
            | LightEffect::Wave { period_ms, .. } => Some(*period_ms),
            LightEffect::Off
            | LightEffect::Static { .. }
            | LightEffect::PerLed { .. }
            | LightEffect::Signature => None,
        }
    }
}

impl Lighting {
    /// Mistakes that no mouse makes good, after the name of the profile `n`.
    pub(crate) fn check(&self, n: &str, bad: &mut Vec<String>) {
        if self.brightness > 100 {
            bad.push(format!("{n}: the brightness of the lights goes up to 100"));
        }
        let period_ms = self.effect.period_ms();
        if period_ms.is_some_and(|ms| !LIGHT_ROUND_MS.contains(&ms)) {
            bad.push(format!(
                "{n}: period_ms of the lights goes from {} to {}",
                LIGHT_ROUND_MS.start(),
                LIGHT_ROUND_MS.end()
            ));
        }
    }
}

impl Lights {
    /// Why it cannot do this, for a sentence about the mouse.
    pub(crate) fn refuse(&self, effect: &LightEffect) -> Option<String> {
        if !self.effects.contains(&effect.kind()) {
            let what = match effect.kind() {
                LightKind::Off => "it cannot switch them off",
                LightKind::Static => "it has no still color",
                LightKind::PerLed => "they cannot have a color each",
                LightKind::Breathing => "it has no breathing light",
                LightKind::Cycle => "it has no color cycle",
                LightKind::Wave => "it has no wave",
                LightKind::Signature => "it has no animation of its maker",
            };
            return Some(what.into());
        }
        match effect {
            LightEffect::PerLed { colors } if colors.len() != self.each.len() => Some(format!(
                "it has {} lights, and here are colors for {}",
                self.each.len(),
                colors.len()
            )),
            _ => None,
        }
    }
}
