//! The real devices: thin wrappers over evdev and uinput. The logic is in `frames`, `generic` and
//! `find`. What was tried on a real mouse is in `agents/real-devices.md`.
use crate::find::Found;
use crate::frames::Frames;
use crate::{
    Error, EventSource, Frame, InputEvent, MSC_SCAN, Movement, OutputDevice, REL_HWHEEL,
    REL_HWHEEL_HI_RES, REL_WHEEL, REL_WHEEL_HI_RES, REL_X, REL_Y, Result, SourceInfo,
    VIRTUAL_MOUSE, VirtualOutput, keyboard_keys, waiting,
};
use evdev::raw_stream::RawDevice;
use evdev::uinput::VirtualDevice;
use evdev::{AttributeSet, BusType, EvdevEnum, InputId, KeyCode, MiscCode, RelativeAxisCode};
use ratonera_model::clock::{Clock, Time};
use ratonera_model::wake::Wakeup;
use ratonera_model::{COMMON_BUTTONS, MOUSE_BUTTONS, REAL_MICE, is_on_keyboard};
use rustix::event::{PollFd, PollFlags, Timespec, epoll, poll};
use rustix::fs::{Mode, OFlags};
use rustix::io::Errno;
use std::collections::BTreeSet;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// How long the desktop gets to notice new virtual devices, because it misses what is sent
/// before. [assumption: to be measured together with G1]
const NOTICED: Duration = Duration::from_millis(500);

/// Never USB or Bluetooth, whatever a game would like: libinput takes only those for a mouse, and
/// whoever has their touchpad off while a mouse is connected would lose it for as long as we run.
/// Source: `src/evdev.c`, lines 506 to 514, of libinput 1.33.1.
const BUS: BusType = BusType::BUS_VIRTUAL;

/// False when `deadline` came first, or someone used the `Waker`. A deadline in the past only
/// looks, and leaves the wake for the next wait. A broken descriptor counts as readable: reading
/// it says why.
fn wait_readable(
    fd: BorrowedFd,
    wakeup: &Wakeup,
    clock: &dyn Clock,
    deadline: Time,
) -> Result<bool> {
    loop {
        let left = deadline.saturating_sub(clock.now());
        let waits = !left.is_zero();
        // A deadline too far away to be written down is no deadline.
        let left = Timespec::try_from(left).ok();
        let mut fds = [
            PollFd::from_borrowed_fd(fd, PollFlags::IN),
            PollFd::new(wakeup, PollFlags::IN),
        ];
        match poll(&mut fds, left.as_ref()) {
            Ok(_) if !fds[0].revents().is_empty() => return Ok(true),
            Ok(_) => {
                if waits {
                    wakeup.clear();
                }
                return Ok(false);
            }
            Err(Errno::INTR) => {}
            Err(e) => return Err(Error::Io(e.into())),
        }
    }
}

fn failed(e: io::Error) -> Error {
    if Errno::from_io_error(&e) == Some(Errno::NODEV) {
        Error::Gone
    } else {
        Error::Io(e)
    }
}

fn codes<T: EvdevEnum>(set: Option<&evdev::AttributeSetRef<T>>) -> BTreeSet<u16> {
    let set = set.into_iter().flat_map(|s| s.iter());
    set.map(|code| code.to_index() as u16).collect()
}

/// Opens the node of a mouse and makes sure that it still is that mouse.
fn open(found: &Found) -> Result<RawDevice> {
    if found.needs_consent {
        let what = "this mouse also has the keys of a keyboard, and nobody has agreed to that";
        return Err(Error::Refused(what.into()));
    }
    only_real()?;
    let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let fd = rustix::fs::open(&found.node, flags, Mode::empty()).map_err(io::Error::from)?;
    let device = RawDevice::from_fd(fd).map_err(failed)?;
    // The number may have passed to another device since we looked, even to a keyboard.
    if codes(device.supported_keys()) != found.info.keys
        || codes(device.supported_relative_axes()) != found.info.axes
        || device.name().map(str::trim) != Some(&found.info.name)
    {
        return Err(Error::Gone);
    }
    Ok(device)
}

