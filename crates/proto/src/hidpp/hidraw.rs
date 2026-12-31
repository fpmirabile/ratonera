//! `Transport` over a real `/dev/hidrawN`. Thin on purpose: it cannot be tested against a mouse
//! here, so everything that can go wrong with the protocol lives above it.
use super::{PressedButtons, Transport};
use crate::{Error, Result};
use ratonera_model::REAL_MICE;
use ratonera_model::clock::{Clock, Time};
use ratonera_model::wake::Wakeup;
use rustix::event::{PollFd, PollFlags, Timespec, epoll, poll};
use rustix::fs::{FlockOperation, Mode, OFlags, flock, open};
use rustix::io::Errno;
use rustix::net::{AddressFamily, SocketAddrUnix, SocketFlags, SocketType, connect, socket_with};
use std::os::fd::OwnedFd;
use std::path::Path;
use std::sync::Arc;

/// Asks Linux which buttons of the mouse are down: `EVIOCGKEY` on its input node, collected into
/// `PressedButtons` on the spot. The node must not be grabbed for this, nor its events read. `None`
/// when it cannot be asked, for example without permission; it is asked again the next time.
/// Called rarely: before buttons are silenced, never while the mouse is just used.
pub type AskLinux = Box<dyn FnMut() -> Option<PressedButtons> + Send>;

pub struct Hidraw {
    fd: OwnedFd,
    clock: Arc<dyn Clock>,
    wakeup: Arc<Wakeup>,
    /// See `also_waits_for`.
    others: Option<Arc<OwnedFd>>,
    woken: bool,
    ask_linux: Option<AskLinux>,
    /// Released when the program ends, however it ends.
    _lock: Option<OwnedFd>,
}

impl Hidraw {
    /// `device` is the one from `discovery`. Refuses a mouse that another Ratonera has open: both
    /// would take each other's answers for their own. `lock_dir` is `$XDG_RUNTIME_DIR/ratonera`.
    /// The lock is per mouse, because two mice on one receiver share the node.
    ///
    /// Without `ask_linux` everything works except for what `Transport::pressed` says.
    pub fn open(
        node: &Path,
        device: u8,
        lock_dir: &Path,
        clock: Arc<dyn Clock>,
        wakeup: Arc<Wakeup>,
        ask_linux: Option<AskLinux>,
    ) -> Result<Self> {
        let name = node.file_name().unwrap_or_default().display();
        let lock = lock(lock_dir, &format!("{name}-{device}.lock"))?;
        let fd = if REAL_MICE {
            let flags = OFlags::RDWR | OFlags::NONBLOCK | OFlags::CLOEXEC;
            open(node, flags, Mode::empty())
        } else {
            simulated(node)
        }
        .map_err(gone_or_io)?;
        Ok(Hidraw {
            fd,
            clock,
            wakeup,
            others: None,
            woken: false,
            ask_linux,
            _lock: Some(lock),
        })
    }

    /// Whatever arrives at a node in this set ends a wait too, as if someone had used the `Waker`: it
    /// is for whoever waits for the mouse, and not read here. It is an epoll set, where each node is
    /// registered with `EPOLLET`.
    pub fn also_waits_for(mut self, others: Arc<OwnedFd>) -> Self {
        self.others = Some(others);
        self
    }
}

/// In a program that may not open real mice, the node is a socket with a simulated one behind it.
/// Connecting to anything else fails without opening it.
fn simulated(node: &Path) -> rustix::io::Result<OwnedFd> {
    let flags = SocketFlags::NONBLOCK | SocketFlags::CLOEXEC;
    let socket = socket_with(AddressFamily::UNIX, SocketType::SEQPACKET, flags, None)?;
    connect(&socket, &SocketAddrUnix::new(node)?)?;
    Ok(socket)
}

fn lock(dir: &Path, name: &str) -> Result<OwnedFd> {
    std::fs::create_dir_all(dir)?;
    let file = std::fs::File::create(dir.join(name))?;
    match flock(&file, FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => Ok(file.into()),
        Err(Errno::WOULDBLOCK) => Err(Error::Refused(
            "another Ratonera is already using this mouse".into(),
        )),
        Err(e) => Err(Error::Io(e.into())),
    }
}

