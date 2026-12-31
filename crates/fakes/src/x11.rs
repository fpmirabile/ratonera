//! A made-up X server with a window manager. It shares no code with the program that asks it, and has
//! the same sources: see `desktop/x11.rs` of the service.
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::Mutex;

const CHANGE_WINDOW_ATTRIBUTES: u8 = 2;
const INTERN_ATOM: u8 = 16;
const GET_PROPERTY: u8 = 20;
const QUERY_EXTENSION: u8 = 98;
const QUERY_CLIENT_IDS: u8 = 4;
const ERROR: u8 = 0;
const REPLY: u8 = 1;
const PROPERTY_NOTIFY: u8 = 28;
const EVENT_MASK: u32 = 0x800;
const PROPERTY_CHANGE: u32 = 0x40_0000;
const LOCAL_CLIENT_PID: u32 = 2;
const WM_CLASS: u32 = 67;
const COOKIE: &[u8] = b"MIT-MAGIC-COOKIE-1";

pub const ROOT: u32 = 0x123;
const FIRST_ATOM: u32 = 300;
const FIRST_EXTENSION: u8 = 130;

/// What a made-up X server has, and the window manager and the programs on it.
#[derive(Default)]
pub struct Computer {
    /// Those that have to be known. Without any, everybody may come in.
    pub cookie: Vec<u8>,
    pub extensions: Vec<&'static str>,
    pub atoms: Vec<String>,
    /// For each window, by the number of the name.
    pub windows: BTreeMap<u32, BTreeMap<u32, Vec<u8>>>,
    pub pids: BTreeMap<u32, u32>,
    /// The windows whose process somebody wanted to know, the last thing that is asked about one.
    pub asked: Vec<u32>,
    /// Whose changes are told.
    pub heard: Vec<u32>,
    /// When this window is asked for its class, another one comes to the front first.
    pub surprise: Option<(u32, u32)>,
    /// The window without one that gets this class just before we listen to it.
    pub late: Option<&'static [u8]>,
    pub client: Option<UnixStream>,
}

impl Computer {
    pub fn atom(&mut self, name: &str) -> u32 {
        if name == "WM_CLASS" {
            return WM_CLASS;
        }
        let place = self.atoms.iter().position(|atom| atom == name);
        let place = place.unwrap_or_else(|| {
            self.atoms.push(name.into());
            self.atoms.len() - 1
        });
        FIRST_ATOM + place as u32
    }

    pub fn change(&mut self, window: u32, name: &str, value: &[u8]) {
        let atom = self.atom(name);
        let properties = self.windows.entry(window).or_default();
        properties.insert(atom, value.to_vec());
        if self.heard.contains(&window) {
            let mut event = vec![PROPERTY_NOTIFY, 0, 0, 0];
            event.extend(words(&[window, atom, 0, 0, 0, 0, 0]));
            self.write(&event);
        }
    }

    pub fn front(&mut self, window: u32) {
        self.change(ROOT, "_NET_ACTIVE_WINDOW", &words(&[window]));
    }

    pub fn window_manager(&mut self) {
        let atoms = ["_NET_WM_NAME", "_NET_ACTIVE_WINDOW"].map(|name| self.atom(name));
        self.change(ROOT, "_NET_SUPPORTED", &words(&atoms));
    }

    pub fn write(&mut self, bytes: &[u8]) {
        // It may be gone already.
        let _ = self.client.as_ref().unwrap().write_all(bytes);
    }

    /// The first 32 bytes, and those that follow. `None`: an error.
    fn answer(&mut self, request: u8, detail: u8, body: &[u8]) -> Option<Vec<u8>> {
        let at = |place| word(body, place).unwrap();
        let name = || {
            let length = half(body, 0).unwrap().into();
            String::from_utf8(body[4..][..length].to_vec()).unwrap()
        };
        let mut answer = vec![0; 32];
        answer[0] = REPLY;
        let mut put = |place: usize, number: u32| {
            answer[place..place + 4].copy_from_slice(&number.to_ne_bytes());
        };
        match request {
            INTERN_ATOM => put(8, self.atom(&name())),
            QUERY_EXTENSION => {
                let name = name();
                if let Some(place) = self.extensions.iter().position(|e| *e == name) {
                    answer[8..10].copy_from_slice(&[1, FIRST_EXTENSION + place as u8]);
                }
            }
            GET_PROPERTY => {
                let (window, atom) = (at(0), at(4));
                if atom == WM_CLASS && self.surprise.is_some_and(|(at, _)| at == window) {
                    let (_, other) = self.surprise.take().unwrap();
                    self.windows.remove(&window);
                    self.front(other);
                }
                let value = self.windows.get(&window)?.get(&atom);
                let value = value.cloned().unwrap_or_default();
                put(4, value.len().div_ceil(4) as u32);
                put(16, value.len() as u32);
                answer[1] = 8;
                answer.extend(padded(&value));
            }
            FIRST_EXTENSION.. => {
                assert_eq!(
                    (detail, at(0), at(8)),
                    (QUERY_CLIENT_IDS, 1, LOCAL_CLIENT_PID)
                );
                self.asked.push(at(4));
                if let Some(pid) = self.pids.get(&at(4)) {
                    put(4, 4);
                    put(8, 1);
                    answer.extend(words(&[at(4), LOCAL_CLIENT_PID, 4, *pid]));
                }
            }
            _ => panic!("request {request}"),
        }
        Some(answer)
    }

