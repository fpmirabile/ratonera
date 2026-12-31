//! Only one window for each person: whoever starts it again gets the first one. And the end of all of
//! Ratonera, which takes the window along.
use crate::server::{Server, hold, in_a_thread, next, take_name};
use crate::wire::Failure;
use crate::{Bus, Error, Host, Result};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::time::timeout;
use zbus::fdo::DBusProxy;
use zbus::proxy::CacheProperties;
use zbus::{Connection, MatchRule, MessageStream};

const NAME: &str = "io.github.ratonera.Window";
const PATH: &str = "/io/github/ratonera/Window";
const INTERFACE: &str = "io.github.ratonera.Window1";
/// For a window that hangs.
const ANSWER: Duration = Duration::from_secs(2);
/// How long the window has to save what was just changed and close.
pub const CLOSING: Duration = Duration::from_secs(1);

/// What others want from the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Call {
    /// Come to the front, with the token that this needs on Wayland, if there is one.
    Show(Option<String>),
    /// The person has ended Ratonera: save what was changed, and close within `CLOSING`.
    Quit,
}

/// Called on another thread, so it only passes it on.
pub type Called = Box<dyn Fn(Call) + Send + Sync>;

/// The place of the only window, which is free again when this is dropped.
pub struct OnlyWindow {
    _name: Server,
    is_ending: Arc<AtomicBool>,
}

impl OnlyWindow {
    /// The person has ended Ratonera in this window. Whoever starts it from now on waits for the end
    /// of this one, and opens a window of its own. `Call::Quit` does that by itself.
    pub fn ends(&self) {
        self.is_ending.store(true, Ordering::SeqCst);
    }
}

/// For the program of the window, before it opens one. `None`: there is one already, which has been
/// told to come to the front, so end. Otherwise keep what is returned for as long as the window is
/// open, and not a moment longer: in between a second start would show nothing.
///
/// `token` is the variable `XDG_ACTIVATION_TOKEN`, which whoever starts the program sets. Fails only
/// without a bus. A window that does not answer within two seconds is no reason not to open another,
/// which is the one that comes to the front as soon as the first has ended.
pub fn only_window(bus: Bus, token: Option<&str>, called: Called) -> Result<Option<OnlyWindow>> {
    let is_ending = Arc::new(AtomicBool::new(false));
    let ends = is_ending.clone();
    let token = token.unwrap_or_default().to_owned();
    let server = in_a_thread(async move |ready, stopped| {
        let connect = async {
            let called: Arc<dyn Fn(Call) + Send + Sync> = called.into();
            let object = Window(called.clone(), ends.clone());
            let connection = bus.builder()?.serve_at(PATH, object)?.build().await?;
            // Before the name: whoever quits waits for its owner. A signal, so that it also reaches a
            // window that waits for the name.
            let mut quits =
                MessageStream::for_match_rule(quit_signal()?, &connection, None).await?;
            tokio::spawn(async move {
                while next(&mut quits).await.is_some() {
                    ends.store(true, Ordering::SeqCst);
                    called(Call::Quit);
                }
            });
            let mut owner = owners(&connection).await?;
            while !take_name(&connection, NAME).await? {
                match ask(&connection, &token).await {
                    Ok(()) => return Err(Error::Busy),
                    // It is closing, or has closed just now.
                    Err(Error::NotRunning) if timeout(ANSWER, next(&mut owner)).await.is_ok() => {}
                    // The bus gives us the name when that window has ended.
                    Err(_) => {
                        connection.request_name(NAME).await?;
                        break;
                    }
                }
            }
            Ok(connection)
        };
        hold(connect.await, ready, stopped).await;
    });
    match server {
        Err(Error::Busy) => Ok(None),
        server => Ok(Some(OnlyWindow {
            _name: server?,
            is_ending,
        })),
    }
}

fn quit_signal() -> zbus::Result<MatchRule<'static>> {
    let rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface(INTERFACE)?
        .member("Quit")?
        .path(PATH)?;
    Ok(rule.build())
}

/// An empty token is none.
async fn ask(connection: &Connection, token: &str) -> Result<()> {
    let show = connection.call_method(Some(NAME), PATH, Some(INTERFACE), "Show", &token);
    let answer = timeout(ANSWER, show).await;
    answer.map_err(|_| Error::Failed("The window does not answer.".into()))??;
    Ok(())
}

/// Ends all of Ratonera: first the window, which may still have something to save, and then `host`.
/// Opens no window. One that hangs keeps the service for no longer than `CLOSING`, and closes when it
/// goes on.
pub async fn quit(host: &dyn Host, connection: &Connection) {
    let _ = timeout(CLOSING, close_window(connection)).await;
    host.stop();
}

/// Whenever somebody gets or loses the name of the window.
async fn owners(connection: &Connection) -> zbus::Result<MessageStream> {
    let rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender("org.freedesktop.DBus")?
        .interface("org.freedesktop.DBus")?
        .member("NameOwnerChanged")?
        .arg(0, NAME)?
        .build();
    MessageStream::for_match_rule(rule, connection, None).await
}

async fn close_window(connection: &Connection) -> zbus::Result<()> {
    let bus = DBusProxy::builder(connection).cache_properties(CacheProperties::No);
    let bus = bus.build().await?;
    let mut owner = owners(connection).await?;
    // The next window, which has waited for this one, does not have to go.
    let closes = bus.get_name_owner(NAME.try_into()?).await.ok();
    connection
        .emit_signal(None::<&str>, PATH, INTERFACE, "Quit", &())
        .await?;
    while closes.is_some() && bus.get_name_owner(NAME.try_into()?).await.ok() == closes {
        if next(&mut owner).await.is_none() {
            break;
        }
    }
    Ok(())
}

struct Window(Arc<dyn Fn(Call) + Send + Sync>, Arc<AtomicBool>);

#[zbus::interface(name = "io.github.ratonera.Window1")]
impl Window {
    /// Fails while the window closes with all of Ratonera: it would show nothing.
    fn show(&self, token: String) -> Result<(), Failure> {
        if self.1.load(Ordering::SeqCst) {
            return Err(Error::NotRunning.into());
        }
        (self.0)(Call::Show(Some(token).filter(|token| !token.is_empty())));
        Ok(())
    }
}
