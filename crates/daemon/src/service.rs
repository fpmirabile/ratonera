use crate::shell::Reached;
use crate::{Command, End, MouseLoop, Notice};
use ratonera_model::ipc::MouseKey;
use ratonera_model::wake::{self, Waker, Wakeup};
use ratonera_model::{Config, LastSteps};
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};
use std::thread::JoinHandle;

/// All connected mice, each with a thread and settings of its own, so that a slow or broken one
/// does not hold up the others.
///
/// Dropping it hands every mouse back and waits for that.
#[derive(Default)]
pub struct Service {
    mice: BTreeMap<MouseKey, Running>,
}

struct Running {
    commands: Sender<Command>,
    waker: Waker,
    thread: JoinHandle<()>,
}

impl Service {
    /// Call for every mouse that is found, also for one that comes back. If a mouse has this key
    /// already, its loop ends first. `reach` gets what must end every wait inside the `Access`, and
    /// finds nothing when the mouse has just gone. `tell` is called on the thread of the mouse, so it
    /// only passes the notice on. `Notice::Ended` is the last.
    pub fn start(
        &mut self,
        key: MouseKey,
        reach: impl FnOnce(Arc<Wakeup>) -> Option<Reached>,
        config: Option<Config>,
        steps: LastSteps,
        tell: impl Fn(Notice) + Send + 'static,
    ) -> std::io::Result<()> {
        self.remove(key);
        let (waker, wakeup) = wake::pair()?;
        let (commands, receiver) = channel();
        let Some((access, clock)) = reach(Arc::new(wakeup)) else {
            tell(Notice::Ended(End::Gone));
            return Ok(());
        };
        let mouse = MouseLoop::new(access, clock, config).with_steps(steps);
        let run = move || {
            // A mistake in our code costs this connection and not the others. It leaves the mouse
            // as a crash does, for the next loop to settle.
            let run = || mouse.run(&receiver, &tell);
            let end = catch_unwind(AssertUnwindSafe(run));
            let end = end.unwrap_or_else(|_| End::Failed("internal error".into()));
            tell(Notice::Ended(end));
        };
        let thread = std::thread::Builder::new()
            .name(format!("mouse-{}", key.0))
            .spawn(run)?;
        let running = Running {
            commands,
            waker,
            thread,
        };
        self.mice.insert(key, running);
        Ok(())
    }

    /// False when the loop of this mouse has ended.
    pub fn send(&self, key: MouseKey, command: Command) -> bool {
        let Some(mouse) = self.mice.get(&key) else {
            return false;
        };
        let sent = mouse.commands.send(command).is_ok();
        mouse.waker.wake();
        sent
    }

    /// Ends the loop of a mouse, and waits until it has handed the mouse back. For mice that have
    /// ended by themselves too.
    pub fn remove(&mut self, key: MouseKey) {
        self.send(key, Command::Stop);
        if let Some(mouse) = self.mice.remove(&key) {
            let _ = mouse.thread.join();
        }
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        // All at once first: each may have to wait for a mouse that is asleep.
        for key in self.mice.keys() {
            self.send(*key, Command::Stop);
        }
        while let Some((_, mouse)) = self.mice.pop_first() {
            let _ = mouse.thread.join();
        }
    }
}