fn only_real() -> Result<()> {
    if REAL_MICE {
        return Ok(());
    }
    let what = "this program was built without access to real mice";
    Err(Error::Io(io::Error::new(io::ErrorKind::Unsupported, what)))
}

/// Which mouse buttons are down, asked without taking the mouse or reading what it sends.
pub struct ButtonsDown(RawDevice);

impl ButtonsDown {
    pub fn open(found: &Found) -> Result<Self> {
        open(found).map(ButtonsDown)
    }

    /// The keys of a mouse that is a keyboard too are dropped here (agents/input.md).
    pub fn now(&self) -> Result<BTreeSet<u16>> {
        let down = self.0.get_key_state().map_err(failed)?;
        let mouse = codes(Some(&*down)).into_iter();
        Ok(mouse.filter(|c| MOUSE_BUTTONS.contains(c)).collect())
    }
}

/// The input node of a real mouse.
pub struct EvdevSource {
    info: SourceInfo,
    device: RawDevice,
    clock: Arc<dyn Clock>,
    wakeup: Arc<Wakeup>,
    frames: Frames,
    /// See `for_native_path`.
    ends_wait: Option<Arc<OwnedFd>>,
    is_looked_at: bool,
}

/// For `EvdevSource::for_native_path` and `Hidraw::also_waits_for`: the nodes in it end the wait for
/// the native driver of the same mouse. One for each mouse, empty at first.
pub fn waits() -> Result<Arc<OwnedFd>> {
    let set = epoll::create(epoll::CreateFlags::CLOEXEC).map_err(io::Error::from)?;
    Ok(Arc::new(set))
}

/// Frames of `node` end the wait on `waits`, or no longer. Once for each time that something comes:
/// whoever waits does not read them, and would find them there again and again. Repeating it is
/// harmless.
fn ends_wait(waits: &OwnedFd, node: BorrowedFd, on: bool) -> Result<()> {
    let flags = epoll::EventFlags::IN | epoll::EventFlags::ET;
    let done = if on {
        epoll::add(waits, node, epoll::EventData::new_u64(0), flags)
    } else {
        epoll::delete(waits, node)
    };
    match done {
        Ok(()) | Err(Errno::EXIST | Errno::NOENT) => Ok(()),
        Err(e) => Err(Error::Io(e.into())),
    }
}

impl EvdevSource {
    pub fn open(found: &Found, clock: Arc<dyn Clock>, wakeup: Arc<Wakeup>) -> Result<Self> {
        let device = open(found)?;
        let mut source = EvdevSource {
            info: found.info.clone(),
            device,
            clock,
            wakeup,
            frames: Frames::default(),
            ends_wait: None,
            is_looked_at: false,
        };
        source.start_over()?;
        Ok(source)
    }

    /// A `Movement`. `waits` is the set that the `Hidraw` of this mouse waits for too.
    pub fn for_native_path(
        found: &Found,
        clock: Arc<dyn Clock>,
        wakeup: Arc<Wakeup>,
        waits: Arc<OwnedFd>,
    ) -> Result<Self> {
        let mut source = Self::open(found, clock, wakeup)?;
        source.ends_wait = Some(waits);
        Ok(source)
    }

    fn ends_wait(&self, on: bool) -> Result<()> {
        let waits = self.ends_wait.as_ref();
        waits.map_or(Ok(()), |waits| ends_wait(waits, self.device.as_fd(), on))
    }

    /// Takes what is waiting. False when there was nothing.
    fn read(&mut self) -> Result<bool> {
        let events = match self.device.fetch_events() {
            Ok(events) => events,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(false),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => return Ok(true),
            Err(e) => return Err(failed(e)),
        };
        for e in events {
            self.frames.push(InputEvent {
                kind: e.event_type().0,
                code: e.code(),
                value: e.value(),
            });
        }
        if self.frames.lost() {
            self.keys_down()?;
        }
        Ok(true)
    }

