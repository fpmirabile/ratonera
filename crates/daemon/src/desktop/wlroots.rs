//! Sway, Hyprland, river, labwc and others: the Wayland protocol
//! `wlr-foreign-toplevel-management-unstable-v1` tells every program which windows there are.
//!
//! What we need of Wayland are two requests and a dozen events without any file descriptor, so they
//! are written and read here, instead of a library that brings eight more. Numbers of requests and
//! events: `wayland.xml` and the XML file of that protocol, in their order there.
use super::{Focus, FocusSource, Socket, Window, after, begun};
use std::collections::BTreeMap;
use std::io;
use std::path::PathBuf;
use std::time::Duration;

const MANAGER: &str = "zwlr_foreign_toplevel_manager_v1";
/// The first one has all that we need.
const VERSION: u32 = 1;

/// Numbers of our objects. The compositor numbers its own from 0xff000000.
const DISPLAY: u32 = 1;
const REGISTRY: u32 = 2;
const CALLBACK: u32 = 3;
const WINDOWS: u32 = 4;

/// In the list of states of a window.
const ACTIVATED: u32 = 2;

pub struct Wlroots {
    /// The socket of the compositor.
    pub socket: PathBuf,
    /// As in `X11`.
    pub patience: Duration,
}

#[derive(Default)]
struct Toplevel {
    class: String,
    is_active: bool,
}

impl FocusSource for Wlroots {
    async fn run(self, tell: impl Fn(Focus) + Send + Sync + 'static) {
        tell(match begun(self.begin(), self.patience, &tell).await {
            Ok((wire, manager)) => after(follow(wire, manager, &tell).await),
            Err(_) => Focus::NotHere,
        });
    }
}

impl Wlroots {
    /// The number of the manager there. Fails if it is another compositor.
    async fn begin(&self) -> io::Result<(Wire, u32)> {
        let mut wire = Wire(Socket::connect(&self.socket).await?);
        wire.send(DISPLAY, 1, &[REGISTRY]).await?;
        wire.send(DISPLAY, 0, &[CALLBACK]).await?;
        let mut manager = None;
        loop {
            let message = wire.next().await?;
            let mut words = message.words();
            match (message.object, message.event) {
                (DISPLAY, 0) => return Err(refused()),
                (REGISTRY, 0) => {
                    let name = words.number()?;
                    if words.text()? == MANAGER {
                        manager = Some(name);
                    }
                }
                // Everything there is has been said.
                (CALLBACK, 0) => {
                    let manager = manager.ok_or(io::ErrorKind::Unsupported)?;
                    return Ok((wire, manager));
                }
                _ => {}
            }
        }
    }
}

fn refused() -> io::Error {
    io::Error::other("the compositor has refused us")
}

/// Until the compositor is gone.
async fn follow(mut wire: Wire, manager: u32, tell: &(impl Fn(Focus) + Sync)) -> io::Result<()> {
    let mut bind = vec![manager];
    push_text(&mut bind, MANAGER);
    bind.extend([VERSION, WINDOWS]);
    wire.send(REGISTRY, 0, &bind).await?;
    tell(Focus::Works);
    let mut windows: BTreeMap<u32, Toplevel> = BTreeMap::new();
    let mut told = None;
    loop {
        let message = wire.next().await?;
        let mut words = message.words();
        match (message.object, message.event) {
            (DISPLAY, 0) => return Err(refused()),
            (WINDOWS, 0) => drop(windows.insert(words.number()?, Toplevel::default())),
            (WINDOWS, 1) => return Ok(()),
            (id, event) => {
                let Some(window) = windows.get_mut(&id) else {
                    continue;
                };
                match event {
                    // Not 0, the title.
                    1 => window.class = words.text()?,
                    4 => window.is_active = words.list()?.contains(&ACTIVATED),
                    // Now all that has changed at once is said.
                    5 => {}
                    6 => {
                        windows.remove(&id);
                        wire.send(id, 7, &[]).await?;
                    }
                    _ => continue,
                }
                if event == 5 || event == 6 {
                    let front = windows.values().find(|w| w.is_active);
                    let front = front.map(|w| w.class.clone());
                    if told.as_ref() != Some(&front) {
                        told = Some(front.clone());
                        tell(Focus::Front(front.map(|class| Window {
                            class,
                            ..Window::default()
                        })));
                    }
                }
            }
        }
    }
}

struct Wire(Socket);

struct Message {
    object: u32,
    event: u16,
    body: Vec<u8>,
}

