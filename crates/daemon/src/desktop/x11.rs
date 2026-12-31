//! XFCE, MATE, Cinnamon, LXQt, i3, KDE on X11 and others: the window manager writes the window in
//! front into a property of the root window, and the X server tells whoever wants to know when that
//! changes.
//!
//! What we need of X11 are six requests and one event, so they are written and read here, instead of a
//! library that brings all of them. Sources: "X Window System Protocol", appendix B, for the numbers
//! and sizes; "Extended Window Manager Hints" for `_NET_...`; `resproto.txt` of xorgproto for the
//! process of a window. Which names a window gets: as KWin does it, agents/desktops.md.
use super::apps::{Places, in_entry, read};
use super::{Focus, FocusSource, Socket, Window, after, begun};
use crate::linux::folder;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

const CHANGE_WINDOW_ATTRIBUTES: u8 = 2;
const INTERN_ATOM: u8 = 16;
const GET_PROPERTY: u8 = 20;
const QUERY_EXTENSION: u8 = 98;
/// Of the extension X-Resource.
const QUERY_CLIENT_IDS: u8 = 4;

/// Kinds of messages from the server. All others are events that nobody has asked for.
const ERROR: u8 = 0;
const REPLY: u8 = 1;
const PROPERTY_NOTIFY: u8 = 28;

/// In a list of the attributes of a window: which events we want.
const EVENT_MASK: u32 = 0x800;
const PROPERTY_CHANGE: u32 = 0x40_0000;
const LOCAL_CLIENT_PID: u32 = 2;
/// The only one of the names we need whose number is always the same.
const WM_CLASS: u32 = 67;

/// Longest answer that is read. What we ask for is at most `LONGEST_PROPERTY`.
const LONGEST: usize = 64 * 1024;
/// In words of four bytes.
const LONGEST_PROPERTY: u32 = 1024;

const COOKIE: &[u8] = b"MIT-MAGIC-COOKIE-1";

pub struct X11 {
    /// The socket of the server, `X` and its number.
    pub socket: PathBuf,
    /// The file with the keys to the servers of this person.
    pub authority: PathBuf,
    /// As in `Places`.
    pub data: Vec<PathBuf>,
    /// How long the server may take to begin, before we say that nobody is there.
    pub patience: Duration,
}

impl FocusSource for X11 {
    /// Only the beginning has a time limit. A server that hangs later keeps every program waiting, so
    /// no other window comes to the front, and when it goes on so do we.
    async fn run(self, tell: impl Fn(Focus) + Send + Sync + 'static) {
        tell(match begun(self.begin(), self.patience, &tell).await {
            Ok(server) => after(self.follow(server, &tell).await),
            Err(_) => Focus::NotHere,
        });
    }
}

impl X11 {
    /// `None` without one on this computer. The programs of one that is elsewhere are elsewhere too.
    pub fn of_this_computer() -> Option<Self> {
        let number = number(&std::env::var("DISPLAY").ok()?)?;
        let authority = folder("XAUTHORITY").or_else(|| Some(folder("HOME")?.join(".Xauthority")));
        Some(X11 {
            socket: format!("/tmp/.X11-unix/X{number}").into(),
            authority: authority.unwrap_or_default(),
            data: Places::of_this_computer().data,
            patience: super::ANSWER,
        })
    }