    /// Asking makes the kernel drop the key events that wait to be read (`evdev_handle_get_val`
    /// in `drivers/input/evdev.c`), so the answer must always go into `frames`.
    fn keys_down(&mut self) -> Result<BTreeSet<u16>> {
        let down = codes(Some(&*self.device.get_key_state().map_err(failed)?));
        self.frames.repair(&down);
        Ok(down)
    }

    /// Discards everything that waits, and returns the keys that are down now.
    fn start_over(&mut self) -> Result<BTreeSet<u16>> {
        while self.read()? {}
        let down = self.keys_down()?;
        self.frames = Frames::new(down.clone());
        Ok(down)
    }
}

impl EventSource for EvdevSource {
    fn info(&self) -> &SourceInfo {
        &self.info
    }

    fn next_frame(&mut self, deadline: Time) -> Result<Option<Frame>> {
        loop {
            if let Some(frame) = self.frames.pop() {
                return Ok(Some(frame));
            }
            if !wait_readable(
                self.device.as_fd(),
                &self.wakeup,
                self.clock.as_ref(),
                deadline,
            )? {
                return Ok(None);
            }
            self.read()?;
        }
    }

    fn grab(&mut self) -> Result<()> {
        if self.device.is_grabbed() {
            return Ok(());
        }
        if !self.keys_down()?.is_empty() {
            return Err(Error::ButtonHeld);
        }
        self.device.grab().map_err(|e| match e.kind() {
            io::ErrorKind::ResourceBusy => {
                Error::Refused("another app has taken this mouse".into())
            }
            _ => failed(e),
        })?;
        if !self.start_over()?.is_empty() {
            self.device.ungrab().map_err(failed)?;
            return Err(Error::ButtonHeld);
        }
        Ok(())
    }

    fn ungrab(&mut self) -> Result<()> {
        if self.device.is_grabbed() {
            self.device.ungrab().map_err(failed)?;
            self.start_over()?;
        }
        Ok(())
    }
}

impl Movement for EvdevSource {
    fn keyboard_keys(&self) -> BTreeSet<u16> {
        self.info.keyboard_keys()
    }

    fn hold(&mut self) -> Result<()> {
        // Before the grab: if this fails, nothing is held.
        self.ends_wait(true)?;
        let done = self.grab();
        if done.is_err() {
            let _ = self.ends_wait(self.is_looked_at);
        }
        done
    }

    fn frames(&mut self) -> Result<Vec<Frame>> {
        if !self.device.is_grabbed() && !self.is_looked_at {
            return Ok(vec![]);
        }
        waiting(self)
    }

    fn let_go(&mut self) -> Result<()> {
        self.ungrab()?;
        self.ends_wait(self.is_looked_at)
    }

    fn look(&mut self) -> Result<()> {
        self.start_over()?;
        self.is_looked_at = true;
        self.ends_wait(true)
    }
}

/// One virtual mouse and one virtual keyboard.
pub struct UinputOutput {
    mouse: VirtualDevice,
    keyboard: VirtualDevice,
}

impl UinputOutput {
    /// `keys` and `axes` are those of the real mouse. On the native path there are no `axes`, and
    /// `keys` are the codes of the buttons in the device file, which `Mouse::can_send` allows, and
    /// all of its input node, which `Scrolling` passes on.
    /// Blocks for a moment, until the desktop has noticed the new devices.
    pub fn create(name: &str, keys: &BTreeSet<u16>, axes: &BTreeSet<u16>) -> Result<Self> {
        only_real()?;
        let axes: AttributeSet<_> = mouse_axes(axes).into_iter().map(RelativeAxisCode).collect();
        // The kernel takes names of up to 79 bytes, and `evdev` panics on longer ones.
        let short = &name[..name.floor_char_boundary(50)];
        let build = |name: &str, product: u16, keys: BTreeSet<u16>| {
            let keys: AttributeSet<_> = keys.into_iter().map(KeyCode).collect();
            let name = format!("{name} ({short})");
            let scan: AttributeSet<_> = [MiscCode(MSC_SCAN)].into_iter().collect();
            let builder = VirtualDevice::builder()?
                .name(&name)
                .input_id(InputId::new(BUS, 0, product, 1))
                .with_keys(&keys)?
                .with_msc(&scan)?;
            if product == 1 {
                builder.with_relative_axes(&axes)?.build()
            } else {
                builder.build()
            }
        };
        let output = UinputOutput {
            mouse: build(VIRTUAL_MOUSE, 1, mouse_keys(keys))?,
            keyboard: build("Ratonera virtual keyboard", 2, typed_keys(keys))?,
        };
        std::thread::sleep(NOTICED);
        Ok(output)
    }

