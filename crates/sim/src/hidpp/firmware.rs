//! The mouse itself: what it does with a request and with a finger.
//! Behaviour and sources: agents/logitech.md.
use super::lamps::Lamps;
use super::{Battery, Model, Setup, Unknowns, Wheel};
use ratonera_input::fake::{FakeDesktop, FakeMouse};
use ratonera_input::{
    EV_KEY, Frame, InputEvent, OutputDevice, REL_HWHEEL, REL_HWHEEL_HI_RES, REL_WHEEL,
    REL_WHEEL_HI_RES, REL_X, REL_Y,
};
use ratonera_model::clock::Time;
use ratonera_model::device::{DeviceSpec, DpiRange, Factory};
use ratonera_model::{BTN_LEFT, ButtonId, MouseButton};
use std::collections::{BTreeMap, BTreeSet};

pub const ONBOARD: u8 = 1;
pub const HOST: u8 = 2;

/// Error codes. Source: Solaar `hidpp20_constants.py:281-290`.
pub const INVALID_ARGUMENT: u8 = 2;
pub const OUT_OF_RANGE: u8 = 3;
/// For "not in this mode" where nobody has seen the answer: the button table, and what only other
/// models refuse. A G502 X PLUS says `INVALID_ARGUMENT` to the polling rate (T9).
pub const NOT_ALLOWED: u8 = 5;
const BAD_INDEX: u8 = 6;
pub const BAD_FUNCTION: u8 = 7;

/// Everything a button does when the mouse works on its own.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Stock {
    Click(u16),
    Scroll(MouseButton),
    Function(Factory),
    Nothing,
}

/// Written from the source and not from what the driver reads: libratbag `hidpp20.h`,
/// `union hidpp20_button_binding` and `HIDPP20_BUTTON_SPECIAL_*`.
impl Stock {
    fn binding(&self) -> [u8; 4] {
        let special = |function| [0x90, function, 0xFF, 0];
        match self {
            Stock::Click(code @ BTN_LEFT..=0x11F) => {
                let [high, low] = (1u16 << (code - BTN_LEFT)).to_be_bytes();
                [0x80, 1, high, low]
            }
            Stock::Scroll(MouseButton::ScrollLeft) => special(1),
            Stock::Scroll(MouseButton::ScrollRight) => special(2),
            Stock::Scroll(MouseButton::ScrollDown) => special(0x10),
            Stock::Scroll(MouseButton::ScrollUp) => special(0x11),
            Stock::Function(Factory::DpiUp) => special(3),
            Stock::Function(Factory::DpiDown) => special(4),
            Stock::Function(Factory::DpiCycle) => special(5),
            Stock::Function(Factory::DpiShift) => special(7),
            Stock::Function(Factory::NextProfile) => special(0x0A),
            Stock::Click(_) | Stock::Scroll(_) | Stock::Nothing => [0xFF; 4],
        }
    }
}

struct Button {
    /// `None` for a button that the device file does not mention.
    id: Option<ButtonId>,
    stock: Stock,
}

pub struct Firmware {
    /// The position is the feature index.
    pub features: Vec<u16>,
    unknowns: Unknowns,
    model: Model,
    buttons: Vec<Button>,
    stock_table: Vec<u8>,
    ranges: Vec<DpiRange>,
    rates_hz: Vec<u16>,
    stages: Vec<u16>,
    /// The sectors that keep the profiles.
    pub memory: Vec<Vec<u8>>,
    /// In read-only memory. What each button does as sold.
    factory_profile: Vec<u8>,
    pub profile: u8,
    unit: [u8; 10],
    name: String,

    pub mode: u8,
    pub table: Vec<u8>,
    pub spying: bool,
    pub dpi: u16,
    lift_off: u8,
    pub rate_hz: u16,
    pub stage: usize,
    shifting: bool,
    pub battery: Battery,
    pub lamps: Lamps,
    /// One bit for each slot.
    pub held: u16,
    /// Codes whose release the mouse will send, by slot.
    clicking: BTreeMap<usize, u16>,
    /// Codes that the kernel, and so the desktop, believes to be down. More than `clicking` when
    /// a release got lost.
    pub pressed: BTreeSet<u16>,
    /// Clicks that the last change of the table cut off: slot and code.
    pub cut_off: Vec<(usize, u16)>,
    desktop: FakeDesktop,
    /// Shows the same to whoever reads the node of the mouse.
    pub node: Option<FakeMouse>,
    /// Events for the host: feature, function, parameters.
    pub events: Vec<(u16, u8, [u8; 16])>,
}

