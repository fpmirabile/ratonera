//! Whole simulated mice, for tests and `ratonerad --sim`. Opens no device.
//!
//! They live on simulated time: every wait ends at once. `Simulated::live` has them wait like real
//! ones, for a service that runs.
use crate::orders::Seen;
use crate::shell::{Mice, Reached};
use crate::{Access, End, MouseLoop, Twins};
use ratonera_input::fake::{FakeDesktop, FakeMouse, FakeOutput, FakeSettings};
use ratonera_input::{
    EventSource, Frame, InputEvent, Movement, PointerSettings, REL_HWHEEL, REL_HWHEEL_HI_RES,
    REL_WHEEL, REL_WHEEL_HI_RES, REL_X, REL_Y, SourceInfo, VirtualOutput,
};
use ratonera_ipc::Link;
use ratonera_model::clock::{Clock, FakeClock, SystemClock, Time};
use ratonera_model::wake::Wakeup;
use ratonera_model::{
    BTN_EXTRA, BTN_LEFT, Bus, ButtonId, Capabilities, Config, DeviceSpec, MOUSE_BUTTONS, Mouse,
    MouseId, TYPING,
};
use ratonera_model::{Path, device};
use ratonera_proto::NativeMouse;
use ratonera_proto::hidpp::{HidppMouse, PressedButtons, Transport};
use ratonera_sim::hidpp::{Action, Setup, SimMouse, SimTransport};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use std::path::{Path as FilePath, PathBuf};
use std::sync::Arc;
use std::time::Duration;

const AXES: [u16; 6] = [
    REL_X,
    REL_Y,
    REL_WHEEL,
    REL_HWHEEL,
    REL_WHEEL_HI_RES,
    REL_HWHEEL_HI_RES,
];

/// A mouse, the hand that holds it, and the desktop of the user. Each has a clock of its own, so
/// that several can run one after the other or at the same time and always do the same.
#[derive(Clone)]
pub struct Simulated {
    pub clock: FakeClock,
    /// What programs receive.
    pub desktop: FakeDesktop,
    pub settings: FakeSettings,
    pub device: Device,
    /// The person's own device file for one by a maker nobody knows.
    pub own_file: Option<Box<DeviceSpec>>,
}

#[derive(Clone)]
pub enum Device {
    Generic(FakeMouse),
    Logitech {
        mouse: SimMouse,
        /// What Linux gets from it.
        node: FakeMouse,
        spec: Box<DeviceSpec>,
        /// Survives a crash, like the folder of the real program.
        state_dir: PathBuf,
        /// Otherwise the mouse itself has to say what its buttons do.
        has_file: bool,
        /// `Setup::kernel_tells`.
        linux_tells: bool,
    },
}

impl Simulated {
    /// Five buttons and a wheel, by a maker nobody knows.
    pub fn any_brand() -> Self {
        let (clock, desktop) = (FakeClock::default(), FakeDesktop::default());
        let info = SourceInfo {
            id: MouseId {
                bus: Bus::Usb,
                vendor: 0x1234,
                product: 0x5678,
                child: None,
            },
            name: "Some mouse".into(),
            keys: (BTN_LEFT..=BTN_EXTRA).collect(),
            axes: AXES.into(),
        };
        let mouse = FakeMouse::new(info, clock.clone(), desktop.clone());
        Simulated {
            clock,
            desktop,
            settings: FakeSettings::default(),
            device: Device::Generic(mouse),
            own_file: None,
        }
    }

    /// The same mouse with the file for it among these, or without one.
    pub fn described(&self, own: &[DeviceSpec]) -> Self {
        let mut same = self.clone();
        if let Device::Generic(mouse) = &self.device {
            let file = own.iter().find(|f| f.matches.accepts(&mouse.info().id));
            same.own_file = file.cloned().map(Box::new);
        }
        same
    }

    pub fn g502_x_plus(state_dir: &FilePath) -> Self {
        let spec = device::named("g502-x-plus").expect("this device file is part of the program");
        Self::logitech(spec, Setup::default(), state_dir)
    }

