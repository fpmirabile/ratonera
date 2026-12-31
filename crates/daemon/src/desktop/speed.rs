//! The speed of the pointer on the desktops that have one for all mice: GNOME, Cinnamon and MATE. KDE has
//! one for each, see `kwin::Pointers`.
//!
//! `crate::speeds_before` decides when the desktop gets back what it had.
use super::gsettings::{self, MOUSE, MouseSpeed, To};
use super::{Here, Owned, forward, kwin};
use crate::orders::speed::{Ask, Speed, SpeedKeeper};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use zbus::Connection;

/// Every desktop that may be there hears all that is asked, and says for itself what it can do. For
/// ever, or until `asked` or the bus is closed. `path` is where the program `gsettings` is looked for.
pub async fn run(
    bus: Connection,
    path: String,
    mut asked: UnboundedReceiver<Ask>,
    tell: impl Fn(SpeedKeeper, Speed) + Send + Sync + 'static,
) {
    let (to_kwin, kwin) = unbounded_channel();
    // Everything in one queue, so that a change and a look never cross.
    let (events, one_for_all) = unbounded_channel();
    let to_one_for_all = events.clone();
    let tell = Arc::new(tell);
    let by_kwin = tell.clone();
    let by_kwin = move |speed| by_kwin(SpeedKeeper::Kde, speed);
    tokio::spawn(kwin::Pointers::run(bus.clone(), kwin, by_kwin));
    tokio::spawn(OneForAll::run(bus, path, (events, one_for_all), tell));
    while let Some(ask) = asked.recv().await {
        // What concerns single mice is nothing for the others.
        if let Ask::Speed(None, _) | Ask::Back(None, _) | Ask::Look = ask {
            let _ = to_one_for_all.send(Event::Asked(ask.clone()));
        }
        let _ = to_kwin.send(ask);
    }
}

enum Event {
    Asked(Ask),
    Owner(Owned),
    /// Something may be different.
    Signal,
}

struct OneForAll<T> {
    /// `PATH`
    path: String,
    here: Here,
    /// The one that can do it, as we have said.
    can: Option<SpeedKeeper>,
    tell: Arc<T>,
}

impl<T: Fn(SpeedKeeper, Speed) + Send + Sync + 'static> OneForAll<T> {
    async fn run(
        bus: Connection,
        path: String,
        (events, mut arrived): (UnboundedSender<Event>, UnboundedReceiver<Event>),
        tell: Arc<T>,
    ) {
        let names = MOUSE.each_ref().map(|mouse| mouse.service);
        let Some(here) = Here::look(&bus, names, &events, Event::Owner).await else {
            return;
        };
        let mut speed = OneForAll {
            path,
            here,
            can: None,
            tell,
        };
        let is_signalled = Arc::new(AtomicBool::new(false));
        let mut is_followed = false;
        loop {
            // Before the first look, so that nothing falls in between.
            if !is_followed && speed.keeper().is_some() {
                is_followed = true;
                follow(&bus, &events, is_signalled.clone()).await;
            }
            speed.look().await;
            let Some(event) = arrived.recv().await else {
                return;
            };
            match event {
                Event::Asked(Ask::Speed(_, wanted)) => speed.change(To::Chosen(wanted)).await,
                Event::Asked(Ask::Back(_, before)) => speed.change(To::Before(before)).await,
                Event::Asked(_) => {}
                Event::Owner(owned) => speed.here.changed(owned),
                // Before the look: what comes during it needs another one.
                Event::Signal => is_signalled.store(false, Ordering::Release),
            }
        }
    }

    fn keeper(&self) -> Option<&'static MouseSpeed> {
        MOUSE.iter().find(|mouse| self.here.has(mouse.service))
    }

    async fn look(&mut self) {
        let mouse = self.keeper();
        let speed = match mouse {
            Some(mouse) => gsettings::speed(&self.path, mouse).await,
            None => None,
        };
        let can = mouse.filter(|_| speed.is_some()).map(|mouse| mouse.keeper);
        if self.can != can {
            if let Some(before) = std::mem::replace(&mut self.can, can) {
                (self.tell)(before, Speed::Is(None, None));
                (self.tell)(before, Speed::CanChange(false));
            }
            if let Some(keeper) = can {
                (self.tell)(keeper, Speed::CanChange(true));
            }
        }
        if let Some(keeper) = can {
            (self.tell)(keeper, Speed::Is(None, speed));
        }
    }

    /// Whoever looks afterwards sees what came of it.
    async fn change(&self, to: To) {
        if let Some(mouse) = self.keeper().filter(|m| self.can == Some(m.keeper)) {
            gsettings::set_speed(&self.path, mouse, to).await;
        }
        // One that has gone does nothing any more.
        if let Some(keeper) = self.can {
            (self.tell)(keeper, Speed::Done(None));
        }
    }
}

/// Without the signals the person's own changes are seen when somebody looks.
async fn follow(bus: &Connection, to: &UnboundedSender<Event>, is_signalled: Arc<AtomicBool>) {
    if let Ok(signals) = gsettings::changes(bus).await {
        forward(signals, to, move |signal| {
            let matters = MOUSE.iter().any(|m| gsettings::is_about(signal, m.folder));
            let is_first = matters && !is_signalled.swap(true, Ordering::AcqRel);
            is_first.then_some(Event::Signal)
        });
    }
}