impl Firmware {
    pub fn new(spec: &DeviceSpec, setup: &Setup, desktop: FakeDesktop) -> Self {
        let mut random = super::Random(setup.seed);
        let buttons = place_buttons(spec, setup.unnamed_buttons, &mut random);
        let ranges = match setup.dpi_ranges.clone() {
            list if list.is_empty() => spec.dpi.into_iter().collect(),
            list => list,
        };
        let has = |dpi: &u16| ranges.iter().any(|r| r.accepts(*dpi));
        // The stages of the stored profile of a G502 X PLUS (agents/real-devices.md) where possible.
        let mut stages: Vec<u16> = [800, 1200, 1600, 2400, 3200]
            .into_iter()
            .filter(has)
            .collect();
        if stages.is_empty() {
            stages = ranges.iter().map(|r| r.min).collect();
        }
        let left = buttons
            .iter()
            .position(|b| b.stock == Stock::Click(BTN_LEFT))
            .expect("every device file has a left button");
        let rates_hz = match spec.report_rates_hz.clone() {
            list if list.is_empty() => vec![1000],
            list => list,
        };
        let mut firmware = Firmware {
            memory: memory(&stages),
            factory_profile: stored_profile(&stages, &buttons),
            profile: 1,
            features: place_features(spec, setup, &mut random),
            unknowns: setup.unknowns,
            model: setup.model,
            stock_table: match setup.stock_table.clone() {
                Some(table) => table,
                None => stock_table(buttons.len(), left),
            },
            buttons,
            ranges,
            rates_hz,
            stages,
            unit: std::array::from_fn(|_| random.next() as u8),
            name: spec.name.clone(),
            mode: ONBOARD,
            table: vec![],
            spying: false,
            dpi: 0,
            lift_off: 1,
            rate_hz: 0,
            stage: 0,
            shifting: false,
            battery: Battery {
                percent: 47,
                charging: false,
            },
            lamps: Lamps::new(
                setup.unknowns,
                spec.leds.iter().map(|led| led.id).collect(),
                if setup.light_zones { 2 } else { 1 },
            ),
            held: 0,
            clicking: BTreeMap::new(),
            pressed: BTreeSet::new(),
            cut_off: vec![],
            desktop,
            node: None,
            events: vec![],
        };
        firmware.load_profile();
        firmware.power_on();
        firmware
    }

    /// Everything but the stored profile is forgotten.
    pub fn power_on(&mut self) {
        self.mode = ONBOARD;
        self.table = self.stock_table.clone();
        self.spying = false;
        self.held = 0;
        self.lamps.power_on();
        let (dpi, rate_hz) = (self.dpi, self.rate_hz);
        self.load_profile();
        if self.model.power_off_keeps_settings {
            (self.dpi, self.rate_hz) = (dpi, rate_hz);
        }
    }

    fn load_profile(&mut self) {
        self.lamps.load_profile();
        self.stage = 1.min(self.stages.len().saturating_sub(1));
        self.shifting = false;
        self.dpi = self.stages.get(self.stage).copied().unwrap_or(0);
        self.rate_hz = self.rates_hz.iter().copied().max().unwrap_or(1000);
    }

    pub fn doze(&mut self) {
        if !self.unknowns.sleep_keeps_mode {
            self.mode = ONBOARD;
            self.load_profile();
        }
        if !self.unknowns.sleep_keeps_table {
            self.table = self.stock_table.clone();
        }
        self.spying &= self.unknowns.sleep_keeps_mode;
        self.held = 0;
        self.lamps.doze();
        self.stop_shifting();
    }

    /// The kernel releases what a mouse held when the receiver reports that it is gone
    /// (hid-logitech-dj.c).
    pub fn let_go(&mut self) {
        self.clicking.clear();
        for code in self.pressed.clone() {
            self.emit(vec![InputEvent::key(code, false)]);
        }
    }

