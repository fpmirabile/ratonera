//! A `Host` on D-Bus. One thread, which sleeps until somebody calls or something happens.
use crate::wire::{self, Bus, Failure, INTERFACE, MAX_CLIENTS, NAME, PATH, VERSION};
use crate::{Error, Event, Host, Result, Revision, Session};
use ratonera_model::ButtonEvent;
use ratonera_model::ProfileId;
use ratonera_model::ipc::{MouseKey, TouchpadKey};
use std::collections::HashMap;
use std::future::poll_fn;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::{Mutex, oneshot};
use zbus::fdo::{DBusProxy, RequestNameFlags, RequestNameReply};
use zbus::message::Header;
use zbus::names::OwnedUniqueName;
use zbus::{Connection, MatchRule, Message, MessageStream};

/// While it exists, `host` can be reached. Dropping it lets go of the name and of every client.
pub struct Server {
    stop: Option<oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

/// Returns when the name is ours. Fails if another service has it, so open no mouse before.
pub fn serve(host: Arc<dyn Host>, bus: Bus) -> Result<Server> {
    in_a_thread(
        async |ready, stopped| match Clients::start(host, bus).await {
            Ok(clients) => {
                let _ = ready.send(Ok(()));
                clients.run(stopped).await;
            }
            Err(e) => drop(ready.send(Err(e))),
        },
    )
}

/// Returns when no service has the name any more, and after `patience` in any case. For one that is
/// started while another still hands its mice back. Without a bus it returns at once.
pub fn wait_for_turn(bus: Bus, patience: Duration) {
    /// How often it looks. Only for a moment after a login, so nobody has to tell us.
    const LOOK: Duration = Duration::from_millis(100);
    let Ok(runtime) = wire_runtime() else { return };
    let wait = async {
        let connection = bus.builder().ok()?.build().await.ok()?;
        let names = DBusProxy::new(&connection).await.ok()?;
        while names.name_has_owner(NAME.try_into().ok()?).await.ok()? {
            tokio::time::sleep(LOOK).await;
        }
        Some(())
    };
    // `serve` says what is wrong.
    let _ = runtime.block_on(async { tokio::time::timeout(patience, wait).await });
}

/// Until it is told to stop.
pub(crate) async fn hold(
    connection: Result<Connection>,
    ready: mpsc::Sender<Result<()>>,
    stopped: oneshot::Receiver<()>,
) {
    match connection {
        Ok(connection) => {
            let _ = ready.send(Ok(()));
            let _ = stopped.await;
            let _ = connection.close().await;
        }
        Err(e) => drop(ready.send(Err(e))),
    }
}

/// Returns when `work` has said how its beginning went.
pub(crate) fn in_a_thread(
    work: impl AsyncFnOnce(mpsc::Sender<Result<()>>, oneshot::Receiver<()>) + Send + 'static,
) -> Result<Server> {
    let runtime = wire_runtime()?;
    let (stop, stopped) = oneshot::channel();
    let (ready, is_ready) = mpsc::channel();
    let thread = std::thread::Builder::new()
        .name("bus".into())
        .spawn(move || runtime.block_on(work(ready, stopped)))
        .map_err(|e| Error::Failed(e.to_string()))?;
    let server = Server {
        stop: Some(stop),
        thread: Some(thread),
    };
    let broken = || Error::Failed("The service could not start.".into());
    is_ready.recv().map_err(|_| broken())??;
    Ok(server)
}

/// For either side. Its helper threads end at once instead of waking up to see whether there is
/// more to do.
pub(crate) fn wire_runtime() -> Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .thread_keep_alive(Duration::from_millis(10))
        .build()
        .map_err(|e| Error::Failed(e.to_string()))
}

impl Drop for Server {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Clients {
    host: Arc<dyn Host>,
    connection: OnceLock<Connection>,
    /// By the name that the bus gave them, which it never gives again.
    known: Mutex<HashMap<OwnedUniqueName, Known>>,
    events: UnboundedSender<(OwnedUniqueName, Event)>,
}

#[derive(Clone)]
struct Known {
    session: Arc<dyn Session>,
    /// `Changed` was sent, and the client has not asked since.
    told: Arc<AtomicBool>,
}

struct Running {
    clients: Arc<Clients>,
    connection: Connection,
    events: UnboundedReceiver<(OwnedUniqueName, Event)>,
}

impl Clients {
    async fn start(host: Arc<dyn Host>, bus: Bus) -> Result<Running> {
        let (sender, events) = unbounded_channel();
        let clients = Arc::new(Clients {
            host,
            connection: OnceLock::new(),
            known: Mutex::default(),
            events: sender,
        });
        let builder = bus.builder()?.serve_at(PATH, Object(clients.clone()))?;
        let connection = builder.build().await?;
        let _ = clients.connection.set(connection.clone());
        if !take_name(&connection, NAME).await? {
            let why = "Ratonera's service is already running.";
            return Err(Error::Failed(why.into()));
        }
        Ok(Running {
            clients,
            connection,
            events,
        })
    }