    /// The node of the virtual mouse, by which the desktop knows it (for `PointerSettings`).
    pub fn mouse_node(&mut self) -> Result<PathBuf> {
        let mut nodes = self.mouse.enumerate_dev_nodes_blocking()?;
        Ok(nodes.next().ok_or(Error::Gone)??)
    }
}

impl VirtualOutput for UinputOutput {
    fn emit(&mut self, device: OutputDevice, frame: &[InputEvent]) -> Result<()> {
        let events: Vec<_> = frame
            .iter()
            .map(|e| evdev::InputEvent::new(e.kind, e.code, e.value))
            .collect();
        let device = match device {
            OutputDevice::Mouse => &mut self.mouse,
            OutputDevice::Keyboard => &mut self.keyboard,
        };
        Ok(device.emit(&events)?)
    }
}

/// The common ones, so that every mouse action works, and the buttons of the real one.
/// `Mouse::can_send` counts on this.
fn mouse_keys(real: &BTreeSet<u16>) -> BTreeSet<u16> {
    let keyboard = keyboard_keys(real);
    let buttons = real.difference(&keyboard).copied();
    COMMON_BUTTONS.chain(buttons).collect()
}

/// What an action can press, and all that a mouse with a keyboard in it sends by itself, also what
/// no action may press.
fn typed_keys(real: &BTreeSet<u16>) -> BTreeSet<u16> {
    let for_actions = (1..=248).filter(|k| is_on_keyboard(*k));
    for_actions.chain(keyboard_keys(real)).collect()
}