    fn emit(&mut self, frame: Frame) {
        for e in frame.iter().filter(|e| e.kind == EV_KEY) {
            if e.value == 0 {
                self.pressed.remove(&e.code);
            } else {
                self.pressed.insert(e.code);
            }
        }
        let node = self.node.as_ref();
        if node.is_none_or(|node| node.show(frame.clone())) {
            self.desktop.receive(OutputDevice::Mouse, frame);
        }
    }

    pub fn moved(&mut self, x: i32, y: i32) {
        let both = [(REL_X, x), (REL_Y, y)].into_iter();
        let frame: Frame = both
            .filter(|(_, by)| *by != 0)
            .map(|(axis, by)| InputEvent::rel(axis, by))
            .collect();
        if !frame.is_empty() {
            self.emit(frame);
        }
    }

    pub fn left(&self) -> u8 {
        let left = Stock::Click(BTN_LEFT);
        let at = self.buttons.iter().position(|b| b.stock == left);
        at.unwrap_or(0) as u8
    }

    pub fn count(&self) -> u8 {
        self.buttons.len() as u8
    }

    pub fn slot(&self, id: &ButtonId) -> Option<usize> {
        self.buttons.iter().position(|b| b.id.as_ref() == Some(id))
    }

    /// It clicks when the mouse works on its own.
    pub fn is_plain(&self, slot: usize) -> bool {
        matches!(self.buttons[slot].stock, Stock::Click(_))
    }

    pub fn stock_table(&self) -> &[u8] {
        &self.stock_table
    }

    // ---- The hand ----

    pub fn finger(&mut self, slot: usize, down: bool, now: Time) {
        let bit = 1 << slot;
        if (self.held & bit != 0) == down {
            return;
        }
        self.held ^= bit;
        if self.spying {
            self.tell_held();
        }
        let profile = self.profile;
        if down {
            self.pressed(slot);
        } else {
            self.released(slot);
        }
        if self.profile != profile {
            self.lamps.repaints_soon(now);
        }
    }

    fn tell_held(&mut self) {
        let [high, low] = self.held.to_be_bytes();
        self.event(0x8110, 0, &[high, low]);
    }

    pub fn event(&mut self, feature: u16, function: u8, start: &[u8]) {
        self.events.push((feature, function, params(start)));
    }

    fn pressed(&mut self, slot: usize) {
        let does = if self.mode == HOST {
            match (self.table[slot], &self.buttons[slot].stock) {
                (0, _) if self.model.zero_mutes => Stock::Nothing,
                // As reported for a G502 LIGHTSPEED: 0 stands for the number of the slot.
                (0, _) => Stock::Click(BTN_LEFT + slot as u16),
                // The table has no number for the wheel. Testers of this model disagree.
                (_, Stock::Scroll(way)) => match self.unknowns.tilt_in_host_mode {
                    Wheel::Turns => Stock::Scroll(*way),
                    Wheel::Silent => Stock::Nothing,
                },
                (number, _) => Stock::Click(BTN_LEFT + u16::from(number) - 1),
            }
        } else if self.model.spy_silences_onboard && self.spying
            || self.unknowns.mute_stays_onboard && self.table[slot] == 0
        {
            Stock::Nothing
        } else {
            self.buttons[slot].stock.clone()
        };
        match does {
            Stock::Nothing => {}
            Stock::Click(code) => {
                self.clicking.insert(slot, code);
                self.emit(vec![InputEvent::key(code, true)]);
            }
            Stock::Scroll(way) => {
                let (axis, fine, step) = match way {
                    MouseButton::ScrollLeft => (REL_HWHEEL, REL_HWHEEL_HI_RES, -1),
                    MouseButton::ScrollRight => (REL_HWHEEL, REL_HWHEEL_HI_RES, 1),
                    MouseButton::ScrollDown => (REL_WHEEL, REL_WHEEL_HI_RES, -1),
                    _ => (REL_WHEEL, REL_WHEEL_HI_RES, 1),
                };
                self.emit(vec![
                    InputEvent::rel(axis, step),
                    InputEvent::rel(fine, 120 * step),
                ]);
            }
            Stock::Function(factory) => self.factory(factory),
        }
    }

