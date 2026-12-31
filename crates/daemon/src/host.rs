//! `Core` as the clients see it, and shared between the threads: the bus thread calls the sessions,
//! and the thread of `shell` everything else.
use crate::core::Core;
use crate::orders::{Starts, touchpad};
use ratonera_ipc::{
    Error, Fix, Host, Listener, Program, Result, Revision, Session, SharedMouse, State,
    TouchpadSettings,
};
use ratonera_model::ipc::{MouseKey, TouchpadKey};
use ratonera_model::{AllSettings, Description, ProfileId, Settings};
use std::sync::{Arc, Mutex, PoisonError};

/// Clones are the same.
#[derive(Clone)]
pub struct Shared(Arc<Inner>);

struct Inner {
    core: Mutex<Core>,
    /// There are orders, or `Core::next_deadline` is another one.
    poke: Box<dyn Fn() + Send + Sync>,
    /// Programs that a profile can be for, without those in front lately.
    installed: Box<dyn Fn() -> Vec<Program> + Send + Sync>,
    switch_start: Box<dyn Fn(bool) -> Result<Starts> + Send + Sync>,
    open: Box<dyn Fn(touchpad::Page) -> Result<()> + Send + Sync>,
}

impl Shared {
    /// `poke` is called on any thread and only passes it on. `installed` may read files.
    /// `switch_start` lets Ratonera start when the computer turns on or not, waits until that is
    /// done, and returns how it is then. `open` starts a program with one argument, and waits until
    /// it has started. The bus waits too, so both take no longer than a person would.
    pub fn new(
        core: Core,
        poke: impl Fn() + Send + Sync + 'static,
        installed: impl Fn() -> Vec<Program> + Send + Sync + 'static,
        switch_start: impl Fn(bool) -> Result<Starts> + Send + Sync + 'static,
        open: impl Fn(touchpad::Page) -> Result<()> + Send + Sync + 'static,
    ) -> Self {
        Shared(Arc::new(Inner {
            core: Mutex::new(core),
            poke: Box::new(poke),
            installed: Box::new(installed),
            switch_start: Box::new(switch_start),
            open: Box::new(open),
        }))
    }

    /// `act` must not wait. The clients hear of what it changed.
    pub fn with<T>(&self, act: impl FnOnce(&mut Core) -> T) -> T {
        // After a mistake of ours in one call the others go on: each leaves the core whole enough,
        // and ending would let go of all mice.
        let mut core = self.0.core.lock().unwrap_or_else(PoisonError::into_inner);
        let deadline = core.next_deadline();
        let result = act(&mut core);
        let news = core.take_news();
        let pokes = core.has_orders() || core.next_deadline() != deadline;
        drop(core);
        for (tell, event) in news {
            tell(event);
        }
        if pokes {
            (self.0.poke)();
        }
        result
    }
}

impl Host for Shared {
    fn connect(&self, listener: Listener) -> Box<dyn Session> {
        Box::new(Visit {
            client: self.with(|core| core.connect(listener)),
            shared: self.clone(),
        })
    }

    fn stop(&self) {
        self.with(Core::stop);
    }
}

struct Visit {
    shared: Shared,
    client: u32,
}

impl Visit {
    fn act<T>(&self, act: impl FnOnce(&mut Core) -> Result<T>) -> Result<T> {
        self.shared.with(|core| {
            if core.is_stopped() {
                return Err(Error::NotRunning);
            }
            act(core)
        })
    }
}

impl Drop for Visit {
    fn drop(&mut self) {
        self.shared.with(|core| core.leave(self.client));
    }
}

impl Session for Visit {
    fn state(&self) -> Result<State> {
        self.act(|core| Ok(core.state()))
    }

    fn settings(&self) -> Result<(Revision, Settings)> {
        self.act(|core| Ok(core.settings()))
    }

    fn set_settings(&self, based_on: Revision, settings: Settings) -> Result<Revision> {
        self.act(|core| core.set_settings(based_on, settings))
    }

