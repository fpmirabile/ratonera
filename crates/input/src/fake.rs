//! A desktop, a mouse and virtual devices that exist only in memory. The test keeps `FakeDesktop`
//! and `FakeMouse`, whose clones share their state, and gives `FakeSource` and `FakeOutput` to the
//! code under test. Dropping those two does what the kernel does when a program dies.
#![expect(clippy::unwrap_used, reason = "only for tests")]
use crate::{
    EV_KEY, Error, EventSource, Frame, InputEvent, Movement, OutputDevice, PointerSettings, Result,
    SourceInfo, VirtualOutput, waiting,
};
use ratonera_model::clock::{Clock, FakeClock, Time};
use ratonera_model::is_on_keyboard;
use std::collections::{BTreeSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};

/// Everything the user's programs would receive, from real and virtual devices alike, in order.
#[derive(Clone, Default)]
pub struct FakeDesktop(Arc<Mutex<Vec<(OutputDevice, Frame)>>>);

impl FakeDesktop {
    pub fn receive(&self, device: OutputDevice, frame: Frame) {
        self.0.lock().unwrap().push((device, frame));
    }

    /// What arrived since the last call.
    pub fn take(&self) -> Vec<(OutputDevice, Frame)> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

/// Keys that are down, as the kernel tracks them for each device.
#[derive(Default)]
struct Held(BTreeSet<u16>);

impl Held {
    fn update(&mut self, frame: &[InputEvent]) {
        for e in frame.iter().filter(|e| e.kind == EV_KEY) {
            if e.value == 0 {
                self.0.remove(&e.code);
            } else {
                self.0.insert(e.code);
            }
        }
    }

    /// What the kernel sends when a device disappears.
    fn release(&mut self) -> Frame {
        std::mem::take(&mut self.0)
            .into_iter()
            .map(|code| InputEvent::key(code, false))
            .collect()
    }
}

pub struct FakeOutput {
    desktop: FakeDesktop,
    /// What the virtual keyboard offers beyond what an action can press.
    more_keys: BTreeSet<u16>,
    mouse: Held,
    keyboard: Held,
}

impl FakeOutput {
    pub fn new(desktop: FakeDesktop) -> Self {
        Self::with_keys(desktop, BTreeSet::new())
    }

    /// For a mouse that is a keyboard too: its `SourceInfo::keyboard_keys`.
    pub fn with_keys(desktop: FakeDesktop, more_keys: BTreeSet<u16>) -> Self {
        FakeOutput {
            desktop,
            more_keys,
            mouse: Held::default(),
            keyboard: Held::default(),
        }
    }
}

impl VirtualOutput for FakeOutput {
    fn emit(&mut self, device: OutputDevice, frame: &[InputEvent]) -> Result<()> {
        let mut frame = frame.to_vec();
        match device {
            OutputDevice::Mouse => self.mouse.update(&frame),
            OutputDevice::Keyboard => {
                // The kernel drops what a device does not offer.
                let offered = |code| is_on_keyboard(code) || self.more_keys.contains(&code);
                frame.retain(|e| e.kind != EV_KEY || offered(e.code));
                if frame.is_empty() {
                    return Ok(());
                }
                self.keyboard.update(&frame);
            }
        }
        self.desktop.receive(device, frame);
        Ok(())
    }
}

impl Drop for FakeOutput {
    fn drop(&mut self) {
        for (device, held) in [
            (OutputDevice::Mouse, &mut self.mouse),
            (OutputDevice::Keyboard, &mut self.keyboard),
        ] {
            let frame = held.release();
            if !frame.is_empty() {
                self.desktop.receive(device, frame);
            }
        }
    }
}

/// Counts how often the pointer settings were copied.
#[derive(Clone, Default)]
pub struct FakeSettings(Arc<Mutex<u32>>);

impl FakeSettings {
    pub fn copies(&self) -> u32 {
        *self.0.lock().unwrap()
    }
}

impl PointerSettings for FakeSettings {
    fn copy_to_virtual(&mut self) {
        *self.0.lock().unwrap() += 1;
    }
}

/// A mouse whose frames are scripted in advance. It moves the clock instead of waiting.
#[derive(Clone)]
pub struct FakeMouse {
    info: SourceInfo,
    clock: FakeClock,
    desktop: FakeDesktop,
    state: Arc<Mutex<SourceState>>,
}

#[derive(Default)]
struct SourceState {
    script: VecDeque<(Time, Frame)>,
    unread: VecDeque<Frame>,
    held: Held,
    grabbed: bool,
    gone: bool,
    /// A new one is a new node.
    connection: u32,
    /// Frames end the wait for the native driver.
    wakes: bool,
    woken: bool,
}

impl SourceState {
    /// Whether the desktop gets it too.
    fn send(&mut self, frame: Frame) -> bool {
        self.held.update(&frame);
        self.unread.push_back(frame);
        self.woken |= self.wakes;
        !self.grabbed
    }
}

impl FakeMouse {
    pub fn new(info: SourceInfo, clock: FakeClock, desktop: FakeDesktop) -> Self {
        FakeMouse {
            info,
            clock,
            desktop,
            state: Arc::default(),
        }
    }