    fn released(&mut self, slot: usize) {
        if let Some(code) = self.clicking.remove(&slot) {
            self.emit(vec![InputEvent::key(code, false)]);
        }
        if self.buttons[slot].stock == Stock::Function(Factory::DpiShift) {
            self.stop_shifting();
        }
    }

    /// In host mode the DPI is the host's business, and nothing is told about it
    /// (agents/logitech.md, "0x8100").
    fn stop_shifting(&mut self) {
        let was_shifting = std::mem::take(&mut self.shifting);
        if was_shifting && self.mode == ONBOARD && self.unknowns.shift_is_told {
            self.show_stage();
        }
    }

    fn factory(&mut self, function: Factory) {
        let last = self.stages.len().saturating_sub(1);
        match function {
            Factory::DpiUp => self.stage = (self.stage + 1).min(last),
            Factory::DpiDown => self.stage = self.stage.saturating_sub(1),
            Factory::DpiCycle => self.stage = (self.stage + 1) % (last + 1),
            Factory::DpiShift => self.shifting = true,
            Factory::NextProfile => {
                self.profile = self.profile % PROFILES + 1;
                self.load_profile();
                self.event(0x8100, 0, &[0, self.profile]);
                return;
            }
        }
        self.show_stage();
    }

    fn show_stage(&mut self) {
        if self.shifting && !self.unknowns.shift_is_told {
            return;
        }
        let stage = if self.shifting { 0 } else { self.stage };
        self.dpi = self.stages.get(stage).copied().unwrap_or(self.dpi);
        self.event(0x8100, 1, &[stage as u8]);
    }

    /// What the pointer does, which is not always what the mouse says.
    pub fn felt_dpi(&self) -> u16 {
        let slow = self.stages.first().filter(|_| self.shifting);
        slow.copied().unwrap_or(self.dpi)
    }

    pub fn set_battery(&mut self, battery: Battery) {
        self.battery = battery;
        for feature in [0x1000, 0x1001, 0x1004] {
            if self.features.contains(&feature) {
                self.event(feature, 0, &self.battery_report(feature));
            }
        }
    }

    fn battery_report(&self, feature: u16) -> [u8; 4] {
        let Battery { percent, charging } = self.battery;
        match feature {
            0x1000 => [percent, 0, charging.into(), 0],
            // Any voltage will do.
            0x1001 => [0x0F, 0xA0, u8::from(charging) << 7, 0],
            _ => {
                let level = match percent {
                    0..=10 => 1,
                    11..=30 => 2,
                    31..=80 => 4,
                    _ => 8,
                };
                [percent, level, charging.into(), charging.into()]
            }
        }
    }

    // ---- The protocol ----

