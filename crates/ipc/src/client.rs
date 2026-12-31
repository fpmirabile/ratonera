//! A `Session` on the other end of D-Bus.
use crate::server::wire_runtime;
use crate::wire::{self, Bus, INTERFACE, NAME, PATH, VERSION};
use crate::{
    Error, Event, Fix, Listener, Program, Result, Revision, Session, SharedMouse, State,
    TouchpadSettings,
};
use ratonera_model::ipc::{MouseKey, TouchpadKey};
use ratonera_model::{AllSettings, ButtonEvent, Description, ProfileId, Settings};
use serde::Serialize;
use std::future::poll_fn;
use std::pin::Pin;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;
use tokio::runtime::Handle;
use tokio::sync::oneshot;
use tokio::time::timeout;
use zbus::fdo::DBusProxy;
use zbus::names::OwnedUniqueName;
use zbus::proxy::{CacheProperties, MethodFlags, Proxy};
use zbus::zvariant::{DynamicDeserialize, DynamicType};
use zbus::{Connection, Message};

/// No call takes long, so whoever does not answer by then hangs, and systemd ends it.
const ANSWER: Duration = Duration::from_secs(10);
/// Handing back several mice that are asleep takes a while.
const QUITTING: Duration = Duration::from_secs(60);

/// Calls wait for the answer, so the window makes them on a thread of its own.
pub struct Client {
    runtime: Handle,
    connection: Connection,
    /// `None` only while this is dropped.
    service: Option<Proxy<'static>>,
    answer: Duration,
    stop: Option<oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Client {
    /// Succeeds without a service too. Fails only without a bus.
    pub fn connect(bus: Bus, listener: Listener) -> Result<Self> {
        Self::with_patience(bus, listener, ANSWER)
    }

    /// `answer`: how long a call may take.
    pub fn with_patience(bus: Bus, listener: Listener, answer: Duration) -> Result<Self> {
        let runtime = wire_runtime()?;
        let handle = runtime.handle().clone();
        let (connection, service) = runtime.block_on(async {
            let connection = bus.builder()?.build().await?;
            let service = Proxy::<'static>::new_owned(connection.clone(), NAME, PATH, INTERFACE);
            let service = service.await?;
            follow(&service, listener.into()).await?;
            Ok::<_, zbus::Error>((connection, service))
        })?;
        let (stop, stopped) = oneshot::channel::<()>();
        let thread = std::thread::Builder::new()
            .name("bus".into())
            .spawn(move || drop(runtime.block_on(stopped)))
            .map_err(|e| Error::Failed(e.to_string()))?;
        Ok(Client {
            runtime: handle,
            connection,
            service: Some(service),
            answer,
            stop: Some(stop),
            thread: Some(thread),
        })
    }

    /// Returns when it runs. The bus finds it by the file that is installed with it, also if that
    /// was a moment ago. One that is about to end is waited for. The text of an error is only the
    /// reason.
    pub fn start_service(&self) -> Result<()> {
        // Before the question: another one may have the name after it, and that one stays.
        let asked = self.runtime.block_on(self.owner())?;
        let state: Result<(String, String)> = self.call("State", &());
        self.runtime.block_on(async {
            if state == Err(Error::NotRunning) {
                self.until_ended(asked).await?;
            }
            start(&self.connection).await
        })
    }

    /// Ends the service, of any version, and returns when it has heard it. Not the window: this is
    /// for one that has saved everything and closes. A service that is being started comes up
    /// after the window has gone, so it is waited for, but no longer than `starts`.
    pub fn quit(&self, starts: Duration) -> Result<()> {
        if !starts.is_zero() {
            self.runtime.block_on(async {
                let mut owner = self.service().receive_owner_changed().await?;
                let started = async {
                    while self.owner().await?.is_none() {
                        next(&mut owner).await;
                    }
                    Ok(())
                };
                let late = Err(Error::NotRunning);
                timeout(starts, started).await.unwrap_or(late)
            })?;
        }
        self.call("Quit", &())
    }

    /// Ends all of Ratonera, this window too: `Call::Quit`. Waits for nobody.
    pub fn quit_all(&self) -> Result<()> {
        self.runtime.block_on(self.tell("QuitAll"))
    }

    /// Without an answer.
    async fn tell(&self, method: &str) -> Result<()> {
        let flags = MethodFlags::NoReplyExpected | MethodFlags::NoAutoStart;
        let told = self
            .service()
            .call_with_flags::<_, _, ()>(method, flags, &());
        Ok(told.await.map(drop)?)
    }

    /// Whoever has the name of the service. The bus gives nobody the same one again.
    async fn owner(&self) -> Result<Option<OwnedUniqueName>> {
        let bus = bus(&self.connection).await?;
        match bus.get_name_owner(name()).await {
            Ok(owner) => Ok(Some(owner)),
            Err(zbus::fdo::Error::NameHasNoOwner(_)) => Ok(None),
            Err(e) => Err(Error::Failed(e.to_string())),
        }
    }

    async fn until_ended(&self, old: Option<OwnedUniqueName>) -> Result<()> {
        let mut owner = self.service().receive_owner_changed().await?;
        let ended = async {
            while old.is_some() && self.owner().await.unwrap_or(None) == old {
                next(&mut owner).await;
            }
        };
        let ended = timeout(QUITTING, ended).await;
        ended.map_err(|_| Error::Failed("The service does not end.".into()))
    }

    /// Ends the service and returns when it is gone; the mice are handed back before. One that hangs
    /// has the call, and ends when it goes on.
    pub fn stop_service(&self) -> Result<()> {
        self.runtime.block_on(async {
            // Whether it ends is what counts.
            let old = self.owner().await?;
            self.tell("Quit").await?;
            self.until_ended(old).await
        })
    }

    /// For `OtherVersion`, and for a service that does not answer.
    pub fn restart_service(&self) -> Result<()> {
        self.stop_service()?;
        self.runtime.block_on(start(&self.connection))
    }

    fn service(&self) -> &Proxy<'static> {
        self.service.as_ref().expect("there until it is dropped")
    }

