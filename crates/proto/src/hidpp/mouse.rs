//! The `NativeMouse` of this family.
//!
//! How it works: `Session` says what we want, `Known` what the mouse is believed to have, and
//! `next_step` compares the two and names the one request that brings them closer. Losing the
//! mouse clears `Known`, so the same few lines set it up the first time, after it slept, and after
//! another program changed it. A value counts only after it was read back.
use super::baseline::{self, Baseline, Marker};
use super::codec::{BatterySource, Dpi, Rate};
use super::down::Down;
use super::guard::{Layout, Level};
use super::lights::{Leds, LightStep, Maker, Shown, Wish};
use super::link::{BUSY, Call, LOST_AFTER, Link, Message, Want};
use super::message::Params;
use super::{Transport, feature as f};
use crate::dpi::ready_made;
use crate::{Desired, Error, NativeEvent, NativeMouse, Result};
use ratonera_model::clock::{Clock, Time};
use ratonera_model::device::{ButtonSpec, DeviceSpec};
use ratonera_model::ipc::{Battery, Unavailable};
use ratonera_model::{
    BTN_LEFT, ButtonEvent, ButtonId, Capabilities, DpiSettings, Lifetime, Lighting, MOUSE_BUTTONS,
    Mouse, MouseButton, MouseId,
};
use std::collections::{BTreeSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// 0x8100 function 1 and 2.
const ONBOARD_MODE: u8 = 1;
const HOST_MODE: u8 = 2;
/// Of those stored in the mouse.
const FIRST_PROFILE: u16 = 1;

/// A mouse that just came back needs a moment.
const SETTLE: Duration = Duration::from_millis(100);
/// While we hold a button down for the user, or a macro repeats, silence must not last longer than this.
const HELD_SILENCE: Duration = Duration::from_secs(1);
/// A click reaches us and the desktop on two ways. Before silencing a button about which they
/// disagree, the later one is given this long, a few times.
const CATCH_UP: Duration = Duration::from_millis(5);
const CATCH_UPS: u8 = 4;
/// As in `link`, for a request that it does not repeat.
const BUSY_WAIT: Duration = Duration::from_millis(60);
/// Another program is given this long to finish before we take the mouse back, once.
const YIELD: Duration = Duration::from_secs(1);
/// If the same happens again within this time, the other program is not going to stop.
const FIGHT: Duration = Duration::from_secs(60);
/// For handing the mouse back when we give up by ourselves.
const GIVE_UP: Duration = Duration::from_secs(2);
/// More than any sequence of steps needs, for a mouse that keeps restarting.
const TAKE_OVER: Duration = Duration::from_secs(15);
const TRIES: u8 = 3;
/// A mouse that only failed to answer may be awake after all, and then nothing will announce it. So
/// it is asked again after these times, and then left alone.
const LOOKS: [Duration; 3] = [
    Duration::from_secs(1),
    Duration::from_secs(10),
    Duration::from_secs(120),
];
/// Long enough for a second question, because the first one after waking up can fail.
const LOOK: Duration = Duration::from_millis(200);
/// Before what failed while handing back is tried again.
const RETRY: Duration = Duration::from_millis(250);
/// For handing back a mouse that came back only at the end of the time for it.
const RESTORE: Duration = Duration::from_secs(1);
/// What remains for leaving host mode, whatever the lights do before that.
const LEAVING: Duration = Duration::from_millis(200);
/// For all that is asked while opening a mouse, however often something goes wrong. Normal is a
/// tenth of a second.
const OPENING: Duration = Duration::from_secs(10);

pub struct HidppMouse {
    /// Nobody has written a file about it.
    pub(super) may_learn: bool,
    pub(super) link: Link,
    clock: Arc<dyn Clock>,
    pub(super) mouse: Mouse,
    pub(super) state_dir: PathBuf,
    pub(super) marker: Marker,
    /// What we have to put back, as saved in `marker` before the first change. The file may
    /// disappear: someone deletes it, or another connection to the same mouse hands it back.
    taken: Option<Baseline>,
    /// Who this is; see `baseline::key`. `None` until the mouse has said it once.
    pub(super) key: Option<u64>,
    pub(super) host: Host,
    pub(super) dpi: Option<Dpi>,
    pub(super) rate: Option<Rate>,
    pub(super) battery_source: Option<BatterySource>,
    pub(super) battery: Option<Battery>,
    /// Only if they are offered.
    pub(super) leds: Option<Leds>,
    pub(super) limits: Vec<Unavailable>,
    /// How many the button table has. `None` until the mouse has said it, 0 without a table.
    pub(super) slots: Option<u8>,

    presence: Presence,
    /// How many of `LOOKS` were made since the mouse fell silent. `None`: the receiver said that it
    /// left, and will say when it is back.
    looks: Option<usize>,
    /// Outlives `known`.
    down: Down,
    /// The last of `Online` and `Offline` that we said was `Online`.
    announced: bool,
    /// We reported a press since we last said `Offline`. Even if the button is up again it can
    /// have started something that only `Offline` ends, and it can come before `Online`.
    pressed: bool,
    pub(super) known: Known,
    /// What `taken` says about the lights is over: the mouse has confirmed that it has them back, or
    /// another program has them. Until the next claim, also over a sleep.
    lights_are_back: bool,
    session: Option<Session>,
    /// The request on its way.
    step: Option<Step>,
    /// No new requests before this.
    hold_until: Time,
    taking_over: bool,
    /// Hand the mouse back, once everybody knows of it.
    giving_up: bool,
    out: VecDeque<NativeEvent>,
}

/// Whether we may switch the mouse to host mode, in which it leaves the DPI and profile buttons
/// to us.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Host {
    No,
    /// Every button keeps working by itself in host mode.
    WithoutButtons,
    /// With the table to put back later.
    WithButtons(Layout, Vec<u8>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Presence {
    Offline,
    /// Something was heard; a ping decides.
    Waking,
    Online,
}

/// What we want while the mouse is ours.
struct Session {
    handled: BTreeSet<ButtonId>,
    /// Starts with what was found, so that host mode by itself changes nothing.
    dpi: Option<u16>,
    rate: Option<u16>,
    lighting: Option<Lighting>,
    watch: bool,
    /// Failures of the setup in a row.
    tries: u8,
    /// When another program last interfered.
    conflict: Option<Time>,
    /// The mouse has confirmed it at least once. Outlives `known`.
    had_host_mode: bool,
}

/// One value inside the mouse.
struct Cell<T> {
    value: Option<T>,
    trust: Trust,
    /// The mouse accepted this value and did not keep it.
    missed: Option<T>,
    /// The mouse did not take it; not tried again until it reconnects.
    refused: Option<T>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Trust {
    /// Read it before relying on it.
    None,
    /// Written and accepted, but not read back.
    Written,
    Read,
}

impl<T> Default for Cell<T> {
    fn default() -> Self {
        Cell {
            value: None,
            trust: Trust::None,
            missed: None,
            refused: None,
        }
    }
}

enum Need<T> {
    Nothing,
    Read,
    Write(T),
}

impl<T: PartialEq + Clone> Cell<T> {
    fn need(&self, want: &T) -> Need<T> {
        if self.refused.as_ref() == Some(want) {
            return Need::Nothing;
        }
        match (self.value.as_ref() == Some(want), self.trust) {
            (_, Trust::None) | (true, Trust::Written) => Need::Read,
            (true, Trust::Read) => Need::Nothing,
            (false, _) => Need::Write(want.clone()),
        }
    }

    fn written(&mut self, value: T) {
        self.value = Some(value);
        self.trust = Trust::Written;
    }

    /// False when the mouse accepted a value twice in a row without keeping it.
    fn read(&mut self, value: T) -> bool {
        let before = self.value.replace(value);
        let was_written = self.trust == Trust::Written;
        self.trust = Trust::Read;
        let missed = before.filter(|before| was_written && self.value.as_ref() != Some(before));
        let again = missed.is_some() && missed == self.missed;
        self.missed = missed;
        !again
    }
}

#[derive(Default)]
pub(super) struct Known {
    pub(super) same_mouse: bool,
    wireless: bool,
    mode: Cell<u8>,
    spying: bool,
    table: Cell<Vec<u8>>,
    dpi: Cell<u16>,
    rate: Cell<u16>,
    battery: bool,
    lights: Shown,
    /// How often in a row the next button table had to wait; see `CATCH_UP`.
    waited: u8,
    /// How often in a row it was sent and not accepted.
    rewrites: u8,
    /// Slots for which we sent a down and still owe the up.
    reported: u16,
}

impl Known {
    /// The mouse may have changed without telling: read everything again. Buttons go on working.
    fn doubt(&mut self) {
        self.mode.trust = Trust::None;
        self.table.trust = Trust::None;
        self.dpi.trust = Trust::None;
        self.rate.trust = Trust::None;
        self.spying = false;
        self.battery = false;
        self.lights.doubt();
    }

    /// Slots of which the desktop hears nothing, as far as we know.
    fn silent(&self) -> u16 {
        match (&self.table.value, self.mode.value) {
            (Some(table), Some(HOST_MODE)) => (0u16..)
                .zip(table)
                .filter(|(_, sends)| **sends == 0)
                .fold(0, |bits, (at, _)| bits | 1 << at),
            _ => 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Step {
    Ping,
    Identity,
    /// So that its events are recognised, or that a request to it goes out without delay.
    Find(u16),
    ReadMode,
    WriteMode,
    StartSpy,
    ReadTable,
    WriteTable(Vec<u8>),
    /// With the value we hope to find.
    ReadDpi(u16),
    WriteDpi(u16),
    ReadRate(u16),
    WriteRate(u16),
    ReadBattery,
    Lights(LightStep),
    HeldPing,
}

impl HidppMouse {
    /// Finds out what the mouse is and can do. Only reads. Waits until `deadline` for a mouse that
    /// is asleep: looks for a silent one a few times (`LOOKS`), and then only listens. The ways to
    /// fail that say nothing for good:
    /// - `Offline`: it is asleep. Never for a mouse that answers.
    /// - `Woken`: someone used the `Waker`, before or while we waited.
    /// - `Timeout` and other errors: it is there, but too much went wrong. `deadline` is not about
    ///   that. It comes at the latest some seconds after `OPENING`, which starts with the first
    ///   answer, and again when the mouse fell asleep in between.
    ///
    /// - `id` and `device` come from `discovery`.
    /// - `spec` is the matching device file. Without it the mouse is asked what its buttons do. If it
    ///   cannot say, or the file is not about this protocol, it offers nothing here: host mode would
    ///   silence buttons whose function nobody knows.
    /// - `state_dir` survives a reboot: `$XDG_STATE_HOME/ratonera`.
    pub fn open(
        transport: Box<dyn Transport>,
        clock: Arc<dyn Clock>,
        id: MouseId,
        device: u8,
        spec: Option<DeviceSpec>,
        state_dir: PathBuf,
        deadline: Time,
    ) -> Result<Self> {
        let may_learn = spec.is_none();
        let spec = spec.filter(|spec| spec.family.is_some());
        let mut m = HidppMouse {
            may_learn,
            link: Link::new(transport, device, clock.clone()),
            hold_until: clock.now(),
            clock,
            mouse: Mouse {
                id,
                name: String::new(),
                spec,
                capabilities: Capabilities::default(),
            },
            marker: Marker::new(&state_dir, baseline::key(None, &id)),
            taken: None,
            state_dir,
            key: None,
            host: Host::No,
            dpi: None,
            rate: None,
            battery_source: None,
            battery: None,
            leds: None,
            limits: vec![],
            slots: None,
            presence: Presence::Waking,
            looks: Some(0),
            down: Down::default(),
            announced: true,
            pressed: false,
            known: Known::default(),
            lights_are_back: false,
            session: None,
            step: None,
            taking_over: false,
            giving_up: false,
            out: VecDeque::new(),
        };
        let (mut tries, mut time) = (0, None);
        loop {
            if !m.wait_online(deadline)? {
                return Err(Error::Woken);
            }
            let slept = m.out.drain(..).any(|e| e == NativeEvent::Offline);
            if slept && m.clock.now() < deadline {
                time = None;
            }
            let end = *time.get_or_insert(m.clock.now() + OPENING);
            match m.ask_until(end, Self::survey) {
                Ok(()) => break,
                Err(e @ (Error::Gone | Error::Io(_) | Error::Unsupported(_))) => return Err(e),
                // It left, or only announced itself again: `wait_online` finds out.
                Err(Error::Offline) => {}
                // Something could not be read. Going on with less than the truth would hide what
                // the mouse can do, or a restore that is owed.
                Err(e) => {
                    tries += 1;
                    if tries >= TRIES || m.clock.now() >= end {
                        return Err(e);
                    }
                    m.presence = Presence::Waking;
                    m.hold_until = m.clock.now() + SETTLE;
                }
            }
        }
        m.announced = true;
        m.out.clear();
        Ok(m)
    }

    /// As last heard from the mouse. It says so by itself when it changes.
    pub fn battery(&self) -> Option<Battery> {
        self.battery
    }

    // ---- What comes next ----

    /// Reachable, and not another mouse in the same slot.
    fn is_here(&self) -> bool {
        self.presence == Presence::Online && (self.known.same_mouse || self.key.is_none())
    }

    fn next_step(&self) -> Option<Step> {
        match self.presence {
            Presence::Offline => return self.next_look().map(|_| Step::Ping),
            Presence::Waking => return Some(Step::Ping),
            Presence::Online => {}
        }
        if !self.is_here() {
            return Some(Step::Identity);
        }
        if !self.known.wireless {
            return Some(Step::Find(f::WIRELESS));
        }
        let (k, now) = (&self.known, self.clock.now());
        self.session_step().or_else(|| {
            if self.battery_source.is_some() && !self.known.battery {
                return Some(Step::ReadBattery);
            }
            let lights = self.wish().and_then(|w| k.lights.next(&w, now));
            if let Some(step) = lights {
                return Some(Step::Lights(step));
            }
            let silent = self.is_watched() && now >= self.held_ping_at();
            silent.then_some(Step::HeldPing)
        })
    }

    fn next_look(&self) -> Option<&'static Duration> {
        self.looks.and_then(|made| LOOKS.get(made))
    }

    /// Someone wants something from the mouse now, and it may answer again.
    fn look_again(&mut self) {
        if self.is_out_of_reach() {
            self.looks = Some(0);
            self.hold_until = self.clock.now();
        }
    }

    /// And nothing will announce it when it is back.
    fn is_out_of_reach(&self) -> bool {
        self.presence == Presence::Offline && self.looks.is_some()
    }

    /// `None` when the lights are none of our business.
    fn wish(&self) -> Option<Wish<'_>> {
        let (s, leds) = (self.session.as_ref()?, self.leds.as_ref()?);
        Some(Wish {
            leds,
            lighting: s.lighting.as_ref(),
            claimed_before: !self.lights_are_back && self.taken.as_ref().is_some_and(|b| b.lights),
        })
    }

    /// See `Shown::waits_for_a_hand`.
    fn lights_wait_for_a_hand(&self) -> bool {
        let wish = self.wish().filter(|_| self.is_here());
        wish.is_some_and(|w| self.known.lights.waits_for_a_hand(&w, self.clock.now()))
    }

    /// Nothing depends on the answer to a release of the lights, and it can take half a second. The
    /// buttons and the DPI do not wait for it.
    fn gives_way(&self) -> bool {
        self.step == Some(Step::Lights(LightStep::Release)) && self.session_step().is_some()
    }

    /// Something of the user goes on for as long as the mouse does not say otherwise.
    fn is_watched(&self) -> bool {
        let watch = self.session.as_ref().is_some_and(|s| s.watch);
        self.presence == Presence::Online && (self.known.reported != 0 || watch)
    }

    fn held_ping_at(&self) -> Time {
        self.link.last_heard() + HELD_SILENCE
    }

    /// In this order: G HUB's own, with DPI and polling rate after host mode (agents/logitech.md).
    /// `None` when the mouse is as we want it.
    fn session_step(&self) -> Option<Step> {
        let s = self.session.as_ref()?;
        let k = &self.known;
        match k.mode.need(&HOST_MODE) {
            Need::Nothing => {}
            Need::Read => return Some(Step::ReadMode),
            Need::Write(_) => return Some(Step::WriteMode),
        }
        if let Host::WithButtons(layout, own) = &self.host {
            if !k.spying {
                return Some(Step::StartSpy);
            }
            match k
                .table
                .need(&self.wanted_table(&s.handled, layout.count, own))
            {
                Need::Nothing => {}
                Need::Read => return Some(Step::ReadTable),
                Need::Write(table) => return Some(Step::WriteTable(table)),
            }
        }
        if let (Some(_), Some(want)) = (self.dpi, s.dpi) {
            match k.dpi.need(&want) {
                Need::Nothing => {}
                Need::Read => return Some(Step::ReadDpi(want)),
                Need::Write(dpi) => return Some(Step::WriteDpi(dpi)),
            }
        }
        if let (Some(_), Some(want)) = (self.rate, s.rate) {
            match k.rate.need(&want) {
                Need::Nothing => {}
                Need::Read => return Some(Step::ReadRate(want)),
                Need::Write(hz) => return Some(Step::WriteRate(hz)),
            }
        }
        None
    }

    /// 0 for the buttons whose work we do, the meaning of the button for the others, and what was
    /// there for slots the device file does not know. By meaning, because the mouse's own table
    /// can number them differently from what it does by itself (agents/logitech.md, "0x8110").
    /// A slot whose button is down keeps its value until the release, which would get lost. While
    /// nobody can say which are down, that goes for every button whose click Linux sees; the next
    /// event of the mouse tells. Linux is never asked about one that acts as a key.
    fn wanted_table(&self, handled: &BTreeSet<ButtonId>, count: u8, own: &[u8]) -> Vec<u8> {
        let mut table = own.to_vec();
        let k = &self.known;
        let current = k.table.value.as_ref();
        let down = self.down.slots();
        for b in self.mouse.spec.iter().flat_map(|spec| &spec.buttons) {
            if let Some(at) = slot(b, count) {
                let clicks = b.code().is_some() && current.is_some_and(|sends| sends[at] != 0);
                let asked = b.code().is_some_and(|code| MOUSE_BUTTONS.contains(&code));
                let is_known = self.down.told_by_mouse() || down.is_some() && asked;
                let may_be_down = clicks && !is_known;
                if (needs_us(b) || handled.contains(&b.id)) && !may_be_down {
                    table[at] = 0;
                } else if let Some(number) = b.code().and_then(hid_button) {
                    table[at] = number;
                }
            }
        }
        if let (Some(current), Some(down)) = (current, down) {
            for (at, sends) in table.iter_mut().enumerate() {
                if down >> at & 1 == 1 {
                    *sends = current[at];
                }
            }
        }
        table
    }

    fn start_step(&mut self) -> Result<()> {
        let now = self.clock.now();
        let wait = self.hold_until.max(self.link.quiet_until());
        if self.link.has_news() || now < wait {
            return Ok(());
        }
        if self.gives_way() {
            self.step = None;
            self.link.abandon();
            self.with_lights(|lights, wish, now| lights.abandoned(wish, now));
        }
        if self.step.is_some() {
            return Ok(());
        }
        let Some(mut step) = self.next_step() else {
            return Ok(());
        };
        // Whether a button is down can change at any moment, so nothing may come between looking
        // and writing.
        if matches!(step, Step::WriteTable(_)) && !self.link.knows(f::BUTTON_SPY) {
            step = Step::Find(f::BUTTON_SPY);
        }
        if let (Step::Lights(LightStep::Claim), Some(ours)) = (&step, &mut self.taken) {
            ours.lights = true;
            self.lights_are_back = false;
        }
        if changes_the_mouse(&step)
            && let Err(e) = self.keep_record()
        {
            let what = format!("what to put back later cannot be saved: {e}");
            return self.step_failed(step, Error::Refused(what));
        }
        if let Step::WriteTable(table) = &step {
            self.link.look()?;
            if self.link.has_news() {
                return Ok(());
            }
            if self.known.waited < CATCH_UPS && self.silences_a_click(table) {
                self.known.waited += 1;
                self.hold_until = now + CATCH_UP;
                return Ok(());
            }
            self.known.waited = 0;
        }
        let want = match &step {
            Step::Ping if self.presence == Presence::Offline => Want::Ping(LOOK),
            Step::Ping => Want::Ping(LOST_AFTER),
            Step::HeldPing => Want::Ping(HELD_SILENCE),
            Step::Find(feature) => Want::Find(*feature),
            Step::WriteTable(_) => Want::Once(self.call_for(&step)?),
            other => Want::Call(self.call_for(other)?),
        };
        match self.link.start(want) {
            Ok(()) => self.step = Some(step),
            Err(e) => self.step_failed(step, e)?,
        }
        Ok(())
    }

    fn call_for(&self, step: &Step) -> Result<Call> {
        let missing = || Error::Invalid(format!("{step:?} on a mouse without it"));
        Ok(match step {
            Step::Identity => Call::new(f::FIRMWARE, 0, &[]),
            Step::ReadMode => Call::new(f::ONBOARD, 2, &[]),
            Step::WriteMode => Call::new(f::ONBOARD, 1, &[HOST_MODE]),
            Step::StartSpy => Call::new(f::BUTTON_SPY, 1, &[]),
            Step::ReadTable => Call::new(f::BUTTON_SPY, 3, &[]),
            Step::WriteTable(table) => Call::new(f::BUTTON_SPY, 4, table),
            Step::ReadDpi(_) => self.dpi.ok_or_else(missing)?.read(),
            Step::WriteDpi(dpi) => self.dpi.ok_or_else(missing)?.write(*dpi),
            Step::ReadRate(_) => self.rate.ok_or_else(missing)?.read(),
            Step::WriteRate(hz) => {
                let rate = self.rate.ok_or_else(missing)?;
                rate.write(*hz).ok_or_else(missing)?
            }
            Step::ReadBattery => self.battery_source.ok_or_else(missing)?.read(),
            Step::Lights(step) => {
                let call = self.leds.as_ref().and_then(|leds| step.call(leds));
                call.ok_or_else(missing)?
            }
            Step::Ping | Step::HeldPing | Step::Find(_) => return Err(missing()),
        })
    }

    // ---- What the mouse says ----

    fn handle(&mut self, message: Message) -> Result<()> {
        match message {
            Message::Reply(result) => match (self.step.take(), result) {
                (Some(step), Ok(reply)) => self.step_done(step, &reply)?,
                (Some(step), Err(e)) => self.step_failed(step, e)?,
                (None, _) => {}
            },
            Message::Lost { told } => self.went_offline(told),
            Message::Woken => {}
            Message::Restarted => {
                self.step = None;
                self.may_have_restarted();
            }
            Message::Foreign { feature, function } => {
                if (feature, function) == (f::BUTTON_SPY, 2) {
                    // Until the reports are back nobody tells us about a release.
                    self.release_all();
                    self.lose_sight();
                }
                if changes_our_part(feature, function) {
                    self.interfered()?;
                }
                if changes_the_lights(feature, function) && self.known.lights.is_claimed() {
                    self.with_lights(|lights, wish, _| lights.yielded(wish));
                    self.lights_are_back = true;
                    let text = "lights: another app is changing them too, so they are left to it";
                    self.out.push_back(NativeEvent::Failed(text.into()));
                }
            }
            Message::Event {
                feature,
                function,
                params,
            } => {
                if self.presence == Presence::Offline {
                    self.may_have_restarted();
                }
                match (feature, function) {
                    (Some(f::BUTTON_SPY), 0) => {
                        self.buttons_changed(u16::from_be_bytes([params[0], params[1]]));
                    }
                    (Some(f::ONBOARD), 0 | 1) if self.session.is_none() => self.own_dpi_changed(),
                    // The mouse changes its profile or DPI by itself only outside host mode.
                    (Some(f::ONBOARD), 0 | 1) if self.known.mode.need(&HOST_MODE).is_nothing() => {
                        self.interfered()?;
                    }
                    (Some(f::RGB), 1) => self.with_lights(|lights, wish, now| match params[0] {
                        0 => lights.rests(wish, now),
                        _ => lights.moved(now),
                    }),
                    (Some(id), 0) if self.battery_source.is_some_and(|s| s.feature() == id) => {
                        self.battery = self.battery_source.map(|s| s.decode(&params));
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }

    /// Said once, however often it comes before somebody listens.
    fn own_dpi_changed(&mut self) {
        if !self.out.contains(&NativeEvent::OwnDpi) {
            self.out.push_back(NativeEvent::OwnDpi);
        }
    }

    fn step_done(&mut self, step: Step, reply: &Params) -> Result<()> {
        if let Step::Lights(step) = step {
            self.lights_are_back |= step == LightStep::Release;
            self.with_lights(|lights, wish, now| lights.done(step, reply, wish, now));
            return Ok(());
        }
        let k = &mut self.known;
        match step {
            Step::Ping => self.presence = Presence::Online,
            Step::HeldPing => {}
            Step::Identity => {
                if self.key != Some(self.hash_identity(Some(reply))) {
                    // Someone paired another mouse with this slot.
                    return Err(Error::Gone);
                }
                self.known.same_mouse = true;
            }
            Step::Find(feature) => k.wireless |= feature == f::WIRELESS,
            Step::ReadMode => {
                let lost = k.mode.value == Some(HOST_MODE) && reply[0] != HOST_MODE;
                let kept = k.mode.read(reply[0]);
                if !kept {
                    return self.step_failed(step, did_not_keep("host mode"));
                }
                if lost {
                    // It was switched off and on, and its table and button state are new.
                    self.release_all();
                    self.lose_sight();
                    self.known.table = Cell::default();
                }
                if let (Some(session), Some(ours)) = (&mut self.session, &mut self.taken) {
                    // Saved before the next change.
                    ours.dpi_in_doubt |= session.had_host_mode && reply[0] != HOST_MODE;
                    session.had_host_mode |= reply[0] == HOST_MODE;
                }
            }
            Step::WriteMode => k.mode.written(HOST_MODE),
            Step::StartSpy => {
                k.spying = true;
                if !self.down.told_by_mouse() {
                    // For `Down::Linux`. The answer to an earlier question may have arrived
                    // meanwhile.
                    k.table.trust = Trust::None;
                }
            }
            Step::ReadTable => {
                let (Some(_), Host::WithButtons(layout, _)) = (&self.session, &self.host) else {
                    return Ok(());
                };
                let table = &reply[..layout.count.into()];
                // In host mode it answers even if it did not before.
                if table[usize::from(layout.left)] != 1 && table.iter().any(|sends| *sends != 0) {
                    let what = "the mouse says that another button is the left one";
                    return self.step_failed(step, Error::Refused(what.into()));
                }
                if !k.table.read(table.to_vec()) {
                    return self.step_failed(step, did_not_keep("the button table"));
                }
                if !self.down.told_by_mouse() && self.known.spying {
                    let clicking = self.clicked_slots();
                    self.down.linux_says(clicking);
                }
            }
            Step::WriteTable(table) => {
                k.table.written(table);
                k.rewrites = 0;
            }
            Step::ReadDpi(_) => {
                if let Some(dpi) = &mut self.dpi {
                    let value = dpi.decode(reply);
                    if !k.dpi.read(value) {
                        return self.step_failed(step, did_not_keep("the DPI"));
                    }
                }
            }
            Step::WriteDpi(dpi) => k.dpi.written(dpi),
            Step::ReadRate(_) => {
                let value = self.rate.and_then(|r| r.decode(reply)).unwrap_or(0);
                if !k.rate.read(value) {
                    return self.step_failed(step, did_not_keep("the polling rate"));
                }
            }
            Step::WriteRate(hz) => k.rate.written(hz),
            Step::ReadBattery => {
                k.battery = true;
                self.battery = self.battery_source.map(|s| s.decode(reply));
            }
            Step::Lights(_) => {}
        }
        self.announce();
        Ok(())
    }

    fn step_failed(&mut self, step: Step, e: Error) -> Result<()> {
        if matches!(e, Error::Gone | Error::Io(_)) {
            return Err(e);
        }
        // Says nothing about whether the mouse would take it.
        let passing = matches!(e, Error::Timeout | Error::Device { code: BUSY, .. });
        let tries = self.session.as_ref().map_or(TRIES, |s| s.tries);
        match step {
            Step::Identity if matches!(e, Error::Unsupported(_)) => {
                if self.key != Some(self.hash_identity(None)) {
                    return Err(Error::Gone);
                }
                self.known.same_mouse = true;
            }
            // Without a session little depends on it.
            Step::Find(f::WIRELESS) if !passing || self.session.is_none() => {
                self.known.wireless = true;
            }
            Step::ReadBattery => self.known.battery = true,
            Step::Lights(step) => {
                let mut stopped = false;
                self.with_lights(|lights, wish, now| {
                    stopped = lights.failed(&step, wish, passing, now);
                });
                if stopped {
                    self.out
                        .push_back(NativeEvent::Failed(format!("lights: {e}")));
                }
            }
            Step::Ping | Step::HeldPing => self.went_offline(false),
            Step::Identity => {
                self.presence = Presence::Waking;
                self.hold_until = self.clock.now() + YIELD;
            }
            // The buttons may have moved since, so look again before writing it again.
            Step::WriteTable(_) if passing && self.known.rewrites < TRIES => {
                self.known.rewrites += 1;
                self.known.table.trust = Trust::None;
                self.hold_until = self.clock.now() + BUSY_WAIT;
            }
            Step::Find(_)
            | Step::ReadDpi(_)
            | Step::WriteDpi(_)
            | Step::ReadRate(_)
            | Step::WriteRate(_)
                if passing && tries < TRIES =>
            {
                if let Some(s) = &mut self.session {
                    s.tries += 1;
                }
                self.hold_until = self.clock.now() + YIELD;
                self.known.doubt();
            }
            _ if self.taking_over && self.session.is_some() => return Err(e),
            Step::ReadDpi(dpi) | Step::WriteDpi(dpi) => {
                self.known.dpi.refused = Some(dpi);
                self.out.push_back(NativeEvent::Failed(format!("DPI: {e}")));
            }
            Step::ReadRate(hz) | Step::WriteRate(hz) => {
                self.known.rate.refused = Some(hz);
                let text = format!("polling rate: {e}");
                self.out.push_back(NativeEvent::Failed(text));
            }
            Step::ReadMode
            | Step::WriteMode
            | Step::Find(_)
            | Step::StartSpy
            | Step::ReadTable
            | Step::WriteTable(_) => {
                let Some(s) = &mut self.session else {
                    return Ok(());
                };
                s.tries += 1;
                if s.tries >= TRIES {
                    let for_good = matches!(e, Error::Refused(_) | Error::Unsupported(_));
                    self.give_up(e.to_string(), for_good);
                    return Ok(());
                }
                self.hold_until = self.clock.now() + YIELD;
                self.known.doubt();
                self.known.rewrites = 0;
            }
        }
        self.announce();
        Ok(())
    }

    /// What the mouse cannot do is left out and said.
    fn want_lighting(&mut self, wanted: Option<Lighting>) {
        let cannot = wanted.as_ref().and_then(|l| self.mouse.cannot_light(l));
        let wanted = wanted.filter(|_| cannot.is_none());
        if let Some(s) = &mut self.session
            && s.lighting != wanted
        {
            s.lighting = wanted;
            self.known.lights.changed(self.clock.now());
        }
        let failed = cannot.map(|why| NativeEvent::Failed(format!("lights: {why}")));
        self.out.extend(failed);
    }

    fn with_lights(&mut self, act: impl FnOnce(&mut Shown, &Wish, Time)) {
        let mut lights = std::mem::take(&mut self.known.lights);
        if let Some(wish) = self.wish() {
            act(&mut lights, &wish, self.clock.now());
        }
        self.known.lights = lights;
    }

    /// Says `Online` once everything is in force.
    fn announce(&mut self) {
        if self.is_here() && self.session_step().is_none() {
            if let Some(s) = &mut self.session {
                s.tries = 0;
            }
            if !std::mem::replace(&mut self.announced, true) {
                self.out.push_back(NativeEvent::Online);
            }
        }
    }

    /// `told`: by the receiver, which will also tell when the mouse is back.
    fn went_offline(&mut self, told: bool) {
        let was_away = self.presence == Presence::Offline;
        self.link.forget();
        self.step = None;
        self.presence = Presence::Offline;
        self.looks = match (told, was_away) {
            (true, _) => None,
            (false, true) => self.looks.map(|made| made + 1),
            (false, false) => Some(0),
        };
        if let Some(wait) = self.next_look() {
            self.hold_until = self.clock.now() + *wait;
        }
        self.lose_sight();
        let watched = !was_away && self.session.as_ref().is_some_and(|s| s.watch);
        let told = std::mem::take(&mut self.announced) | std::mem::take(&mut self.pressed);
        let mut lights = std::mem::take(&mut self.known.lights);
        lights.went_away();
        self.known = Known {
            lights,
            ..Known::default()
        };
        if let Some(s) = &mut self.session {
            s.conflict = None;
            s.tries = 0;
        }
        if told || watched {
            self.out.push_back(NativeEvent::Offline);
        }
    }

    /// The link came up or the mouse asks for its settings. Both arrive together and repeatedly,
    /// so this only makes us look again: if nothing was lost, nothing is written.
    fn may_have_restarted(&mut self) {
        match self.presence {
            Presence::Offline => {
                self.presence = Presence::Waking;
                self.hold_until = self.clock.now() + SETTLE;
            }
            Presence::Waking => {}
            Presence::Online => {
                self.known.doubt();
                self.known.same_mouse = false;
            }
        }
    }

    /// Another program changed what we had set. We put it back once; twice means a fight that the
    /// user has to settle.
    fn interfered(&mut self) -> Result<()> {
        let now = self.clock.now();
        let Some(s) = &mut self.session else {
            return Ok(());
        };
        // All it does within this time belongs together.
        if s.conflict.is_none_or(|last| now >= last + YIELD) {
            if s.conflict.is_some_and(|last| now < last + FIGHT) {
                self.give_up("another app keeps changing the mouse".into(), true);
                return Ok(());
            }
            s.conflict = Some(now);
            self.hold_until = now + YIELD;
            self.out.push_back(NativeEvent::Interfered);
        }
        self.known.doubt();
        Ok(())
    }

    /// Everything still held goes up, and we stop. Handing the mouse back takes a while, and whoever
    /// waits for `next_event` may hold its movement until it hears of this, so that comes later.
    fn give_up(&mut self, why: String, for_good: bool) {
        self.release_all();
        self.giving_up = true;
        self.out.push_back(NativeEvent::Stopped { why, for_good });
    }

    fn give_up_now(&mut self) -> Result<()> {
        match self.hand_back(self.clock.now() + GIVE_UP) {
            Err(Error::Gone) => return Err(Error::Gone),
            Err(e) => {
                let advice = "if a button does not respond, switch the mouse off and on";
                let text = format!("{e}; {advice}");
                self.out.push_back(NativeEvent::Failed(text));
            }
            Ok(lost) => self.tell_lost(lost),
        }
        Ok(())
    }

    /// Nobody tells us about the buttons any more.
    fn lose_sight(&mut self) {
        self.down.lose_sight(self.known.silent(), self.clock.now());
    }

    fn release_all(&mut self) {
        let reported = std::mem::take(&mut self.known.reported);
        self.push_buttons(reported, false);
    }

    fn push_buttons(&mut self, slots: u16, down: bool) {
        for at in (0..16u8).filter(|at| slots >> at & 1 == 1) {
            let spec = self.mouse.spec.iter().flat_map(|s| &s.buttons);
            if let Some(b) = spec.into_iter().find(|b| b.spy_bit == Some(at)) {
                self.out.push_back(NativeEvent::Button(ButtonEvent {
                    button: b.id.clone(),
                    down,
                }));
            }
        }
    }

    /// `held` is the state of all buttons, so a lost message heals with the next one.
    fn buttons_changed(&mut self, held: u16) {
        self.known.lights.moved(self.clock.now());
        // Presses are reported only if the mouse kept quiet about them, or they would happen
        // twice. Until our table is in force, a press does what the mouse makes of it.
        let muted = match self.session {
            Some(_) => self.known.silent(),
            None => 0,
        };
        let clicking = match self.down {
            Down::Mouse(_) => None,
            down => Some(down.slots().unwrap_or(0)),
        };
        let before = self.down.mouse_says(held, self.clock.now());
        // The first report, and neither a press nor the release of a click that Linux knew of. So a
        // button was down that only the mouse knew of, and it may have been DPI shift (P12).
        if clicking.is_some_and(|clicking| clicking & !held == 0 && held & !before == 0) {
            self.doubt_dpi();
        }
        let k = &mut self.known;
        let up = k.reported & !held;
        k.reported &= held;
        let down = held & !before & muted;
        k.reported |= down;
        self.pressed |= down != 0;
        self.push_buttons(up, false);
        self.push_buttons(down, true);
    }

    /// See `Baseline::dpi_in_doubt`. What cannot be saved now is tried again before the next change.
    fn doubt_dpi(&mut self) {
        if let Some(ours) = &mut self.taken {
            ours.dpi_in_doubt = true;
            let _ = self.keep_record();
        }
    }

    /// The desktop received a press that we have not heard of yet, or not yet the release that we
    /// have heard of. A button known to be down keeps its place in `table`.
    fn silences_a_click(&mut self, table: &[u8]) -> bool {
        let clicked = self.clicked_slots().unwrap_or(0);
        let current = self.known.table.value.iter().flatten();
        let pairs = (0..).zip(table.iter().zip(current));
        pairs
            .filter(|(at, _)| clicked >> at & 1 == 1)
            .any(|(_, (next, now))| *next == 0 && *now != 0)
    }

    /// See `Down::Linux`.
    fn clicked_slots(&mut self) -> Option<u16> {
        let pressed = self.link.guard.pressed()?;
        let is_down = |code| pressed.contains(code);
        let table = self.known.table.value.iter().flatten();
        let buttons = self.mouse.spec.iter().flat_map(|spec| &spec.buttons);
        // On its own the mouse sends what the button means, in host mode what the table says.
        let clicked = (0..)
            .zip(table)
            .filter(|(at, sends)| {
                let mut same = buttons.clone().filter(|b| b.spy_bit == Some(*at));
                same.any(|b| b.code().is_some_and(is_down))
                    || **sends != 0 && is_down(BTN_LEFT + u16::from(**sends) - 1)
            })
            .fold(0, |bits, (at, _)| bits | 1 << at);
        Some(clicked)
    }

    /// Whatever was asked when the node failed will not be answered.
    fn listen(&mut self, deadline: Time) -> Result<Option<Message>> {
        let heard = self.link.next(deadline);
        if heard.is_err() {
            self.step = None;
        }
        heard
    }

    // ---- Taking and giving back ----

    /// Processes messages until the mouse answers. False when someone woke us before that.
    /// `deadline` is for a mouse that is asleep. One that was just heard has as long as an answer
    /// can take, and fails with `Timeout` if it is there, but does not say who it is.
    fn wait_online(&mut self, deadline: Time) -> Result<bool> {
        let awake = deadline.max(self.clock.now() + SETTLE + LOST_AFTER);
        // It may already have said that it left.
        while let Some(message) = self.listen(Time::ZERO)? {
            if matches!(message, Message::Woken) {
                return Ok(false);
            }
            self.handle(message)?;
        }
        while !self.is_here() {
            let deadline = match self.presence {
                // Until then `LOOKS` go on, unless the receiver said that it left.
                Presence::Offline => deadline,
                Presence::Waking | Presence::Online => awake,
            };
            // Not only when it is silent: it could announce itself for ever.
            if self.clock.now() >= deadline {
                if self.presence == Presence::Waking {
                    // Whoever hears that it is out of reach has to hear when it is back.
                    self.went_offline(false);
                }
                return Err(match self.presence {
                    Presence::Online => Error::Timeout,
                    Presence::Offline | Presence::Waking => Error::Offline,
                });
            }
            self.start_step()?;
            match self.listen(deadline.min(self.wake()))? {
                Some(Message::Woken) => return Ok(false),
                Some(Message::Reply(Err(e @ Error::Unsupported(_))))
                    if self.step == Some(Step::Ping) =>
                {
                    return Err(e);
                }
                Some(message) => self.handle(message)?,
                None => {}
            }
        }
        Ok(true)
    }

    /// Sends what is next and deals with the next message.
    fn turn(&mut self, deadline: Time) -> Result<()> {
        self.start_step()?;
        match self.listen(deadline.min(self.wake()))? {
            Some(message) => self.handle(message),
            None => Ok(()),
        }
    }

    /// Lets `ask` use `Link::call`, but not after `end`. Inside another one, this end counts.
    fn ask_until<T>(&mut self, end: Time, ask: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        let outer = std::mem::replace(&mut self.link.give_up_at, end);
        let done = ask(self);
        self.link.give_up_at = outer;
        done
    }

    /// Lets `ask` use `Link::call`, and starts it again when the mouse announced itself in between:
    /// that is no reason to call a mouse asleep that is awake. One that is asleep is not disturbed,
    /// but what it said meanwhile counts. Being woken does not end this.
    fn while_awake<T>(
        &mut self,
        end: Time,
        mut ask: impl FnMut(&mut Self) -> Result<T>,
    ) -> Result<T> {
        loop {
            // Nothing else may be on its way, and what the mouse said so far comes first: it may
            // be that this is another mouse.
            self.ask_until(end, |m| {
                m.link.settle();
                Ok(())
            })?;
            while let Some(message) = self.listen(Time::ZERO)? {
                self.handle(message)?;
            }
            while !self.is_here() && self.presence != Presence::Offline && self.clock.now() < end {
                self.turn(end)?;
            }
            if self.presence == Presence::Offline {
                return Err(Error::Offline);
            }
            if self.clock.now() >= end {
                return Err(Error::Timeout);
            }
            match self.ask_until(end, &mut ask) {
                Err(Error::Offline) => {}
                done => return done,
            }
        }
    }

    /// When there is something to do besides listening. Never is `Time::MAX`.
    fn wake(&self) -> Time {
        if self.step.is_some() && !self.gives_way() {
            return Time::MAX;
        }
        let hold = self.hold_until.max(self.link.quiet_until());
        if self.next_step().is_some() {
            return hold;
        }
        let ping = self.is_watched().then(|| self.held_ping_at());
        let lights = self.wish().filter(|_| self.is_here());
        let lights = lights.and_then(|w| self.known.lights.next_look(&w, self.clock.now()));
        let next = ping.into_iter().chain(lights).min();
        next.map_or(Time::MAX, |at| at.max(hold))
    }

    fn check_button(&self, id: &ButtonId) -> Result<()> {
        if self.mouse.is_left(id) {
            let what = "the left button always stays with the mouse";
            return Err(Error::Refused(what.into()));
        }
        match &self.mouse.capabilities.buttons {
            Some(b) if b.remappable.contains(id) => Ok(()),
            _ => Err(Error::Refused(format!(
                "button '{id}' cannot be taken over"
            ))),
        }
    }

    fn check_dpi(&self, dpi: u16) -> Result<()> {
        match &self.mouse.capabilities.dpi {
            Some(s) if s.values.iter().any(|r| r.accepts(dpi)) => Ok(()),
            _ => Err(Error::Refused(format!(
                "the mouse does not offer {dpi} DPI"
            ))),
        }
    }

    fn check_rate(&self, hz: u16) -> Result<()> {
        match &self.mouse.capabilities.report_rates_hz {
            Some(s) if s.values.contains(&hz) => Ok(()),
            _ => Err(Error::Refused(format!(
                "the mouse does not offer a polling rate of {hz} Hz"
            ))),
        }
    }

    fn prepare(&mut self, desired: &Desired) -> Result<()> {
        if self.host == Host::No {
            let why: Vec<_> = self.limits.iter().map(|l| l.why.as_str()).collect();
            return Err(Error::Unsupported(why.join("; ")));
        }
        let found = self.record()?;
        self.session = Some(Session {
            handled: desired.handled.clone(),
            dpi: desired.dpi.or(found.dpi),
            rate: desired.report_rate_hz.or(found.report_rate_hz),
            // `take_over` sets them: a mistake in them must not cost the buttons.
            lighting: None,
            watch: desired.watch,
            tries: 0,
            conflict: None,
            had_host_mode: false,
        });
        Ok(())
    }

    /// Saves what to put back, and from then on allows changes.
    fn record(&mut self) -> Result<Baseline> {
        // An earlier crash: first put the mouse in order, or its state would be saved as normal.
        let lost = self.hand_back(self.clock.now() + LOST_AFTER)?;
        self.tell_lost(lost);
        let mode = self.link.call(f::ONBOARD, 2, &[])?[0];
        let (layout, table) = match &self.host {
            Host::WithButtons(layout, table) => (Some(*layout), Some(table.clone())),
            _ => (None, None),
        };
        // What the mouse may keep for good is not ours to put back or to repeat.
        let temporary = |lifetime| lifetime == Lifetime::Temporary;
        let dpi = match self.dpi {
            Some(dpi) if temporary(dpi.lifetime()) => Some(self.read_dpi(dpi)?),
            _ => None,
        };
        let rate = match self.rate {
            Some(rate) if temporary(rate.lifetime()) => self.read_rate(rate)?,
            _ => None,
        };
        let dpi = dpi.filter(|dpi| self.check_dpi(*dpi).is_ok());
        let rate = rate.filter(|hz| self.check_rate(*hz).is_ok());
        let profile = match mode {
            ONBOARD_MODE => self.current_profile()?,
            _ => None,
        };
        let found = Baseline {
            mode,
            table,
            dpi,
            report_rate_hz: rate,
            lights: false,
            profile: profile.filter(|profile| *profile != FIRST_PROFILE),
            dpi_in_doubt: false,
        };
        self.marker.save(&found)?;
        self.taken = Some(found.clone());
        self.lights_are_back = false;
        self.link.guard.level = match self.leds {
            Some(_) => Level::Lights,
            None => Level::Full,
        };
        self.link.guard.layout = layout;
        self.lose_sight();
        self.known = Known {
            same_mouse: true,
            wireless: self.known.wireless,
            battery: true,
            ..Known::default()
        };
        self.forget_news();
        Ok(found)
    }

    /// What is still to be put back. `Invalid`: something is, but not known what.
    pub(super) fn owed(&self) -> Result<Option<Baseline>> {
        let saved = self.marker.load();
        match (&self.taken, saved) {
            (None, saved) => saved,
            // Another connection to this mouse may have saved newer settings.
            (Some(ours), Ok(Some(saved))) if saved.table == ours.table => Ok(Some(Baseline {
                lights: saved.lights || ours.lights,
                dpi_in_doubt: saved.dpi_in_doubt || ours.dpi_in_doubt,
                ..saved
            })),
            (Some(ours), _) => Ok(Some(ours.clone())),
        }
    }

    /// Nothing in the mouse is changed without a record on the disk of what to put back.
    fn keep_record(&self) -> Result<()> {
        let Some(ours) = &self.taken else {
            return Ok(());
        };
        match self.marker.load() {
            Ok(Some(saved))
                if saved.table == ours.table
                    && saved.lights >= ours.lights
                    && saved.dpi_in_doubt >= ours.dpi_in_doubt =>
            {
                Ok(())
            }
            _ => self.marker.save(ours),
        }
    }

    fn settle_debt(&mut self, deadline: Time) -> Result<Vec<String>> {
        if self.owed().is_ok_and(|owed| owed.is_none()) {
            return Ok(vec![]);
        }
        let mut end = None;
        loop {
            while !self.wait_online(deadline)? {}
            let end = *end.get_or_insert(deadline.max(self.clock.now() + RESTORE));
            let failed = match self.while_awake(end, Self::put_back) {
                Ok(Some(lost)) => {
                    self.marker.delete()?;
                    self.taken = None;
                    return Ok(lost);
                }
                Ok(None) => {
                    let what = "it is not known what the buttons did; switch the mouse off and on";
                    return Err(Error::Invalid(what.into()));
                }
                // `wait_online` waits for it.
                Err(Error::Offline) => continue,
                Err(e) => e,
            };
            let again = self.clock.now() + RETRY;
            let is_passing = matches!(
                failed,
                Error::Timeout | Error::Invalid(_) | Error::Device { code: BUSY, .. }
            );
            if !is_passing || again >= end {
                return Err(failed);
            }
            while self.clock.now() < again {
                if let Some(message) = self.listen(again)? {
                    self.handle(message)?;
                }
            }
        }
    }

    fn read_dpi(&mut self, mut dpi: Dpi) -> Result<u16> {
        let c = dpi.read();
        let reply = self.link.call(c.feature, c.function, &c.params)?;
        let value = dpi.decode(&reply);
        self.dpi = Some(dpi);
        Ok(value)
    }

    fn read_rate(&mut self, rate: Rate) -> Result<Option<u16>> {
        let c = rate.read();
        let reply = self.link.call(c.feature, c.function, &c.params)?;
        Ok(rate.decode(&reply))
    }

    /// Works through the steps until the mouse is as wanted.
    fn settle(&mut self) -> Result<()> {
        self.taking_over = true;
        let deadline = self.clock.now() + TAKE_OVER;
        let result = loop {
            if self.clock.now() >= deadline {
                break Err(Error::Timeout);
            }
            if self.presence == Presence::Offline {
                break Err(Error::Offline);
            }
            if self.giving_up {
                // Whoever takes it over holds nothing yet. `take_over` tries once more if it fails.
                match self.hand_back(self.clock.now() + GIVE_UP) {
                    Err(e @ Error::Gone) => break Err(e),
                    back => self.tell_lost(back.unwrap_or_default()),
                }
                break Err(Error::Refused("another app is using the mouse".into()));
            }
            if self.step.is_none() && self.session_step().is_none() {
                break Ok(());
            }
            if let Err(e) = self.turn(deadline) {
                break Err(e);
            }
        };
        self.taking_over = false;
        result
    }

    /// Puts back what is owed, and returns what `hand_back` does. `None` when nobody knows what is
    /// owed and the mouse does not look as if it was switched off and on since.
    fn put_back(&mut self) -> Result<Option<Vec<String>>> {
        self.link.guard.level = Level::Full;
        let owed = match self.owed() {
            Ok(owed) => owed,
            Err(Error::Invalid(_)) => None,
            Err(e) => return Err(e),
        };
        let slots = match self.slots {
            Some(slots) => slots,
            None => match self.link.call(f::BUTTON_SPY, 0, &[]) {
                Ok(reply) => reply[0],
                Err(Error::Unsupported(_)) => 0,
                Err(e) => return Err(e),
            },
        };
        let measured = self.mouse.spec.as_ref();
        let measured = measured.and_then(|s| s.factory_button_map.clone());
        let without = |table| Baseline {
            mode: ONBOARD_MODE,
            table,
            dpi: None,
            report_rate_hz: None,
            // Not only if they are offered: another version may have taken them on this mouse.
            lights: true,
            profile: None,
            dpi_in_doubt: false,
        };
        let stock = measured.map(|table| without(Some(table)));
        // What does not fit this mouse is as good as unreadable.
        let known = [owed, stock].into_iter().flatten();
        let fits = |b: &Baseline| self.fits(b.table.as_deref(), slots);
        if let Some(baseline) = { known }.find(fits) {
            return self.restore(&baseline, slots).map(Some);
        }
        self.restore(&without(None), slots)?;
        self.link.guard.level = Level::Read;
        self.survey()?;
        Ok(self.has_stock_table().then(Vec::new))
    }

    /// Whether this can be the button table that the mouse had before we took it over; `None` for
    /// one that we never touched. We take over no mouse with a silent ordinary button, and none
    /// without its table that has special buttons.
    pub(super) fn fits(&self, table: Option<&[u8]>, slots: u8) -> bool {
        let buttons = self.mouse.spec.iter().flat_map(|s| &s.buttons);
        let Some(table) = table else {
            return !{ buttons }.any(needs_us);
        };
        let left = left_slot(self.mouse.spec.as_ref(), table);
        Layout::confirm(table, slots, left).is_ok() && !silences_a_click(buttons, table)
    }

    /// We silence every special button, except for one that is down at that moment. So a table in
    /// which several are alive is not ours, although the mouse may have a 0 of its own in it.
    fn has_stock_table(&self) -> bool {
        let Host::WithButtons(_, table) = &self.host else {
            return false;
        };
        let buttons = self.mouse.spec.iter().flat_map(|s| &s.buttons);
        let special = buttons.filter(|b| needs_us(b));
        let sends = special.filter_map(|b| table.get(slot(b, table.len() as u8)?));
        let (alive, silent): (Vec<u8>, Vec<u8>) = { sends }.partition(|sends| **sends != 0);
        silent.is_empty() || alive.len() > 1
    }

    /// The whole restore, in the order of agents/logitech.md. Repeating it is harmless.
    /// Returns what `hand_back` does.
    fn restore(&mut self, baseline: &Baseline, slots: u8) -> Result<Vec<String>> {
        if let Some(table) = &baseline.table {
            let left = left_slot(self.mouse.spec.as_ref(), table);
            self.link.guard.layout = Some(Layout::confirm(table, slots, left)?);
        }
        if slots > 0 {
            self.link.call(f::BUTTON_SPY, 2, &[])?;
        }
        let mode = self.link.call(f::ONBOARD, 2, &[])?[0];
        if mode != HOST_MODE {
            // Outside host mode the table is refused.
            self.link.call(f::ONBOARD, 1, &[HOST_MODE])?;
        }
        if let Some(table) = &baseline.table {
            self.link.call(f::BUTTON_SPY, 4, table)?;
            if !self.link.call(f::BUTTON_SPY, 3, &[])?.starts_with(table) {
                return Err(did_not_keep("its own button table"));
            }
        }
        // Leaving host mode should bring back the stored values anyway. In case it does not, they
        // are set while the mouse still takes them. One that fails must not keep the buttons
        // hostage, nor use up the time to leave host mode.
        let (now, end) = (self.clock.now(), self.link.give_up_at);
        let half = now + end.saturating_sub(now) / 2;
        let dpi = self.dpi.zip(baseline.dpi);
        let rate = self.rate.zip(baseline.report_rate_hz);
        let (dpi_done, rate_done) = self.ask_until(half, |m| {
            let dpi = dpi.map_or(Ok(true), |(dpi, found)| m.put_back_dpi(dpi, found))?;
            let rate = rate.map_or(Ok(true), |(rate, found)| m.put_back_rate(rate, found))?;
            Ok((dpi, rate))
        })?;
        // Also before leaving host mode: with its stored profile the mouse loads the colours that
        // belong to it. It can take half a second to answer.
        let last = half.max(end.saturating_sub(LEAVING));
        let lights_done = match baseline.lights && !self.lights_are_back {
            true => self.ask_until(last, Self::put_back_lights)?,
            false => Some(true),
        };
        if baseline.mode != HOST_MODE {
            self.link.call(f::ONBOARD, 1, &[baseline.mode])?;
        }
        if self.link.call(f::ONBOARD, 2, &[])?[0] != baseline.mode {
            return Err(did_not_keep("its own mode"));
        }
        let mut lost = vec![];
        // Leaving host mode loads the stored profile, and perhaps not with the DPI step that the
        // person had chosen (P5). A G502 X PLUS takes a DPI here too, and forgets it when it is switched off.
        let is_newest = mode == HOST_MODE && !baseline.dpi_in_doubt;
        if let Some((dpi, found)) = dpi
            && (is_newest || !dpi_done)
            && !self.put_back_dpi(dpi, found)?
        {
            let now = unless_away(self.read_dpi(dpi))?;
            lost.extend(not_put_back("DPI", now.map(|now| now == found)));
        }
        if let (false, Some((rate, found))) = (rate_done, rate) {
            let now = unless_away(self.read_rate(rate))?;
            lost.extend(not_put_back(
                "polling rate",
                now.map(|now| now == Some(found)),
            ));
        }
        if lights_done != Some(true) && self.put_back_lights()? == Some(false) {
            let text = "lights: the mouse did not take them back; switch it off and on";
            lost.push(text.into());
        }
        Ok(lost)
    }

    /// For a hand-back that nobody asked for.
    fn tell_lost(&mut self, lost: Vec<String>) {
        self.out.extend(lost.into_iter().map(NativeEvent::Failed));
    }

    /// What happened to an earlier or failed session means nothing to the caller, except for what
    /// the mouse has lost over it.
    fn forget_news(&mut self) {
        self.out.retain(|e| matches!(e, NativeEvent::Failed(_)));
    }

    /// False when the mouse does not confirm it. A lost answer is not waited for again here: the
    /// link has already done so.
    fn put_back_dpi(&mut self, dpi: Dpi, found: u16) -> Result<bool> {
        for _ in 0..TRIES {
            let now = unless_away(self.read_dpi(dpi))?;
            if now == Some(found) {
                return Ok(true);
            }
            let c = self.dpi.unwrap_or(dpi).write(found);
            unless_away(self.link.call(c.feature, c.function, &c.params))?;
            if now.is_none() {
                return Ok(false);
            }
        }
        Ok(unless_away(self.read_dpi(dpi))? == Some(found))
    }

    /// False when the mouse does not take them. One without lights has nothing to take. `None`: the
    /// time was over before it had to answer, so nothing says that it did not.
    fn put_back_lights(&mut self) -> Result<Option<bool>> {
        for maker in Maker::ALL {
            let c = maker.release();
            match self.link.call(c.feature, c.function, &c.params) {
                Err(Error::Unsupported(_)) => {}
                Err(Error::Timeout) if self.link.is_only_late => return Ok(None),
                done => return Ok(Some(unless_away(done)?.is_some())),
            }
        }
        Ok(Some(true))
    }

    fn put_back_rate(&mut self, rate: Rate, found: u16) -> Result<bool> {
        let Some(c) = rate.write(found) else {
            return Ok(false);
        };
        for _ in 0..TRIES {
            let now = unless_away(self.read_rate(rate))?;
            if now == Some(Some(found)) {
                return Ok(true);
            }
            unless_away(self.link.call(c.feature, c.function, &c.params))?;
            if now.is_none() {
                return Ok(false);
            }
        }
        Ok(unless_away(self.read_rate(rate))? == Some(Some(found)))
    }
}

impl NativeMouse for HidppMouse {
    fn mouse(&self) -> &Mouse {
        &self.mouse
    }

    fn limits(&self) -> &[Unavailable] {
        &self.limits
    }

    fn battery(&self) -> Option<Battery> {
        self.battery
    }

    fn last_heard(&self) -> Option<Time> {
        Some(self.link.last_heard())
    }

    fn is_silent(&self) -> bool {
        self.is_out_of_reach() || self.lights_wait_for_a_hand()
    }

    fn moved(&mut self) {
        if self.is_out_of_reach() {
            self.may_have_restarted();
        } else if self.lights_wait_for_a_hand() {
            self.known.lights.moved(self.clock.now());
        }
    }

    fn own_report_rate_hz(&self) -> Option<u16> {
        self.taken.as_ref()?.report_rate_hz
    }

    fn own_dpi(&mut self) -> Result<Option<DpiSettings>> {
        let Some(dpi) = self.dpi.filter(|d| d.lifetime() == Lifetime::Temporary) else {
            return Ok(None);
        };
        let ranges = self.mouse.capabilities.dpi.as_ref();
        let ranges = ranges.map_or(vec![], |s| s.values.clone());
        self.while_awake(self.clock.now() + TAKE_OVER, |m| {
            // If the DPI in force is ours, also from before a crash, the marker has the one before
            // it.
            let saved = m.owed().ok().flatten();
            let found = match saved.as_ref().and_then(|b| b.dpi) {
                Some(dpi) => dpi,
                None => m.read_dpi(dpi)?,
            };
            let profile = match saved {
                Some(b) if b.mode == ONBOARD_MODE => Some(b.profile.unwrap_or(FIRST_PROFILE)),
                _ => m.current_profile()?,
            };
            let stored = m.stored_dpi(profile, found, &ranges)?;
            Ok(stored.or_else(|| ready_made(found, &ranges)))
        })
    }

    fn take_over(&mut self, desired: Desired) -> Result<()> {
        for id in &desired.handled {
            self.check_button(id)?;
        }
        desired.dpi.map_or(Ok(()), |dpi| self.check_dpi(dpi))?;
        let rate = desired.report_rate_hz;
        rate.map_or(Ok(()), |hz| self.check_rate(hz))?;
        if self.session.is_some() && !self.giving_up {
            self.set_desired(desired);
        } else {
            let end = self.clock.now() + TAKE_OVER;
            self.while_awake(end, |m| m.prepare(&desired))?;
            self.want_lighting(desired.lighting);
        }
        match self.settle() {
            Ok(()) => Ok(()),
            Err(e) => {
                let back = self.hand_back(self.clock.now() + GIVE_UP);
                self.tell_lost(back.unwrap_or_default());
                self.forget_news();
                Err(e)
            }
        }
    }

    fn set_desired(&mut self, mut desired: Desired) {
        if self.session.is_none() {
            return;
        }
        self.look_again();
        let mut problems = vec![];
        desired.handled.retain(|id| {
            let checked = self.check_button(id);
            checked.map_err(|e| problems.push(e)).is_ok()
        });
        let mut drop_bad = |checked: Result<()>| checked.map_err(|e| problems.push(e)).is_ok();
        let dpi = desired.dpi.filter(|dpi| drop_bad(self.check_dpi(*dpi)));
        let rate = desired.report_rate_hz.or(self.own_report_rate_hz());
        let rate = rate.filter(|hz| drop_bad(self.check_rate(*hz)));
        self.want_lighting(desired.lighting);
        if let Some(s) = &mut self.session {
            s.handled = desired.handled;
            s.dpi = dpi.or(s.dpi);
            s.rate = rate.or(s.rate);
            s.watch = desired.watch;
        }
        let failed = problems.iter().map(|e| NativeEvent::Failed(e.to_string()));
        self.out.extend(failed);
    }

    fn next_event(&mut self, deadline: Time) -> Result<Option<NativeEvent>> {
        loop {
            if let Some(event) = self.out.pop_front() {
                return Ok(Some(event));
            }
            if self.giving_up {
                self.give_up_now()?;
                continue;
            }
            self.start_step()?;
            match self.listen(deadline.min(self.wake()))? {
                Some(Message::Woken) => return Ok(None),
                Some(message) => {
                    let before = (self.battery, self.lights_wait_for_a_hand());
                    self.handle(message)?;
                    if (self.battery, self.lights_wait_for_a_hand()) != before {
                        return Ok(self.out.pop_front());
                    }
                }
                None if self.clock.now() >= deadline => return Ok(self.out.pop_front()),
                None => {}
            }
        }
    }

    fn hand_back(&mut self, deadline: Time) -> Result<Vec<String>> {
        // Whatever came of it, everything is given back now. Its answer can be lost, and to find
        // that out takes time that a computer about to sleep does not give us.
        if self.step.take().is_some() {
            self.link.abandon();
        }
        // Changing the slot of a button that is down could lose its release.
        let patience = deadline.min(self.clock.now() + HELD_SILENCE);
        while self.known.reported != 0 && self.clock.now() < patience {
            match self.listen(patience)? {
                Some(message) => self.handle(message)?,
                None => break,
            }
        }
        self.session = None;
        self.giving_up = false;
        self.known.reported = 0;
        self.look_again();
        // For whoever starts next, in case this fails. If it cannot be saved, it can still be done.
        let _ = self.keep_record();
        let result = self.settle_debt(deadline);
        self.link.guard.level = Level::Read;
        self.link.guard.layout = None;
        result
    }
}

impl<T> Need<T> {
    fn is_nothing(&self) -> bool {
        matches!(self, Need::Nothing)
    }
}

/// `None` for any failure after which it makes sense to go on with something else.
fn unless_away<T>(result: Result<T>) -> Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(e @ (Error::Offline | Error::Gone | Error::Io(_))) => Err(e),
        Err(_) => Ok(None),
    }
}

/// Functions with which another program would change what we set.
fn changes_our_part(feature: u16, function: u8) -> bool {
    matches!(
        (feature, function),
        (f::ONBOARD, 1)
            | (f::BUTTON_SPY, 2 | 4)
            | (f::DPI, 3)
            | (f::DPI_EXTENDED, 6)
            | (f::RATE, 2)
            | (f::RATE_EXTENDED, 3)
    )
}

/// The same for the lights, about which we do not argue.
fn changes_the_lights(feature: u16, function: u8) -> bool {
    matches!(
        (feature, function),
        (f::RGB, 1) | (f::LED_ZONES, 3) | (f::PER_LED, 1..=7)
    )
}

fn changes_the_mouse(step: &Step) -> bool {
    match step {
        Step::WriteMode
        | Step::StartSpy
        | Step::WriteTable(_)
        | Step::WriteDpi(_)
        | Step::WriteRate(_)
        | Step::Lights(_) => true,
        Step::Ping
        | Step::HeldPing
        | Step::Identity
        | Step::Find(_)
        | Step::ReadMode
        | Step::ReadTable
        | Step::ReadDpi(_)
        | Step::ReadRate(_)
        | Step::ReadBattery => false,
    }
}

/// `is_back`: `None` if the mouse did not say it.
fn not_put_back(what: &str, is_back: Option<bool>) -> Option<String> {
    match is_back {
        Some(true) => None,
        Some(false) => Some(format!(
            "{what}: the mouse did not take back the one it had"
        )),
        None => Some(format!(
            "{what}: the mouse did not say whether it has its own again; if not, switch it off and on"
        )),
    }
}

fn did_not_keep(what: &str) -> Error {
    Error::Invalid(format!("the mouse did not keep {what}"))
}

pub(super) fn is_left(b: &ButtonSpec) -> bool {
    b.native == Some(MouseButton::Left)
}

/// According to the device file, or to the table when the file does not say.
fn left_slot(spec: Option<&DeviceSpec>, table: &[u8]) -> u8 {
    let buttons = spec.iter().flat_map(|s| &s.buttons);
    let named = { buttons }.find(|b| is_left(b)).and_then(|b| b.spy_bit);
    let sends = || table.iter().position(|sends| *sends == 1).unwrap_or(0) as u8;
    named.unwrap_or_else(sends)
}

/// A button that Linux normally sees is silent in this table.
pub(super) fn silences_a_click<'a>(
    buttons: impl IntoIterator<Item = &'a ButtonSpec>,
    table: &[u8],
) -> bool {
    let count = table.len() as u8;
    let silent = |b: &ButtonSpec| slot(b, count).is_some_and(|at| table[at] == 0);
    { buttons.into_iter() }.any(|b| b.code().is_some() && silent(b))
}

pub(super) fn slot(b: &ButtonSpec, count: u8) -> Option<usize> {
    b.spy_bit.filter(|bit| *bit < count).map(usize::from)
}

/// In host mode the mouse stops doing these by itself. Testers disagree about the wheel tilt,
/// so it is always ours (agents/logitech.md).
pub(super) fn needs_us(b: &ButtonSpec) -> bool {
    b.factory.is_some() || (b.native.is_some() && b.code().is_none())
}

/// The number the button table uses: HID buttons count from 1, as Linux does from `BTN_LEFT`.
fn hid_button(code: u16) -> Option<u8> {
    let number = code.checked_sub(BTN_LEFT)? + 1;
    (number <= 16).then_some(number as u8)
}