    /// The answer, or an error code.
    pub fn call(
        &mut self,
        index: u8,
        function: u8,
        p: &[u8; 16],
        now: Time,
    ) -> Result<[u8; 16], u8> {
        let feature = *self.features.get(usize::from(index)).ok_or(BAD_INDEX)?;
        let wanted = u16::from_be_bytes([p[0], p[1]]);
        let count = self.buttons.len();
        let answer = match (feature, function) {
            (0x0000, 0) => {
                let at = self.features.iter().position(|f| *f == wanted);
                params(&[at.unwrap_or(0) as u8])
            }
            (0x0000, 1) => params(&[4, 2, p[2]]),
            (0x0001, 0) => params(&[self.features.len() as u8 - 1]),
            (0x0001, 1) => {
                let at = self.features.get(usize::from(p[0]));
                params(&at.ok_or(OUT_OF_RANGE)?.to_be_bytes())
            }
            (0x0003, 0) => {
                let mut r = [0; 16];
                r[0] = 2;
                r[1..5].copy_from_slice(&self.unit[..4]);
                r[7..13].copy_from_slice(&self.unit[4..]);
                r
            }
            // As a G502 X PLUS says (agents/real-devices.md).
            (0x0003, 1) if p[0] == 0 => params(b"\0MPM\x27\0\0\x16"),
            (0x0003, 1) if p[0] == 1 => params(b"\x01BL1\x42\0\0\x16"),
            (0x0005, 0) => params(&[self.name.len() as u8]),
            (0x0005, 1) => {
                let rest = self.name.as_bytes().get(usize::from(p[0])..);
                let rest = rest.ok_or(OUT_OF_RANGE)?;
                params(&rest[..rest.len().min(16)])
            }
            (0x0005, 2) => params(&[3]),
            (0x1000 | 0x1001, 0) => params(&self.battery_report(feature)),
            (0x1004, 0) => params(&[0x0F, 2]),
            (0x1004, 1) => params(&self.battery_report(feature)),
            (0x2201, 1) => self.dpi_page(p[2], 1),
            (0x2202, 2) => self.dpi_page(p[2], 3),
            (0x2202, 1) => params(&[0, 0, 0b11]),
            (0x2201, 2) => {
                let [high, low] = self.dpi.to_be_bytes();
                params(&[0, high, low, high, low])
            }
            (0x2202, 5) => {
                let [high, low] = self.dpi.to_be_bytes();
                let x_and_y = [0, high, low, high, low, high, low, high, low, self.lift_off];
                params(&x_and_y)
            }
            (0x2201, 3) | (0x2202, 6) => {
                let dpi = u16::from_be_bytes([p[1], p[2]]);
                if p[0] != 0 || !self.ranges.iter().any(|r| r.accepts(dpi)) {
                    return Err(OUT_OF_RANGE);
                }
                if feature == 0x2202 && (p[3..5] != p[1..3] || p[5] != self.lift_off) {
                    // Allowed by the mouse, but it would change what nobody asked to change.
                    return Err(INVALID_ARGUMENT);
                }
                if self.mode != HOST && !self.model.dpi_onboard {
                    return Err(NOT_ALLOWED);
                }
                self.dpi = dpi;
                *p
            }
            (0x8060, 0) => {
                let bits = self
                    .rates_hz
                    .iter()
                    .fold(0, |b, hz| b | 1 << (1000 / hz - 1));
                params(&[bits])
            }
            (0x8060, 1) => params(&[(1000 / self.rate_hz) as u8]),
            (0x8061, 1) => {
                let known = (0..).zip(EXTENDED_HZ);
                let ours = known.filter(|(_, hz)| self.rates_hz.contains(hz));
                let bits = ours.fold(0u16, |bits, (at, _)| bits | 1 << at);
                params(&bits.to_be_bytes())
            }
            (0x8061, 2) => {
                let at = EXTENDED_HZ.iter().position(|hz| *hz == self.rate_hz);
                params(&[at.unwrap_or(0) as u8])
            }
            (0x8060, 2) | (0x8061, 3) => {
                let hz = match feature {
                    0x8060 => 1000u16.checked_div(p[0].into()),
                    _ => EXTENDED_HZ.get(usize::from(p[0])).copied(),
                };
                let hz = hz.filter(|hz| self.rates_hz.contains(hz));
                let hz = hz.ok_or(INVALID_ARGUMENT)?;
                if self.mode != HOST && !self.model.rate_onboard {
                    return Err(INVALID_ARGUMENT);
                }
                self.rate_hz = hz;
                *p
            }
            (0x8100, 0) => {
                // Memory, profile and macro format. That of the profile is 5 in a G502 X PLUS (P1).
                let sectors = self.memory.len() as u8;
                let (slots, size) = (SLOTS, SECTOR as u8);
                params(&[1, 5, 1, slots, 1, count as u8, sectors, 0, size, 0b1010])
            }
            (0x8100, 1) => {
                let leaves = self.mode == HOST && p[0] == ONBOARD;
                if self.mode != p[0] {
                    self.lamps.repaints_soon(now);
                }
                self.mode = p[0];
                if leaves && self.model.leaving_loads_profile {
                    let step = self.stage;
                    self.load_profile();
                    if self.unknowns.leaving_keeps_step {
                        self.stage = step;
                        self.dpi = self.stages.get(step).copied().unwrap_or(self.dpi);
                    }
                }
                params(&[])
            }
            (0x8100, 2) => params(&[self.mode]),
            // No profile is in force in host mode.
            (0x8100, 4) => params(&[0, if self.mode == HOST { 0 } else { self.profile }]),
            (0x8100, 11) => {
                let shown = self.shifting && self.unknowns.shift_is_told;
                params(&[if shown { 0 } else { self.stage as u8 }])
            }
            (0x8100, 5) => {
                let at = usize::from(u16::from_be_bytes([p[2], p[3]]));
                let factory = (wanted == 0x0101).then_some(&self.factory_profile);
                let sector = factory.or_else(|| self.memory.get(usize::from(wanted)));
                params(
                    sector
                        .and_then(|s| s.get(at..at + 16))
                        .ok_or(OUT_OF_RANGE)?,
                )
            }
            (0x8110, 0) => params(&[count as u8]),
            (0x8110, 1) => {
                self.spying = true;
                if self.model.spy_tells_at_once {
                    self.tell_held();
                }
                params(&[])
            }
            (0x8110, 2) => {
                self.spying = false;
                params(&[])
            }
            (0x8110, 3) if self.mode != HOST && !self.model.table_readable_onboard => [0; 16],
            (0x8110, 3) => params(&self.table),
            (0x8110, 4) => {
                if self.mode != HOST {
                    return Err(NOT_ALLOWED);
                }
                self.change_table(p[..count].to_vec());
                params(&[])
            }
            (0x8070 | 0x8071 | 0x8081, _) => {
                let hosted = self.mode == HOST;
                return self.lamps.call(feature, function, p, now, hosted);
            }
            _ => return Err(BAD_FUNCTION),
        };
        Ok(answer)
    }