    fn request(&mut self, sequence: u16, head: [u8; 2], body: &[u8]) {
        let [request, detail] = head;
        if request == CHANGE_WINDOW_ATTRIBUTES {
            let [window, kind, events] = [0, 4, 8].map(|place| word(body, place).unwrap());
            assert_eq!(kind, EVENT_MASK);
            self.heard.retain(|heard| *heard != window);
            if self.windows.contains_key(&window) {
                if events == PROPERTY_CHANGE {
                    if let Some(class) = self.late.take_if(|_| window != ROOT) {
                        self.change(window, "WM_CLASS", class);
                    }
                    self.heard.push(window);
                }
                return;
            }
        }
        let answer = match request {
            CHANGE_WINDOW_ATTRIBUTES => None,
            _ => self.answer(request, detail, body),
        };
        let mut answer = answer.unwrap_or_else(|| vec![ERROR; 32]);
        answer[2..4].copy_from_slice(&sequence.to_ne_bytes());
        self.write(&answer);
    }
}

/// Lets one program in, and answers it until it goes.
pub fn serve(listener: &UnixListener, computer: &Mutex<Computer>) {
    let (mut client, _) = listener.accept().unwrap();
    let mut to = client.try_clone().unwrap();
    computer.lock().unwrap().client = Some(client.try_clone().unwrap());
    let mut read = |count: usize| {
        let mut bytes = vec![0; count];
        client.read_exact(&mut bytes).ok().map(|()| bytes)
    };
    let hello = read(12).unwrap();
    let mut text = |at| {
        let length = usize::from(half(&hello, at).unwrap());
        read(length.next_multiple_of(4)).unwrap()[..length].to_vec()
    };
    let (kind, key) = (text(6), text(8));
    let cookie = computer.lock().unwrap().cookie.clone();
    if !cookie.is_empty() && (kind != COOKIE || key != cookie) {
        let reason = b"Authorization required..";
        let head = [&[0, 22, 0, 0, 0, 0][..], &6u16.to_ne_bytes()].concat();
        return to.write_all(&[&head[..], reason].concat()).unwrap();
    }
    // Two formats, and a maker whose name does not fill its words.
    let maker = b"Nobody";
    let mut about = vec![0; 32];
    about[16..18].copy_from_slice(&(maker.len() as u16).to_ne_bytes());
    about[20..22].copy_from_slice(&[1, 2]);
    about.extend(padded(maker));
    about.extend([0xEE; 16]);
    about.extend(words(&[ROOT, 0, 0]));
    let length = (about.len() / 4) as u16;
    let head = [&[1, 0, 11, 0, 0, 0][..], &length.to_ne_bytes()].concat();
    to.write_all(&[head, about].concat()).unwrap();
    for sequence in 1.. {
        let Some(head) = read(4) else { return };
        let body = read(4 * usize::from(half(&head, 2).unwrap()) - 4).unwrap();
        let mut computer = computer.lock().unwrap();
        computer.request(sequence, [head[0], head[1]], &body);
    }
}

fn padded(bytes: &[u8]) -> Vec<u8> {
    let mut padded = bytes.to_vec();
    padded.resize(bytes.len().next_multiple_of(4), 0);
    padded
}

fn words(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_ne_bytes()).collect()
}

fn half(bytes: &[u8], at: usize) -> Option<u16> {
    let half = bytes.get(at..at + 2)?;
    Some(u16::from_ne_bytes(half.try_into().ok()?))
}

fn word(bytes: &[u8], at: usize) -> Option<u32> {
    let word = bytes.get(at..at + 4)?;
    Some(u32::from_ne_bytes(word.try_into().ok()?))
}