    /// Fails if we may not connect, and if the server belongs to a Wayland compositor: there it knows
    /// only the windows of old programs.
    async fn begin(&self) -> io::Result<Server> {
        let mut socket = Socket::connect(&self.socket).await?;
        let keys = fs::read(&self.authority).unwrap_or_default();
        let host = fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
        let name = self
            .socket
            .file_name()
            .unwrap_or_default()
            .to_string_lossy();
        let cookie = cookie(&keys, host.trim(), name.trim_start_matches('X'));
        // Without a key the server may let us in all the same, because it knows who we are.
        let kind = cookie.map_or(&b""[..], |_| COOKIE);
        let cookie = cookie.unwrap_or_default();
        let order = if cfg!(target_endian = "big") {
            b'B'
        } else {
            b'l'
        };
        let mut hello = vec![order, 0];
        for number in [11, 0, kind.len() as u16, cookie.len() as u16, 0] {
            hello.extend(number.to_ne_bytes());
        }
        hello.extend(padded(kind));
        hello.extend(padded(cookie));
        socket.send(&hello).await?;

        let head = socket.read(8).await?;
        let about = socket.read(4 * usize::from(half(&head, 6)?)).await?;
        if head[0] != 1 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        // The name of the maker, and then eight bytes for each format of a picture.
        let maker = usize::from(half(&about, 16)?).next_multiple_of(4);
        let formats = 8 * usize::from(*about.get(21).ok_or(io::ErrorKind::InvalidData)?);
        let mut server = Server {
            socket,
            sequence: 0,
            root: word(&about, 32 + maker + formats)?,
            supported: 0,
            active: 0,
            desktop_file: [0; 2],
            resources: None,
            changed: false,
            nameless: None,
        };
        if server.extension("XWAYLAND").await?.is_some() {
            return Err(io::ErrorKind::Unsupported.into());
        }
        server.supported = server.atom("_NET_SUPPORTED").await?;
        server.active = server.atom("_NET_ACTIVE_WINDOW").await?;
        server.desktop_file = [
            server.atom("_KDE_NET_WM_DESKTOP_FILE").await?,
            server.atom("_GTK_APPLICATION_ID").await?,
        ];
        server.resources = server.extension("X-Resource").await?;
        server.tell_changes(server.root, true).await?;
        Ok(server)
    }

    /// Until the server is gone.
    async fn follow(&self, mut server: Server, tell: &(impl Fn(Focus) + Sync)) -> io::Result<()> {
        let mut told = None;
        loop {
            // What changes while we ask makes us ask again.
            server.changed = false;
            let focus = self.focus(&mut server).await?;
            if !matches!(focus, Focus::Front(Some(_))) {
                server.wait_for_class(None).await?;
            }
            if told.as_ref() != Some(&focus) {
                if matches!(focus, Focus::Front(_)) {
                    tell(Focus::Works);
                }
                tell(focus.clone());
                told = Some(focus);
            }
            while !server.changed {
                server.next().await?;
            }
        }
    }

    async fn focus(&self, server: &mut Server) -> io::Result<Focus> {
        // The window manager may start after us, or be replaced.
        let supported = server.property(server.root, server.supported).await?;
        let (atoms, _) = supported.as_deref().unwrap_or_default().as_chunks();
        if !atoms.contains(&server.active.to_ne_bytes()) {
            return Ok(Focus::NotHere);
        }
        let active = server.property(server.root, server.active).await?;
        let active = active.and_then(|window| word(&window, 0).ok());
        let window = match active.filter(|window| *window != 0) {
            Some(window) => self.window(server, window).await?,
            None => None,
        };
        Ok(Focus::Front(window))
    }

    /// `None` if it is gone.
    async fn window(&self, server: &mut Server, window: u32) -> io::Result<Option<Window>> {
        let Some(names) = server.property(window, WM_CLASS).await? else {
            return Ok(None);
        };
        // The name of this window, and then that of all windows of the program.
        let mut names = names.split(|byte| *byte == 0).map(latin1);
        let name = names.next().unwrap_or_default();
        let class = names.next().filter(|class| !class.is_empty());
        let class = class.unwrap_or_else(|| name.clone());
        let nameless = class.is_empty().then_some(window);
        server.wait_for_class(nameless).await?;
        let mut desktop_file = String::new();
        for atom in server.desktop_file {
            if desktop_file.is_empty() {
                let text = server.property(window, atom).await?.unwrap_or_default();
                desktop_file = String::from_utf8_lossy(&text).trim_end_matches('\0').into();
            }
        }
        if desktop_file.is_empty() && !name.is_empty() {
            desktop_file = self.desktop_file_of(&name).unwrap_or_default();
        }
        Ok(Some(Window {
            class,
            desktop_file,
            pid: server.process(window).await?,
        }))
    }

    /// Of the program that says that its windows have this name.
    fn desktop_file_of(&self, name: &str) -> Option<String> {
        let says_it = |file: &Path| {
            let text = read(file).unwrap_or_default();
            let class = in_entry(&text, "StartupWMClass");
            class.is_some_and(|class| class.to_lowercase() == name.to_lowercase())
        };
        self.data.iter().find_map(|data| {
            let files = fs::read_dir(data.join("applications")).ok()?.flatten();
            let files = files.map(|file| file.path());
            let files = files.filter(|file| file.extension().is_some_and(|e| e == "desktop"));
            // Always the same one of several.
            let file = files.filter(|file| says_it(file)).min()?;
            Some(file.file_stem()?.to_string_lossy().into_owned())
        })
    }
}

