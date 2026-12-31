//! Finds the mice that the generic path may take, and notices when devices come and go. Decides from
//! what the kernel says about each input node in sysfs, so no keyboard is ever opened.
use crate::{REL_X, REL_Y, SourceInfo};
use ratonera_model::{BTN_LEFT, Bus, DeviceSpec, MouseId};
use rustix::fs::inotify;
use rustix::io::Errno;
use std::collections::BTreeSet;
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd, RawFd};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::{fs, io};

/// `ABS_VOLUME` up to before `ABS_MT_SLOT`: not positions, and mice do declare them (a G502 X PLUS has the
/// first). The virtual mouse does not offer them, so the kernel drops their events.
/// Source: `linux/input-event-codes.h`.
const HARMLESS_AXES: std::ops::Range<u16> = 0x20..0x2f;

/// Source: `linux/input-event-codes.h`.
const INPUT_PROP_DIRECT: u16 = 1;

/// An input node as sysfs describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    /// Where it hangs, starting with `/devices/`. Different for each device, also for two of the
    /// same model, and for the same one after plugging it in again.
    pub place: String,
    pub name: String,
    pub bus: u16,
    pub vendor: u16,
    pub product: u16,
    pub keys: BTreeSet<u16>,
    pub relative: BTreeSet<u16>,
    pub absolute: BTreeSet<u16>,
    /// It is touched where one looks, like a screen.
    pub is_direct: bool,
}

/// Why the generic path leaves a node alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NotForUs {
    #[error("it is not a mouse")]
    NotAMouse,
    /// It reports positions, which our virtual mouse could not pass on.
    #[error("it reports positions, like a tablet")]
    Absolute,
    /// Ours or of another program.
    #[error("it is not a real device")]
    Virtual,
    #[error("it is not connected by USB or Bluetooth")]
    UnknownBus,
}

impl Node {
    /// `sys` is `/sys`, and `event` a name like `event5`.
    pub fn read(sys: &Path, event: &str) -> io::Result<Node> {
        let link = sys.join("class/input").join(event);
        let place = fs::canonicalize(&link)?;
        let place = place
            .strip_prefix(fs::canonicalize(sys)?)
            .map_err(io::Error::other)?;
        let text = |file: &str| -> io::Result<String> {
            let bytes = fs::read(link.join("device").join(file))?;
            Ok(String::from_utf8_lossy(&bytes).trim().to_owned())
        };
        let number = |file: &str| hex(&text(file)?);
        let bits = |file: &str| -> io::Result<BTreeSet<u16>> { bitmap(&text(file)?) };
        // Not worth losing a mouse for.
        let properties = bits("properties").unwrap_or_default();
        Ok(Node {
            place: format!("/{}", place.display()),
            name: text("name")?,
            bus: number("id/bustype")?,
            vendor: number("id/vendor")?,
            product: number("id/product")?,
            keys: bits("capabilities/key")?,
            relative: bits("capabilities/rel")?,
            absolute: bits("capabilities/abs")?,
            is_direct: properties.contains(&INPUT_PROP_DIRECT),
        })
    }

    /// Also for a mouse that is a keyboard too: see `Found::needs_consent`.
    pub fn mouse(&self) -> Result<SourceInfo, NotForUs> {
        let bus = Bus::from_linux(self.bus);
        if self.is_virtual(bus) {
            return Err(NotForUs::Virtual);
        }
        let moves = [REL_X, REL_Y].iter().all(|a| self.relative.contains(a));
        if !moves || !self.keys.contains(&BTN_LEFT) {
            return Err(NotForUs::NotAMouse);
        }
        if !self.absolute.iter().all(|a| HARMLESS_AXES.contains(a)) {
            return Err(NotForUs::Absolute);
        }
        let bus = bus.ok_or(NotForUs::UnknownBus)?;
        let receiver = self.receiver();
        Ok(SourceInfo {
            id: MouseId {
                bus,
                vendor: self.vendor,
                product: receiver.unwrap_or(self.product),
                child: receiver.map(|_| self.product),
            },
            name: self.name.clone(),
            keys: self.keys.clone(),
            axes: self.relative.clone(),
        })
    }

