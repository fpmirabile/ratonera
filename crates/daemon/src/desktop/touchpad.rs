//! The settings of touchpads. They belong to the desktop, which keeps them for every program; we
//! only change them there. Why it is like this: agents/touchpads.md.
//!
//! **Nothing here can switch a touchpad off.** What is written is one of the six `Setting`s, or
//! that it is on. Whoever adds a desktop keeps it so; `tests/it/touchpads.rs` looks at every write.
//!
//! `crate::touchpads` decides what is written.
use super::{gsettings, kwin, next, owner, owners};
use crate::orders::touchpad::{Ask, Change, Found, Id, Keeper, Outcome, Reading, Said};
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use zbus::{Connection, Message, MessageStream};

const KEEPERS: [Keeper; 3] = [Keeper::Kde, Keeper::Gnome, Keeper::Cinnamon];

/// Its name on the bus. Sources: `src/dbusinterface.cpp` of KWin, `src/main.c` of gnome-shell and of
/// cinnamon.
fn service(keeper: Keeper) -> &'static str {
    match keeper {
        Keeper::Kde => "org.kde.KWin",
        Keeper::Gnome => "org.gnome.Shell",
        Keeper::Cinnamon => "org.Cinnamon",
    }
}

/// Budgie has the name of GNOME's shell too. Its own comes right after that one. Source:
/// `src/wm/shim.vala` and `src/wm/wm.vala` of budgie-desktop 10.9.2.
const BUDGIE: &str = "org.budgie_desktop.BudgieWM";

enum Event {
    Asked(Ask),
    /// Whether this name is there.
    Owner(&'static str, bool),
    /// Something may be different.
    Signal,
}

struct Touchpads<T> {
    bus: Connection,
    /// `PATH`
    path: String,
    found: Vec<Found>,
    /// Names of desktops that have an owner.
    here: BTreeSet<&'static str>,
    /// Those whose signals we get.
    followed: BTreeSet<Keeper>,
    /// An `Event::Signal` is on its way. One look is enough for all that has come until then.
    is_signalled: Arc<AtomicBool>,
    events: UnboundedSender<Event>,
    tell: T,
}

/// For ever, or until `asked` or the bus is closed. `path` is where the program `gsettings` is
/// looked for. As long as there is no touchpad, nobody is asked anything.
pub async fn run(
    bus: Connection,
    path: String,
    mut asked: UnboundedReceiver<Ask>,
    tell: impl Fn(Said) + Send + Sync + 'static,
) {
    let found = loop {
        match asked.recv().await {
            Some(Ask::Found(found)) if !found.is_empty() => break found,
            Some(_) => {}
            None => return,
        }
    };
    // Everything in one queue, so that a change and a look never cross.
    let (events, mut arrived) = unbounded_channel();
    let mut here = BTreeSet::new();
    for name in KEEPERS.map(service).into_iter().chain([BUDGIE]) {
        let Ok(changes) = owners(&bus, name).await else {
            return tell(Said::Nobody);
        };
        forward(changes, &events, move |change| {
            let now = change.body().deserialize::<(String, String, String)>();
            Some(Event::Owner(
                name,
                now.is_ok_and(|(_, _, now)| !now.is_empty()),
            ))
        });
        if owner(&bus, name).await.is_some() {
            here.insert(name);
        }
    }
    let to = events.clone();
    tokio::spawn(async move {
        while let Some(ask) = asked.recv().await {
            let _ = to.send(Event::Asked(ask));
        }
    });
    let mut touchpads = Touchpads {
        bus,
        path,
        found,
        here,
        followed: BTreeSet::new(),
        is_signalled: Arc::default(),
        events,
        tell,
    };
    touchpads.look().await;
    while let Some(event) = arrived.recv().await {
        match event {
            Event::Owner(name, is_here) => {
                if is_here {
                    touchpads.here.insert(name);
                } else {
                    touchpads.here.remove(name);
                }
                touchpads.look().await;
            }
            Event::Asked(Ask::Found(found)) => {
                touchpads.found = found;
                touchpads.look().await;
            }
            Event::Signal => {
                // Before the look: what comes during it needs another one.
                touchpads.is_signalled.store(false, Ordering::Release);
                touchpads.look().await;
            }
            Event::Asked(Ask::Look) => touchpads.look().await,
            Event::Asked(Ask::Change(change)) => {
                let outcome = touchpads.change(&change).await;
                (touchpads.tell)(Said::Changed(change, outcome));
            }
            Event::Asked(Ask::SwitchOn(id)) => {
                let is_on = touchpads.switch_on(&id).await;
                (touchpads.tell)(Said::SwitchedOn(id, is_on));
            }
        }
    }
}

fn forward(
    mut signals: MessageStream,
    to: &UnboundedSender<Event>,
    event: impl Fn(&Message) -> Option<Event> + Send + 'static,
) {
    let to = to.clone();
    tokio::spawn(async move {
        while let Some(signal) = next(&mut signals).await {
            if let Some(event) = event(&signal) {
                let _ = to.send(event);
            }
        }
    });
}

impl<T: Fn(Said) + Sync> Touchpads<T> {
    fn keeper(&self) -> Option<Keeper> {
        let is_here = |keeper: &Keeper| self.here.contains(service(*keeper));
        let keeper = KEEPERS.into_iter().find(is_here);
        keeper.filter(|keeper| *keeper != Keeper::Gnome || !self.here.contains(BUDGIE))
    }

