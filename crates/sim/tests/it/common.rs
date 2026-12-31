//! A simulated mouse, the driver under test, and what the user's programs receive.
use ratonera_input::fake::FakeDesktop;
use ratonera_input::{EV_KEY, InputEvent};
use ratonera_model::clock::{Clock, FakeClock, Time};
use ratonera_model::{ButtonEvent, ButtonId, DeviceSpec, LightEffect, Lighting, Rgb, device};
use ratonera_proto::hidpp::{HidppMouse, restores_owed};
use ratonera_proto::{Desired, NativeEvent, NativeMouse, Result};
use ratonera_sim::hidpp::{Action, Glow, Setup, SimMouse};
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

pub const MS: Duration = Duration::from_millis(1);
pub const S: Duration = Duration::from_secs(1);

pub fn g502() -> DeviceSpec {
    device::named("g502-x-plus").unwrap()
}

pub fn paper() -> DeviceSpec {
    DeviceSpec::parse(include_str!("../devices/paper-g305.toml")).unwrap()
}

/// Every device file of this family, and the paper mouse.
pub fn every_mouse() -> Vec<DeviceSpec> {
    let ours = |d: &&DeviceSpec| d.family == Some(device::Family::Hidpp);
    let mut all: Vec<_> = device::builtin().iter().filter(ours).cloned().collect();
    all.push(paper());
    all
}

/// A mouse like this one, but without the buttons that change the DPI inside it.
pub fn without_dpi_buttons(spec: &DeviceSpec) -> DeviceSpec {
    let mut spec = spec.clone();
    let kept = |f| matches!(f, None | Some(device::Factory::NextProfile));
    spec.buttons.retain(|b| kept(b.factory));
    spec
}

pub struct Bench {
    pub clock: FakeClock,
    pub desktop: FakeDesktop,
    pub sim: SimMouse,
    pub spec: Option<DeviceSpec>,
    pub state: PathBuf,
    kernel_tells: bool,
}

impl Bench {
    pub fn new(spec: &DeviceSpec, setup: Setup) -> Self {
        let state = ratonera_sim::temp::folder("sim");
        let (clock, desktop) = (FakeClock::default(), FakeDesktop::default());
        Bench {
            kernel_tells: setup.kernel_tells,
            sim: SimMouse::new(spec, setup, clock.clone(), desktop.clone()),
            clock,
            desktop,
            spec: Some(spec.clone()),
            state,
        }
    }

    /// A new process.
    pub fn open(&self) -> Result<HidppMouse> {
        self.open_for(5 * S)
    }

    /// `wait`: for a mouse that is asleep.
    pub fn open_for(&self, wait: Duration) -> Result<HidppMouse> {
        HidppMouse::open(
            Box::new(self.sim.connect()),
            Arc::new(self.clock.clone()),
            self.sim.id(),
            self.sim.device(),
            self.spec.clone(),
            self.state.clone(),
            self.clock.now() + wait,
        )
    }

    pub fn taken(&self, desired: Desired) -> HidppMouse {
        let mut m = self.open().unwrap();
        m.take_over(desired).unwrap();
        self.desktop.take();
        m
    }

    /// Taken over and used since: see `click_first`.
    pub fn in_use(&self, desired: Desired) -> HidppMouse {
        let mut m = self.taken(desired);
        self.click_first(&mut m);
        m
    }

    /// Unless Linux tells which buttons are down, reassigned ones that it sees are silenced only
    /// after the mouse has reported some click. Tests about something else let it happen first.
    pub fn click_first(&self, m: &mut HidppMouse) {
        if !self.kernel_tells {
            assert_eq!(self.press(m, "left", true), []);
            assert_eq!(self.press(m, "left", false), []);
            self.received();
        }
    }

    pub fn soon(&self) -> Time {
        self.clock.now() + 5 * S
    }

    pub fn owed(&self) -> usize {
        restores_owed(&self.state).unwrap()
    }

    /// All events of the next `time`.
    pub fn events(&self, m: &mut HidppMouse, time: Duration) -> Vec<NativeEvent> {
        let end = self.clock.now() + time;
        let mut all = vec![];
        loop {
            match m.next_event(end).unwrap() {
                Some(event) => all.push(event),
                None if self.clock.now() >= end => return all,
                // It ends early when there is something new to ask for.
                None => {}
            }
        }
    }

    pub fn press(&self, m: &mut HidppMouse, id: &str, down: bool) -> Vec<NativeEvent> {
        self.sim.act(match down {
            true => Action::press(id),
            false => Action::release(id),
        });
        self.events(m, 50 * MS)
    }