    /// A real touchpad, on any bus: laptops have theirs on I2C or PS/2. The desktop goes by the same
    /// signs: `test_pointers` in `src/udev/udev-builtin-input_id.c` of systemd.
    pub fn is_touchpad(&self) -> bool {
        const ABS_X: u16 = 0;
        const ABS_Y: u16 = 1;
        const BTN_TOOL_PEN: u16 = 0x140;
        const BTN_TOOL_FINGER: u16 = 0x145;
        !self.is_virtual(Bus::from_linux(self.bus))
            && [ABS_X, ABS_Y].iter().all(|a| self.absolute.contains(a))
            && self.keys.contains(&BTN_TOOL_FINGER)
            && !self.keys.contains(&BTN_TOOL_PEN)
            && !self.is_direct
    }

    /// Many touchpads have a second node that says it is a mouse. Nobody holds such a mouse.
    pub fn belongs_to_a_touchpad(&self, all: &[(PathBuf, Node)]) -> bool {
        let device = self.hid_device();
        let is_one =
            |(_, node): &(PathBuf, Node)| node.is_touchpad() && node.hid_device() == device;
        device.is_some() && all.iter().any(is_one)
    }

    /// `place` up to the HID device.
    fn hid_device(&self) -> Option<String> {
        let parts: Vec<_> = self.place.split('/').collect();
        let own = parts.iter().rposition(|part| hid_product(part).is_some())?;
        Some(parts[..=own].join("/"))
    }

    /// uinput devices hang directly from `virtual/input`. Bluetooth Low Energy mice are virtual
    /// too, because the Bluetooth service makes them through uhid; whether another program made
    /// one there cannot be told. [assumption: uhid path from knowledge of BlueZ, not seen here]
    fn is_virtual(&self, bus: Option<Bus>) -> bool {
        let bluetooth = bus == Some(Bus::Bluetooth) && self.place.contains("/virtual/misc/uhid/");
        self.place.starts_with("/devices/virtual/") && !bluetooth
    }

    /// Product id of the receiver, for a mouse behind one that serves several. The kernel then
    /// shows one HID device directly inside another, as for our G502:
    /// `.../0003:046D:C547.0003/0003:046D:4099.0004/input/input12/event5`
    fn receiver(&self) -> Option<u16> {
        let parts: Vec<_> = self.place.split('/').map(hid_product).collect();
        let own = parts.iter().rposition(Option::is_some)?;
        parts[own.checked_sub(1)?]
    }
}

/// The product in the name of a HID device, `bus:vendor:product.instance`.
fn hid_product(part: &str) -> Option<u16> {
    let mut ids = part.split_once('.')?.0.split(':');
    let (_bus, _vendor, product) = (hex(ids.next()?).ok()?, hex(ids.next()?).ok()?, ids.next()?);
    ids.next().is_none().then(|| hex(product).ok()).flatten()
}

fn hex(text: &str) -> io::Result<u16> {
    u16::from_str_radix(text, 16).map_err(io::Error::other)
}

/// Words of the size of a `long`, highest first, as `input_print_bitmap` in the kernel's
/// `drivers/input/input.c` writes them. Fails on a code that no event could carry.
fn bitmap(text: &str) -> io::Result<BTreeSet<u16>> {
    let mut set = BTreeSet::new();
    let mut code = 0_usize;
    for word in text.split_whitespace().rev() {
        let word = usize::from_str_radix(word, 16).map_err(io::Error::other)?;
        for bit in 0..usize::BITS {
            if word >> bit & 1 == 1 {
                set.insert(u16::try_from(code).map_err(io::Error::other)?);
            }
            code += 1;
        }
    }
    Ok(set)
}

/// A mouse for the generic path. Two of the same model differ in `place`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub place: String,
    /// The node to open, like `/dev/input/event5`.
    pub node: PathBuf,
    pub info: SourceInfo,
    /// It has the keys of a keyboard too, and no device file says that it is a mouse all the same.
    /// It cannot be opened like this. Whoever asked the person, and got a yes, clears it
    /// (agents/input.md).
    pub needs_consent: bool,
}