    fn change_table(&mut self, table: Vec<u8>) {
        if self.unknowns.muting_loses_release {
            // The desktop is left with a button that never goes up.
            let cut_off = self.clicking.extract_if(.., |slot, _| table[*slot] == 0);
            self.cut_off = cut_off.collect();
        }
        self.table = table;
    }

    /// The list goes on in the next page wherever this one ends.
    fn dpi_page(&self, page: u8, start: usize) -> [u8; 16] {
        let mut list: Vec<u16> = vec![];
        for r in &self.ranges {
            if list.last() != Some(&r.min) {
                list.push(r.min);
            }
            if r.min < r.max {
                list.extend([0xE000 | r.step, r.max]);
            }
        }
        let bytes = list.into_iter().flat_map(u16::to_be_bytes);
        let room = 16 - start;
        let mut answer = [0; 16];
        let page: Vec<u8> = bytes.skip(usize::from(page) * room).take(room).collect();
        answer[start..start + page.len()].copy_from_slice(&page);
        answer
    }
}

/// Bytes in a sector of the stored profiles, as on a G502 X PLUS (agents/real-devices.md).
const SECTOR: usize = 255;
const SECTORS: usize = 16;
/// Room for profiles, and those that a G502 X PLUS has turned on (agents/real-devices.md).
const SLOTS: u8 = 5;
const PROFILES: u8 = 2;

const EXTENDED_HZ: [u16; 7] = [125, 250, 500, 1000, 2000, 4000, 8000];

pub fn params(start: &[u8]) -> [u8; 16] {
    let mut p = [0; 16];
    p[..start.len()].copy_from_slice(start);
    p
}

/// Every feature the device file implies, and those we must stay away from, in an order that
/// depends on the seed. A program that remembers an index from another mouse fails here.
fn place_features(spec: &DeviceSpec, setup: &Setup, random: &mut super::Random) -> Vec<u16> {
    let mut features = vec![
        0x0001,
        0x0003,
        0x0005,
        0x1D4B,
        0x0020,
        setup.battery_feature,
        0x2121,
        0x8100,
        0x8110,
        0x1500,
        0x00D0,
        0x1802,
        0x1806,
        0x1805,
        0x1E00,
    ];
    if spec.dpi.is_some() || !setup.dpi_ranges.is_empty() {
        features.push(if setup.extended { 0x2202 } else { 0x2201 });
    }
    if !spec.report_rates_hz.is_empty() {
        features.push(if setup.extended { 0x8061 } else { 0x8060 });
    }
    if !spec.leds.is_empty() {
        features.extend(if setup.light_zones {
            &[0x8070][..]
        } else {
            &[0x8071, 0x8081]
        });
    }
    features.retain(|f| !setup.without.contains(f));
    random.shuffle(&mut features);
    features.insert(0, 0x0000);
    features
}

