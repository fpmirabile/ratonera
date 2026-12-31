//! Bytes to values and back. Pure functions that accept any bytes.
//! Layouts and their sources: agents/logitech.md.
use super::feature as f;
use super::link::Call;
use super::message::Params;
use crate::{Error, Result};
use ratonera_model::device::DpiRange;
use ratonera_model::ipc::{Battery, BatteryLevel};
use ratonera_model::{DpiSettings, Lifetime};

fn word(bytes: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([bytes[at], bytes[at + 1]])
}

/// Items of 16 bits. Top bits 111: the other 13 are a step, from the item before to the item
/// after. Zero ends the list. Source: Solaar `settings_templates.py:1035-1058`.
pub fn dpi_ranges(list: &[u8]) -> Result<Vec<DpiRange>> {
    let bad = || Error::Invalid("the list of DPI values makes no sense".into());
    let (items, _) = list.as_chunks();
    let mut items = items
        .iter()
        .map(|b| u16::from_be_bytes(*b))
        .take_while(|item| *item != 0);
    let mut ranges: Vec<DpiRange> = vec![];
    while let Some(item) = items.next() {
        if item >> 13 == 0b111 {
            let (last, step) = (ranges.pop().ok_or_else(bad)?, item & 0x1FFF);
            let end = items.next().ok_or_else(bad)?;
            if step == 0 || end <= last.max || end >> 13 == 0b111 {
                return Err(bad());
            }
            // The end of one range may be the start of the next.
            if last.min < last.max {
                ranges.push(last);
            }
            ranges.push(DpiRange {
                min: last.max,
                max: end,
                step,
            });
        } else {
            if ranges.last().is_some_and(|r| r.max >= item) {
                return Err(bad());
            }
            ranges.push(DpiRange {
                min: item,
                max: item,
                step: 1,
            });
        }
    }
    if ranges.is_empty() {
        return Err(bad());
    }
    Ok(ranges)
}

/// Two features set the DPI; a mouse has one of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dpi {
    Plain,
    /// 0x2202. `lift_off` belongs to the user and is sent back as it was read.
    Extended {
        separate_y: bool,
        lift_off: u8,
    },
}

impl Dpi {
    /// 0x2201: on a G502 HERO a value set this way is gone after loading a stored profile, which
    /// leaving host mode does too (g502-hub @ 9e7085e, `docs/hardware-notes.md`, "Current profile"
    /// and "Modes"), and host mode ends when the mouse is switched off (OpenLogi
    /// `onboard_profiles.rs:102`). A G502 X PLUS has its own value again after that (P5).
    /// 0x2202: nobody has reported what remains, so it counts as stored.
    pub fn lifetime(self) -> Lifetime {
        match self {
            Dpi::Plain => Lifetime::Temporary,
            Dpi::Extended { .. } => Lifetime::Stored,
        }
    }

    /// Page `n` of the list, and where the list starts in the answer.
    pub fn list(self, page: u8) -> (Call, usize) {
        match self {
            Dpi::Plain => (Call::new(f::DPI, 1, &[0, 0, page]), 1),
            Dpi::Extended { .. } => (Call::new(f::DPI_EXTENDED, 2, &[0, 0, page]), 3),
        }
    }

    pub fn read(self) -> Call {
        match self {
            Dpi::Plain => Call::new(f::DPI, 2, &[]),
            Dpi::Extended { .. } => Call::new(f::DPI_EXTENDED, 5, &[]),
        }
    }

    /// The DPI in force; the mouse says 0 when it is the default one.
    pub fn decode(&mut self, reply: &Params) -> u16 {
        if let Dpi::Extended { lift_off, .. } = self {
            *lift_off = reply[9];
        }
        match word(reply, 1) {
            0 => word(reply, 3),
            dpi => dpi,
        }
    }

    pub fn write(self, dpi: u16) -> Call {
        let [high, low] = dpi.to_be_bytes();
        match self {
            Dpi::Plain => Call::new(f::DPI, 3, &[0, high, low]),
            Dpi::Extended {
                separate_y,
                lift_off,
            } => {
                let y = if separate_y { [high, low] } else { [0, 0] };
                let start = [0, high, low, y[0], y[1], lift_off];
                Call::new(f::DPI_EXTENDED, 6, &start)
            }
        }
    }
}

