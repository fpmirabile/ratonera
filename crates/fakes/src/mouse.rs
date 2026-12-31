//! The simulated mouse where the program expects a real one: a socket in place of `hidraw2`.
use ratonera_input::fake::FakeDesktop;
use ratonera_model::clock::{Clock, FakeClock};
use ratonera_model::device;
use ratonera_proto::hidpp::{Transport, restores_owed};
use ratonera_sim::hidpp::{Setup, SimMouse};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::net::{
    AddressFamily, RecvFlags, SendFlags, SocketAddrUnix, SocketFlags, SocketType, accept, bind,
    listen, recv, send, socket_with,
};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Instant;

pub struct Mouse {
    pub root: PathBuf,
    pub sim: SimMouse,
    /// Where a program notes what it owes the mouse.
    pub state: PathBuf,
    is_over: Arc<AtomicBool>,
    server: Option<JoinHandle<()>>,
}

impl Mouse {
    /// A G502 X PLUS at `node`. Everything of this computer is below `root`, which is removed at the
    /// end.
    pub fn new(root: PathBuf, node: &Path, state: PathBuf) -> Self {
        let spec = device::named("g502-x-plus").unwrap();
        let clock = FakeClock::default();
        let sim = SimMouse::new(
            &spec,
            Setup::default(),
            clock.clone(),
            FakeDesktop::default(),
        );

        let flags = SocketFlags::NONBLOCK | SocketFlags::CLOEXEC;
        let listener =
            socket_with(AddressFamily::UNIX, SocketType::SEQPACKET, flags, None).unwrap();
        bind(&listener, &SocketAddrUnix::new(node).unwrap()).unwrap();
        listen(&listener, 4).unwrap();
        let is_over = Arc::new(AtomicBool::new(false));
        let server = std::thread::spawn({
            let (sim, is_over) = (sim.clone(), is_over.clone());
            move || serve(&listener, &sim, &clock, &is_over)
        });
        Mouse {
            root,
            sim,
            state,
            is_over,
            server: Some(server),
        }
    }

    pub fn is_as_found(&self) {
        assert_eq!(self.sim.violations(), [""; 0]);
        assert_eq!(restores_owed(&self.state).unwrap(), 0);
        assert_eq!(self.sim.table(), self.sim.stock_table());
        assert!(self.sim.is_on_its_own() && !self.sim.is_spied_on());
        assert_eq!((self.sim.dpi(), self.sim.report_rate_hz()), (1200, 1000));
    }
}

impl Drop for Mouse {
    fn drop(&mut self) {
        self.is_over.store(true, Ordering::Relaxed);
        let _ = self.server.take().map(JoinHandle::join);
        if !std::thread::panicking() {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }
}

/// Carries reports between the program and the simulator, in real time.
fn serve(node: &OwnedFd, sim: &SimMouse, clock: &FakeClock, is_over: &AtomicBool) {
    let start = Instant::now();
    let mut program = None;
    let millisecond = Timespec {
        tv_sec: 0,
        tv_nsec: 1_000_000,
    };
    while !is_over.load(Ordering::Relaxed) {
        clock.advance_to(start.elapsed());
        let waits_for = program.as_ref().map_or(node, |(socket, _)| socket);
        let _ = poll(
            &mut [PollFd::new(waits_for, PollFlags::IN)],
            Some(&millisecond),
        );
        clock.advance_to(start.elapsed());
        let Some((socket, wire)) = &mut program else {
            program = accept(node).ok().map(|socket| (socket, sim.connect()));
            continue;
        };
        let mut buffer = [0; 64];
        match recv(&*socket, &mut buffer, RecvFlags::DONTWAIT) {
            Ok((_, 0)) => {
                program = None;
                continue;
            }
            Ok((_, count)) => wire.send(&buffer[..count]).unwrap(),
            Err(_) => {}
        }
        while let Ok(Some(report)) = wire.recv(clock.now()) {
            let _ = send(&*socket, &report, SendFlags::NOSIGNAL | SendFlags::DONTWAIT);
        }
    }
}