    pub fn logitech(spec: DeviceSpec, setup: Setup, state_dir: &FilePath) -> Self {
        let (clock, desktop) = (FakeClock::default(), FakeDesktop::default());
        let linux_tells = setup.kernel_tells;
        let mouse = SimMouse::new(&spec, setup, clock.clone(), desktop.clone());
        let info = SourceInfo {
            id: mouse.id(),
            name: spec.name.clone(),
            // The node of the real one can type too.
            keys: MOUSE_BUTTONS.chain(TYPING).collect(),
            axes: AXES.into(),
        };
        let node = FakeMouse::new(info, clock.clone(), desktop.clone());
        mouse.shows_on(node.clone());
        Simulated {
            device: Device::Logitech {
                has_file: true,
                linux_tells,
                mouse,
                node,
                spec: Box::new(spec),
                state_dir: state_dir.into(),
            },
            clock,
            desktop,
            settings: FakeSettings::default(),
            own_file: None,
        }
    }

    /// The same mouse, of which nobody has written a file.
    pub fn without_file(mut self) -> Self {
        if let Device::Logitech { has_file, .. } = &mut self.device {
            *has_file = false;
        }
        self
    }

    pub fn path(&self) -> Path {
        match self.device {
            Device::Generic(_) => Path::Generic,
            Device::Logitech { .. } => Path::Native,
        }
    }

    pub fn access(&self) -> Box<dyn Access> {
        Box::new(self.clone())
    }

    /// A new start of the program.
    pub fn start(&self, config: Option<Config>) -> MouseLoop {
        MouseLoop::new(self.access(), Arc::new(self.clock.clone()), config)
    }

    /// Lets time pass.
    pub fn run(&self, mouse: &mut MouseLoop, time: Duration) -> Result<(), End> {
        let end = self.clock.now() + time;
        while self.clock.now() < end {
            if mouse.is_idle() {
                self.clock.advance_to(end);
            } else {
                mouse.step(end)?;
            }
        }
        if let Device::Generic(mouse) = &self.device {
            mouse.catch_up();
        }
        Ok(())
    }

    /// The hand, now. Panics if the mouse has no such button.
    pub fn button(&self, id: &ButtonId, down: bool) {
        match &self.device {
            Device::Generic(mouse) => {
                let named = |file: &DeviceSpec| file.button(id)?.code();
                let code = match id {
                    ButtonId::Linux(code) => Some(*code),
                    ButtonId::Named(_) => self.own_file.as_deref().and_then(named),
                };
                let code = code.expect("the mouse has this button");
                mouse.script(self.clock.now(), vec![InputEvent::key(code, down)]);
            }
            Device::Logitech { mouse, spec, .. } => {
                let code = |b: &&device::ButtonSpec| match id {
                    ButtonId::Linux(code) => b.code() == Some(*code),
                    ButtonId::Named(_) => b.id == *id,
                };
                let id = spec.buttons.iter().find(code).map(|b| b.id.clone());
                let id = id.expect("the mouse has this button");
                mouse.act(if down {
                    Action::Press(id)
                } else {
                    Action::Release(id)
                });
            }
        }
    }

    /// The hand, now.
    pub fn moves(&self, x: i32, y: i32) {
        match &self.device {
            Device::Generic(mouse) => {
                // Linux says nothing about an axis that has not moved.
                let both = [(REL_X, x), (REL_Y, y)]
                    .into_iter()
                    .filter(|(_, by)| *by != 0);
                let frame: Frame = both.map(|(axis, by)| InputEvent::rel(axis, by)).collect();
                if !frame.is_empty() {
                    mouse.script(self.clock.now(), frame);
                }
            }
            Device::Logitech { mouse, .. } => mouse.act(Action::Move { x, y }),
        }
    }

    pub fn unplug(&self) {
        match &self.device {
            Device::Generic(mouse) => mouse.unplug(),
            Device::Logitech { mouse, .. } => mouse.act(Action::Unplug),
        }
    }
}

impl Simulated {
    /// As whoever looks for mice sees it. `place` tells it from others.
    pub fn seen(&self, place: &str) -> Seen {
        let mouse = match &self.device {
            Device::Generic(mouse) => mouse.info().mouse(self.file()),
            Device::Logitech {
                mouse,
                spec,
                has_file,
                ..
            } => Mouse {
                id: mouse.id(),
                name: spec.name.clone(),
                spec: has_file.then(|| DeviceSpec::clone(spec)),
                capabilities: Capabilities::default(),
            },
        };
        Seen {
            place: place.into(),
            nodes: vec![],
            mouse,
            link: Link::Connected,
            is_left_out: false,
            is_receiver: false,
            simulated: true,
        }
    }