    /// The session of whoever calls; a new one for a new client.
    async fn of(self: &Arc<Self>, header: &Header<'_>) -> Result<Known> {
        let sender = header.sender();
        let nobody = || Error::Failed("A call without a sender.".into());
        let name = OwnedUniqueName::from(sender.ok_or_else(nobody)?.to_owned());
        // Held until the session exists, so that two calls at once do not open two.
        let mut known = self.known.lock().await;
        if let Some(client) = known.get(&name) {
            return Ok(client.clone());
        }
        if known.len() >= MAX_CLIENTS {
            return Err(Error::Refused("Too many apps are using Ratonera.".into()));
        }
        let mut gone = self.watch(&name).await?;
        let told = Arc::new(AtomicBool::new(false));
        let (events, to, was_told) = (self.events.clone(), name.clone(), told.clone());
        let session = self.host.connect(Box::new(move |event| {
            if event != Event::Changed || !was_told.swap(true, Ordering::SeqCst) {
                let _ = events.send((to.clone(), event));
            }
        }));
        let client = Known {
            session: session.into(),
            told,
        };
        known.insert(name.clone(), client.clone());
        let clients = self.clone();
        tokio::spawn(async move {
            next(&mut gone).await;
            clients.known.lock().await.remove(&name);
        });
        Ok(client)
    }

    /// Something arrives when this client leaves the bus. Asked for each client alone: told about
    /// all, we would wake up whenever any program starts or ends.
    async fn watch(&self, name: &OwnedUniqueName) -> Result<MessageStream> {
        let connection = self.connection.get().expect("set before the name is ours");
        let rule = MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender("org.freedesktop.DBus")?
            .interface("org.freedesktop.DBus")?
            .member("NameOwnerChanged")?
            .arg(0, name.as_str())?
            .build();
        let gone = MessageStream::for_match_rule(rule, connection, Some(1)).await?;
        let bus = DBusProxy::new(connection).await?;
        let name = name.as_str().try_into().map_err(zbus::Error::from)?;
        // It may have left before we were watching.
        match bus.name_has_owner(name).await {
            Ok(true) => Ok(gone),
            Ok(false) => Err(Error::Failed("The client has left.".into())),
            Err(e) => Err(zbus::Error::from(e).into()),
        }
    }
}

/// False if somebody else has it.
pub(crate) async fn take_name(connection: &Connection, name: &'static str) -> Result<bool> {
    // Without the flag that would let another program take the name from us.
    let flags = RequestNameFlags::DoNotQueue.into();
    match connection.request_name_with_flags(name, flags).await {
        Ok(reply) => Ok(reply == RequestNameReply::PrimaryOwner),
        Err(zbus::Error::NameTaken) => Ok(false),
        Err(e) => Err(e.into()),
    }
}

/// Without those that cannot be read. `None`: the connection has ended.
pub(crate) async fn next(stream: &mut MessageStream) -> Option<Message> {
    loop {
        let mut stream = pin!(&mut *stream);
        let message = poll_fn(|cx| futures_core::Stream::poll_next(stream.as_mut(), cx)).await?;
        if let Ok(message) = message {
            return Some(message);
        }
    }
}

impl Running {
    /// Until told to stop, or until the bus is gone.
    async fn run(mut self, stopped: oneshot::Receiver<()>) {
        let connection = self.connection.clone();
        let host = self.clients.host.clone();
        tokio::spawn(async move {
            connection.closed().await;
            host.stop();
        });
        let connection = self.connection.clone();
        tokio::spawn(async move {
            while let Some((client, event)) = self.events.recv().await {
                // A client that has just left misses nothing.
                let _ = tell(&connection, &client, event).await;
            }
        });
        let _ = stopped.await;
        self.clients.known.lock().await.clear();
        let _ = self.connection.release_name(NAME).await;
        // The connection has the object, which has the connection: without this neither the host nor
        // anything it holds would ever be dropped.
        let object = self.connection.object_server();
        let _ = object.remove::<Object, _>(PATH).await;
        let _ = self.connection.close().await;
    }
}

async fn tell(connection: &Connection, to: &OwnedUniqueName, event: Event) -> zbus::Result<()> {
    let to = Some(to.as_str());
    let none = &();
    match event {
        Event::Changed => {
            connection
                .emit_signal(to, PATH, INTERFACE, "Changed", none)
                .await
        }
        Event::Pressed(event) => tell_button(connection, to, "Pressed", event).await,
        Event::Heard(event) => tell_button(connection, to, "Heard", event).await,
        Event::ListeningEnded => {
            connection
                .emit_signal(to, PATH, INTERFACE, "ListeningEnded", none)
                .await
        }
        // The bus says it.
        Event::Stopped => Ok(()),
    }
}

async fn tell_button(
    connection: &Connection,
    to: Option<&str>,
    signal: &str,
    ButtonEvent { button, down }: ButtonEvent,
) -> zbus::Result<()> {
    let body = (button.to_string(), down);
    connection
        .emit_signal(to, PATH, INTERFACE, signal, &body)
        .await
}

struct Object(Arc<Clients>);

impl Object {
    /// A mistake in the host costs this answer and not the service.
    async fn ask<T>(
        &self,
        header: &Header<'_>,
        act: impl FnOnce(&dyn Session) -> Result<T>,
    ) -> Result<T, Failure> {
        let session = self.0.of(header).await?.session;
        let answer = catch_unwind(AssertUnwindSafe(|| act(session.as_ref())));
        let broken = |_| Err(Error::Failed("Something went wrong in the service.".into()));
        Ok(answer.unwrap_or_else(broken)?)
    }
}

/// See the table in the crate docs.
#[zbus::interface(name = "io.github.ratonera.Daemon1")]
impl Object {
    async fn state(&self, #[zbus(header)] h: Header<'_>) -> Result<(String, String), Failure> {
        // First: what changes from here on is news again.
        self.0.of(&h).await?.told.store(false, Ordering::SeqCst);
        let state = self.ask(&h, |s| wire::encode(&s.state()?)).await?;
        Ok((VERSION.into(), state))
    }

