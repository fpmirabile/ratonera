//! The parts of what the service tells its clients that other crates need too. The rest is in
//! `ratonera-ipc`.
use serde::{Deserialize, Serialize};

/// One connected mouse, also when two are the same model. Given out by the service, never saved
/// and never reused while it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct MouseKey(pub u32);

/// The settings of one touchpad, or of all together (`WhichTouchpad` in `ratonera-ipc`). Like a
/// [`MouseKey`]: given out by the service, never saved and never reused while it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TouchpadKey(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BatteryLevel {
    Critical,
    Low,
    Good,
    Full,
}

/// Mice differ in what they tell: a percentage, a level, both or neither.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Battery {
    #[serde(default)]
    pub percent: Option<u8>,
    #[serde(default)]
    pub level: Option<BatteryLevel>,
    pub charging: bool,
}

/// Below this many percent a battery is low.
pub const LOW_BATTERY: u8 = 20;

impl Battery {
    /// Time to charge it. The same for whoever shows it or saves it. Mice draw the line of their own
    /// levels in different places, so the percentage counts where there is one.
    pub fn is_low(&self) -> bool {
        let is_low = match (self.percent, self.level) {
            (Some(percent), _) => percent < LOW_BATTERY,
            (None, Some(level)) => matches!(level, BatteryLevel::Low | BatteryLevel::Critical),
            (None, None) => false,
        };
        is_low && !self.charging
    }
}

/// Something that a mouse does not offer here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unavailable {
    pub about: Topic,
    /// In plain words.
    pub why: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Topic {
    /// Giving its buttons something else to do.
    Buttons,
    /// How fast the pointer is.
    Speed,
    Lights,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn when_a_battery_is_low() {
        let battery = |percent, level, charging| Battery {
            percent,
            level,
            charging,
        };
        use BatteryLevel::{Good, Low};
        for (percent, level, is_low) in [
            (Some(19), None, true),
            (Some(20), None, false),
            (Some(10), Some(Good), true),
            (Some(30), Some(Low), false),
            (None, Some(Low), true),
            (None, Some(Good), false),
            (None, None, false),
        ] {
            assert_eq!(battery(percent, level, false).is_low(), is_low);
            assert!(!battery(percent, level, true).is_low());
        }
    }
}