/// What 0x8100 function 0 says about the stored profiles: the bytes in a sector. `None` for a
/// format that nobody has described. Source: Solaar `hidpp20.py`, `OnboardProfiles.from_device`.
/// A G502 X PLUS has format 5 (P1).
pub fn profile_size(info: &Params) -> Option<u16> {
    let size = word(info, 7);
    (info[0] == 1 && info[1] <= 5 && size > 16).then_some(size)
}

/// 16 bytes of a stored profile.
pub fn read_profile(sector: u16, at: u16) -> Call {
    let start = [sector.to_be_bytes(), at.to_be_bytes()].concat();
    Call::new(f::ONBOARD, 5, &start)
}

/// The DPI steps in a whole stored profile, for a mouse that has now `found`. `None` for a profile
/// with a wrong checksum (CRC-CCITT) or without steps that the mouse offers.
/// Source: Solaar `hidpp20.py`, `OnboardProfile.from_bytes` and `to_bytes`.
pub fn profile_dpi(profile: &[u8], found: u16, ranges: &[DpiRange]) -> Option<DpiSettings> {
    let bytes = intact(profile)?;
    let steps = bytes.get(3..13)?.as_chunks().0;
    let step = |at: u8| steps.get(usize::from(at)).map(|b| u16::from_le_bytes(*b));
    let offered = |dpi: &u16| ranges.iter().any(|r| r.accepts(*dpi));
    let stages: Vec<u16> = (0..5).filter_map(step).filter(offered).collect();
    let stage = |dpi| stages.iter().position(|stage| *stage == dpi);
    let first = step(bytes[1]).and_then(stage);
    Some(DpiSettings {
        active: stage(found).or(first)?,
        shift: step(bytes[2]).filter(offered)?,
        stages,
    })
}

/// Without its checksum (CRC-CCITT), if that is right.
pub fn intact(profile: &[u8]) -> Option<&[u8]> {
    let (bytes, checksum) = profile.split_last_chunk()?;
    (u16::from_be_bytes(*checksum) == crc(bytes)).then_some(bytes)
}

fn crc(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0xFFFF, |crc, byte| {
        (0..8).fold(crc ^ u16::from(*byte) << 8, |crc, _| {
            (crc << 1) ^ ((crc >> 15) * 0x1021)
        })
    })
}

/// Two features set the polling rate. Source: Solaar `settings_templates.py:592-652`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rate {
    /// The mouse counts in milliseconds.
    Plain,
    /// The mouse counts through `EXTENDED_HZ`.
    Extended,
}

const EXTENDED_HZ: [u16; 7] = [125, 250, 500, 1000, 2000, 4000, 8000];

impl Rate {
    /// For the same reasons as `Dpi::lifetime`: 0x8060 only works in host mode, and leaving it
    /// loads the stored profile, which has a polling rate of its own. For 0x8061 nobody knows.
    pub fn lifetime(self) -> Lifetime {
        match self {
            Rate::Plain => Lifetime::Temporary,
            Rate::Extended => Lifetime::Stored,
        }
    }

    pub fn list(self) -> Call {
        match self {
            Rate::Plain => Call::new(f::RATE, 0, &[]),
            Rate::Extended => Call::new(f::RATE_EXTENDED, 1, &[]),
        }
    }

    /// In ascending order.
    pub fn decode_list(self, reply: &Params) -> Vec<u16> {
        match self {
            Rate::Plain => (0..8)
                .rev()
                .filter(|bit| reply[0] >> bit & 1 == 1)
                .map(|bit| 1000 / (bit + 1))
                .collect(),
            Rate::Extended => (0..)
                .zip(EXTENDED_HZ)
                .filter(|(bit, _)| word(reply, 0) >> bit & 1 == 1)
                .map(|(_, hz)| hz)
                .collect(),
        }
    }

    pub fn read(self) -> Call {
        match self {
            Rate::Plain => Call::new(f::RATE, 1, &[]),
            Rate::Extended => Call::new(f::RATE_EXTENDED, 2, &[]),
        }
    }

    pub fn decode(self, reply: &Params) -> Option<u16> {
        match self {
            Rate::Plain => 1000u16.checked_div(reply[0].into()),
            Rate::Extended => EXTENDED_HZ.get(usize::from(reply[0])).copied(),
        }
    }

