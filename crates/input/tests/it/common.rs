use ratonera_engine::{Effect, Engine};
use ratonera_input::fake::{FakeDesktop, FakeMouse, FakeOutput, FakeSettings};
use ratonera_input::*;
use ratonera_model::clock::FakeClock;
use ratonera_model::*;
use std::sync::Arc;
use std::time::Duration;

pub const A: u16 = 30;
pub const SIDE: u16 = BTN_SIDE;
pub const EXTRA: u16 = BTN_EXTRA;

pub fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

pub fn info() -> SourceInfo {
    SourceInfo {
        id: MouseId {
            bus: Bus::Usb,
            vendor: 0x1234,
            product: 0x5678,
            child: None,
        },
        name: "Some mouse".into(),
        keys: (BTN_LEFT..=BTN_EXTRA).collect(),
        axes: [
            REL_X,
            REL_Y,
            REL_WHEEL,
            REL_HWHEEL,
            REL_WHEEL_HI_RES,
            REL_HWHEEL_HI_RES,
        ]
        .into(),
    }
}

/// Codes beyond the ones that an action may press: `KEY_POWER`, and one that few keyboards have.
pub const POWER: u16 = 116;
pub const RARE: u16 = 0x1b8;

/// The same mouse with keys, like the single node of our G502.
pub fn mixed() -> SourceInfo {
    let mut info = info();
    info.keys.extend([A, 48, 29, POWER, RARE]);
    info
}

pub fn key(key: u16) -> Action {
    Action::Key {
        key,
        modifiers: vec![],
    }
}

pub fn select(id: &str) -> Action {
    Action::SelectProfile { id: id.into() }
}

/// Profiles by name, each with its buttons. The first one is active.
pub fn config(profiles: &[(&str, &[(u16, Action)])], macros: Vec<Macro>) -> Config {
    let empty = Config::default().profiles.remove(0);
    let profile = |(id, buttons): &(&str, &[(u16, Action)])| Profile {
        id: (*id).into(),
        name: (*id).into(),
        buttons: buttons
            .iter()
            .map(|(b, a)| (ButtonId::Linux(*b), a.clone()))
            .collect(),
        ..empty.clone()
    };
    Config {
        default_profile: profiles[0].0.into(),
        profiles: profiles.iter().map(profile).collect(),
        macros,
    }
}

/// A person with a mouse in the hand, a desktop, and Ratonera in between.
pub struct Desk {
    pub clock: FakeClock,
    pub desktop: FakeDesktop,
    pub hand: FakeMouse,
    pub settings: FakeSettings,
}

impl Desk {
    pub fn new() -> Self {
        Self::with(info())
    }

    pub fn with(info: SourceInfo) -> Self {
        let (clock, desktop) = (FakeClock::default(), FakeDesktop::default());
        Desk {
            hand: FakeMouse::new(info, clock.clone(), desktop.clone()),
            clock,
            desktop,
            settings: FakeSettings::default(),
        }
    }

    pub fn start(&self, config: Config) -> GenericMouse {
        self.start_with(Engine::new(&self.hand.info().mouse(None), config).unwrap())
    }

    pub fn start_with(&self, engine: Engine) -> GenericMouse {
        let keys = self.hand.info().keyboard_keys();
        GenericMouse::new(
            Box::new(self.hand.open()),
            Box::new(FakeOutput::with_keys(self.desktop.clone(), keys)),
            Box::new(self.settings.clone()),
            Arc::new(self.clock.clone()),
            engine,
        )
    }

    /// Lets time pass until `end`.
    pub fn run(&self, m: &mut GenericMouse, end: u64) -> Result<Vec<Effect>> {
        use ratonera_model::clock::Clock;
        let mut others = vec![];
        while self.clock.now() < ms(end) {
            others.extend(m.step(ms(end))?);
        }
        Ok(others)
    }
}

pub fn down(code: u16) -> InputEvent {
    InputEvent::key(code, true)
}

pub fn up(code: u16) -> InputEvent {
    InputEvent::key(code, false)
}

pub fn mouse(frame: &[InputEvent]) -> (OutputDevice, Frame) {
    (OutputDevice::Mouse, frame.to_vec())
}

pub fn keyboard(frame: &[InputEvent]) -> (OutputDevice, Frame) {
    (OutputDevice::Keyboard, frame.to_vec())
}