/// libinput ignores the plain wheel of a device that offers the fine one and never uses it, so
/// the fine one is left out when only the plain one will be passed on.
/// Source: <https://wayland.freedesktop.org/libinput/doc/1.26.0/incorrectly-enabled-hires.html>
fn mouse_axes(real: &BTreeSet<u16>) -> BTreeSet<u16> {
    let mut axes: BTreeSet<u16> = [REL_X, REL_Y].into_iter().chain(real.clone()).collect();
    for (plain, fine) in [
        (REL_WHEEL, REL_WHEEL_HI_RES),
        (REL_HWHEEL, REL_HWHEEL_HI_RES),
    ] {
        if axes.insert(plain) {
            axes.insert(fine);
        }
    }
    axes
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratonera_model::clock::FakeClock;
    use ratonera_model::wake;
    use std::io::Write;
    use std::os::unix::net::UnixStream;

    /// As the wait of `Hidraw` does it.
    #[test]
    fn a_node_ends_the_wait_once_for_each_time() {
        let (node, mut mouse) = UnixStream::pair().unwrap();
        let waits = waits().unwrap();
        let ended = || {
            let mut fds = [PollFd::new(&waits, PollFlags::IN)];
            let ended = poll(&mut fds, Some(&Timespec::default())).unwrap() == 1;
            let mut seen = Vec::with_capacity(1);
            let seen = rustix::buffer::spare_capacity(&mut seen);
            epoll::wait(&waits, seen, Some(&Timespec::default())).unwrap();
            ended
        };
        mouse.write_all(&[1]).unwrap();
        assert!(!ended(), "nobody has asked for it");
        ends_wait(&waits, node.as_fd(), true).unwrap();
        assert!(
            ended() && !ended(),
            "nobody has read it, and it is not told again"
        );
        mouse.write_all(&[1]).unwrap();
        assert!(ended());
        ends_wait(&waits, node.as_fd(), true).unwrap();
        ends_wait(&waits, node.as_fd(), false).unwrap();
        ends_wait(&waits, node.as_fd(), false).unwrap();
        mouse.write_all(&[1]).unwrap();
        assert!(!ended());
        ends_wait(&waits, node.as_fd(), true).unwrap();
        assert!(ended());
        // Closing it is enough.
        mouse.write_all(&[1]).unwrap();
        drop(node);
        assert!(!ended());
    }

    #[test]
    fn a_look_without_waiting_leaves_the_wake_for_the_next_wait() {
        let (_mouse, node) = UnixStream::pair().unwrap();
        let (waker, wakeup) = wake::pair().unwrap();
        let clock = FakeClock::default();
        let wait = |deadline| wait_readable(node.as_fd(), &wakeup, &clock, deadline).unwrap();
        let woken = || wait_readable(wakeup.as_fd(), &wakeup, &clock, Time::ZERO).unwrap();
        waker.wake();
        assert!(!wait(Time::ZERO));
        assert!(woken());
        // It ends one wait, long before the deadline, and no more than one.
        assert!(!wait(Duration::from_secs(3600)));
        assert!(!woken());
    }

    /// Before the node is even opened.
    #[test]
    fn a_mouse_with_keys_is_not_opened_without_consent() {
        let id = ratonera_model::MouseId {
            bus: ratonera_model::Bus::Usb,
            vendor: 0x1234,
            product: 0x5678,
            child: None,
        };
        let mut found = Found {
            place: "/devices/nowhere".into(),
            node: "/nowhere/event0".into(),
            info: SourceInfo {
                id,
                name: "Mouse with keys".into(),
                keys: [30, 0x110].into(),
                axes: [REL_X, REL_Y].into(),
            },
            needs_consent: true,
        };
        let open = |found: &Found| {
            let (_waker, wakeup) = wake::pair().unwrap();
            EvdevSource::open(found, Arc::new(FakeClock::default()), Arc::new(wakeup)).err()
        };
        assert!(matches!(open(&found), Some(Error::Refused(_))));
        found.needs_consent = false;
        assert!(matches!(open(&found), Some(Error::Io(_))));
    }

    /// The kernel drops without a word what a device does not offer.
    #[test]
    fn every_key_of_the_real_node_is_on_one_virtual_device() {
        // `KEY_A`, two that no action may press, one that few keyboards have, and two buttons.
        let mixed = BTreeSet::from([30, 99, 116, 0x100, 0x1b8, 0x111, 0x11f]);
        let (mouse, keyboard) = (mouse_keys(&mixed), typed_keys(&mixed));
        assert!(
            [30, 99, 116, 0x100, 0x1b8]
                .iter()
                .all(|k| keyboard.contains(k))
        );
        assert!([0x111, 0x11f].iter().all(|k| mouse.contains(k)));
        assert!(mouse.is_disjoint(&keyboard));
        // Without letters it is a mouse with odd buttons.
        let odd = BTreeSet::from([115, 0x111, 0x1b8]);
        assert!(odd.is_subset(&mouse_keys(&odd)));
        assert_eq!(typed_keys(&odd), typed_keys(&BTreeSet::new()));
    }

    #[test]
    fn the_virtual_mouse_switches_no_touchpad_off() {
        assert!(BUS != BusType::BUS_USB && BUS != BusType::BUS_BLUETOOTH);
    }

    #[test]
    fn fine_wheel_only_when_it_will_be_used() {
        let all = |real: &[u16]| mouse_axes(&real.iter().copied().collect());
        let native = all(&[]);
        assert!(native.contains(&REL_X) && native.contains(&REL_Y));
        assert!(native.contains(&REL_WHEEL_HI_RES) && native.contains(&REL_HWHEEL_HI_RES));
        let old = all(&[REL_X, REL_Y, REL_WHEEL]);
        assert!(old.contains(&REL_WHEEL) && !old.contains(&REL_WHEEL_HI_RES));
        assert!(old.contains(&REL_HWHEEL_HI_RES));
    }
}
