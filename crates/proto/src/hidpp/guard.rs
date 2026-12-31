//! The only code that sends. Everything not listed here is refused before a byte leaves.
//!
//! A diff of `RULES` is what a reviewer of this family has to read. Deliberately absent: firmware
//! update (0x00C0 to 0x00D0), every 0x8100 function that writes the stored profiles, reset
//! (0x1802), pairing (0x1500 and receiver register 0xB2), all other 0x18xx features, the
//! configuration cookie (0x0020), the wheel (0x2121, the kernel owns it), and whatever stores
//! lights or timeouts in the mouse: three calls for the lights can, and each is accepted only with
//! the value that says "not stored".
use super::lights::{FRAME_NOT_STORED, FULL_POWER, RELEASE, RGB_NOT_STORED, ZONES_NOT_STORED};
use super::link::Call;
use super::message::{self, Params, SHORT};
use super::{DIRECT, PressedButtons, Transport, feature as f};
use crate::{Error, Result};
use ratonera_model::clock::Time;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// Changes nothing.
    Read,
    /// Also listens to the buttons, and sets what `NativeMouse` offers. Switching the mouse off ends
    /// host mode (OpenLogi `onboard_profiles.rs:102`) and resets the button table (cvuchener/hidpp
    /// `IMouseButtonSpy.h`). For DPI and polling rate see `lifetime` in `codec`. Also gives the lights
    /// back to the mouse.
    Full,
    /// Also takes the lights. Only on mice that are offered lights (`lights::Proven`).
    Lights,
}

/// How the button table of this mouse looks, once the mouse itself has confirmed it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    pub count: u8,
    pub left: u8,
}

impl Layout {
    /// `left` is the slot that the device file calls the left button. `table` comes from the mouse
    /// and says which slot sends the left click; only when both agree may a table be written.
    /// `count` is how many slots the mouse says it has.
    pub fn confirm(table: &[u8], count: u8, left: u8) -> Result<Layout> {
        let mut lefts = (0..).zip(table).filter(|(_, sends)| **sends == 1);
        let is_whole = table.len() == usize::from(count) && count <= 16;
        match (lefts.next(), lefts.next()) {
            (Some((slot, _)), None) if slot == left && is_whole => Ok(Layout { count, left }),
            _ => Err(Error::Refused(
                "the device file and the mouse disagree about which button is the left one".into(),
            )),
        }
    }
}

type Check = fn(&Params, Option<Layout>) -> bool;