    async fn look(&mut self) {
        if self.found.is_empty() {
            return;
        }
        if let Some(keeper) = self.keeper() {
            // Before the first look, so that nothing falls in between.
            if self.followed.insert(keeper) {
                self.follow(keeper).await;
            }
            if let Some(readings) = self.read(keeper).await {
                return (self.tell)(Said::Read(keeper, readings));
            }
        } else if self.here.contains(BUDGIE) {
            return (self.tell)(Said::AnotherDesktop);
        }
        (self.tell)(Said::Nobody);
    }

    /// Without its signals the person's own changes are seen when somebody looks.
    async fn follow(&self, keeper: Keeper) {
        let signals = match keeper {
            Keeper::Kde => kwin::added(&self.bus).await,
            Keeper::Gnome | Keeper::Cinnamon => gsettings::changes(&self.bus).await,
        };
        if let Ok(signals) = signals {
            let is_signalled = self.is_signalled.clone();
            forward(signals, &self.events, move |signal| {
                let matters = match keeper {
                    // KWin often has a device a moment after Linux.
                    Keeper::Kde => true,
                    Keeper::Gnome | Keeper::Cinnamon => gsettings::is_about(signal, keeper),
                };
                let is_first = matters && !is_signalled.swap(true, Ordering::AcqRel);
                is_first.then_some(Event::Signal)
            });
        }
    }

    async fn read(&self, keeper: Keeper) -> Option<Vec<Reading>> {
        match keeper {
            Keeper::Kde => kwin::read_touchpads(&self.bus, &self.found).await,
            Keeper::Gnome | Keeper::Cinnamon => {
                let reading = gsettings::read(&self.path, keeper).await?;
                Some(vec![reading])
            }
        }
    }

    async fn reading(&self, id: &Id) -> Option<Reading> {
        let mut readings = self.read(self.keeper()?).await?.into_iter();
        readings.find(|reading| reading.id == *id)
    }

    async fn change(&self, change: &Change) -> Outcome {
        let value = async || {
            let reading = self.reading(&change.id).await?;
            reading.values.get(&change.setting).copied()
        };
        let is_over = match (self.keeper(), value().await) {
            (Some(keeper), Some(now)) if now.is(change.from) => match keeper {
                Keeper::Kde => {
                    kwin::write_touchpad(&self.bus, &self.found, change).await;
                    // KWin does one thing after the other, so what it says next is true.
                    true
                }
                Keeper::Gnome | Keeper::Cinnamon => {
                    gsettings::write(&self.path, keeper, change).await
                }
            },
            (_, Some(other)) => return Outcome::Was(other),
            (_, None) => return Outcome::Unknown,
        };
        // Both desktops say that all went well when nothing did.
        match value().await {
            Some(now) if now.is(change.to) => Outcome::Done,
            _ if !is_over => Outcome::Unknown,
            Some(now) if now.is(change.from) => Outcome::NotTaken,
            Some(other) => Outcome::Was(other),
            None => Outcome::Unknown,
        }
    }

    /// Whether it is on then.
    async fn switch_on(&self, id: &Id) -> Option<bool> {
        let is_on = async || Some(self.reading(id).await?.is_on);
        match is_on().await {
            Some(false) => {}
            known => return known,
        }
        match self.keeper() {
            Some(Keeper::Kde) => kwin::switch_on(&self.bus, &self.found, id).await,
            Some(keeper) => gsettings::switch_on(&self.path, keeper).await,
            None => {}
        }
        is_on().await
    }
}