    fn file(&self) -> Option<DeviceSpec> {
        self.own_file.as_deref().cloned()
    }

    fn open(
        &self,
        wire: impl FnOnce(SimTransport) -> Box<dyn Transport>,
        clock: Arc<dyn Clock>,
        deadline: Time,
    ) -> Option<ratonera_proto::Result<Box<dyn NativeMouse>>> {
        let Device::Logitech {
            mouse,
            spec,
            has_file,
            state_dir,
            ..
        } = &self.device
        else {
            return None;
        };
        let opened = HidppMouse::open(
            wire(mouse.connect()),
            clock,
            mouse.id(),
            mouse.device(),
            has_file.then(|| DeviceSpec::clone(spec)),
            state_dir.clone(),
            deadline,
        );
        Some(opened.map(|m| Box::new(m) as Box<dyn NativeMouse>))
    }
}

impl Access for Simulated {
    fn native(&mut self, deadline: Time) -> Option<ratonera_proto::Result<Box<dyn NativeMouse>>> {
        self.open(
            |wire| Box::new(wire),
            Arc::new(self.clock.clone()),
            deadline,
        )
    }

    /// Ours is never used that way, although it has an input node.
    fn generic(&mut self) -> Option<Mouse> {
        match &self.device {
            Device::Generic(mouse) => Some(mouse.info().mouse(self.file())),
            Device::Logitech { .. } => None,
        }
    }

    fn source(&mut self) -> ratonera_input::Result<Box<dyn EventSource>> {
        let (Device::Generic(node) | Device::Logitech { node, .. }) = &self.device;
        Ok(Box::new(node.open()))
    }

    fn output(&mut self, _: &Mouse) -> ratonera_input::Result<Box<dyn VirtualOutput>> {
        let (Device::Generic(node) | Device::Logitech { node, .. }) = &self.device;
        let keys = node.info().keyboard_keys();
        Ok(Box::new(FakeOutput::with_keys(self.desktop.clone(), keys)))
    }

    fn pointer_settings(&mut self) -> Box<dyn PointerSettings> {
        Box::new(self.settings.clone())
    }

    fn movement(&mut self) -> Option<Box<dyn Movement>> {
        match &self.device {
            Device::Generic(_) => None,
            Device::Logitech { node, .. } => Some(Box::new(node.open())),
        }
    }
}

/// The mice of `ratonerad --sim`: each is a G502 X PLUS or one by a maker nobody knows, in turns.
pub struct SimulatedMice(Vec<Simulated>);

impl SimulatedMice {
    /// `state_dir`: never next to what is owed to a real mouse.
    pub fn new(count: usize, state_dir: &FilePath) -> Self {
        let mouse = |n| {
            if n % 2 == 0 {
                Simulated::g502_x_plus(state_dir)
            } else {
                Simulated::any_brand()
            }
        };
        SimulatedMice((0..count).map(mouse).collect())
    }
}

impl Mice for SimulatedMice {
    fn own_files(&mut self, own: Vec<DeviceSpec>) {
        let mice = self.0.iter_mut();
        mice.for_each(|mouse| *mouse = mouse.described(&own));
    }

    fn look(&mut self) -> Vec<Seen> {
        let mice = self.0.iter().enumerate();
        mice.map(|(n, mouse)| mouse.seen(&n.to_string())).collect()
    }

    fn reach(&self, place: &str, _: bool, wakeup: Arc<Wakeup>, _: Twins) -> Option<Reached> {
        let mouse = self.0.get(place.parse::<usize>().ok()?)?;
        Some(mouse.live(wakeup, Duration::MAX))
    }
}

/// Simulated time that keeps up with the real one.
struct LiveClock {
    real: SystemClock,
    simulated: FakeClock,
    /// When it began to keep up.
    start: Time,
}

impl Clock for LiveClock {
    fn now(&self) -> Time {
        self.simulated.advance_to(self.start + self.real.now());
        self.simulated.now()
    }
}

/// A simulated mouse that takes as long as a real one, and sleeps while nothing happens.
struct Live {
    mouse: Simulated,
    clock: Arc<LiveClock>,
    wakeup: Arc<Wakeup>,
    nap: Duration,
}