    async fn settings(&self, #[zbus(header)] h: Header<'_>) -> Result<(u64, String), Failure> {
        self.ask(&h, |s| {
            let (revision, settings) = s.settings()?;
            Ok((revision.0, wire::encode(&settings)?))
        })
        .await
    }

    async fn set_settings(
        &self,
        based_on: u64,
        settings: &str,
        #[zbus(header)] h: Header<'_>,
    ) -> Result<u64, Failure> {
        self.ask(&h, |s| {
            let settings = wire::decode(settings)?;
            Ok(s.set_settings(Revision(based_on), settings)?.0)
        })
        .await
    }

    async fn all_settings(&self, #[zbus(header)] h: Header<'_>) -> Result<String, Failure> {
        self.ask(&h, |s| wire::encode(&s.all_settings()?)).await
    }

    async fn settings_text(&self, #[zbus(header)] h: Header<'_>) -> Result<String, Failure> {
        self.ask(&h, |s| s.settings_text()).await
    }

    async fn read_settings(
        &self,
        text: &str,
        #[zbus(header)] h: Header<'_>,
    ) -> Result<String, Failure> {
        self.ask(&h, |s| wire::encode(&s.read_settings(text)?))
            .await
    }

    async fn bring_in(&self, all: &str, #[zbus(header)] h: Header<'_>) -> Result<String, Failure> {
        self.ask(&h, |s| s.bring_in(wire::decode(all)?)).await
    }

    async fn use_saved_dpi(
        &self,
        mouse: u32,
        #[zbus(header)] h: Header<'_>,
    ) -> Result<(), Failure> {
        self.ask(&h, |s| s.use_saved_dpi(MouseKey(mouse))).await
    }

    async fn set_desktop_speed(
        &self,
        mouse: u32,
        speed: i16,
        #[zbus(header)] h: Header<'_>,
    ) -> Result<(), Failure> {
        // Whatever does not fit is out of range too.
        let speed = i8::try_from(speed).unwrap_or(i8::MAX);
        self.ask(&h, |s| s.set_desktop_speed(MouseKey(mouse), speed))
            .await
    }

    async fn preview(&self, settings: &str, #[zbus(header)] h: Header<'_>) -> Result<(), Failure> {
        self.ask(&h, |s| s.preview(wire::decode(settings)?)).await
    }

    async fn end_preview(&self, #[zbus(header)] h: Header<'_>) -> Result<(), Failure> {
        self.ask(&h, |s| s.end_preview()).await
    }