    fn all_settings(&self) -> Result<AllSettings> {
        self.act(|core| Ok(core.all_settings()))
    }

    fn bring_in(&self, all: AllSettings) -> Result<String> {
        self.act(|core| core.bring_in(all))
    }

    fn use_saved_dpi(&self, mouse: MouseKey) -> Result<()> {
        self.act(|core| core.use_saved_dpi(mouse))
    }

    fn set_desktop_speed(&self, mouse: MouseKey, speed: i8) -> Result<()> {
        self.act(|core| core.set_desktop_speed(mouse, speed))
    }

    fn preview(&self, settings: Settings) -> Result<()> {
        self.act(|core| core.preview(self.client, settings))
    }

    fn end_preview(&self) -> Result<()> {
        self.act(|core| {
            core.end_preview(self.client);
            Ok(())
        })
    }

    fn watch(&self, mouse: MouseKey) -> Result<()> {
        self.act(|core| core.watch(self.client, mouse))
    }

    fn end_watching(&self) -> Result<()> {
        self.act(|core| {
            core.end_watching(self.client);
            Ok(())
        })
    }

    fn listen(&self, mouse: MouseKey) -> Result<()> {
        self.act(|core| core.listen(self.client, mouse))
    }

    fn end_listening(&self, mouse: MouseKey) -> Result<()> {
        self.act(|core| core.end_listening(self.client, mouse))
    }

    fn find_buttons(&self, mouse: MouseKey) -> Result<()> {
        self.act(|core| core.find_buttons(self.client, mouse))
    }

    fn add_mouse(&self, mouse: MouseKey, description: Description) -> Result<()> {
        self.act(|core| core.add_mouse(mouse, &description))
    }

    fn forget_mouse(&self, mouse: MouseKey) -> Result<()> {
        self.act(|core| core.forget_mouse(mouse))
    }

    fn share_mouse(&self, mouse: MouseKey) -> Result<SharedMouse> {
        self.act(|core| core.share_mouse(mouse))
    }

    fn choose_profile(&self, profile: Option<&ProfileId>) -> Result<()> {
        self.act(|core| core.choose_profile(profile))
    }

    fn pause(&self) -> Result<()> {
        self.act(|core| {
            core.pause(true);
            Ok(())
        })
    }

    fn resume(&self) -> Result<()> {
        self.act(|core| {
            core.pause(false);
            Ok(())
        })
    }

    fn stop_macros(&self) -> Result<()> {
        self.act(|core| {
            core.stop_macros();
            Ok(())
        })
    }

    fn programs(&self) -> Result<Vec<Program>> {
        let mut programs = self.act(|core| Ok(core.recent()))?;
        for installed in (self.shared.0.installed)() {
            if programs.iter().all(|p| p.key != installed.key) {
                programs.push(installed);
            }
        }
        Ok(programs)
    }

    fn start_with_system(&self, on: bool) -> Result<()> {
        self.act(|core| core.can_start_with_system())?;
        let now = (self.shared.0.switch_start)(on)?;
        self.act(|core| core.switched_start(on, now))
    }

    fn fix(&self, fix: Fix) -> Result<()> {
        self.act(|core| core.fix(fix))?;
        if fix == Fix::TouchpadSettings {
            let page = self.act(|core| core.touchpad_page())?;
            return (self.shared.0.open)(page);
        }
        Ok(())
    }

    fn give_back(&self, mouse: MouseKey) -> Result<Revision> {
        self.act(|core| core.give_back(mouse))
    }

    fn give_back_all(&self) -> Result<Revision> {
        self.act(Core::give_back_all)
    }

    fn set_touchpad(&self, touchpad: TouchpadKey, wanted: TouchpadSettings) -> Result<()> {
        self.act(|core| core.set_touchpad(touchpad, wanted))
    }

    fn look_at_desktop(&self) -> Result<()> {
        self.act(|core| {
            core.look_at_desktop();
            Ok(())
        })
    }
}