/// (feature, function, level, check of the parameters)
#[rustfmt::skip]
const RULES: &[(u16, u8, Level, Check)] = &[
    (f::ROOT,            0, Level::Read, any),         // find a feature
    (f::ROOT,            1, Level::Read, any),         // ping
    (f::FEATURE_SET,     1, Level::Read, any),         // which feature is at an index
    (f::FIRMWARE,        0, Level::Read, nothing),
    (f::NAME,            0, Level::Read, nothing),
    (f::NAME,            1, Level::Read, any),
    (f::NAME,            2, Level::Read, nothing),
    (f::BATTERY_STATUS,  0, Level::Read, nothing),
    (f::BATTERY_VOLTAGE, 0, Level::Read, nothing),
    (f::BATTERY,         0, Level::Read, nothing),
    (f::BATTERY,         1, Level::Read, nothing),
    (f::DPI,             1, Level::Read, any),         // list of values
    (f::DPI,             2, Level::Read, nothing),
    (f::DPI,             3, Level::Full, |p, _| p[0] == 0 && dpi(p, 1) && zeros(&p[3..])),
    (f::DPI_EXTENDED,    1, Level::Read, nothing),
    (f::DPI_EXTENDED,    2, Level::Read, any),         // list of values
    (f::DPI_EXTENDED,    5, Level::Read, nothing),
    (f::DPI_EXTENDED,    6, Level::Full, |p, _| p[0] == 0 && dpi(p, 1) && p[5] <= 2 && zeros(&p[6..])),
    (f::RATE,            0, Level::Read, nothing),
    (f::RATE,            1, Level::Read, nothing),
    (f::RATE,            2, Level::Full, |p, _| (1..=8).contains(&p[0]) && zeros(&p[1..])),
    (f::RATE_EXTENDED,   1, Level::Read, nothing),
    (f::RATE_EXTENDED,   2, Level::Read, nothing),
    (f::RATE_EXTENDED,   3, Level::Full, |p, _| p[0] <= 6 && zeros(&p[1..])),
    (f::ONBOARD,         0, Level::Read, nothing),
    (f::ONBOARD,         2, Level::Read, nothing),
    (f::ONBOARD,         4, Level::Read, nothing),     // which profile
    (f::ONBOARD,         5, Level::Read, |p, _| zeros(&p[4..])), // 16 bytes of a stored profile
    (f::ONBOARD,         1, Level::Full, |p, _| matches!(p[0], 1 | 2) && zeros(&p[1..])), // mode, in RAM
    (f::BUTTON_SPY,      0, Level::Read, nothing),
    (f::BUTTON_SPY,      3, Level::Read, nothing),
    (f::BUTTON_SPY,      1, Level::Full, nothing),        // start
    (f::BUTTON_SPY,      2, Level::Full, nothing),        // stop
    (f::BUTTON_SPY,      4, Level::Full, table),          // button table, in RAM
    (f::RGB,             0, Level::Read, any),         // which lights and effects there are
    (f::RGB,             5, Level::Read, nothing),     // who drives them
    (f::RGB,             7, Level::Read, nothing),     // until the mouse rests and sleeps
    (f::RGB,             8, Level::Read, nothing),     // whether the lights are at rest now
    (f::RGB,             5, Level::Full, |p, _| p[..3] == RELEASE && zeros(&p[3..])),
    (f::RGB,             5, Level::Lights, |p, _| matches!(p[..3], [1, 3, 2 | 4]) && zeros(&p[3..])),
    // Full power now, as the program of the maker does it. No way to store it: agents/lights.md, 8.
    (f::RGB,             8, Level::Lights, |p, _| p[..2] == FULL_POWER && zeros(&p[2..])),
    (f::RGB,             1, Level::Lights, |p, _| p[12] == RGB_NOT_STORED && zeros(&p[13..])),
    (f::LED_ZONES,       0, Level::Read, nothing),
    (f::LED_ZONES,       1, Level::Read, any),         // one zone
    (f::LED_ZONES,       2, Level::Read, any),         // one effect of a zone
    (f::LED_ZONES,       8, Level::Full, nothing),     // release
    (f::LED_ZONES,       8, Level::Lights, |p, _| p[..2] == [1, 1] && zeros(&p[2..])), // claim
    (f::LED_ZONES,       3, Level::Lights, |p, _| p[12] == ZONES_NOT_STORED && zeros(&p[13..])),
    (f::PER_LED,         0, Level::Read, |p, _| zeros(&p[..2]) && p[2] <= 2 && zeros(&p[3..])),
    (f::PER_LED,         1, Level::Lights, any),       // four lights of the next picture
    (f::PER_LED,         7, Level::Lights, |p, _| p[0] == FRAME_NOT_STORED && zeros(&p[1..])), // show it
];

fn any(_: &Params, _: Option<Layout>) -> bool {
    true
}

fn nothing(params: &Params, _: Option<Layout>) -> bool {
    zeros(params)
}

fn zeros(bytes: &[u8]) -> bool {
    bytes.iter().all(|b| *b == 0)
}

fn dpi(params: &Params, at: usize) -> bool {
    params[at..at + 2] != [0, 0]
}

/// The left click must survive any mistake and any crash: exactly its slot, and no other, sends it.
fn table(params: &Params, layout: Option<Layout>) -> bool {
    let Some(l) = layout else { return false };
    let (table, rest) = params.split_at(l.count.into());
    zeros(rest)
        && table.iter().all(|sends| *sends <= 16)
        && (0..)
            .zip(table)
            .all(|(slot, sends)| (*sends == 1) == (slot == l.left))
}

/// The receiver is only ever read, and only which model is in a slot.
/// Source: Solaar `receiver.py:245-295`. Its serial number is next to these, so the range is tight.
fn register_allowed(call: u8, register: u8, first: u8) -> bool {
    matches!((call, register, first), (0x83, 0xB5, 0x20..=0x25))
}

pub struct Guard {
    transport: Box<dyn Transport>,
    device: u8,
    pub level: Level,
    /// Without it no button table is sent.
    pub layout: Option<Layout>,
}

impl Guard {
    pub fn new(transport: Box<dyn Transport>, device: u8) -> Self {
        Guard {
            transport,
            device,
            level: Level::Read,
            layout: None,
        }
    }

    pub fn device(&self) -> u8 {
        self.device
    }