    async fn watch(&self, mouse: u32, #[zbus(header)] h: Header<'_>) -> Result<(), Failure> {
        self.ask(&h, |s| s.watch(MouseKey(mouse))).await
    }

    async fn end_watching(&self, #[zbus(header)] h: Header<'_>) -> Result<(), Failure> {
        self.ask(&h, |s| s.end_watching()).await
    }

    async fn listen(&self, mouse: u32, #[zbus(header)] h: Header<'_>) -> Result<(), Failure> {
        self.ask(&h, |s| s.listen(MouseKey(mouse))).await
    }

    async fn end_listening(
        &self,
        mouse: u32,
        #[zbus(header)] h: Header<'_>,
    ) -> Result<(), Failure> {
        self.ask(&h, |s| s.end_listening(MouseKey(mouse))).await
    }

    async fn find_buttons(&self, mouse: u32, #[zbus(header)] h: Header<'_>) -> Result<(), Failure> {
        self.ask(&h, |s| s.find_buttons(MouseKey(mouse))).await
    }

    async fn add_mouse(
        &self,
        mouse: u32,
        description: &str,
        #[zbus(header)] h: Header<'_>,
    ) -> Result<(), Failure> {
        self.ask(&h, |s| {
            s.add_mouse(MouseKey(mouse), wire::decode(description)?)
        })
        .await
    }

    async fn forget_mouse(&self, mouse: u32, #[zbus(header)] h: Header<'_>) -> Result<(), Failure> {
        self.ask(&h, |s| s.forget_mouse(MouseKey(mouse))).await
    }

    async fn share_mouse(
        &self,
        mouse: u32,
        #[zbus(header)] h: Header<'_>,
    ) -> Result<String, Failure> {
        self.ask(&h, |s| wire::encode(&s.share_mouse(MouseKey(mouse))?))
            .await
    }

    async fn choose_profile(
        &self,
        profile: &str,
        #[zbus(header)] h: Header<'_>,
    ) -> Result<(), Failure> {
        let profile = Some(profile).filter(|p| !p.is_empty());
        let profile = profile.map(ProfileId::from);
        self.ask(&h, |s| s.choose_profile(profile.as_ref())).await
    }

    async fn pause(&self, #[zbus(header)] h: Header<'_>) -> Result<(), Failure> {
        self.ask(&h, |s| s.pause()).await
    }

    async fn resume(&self, #[zbus(header)] h: Header<'_>) -> Result<(), Failure> {
        self.ask(&h, |s| s.resume()).await
    }

    async fn stop_macros(&self, #[zbus(header)] h: Header<'_>) -> Result<(), Failure> {
        self.ask(&h, |s| s.stop_macros()).await
    }

    async fn programs(&self, #[zbus(header)] h: Header<'_>) -> Result<String, Failure> {
        self.ask(&h, |s| wire::encode(&s.programs()?)).await
    }

    async fn start_with_system(
        &self,
        on: bool,
        #[zbus(header)] h: Header<'_>,
    ) -> Result<(), Failure> {
        self.ask(&h, |s| s.start_with_system(on)).await
    }

    async fn fix(&self, fix: &str, #[zbus(header)] h: Header<'_>) -> Result<(), Failure> {
        self.ask(&h, |s| s.fix(wire::decode(fix)?)).await
    }

    async fn give_back(&self, mouse: u32, #[zbus(header)] h: Header<'_>) -> Result<u64, Failure> {
        self.ask(&h, |s| Ok(s.give_back(MouseKey(mouse))?.0)).await
    }

    async fn give_back_all(&self, #[zbus(header)] h: Header<'_>) -> Result<u64, Failure> {
        self.ask(&h, |s| Ok(s.give_back_all()?.0)).await
    }

    async fn set_touchpad(
        &self,
        touchpad: u32,
        wanted: &str,
        #[zbus(header)] h: Header<'_>,
    ) -> Result<(), Failure> {
        self.ask(&h, |s| {
            s.set_touchpad(TouchpadKey(touchpad), wire::decode(wanted)?)
        })
        .await
    }

    async fn look_at_desktop(&self, #[zbus(header)] h: Header<'_>) -> Result<(), Failure> {
        self.ask(&h, |s| s.look_at_desktop()).await
    }

    async fn quit(&self) {
        self.0.host.stop();
    }

    async fn quit_all(&self, #[zbus(connection)] connection: &Connection) {
        crate::quit(self.0.host.as_ref(), connection).await;
    }
}