/// Until something new arrives.
fn forget(set: &OwnedFd) -> rustix::io::Result<()> {
    let mut seen = Vec::with_capacity(4);
    let seen = rustix::buffer::spare_capacity(&mut seen);
    match epoll::wait(set, seen, Some(&Timespec::default())) {
        Ok(_) | Err(Errno::INTR) => Ok(()),
        Err(e) => Err(e),
    }
}

/// `EIO` and `ENODEV` are how the kernel says "unplugged" (`drivers/hid/hidraw.c`).
fn gone_or_io(e: Errno) -> Error {
    match e {
        Errno::IO | Errno::NODEV | Errno::NXIO | Errno::NOENT => Error::Gone,
        e => Error::Io(e.into()),
    }
}

impl Transport for Hidraw {
    fn send(&mut self, report: &[u8]) -> Result<()> {
        loop {
            match rustix::io::write(&self.fd, report) {
                Ok(n) if n == report.len() => return Ok(()),
                Ok(_) => return Err(Error::Invalid("half a report was sent".into())),
                Err(Errno::INTR) => {}
                Err(e) => return Err(gone_or_io(e)),
            }
        }
    }

    fn recv(&mut self, deadline: Time) -> Result<Option<Vec<u8>>> {
        // Longer than any report on this node. The kernel gives one report for each read and cuts
        // what does not fit.
        let mut buffer = [0; 64];
        self.woken = false;
        loop {
            match rustix::io::read(&self.fd, &mut buffer) {
                Ok(0) => return Err(Error::Gone),
                Ok(n) => return Ok(Some(buffer[..n].to_vec())),
                Err(Errno::INTR | Errno::AGAIN) => {}
                Err(e) => return Err(gone_or_io(e)),
            }
            let left = deadline.saturating_sub(self.clock.now());
            if left.is_zero() {
                return Ok(None);
            }
            let timeout = Timespec::try_from(left).ok();
            let others = self.others.as_deref();
            let mut fds = [
                PollFd::new(&self.fd, PollFlags::IN),
                PollFd::new(self.wakeup.as_ref(), PollFlags::IN),
                // Without others there are only two.
                PollFd::new(others.unwrap_or(&self.fd), PollFlags::IN),
            ];
            let count = if others.is_some() { 3 } else { 2 };
            match poll(&mut fds[..count], timeout.as_ref()) {
                Err(Errno::INTR) => {}
                Err(e) => return Err(gone_or_io(e)),
                Ok(_) => {
                    let seen = fds[0].revents();
                    let broken = PollFlags::HUP | PollFlags::ERR | PollFlags::NVAL;
                    if seen.intersects(broken) && !seen.contains(PollFlags::IN) {
                        return Err(Error::Gone);
                    }
                    let [_, wakeup, others] = fds.map(|fd| !fd.revents().is_empty());
                    if seen.is_empty() && (wakeup || others) {
                        if wakeup {
                            self.wakeup.clear();
                        }
                        if others && let Some(set) = &self.others {
                            forget(set).map_err(gone_or_io)?;
                        }
                        self.woken = true;
                        return Ok(None);
                    }
                }
            }
        }
    }

    fn woken(&mut self) -> bool {
        self.woken
    }

    fn pressed(&mut self) -> Option<PressedButtons> {
        self.ask_linux.as_mut()?()
    }
}

/// A `SOCK_SEQPACKET` pair behaves like hidraw where it matters: whole messages, and a hang-up
/// when the other side goes away.
#[cfg(test)]
mod tests {
    use super::*;
    use ratonera_model::clock::FakeClock;
    use ratonera_model::wake::{self, Waker};
    use rustix::net::socketpair;
    use std::time::Duration;

    fn pair(clock: &FakeClock) -> (Hidraw, OwnedFd) {
        let (node, mouse, _) = pair_with_waker(clock);
        (node, mouse)
    }

    fn pair_with_waker(clock: &FakeClock) -> (Hidraw, OwnedFd, Waker) {
        let (family, kind) = (AddressFamily::UNIX, SocketType::SEQPACKET);
        let flags = SocketFlags::NONBLOCK | SocketFlags::CLOEXEC;
        let (fd, other) = socketpair(family, kind, flags, None).unwrap();
        let (waker, wakeup) = wake::pair().unwrap();
        let node = Hidraw {
            fd,
            clock: Arc::new(clock.clone()),
            wakeup: Arc::new(wakeup),
            others: None,
            woken: false,
            ask_linux: None,
            _lock: None,
        };
        (node, other, waker)
    }

