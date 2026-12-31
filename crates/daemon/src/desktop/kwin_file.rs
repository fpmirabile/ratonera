//! Notices when the person changes a mouse or a touchpad in the settings of KDE. KWin tells nobody,
//! but writes each change that it has accepted into this file at once. Source: `Device::writeEntry` in
//! `src/backends/libinput/device.cpp` of KWin 6.8.4.
//!
//! What is in the file does not matter here: KWin itself is asked then.
use super::{kwin, next, owner, owners};
use rustix::fs::inotify::{self, CreateFlags, WatchFlags as On};
use rustix::io::Errno;
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::OwnedFd;
use std::path::Path;
use std::time::Duration;
use tokio::io::Interest;
use tokio::io::unix::AsyncFd;
use tokio::time::{Instant, timeout_at};
use zbus::Connection;

const FILE: &str = "kcminputrc";
/// A page of KDE's settings applies several at once.
const QUIET: Duration = Duration::from_millis(100);
/// But no later than this after the first of them.
const AT_LAST: Duration = Duration::from_millis(500);

/// Calls `changed` a moment after the file has changed in `folder`, which is where KDE keeps its
/// settings. For ever, or until the bus is gone. Without KWin nothing is watched, so on another desktop
/// this never wakes up.
pub async fn follow(bus: Connection, folder: &Path, changed: impl Fn()) {
    let Ok(mut owners) = owners(&bus, kwin::KWIN).await else {
        return;
    };
    while owner(&bus, kwin::KWIN).await.is_none() {
        if next(&mut owners).await.is_none() {
            return;
        }
    }
    drop(owners);
    // Without it a change is seen when the window gets the keyboard.
    let Ok(watch) = watch(folder) else { return };
    // It may have changed since KWin was asked for the first time.
    changed();
    while happened(&watch).await.is_ok() {
        let last = Instant::now() + AT_LAST;
        loop {
            let end = (Instant::now() + QUIET).min(last);
            match timeout_at(end, happened(&watch)).await {
                Ok(Ok(())) if Instant::now() < last => {}
                _ => break,
            }
        }
        changed();
    }
}

/// The folder, because the file is replaced by a new one each time and may not be there yet.
fn watch(folder: &Path) -> io::Result<AsyncFd<OwnedFd>> {
    let watch = inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC)?;
    let flags = On::CLOSE_WRITE | On::MOVED_TO | On::DELETE | On::ONLYDIR;
    inotify::add_watch(&watch, folder, flags)?;
    #[expect(
        deprecated,
        reason = "its successor is unsafe, for types whose descriptor can change, and this one owns its own"
    )]
    AsyncFd::with_interest(watch, Interest::READABLE)
}

/// Waits until something has happened to the file. The others in the folder cost only the look at
/// their names.
async fn happened(watch: &AsyncFd<OwnedFd>) -> io::Result<()> {
    loop {
        let mut ready = watch.readable().await?;
        let is_ours = is_ours(watch.get_ref());
        ready.clear_ready();
        if is_ours? {
            return Ok(());
        }
    }
}

fn is_ours(watch: &OwnedFd) -> io::Result<bool> {
    let mut buffer = [MaybeUninit::uninit(); 4096];
    let mut events = inotify::Reader::new(watch, &mut buffer);
    let mut is_ours = false;
    loop {
        match events.next() {
            Ok(event) => {
                // Without a name: so much happened that Linux has dropped some of it.
                let name = event.file_name().unwrap_or_default().to_bytes();
                is_ours |= name.is_empty() || name == FILE.as_bytes();
            }
            Err(Errno::INTR) => {}
            Err(Errno::AGAIN) => return Ok(is_ours),
            Err(e) => return Err(e.into()),
        }
    }
}