    /// `None` for a rate that `decode` never returns.
    pub fn write(self, hz: u16) -> Option<Call> {
        match self {
            Rate::Plain => (1..=8u8)
                .find(|ms| 1000 / u16::from(*ms) == hz)
                .map(|ms| Call::new(f::RATE, 2, &[ms])),
            Rate::Extended => (0..)
                .zip(EXTENDED_HZ)
                .find(|(_, known)| *known == hz)
                .map(|(index, _)| Call::new(f::RATE_EXTENDED, 3, &[index])),
        }
    }
}

/// Three features report the battery; a mouse has at most one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatterySource {
    /// 0x1000. Codes: Solaar `common.py`, `BatteryStatus`.
    Status,
    /// 0x1001. Turning volts into a percentage would be a guess for each model.
    Voltage,
    /// 0x1004. Source: kernel `hid-logitech-hidpp.c`, 0x1004.
    Unified { has_percent: bool },
}

impl BatterySource {
    pub fn feature(self) -> u16 {
        match self {
            BatterySource::Status => f::BATTERY_STATUS,
            BatterySource::Voltage => f::BATTERY_VOLTAGE,
            BatterySource::Unified { .. } => f::BATTERY,
        }
    }

    pub fn read(self) -> Call {
        let function = u8::from(matches!(self, BatterySource::Unified { .. }));
        Call::new(self.feature(), function, &[])
    }