impl Found {
    /// `path` is the node to open. `None` when the generic path must leave it alone.
    pub fn new(path: PathBuf, node: &Node, specs: &[DeviceSpec]) -> Option<Self> {
        let info = node.mouse().ok()?;
        let is_known = specs.iter().any(|s| s.matches.accepts(&info.id));
        Some(Found {
            place: node.place.clone(),
            node: path,
            needs_consent: !info.keyboard_keys().is_empty() && !is_known,
            info,
        })
    }
}

/// Every input node there is, by the path to open it. `sys` is `/sys` and `dev` is `/dev/input`.
/// Opens none of them.
pub fn nodes(sys: &Path, dev: &Path) -> io::Result<Vec<(PathBuf, Node)>> {
    let mut nodes = vec![];
    for entry in fs::read_dir(dev)? {
        let name = entry?.file_name();
        let Some(name) = name.to_str().filter(|n| n.starts_with("event")) else {
            continue;
        };
        // It may disappear while we look, and one strange device must not hide the others.
        if let Ok(node) = Node::read(sys, name) {
            nodes.push((dev.join(name), node));
        }
    }
    Ok(nodes)
}

/// Notices when devices come and go, and when the permission to use one arrives, which is a moment
/// after its node. The same for the person's device files. Only looks at names. Wait until it is
/// readable. Clones are the same.
#[derive(Clone)]
pub struct Watch(Arc<OwnedFd>);

impl Watch {
    /// `folders`: `/dev`, for the nodes that belong to no input device, and `/dev/input`.
    pub fn new(folders: &[&Path]) -> io::Result<Self> {
        use inotify::{CreateFlags, WatchFlags};
        let watch = inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC)?;
        let flags = WatchFlags::CREATE | WatchFlags::DELETE | WatchFlags::ATTRIB;
        for folder in folders {
            inotify::add_watch(&watch, *folder, flags)?;
        }
        Ok(Watch(Arc::new(watch)))
    }

    /// And when a file whose name ends with `.toml` was written in this folder, or comes or goes. If
    /// the folder is not there: when it is made, if at least the one around it is there. Then call
    /// this again.
    pub fn also_files(&self, folder: &Path) -> io::Result<()> {
        use inotify::WatchFlags as On;
        let flags = On::CREATE | On::DELETE | On::MOVE | On::CLOSE_WRITE;
        let watched = inotify::add_watch(&*self.0, folder, flags | On::ONLYDIR);
        if let (Err(Errno::NOENT), Some(around)) = (watched, folder.parent()) {
            inotify::add_watch(&*self.0, around, On::CREATE | On::ONLYDIR)?;
            return Ok(());
        }
        Ok(watched.map(drop)?)
    }

    /// Whether anything did since the last time that can matter for a mouse. Never waits.
    pub fn happened(&self) -> io::Result<bool> {
        let mut buffer = [MaybeUninit::uninit(); 4096];
        let mut events = inotify::Reader::new(&*self.0, &mut buffer);
        let mut happened = false;
        loop {
            match events.next() {
                Ok(event) => {
                    let name = event.file_name().unwrap_or_default().to_bytes();
                    let is_node = |start: &str| name.starts_with(start.as_bytes());
                    // Without a name: so much happened that Linux has dropped some of it.
                    let is_folder = event.events().contains(inotify::ReadFlags::ISDIR);
                    happened |= name.is_empty()
                        || (is_folder && name == b"devices")
                        || ["event", "hidraw", "uinput"].iter().any(|n| is_node(n))
                        || (name.ends_with(b".toml") && !is_node("."));
                }
                Err(Errno::INTR) => {}
                Err(Errno::AGAIN) => return Ok(happened),
                Err(e) => return Err(e.into()),
            }
        }
    }
}

impl AsFd for Watch {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}

/// For tokio, which asks for it like this.
impl AsRawFd for Watch {
    fn as_raw_fd(&self) -> RawFd {
        self.0.as_raw_fd()
    }
}