    /// What a program gets when it opens the node. Open it once at a time.
    pub fn open(&self) -> FakeSource {
        let mut s = self.happened();
        s.unread.clear();
        (s.wakes, s.woken) = (false, false);
        FakeSource {
            mouse: self.clone(),
            connection: s.connection,
        }
    }

    /// The hand does this at `at`. Call in order of time.
    pub fn script(&self, at: Time, frame: Frame) {
        let mut s = self.state.lock().unwrap();
        assert!(s.script.back().is_none_or(|(last, _)| *last <= at));
        s.script.push_back((at, frame));
    }

    /// For a mouse that is simulated elsewhere: whoever reads the node gets it. False when it is held
    /// back from the desktop, which that mouse otherwise tells by itself.
    pub fn show(&self, frame: Frame) -> bool {
        self.state.lock().unwrap().send(frame)
    }

    /// Whether a frame has come since the last call that must end the wait for the native driver.
    pub fn take_wake(&self) -> bool {
        std::mem::take(&mut self.state.lock().unwrap().woken)
    }

    pub fn unplug(&self) {
        let mut s = self.happened();
        let frame = s.held.release();
        if !s.grabbed && !frame.is_empty() {
            self.desktop.receive(OutputDevice::Mouse, frame);
        }
        s.grabbed = false;
        s.gone = true;
    }

    /// What was open before stays gone.
    pub fn plug_in(&self) {
        let mut s = self.state.lock().unwrap();
        s.gone = false;
        s.connection += 1;
    }

    pub fn info(&self) -> &SourceInfo {
        &self.info
    }

    /// Lets everything scripted up to now happen, for when no program looks at the mouse.
    pub fn catch_up(&self) {
        drop(self.happened());
    }

    pub fn is_grabbed(&self) -> bool {
        self.state.lock().unwrap().grabbed
    }

    /// Lets everything scripted up to now happen, whether or not anybody reads it.
    fn happened(&self) -> MutexGuard<'_, SourceState> {
        let now = self.clock.now();
        let mut s = self.state.lock().unwrap();
        while !s.gone && s.script.front().is_some_and(|(at, _)| *at <= now) {
            let (_, frame) = s.script.pop_front().unwrap();
            if s.send(frame.clone()) {
                self.desktop.receive(OutputDevice::Mouse, frame);
            }
        }
        s
    }
}

pub struct FakeSource {
    mouse: FakeMouse,
    connection: u32,
}

impl FakeSource {
    fn present(&self) -> Result<MutexGuard<'_, SourceState>> {
        let s = self.mouse.happened();
        if s.gone || s.connection != self.connection {
            return Err(Error::Gone);
        }
        Ok(s)
    }
}

impl EventSource for FakeSource {
    fn info(&self) -> &SourceInfo {
        &self.mouse.info
    }

    fn next_frame(&mut self, deadline: Time) -> Result<Option<Frame>> {
        let mut s = self.present()?;
        if let Some(frame) = s.unread.pop_front() {
            return Ok(Some(frame));
        }
        let next = s.script.front().map_or(deadline, |(at, _)| *at);
        drop(s);
        self.mouse.clock.advance_to(next.min(deadline));
        Ok(self.present()?.unread.pop_front())
    }

    fn grab(&mut self) -> Result<()> {
        let mut s = self.present()?;
        if s.grabbed {
            return Ok(());
        }
        if !s.held.0.is_empty() {
            return Err(Error::ButtonHeld);
        }
        s.unread.clear();
        s.grabbed = true;
        Ok(())
    }

