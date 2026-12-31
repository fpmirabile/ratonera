//! What `restore` needs from a computer, so that it can be tested on a simulated one.
use ratonera_daemon::linux::{self, Connected, Folders, LinuxAccess};
use ratonera_model::clock::{Clock, SystemClock, Time};
use ratonera_model::wake::{self, Waker, Wakeup};
use ratonera_proto::hidpp::HidppMouse;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

pub trait Computer {
    fn clock(&self) -> Arc<dyn Clock>;
    fn pause(&self, time: Duration);
    /// The person's folder for what is owed to a mouse.
    fn state(&self) -> &Path;
    /// With our own device files only.
    fn mice(&self) -> Vec<Connected>;
    /// Only reads. `None` for a mouse without a protocol that we know.
    fn open(&self, mouse: &Connected, deadline: Time)
    -> Option<ratonera_proto::Result<HidppMouse>>;
}

/// The one we run on.
pub struct Linux {
    folders: Folders,
    clock: Arc<SystemClock>,
    wakeup: Arc<Wakeup>,
    /// Never used. Without it every wait would end at once.
    _waker: Waker,
}

impl Linux {
    pub fn new(folders: Folders) -> io::Result<Self> {
        let (waker, wakeup) = wake::pair()?;
        Ok(Linux {
            folders,
            clock: Arc::new(SystemClock::start()),
            wakeup: Arc::new(wakeup),
            _waker: waker,
        })
    }
}

impl Computer for Linux {
    fn clock(&self) -> Arc<dyn Clock> {
        self.clock.clone()
    }

    fn pause(&self, time: Duration) {
        std::thread::sleep(time);
    }

    fn state(&self) -> &Path {
        &self.folders.state
    }

    fn mice(&self) -> Vec<Connected> {
        linux::scan_to_hand_back(&self.folders).mice
    }

    fn open(
        &self,
        mouse: &Connected,
        deadline: Time,
    ) -> Option<ratonera_proto::Result<HidppMouse>> {
        let (clock, wakeup) = (self.clock.clone(), self.wakeup.clone());
        LinuxAccess::new(self.folders.clone(), mouse.clone(), clock, wakeup).hidpp(deadline)
    }
}