    /// Also for event 0 of the same feature.
    pub fn decode(self, p: &Params) -> Battery {
        let percent = |known: bool| (known && (1..=100).contains(&p[0])).then_some(p[0]);
        match self {
            BatterySource::Status => Battery {
                percent: percent(true),
                level: None,
                charging: matches!(p[2], 1 | 2 | 4),
            },
            BatterySource::Voltage => Battery {
                percent: None,
                level: (p[2] >> 5 & 1 == 1).then_some(BatteryLevel::Critical),
                charging: p[2] >> 7 == 1,
            },
            BatterySource::Unified { has_percent } => Battery {
                percent: percent(has_percent),
                level: match p[1] {
                    8 => Some(BatteryLevel::Full),
                    4 => Some(BatteryLevel::Good),
                    2 => Some(BatteryLevel::Low),
                    1 => Some(BatteryLevel::Critical),
                    _ => None,
                },
                charging: matches!(p[2], 1 | 2),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn params(start: &[u8]) -> Params {
        Call::new(0, 0, start).params
    }

    fn range(min: u16, max: u16, step: u16) -> DpiRange {
        DpiRange { min, max, step }
    }

    fn list(items: &[u16]) -> Vec<u8> {
        items.iter().flat_map(|i| i.to_be_bytes()).collect()
    }

    #[test]
    fn dpi_lists() {
        let step = |n: u16| 0xE000 | n;
        let read = |items: &[u16]| dpi_ranges(&list(items)).ok();
        let one = vec![range(100, 25600, 50)];
        assert_eq!(read(&[100, step(50), 25600, 0, 7]), Some(one));
        let singles = vec![range(400, 400, 1), range(800, 800, 1)];
        assert_eq!(read(&[400, 800, 0]), Some(singles));
        let two = vec![range(100, 1000, 50), range(1000, 5000, 100)];
        assert_eq!(read(&[100, step(50), 1000, step(100), 5000]), Some(two));
        for bad in [
            &[][..],
            &[0, 100],
            &[step(50), 100],
            &[100, step(50)],
            &[100, step(0), 200],
            &[200, step(50), 100],
            &[800, 400],
        ] {
            assert_eq!(read(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn dpi_messages() {
        let mut plain = Dpi::Plain;
        assert_eq!(plain.write(1200), Call::new(0x2201, 3, &[0, 0x04, 0xB0]));
        assert_eq!(plain.decode(&params(&[0, 0x04, 0xB0, 0x03, 0x20])), 1200);
        assert_eq!(plain.decode(&params(&[0, 0, 0, 0x03, 0x20])), 800);
        let mut extended = Dpi::Extended {
            separate_y: true,
            lift_off: 0,
        };
        let reply = params(&[0, 0x04, 0xB0, 0, 0, 0x04, 0xB0, 0, 0, 2]);
        assert_eq!(extended.decode(&reply), 1200);
        let expected = Call::new(0x2202, 6, &[0, 0x03, 0x20, 0x03, 0x20, 2]);
        assert_eq!(extended.write(800), expected);
    }

    #[test]
    fn stored_dpi_steps() {
        // The check value that belongs to this checksum.
        assert_eq!(crc(b"123456789"), 0x29B1);
        let profile = |start: [u8; 3], steps: [u16; 5]| {
            let mut bytes = start.to_vec();
            bytes.extend(steps.iter().flat_map(|s| s.to_le_bytes()));
            bytes.resize(253, 0xFF);
            bytes.extend(crc(&bytes).to_be_bytes());
            bytes
        };
        let read = |bytes: &[u8], found| profile_dpi(bytes, found, &[range(100, 25600, 50)]);
        let settings = |active, stages: &[u16]| DpiSettings {
            stages: stages.to_vec(),
            active,
            shift: 800,
        };
        let ours = profile([1, 1, 0], [800, 1200, 1600, 2400, 3200]);
        let all = [800, 1200, 1600, 2400, 3200];
        assert_eq!(read(&ours, 2400), Some(settings(3, &all)));
        assert_eq!(read(&ours, 450), Some(settings(1, &all)), "not a step");
        // Unused steps do not count, but the numbers of the others stay.
        let gaps = profile([1, 3, 1], [0, 800, 0xFFFF, 1600, 0]);
        assert_eq!(read(&gaps, 0), Some(settings(1, &[800, 1600])));
        for bad in [
            profile([1, 9, 0], all),
            profile([1, 1, 0xFF], all),
            profile([1, 0, 0], [0; 5]),
            vec![],
            vec![0xFF, 0xFF],
        ] {
            assert_eq!(read(&bad, 0), None);
        }
        for at in 0..ours.len() {
            let mut damaged = ours.clone();
            damaged[at] ^= 0x10;
            assert_eq!(read(&damaged, 1200), None);
        }
    }

    #[test]
    fn report_rates() {
        let hz = Rate::Plain.decode_list(&params(&[0b1000_1011]));
        assert_eq!(hz, [125, 250, 500, 1000]);
        assert_eq!(Rate::Plain.write(500), Some(Call::new(0x8060, 2, &[2])));
        assert_eq!(Rate::Plain.write(600), None);
        assert_eq!(Rate::Plain.decode(&params(&[])), None);
        let hz = Rate::Extended.decode_list(&params(&[0, 0b0101_1000]));
        assert_eq!(hz, [1000, 2000, 8000]);
        let fastest = Call::new(0x8061, 3, &[6]);
        assert_eq!(Rate::Extended.write(8000), Some(fastest));
        for rate in [Rate::Plain, Rate::Extended] {
            for hz in rate.decode_list(&[0xFF; 16]) {
                let sent = rate.write(hz).unwrap().params;
                assert_eq!(rate.decode(&sent), Some(hz));
            }
        }
    }

    #[test]
    fn batteries() {
        let unified = BatterySource::Unified { has_percent: true };
        let battery = |percent, level, charging| Battery {
            percent,
            level,
            charging,
        };
        assert_eq!(
            unified.decode(&params(&[47, 4, 0, 0])),
            battery(Some(47), Some(BatteryLevel::Good), false)
        );
        assert_eq!(
            BatterySource::Unified { has_percent: false }.decode(&params(&[47, 2, 1, 1])),
            battery(None, Some(BatteryLevel::Low), true)
        );
        assert_eq!(
            BatterySource::Status.decode(&params(&[0, 0, 0])),
            battery(None, None, false)
        );
        assert_eq!(
            BatterySource::Voltage.decode(&params(&[0x0F, 0xA0, 0x80])),
            battery(None, None, true)
        );
    }

    proptest! {
        #[test]
        fn any_bytes_are_survived(bytes in proptest::collection::vec(any::<u8>(), 0..64), p: Params) {
            if let Ok(ranges) = dpi_ranges(&bytes) {
                for r in ranges {
                    prop_assert!(r.min <= r.max && r.step > 0 && r.accepts(r.min));
                }
            }
            profile_size(&p);
            profile_dpi(&bytes, 800, &[range(100, 200, 50)]);
            for source in [
                BatterySource::Status,
                BatterySource::Voltage,
                BatterySource::Unified { has_percent: true },
            ] {
                prop_assert!(source.decode(&p).percent.is_none_or(|v| v <= 100));
            }
            for rate in [Rate::Plain, Rate::Extended] {
                rate.decode(&p);
            }
            Dpi::Plain.decode(&p);
        }
    }
}