    #[test]
    fn whole_reports_in_both_directions() {
        let (mut node, mouse) = pair(&FakeClock::default());
        rustix::io::write(&mouse, &[0x10; 7]).unwrap();
        rustix::io::write(&mouse, &[0x11; 20]).unwrap();
        let later = Duration::from_secs(1);
        assert_eq!(node.recv(later).unwrap(), Some(vec![0x10; 7]));
        assert_eq!(node.recv(Time::ZERO).unwrap(), Some(vec![0x11; 20]));
        assert_eq!(node.recv(Time::ZERO).unwrap(), None);
        node.send(&[0x11; 20]).unwrap();
        let mut got = [0; 64];
        assert_eq!(rustix::io::read(&mouse, &mut got).unwrap(), 20);
    }

    #[test]
    fn one_ratonera_for_each_mouse() {
        let dir = crate::hidpp::tests::TempDir::new();
        let first = lock(dir.path(), "hidraw2-1.lock").unwrap();
        assert!(lock(dir.path(), "hidraw2-2.lock").is_ok());
        let second = lock(dir.path(), "hidraw2-1.lock");
        assert!(matches!(second, Err(Error::Refused(_))));
        drop(first);
        assert!(lock(dir.path(), "hidraw2-1.lock").is_ok());
    }

    /// The deadline is an hour away and the clock stands still, so this ends only by being woken.
    #[test]
    fn woken_while_the_mouse_is_silent() {
        let (mut node, mouse, waker) = pair_with_waker(&FakeClock::default());
        let later = Duration::from_secs(3600);
        waker.wake();
        waker.wake();
        rustix::io::write(&mouse, &[0x10; 7]).unwrap();
        // What the mouse says comes first, and being woken is not forgotten over it.
        assert_eq!(node.recv(later).unwrap(), Some(vec![0x10; 7]));
        assert!(!node.woken());
        // Nor over a look that does not wait.
        assert_eq!(node.recv(Time::ZERO).unwrap(), None);
        assert!(!node.woken());
        assert_eq!(node.recv(later).unwrap(), None);
        assert!(node.woken());
        std::thread::scope(|s| {
            let waits = s.spawn(|| node.recv(later).unwrap());
            waker.wake();
            assert_eq!(waits.join().unwrap(), None);
        });
    }

    /// The input node of the same mouse.
    #[test]
    fn woken_by_another_node() {
        let (node, mouse) = pair(&FakeClock::default());
        let set = Arc::new(epoll::create(epoll::CreateFlags::CLOEXEC).unwrap());
        let mut node = node.also_waits_for(set.clone());
        let (input, hand) = std::os::unix::net::UnixStream::pair().unwrap();
        let flags = epoll::EventFlags::IN | epoll::EventFlags::ET;
        epoll::add(&set, &input, epoll::EventData::new_u64(0), flags).unwrap();
        let later = Duration::from_secs(3600);
        for _ in 0..2 {
            rustix::io::write(&hand, &[1]).unwrap();
            assert_eq!(node.recv(later).unwrap(), None);
            assert!(node.woken());
        }
        // Nobody has read it, but that does not end every wait from now on.
        rustix::io::write(&mouse, &[0x10; 7]).unwrap();
        assert_eq!(node.recv(later).unwrap(), Some(vec![0x10; 7]));
        std::thread::scope(|s| {
            let waits = s.spawn(|| node.recv(later).unwrap());
            rustix::io::write(&hand, &[1]).unwrap();
            assert_eq!(waits.join().unwrap(), None);
        });
    }

    /// The node of our G502 has the keys of a keyboard too.
    #[test]
    fn only_mouse_buttons_are_heard_of() {
        let (mut node, _mouse) = pair(&FakeClock::default());
        assert_eq!(node.pressed(), None);
        node.ask_linux = Some(Box::new(|| Some((0..=0x2FF).collect())));
        assert_eq!(node.pressed(), Some((0x110..=0x11F).collect()));
        node.ask_linux = Some(Box::new(|| None));
        assert_eq!(node.pressed(), None);
    }

    #[test]
    fn unplugged() {
        let (mut node, mouse) = pair(&FakeClock::default());
        rustix::io::write(&mouse, &[0x10; 7]).unwrap();
        drop(mouse);
        let later = Duration::from_secs(1);
        assert!(node.recv(later).unwrap().is_some());
        assert!(matches!(node.recv(later), Err(Error::Gone)));
    }
}