    fn call<B, R>(&self, method: &str, body: &B) -> Result<R>
    where
        B: Serialize + DynamicType,
        R: for<'d> DynamicDeserialize<'d>,
    {
        // A window that is open must not bring back a service that the person stopped.
        let flags = MethodFlags::NoAutoStart.into();
        let call = self.service().call_with_flags(method, flags, body);
        // `Builder::method_timeout` of zbus does not count for calls with flags.
        let answer = self
            .runtime
            .block_on(async { timeout(self.answer, call).await });
        let answer = answer.ok().transpose()?.flatten();
        answer.ok_or_else(|| Error::Failed("The service does not answer.".into()))
    }
}

async fn bus(connection: &Connection) -> zbus::Result<DBusProxy<'static>> {
    let bus = DBusProxy::builder(connection).cache_properties(CacheProperties::No);
    bus.build().await
}

fn name<'n, N: TryFrom<&'n str, Error: std::fmt::Debug>>() -> N {
    NAME.try_into().expect("a valid name")
}

async fn start(connection: &Connection) -> Result<()> {
    let bus = bus(connection).await?;
    let mut started = bus.start_service_by_name(name(), 0).await;
    if started.as_ref().is_err_and(is_unknown) {
        look_for_new_files(connection, &bus).await;
        started = bus.start_service_by_name(name(), 0).await;
    }
    started.map(drop).map_err(|e| Error::Failed(e.to_string()))
}

/// Neither the bus nor systemd knows the files of the service. dbus-broker says the same for
/// whatever else keeps systemd from starting it (`src/bus/driver.c`, version 37). Then trying once
/// more does no harm.
fn is_unknown(e: &zbus::fdo::Error) -> bool {
    match e {
        zbus::fdo::Error::ServiceUnknown(_) => true,
        // dbus-daemon passes on the name that systemd gives it.
        zbus::fdo::Error::ZBus(zbus::Error::MethodError(name, ..)) => {
            name.as_str() == "org.freedesktop.systemd1.NoSuchUnit"
        }
        _ => false,
    }
}