/// The connection. All numbers are in the order of this computer's bytes.
struct Server {
    socket: Socket,
    /// Of the last request. The server counts them too, and says which one it answers.
    sequence: u16,
    root: u32,
    /// The numbers of the names of properties.
    supported: u32,
    active: u32,
    desktop_file: [u32; 2],
    /// The number of the extension that knows the process of a window.
    resources: Option<u8>,
    /// Something that `X11::focus` reads.
    changed: bool,
    /// The window in front, while it has no class. Some programs give it one a moment later. The
    /// changes of others are not heard, because every key that is typed would be one.
    nameless: Option<u32>,
}

impl Server {
    async fn send(&mut self, request: u8, detail: u8, body: &[u8]) -> io::Result<()> {
        let body = padded(body);
        let words = (1 + body.len() / 4) as u16;
        let bytes = [&[request, detail], &words.to_ne_bytes()[..], &body].concat();
        self.sequence = self.sequence.wrapping_add(1);
        self.socket.send(&bytes).await
    }

    /// `None`: it refuses, above all because the window is gone.
    async fn ask(&mut self, request: u8, detail: u8, body: &[u8]) -> io::Result<Option<Vec<u8>>> {
        self.send(request, detail, body).await?;
        loop {
            let message = self.next().await?;
            if matches!(message[0], ERROR | REPLY) && half(&message, 2)? == self.sequence {
                return Ok((message[0] == REPLY).then_some(message));
            }
        }
    }

    /// At least 32 bytes.
    async fn next(&mut self) -> io::Result<Vec<u8>> {
        let mut message = self.socket.read(32).await?;
        match message[0] {
            REPLY => {
                let more = 4 * word(&message, 4)? as usize;
                if more > LONGEST {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                message.extend(self.socket.read(more).await?);
            }
            // The highest bit: another program has sent it, and not the server.
            PROPERTY_NOTIFY => {
                let (window, atom) = (word(&message, 4)?, word(&message, 8)?);
                self.changed |= window == self.root
                    && [self.supported, self.active].contains(&atom)
                    || Some(window) == self.nameless && atom == WM_CLASS;
            }
            _ => {}
        }
        Ok(message)
    }

    async fn atom(&mut self, name: &str) -> io::Result<u32> {
        let answer = self.ask(INTERN_ATOM, 0, &named(name)).await?;
        word(&answer.ok_or(io::ErrorKind::InvalidData)?, 8)
    }

    /// Its number, if the server has it.
    async fn extension(&mut self, name: &str) -> io::Result<Option<u8>> {
        let answer = self.ask(QUERY_EXTENSION, 0, &named(name)).await?;
        Ok(answer
            .filter(|answer| answer[8] == 1)
            .map(|answer| answer[9]))
    }

    /// Empty if the window does not have it, `None` if there is no such window.
    async fn property(&mut self, window: u32, name: u32) -> io::Result<Option<Vec<u8>>> {
        // Of any type, from its beginning.
        let body = words(&[window, name, 0, 0, LONGEST_PROPERTY]);
        let Some(answer) = self.ask(GET_PROPERTY, 0, &body).await? else {
            return Ok(None);
        };
        let length = word(&answer, 16)? as usize * usize::from(answer[1] / 8);
        let value = answer[32..].get(..length);
        Ok(Some(value.ok_or(io::ErrorKind::InvalidData)?.to_vec()))
    }

    /// From the server, which asked Linux. What a window says of itself is another number inside a
    /// container, and can be that of a program that has nothing to do with it.
    async fn process(&mut self, window: u32) -> io::Result<Option<u32>> {
        let Some(extension) = self.resources else {
            return Ok(None);
        };
        let body = words(&[1, window, LOCAL_CLIENT_PID]);
        let answer = self.ask(extension, QUERY_CLIENT_IDS, &body).await?;
        // How many answers. Each has the client, the kind, its length and the number itself, which
        // is 0 for a process that Linux does not show to the server.
        let answer = answer.filter(|a| word(a, 8).is_ok_and(|count| count > 0));
        let pid = answer.and_then(|answer| word(&answer, 44).ok());
        Ok(pid.filter(|pid| *pid != 0))
    }

    /// Of the window in front, if it has none. `None`: nothing is waited for any more.
    async fn wait_for_class(&mut self, nameless: Option<u32>) -> io::Result<()> {
        if self.nameless == nameless {
            return Ok(());
        }
        if let Some(before) = self.nameless {
            self.tell_changes(before, false).await?;
        }
        self.nameless = nameless;
        if let Some(window) = nameless {
            self.tell_changes(window, true).await?;
            // It may have got one before the server knew that we want to hear of it.
            self.changed = true;
        }
        Ok(())
    }

    async fn tell_changes(&mut self, window: u32, on: bool) -> io::Result<()> {
        let events = if on { PROPERTY_CHANGE } else { 0 };
        let body = words(&[window, EVENT_MASK, events]);
        self.send(CHANGE_WINDOW_ATTRIBUTES, 0, &body).await
    }
}

/// Filled up to whole words.
fn padded(bytes: &[u8]) -> Vec<u8> {
    let mut bytes = bytes.to_vec();
    bytes.resize(bytes.len().next_multiple_of(4), 0);
    bytes
}

fn words(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_ne_bytes()).collect()
}

