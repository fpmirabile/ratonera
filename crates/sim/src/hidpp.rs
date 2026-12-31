//! A Logitech mouse and its receiver, made from any HID++ device file. It speaks raw reports, so
//! everything above the `read` and `write` calls of the real driver runs unchanged.
//!
//! What it proves is limited by what we know. By default it does what the real G502 X PLUS did
//! (agents/real-devices.md). Where nobody has seen it, `Unknowns` has a switch, and code must
//! work with both positions. Mice of other models may differ in what is known of this one: `Model`.
mod firmware;
mod lamps;
mod rules;

use firmware::Firmware;
pub use lamps::Glow;
use ratonera_input::fake::{FakeDesktop, FakeMouse};
use ratonera_model::clock::{Clock, FakeClock, Time};
use ratonera_model::device::{DeviceSpec, DpiRange};
use ratonera_model::{Bus, ButtonId, MouseId};
use ratonera_proto::hidpp::{PressedButtons, Transport};
use ratonera_proto::{Error, Result};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

/// Behaviour that nobody has measured on a G502 X PLUS, or on which the sources disagree. The names
/// in brackets are the tests on real hardware that decide (agents/real-devices.md).
/// The default is what most sources say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unknowns {
    /// A silenced button stays dead after leaving host mode (T3b). The table was always handed
    /// back first, so the real mouse has not shown it.
    pub mute_stays_onboard: bool,
    /// Silencing a button that is down swallows its release (T8).
    pub muting_loses_release: bool,
    pub tilt_in_host_mode: Wheel,
    /// Leaving host mode returns to the DPI step chosen before, not to the first one of the stored
    /// profile. A G502 X PLUS gave back step 2, but nobody noted which of the two that was (P5).
    pub leaving_keeps_step: bool,
    /// Holding DPI shift is told as a step, and the DPI that can be read changes. If not, only the
    /// pointer gets slower (P12).
    pub shift_is_told: bool,
    /// Host mode survives sleep (S1).
    pub sleep_keeps_mode: bool,
    /// The button table survives sleep (S1).
    pub sleep_keeps_table: bool,
    pub asleep: Asleep,
    /// A colour that was set as "not stored" is stored all the same (P6).
    pub colour_survives_power_off: bool,
    /// The same for a picture with a colour for each light, which has a mark of its own (P7).
    pub picture_survives_power_off: bool,
    /// What is stored like that is seen also while the mouse is on its own. If not, only in host
    /// mode. Without one of the two above there is no difference, so it is not in `each`.
    pub stored_shows_onboard: bool,
    /// The lights can be changed only in host mode (P7).
    pub lights_need_host_mode: bool,
    /// Colours for each light are shown only after the preparing step (P7).
    pub lights_need_readying: bool,
    /// Some time after a change of its mode or profile, and after waking up, it paints its own light
    /// over what was set meanwhile.
    pub repaints_its_own: bool,
    /// An effect that comes while the lights save power is accepted and not shown.
    pub waits_for_power: bool,
    /// It answers late when we let go of the lights, and other questions meanwhile.
    pub lets_go_late: bool,
    /// Our colour stays when we let go of the lights, until the mouse loads its profile (P11).
    pub release_keeps_colour: bool,
    /// Lights that nobody holds go off by themselves also in host mode (P11).
    pub rests_alone_in_host_mode: bool,
    /// Whoever holds the lights keeps the mouse from going to sleep (P11).
    pub claim_keeps_awake: bool,
    /// The claim and the colours survive sleep (S1).
    pub sleep_keeps_lights: bool,
    /// It says that it lies still also if it already did when it was asked (P7).
    pub tells_rest_late: bool,
    /// What the driver still hears while a program holds the input node (libratbag issue 1831).
    /// Matters only to who does that, so it is not in `each`.
    pub while_grabbed: WhileGrabbed,
}

/// What is known of the G502 X PLUS but may be otherwise in mice that nobody has measured. The default is
/// that mouse, and the names in brackets are the tests that showed it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Model {
    /// Outside host mode the button table is answered as it is, not with zeros (P1).
    pub table_readable_onboard: bool,
    /// 0 silences a button. If not, it stands for the number of the slot, and no program can hold
    /// that button back (T3). So it was reported for a G502 LIGHTSPEED.
    pub zero_mutes: bool,
    /// Turning on the button reports kills all clicks while the mouse is on its own (T1).
    pub spy_silences_onboard: bool,
    /// Turning on the button reports sends the current state at once (T2).
    pub spy_tells_at_once: bool,
    /// Leaving host mode loads the stored profile with its DPI and polling rate (P5).
    pub leaving_loads_profile: bool,
    /// DPI can be set outside host mode (P5).
    pub dpi_onboard: bool,
    /// The polling rate can be set outside host mode (T9).
    pub rate_onboard: bool,
    /// DPI and polling rate are still there after switching the mouse off and on (P5).
    pub power_off_keeps_settings: bool,
}