    /// Fails for a message that is not in the list. Sends nothing.
    pub fn check(&self, feature: u16, function: u8, params: &Params) -> Result<()> {
        if self.accepts(feature, function, params) {
            Ok(())
        } else {
            Err(Error::Refused(format!(
                "feature {feature:#06x} function {function}"
            )))
        }
    }

    fn accepts(&self, feature: u16, function: u8, params: &Params) -> bool {
        RULES.iter().any(|(id, number, level, check)| {
            (*id, *number) == (feature, function)
                && *level <= self.level
                && check(params, self.layout)
        })
    }

    /// It does more than ask.
    pub fn changes(&self, c: &Call) -> bool {
        let asks = |(id, number, level, check): &(u16, u8, Level, Check)| {
            let same = (*id, *number, *level) == (c.feature, c.function, Level::Read);
            same && check(&c.params, None)
        };
        !RULES.iter().any(asks)
    }

    /// `index` is where this mouse keeps `feature`, and `software` says whose request it is.
    pub fn send(
        &mut self,
        feature: u16,
        index: u8,
        function: u8,
        software: u8,
        params: &Params,
    ) -> Result<()> {
        self.check(feature, function, params)?;
        if !message::is_index(index) {
            let what = format!("feature {feature:#06x} cannot be at {index:#04x}");
            return Err(Error::Refused(what));
        }
        let call = message::call_byte(function, software);
        self.transport
            .send(&message::request(self.device, index, call, params))
    }

    pub fn read_register(&mut self, call: u8, register: u8, first: u8) -> Result<()> {
        if !register_allowed(call, register, first) {
            return Err(Error::Refused(format!("receiver register {register:#04x}")));
        }
        self.transport
            .send(&[SHORT, DIRECT, call, register, first, 0, 0])
    }

    pub fn recv(&mut self, deadline: Time) -> Result<Option<Vec<u8>>> {
        self.transport.recv(deadline)
    }

    pub fn woken(&mut self) -> bool {
        self.transport.woken()
    }

    pub fn pressed(&mut self) -> Option<PressedButtons> {
        self.transport.pressed()
    }

    pub fn is_simulated(&self) -> bool {
        self.transport.is_simulated()
    }
}

#[cfg(test)]
mod tests {
    use super::message::PING_ID;
    use super::*;
    use proptest::prelude::*;

    struct Nothing;
    impl Transport for Nothing {
        fn send(&mut self, _: &[u8]) -> Result<()> {
            panic!("sent a refused message")
        }
        fn recv(&mut self, _: Time) -> Result<Option<Vec<u8>>> {
            Ok(None)
        }
    }

    const LAYOUT: Layout = Layout { count: 5, left: 1 };

    fn guard(level: Level) -> Guard {
        let mut g = Guard::new(Box::new(Nothing), 1);
        g.level = level;
        g.layout = Some(LAYOUT);
        g
    }

    /// Written out by hand on purpose. If this test fails, a message was added or removed.
    #[test]
    fn the_accepted_functions_are_exactly_these() {
        let read: &[(u16, &[u8])] = &[
            (0x0000, &[0, 1]),
            (0x0001, &[1]),
            (0x0003, &[0]),
            (0x0005, &[0, 1, 2]),
            (0x1000, &[0]),
            (0x1001, &[0]),
            (0x1004, &[0, 1]),
            (0x2201, &[1, 2]),
            (0x2202, &[1, 2, 5]),
            (0x8060, &[0, 1]),
            (0x8061, &[1, 2]),
            (0x8070, &[0, 1, 2]),
            (0x8071, &[0, 5, 7, 8]),
            (0x8081, &[0]),
            (0x8100, &[0, 2, 4, 5]),
            (0x8110, &[0, 3]),
        ];
        let full: &[(u16, &[u8])] = &[
            (0x2201, &[3]),
            (0x2202, &[6]),
            (0x8060, &[2]),
            (0x8061, &[3]),
            (0x8070, &[8]),
            (0x8100, &[1]),
            (0x8110, &[1, 2, 4]),
        ];
        let lights: &[(u16, &[u8])] = &[(0x8070, &[3]), (0x8071, &[1]), (0x8081, &[1, 7])];
        let listed = |lists: &[&[(u16, &[u8])]], feature, function| {
            lists
                .iter()
                .flat_map(|l| l.iter())
                .any(|(id, functions)| *id == feature && functions.contains(&function))
        };
        // Together these pass the parameter check of every rule.
        let mut samples = vec![[0; 16]];
        for start in [&[1u8][..], &[0, 3, 32], &[2, 1, 3, 4, 5]] {
            let mut p = [0; 16];
            p[..start.len()].copy_from_slice(start);
            samples.push(p);
        }
        let mut light = [0; 16];
        light[12] = 1;
        samples.push(light);
        for (level, lists) in [
            (Level::Read, &[read][..]),
            (Level::Full, &[read, full]),
            (Level::Lights, &[read, full, lights]),
        ] {
            let g = guard(level);
            // All 65536 once is enough, and slow in a debug build.
            let mut features: Vec<u16> = (0..=u16::MAX).collect();
            if level != Level::Lights {
                features.retain(|f| listed(&[read, full], *f, 0) || *f >= 0x8000);
                features.retain(|f| *f < 0x8200);
            }
            for feature in features {
                for function in 0..16 {
                    let accepted = samples.iter().any(|p| g.accepts(feature, function, p));
                    let expected = listed(lists, feature, function);
                    assert_eq!(accepted, expected, "{feature:#06x} fn {function} {level:?}");
                }
            }
        }
    }

