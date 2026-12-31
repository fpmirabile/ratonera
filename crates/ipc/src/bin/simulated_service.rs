//! Two simulated mice behind the real bus interface, to try the window without the service. Only on
//! a bus that cannot start an installed one: agents/testing.md has the commands. Opens no device and
//! remembers nothing.
use ratonera_ipc::fake::FakeHost;
use ratonera_ipc::{Bus, Host, Listener, Session, serve};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};

struct UntilStopped {
    mice: FakeHost,
    stop: Sender<()>,
}

impl Host for UntilStopped {
    fn connect(&self, listener: Listener) -> Box<dyn Session> {
        self.mice.connect(listener)
    }

    fn stop(&self) {
        let _ = self.stop.send(());
    }
}

fn main() -> ExitCode {
    let (stop, stopped) = channel();
    let mice = FakeHost::with_two_mice();
    match serve(Arc::new(UntilStopped { mice, stop }), Bus::Session) {
        Ok(_server) => {
            let _ = stopped.recv();
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