/// For the first start after an installation, in a session that began before it. dbus-broker watches
/// only those folders for services that existed when it last read its configuration (version 37,
/// `src/launch/launcher.c`, `launcher_load_service_dir`), and few systems have the one below
/// /usr/local. dbus-daemon looks again by itself. So does systemd since version 246; older ones
/// have to be told.
///
/// Whatever fails here, the next attempt says what is wrong.
async fn look_for_new_files(connection: &Connection, bus: &DBusProxy<'_>) {
    let reload = async {
        let _ = bus.reload_config().await;
        let systemd = Proxy::new(
            connection,
            "org.freedesktop.systemd1",
            "/org/freedesktop/systemd1",
            "org.freedesktop.systemd1.Manager",
        );
        let systemd = systemd.await?;
        // A system without systemd is no reason to look for one.
        let flags = MethodFlags::NoAutoStart.into();
        let asked = systemd.call_with_flags::<_, _, ()>("Reload", flags, &());
        asked.await
    };
    let _ = timeout(ANSWER, reload).await;
}

/// Passes on what the service says, and whether it runs.
async fn follow(
    service: &Proxy<'static>,
    listener: Arc<dyn Fn(Event) + Send + Sync>,
) -> zbus::Result<()> {
    let mut owner = service.receive_owner_changed().await?;
    let mut signals = service.receive_all_signals().await?;
    let tell = listener.clone();
    tokio::spawn(async move {
        while let Some(now) = next(&mut owner).await {
            tell(if now.is_some() {
                Event::Changed
            } else {
                Event::Stopped
            });
        }
    });
    tokio::spawn(async move {
        while let Some(signal) = next(&mut signals).await {
            if let Some(event) = event(&signal) {
                listener(event);
            }
        }
    });
    Ok(())
}

async fn next<S: futures_core::Stream + Unpin>(stream: &mut S) -> Option<S::Item> {
    poll_fn(|cx| Pin::new(&mut *stream).poll_next(cx)).await
}

/// Nothing for a signal that we do not know or that is garbled.
fn event(signal: &Message) -> Option<Event> {
    match signal.header().member()?.as_str() {
        "Changed" => Some(Event::Changed),
        "Pressed" => button(signal).map(Event::Pressed),
        "Heard" => button(signal).map(Event::Heard),
        "ListeningEnded" => Some(Event::ListeningEnded),
        _ => None,
    }
}

fn button(signal: &Message) -> Option<ButtonEvent> {
    let (button, down): (String, bool) = signal.body().deserialize().ok()?;
    let button = button.into();
    Some(ButtonEvent { button, down })
}