/// Object, then size and number in one word, then the arguments. All in the order of this
/// computer's bytes.
fn encode(object: u32, number: u16, arguments: &[u32]) -> Vec<u8> {
    let size = 8 + 4 * arguments.len() as u32;
    let head = [object, size << 16 | u32::from(number)];
    let words = head.iter().chain(arguments);
    words.flat_map(|word| word.to_ne_bytes()).collect()
}

/// Its length with the zero at the end, and the bytes, filled up with zeros.
fn push_text(words: &mut Vec<u32>, text: &str) {
    words.push(text.len() as u32 + 1);
    let mut bytes = text.as_bytes().to_vec();
    bytes.resize((text.len() + 1).next_multiple_of(4), 0);
    let (whole, _) = bytes.as_chunks();
    words.extend(whole.iter().copied().map(u32::from_ne_bytes));
}

impl Wire {
    async fn send(&mut self, object: u32, request: u16, arguments: &[u32]) -> io::Result<()> {
        self.0.send(&encode(object, request, arguments)).await
    }

    async fn next(&mut self) -> io::Result<Message> {
        let head = self.0.read(8).await?;
        let mut words = Words(&head);
        let (object, size_and_event) = (words.number()?, words.number()?);
        let size = (size_and_event >> 16) as usize;
        let body = size.checked_sub(8).ok_or(io::ErrorKind::InvalidData)?;
        Ok(Message {
            object,
            event: size_and_event as u16,
            body: self.0.read(body).await?,
        })
    }
}

impl Message {
    fn words(&self) -> Words<'_> {
        Words(&self.body)
    }
}

/// What is left of the arguments of an event.
struct Words<'a>(&'a [u8]);