    /// What programs received since the last look.
    pub fn received(&self) -> Vec<InputEvent> {
        let frames = self.desktop.take();
        frames.into_iter().flat_map(|(_, frame)| frame).collect()
    }

    pub fn as_found(&self) -> Found {
        Found {
            alone: self.sim.is_on_its_own(),
            spied: self.sim.is_spied_on(),
            table: self.sim.table(),
            dpi: self.sim.dpi(),
            rate: self.sim.report_rate_hz(),
            lights_are_ours: self.sim.lights_are_claimed()
                || !matches!(self.sim.glow(), Glow::Own(_) | Glow::Resting),
        }
    }

    pub fn finish(&self) {
        assert_eq!(self.sim.violations(), Vec::<String>::new());
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.state);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub alone: bool,
    pub spied: bool,
    pub table: Vec<u8>,
    pub dpi: u16,
    pub rate: u16,
    pub lights_are_ours: bool,
}

pub const RED: Rgb = Rgb {
    r: 200,
    g: 100,
    b: 0,
};

/// One of each kind, as the G502 X PLUS can do them.
pub fn every_light() -> Vec<LightEffect> {
    let colors = (1..=8).map(|n| Rgb {
        r: n * 20,
        g: 0,
        b: 200 - n * 10,
    });
    vec![
        LightEffect::Static { color: RED },
        LightEffect::Off,
        LightEffect::PerLed {
            colors: colors.collect(),
        },
        LightEffect::Breathing {
            color: RED,
            period_ms: 3000,
        },
        LightEffect::Cycle { period_ms: 5000 },
        LightEffect::Wave {
            period_ms: 5000,
            reverse: false,
        },
        LightEffect::Wave {
            period_ms: 2000,
            reverse: true,
        },
        LightEffect::Signature,
    ]
}

/// At half brightness, and off after two minutes.
pub fn lit(effect: LightEffect) -> Lighting {
    Lighting {
        effect,
        brightness: 50,
        idle_off_s: 120,
    }
}

/// The lights of a G502 X PLUS from the thumb side to the right.
pub const ORDER: [u8; 8] = [3, 4, 8, 7, 6, 5, 2, 1];

/// What a person should see.
pub fn glow_of(effect: &LightEffect) -> Glow {
    let made = |id, values: &[u8]| {
        let mut p = [0; 10];
        p[..values.len()].copy_from_slice(values);
        Glow::Effect(id, p)
    };
    match effect {
        LightEffect::Off => made(0, &[]),
        LightEffect::Static { color } => made(1, &[color.r / 2, color.g / 2, color.b / 2, 2]),
        LightEffect::Breathing { color, period_ms } => {
            let [high, low] = period_ms.to_be_bytes();
            made(10, &[color.r, color.g, color.b, high, low, 0, 50])
        }
        LightEffect::Cycle { period_ms } => {
            let [high, low] = period_ms.to_be_bytes();
            made(3, &[0, 0, 0, 0, 0, high, low, 50])
        }
        LightEffect::PerLed { colors } => {
            let half = |c: &Rgb| [c.r / 2, c.g / 2, c.b / 2];
            let each: BTreeMap<u8, _> = ORDER.into_iter().zip(colors.iter().map(half)).collect();
            Glow::Each(each)
        }
        LightEffect::Wave { period_ms, reverse } => {
            let [high, low] = period_ms.to_be_bytes();
            let way = if *reverse { 6 } else { 1 };
            made(4, &[0, 0, 0, 0, 0, 0, low, way, 50, high])
        }
        LightEffect::Signature => made(15, &[0, 0, 0, 0, 0, 0, 32, 50]),
    }
}

pub fn shows(b: &Bench, effect: Option<&LightEffect>) -> bool {
    let glow = b.sim.glow();
    match effect {
        None => matches!(glow, Glow::Own(_) | Glow::Resting),
        Some(effect) => glow == glow_of(effect),
    }
}

pub fn handle(ids: &[&str]) -> Desired {
    Desired {
        handled: ids.iter().map(|id| ButtonId::from(*id)).collect(),
        ..Desired::default()
    }
}

pub fn button(id: &str, down: bool) -> NativeEvent {
    NativeEvent::Button(ButtonEvent {
        button: id.into(),
        down,
    })
}

/// Codes that programs believe to be down after these events.
pub fn still_down(events: &[InputEvent]) -> BTreeSet<u16> {
    let mut down = BTreeSet::new();
    for e in events.iter().filter(|e| e.kind == EV_KEY) {
        if e.value == 0 {
            down.remove(&e.code);
        } else {
            down.insert(e.code);
        }
    }
    down
}