impl Drop for Client {
    fn drop(&mut self) {
        // Inside the runtime, which the parts of zbus need to end. Closing tells the service at once.
        let (connection, service) = (self.connection.clone(), self.service.take());
        self.runtime.block_on(async move {
            drop(service);
            let _ = connection.close().await;
        });
        drop(self.stop.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// An answer that cannot be read is not the client's fault.
fn read<T: serde::de::DeserializeOwned>(text: &str) -> Result<T> {
    wire::decode(text).map_err(|e| Error::Failed(e.to_string()))
}

impl Session for Client {
    fn state(&self) -> Result<State> {
        let (version, state): (String, String) = self.call("State", &())?;
        if version != VERSION {
            return Err(Error::OtherVersion(version));
        }
        read(&state)
    }

    fn settings(&self) -> Result<(Revision, Settings)> {
        let (revision, settings): (u64, String) = self.call("Settings", &())?;
        Ok((Revision(revision), read(&settings)?))
    }

    fn set_settings(&self, based_on: Revision, settings: Settings) -> Result<Revision> {
        let body = (based_on.0, wire::encode(&settings)?);
        self.call("SetSettings", &body).map(Revision)
    }

    fn all_settings(&self) -> Result<AllSettings> {
        read(&self.call::<_, String>("AllSettings", &())?)
    }

    fn settings_text(&self) -> Result<String> {
        self.call("SettingsText", &())
    }

    fn read_settings(&self, text: &str) -> Result<AllSettings> {
        read(&self.call::<_, String>("ReadSettings", &text)?)
    }

    fn bring_in(&self, all: AllSettings) -> Result<String> {
        self.call("BringIn", &wire::encode(&all)?)
    }

    fn use_saved_dpi(&self, mouse: MouseKey) -> Result<()> {
        self.call("UseSavedDpi", &mouse.0)
    }

    fn set_desktop_speed(&self, mouse: MouseKey, speed: i8) -> Result<()> {
        self.call("SetDesktopSpeed", &(mouse.0, i16::from(speed)))
    }

    fn preview(&self, settings: Settings) -> Result<()> {
        self.call("Preview", &wire::encode(&settings)?)
    }

    fn end_preview(&self) -> Result<()> {
        self.call("EndPreview", &())
    }

    fn watch(&self, mouse: MouseKey) -> Result<()> {
        self.call("Watch", &mouse.0)
    }

    fn end_watching(&self) -> Result<()> {
        self.call("EndWatching", &())
    }

    fn listen(&self, mouse: MouseKey) -> Result<()> {
        self.call("Listen", &mouse.0)
    }

    fn end_listening(&self, mouse: MouseKey) -> Result<()> {
        self.call("EndListening", &mouse.0)
    }

    fn find_buttons(&self, mouse: MouseKey) -> Result<()> {
        self.call("FindButtons", &mouse.0)
    }

    fn add_mouse(&self, mouse: MouseKey, description: Description) -> Result<()> {
        self.call("AddMouse", &(mouse.0, wire::encode(&description)?))
    }

    fn forget_mouse(&self, mouse: MouseKey) -> Result<()> {
        self.call("ForgetMouse", &mouse.0)
    }

    fn share_mouse(&self, mouse: MouseKey) -> Result<SharedMouse> {
        read(&self.call::<_, String>("ShareMouse", &mouse.0)?)
    }

    fn choose_profile(&self, profile: Option<&ProfileId>) -> Result<()> {
        // An empty text means "automatic" on the bus.
        let profile = profile.map(ProfileId::as_str);
        if profile == Some("") {
            return Err(Error::Refused("There is no such profile.".into()));
        }
        self.call("ChooseProfile", &profile.unwrap_or_default())
    }

    fn pause(&self) -> Result<()> {
        self.call("Pause", &())
    }

    fn resume(&self) -> Result<()> {
        self.call("Resume", &())
    }

    fn stop_macros(&self) -> Result<()> {
        self.call("StopMacros", &())
    }

    fn programs(&self) -> Result<Vec<Program>> {
        read(&self.call::<_, String>("Programs", &())?)
    }

    fn start_with_system(&self, on: bool) -> Result<()> {
        self.call("StartWithSystem", &on)
    }

    fn fix(&self, fix: Fix) -> Result<()> {
        self.call("Fix", &wire::encode(&fix)?)
    }

    fn give_back(&self, mouse: MouseKey) -> Result<Revision> {
        self.call("GiveBack", &mouse.0).map(Revision)
    }

    fn give_back_all(&self) -> Result<Revision> {
        self.call("GiveBackAll", &()).map(Revision)
    }

    fn set_touchpad(&self, touchpad: TouchpadKey, wanted: TouchpadSettings) -> Result<()> {
        self.call("SetTouchpad", &(touchpad.0, wire::encode(&wanted)?))
    }

    fn look_at_desktop(&self) -> Result<()> {
        self.call("LookAtDesktop", &())
    }
}