impl Simulated {
    /// `nap`: so long it takes at most until something is noticed that somebody else does with this
    /// mouse, as a test does. Nobody can move a mouse of `ratonerad --sim`.
    pub fn live(&self, wakeup: Arc<Wakeup>, nap: Duration) -> Reached {
        let clock = Arc::new(LiveClock {
            real: SystemClock::start(),
            simulated: self.clock.clone(),
            start: self.clock.now(),
        });
        let live = Live {
            mouse: self.clone(),
            clock: clock.clone(),
            wakeup,
            nap,
        };
        (Box::new(live), clock)
    }
}

impl Access for Live {
    fn native(&mut self, deadline: Time) -> Option<ratonera_proto::Result<Box<dyn NativeMouse>>> {
        let Device::Logitech { mouse, .. } = &self.mouse.device else {
            return None;
        };
        let wire = |wire| {
            Box::new(LiveWire {
                wire,
                mouse: mouse.clone(),
                clock: self.clock.clone(),
                wakeup: self.wakeup.clone(),
                nap: self.nap,
                woken: false,
            }) as Box<dyn Transport>
        };
        self.mouse.open(wire, self.clock.clone(), deadline)
    }

    fn generic(&mut self) -> Option<Mouse> {
        self.mouse.generic()
    }

    fn source(&mut self) -> ratonera_input::Result<Box<dyn EventSource>> {
        Ok(Box::new(LiveSource {
            source: self.mouse.source()?,
            clock: self.clock.clone(),
            wakeup: self.wakeup.clone(),
            nap: self.nap,
        }))
    }

    fn output(&mut self, mouse: &Mouse) -> ratonera_input::Result<Box<dyn VirtualOutput>> {
        self.mouse.output(mouse)
    }

    fn pointer_settings(&mut self) -> Box<dyn PointerSettings> {
        self.mouse.pointer_settings()
    }

    fn movement(&mut self) -> Option<Box<dyn Movement>> {
        self.mouse.movement()
    }
}

/// Until `until` or the use of the `Waker`, and then true.
fn sleep(wakeup: &Wakeup, clock: &LiveClock, until: Time) -> bool {
    let left = Timespec::try_from(until.saturating_sub(clock.now())).ok();
    let mut fds = [PollFd::new(wakeup, PollFlags::IN)];
    let is_woken = matches!(poll(&mut fds, left.as_ref()), Ok(1..));
    if is_woken {
        wakeup.clear();
    }
    is_woken
}

struct LiveWire {
    wire: SimTransport,
    mouse: SimMouse,
    clock: Arc<LiveClock>,
    wakeup: Arc<Wakeup>,
    nap: Duration,
    woken: bool,
}

impl Transport for LiveWire {
    fn is_simulated(&self) -> bool {
        true
    }

    fn send(&mut self, report: &[u8]) -> ratonera_proto::Result<()> {
        self.clock.now();
        self.wire.send(report)
    }

    fn recv(&mut self, deadline: Time) -> ratonera_proto::Result<Option<Vec<u8>>> {
        self.woken = false;
        loop {
            let now = self.clock.now();
            let report = self.wire.recv(now)?;
            self.woken = self.wire.woken();
            if report.is_some() || self.woken || now >= deadline {
                return Ok(report);
            }
            let next = self.mouse.next().map_or(deadline, |at| at.min(deadline));
            let next = next.min(now.saturating_add(self.nap));
            if sleep(&self.wakeup, &self.clock, next) {
                self.woken = true;
                return Ok(None);
            }
        }
    }

    fn woken(&mut self) -> bool {
        self.woken
    }

    fn pressed(&mut self) -> Option<PressedButtons> {
        self.wire.pressed()
    }
}

struct LiveSource {
    source: Box<dyn EventSource>,
    clock: Arc<LiveClock>,
    wakeup: Arc<Wakeup>,
    nap: Duration,
}

impl EventSource for LiveSource {
    fn info(&self) -> &SourceInfo {
        self.source.info()
    }

    fn next_frame(&mut self, deadline: Time) -> ratonera_input::Result<Option<Frame>> {
        loop {
            let now = self.clock.now();
            let frame = self.source.next_frame(now)?;
            let next = deadline.min(now.saturating_add(self.nap));
            if frame.is_some() || now >= deadline || sleep(&self.wakeup, &self.clock, next) {
                return Ok(frame);
            }
        }
    }

    fn grab(&mut self) -> ratonera_input::Result<()> {
        self.source.grab()
    }

    fn ungrab(&mut self) -> ratonera_input::Result<()> {
        self.source.ungrab()
    }
}