impl Words<'_> {
    fn number(&mut self) -> io::Result<u32> {
        let (word, rest) = self
            .0
            .split_first_chunk()
            .ok_or(io::ErrorKind::InvalidData)?;
        self.0 = rest;
        Ok(u32::from_ne_bytes(*word))
    }

    fn bytes(&mut self) -> io::Result<&[u8]> {
        let length = self.number()? as usize;
        let bytes = self.0.get(..length).ok_or(io::ErrorKind::InvalidData)?;
        self.0 = self.0.get(length.next_multiple_of(4)..).unwrap_or_default();
        Ok(bytes)
    }

    fn text(&mut self) -> io::Result<String> {
        let bytes = self.bytes()?;
        let text = bytes.strip_suffix(&[0]).unwrap_or(bytes);
        Ok(String::from_utf8_lossy(text).into_owned())
    }

    fn list(&mut self) -> io::Result<Vec<u32>> {
        let (whole, _) = self.bytes()?.as_chunks();
        Ok(whole.iter().copied().map(u32::from_ne_bytes).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tokio::net::{UnixListener, UnixStream};

    /// The side of the compositor, and what our side has said.
    struct Fake {
        wire: Wire,
        said: Arc<Mutex<Vec<Focus>>>,
    }

    impl Fake {
        async fn event(&mut self, object: u32, event: u16, arguments: &[u32]) {
            self.wire.send(object, event, arguments).await.unwrap();
        }

        async fn global(&mut self, name: u32, interface: &str) {
            let mut arguments = vec![name];
            push_text(&mut arguments, interface);
            arguments.push(3);
            self.event(REGISTRY, 0, &arguments).await;
        }

        async fn class(&mut self, window: u32, class: &str) {
            let mut arguments = vec![];
            push_text(&mut arguments, class);
            self.event(window, 1, &arguments).await;
        }

        async fn state(&mut self, window: u32, states: &[u32]) {
            let list = [&[4 * states.len() as u32], states].concat();
            self.event(window, 4, &list).await;
            self.event(window, 5, &[]).await;
        }

        /// Waits until it has said something new.
        async fn said(&mut self) -> Vec<Focus> {
            let start = std::time::Instant::now();
            loop {
                let said = std::mem::take(&mut *self.said.lock().unwrap());
                if !said.is_empty() {
                    return said;
                }
                assert!(start.elapsed() < Duration::from_secs(4), "it says nothing");
                tokio::task::yield_now().await;
            }
        }
    }

    fn with_a_fake(test: &str, act: impl AsyncFnOnce(&mut Fake)) {
        // Never waited for, unless something is wrong.
        with_a_slow_fake(test, Duration::from_secs(20), act);
    }

    fn with_a_slow_fake(test: &str, patience: Duration, act: impl AsyncFnOnce(&mut Fake)) {
        let name = format!("ratonera-wayland-{}-{test}", std::process::id());
        let socket = std::env::temp_dir().join(name);
        let _ = std::fs::remove_file(&socket);
        let mut runtime = tokio::runtime::Builder::new_current_thread();
        runtime.enable_all().build().unwrap().block_on(async {
            let listener = UnixListener::bind(&socket).unwrap();
            let said = Arc::new(Mutex::new(vec![]));
            let to = said.clone();
            let tell = move |focus| to.lock().unwrap().push(focus);
            let source = Wlroots {
                socket: socket.clone(),
                patience,
            };
            tokio::spawn(source.run(tell));
            let (stream, _) = listener.accept().await.unwrap();
            let waiting = vec![];
            let mut fake = Fake {
                wire: Wire(Socket { stream, waiting }),
                said,
            };
            for request in [(DISPLAY, 1, REGISTRY), (DISPLAY, 0, CALLBACK)] {
                let got = fake.wire.next().await.unwrap();
                let id = got.words().number().unwrap();
                assert_eq!((got.object, got.event, id), request);
            }
            act(&mut fake).await;
        });
        let _ = std::fs::remove_file(socket);
    }

    fn front(class: &str) -> Focus {
        Focus::Front(Some(Window {
            class: class.into(),
            ..Window::default()
        }))
    }

    #[test]
    fn follows_the_window_in_front() {
        with_a_fake("follows", async |fake| {
            fake.global(7, "wl_seat").await;
            fake.global(9, MANAGER).await;
            fake.event(CALLBACK, 0, &[1]).await;
            assert_eq!(fake.said().await, [Focus::Works]);
            let bind = fake.wire.next().await.unwrap();
            let mut words = bind.words();
            assert_eq!((bind.object, bind.event), (REGISTRY, 0));
            assert_eq!(words.number().unwrap(), 9);
            assert_eq!(words.text().unwrap(), MANAGER);
            assert_eq!(
                [words.number().unwrap(), words.number().unwrap()],
                [1, WINDOWS]
            );

            let (game, mail) = (0xff00_0000, 0xff00_0001);
            for (window, class) in [(game, "game"), (mail, "mail")] {
                fake.event(WINDOWS, 0, &[window]).await;
                let mut title = vec![];
                push_text(&mut title, "private");
                fake.event(window, 0, &title).await;
                fake.class(window, class).await;
            }
            fake.state(game, &[0, ACTIVATED]).await;
            assert_eq!(fake.said().await, [front("game")]);
            // Another title is no news.
            fake.state(game, &[ACTIVATED]).await;
            fake.state(game, &[]).await;
            assert_eq!(fake.said().await, [Focus::Front(None)]);
            fake.state(mail, &[ACTIVATED]).await;
            assert_eq!(fake.said().await, [front("mail")]);
            fake.event(mail, 6, &[]).await;
            assert_eq!(fake.said().await, [Focus::Front(None)]);
            let destroy = fake.wire.next().await.unwrap();
            assert_eq!((destroy.object, destroy.event), (mail, 7));
            // Nothing that it says about a window that is gone.
            fake.state(mail, &[ACTIVATED]).await;
            fake.event(WINDOWS, 1, &[]).await;
            assert_eq!(fake.said().await, [Focus::NotHere]);
        });
    }

    /// Unlike one that only stops telling us.
    #[test]
    fn the_compositor_ends() {
        with_a_fake("ends", async |fake| {
            fake.global(9, MANAGER).await;
            fake.event(CALLBACK, 0, &[1]).await;
            assert_eq!(fake.said().await, [Focus::Works]);
            // Its side of the connection goes away.
            fake.wire.0.stream = UnixStream::pair().unwrap().0;
            assert_eq!(fake.said().await, [Focus::Ended]);
        });
    }

    /// It takes the connection and hangs.
    #[test]
    fn a_compositor_that_says_nothing_at_first() {
        with_a_slow_fake("slow", Duration::from_millis(20), async |fake| {
            assert_eq!(fake.said().await, [Focus::NotHere]);
            fake.global(9, MANAGER).await;
            fake.event(CALLBACK, 0, &[1]).await;
            assert_eq!(fake.said().await, [Focus::Works]);
        });
    }

    #[test]
    fn another_compositor() {
        with_a_fake("another", async |fake| {
            fake.global(1, "wl_compositor").await;
            fake.event(CALLBACK, 0, &[1]).await;
            assert_eq!(fake.said().await, [Focus::NotHere]);
        });
    }

    #[test]
    fn rubbish_ends_it() {
        for bytes in [
            &[0; 8][..],
            &encode(REGISTRY, 0, &[1, 5000, 0]),
            &encode(DISPLAY, 0, &[]),
        ] {
            with_a_fake("rubbish", async |fake| {
                fake.wire.0.stream.writable().await.unwrap();
                fake.wire.0.stream.try_write(bytes).unwrap();
                assert_eq!(fake.said().await, [Focus::NotHere]);
            });
        }
    }
}