/// By `spy_bit`; a button without one gets any free slot.
fn place_buttons(spec: &DeviceSpec, unnamed: u8, random: &mut super::Random) -> Vec<Button> {
    let bits = spec.buttons.iter().filter_map(|b| b.spy_bit);
    let count = (spec.buttons.len() + usize::from(unnamed))
        .max(bits.max().map_or(0, |bit| usize::from(bit) + 1));
    let mut slots: Vec<Option<Button>> = (0..count).map(|_| None).collect();
    let mut free: Vec<usize> = (0..count)
        .filter(|at| !spec.buttons.iter().any(|b| b.spy_bit == Some(*at as u8)))
        .collect();
    random.shuffle(&mut free);
    for b in &spec.buttons {
        let at = b.spy_bit.map(usize::from).or_else(|| free.pop());
        let stock = match (b.code(), b.native, b.factory) {
            (Some(code), ..) => Stock::Click(code),
            (_, Some(way), _) => Stock::Scroll(way),
            (.., Some(function)) => Stock::Function(function),
            _ => Stock::Nothing,
        };
        slots[at.expect("there are enough slots")] = Some(Button {
            id: Some(b.id.clone()),
            stock,
        });
    }
    let unnamed = || Button {
        id: None,
        stock: Stock::Nothing,
    };
    slots
        .into_iter()
        .map(|b| b.unwrap_or_else(unnamed))
        .collect()
}

/// Polling rate, first step, step of DPI shift, five steps with the low byte first, and from byte 32
/// four bytes for each button; the rest is not filled in. `sealed` adds the checksum (CRC-CCITT) at the end. Source: Solaar `hidpp20.py`,
/// `OnboardProfile.from_bytes` and `to_bytes`.
fn stored_profile(stages: &[u16], buttons: &[Button]) -> Vec<u8> {
    let first = 1.min(stages.len().saturating_sub(1)) as u8;
    let mut bytes = vec![1, first, 0];
    let steps = stages.iter().copied().chain(std::iter::repeat(0));
    bytes.extend(steps.take(5).flat_map(u16::to_le_bytes));
    if !buttons.is_empty() {
        bytes.resize(32, 0);
        bytes.extend(buttons.iter().take(16).flat_map(|b| b.stock.binding()));
    }
    sealed(bytes)
}

/// A list of the profiles in the first sector, each profile that is turned on in the next, and
/// nothing in the rest.
/// Source of the list: Solaar `hidpp20.py`, `OnboardProfiles.get_profile_headers`.
fn memory(stages: &[u16]) -> Vec<Vec<u8>> {
    let entry = |n| [0, n, u8::from(n <= PROFILES), 0];
    let list = (1..=SLOTS).flat_map(entry).collect();
    let mut memory = vec![sealed(list)];
    memory.extend((0..PROFILES).map(|_| stored_profile(stages, &[])));
    memory.resize(SECTORS, vec![0xFF; SECTOR]);
    memory
}

fn sealed(mut bytes: Vec<u8>) -> Vec<u8> {
    bytes.resize(SECTOR - 2, 0xFF);
    let mut crc = 0xFFFFu16;
    for byte in &bytes {
        crc ^= u16::from(*byte) << 8;
        for _ in 0..8 {
            let carry = crc >> 15 == 1;
            crc = crc << 1 ^ if carry { 0x1021 } else { 0 };
        }
    }
    bytes.extend(crc.to_be_bytes());
    bytes
}

/// `01 02 03 ..`, as read from a G502 X (OpenLogi, `spy.rs:204-222`). For a mouse whose left
/// button is not in the first slot, the two numbers change places.
fn stock_table(count: usize, left: usize) -> Vec<u8> {
    let mut table: Vec<u8> = (1..=count as u8).collect();
    table.swap(0, left);
    table
}
