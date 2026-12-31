//! Waking a thread that waits for a mouse, without making it look every few moments.
//!
//! A mouse is opened with a `Wakeup`. When its `Waker` is used, the wait that is going on, or the
//! next one, ends before its deadline with nothing to show. Only that it was woken is known: put
//! what it is about in a channel first, and look there after every wait. Without its `Waker` no
//! wait lasts any more, so drop it only together with the channel, which then says "stop".
use std::io::{ErrorKind, Read, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::net::UnixStream;

pub struct Waker(UnixStream);

/// Wait until this is readable, together with the mouse, and then call `clear`.
pub struct Wakeup(UnixStream);

pub fn pair() -> std::io::Result<(Waker, Wakeup)> {
    let (waker, wakeup) = UnixStream::pair()?;
    waker.set_nonblocking(true)?;
    wakeup.set_nonblocking(true)?;
    Ok((Waker(waker), Wakeup(wakeup)))
}

impl Waker {
    pub fn wake(&self) {
        // It fails when nobody listens any more, or when so many wait already that one is enough.
        let _ = (&self.0).write(&[1]);
    }
}

impl Wakeup {
    /// Forgets that it was woken.
    pub fn clear(&self) {
        let mut buffer = [0; 64];
        loop {
            match (&self.0).read(&mut buffer) {
                Ok(n) if n > 0 => {}
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                _ => return,
            }
        }
    }
}

impl AsFd for Wakeup {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}
