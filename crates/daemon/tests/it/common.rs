use ratonera_daemon::linux::Folders;
use ratonera_daemon::simulated::{Device, Simulated};
use ratonera_daemon::{Command, End, MouseLoop, Notice, made_up};
use ratonera_input::{EV_KEY, InputEvent, OutputDevice};
use ratonera_model::*;
use ratonera_proto::hidpp::restores_owed;
use ratonera_sim::hidpp::{Setup, SimMouse};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const MS: Duration = Duration::from_millis(1);
pub const S: Duration = Duration::from_secs(1);
pub const A: u16 = 30;
pub const B: u16 = 48;
pub const C: u16 = 46;
pub const CTRL: u16 = 29;

/// A folder that disappears with the value.
pub struct Dir(pub PathBuf);

impl Dir {
    pub fn new() -> Self {
        Dir(ratonera_sim::temp::folder("daemon"))
    }

    pub fn owed(&self) -> usize {
        restores_owed(&self.0).unwrap()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// As xorshift by Marsaglia: the same every time.
pub struct Dice(pub u32);

impl Dice {
    pub fn roll(&mut self, sides: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 % sides
    }
}

pub fn key(key: u16) -> Action {
    Action::Key {
        key,
        modifiers: vec![],
    }
}

pub fn copy() -> Action {
    Action::Key {
        key: C,
        modifiers: vec![CTRL],
    }
}

/// Buttons by Linux code, which every mouse understands.
pub fn profile(id: &str, buttons: &[(u16, Action)]) -> Profile {
    let buttons = buttons.iter();
    Profile {
        id: id.into(),
        name: id.into(),
        buttons: buttons
            .map(|(b, a)| (ButtonId::Linux(*b), a.clone()))
            .collect(),
        ..Config::default().profiles.remove(0)
    }
}

/// The settings in which this model of mouse has this, and nothing is changed for another.
pub fn document(model: &str, config: Config) -> Settings {
    let mut settings = Settings {
        profiles: vec![],
        macros: config.macros,
        ..Settings::default()
    };
    let part = settings.mice.entry(model.into()).or_default();
    for p in config.profiles {
        let own = MouseProfile {
            dpi: p.dpi,
            report_rate_hz: p.report_rate_hz,
            lighting: p.lighting,
            buttons: p.buttons,
            shift_buttons: p.shift_buttons,
            hold_key: p.hold_key,
        };
        part.insert(p.id.clone(), own);
        settings.profiles.push(SharedProfile {
            id: p.id,
            name: p.name,
            apps: vec![],
        });
    }
    settings
}

/// This program asks for the profile "game", if there is one.
pub fn asked_by(app: &str, mut settings: Settings) -> Settings {
    let game = settings
        .profiles
        .iter_mut()
        .find(|p| p.id.as_str() == "game");
    game.into_iter().for_each(|p| p.apps = vec![app.into()]);
    settings
}

/// The first profile is active.
pub fn config(profiles: Vec<Profile>) -> Config {
    Config {
        default_profile: profiles[0].id.clone(),
        profiles,
        ..Config::default()
    }
}

pub fn g502(setup: Setup, dir: &Dir) -> Simulated {
    let spec = device::named("g502-x-plus").unwrap();
    Simulated::logitech(spec, setup, &dir.0)
}

/// Whether the driver can ask Linux which buttons are down. Everything must work both ways, except
/// for what `recovery::the_first_press_is_still_its_own` states.
pub const LINUX_TELLS: [bool; 2] = [false, true];

pub fn telling(linux_tells: bool) -> Setup {
    Setup {
        kernel_tells: linux_tells,
        ..Setup::default()
    }
}

/// A simulated mouse with Ratonera running on it.
pub struct Desk {
    pub sim: Simulated,
    pub mouse: MouseLoop,
    pub notices: Vec<Notice>,
}

/// By then a mouse is opened and ours: some hundred questions to it, one after the other, and each
/// takes as long as with the real one.
pub const START: Duration = Duration::from_millis(1500);

impl Desk {
    pub fn start(sim: Simulated, config: Option<Config>) -> Self {
        let mouse = sim.start(config);
        let mut desk = Desk {
            sim,
            mouse,
            notices: vec![],
        };
        desk.wait(START);
        desk
    }

    /// Fails the test if the loop ends.
    pub fn wait(&mut self, time: Duration) {
        self.try_wait(time).unwrap();
    }

    pub fn try_wait(&mut self, time: Duration) -> Result<(), End> {
        let done = self.sim.run(&mut self.mouse, time);
        self.notices.extend(self.mouse.take_notices());
        done
    }

    pub fn send(&mut self, command: Command) {
        self.mouse.handle(command).unwrap();
        self.wait(400 * MS);
    }

    pub fn select(&mut self, id: &str) {
        self.send(Command::Profile(id.into()));
    }

    pub fn stop(&mut self) {
        assert_eq!(self.mouse.handle(Command::Stop), Err(End::Stopped));
        self.notices.extend(self.mouse.take_notices());
    }

    pub fn button(&mut self, code: u16, down: bool) {
        self.named(&ButtonId::Linux(code), down);
    }

    pub fn named(&mut self, id: &ButtonId, down: bool) {
        self.sim.button(id, down);
        self.wait(50 * MS);
    }

    pub fn click(&mut self, code: u16) {
        self.button(code, true);
        self.button(code, false);
    }

    /// For tests about something else than the first press after the mouse was taken over or came
    /// back: it happens here, with the left button, if it makes a difference. Forgets what programs
    /// got until now.
    pub fn click_first(&mut self) {
        if let Device::Logitech {
            linux_tells: false, ..
        } = self.sim.device
        {
            self.click(BTN_LEFT);
        }
        self.received();
    }

    /// What programs got since the last look, as single events.
    pub fn received(&self) -> Vec<(OutputDevice, InputEvent)> {
        let frames = self.sim.desktop.take().into_iter();
        frames
            .flat_map(|(device, frame)| frame.into_iter().map(move |e| (device, e)))
            .collect()
    }

    pub fn take_notices(&mut self) -> Vec<Notice> {
        std::mem::take(&mut self.notices)
    }
}

/// Codes that programs believe to be down after these events.
pub fn still_down(events: &[(OutputDevice, InputEvent)]) -> BTreeSet<u16> {
    let mut down = BTreeSet::new();
    for (_, e) in events.iter().filter(|(_, e)| e.kind == EV_KEY) {
        if e.value == 0 {
            down.remove(&e.code);
        } else {
            down.insert(e.code);
        }
    }
    down
}

pub fn on_keyboard(code: u16, down: bool) -> (OutputDevice, InputEvent) {
    (OutputDevice::Keyboard, InputEvent::key(code, down))
}

pub fn on_mouse(code: u16, down: bool) -> (OutputDevice, InputEvent) {
    (OutputDevice::Mouse, InputEvent::key(code, down))
}

/// Down and up.
pub fn click_of(code: u16) -> Vec<(OutputDevice, InputEvent)> {
    vec![on_mouse(code, true), on_mouse(code, false)]
}

pub fn logitech(sim: &Simulated) -> &SimMouse {
    match &sim.device {
        Device::Logitech { mouse, .. } => mouse,
        Device::Generic(_) => panic!("a generic mouse"),
    }
}

/// All that can be changed inside the simulated Logitech mouse.
pub fn inside(sim: &Simulated) -> (bool, bool, Vec<u8>, u16, u16) {
    let m = logitech(sim);
    (
        m.is_on_its_own(),
        m.is_spied_on(),
        m.table(),
        m.dpi(),
        m.report_rate_hz(),
    )
}

/// The desktop gets nothing from the input node of the mouse.
pub fn is_grabbed(sim: &Simulated) -> bool {
    let (Device::Generic(node) | Device::Logitech { node, .. }) = &sim.device;
    node.is_grabbed()
}

/// A computer with one mouse, a G502 X PLUS behind a socket, for a program or `LinuxMice`.
pub fn a_g502(test: &str) -> ratonera_fakes::Mouse {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("daemon-{test}"));
    let _ = std::fs::remove_dir_all(&root);
    let folders = Folders::below(&root);
    made_up::with_a_g502(&folders).unwrap();
    ratonera_fakes::Mouse::new(root, &folders.dev.join("hidraw2"), folders.state)
}