    fn ungrab(&mut self) -> Result<()> {
        let mut s = self.present()?;
        if s.grabbed {
            s.unread.clear();
            s.grabbed = false;
        }
        Ok(())
    }
}

impl Movement for FakeSource {
    fn keyboard_keys(&self) -> BTreeSet<u16> {
        self.mouse.info.keyboard_keys()
    }

    fn hold(&mut self) -> Result<()> {
        self.grab()?;
        self.present()?.wakes = true;
        Ok(())
    }

    fn frames(&mut self) -> Result<Vec<Frame>> {
        if !self.present()?.wakes {
            return Ok(vec![]);
        }
        waiting(self)
    }

    fn let_go(&mut self) -> Result<()> {
        self.ungrab()?;
        self.present()?.wakes = false;
        Ok(())
    }

    fn look(&mut self) -> Result<()> {
        let mut s = self.present()?;
        s.unread.clear();
        s.wakes = true;
        Ok(())
    }
}

impl Drop for FakeSource {
    fn drop(&mut self) {
        let mut s = self.mouse.happened();
        if s.connection == self.connection {
            (s.grabbed, s.wakes) = (false, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratonera_model::{BTN_SIDE, Bus, MouseId};
    use std::time::Duration;

    const MS: Duration = Duration::from_millis(1);

    fn setup() -> (FakeMouse, FakeClock, FakeDesktop) {
        let (clock, desktop) = (FakeClock::default(), FakeDesktop::default());
        let info = SourceInfo {
            id: MouseId {
                bus: Bus::Usb,
                vendor: 0x1234,
                product: 0x5678,
                child: None,
            },
            name: "Fake".into(),
            keys: [BTN_SIDE].into(),
            axes: BTreeSet::new(),
        };
        let mouse = FakeMouse::new(info, clock.clone(), desktop.clone());
        (mouse, clock, desktop)
    }

    fn side(down: bool) -> Frame {
        vec![InputEvent::key(BTN_SIDE, down)]
    }

    #[test]
    fn grab_waits_for_release_and_then_hides_the_mouse() {
        let (hand, clock, desktop) = setup();
        let mut m = hand.open();
        hand.script(10 * MS, side(true));
        hand.script(20 * MS, side(false));
        hand.script(30 * MS, side(true));

        assert_eq!(m.next_frame(5 * MS).unwrap(), None);
        assert_eq!(clock.now(), 5 * MS);
        assert_eq!(m.next_frame(50 * MS).unwrap(), Some(side(true)));
        assert_eq!(clock.now(), 10 * MS);
        assert!(matches!(m.grab(), Err(Error::ButtonHeld)));

        // The release reaches the desktop although nobody read it yet, so the grab drops it.
        clock.advance_to(20 * MS);
        m.grab().unwrap();
        assert_eq!(desktop.take().len(), 2);
        assert_eq!(m.next_frame(50 * MS).unwrap(), Some(side(true)));
        assert!(desktop.take().is_empty());

        hand.unplug();
        assert!(matches!(m.next_frame(50 * MS), Err(Error::Gone)));
    }

    #[test]
    fn a_dead_program_holds_no_mouse() {
        let (hand, clock, desktop) = setup();
        let mut m = hand.open();
        m.grab().unwrap();
        hand.script(10 * MS, side(true));
        hand.script(20 * MS, side(false));
        hand.script(30 * MS, side(true));
        clock.advance_to(20 * MS);
        assert!(hand.is_grabbed());
        drop(m);
        assert!(!hand.is_grabbed() && desktop.take().is_empty());
        clock.advance_to(30 * MS);
        assert_eq!(hand.open().next_frame(30 * MS).unwrap(), None);
        assert_eq!(desktop.take(), [(OutputDevice::Mouse, side(true))]);
    }

    #[test]
    fn a_dead_program_holds_no_keys() {
        let desktop = FakeDesktop::default();
        let mut out = FakeOutput::new(desktop.clone());
        out.emit(OutputDevice::Keyboard, &[InputEvent::key(30, true)])
            .unwrap();
        desktop.take();
        drop(out);
        assert_eq!(
            desktop.take(),
            [(OutputDevice::Keyboard, vec![InputEvent::key(30, false)])]
        );
    }
}