fn named(name: &str) -> Vec<u8> {
    [&(name.len() as u16).to_ne_bytes(), &[0; 2], name.as_bytes()].concat()
}

fn half(bytes: &[u8], at: usize) -> io::Result<u16> {
    let half = bytes.get(at..).and_then(|rest| rest.first_chunk());
    Ok(u16::from_ne_bytes(*half.ok_or(io::ErrorKind::InvalidData)?))
}

fn word(bytes: &[u8], at: usize) -> io::Result<u32> {
    let word = bytes.get(at..).and_then(|rest| rest.first_chunk());
    Ok(u32::from_ne_bytes(*word.ok_or(io::ErrorKind::InvalidData)?))
}

/// The encoding of `WM_CLASS`. KWin takes it for that too, whatever a program writes there.
fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| char::from(*byte)).collect()
}

/// `:0`, or `:0.0` with the number of a screen.
fn number(display: &str) -> Option<u32> {
    let (host, number) = display.rsplit_once(':')?;
    let number = number.split('.').next()?;
    number.parse().ok().filter(|_| ["", "unix"].contains(&host))
}

/// The key to the server of this number, in a file as libXau describes it (`Xau.h`, `AuFileName.c`,
/// `AuRead.c`): the kind of address, then address, number, kind of key and key, each after its length.
fn cookie<'a>(file: &'a [u8], host: &str, number: &str) -> Option<&'a [u8]> {
    const LOCAL: u16 = 256;
    const ANY: u16 = 65535;
    let mut rest = file;
    while let Some((family, after)) = rest.split_first_chunk() {
        let mut fields = [&[][..]; 4];
        rest = after;
        for field in &mut fields {
            let (length, after) = rest.split_first_chunk()?;
            let length = u16::from_be_bytes(*length).into();
            (*field, rest) = after.split_at_checked(length)?;
        }
        let [address, display, kind, key] = fields;
        let is_here = match u16::from_be_bytes(*family) {
            LOCAL => address == host.as_bytes(),
            family => family == ANY,
        };
        if is_here && kind == COOKIE && (display.is_empty() || display == number.as_bytes()) {
            return Some(key);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratonera_fakes::x11::{Computer, ROOT, serve};
    use std::io::Write;
    use std::os::unix::net::UnixListener;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::{Arc, Mutex, mpsc};

    /// Never waited for, unless something is wrong.
    const LONG: Duration = Duration::from_secs(20);

    /// A display with our side running, and what that has said.
    struct Display {
        folder: PathBuf,
        listener: Option<UnixListener>,
        computer: Arc<Mutex<Computer>>,
        said: mpsc::Receiver<Focus>,
    }

    impl Display {
        /// The server does not answer before `serve`.
        fn new(patience: Duration) -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let name = format!("ratonera-x11-{}-{n}", std::process::id());
            let folder = std::env::temp_dir().join(name);
            fs::create_dir_all(folder.join("applications")).unwrap();
            let socket = folder.join("X7");
            let listener = UnixListener::bind(&socket).unwrap();
            fs::write(folder.join("keys"), key(ANY, b"", b"7", b"secret")).unwrap();
            let source = X11 {
                socket,
                authority: folder.join("keys"),
                data: vec![folder.join("none"), folder.clone()],
                patience,
            };
            let (says, said) = mpsc::channel();
            let tell = move |focus| drop(says.send(focus));
            std::thread::spawn(|| {
                let mut runtime = tokio::runtime::Builder::new_current_thread();
                let runtime = runtime.enable_all().build().unwrap();
                runtime.block_on(source.run(tell));
            });
            let mut computer = Computer {
                extensions: vec!["BIG-REQUESTS", "X-Resource"],
                ..Computer::default()
            };
            computer.window_manager();
            Display {
                folder,
                listener: Some(listener),
                computer: Arc::new(Mutex::new(computer)),
                said,
            }
        }

        fn serve(&mut self) {
            let listener = self.listener.take().unwrap();
            let computer = self.computer.clone();
            std::thread::spawn(move || serve(&listener, &computer));
        }

        /// With this in place before anybody asks.
        fn with(prepare: impl FnOnce(&mut Computer)) -> Self {
            let mut display = Self::new(LONG);
            prepare(&mut display.computer.lock().unwrap());
            display.serve();
            display
        }

        fn now(&self, change: impl FnOnce(&mut Computer)) {
            change(&mut self.computer.lock().unwrap());
        }

        fn until(&self, what: &str, is_it: impl Fn(&Computer) -> bool) {
            let start = std::time::Instant::now();
            while !is_it(&self.computer.lock().unwrap()) {
                assert!(start.elapsed() < LONG, "waited in vain: {what}");
                std::thread::yield_now();
            }
        }

        /// The next word, and no other before it.
        fn says(&self, focus: Focus) {
            assert_eq!(self.said.recv_timeout(LONG), Ok(focus));
        }

        fn front(&self, class: &str, desktop_file: &str, pid: Option<u32>) {
            self.says(Focus::Works);
            self.says(Focus::Front(Some(Window {
                class: class.into(),
                desktop_file: desktop_file.into(),
                pid,
            })));
        }

        fn nobody(&self) {
            self.says(Focus::Works);
            self.says(Focus::Front(None));
        }

        /// Our side has given up, and says nothing more.
        fn ends(&self) {
            self.ends_with(Focus::NotHere);
        }

        fn ends_with(&self, focus: Focus) {
            self.says(focus);
            let after = self.said.recv_timeout(LONG);
            assert_eq!(after, Err(mpsc::RecvTimeoutError::Disconnected));
        }
    }

    impl Drop for Display {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.folder);
        }
    }

    const ANY: u16 = 65535;

    fn key(family: u16, address: &[u8], number: &[u8], key: &[u8]) -> Vec<u8> {
        let mut entry = family.to_be_bytes().to_vec();
        for field in [address, number, COOKIE, key] {
            entry.extend((field.len() as u16).to_be_bytes());
            entry.extend(field);
        }
        entry
    }

    const GAME: u32 = 0x40_0001;
    const MAIL: u32 = 0x60_0001;

    #[test]
    fn follows_the_window_in_front() {
        let display = Display::with(|c| {
            c.cookie = b"secret".to_vec();
            c.change(GAME, "WM_CLASS", b"steam_app_5\0steam_app_5\0");
            c.pids.insert(GAME, 77);
            c.change(MAIL, "WM_CLASS", b"navigator\0Mail\0");
            c.front(GAME);
        });
        display.front("steam_app_5", "", Some(77));
        // None of this is news. If it were, it would be said before the next one.
        display.now(|c| {
            c.change(GAME, "WM_NAME", b"private");
            c.change(ROOT, "_NET_CLIENT_LIST", &words(&[GAME, MAIL]));
            c.front(GAME);
            c.front(0);
        });
        display.nobody();
        display.now(|c| c.front(MAIL));
        display.front("Mail", "", None);
        let heard = display.computer.lock().unwrap().heard.clone();
        assert_eq!(heard, [ROOT]);
        // The server ends with the session.
        display.now(|c| {
            let client = c.client.take().unwrap();
            client.shutdown(std::net::Shutdown::Both).unwrap();
        });
        display.ends_with(Focus::Ended);
    }

    /// As KWin finds them, so that a profile made there works here too.
    #[test]
    fn the_desktop_file_of_a_window() {
        let display = Display::with(|c| {
            c.change(1, "WM_CLASS", b"dolphin\0dolphin\0");
            c.change(1, "_GTK_APPLICATION_ID", b"second");
            c.change(1, "_KDE_NET_WM_DESKTOP_FILE", b"org.kde.dolphin");
            c.change(2, "WM_CLASS", b"gedit\0Gedit\0");
            c.change(2, "_GTK_APPLICATION_ID", b"org.gnome.gedit");
            c.change(3, "WM_CLASS", b"spotify\0Spotify\0");
            // One name for both, and not in UTF-8.
            c.change(4, "WM_CLASS", b"caf\xe9");
            c.change(5, "WM_CLASS", b"crx_abc\0Chromium\0");
        });
        let file = |name: &str, text: &str| {
            fs::write(display.folder.join("applications").join(name), text).unwrap();
        };
        file(
            "com.spotify.Client.desktop",
            "[Desktop Entry]\nStartupWMClass = Spotify\n",
        );
        file("z.desktop", "[Desktop Entry]\nStartupWMClass=spotify\n");
        file(
            "a.desktop",
            "[Desktop Entry]\nName=a\n[Desktop Action x]\nStartupWMClass=spotify\n",
        );
        file("a.txt", "StartupWMClass=spotify\n");
        file(
            "chrome-abc.desktop",
            "#!/usr/bin/env xdg-open\n\n[Desktop Entry]\nName=App\nStartupWMClass=crx_abc\n",
        );
        display.nobody();
        for (window, class, desktop_file) in [
            (1, "dolphin", "org.kde.dolphin"),
            (2, "Gedit", "org.gnome.gedit"),
            (3, "Spotify", "com.spotify.Client"),
            (4, "café", ""),
            (5, "Chromium", "chrome-abc"),
        ] {
            display.now(|c| c.front(window));
            display.front(class, desktop_file, None);
        }
    }

    #[test]
    fn a_window_without_a_class() {
        let display = Display::with(|c| {
            c.change(GAME, "WM_NAME", b"private");
            c.pids.insert(GAME, 77);
            c.change(MAIL, "WM_CLASS", b"mail\0Mail\0");
            c.front(GAME);
        });
        display.front("", "", Some(77));
        // It gets one later.
        display.now(|c| c.change(GAME, "WM_CLASS", b"game\0Game\0"));
        display.front("Game", "", Some(77));
        display.now(|c| c.front(MAIL));
        display.front("Mail", "", None);
        // From then on nobody listens to it.
        assert_eq!(display.computer.lock().unwrap().heard, [ROOT]);
        // Nor after no window is in front, and after the window manager is gone.
        for leave in [(|c| c.front(0)) as fn(&mut Computer), |c| {
            c.change(ROOT, "_NET_SUPPORTED", &[])
        }] {
            display.now(|c| {
                c.windows.get_mut(&GAME).unwrap().remove(&67);
                c.window_manager();
                c.front(GAME);
            });
            while display.said.recv_timeout(LONG).unwrap() != nameless(Some(77)) {}
            display.now(leave);
            display.until("nobody hears it", |c| c.heard == [ROOT]);
        }
    }

    fn nameless(pid: Option<u32>) -> Focus {
        Focus::Front(Some(Window {
            class: String::new(),
            desktop_file: String::new(),
            pid,
        }))
    }

    #[test]
    fn a_class_at_the_last_moment() {
        let display = Display::with(|c| {
            c.change(GAME, "WM_NAME", b"private");
            c.change(MAIL, "WM_NAME", b"private");
            c.change(1, "WM_CLASS", b"last\0Last\0");
            c.pids.extend([(GAME, 0), (1, 5)]);
            c.late = Some(b"game\0Game\0");
            c.front(GAME);
        });
        display.front("", "", None);
        display.front("Game", "", None);
        display.now(|c| c.front(MAIL));
        display.front("", "", None);
        // It is asked a second time, in case it has got a class meanwhile.
        display.until("both are over", |c| {
            c.asked.iter().filter(|window| **window == MAIL).count() == 2
        });
        // It is gone, so the server refuses that we stop listening to it. That is no answer to
        // what we ask next.
        display.now(|c| {
            c.windows.remove(&MAIL);
            c.front(1);
        });
        display.front("Last", "", Some(5));
    }

    #[test]
    fn a_window_that_vanishes_while_it_is_asked() {
        let display = Display::with(|c| {
            c.change(GAME, "WM_CLASS", b"game\0Game\0");
            c.change(MAIL, "WM_CLASS", b"mail\0Mail\0");
            c.surprise = Some((GAME, MAIL));
            c.front(GAME);
        });
        display.nobody();
        // The change came before the answer, and is not lost.
        display.front("Mail", "", None);
        // One that nobody follows.
        display.now(|c| c.front(GAME));
        display.nobody();
    }

    #[test]
    fn the_window_manager_starts_later() {
        let display = Display::with(|c| {
            c.windows.clear();
            c.change(ROOT, "_NET_SUPPORTED", &[]);
            c.extensions.clear();
            c.change(MAIL, "WM_CLASS", b"mail\0Mail\0");
            c.pids.insert(MAIL, 5);
        });
        display.says(Focus::NotHere);
        display.now(Computer::window_manager);
        display.nobody();
        // This server does not know which process it is.
        display.now(|c| c.front(MAIL));
        display.front("Mail", "", None);
    }

    /// There KWin or the compositor itself tells more.
    #[test]
    fn silent_inside_wayland() {
        let display = Display::with(|c| {
            c.extensions.push("XWAYLAND");
            c.change(GAME, "WM_CLASS", b"game\0Game\0");
            c.front(GAME);
        });
        display.ends();
    }

    #[test]
    fn not_allowed_to_connect() {
        Display::with(|c| c.cookie = b"another".to_vec()).ends();
    }

    #[test]
    fn a_server_that_hangs() {
        let mut display = Display::new(Duration::ZERO);
        display.says(Focus::NotHere);
        // It goes on.
        display.serve();
        display.nobody();
    }

    #[test]
    fn rubbish_ends_it() {
        let too_long = [&[1, 0, 1, 0][..], &words(&[u32::MAX, 0, 0, 0, 0, 0, 0])].concat();
        for bytes in [&[0xFF; 4096][..], &[1; 64], &[0; 8], &too_long] {
            let mut display = Display::new(LONG);
            let (mut client, _) = display.listener.take().unwrap().accept().unwrap();
            // Our side may have gone before all of it was written.
            let _ = client.write_all(bytes);
            drop(client);
            display.ends();
        }
        let display = Display::with(|_| {});
        display.nobody();
        display.now(|c| c.write(&too_long));
        display.ends();
    }

    #[test]
    fn the_key_to_a_server() {
        const LOCAL: u16 = 256;
        let file = [
            key(0, &[192, 168, 0, 1], b"0", b"far away"),
            key(LOCAL, b"other", b"0", b"other"),
            key(LOCAL, b"here", b"1", b"one"),
            key(LOCAL, b"here", b"0", b"zero"),
            key(ANY, b"", b"", b"any"),
        ]
        .concat();
        assert_eq!(cookie(&file, "here", "0"), Some(&b"zero"[..]));
        assert_eq!(cookie(&file, "here", "1"), Some(&b"one"[..]));
        assert_eq!(cookie(&file, "renamed", "0"), Some(&b"any"[..]));
        for length in 0..file.len() {
            assert_ne!(cookie(&file[..length], "x", "0"), Some(&b"any"[..]));
        }
        let another_kind = { file.iter() }.map(|b| if *b == b'M' { b'X' } else { *b });
        assert_eq!(cookie(&another_kind.collect::<Vec<_>>(), "here", "0"), None);
    }

    #[test]
    fn the_name_of_a_display() {
        for (name, is) in [
            (":0", Some(0)),
            (":12.1", Some(12)),
            ("unix:3", Some(3)),
            // Another computer, and nonsense.
            ("localhost:10.0", None),
            (":", None),
            ("0", None),
            (":../x", None),
        ] {
            assert_eq!(number(name), is, "{name}");
        }
    }
}