    /// The values of one byte with which this is accepted.
    fn accepted(g: &Guard, feature: u16, function: u8, at: usize, base: &[u8]) -> Vec<u8> {
        let mut p = [0; 16];
        p[..base.len()].copy_from_slice(base);
        let is_accepted = |value: &u8| {
            p[at] = *value;
            g.check(feature, function, &p).is_ok()
        };
        (0..=255).filter(is_accepted).collect()
    }

    #[test]
    fn every_value_of_every_guarded_byte() {
        let g = guard(Level::Full);
        let accepted =
            |feature, function, at, base: &[u8]| accepted(&g, feature, function, at, base);
        assert_eq!(accepted(0x8100, 1, 0, &[]), [1, 2]);
        assert_eq!(accepted(0x8060, 2, 0, &[]), [1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(accepted(0x8061, 3, 0, &[]), [0, 1, 2, 3, 4, 5, 6]);
        assert_eq!(accepted(0x2201, 3, 0, &[0, 3, 32]), [0]);
        assert_eq!(accepted(0x2202, 6, 0, &[0, 3, 32]), [0]);
        assert_eq!(accepted(0x2202, 6, 5, &[0, 3, 32]), [0, 1, 2]);
        let table = [2, 1, 3, 4, 5];
        assert_eq!(accepted(0x8110, 4, 1, &table), [1], "the left button");
        let others: Vec<u8> = (0..=16).filter(|v| *v != 1).collect();
        for slot in [0, 2, 3, 4] {
            assert_eq!(accepted(0x8110, 4, slot, &table), others);
        }
        for past_the_end in 5..16 {
            assert_eq!(accepted(0x8110, 4, past_the_end, &table), [0]);
        }
    }

    /// The three calls that could store something in the mouse for good, with every other value of
    /// the byte that says so, whatever the rest is. The numbers are written out: a mistake in the
    /// constants must not hide here.
    #[test]
    fn nothing_about_the_lights_is_ever_stored() {
        let g = guard(Level::Lights);
        let red = [0, 1, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let rgb = [&red[..], &[1]].concat();
        for base in [&rgb[..], &[0; 13], &[255; 12]] {
            assert_eq!(accepted(&g, 0x8071, 1, 12, base), [1]);
        }
        for base in [&red[..], &[0; 12], &[255; 12]] {
            assert_eq!(accepted(&g, 0x8070, 3, 12, base), [0]);
        }
        assert_eq!(accepted(&g, 0x8081, 7, 0, &[]), [0]);
        // Nor does anything else in these calls that nobody has explained.
        for (feature, function, base, from) in [
            (0x8071, 1, &rgb[..], 13),
            (0x8070, 3, &red, 13),
            (0x8081, 7, &[], 1),
            (0x8071, 5, &[1, 3, 4], 3),
            (0x8070, 8, &[1, 1], 2),
        ] {
            for at in from..16 {
                assert_eq!(
                    accepted(&g, feature, function, at, base),
                    [0],
                    "{feature:#x}"
                );
            }
        }
    }

    #[test]
    fn who_drives_the_lights() {
        for (level, claims) in [(Level::Full, false), (Level::Lights, true)] {
            let g = guard(level);
            let mut p = [0; 16];
            let mut of = [vec![], vec![]];
            for (set, control, events) in { 0..=255u8 }
                .flat_map(|a| (0..=8u8).flat_map(move |b| (0..=8u8).map(move |c| (a, b, c))))
            {
                p[..3].copy_from_slice(&[set, control, events]);
                for (list, call) in { of.iter_mut() }.zip([(0x8071, 5), (0x8070, 8)]) {
                    if g.check(call.0, call.1, &p).is_ok() {
                        list.push([set, control, events]);
                    }
                }
            }
            let [rgb, zones] = of;
            if claims {
                assert_eq!(rgb, [[0, 0, 0], [1, 0, 0], [1, 3, 2], [1, 3, 4]]);
                assert_eq!(zones, [[0, 0, 0], [1, 1, 0]]);
            } else {
                assert_eq!(rgb, [[0, 0, 0], [1, 0, 0]]);
                assert_eq!(zones, [[0, 0, 0]]);
            }
            // How long until the mouse rests is only read: setting it may be for good.
            assert_eq!(accepted(&g, 0x8071, 7, 0, &[]), [0]);
            // Their power is read, or set to full, and to nothing else.
            let full: &[u8] = if claims { &[1] } else { &[] };
            assert_eq!(accepted(&g, 0x8071, 8, 0, &[0, 1]), full);
            assert_eq!(accepted(&g, 0x8071, 8, 1, &[1]), full);
            assert_eq!(accepted(&g, 0x8071, 8, 0, &[]), [0]);
            assert_eq!(accepted(&g, 0x8071, 8, 1, &[]), [0]);
            for at in 2..16 {
                assert_eq!(accepted(&g, 0x8071, 8, at, &[]), [0]);
                assert_eq!(accepted(&g, 0x8071, 8, at, &[1, 1]).len(), full.len());
            }
        }
    }

    #[test]
    fn the_left_button_must_be_confirmed_by_the_mouse() {
        assert_eq!(Layout::confirm(&[2, 1, 3, 4, 5], 5, 1).unwrap(), LAYOUT);
        let mut too_long = [2; 17];
        too_long[0] = 1;
        for (table, count, left) in [
            (&[1, 2, 3][..], 3, 1), // the file has left and right swapped
            (&[0, 0, 0], 3, 0),
            (&[1, 1, 3], 3, 0),
            (&[], 0, 0),
            (&[1, 2, 3], 4, 0),
            (&[1, 2, 3], 2, 0),
            (&too_long, 17, 0),
        ] {
            assert!(Layout::confirm(table, count, left).is_err(), "{table:?}");
        }
        let mut g = guard(Level::Full);
        g.layout = None;
        let mut p = [0; 16];
        p[..5].copy_from_slice(&[2, 1, 3, 4, 5]);
        assert!(g.send(0x8110, 9, 4, PING_ID, &p).is_err());
    }

    /// `Nothing` panics if anything is sent.
    #[test]
    fn commands_of_the_older_protocol_are_no_index() {
        let mut g = guard(Level::Full);
        for index in 0x80..=0xFF {
            assert!(g.send(f::FEATURE_SET, index, 1, PING_ID, &[0; 16]).is_err());
        }
    }

    #[test]
    fn the_receiver_is_only_read() {
        for call in 0..=255 {
            for register in 0..=255 {
                for first in 0..=255 {
                    let expected =
                        (call, register) == (0x83, 0xB5) && (0x20..=0x25).contains(&first);
                    assert_eq!(register_allowed(call, register, first), expected);
                }
            }
        }
    }

    proptest! {
        #[test]
        fn no_accepted_request_stores_lights(p: [u8; 16], function in 0u8..16) {
            let g = guard(Level::Lights);
            let stores = [(0x8071, 1, p[12] != 1), (0x8070, 3, p[12] != 0), (0x8081, 7, p[0] != 0)];
            for (feature, storing, stores) in stores {
                if g.accepts(feature, function, &p) {
                    prop_assert!(function != storing || !stores);
                    prop_assert!(!matches!((feature, function), (0x8071 | 0x8081, 2..=4) | (0x8071, 9..)));
                    if (feature, function) == (0x8071, 8) {
                        prop_assert!(matches!(p[..2], [0, 0] | [1, 1]) && zeros(&p[2..]));
                    }
                }
            }
        }

        #[test]
        fn no_accepted_table_loses_the_left_click(p: [u8; 16], count in 1u8..=16, left in 0u8..16) {
            let layout = Layout { count, left };
            if table(&p, Some(layout)) {
                prop_assert!(left < count);
                prop_assert_eq!(p[usize::from(left)], 1);
            }
        }
    }
}