impl Default for Model {
    fn default() -> Self {
        Model {
            table_readable_onboard: true,
            zero_mutes: true,
            spy_silences_onboard: false,
            spy_tells_at_once: false,
            leaving_loads_profile: true,
            dpi_onboard: true,
            rate_onboard: false,
            power_off_keeps_settings: false,
        }
    }
}

impl Model {
    /// A G502 X PLUS with one thing turned the other way. `zero_mutes` is left out, because with it off
    /// taking over a button cannot work at all.
    fn others() -> Vec<(&'static str, Model)> {
        let one = |change: fn(&mut Model)| {
            let mut m = Model::default();
            change(&mut m);
            m
        };
        vec![
            (
                "table_readable_onboard",
                one(|m| m.table_readable_onboard = false),
            ),
            (
                "spy_silences_onboard",
                one(|m| m.spy_silences_onboard = true),
            ),
            ("spy_tells_at_once", one(|m| m.spy_tells_at_once = true)),
            (
                "leaving_loads_profile",
                one(|m| m.leaving_loads_profile = false),
            ),
            ("dpi_onboard", one(|m| m.dpi_onboard = false)),
            ("rate_onboard", one(|m| m.rate_onboard = true)),
            (
                "power_off_keeps_settings",
                one(|m| m.power_off_keeps_settings = true),
            ),
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhileGrabbed {
    Everything,
    /// Not what the mouse says by itself, such as its buttons.
    Answers,
    Nothing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wheel {
    Turns,
    Silent,
}

/// What a request to a sleeping mouse gets (P3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asleep {
    Silence,
    /// The receiver answers with error 9.
    Unreachable,
    /// The request wakes the mouse, but gets lost.
    Wakes,
}

impl Default for Unknowns {
    fn default() -> Self {
        Unknowns {
            mute_stays_onboard: true,
            muting_loses_release: true,
            tilt_in_host_mode: Wheel::Silent,
            leaving_keeps_step: false,
            shift_is_told: true,
            sleep_keeps_mode: true,
            sleep_keeps_table: true,
            asleep: Asleep::Silence,
            colour_survives_power_off: false,
            picture_survives_power_off: false,
            stored_shows_onboard: true,
            lights_need_host_mode: false,
            lights_need_readying: true,
            repaints_its_own: true,
            waits_for_power: true,
            lets_go_late: true,
            release_keeps_colour: false,
            rests_alone_in_host_mode: true,
            claim_keeps_awake: false,
            sleep_keeps_lights: false,
            tells_rest_late: true,
            while_grabbed: WhileGrabbed::Everything,
        }
    }
}

impl Unknowns {
    /// The default, and the default with each switch turned the other way.
    pub fn each() -> Vec<(&'static str, Unknowns)> {
        let one = |change: fn(&mut Unknowns)| {
            let mut u = Unknowns::default();
            change(&mut u);
            u
        };
        vec![
            ("default", one(|_| {})),
            ("mute_stays_onboard", one(|u| u.mute_stays_onboard = false)),
            (
                "muting_loses_release",
                one(|u| u.muting_loses_release = false),
            ),
            (
                "tilt_in_host_mode",
                one(|u| u.tilt_in_host_mode = Wheel::Turns),
            ),
            ("sleep_keeps_mode", one(|u| u.sleep_keeps_mode = false)),
            ("sleep_keeps_table", one(|u| u.sleep_keeps_table = false)),
            (
                "sleep keeps nothing",
                one(|u| {
                    u.sleep_keeps_mode = false;
                    u.sleep_keeps_table = false;
                }),
            ),
            ("leaving_keeps_step", one(|u| u.leaving_keeps_step = true)),
            ("shift_is_told", one(|u| u.shift_is_told = false)),
            (
                "asleep: unreachable",
                one(|u| u.asleep = Asleep::Unreachable),
            ),
            ("asleep: wakes", one(|u| u.asleep = Asleep::Wakes)),
            (
                "colour_survives_power_off",
                one(|u| u.colour_survives_power_off = true),
            ),
            (
                "picture_survives_power_off",
                one(|u| u.picture_survives_power_off = true),
            ),
            (
                "lights_need_host_mode",
                one(|u| u.lights_need_host_mode = true),
            ),
            (
                "lights_need_readying",
                one(|u| u.lights_need_readying = false),
            ),
            ("repaints_its_own", one(|u| u.repaints_its_own = false)),
            ("waits_for_power", one(|u| u.waits_for_power = false)),
            ("lets_go_late", one(|u| u.lets_go_late = false)),
            (
                "release_keeps_colour",
                one(|u| u.release_keeps_colour = true),
            ),
            (
                "rests_alone_in_host_mode",
                one(|u| u.rests_alone_in_host_mode = false),
            ),
            ("claim_keeps_awake", one(|u| u.claim_keeps_awake = true)),
            ("sleep_keeps_lights", one(|u| u.sleep_keeps_lights = true)),
            ("tells_rest_late", one(|u| u.tells_rest_late = false)),
        ]
    }
}

/// What the device file does not say about the mouse to build.
#[derive(Debug, Clone)]
pub struct Setup {
    /// Decides the order of the features, the slots of buttons without `spy_bit`, and who this
    /// mouse is: two mice need two seeds.
    pub seed: u64,
    pub unknowns: Unknowns,
    pub model: Model,
    /// The slot in the receiver, or `None` for a cable.
    pub slot: Option<u8>,
    /// 0x1000, 0x1001 or 0x1004.
    pub battery_feature: u16,
    /// 0x2202 and 0x8061 instead of 0x2201 and 0x8060.
    pub extended: bool,
    /// Two zones of lights in 0x8070 instead of 0x8071 and 0x8081, as older mice have.
    pub light_zones: bool,
    /// Instead of the one range in the file.
    pub dpi_ranges: Vec<DpiRange>,
    pub without: Vec<u16>,
    /// Buttons that the device file does not mention.
    pub unnamed_buttons: u8,
    /// The button table after switching the mouse on. Usually `01 02 03 ..`.
    pub stock_table: Option<Vec<u8>>,
    /// The exception: Linux says which buttons are down (`Transport::pressed`). Off by default,
    /// because the real program may lack the permission to ask, and must work without. Off, the
    /// first press after a take-over, if it is a reassigned button that Linux normally sees, still
    /// does what it does in the mouse.
    pub kernel_tells: bool,
}

impl Default for Setup {
    fn default() -> Self {
        Setup {
            seed: 1,
            unknowns: Unknowns::default(),
            model: Model::default(),
            slot: Some(1),
            battery_feature: 0x1004,
            extended: false,
            light_zones: false,
            dpi_ranges: vec![],
            without: vec![],
            unnamed_buttons: 0,
            stock_table: None,
            kernel_tells: false,
        }
    }
}

impl Setup {
    /// A G502 X PLUS with every unknown both ways, and mice that differ from it in one known thing.
    pub fn each() -> Vec<(&'static str, Setup)> {
        let ours = Unknowns::each().into_iter();
        let ours = ours.map(|(name, unknowns)| (name, unknowns.into()));
        let others = Model::others().into_iter();
        let others = others.map(|(name, model)| (name, model.into()));
        ours.chain(others).collect()
    }
}

impl From<Unknowns> for Setup {
    fn from(unknowns: Unknowns) -> Self {
        Setup {
            unknowns,
            ..Setup::default()
        }
    }
}

impl From<Model> for Setup {
    fn from(model: Model) -> Self {
        Setup {
            model,
            ..Setup::default()
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Battery {
    pub percent: u8,
    pub charging: bool,
}

/// Something that happens to the mouse from outside.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Wakes the mouse if necessary.
    Press(ButtonId),
    Release(ButtonId),
    Sleep,
    /// Moving the mouse is enough. Also moves one that is awake.
    Wake,
    /// By so many counts. Wakes the mouse if necessary, and the desktop gets it as from any mouse.
    Move {
        x: i32,
        y: i32,
    },
    SwitchOff,
    SwitchOn,
    /// The receiver, or the cable of a wired mouse.
    Unplug,
    PlugIn,
    /// The receiver now has another mouse of the same model in this slot.
    Replace(u64),
    Battery(Battery),
    /// Another program calls a function of the mouse. It is not held to our rules.
    Foreign {
        feature: u16,
        function: u8,
        params: Vec<u8>,
        software: u8,
    },
    /// The receiver says again that the link is up.
    LinkUp,
    /// Bytes that arrive for no reason.
    Noise(Vec<u8>),
}

impl Action {
    pub fn press(id: &str) -> Self {
        Action::Press(id.into())
    }

    pub fn release(id: &str) -> Self {
        Action::Release(id.into())
    }

    pub fn foreign_mode(mode: u8) -> Self {
        Action::Foreign {
            feature: 0x8100,
            function: 1,
            params: vec![mode],
            // Solaar's.
            software: 0x0B,
        }
    }
}

/// Something that goes wrong with one request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    /// The mouse never gets it.
    RequestLost,
    /// The mouse does it, and we never know.
    ReplyLost,
    Late(Duration),
    Twice,
    /// HID++ 2.0 error with this code; 8 is "busy".
    Refused(u8),
    /// HID++ 1.0 error with this code; 4, 8 and 9 mean "out of reach".
    OldError(u8),
    /// It says yes and does nothing.
    Ignored,
    /// It does nothing and answers this.
    Answers(Vec<u8>),
    /// Happens between the request and its answer.
    First(Action),
}

struct Planned {
    feature: u16,
    function: u8,
    skip: u32,
    times: u32,
    fault: Fault,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Power {
    Awake,
    Asleep,
    Off,
}

struct World {
    clock: FakeClock,
    firmware: Firmware,
    spec: DeviceSpec,
    setup: Setup,
    desktop: FakeDesktop,
    power: Power,
    plugged: bool,
    /// Requests that still fail after waking up.
    drowsy: u8,
    link_messages: bool,
    lag: Duration,
    /// When the last report that lags arrives. None overtakes it.
    lags_until: Time,
    script: VecDeque<(Time, Action)>,
    faults: Vec<Planned>,
    /// Reports on their way to the program, by time and order.
    to_host: BTreeMap<(Time, u64), Vec<u8>>,
    order: u64,
    connection: u64,
    violations: Vec<String>,
    writes: Vec<(u16, u8, [u8; 16])>,
    requests: u64,
    unforeseen: BTreeSet<u16>,
}

/// A request takes this long there and back: half of those to a G502 X PLUS took no longer, and the longest
/// 13 ms (P4). Nobody has measured how long a report of the mouse is on its way, only that Linux has
/// the click before it (T1).
const ROUND_TRIP: Duration = Duration::from_millis(9);
/// What hidraw keeps for a program that does not read; newer reports are lost (hidraw.h).
const QUEUE: usize = 64;
/// Software ids of others: the mouse itself, the kernel, logiops, OpenMouse, OpenRGB, libratbag,
/// LGSTrayEx, Solaar, G HUB, and the firmware (agents/logitech.md, "Messages").
const TAKEN_IDS: [u8; 11] = [0, 1, 2, 3, 5, 7, 8, 0x0A, 0x0B, 0x0D, 0x0F];
/// 046d:c547, the receiver of the G502 X PLUS.
const RECEIVER: u16 = 0xC547;

/// The test keeps this; clones are the same mouse.
#[derive(Clone)]
pub struct SimMouse(Arc<Mutex<World>>);

impl SimMouse {
    /// Panics if the device file is not one of this family.
    pub fn new(spec: &DeviceSpec, setup: Setup, clock: FakeClock, desktop: FakeDesktop) -> Self {
        assert_eq!(spec.family, Some(ratonera_model::device::Family::Hidpp));
        SimMouse(Arc::new(Mutex::new(World {
            firmware: Firmware::new(spec, &setup, desktop.clone()),
            clock,
            spec: spec.clone(),
            setup,
            desktop,
            power: Power::Awake,
            plugged: true,
            drowsy: 0,
            link_messages: true,
            lag: Duration::ZERO,
            lags_until: Time::ZERO,
            script: VecDeque::new(),
            faults: vec![],
            to_host: BTreeMap::new(),
            order: 0,
            connection: 0,
            violations: vec![],
            writes: vec![],
            requests: 0,
            unforeseen: BTreeSet::new(),
        })))
    }

    fn world(&self) -> MutexGuard<'_, World> {
        let mut w = self.0.lock().unwrap();
        w.catch_up();
        w
    }

    /// What `discovery` would say.
    pub fn id(&self) -> MouseId {
        let w = self.world();
        let number = |ids: &[String]| {
            let product = ids.first().and_then(|id| id.split_once(':'));
            product.map(|(_, p)| u16::from_str_radix(p, 16).expect("checked by the device file"))
        };
        let (product, child) = match w.setup.slot {
            Some(_) => (RECEIVER, number(&w.spec.matches.receiver)),
            None => (number(&w.spec.matches.usb).unwrap_or(0), None),
        };
        MouseId {
            bus: Bus::Usb,
            vendor: 0x046D,
            product,
            child,
        }
    }

    pub fn device(&self) -> u8 {
        self.world().device()
    }

    /// What a program gets when it opens the node. The one before stops working, as if its
    /// program had died.
    pub fn connect(&self) -> SimTransport {
        let mut w = self.world();
        w.to_host.clear();
        w.connection += 1;
        SimTransport {
            woken: false,
            connection: w.connection,
            mouse: self.clone(),
        }
    }

    /// The input node of this mouse, for programs that read it, or take it from the desktop. All that
    /// Linux gets from the mouse goes there, in host mode too.
    pub fn shows_on(&self, node: FakeMouse) {
        self.world().firmware.node = Some(node);
    }

    /// When `SimTransport::recv` has something next, for whoever really waits for it.
    pub fn next(&self) -> Option<Time> {
        let w = self.world();
        let arrives = w.to_host.keys().next().map(|(at, _)| *at);
        [arrives, w.happens()].into_iter().flatten().min()
    }

    /// Now.
    pub fn act(&self, action: Action) {
        self.world().act(action);
    }

    /// At this time, also in the middle of a call.
    pub fn script(&self, at: Time, action: Action) {
        let mut w = self.world();
        let place = w.script.partition_point(|(other, _)| *other <= at);
        w.script.insert(place, (at, action));
    }

    /// The next `times` calls of this function after `skip` normal ones.
    pub fn fault(&self, feature: u16, function: u8, skip: u32, times: u32, fault: Fault) {
        self.world().faults.push(Planned {
            feature,
            function,
            skip,
            times,
            fault,
        });
    }

    pub fn clear_faults(&self) {
        self.world().faults.clear();
    }

    /// Whether the receiver reports that the link goes up and down.
    pub fn link_messages(&self, on: bool) {
        self.world().link_messages = on;
    }

    /// A crowded radio: from now on all that the mouse itself says comes so much later, in the order
    /// in which it was said. The receiver is near, and its own messages are not affected.
    pub fn lag(&self, by: Duration) {
        self.world().lag = by;
    }

    // ---- What a person or another program could find out ----

    pub fn dpi(&self) -> u16 {
        self.world().firmware.felt_dpi()
    }

    /// Which of the DPI steps, from 0.
    pub fn dpi_step(&self) -> usize {
        self.world().firmware.stage
    }

    /// Which of the stored profiles, from 1.
    pub fn profile(&self) -> u8 {
        self.world().firmware.profile
    }

    pub fn report_rate_hz(&self) -> u16 {
        self.world().firmware.rate_hz
    }

    /// A program or the mouse itself writes into the memory that keeps the profiles.
    pub fn scribble(&self, sector: usize) {
        self.world().firmware.memory[sector][20] ^= 1;
    }

    /// What a person sees.
    pub fn glow(&self) -> Glow {
        let w = self.world();
        let hosted = w.firmware.mode == firmware::HOST;
        w.firmware.lamps.glow(w.clock.now(), hosted)
    }

    /// A program holds the lights.
    pub fn lights_are_claimed(&self) -> bool {
        self.world().firmware.lamps.is_claimed()
    }

    /// How many pictures of single lights were shown.
    pub fn pictures(&self) -> u64 {
        self.world().firmware.lamps.pictures
    }

    pub fn is_asleep(&self) -> bool {
        self.world().power == Power::Asleep
    }

    pub fn is_on_its_own(&self) -> bool {
        self.world().firmware.mode == firmware::ONBOARD
    }

    /// Linux codes that the desktop believes this mouse holds down.
    pub fn pressed(&self) -> BTreeSet<u16> {
        self.world().firmware.pressed.clone()
    }

    /// Codes left down by a new button table in the two cases that no program can know of without
    /// asking the kernel. The report about the press was still on its way. Or the button is one
    /// that Linux normally never sees, such as DPI shift: in host mode with the stock table it
    /// clicks as the number that stands there, and nobody listened yet when it was pressed.
    pub fn unforeseen(&self) -> BTreeSet<u16> {
        self.world().unforeseen.clone()
    }

    pub fn is_spied_on(&self) -> bool {
        self.world().firmware.spying
    }

    pub fn table(&self) -> Vec<u8> {
        self.world().firmware.table.clone()
    }

    /// The table after switching the mouse on.
    pub fn stock_table(&self) -> Vec<u8> {
        self.world().firmware.stock_table().to_vec()
    }

    /// Where this mouse keeps the feature. No program may know that without asking.
    pub fn index_of(&self, feature: u16) -> Option<u8> {
        let w = self.world();
        let at = w.firmware.features.iter().position(|f| *f == feature);
        at.map(|at| at as u8)
    }

    /// Everything our program sent that must never be sent. Every test ends by checking that this
    /// is empty.
    pub fn violations(&self) -> Vec<String> {
        self.world().violations.clone()
    }

    /// Changes made by our program: feature, function, parameters.
    pub fn writes(&self) -> Vec<(u16, u8, [u8; 16])> {
        self.world().writes.clone()
    }

    /// How many requests our program sent.
    pub fn requests(&self) -> u64 {
        self.world().requests
    }
}

impl World {
    fn device(&self) -> u8 {
        self.setup.slot.unwrap_or(0xFF)
    }

    /// The next thing that happens without a request.
    fn happens(&self) -> Option<Time> {
        let planned = self.script.front().map(|(at, _)| *at);
        let repaints = self.firmware.lamps.repaints_at();
        let all = [planned, self.rest_at(), repaints];
        all.into_iter().flatten().min()
    }

    fn rest_at(&self) -> Option<Time> {
        let lamps = (self.power == Power::Awake).then_some(&self.firmware.lamps);
        lamps.and_then(|l| l.rest_at())
    }

    /// Lets everything planned up to now happen.
    fn catch_up(&mut self) {
        let now = self.clock.now();
        while let Some(at) = self.happens().filter(|at| *at <= now) {
            if self
                .script
                .front()
                .is_some_and(|(planned, _)| *planned <= at)
            {
                let (_, action) = self.script.pop_front().unwrap();
                self.act(action);
            } else if self.firmware.lamps.repaints_at() == Some(at) {
                self.firmware.lamps.repaint();
            } else {
                self.firmware.lamps.rest();
                self.firmware.event(0x8071, 1, &[0]);
                self.send_events();
            }
        }
    }

    /// A hand on a mouse that is awake.
    fn touch(&mut self) {
        for _ in 0..self.firmware.lamps.touch(self.clock.now()) {
            self.firmware.event(0x8071, 1, &[1]);
        }
    }

    /// From the receiver.
    fn send(&mut self, after: Duration, report: Vec<u8>) {
        self.arrives(self.clock.now() + after, report);
    }

    /// From the mouse.
    fn say(&mut self, after: Duration, report: Vec<u8>) {
        let at = (self.clock.now() + after + self.lag).max(self.lags_until);
        if !self.lag.is_zero() {
            self.lags_until = at;
        }
        self.arrives(at, report);
    }

    fn arrives(&mut self, at: Time, report: Vec<u8>) {
        if self.plugged && self.to_host.len() < QUEUE {
            self.order += 1;
            self.to_host.insert((at, self.order), report);
        }
    }

    fn send_events(&mut self) {
        for (feature, function, params) in std::mem::take(&mut self.firmware.events) {
            let index = self.firmware.features.iter().position(|f| *f == feature);
            if let Some(index) = index {
                let head = [0x11, self.device(), index as u8, function << 4];
                self.say(ROUND_TRIP, [&head[..], &params].concat());
            }
        }
    }

    /// `[10, slot, 41, protocol, flags, wpid low, high]`; flag 0x40 means lost.
    fn tell_link(&mut self, up: bool) {
        if let (true, Some(slot)) = (self.link_messages, self.setup.slot) {
            let flags = if up { 0x22 } else { 0x62 };
            self.send(ROUND_TRIP, vec![0x10, slot, 0x41, 0x04, flags, 0, 0]);
        }
    }

    fn fall_silent(&mut self, power: Power) {
        if self.power == Power::Awake {
            self.firmware.let_go();
            self.tell_link(false);
        }
        if self.power != Power::Off {
            self.power = power;
        }
        self.firmware.doze();
    }

    fn is_kept_awake(&self) -> bool {
        self.setup.unknowns.claim_keeps_awake
            && self.power == Power::Awake
            && self.firmware.lamps.is_claimed()
    }

    fn wake(&mut self, switched_on: bool) {
        self.power = Power::Awake;
        self.firmware.lamps.wake(self.clock.now());
        // Switched on, a G502 X PLUS answered at once (P3).
        self.drowsy = u8::from(!switched_on);
        self.tell_link(true);
        let event = [1, 1, switched_on.into()];
        self.firmware.events.push((0x1D4B, 0, {
            let mut p = [0; 16];
            p[..3].copy_from_slice(&event);
            p
        }));
        self.send_events();
    }

    fn act(&mut self, action: Action) {
        match action {
            Action::Press(id) | Action::Release(id) if self.power == Power::Off => {
                self.slot(&id);
            }
            Action::Move { .. } if self.power == Power::Off || !self.plugged => {}
            Action::Move { x, y } => {
                if self.power == Power::Asleep {
                    self.wake(false);
                }
                self.touch();
                self.firmware.moved(x, y);
            }
            Action::Press(id) => {
                if self.power == Power::Asleep {
                    self.wake(false);
                }
                self.touch();
                let slot = self.slot(&id);
                self.firmware.finger(slot, true, self.clock.now());
            }
            Action::Release(id) => {
                self.touch();
                let slot = self.slot(&id);
                self.firmware.finger(slot, false, self.clock.now());
            }
            Action::Sleep if self.is_kept_awake() => self.firmware.lamps.sleepy = true,
            Action::Sleep => self.fall_silent(Power::Asleep),
            Action::Wake if self.power == Power::Asleep => self.wake(false),
            Action::Wake => self.touch(),
            Action::SwitchOff => {
                self.fall_silent(Power::Off);
                self.firmware.power_on();
            }
            Action::SwitchOn if self.power == Power::Off => self.wake(true),
            Action::SwitchOn => {}
            Action::Unplug => {
                self.firmware.let_go();
                if let Some(node) = &self.firmware.node {
                    node.unplug();
                }
                self.plugged = false;
                self.to_host.clear();
                if self.setup.slot.is_none() {
                    self.firmware.power_on();
                }
            }
            Action::PlugIn => {
                self.plugged = true;
                if let Some(node) = &self.firmware.node {
                    node.plug_in();
                }
            }
            Action::Replace(seed) => {
                self.fall_silent(Power::Asleep);
                self.setup.seed = seed;
                let node = self.firmware.node.take();
                self.firmware = Firmware::new(&self.spec, &self.setup, self.desktop.clone());
                self.firmware.node = node;
                self.wake(true);
            }
            Action::Battery(battery) => {
                self.firmware.set_battery(battery);
            }
            Action::Foreign {
                feature,
                function,
                params,
                software,
            } => self.foreign(feature, function, &params, software),
            Action::LinkUp => self.tell_link(true),
            Action::Noise(bytes) => self.send(ROUND_TRIP, bytes),
        }
        if self.power == Power::Awake {
            self.send_events();
        }
        self.firmware.events.clear();
    }

    fn slot(&self, id: &ButtonId) -> usize {
        let slot = self.firmware.slot(id);
        slot.unwrap_or_else(|| panic!("the simulated mouse has no button '{id}'"))
    }

    fn foreign(&mut self, feature: u16, function: u8, start: &[u8], software: u8) {
        let index = self.firmware.features.iter().position(|f| *f == feature);
        let (Some(index), Power::Awake) = (index, self.power) else {
            return;
        };
        let mut params = [0; 16];
        params[..start.len()].copy_from_slice(start);
        let call = function << 4 | software;
        let now = self.clock.now();
        if let Ok(answer) = self.firmware.call(index as u8, function, &params, now) {
            let head = [0x11, self.device(), index as u8, call];
            self.say(ROUND_TRIP, [&head[..], &answer].concat());
        }
    }

    /// The first planned fault for this call that is due.
    fn take_fault(&mut self, feature: u16, function: u8) -> Option<Fault> {
        let same = |f: &&mut Planned| (f.feature, f.function) == (feature, function);
        let mut found = None;
        for planned in self.faults.iter_mut().filter(same) {
            if planned.skip > 0 {
                planned.skip -= 1;
            } else if planned.times > 0 && found.is_none() {
                planned.times -= 1;
                found = Some(planned.fault.clone());
            }
        }
        found
    }

    fn receive(&mut self, report: &[u8]) {
        self.requests += 1;
        if let [0x10, 0xFF, call, register, first, _, _] = report
            && self.setup.slot.is_some()
        {
            return self.receiver_register(*call, *register, *first);
        }
        let (Ok(report), true) = (
            <[u8; 20]>::try_from(report),
            report[0] == 0x11 && report[1] == self.device(),
        ) else {
            self.violations
                .push(format!("a strange report: {report:02x?}"));
            return;
        };
        let (index, call) = (report[2], report[3]);
        let (function, software) = (call >> 4, call & 0x0F);
        let params: [u8; 16] = report[4..].try_into().expect("16 of 20 bytes are left");
        if TAKEN_IDS.contains(&software) {
            self.violations
                .push(format!("looks as if someone else sent it: {software}"));
        }
        let feature = self.firmware.features.get(usize::from(index)).copied();
        let broken = match feature {
            Some(f) => {
                let (count, left) = (self.firmware.count(), self.firmware.left());
                rules::violation(f, function, &params, count, left)
            }
            None => Some(format!("there is no feature {index}")),
        };
        self.violations.extend(broken);
        let feature = feature.unwrap_or(0);

        match (self.power, self.setup.unknowns.asleep) {
            // The receiver answers for a mouse that is switched off (P3).
            (Power::Off, _) if self.setup.slot.is_some() => {
                return self.old_error(index, call, 8);
            }
            (Power::Awake, _) if self.drowsy == 0 => {}
            // Solaar `rgb_power.py:930-942`: the first command after waking up can fail.
            (Power::Awake, _) => {
                self.drowsy -= 1;
                return self.old_error(index, call, 9);
            }
            (Power::Asleep, Asleep::Unreachable) => return self.old_error(index, call, 9),
            (Power::Asleep, Asleep::Wakes) => return self.wake(false),
            _ => return,
        }

        let fault = self.take_fault(feature, function);
        let lets_go = (feature, function, params[..3] == [1, 0, 0]) == (0x8071, 5, true);
        let mut delay = match self.setup.unknowns.lets_go_late {
            true if lets_go => lamps::LETS_GO_IN,
            _ => ROUND_TRIP,
        };
        match &fault {
            Some(Fault::RequestLost) => return,
            Some(Fault::Refused(code)) => return self.refuse(index, call, *code),
            Some(Fault::OldError(code)) => return self.old_error(index, call, *code),
            Some(Fault::First(action)) => {
                self.act(action.clone());
                if self.power != Power::Awake || !self.plugged {
                    return;
                }
            }
            Some(Fault::Late(by)) => delay = *by,
            _ => {}
        }
        if rules::is_write(feature, function, &params) {
            self.writes.push((feature, function, params));
        }
        let answer = match &fault {
            Some(Fault::Ignored) => Ok([0; 16]),
            Some(Fault::Answers(start)) => {
                let mut answer = [0; 16];
                answer[..start.len()].copy_from_slice(start);
                Ok(answer)
            }
            _ => (self.firmware).call(index, function, &params, self.clock.now()),
        };
        for (slot, code) in std::mem::take(&mut self.firmware.cut_off) {
            if self.is_on_its_way(slot) || !self.firmware.is_plain(slot) {
                self.unforeseen.insert(code);
            }
        }
        match answer {
            Ok(_) if fault == Some(Fault::ReplyLost) => {}
            Ok(answer) => {
                let reply = [&report[..4], &answer].concat();
                if fault == Some(Fault::Twice) {
                    self.say(delay, reply.clone());
                }
                self.say(delay, reply);
            }
            Err(code) => self.refuse(index, call, code),
        }
        self.send_events();
        if self.firmware.lamps.sleepy && !self.is_kept_awake() {
            self.fall_silent(Power::Asleep);
        }
    }

    /// A report that shows the button of this slot down.
    fn is_on_its_way(&self, slot: usize) -> bool {
        let spy = self.firmware.features.iter().position(|f| *f == 0x8110);
        self.to_host.values().any(|report| match report[..] {
            [0x11, _, index, 0, high, low, ..] if Some(usize::from(index)) == spy => {
                u16::from_be_bytes([high, low]) >> slot & 1 == 1
            }
            _ => false,
        })
    }

    fn refuse(&mut self, index: u8, call: u8, code: u8) {
        let mut report = vec![0x11, self.device(), 0xFF, index, call, code];
        report.resize(20, 0);
        self.say(ROUND_TRIP, report);
    }

    fn old_error(&mut self, index: u8, call: u8, code: u8) {
        let report = vec![0x10, self.device(), 0x8F, index, call, code, 0];
        self.send(ROUND_TRIP, report);
    }

    /// Which model is in which slot. Source: Solaar `receiver.py:245-295`.
    fn receiver_register(&mut self, call: u8, register: u8, first: u8) {
        if (call, register) != (0x83, 0xB5) || !(0x20..0x30).contains(&first) {
            let what = format!("receiver register {register:#04x} with {call:#04x} {first:#04x}");
            return self.violations.push(what);
        }
        let model = self.spec.matches.receiver.first();
        let wpid = model.and_then(|id| u16::from_str_radix(&id[5..], 16).ok());
        if let (true, Some(wpid)) = (self.setup.slot == Some(first - 0x1F), wpid) {
            let [high, low] = wpid.to_be_bytes();
            let mut report = vec![0x11, 0xFF, call, register, first, 0, 8, high, low, 0, 0, 2];
            report.resize(20, 0);
            self.send(ROUND_TRIP, report);
        } else {
            self.send(ROUND_TRIP, vec![0x10, 0xFF, 0x8F, call, register, 3, 0]);
        }
    }
}

impl World {
    /// Whoever reads the input node of this mouse has to be woken for it.
    fn take_wake(&self) -> bool {
        let node = self.firmware.node.as_ref();
        node.is_some_and(FakeMouse::take_wake)
    }

    fn is_heard(&self, report: &[u8]) -> bool {
        let node = self.firmware.node.as_ref();
        // Noise can be shorter than a report.
        let is_error = matches!(report.get(2), Some(0x8F | 0xFF));
        let is_answer = is_error || report.get(3).is_some_and(|call| call & 0x0F != 0);
        match self.setup.unknowns.while_grabbed {
            _ if !node.is_some_and(FakeMouse::is_grabbed) => true,
            WhileGrabbed::Everything => true,
            WhileGrabbed::Answers => is_answer,
            WhileGrabbed::Nothing => false,
        }
    }
}

pub struct SimTransport {
    woken: bool,
    mouse: SimMouse,
    connection: u64,
}

impl SimTransport {
    fn world(&self) -> Result<MutexGuard<'_, World>> {
        let w = self.mouse.world();
        if w.plugged && w.connection == self.connection {
            Ok(w)
        } else {
            Err(Error::Gone)
        }
    }
}

impl Transport for SimTransport {
    fn send(&mut self, report: &[u8]) -> Result<()> {
        self.world()?.receive(report);
        Ok(())
    }

    fn recv(&mut self, deadline: Time) -> Result<Option<Vec<u8>>> {
        self.woken = false;
        loop {
            let mut w = self.world()?;
            let now = w.clock.now();
            if let Some(first) = w.to_host.first_entry()
                && first.key().0 <= now
            {
                let report = first.remove();
                if w.is_heard(&report) {
                    return Ok(Some(report));
                }
                continue;
            }
            if w.take_wake() {
                drop(w);
                self.woken = true;
                return Ok(None);
            }
            if now >= deadline {
                return Ok(None);
            }
            let arrives = w.to_host.keys().next().map(|(at, _)| *at);
            let next = [arrives, w.happens()].into_iter().flatten().min();
            w.clock.advance_to(next.unwrap_or(deadline).min(deadline));
        }
    }

    fn woken(&mut self) -> bool {
        self.woken
    }

    fn is_simulated(&self) -> bool {
        true
    }

    fn pressed(&mut self) -> Option<PressedButtons> {
        let w = self.world().ok()?;
        let pressed = || w.firmware.pressed.iter().copied();
        w.setup.kernel_tells.then(|| pressed().collect())
    }
}

/// SplitMix64: the same numbers for the same seed, on every computer.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn shuffle<T>(&mut self, list: &mut [T]) {
        for last in (1..list.len()).rev() {
            list.swap(last, (self.next() % (last as u64 + 1)) as usize);
        }
    }
}
