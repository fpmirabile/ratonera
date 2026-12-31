//! The real computer: which mice are connected, what is missing to use them, and how to open them.
//! Everything but `LinuxAccess` only reads what the kernel says in `/sys` and `/proc`. The devices
//! themselves are opened by `Hidraw`, `ButtonsDown`, `EvdevSource` and `UinputOutput`, which all
//! refuse a real one unless the program was built with `ratonera_model::REAL_MICE`.
use crate::orders::Seen;
use crate::orders::touchpad::{Found as Touchpad, Model};
use crate::shell::{Mice, Reached};
use crate::{Access, Twins, battery};
use ratonera_input::find::{self, Found, Node, Watch};
use ratonera_input::linux::{ButtonsDown, EvdevSource, UinputOutput, waits};
use ratonera_input::{EventSource, Movement, PointerSettings, VirtualOutput};
use ratonera_ipc::Link;
use ratonera_model::clock::{Clock, SystemClock, Time};
use ratonera_model::wake::Wakeup;
use ratonera_model::{Bus, Capabilities, DeviceSpec, Mouse, MouseId, Path, device, printable};
use ratonera_proto::hidpp::discovery::{self, Seat};
use ratonera_proto::hidpp::hidraw::{AskLinux, Hidraw};
use ratonera_proto::hidpp::{HidppMouse, PressedButtons};
use ratonera_proto::{Error, NativeMouse, Result};
use std::collections::BTreeSet;
use std::env;
use std::os::fd::OwnedFd;
use std::path::{Path as FilePath, PathBuf};
use std::sync::Arc;

/// Where everything is. Tests have folders of their own.
#[derive(Debug, Clone)]
pub struct Folders {
    pub sys: PathBuf,
    pub dev: PathBuf,
    pub proc: PathBuf,
    /// What we still owe to a mouse, and results.
    pub state: PathBuf,
    /// The person's settings.
    pub config: PathBuf,
    /// Who uses which mouse now. Gone with the person's session.
    pub locks: PathBuf,
}

/// An absolute path in the environment. Others are to be ignored, says the specification of the
/// XDG folders.
pub(crate) fn folder(name: &str) -> Option<PathBuf> {
    let folder = env::var_os(name).map(PathBuf::from);
    folder.filter(|path| path.is_absolute())
}

impl Folders {
    /// `None` when the system does not say where the person's files belong.
    pub fn of_this_computer() -> Option<Self> {
        let ours = |name, usual| {
            let folder = folder(name).or_else(|| Some(folder("HOME")?.join(usual)));
            Some(folder?.join("ratonera"))
        };
        let state = ours("XDG_STATE_HOME", ".local/state")?;
        Some(Folders {
            sys: "/sys".into(),
            dev: "/dev".into(),
            proc: "/proc".into(),
            config: ours("XDG_CONFIG_HOME", ".config")?,
            locks: folder("XDG_RUNTIME_DIR")
                .map_or_else(|| state.join("locks"), |dir| dir.join("ratonera")),
            state,
        })
    }

    /// A made-up computer in one folder.
    pub fn below(root: &FilePath) -> Self {
        Folders {
            sys: root.join("sys"),
            dev: root.join("dev"),
            proc: root.join("proc"),
            state: root.join("state"),
            config: root.join("config"),
            locks: root.join("run"),
        }
    }
}

/// One mouse, as this moment of its connection shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct Connected {
    pub id: MouseId,
    pub name: String,
    pub spec: Option<DeviceSpec>,
    /// Different for every connection, also of the same mouse.
    pub place: String,
    /// The maker's own protocol: the node, and the device byte of the messages.
    pub hidpp: Option<(PathBuf, u8)>,
    pub input: Option<Found>,
    /// See `Seen::is_receiver`.
    pub is_receiver: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Scan {
    pub mice: Vec<Connected>,
    /// Products of receivers whose mice the kernel does not show.
    pub receivers: Vec<u16>,
    pub touchpads: Vec<Touchpad>,
}

/// Looks at what is connected. Opens nothing. `own` are the person's device files, which come before
/// ours.
pub fn scan(folders: &Folders, own: &[DeviceSpec]) -> Scan {
    // For the others our udev rule does not open the node of their maker's language, and there is
    // nothing to win.
    scan_for(folders, own, |spec| {
        spec.is_some_and(|s| s.family.is_some())
    })
}

/// The same for handing back what is owed to a mouse. Its device file may be gone by now, or say
/// something else, so every mouse that speaks its maker's language counts.
pub fn scan_to_hand_back(folders: &Folders) -> Scan {
    scan_for(folders, &[], |_| true)
}

fn scan_for(
    folders: &Folders,
    own: &[DeviceSpec],
    is_native: impl Fn(Option<&DeviceSpec>) -> bool,
) -> Scan {
    // Without this folder there are no input nodes to list.
    let nodes = find::nodes(&folders.sys, &folders.dev.join("input")).unwrap_or_default();
    let mut scan = Scan {
        touchpads: { nodes.iter() }
            .filter(|(_, node)| node.is_touchpad())
            .filter_map(|(path, node)| touchpad(path, node))
            .collect(),
        ..Scan::default()
    };
    let mut inputs: Vec<Found> = { nodes.iter() }
        .filter(|(_, node)| !node.belongs_to_a_touchpad(&nodes))
        .filter_map(|(path, node)| Found::new(path.clone(), node, device::builtin()))
        .collect();
    inputs.sort_by(|a, b| a.place.cmp(&b.place));
    let specs = || own.iter().chain(device::builtin());
    let spec = |id: &MouseId| specs().find(|s| s.matches.accepts(id)).cloned();
    let mut receivers = vec![];
    for candidate in discovery::scan(&folders.sys) {
        let (id, device) = match candidate.seat {
            Seat::Mouse { id, device } => (id, device),
            Seat::Receiver { product } => {
                scan.receivers.push(product);
                receivers.push(candidate.place);
                continue;
            }
        };
        let own = inputs
            .iter()
            .position(|i| is_below(&i.place, &candidate.place));
        let input = own.map(|at| inputs.remove(at));
        // Whatever else belongs to this mouse is not a mouse of its own.
        inputs.retain(|i| !is_below(&i.place, &candidate.place));
        let node = candidate.node.file_name().unwrap_or_default();
        let spec = spec(&id);
        scan.mice.push(Connected {
            id,
            name: name(spec.as_ref(), input.as_ref()),
            hidpp: is_native(spec.as_ref()).then(|| (folders.dev.join(node), device)),
            spec,
            place: candidate.place,
            input,
            is_receiver: device::is_receiver(&id),
        });
    }
    scan.mice.extend(inputs.into_iter().map(|input| Connected {
        id: input.info.id,
        name: name(spec(&input.info.id).as_ref(), Some(&input)),
        spec: spec(&input.info.id),
        place: input.place.clone(),
        hidpp: None,
        // One that is newer than our list of them is known to the kernel all the same.
        is_receiver: device::is_receiver(&input.info.id)
            || receivers.iter().any(|r| is_below(&input.place, r)),
        input: Some(input),
    }));
    scan
}

fn touchpad(path: &FilePath, node: &Node) -> Option<Touchpad> {
    Some(Touchpad {
        event: name_of(path)?,
        model: Model {
            vendor: node.vendor,
            product: node.product,
            name: node.name.clone(),
        },
    })
}

fn name(spec: Option<&DeviceSpec>, input: Option<&Found>) -> String {
    match (spec, input) {
        (Some(spec), _) => spec.name.clone(),
        (None, Some(input)) => printable(&input.info.name),
        (None, None) => "Logitech mouse".into(),
    }
}

fn is_below(place: &str, folder: &str) -> bool {
    let rest = place.strip_prefix(folder);
    rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

impl Connected {
    fn seen(&self, folders: &Folders) -> Seen {
        let input = self.input.as_ref();
        let native = self.hidpp.as_ref().map(|(node, _)| node.clone());
        // The native path does without the input node.
        let is_needed = |node: &PathBuf| native.is_none() || input.map(|i| &i.node) != Some(node);
        let mut missing = self.forbidden(folders);
        missing.retain(is_needed);
        // The question comes last: a yes is worth nothing without the permission.
        let link = if !missing.is_empty() {
            Link::NoPermission
        } else if input.is_some_and(|i| i.needs_consent) {
            Link::AsksFirst
        } else {
            Link::Connected
        };
        let mouse = match (&native, input) {
            (None, Some(input)) => input.info.mouse(self.spec.clone()),
            _ => Mouse {
                id: self.id,
                name: String::new(),
                spec: self.spec.clone(),
                capabilities: Capabilities::default(),
            },
        };
        let mouse = Mouse {
            name: self.name.clone(),
            ..mouse
        };
        Seen {
            place: self.place.clone(),
            nodes: native
                .into_iter()
                .chain(input.map(|i| i.node.clone()))
                .collect(),
            mouse,
            link,
            is_left_out: self.is_left_out(&missing),
            is_receiver: self.is_receiver,
            simulated: false,
        }
    }

    /// Whether the person needs the permission that our udev rule gives, by the names of the nodes.
    /// Only asks; opens nothing.
    pub fn forbidden(&self, folders: &Folders) -> Vec<PathBuf> {
        use rustix::fs::Access;
        let native = self.hidpp.iter().map(|(node, _)| node.clone());
        let input = self.input.iter().map(|input| input.node.clone());
        let uinput = folders.dev.join("uinput");
        { native.map(|node| (node, Access::READ_OK | Access::WRITE_OK)) }
            .chain(input.map(|node| (node, Access::READ_OK)))
            .chain([(uinput, Access::WRITE_OK)])
            .filter(|(node, how)| rustix::fs::access(node, *how).is_err())
            .map(|(node, _)| node)
            .collect()
    }

    /// Whether its input node is one of these because our udev rule leaves it out: udev takes the
    /// mouse for a whole keyboard, and no device file of ours says that it is a mouse all the same.
    /// One of the person's own changes nothing about the rule.
    /// Sources: packaging/udev/70-ratonera.rules, and `src/udev/udev-builtin-input_id.c` of
    /// systemd, where `ID_INPUT_KEYBOARD` means the keys 1 to 31.
    pub fn is_left_out(&self, forbidden: &[PathBuf]) -> bool {
        let input = self.input.as_ref();
        let input =
            input.filter(|i| device::find(&self.id).is_none() && forbidden.contains(&i.node));
        input.is_some_and(|i| (1..32).all(|key| i.info.keys.contains(&key)))
    }
}

/// Programs that talk to mice in the same way, by the names of their processes, and what people
/// call them. Two at once take each other's answers and undo each other's work.
/// [assumption: the names of the processes, except for Solaar's]
const RIVALS: &[(&str, &str)] = &[
    ("solaar", "Solaar"),
    ("openrgb", "OpenRGB"),
    ("gnexus", "G Nexus"),
    ("g-nexus", "G Nexus"),
    ("g13d", "G Nexus"),
    ("g13-gui", "G Nexus"),
    ("g13-lab", "G Nexus"),
    ("hidpp-lab", "G Nexus"),
    ("ratbagd", "Piper (ratbagd)"),
    ("piper", "Piper"),
    ("logid", "LogiOps (logid)"),
    ("openlogi", "OpenLogi"),
    ("g502-hub", "g502-hub"),
    ("input-remapper-service", "Input Remapper"),
    ("input-remapper-reader-service", "Input Remapper"),
    ("input-remapper-gtk", "Input Remapper"),
    ("hidra", "hidra"),
];

/// Those that are running now. `proc` is `/proc`.
pub fn rivals(proc: &FilePath) -> BTreeSet<&'static str> {
    let processes = std::fs::read_dir(proc).into_iter().flatten().flatten();
    processes
        .filter(|p| p.file_name().to_string_lossy().parse::<u32>().is_ok())
        .filter_map(|p| rival(&p.path()))
        .collect()
}

fn rival(process: &FilePath) -> Option<&'static str> {
    let name = |word: &str| {
        let name = FilePath::new(word.trim()).file_name()?.to_str()?;
        Some(name.trim_end_matches(".py").to_lowercase())
    };
    let line = std::fs::read(process.join("cmdline")).unwrap_or_default();
    let mut words = line.split(|byte| *byte == 0).map(String::from_utf8_lossy);
    let program = words.next().and_then(|word| name(&word));
    // For a program written in Python, its own name comes after that.
    let is_python = program.as_ref().is_some_and(|p| p.starts_with("python"));
    let script = words
        .find(|word| !word.starts_with('-'))
        .filter(|_| is_python);
    let script = script.and_then(|word| name(&word));
    // The kernel cuts this one after 15 letters.
    let comm = std::fs::read_to_string(process.join("comm")).unwrap_or_default();
    let names = [program, script, name(&comm)];
    let names: Vec<String> = names.into_iter().flatten().collect();
    let found = |(process, _): &&(&str, &str)| names.iter().any(|name| name == process);
    RIVALS.iter().find(found).map(|(_, name)| *name)
}

/// The mice of this computer.
pub struct LinuxMice {
    folders: Folders,
    own: Vec<DeviceSpec>,
    /// See `scan_to_hand_back`.
    hands_back: bool,
    clock: Arc<SystemClock>,
    /// As of the last look.
    mice: Vec<Connected>,
    touchpads: Vec<Touchpad>,
}

impl LinuxMice {
    pub fn new(folders: Folders) -> Self {
        LinuxMice {
            folders,
            own: vec![],
            hands_back: false,
            clock: Arc::new(SystemClock::start()),
            mice: vec![],
            touchpads: vec![],
        }
    }

    pub(crate) fn to_hand_back(folders: Folders) -> Self {
        LinuxMice {
            hands_back: true,
            ..LinuxMice::new(folders)
        }
    }

    pub(crate) fn access(&self, place: &str, wakeup: Arc<Wakeup>) -> Option<LinuxAccess> {
        let mouse = self.mice.iter().find(|m| m.place == place)?.clone();
        let (folders, clock) = (self.folders.clone(), self.clock.clone());
        Some(LinuxAccess::new(folders, mouse, clock, wakeup))
    }

    pub(crate) fn clock(&self) -> Arc<dyn Clock> {
        self.clock.clone()
    }
}

impl Mice for LinuxMice {
    fn own_files(&mut self, own: Vec<DeviceSpec>) {
        self.own = own;
    }

    fn look(&mut self) -> Vec<Seen> {
        let scan = match self.hands_back {
            true => scan_to_hand_back(&self.folders),
            false => scan(&self.folders, &self.own),
        };
        (self.mice, self.touchpads) = (scan.mice, scan.touchpads);
        self.mice.iter().map(|m| m.seen(&self.folders)).collect()
    }

    fn touchpads(&self) -> Vec<Touchpad> {
        self.touchpads.clone()
    }

    fn batteries(&self) -> Option<battery::Read> {
        let others = self.mice.iter().filter(|m| m.hidpp.is_none());
        let mice: Vec<_> = others
            .filter_map(|m| Some((m.place.clone(), m.input.as_ref()?.place.clone())))
            .collect();
        (!mice.is_empty()).then(|| battery::read(&self.folders, mice))
    }

    fn watch(&self) -> std::io::Result<Option<Watch>> {
        Watch::new(&[&self.folders.dev, &self.folders.dev.join("input")]).map(Some)
    }

    fn rivals(&self) -> Vec<String> {
        let names = rivals(&self.folders.proc).into_iter();
        names.map(str::to_owned).collect()
    }

    fn reach(
        &self,
        place: &str,
        with_keys: bool,
        wakeup: Arc<Wakeup>,
        twins: Twins,
    ) -> Option<Reached> {
        let mut access = self.access(place, wakeup)?;
        access.twins = twins;
        if let Some(input) = &mut access.mouse.input {
            input.needs_consent &= !with_keys;
        }
        Some((Box::new(access), self.clock()))
    }
}

/// A real mouse.
pub struct LinuxAccess {
    folders: Folders,
    mouse: Connected,
    clock: Arc<dyn Clock>,
    wakeup: Arc<Wakeup>,
    twins: Twins,
    /// Of the last `output`.
    virtual_mouse: Option<PathBuf>,
    /// See `ratonera_input::linux::waits`. Without it there is no `movement`.
    waits: Option<Arc<OwnedFd>>,
}

impl LinuxAccess {
    pub fn new(
        folders: Folders,
        mouse: Connected,
        clock: Arc<dyn Clock>,
        wakeup: Arc<Wakeup>,
    ) -> Self {
        LinuxAccess {
            folders,
            mouse,
            clock,
            wakeup,
            twins: Arc::new(|_, _| {}),
            virtual_mouse: None,
            waits: waits().ok(),
        }
    }

    /// `Access::native`, for whoever needs more than a `NativeMouse`.
    pub fn hidpp(&self, deadline: Time) -> Option<Result<HidppMouse>> {
        let (node, device) = self.mouse.hidpp.as_ref()?;
        Some(self.open_hidpp(node, *device, deadline))
    }

    fn open_hidpp(&self, node: &FilePath, device: u8, deadline: Time) -> Result<HidppMouse> {
        // The number of a node may pass to another device at any time. The place never does, so
        // the node is the right one if it belongs to the place before and after it is opened.
        self.still_there()?;
        let transport = Hidraw::open(
            node,
            device,
            &self.folders.locks,
            self.clock.clone(),
            self.wakeup.clone(),
            self.mouse.input.clone().map(ask_linux),
        )?;
        let transport = match &self.waits {
            Some(waits) => transport.also_waits_for(waits.clone()),
            None => transport,
        };
        self.still_there()?;
        HidppMouse::open(
            Box::new(transport),
            self.clock.clone(),
            self.mouse.id,
            device,
            // One that says nothing about its maker's protocol has not been measured, and is no
            // reason to write to it.
            { self.mouse.spec.clone() }.filter(|spec| spec.family.is_some()),
            self.folders.state.clone(),
            deadline,
        )
    }

    /// If the generic path may have it: not a node on which somebody types.
    fn input(&self) -> Option<&Found> {
        let input = self.mouse.input.as_ref().filter(|i| !i.needs_consent)?;
        let forbidden = self.mouse.forbidden(&self.folders);
        (!self.mouse.is_left_out(&forbidden)).then_some(input)
    }

    fn still_there(&self) -> Result<()> {
        let now = scan_to_hand_back(&self.folders).mice;
        let same = |m: &Connected| (&m.place, &m.hidpp) == (&self.mouse.place, &self.mouse.hidpp);
        if now.iter().any(same) {
            Ok(())
        } else {
            Err(Error::Gone)
        }
    }
}

/// `EVIOCGKEY`: see agents/input.md. The node is opened for the first question.
fn ask_linux(input: Found) -> AskLinux {
    let mut node: Option<ButtonsDown> = None;
    Box::new(move || {
        if node.is_none() {
            node = ButtonsDown::open(&input).ok();
        }
        let down = node.as_ref()?.now().ok();
        if down.is_none() {
            node = None;
        }
        down.map(|down| down.into_iter().collect::<PressedButtons>())
    })
}

impl Access for LinuxAccess {
    fn native(&mut self, deadline: Time) -> Option<Result<Box<dyn NativeMouse>>> {
        let opened = self.hidpp(deadline)?;
        Some(opened.map(|m| Box::new(m) as Box<dyn NativeMouse>))
    }

    fn generic(&mut self) -> Option<Mouse> {
        let input = self.input()?;
        Some(input.info.mouse(self.mouse.spec.clone()))
    }

    fn source(&mut self) -> ratonera_input::Result<Box<dyn EventSource>> {
        let input = self.input().ok_or(ratonera_input::Error::Gone)?;
        let source = EvdevSource::open(input, self.clock.clone(), self.wakeup.clone())?;
        Ok(Box::new(source))
    }

    fn output(&mut self, mouse: &Mouse) -> ratonera_input::Result<Box<dyn VirtualOutput>> {
        let path = mouse.capabilities.buttons.as_ref().map(|b| b.path);
        let (keys, axes) = match (path, &self.mouse.input) {
            (Some(Path::Generic), Some(input)) => {
                (input.info.keys.clone(), input.info.axes.clone())
            }
            _ => {
                let buttons = mouse.spec.iter().flat_map(|s| &s.buttons);
                // With those of its node, which are passed on while it scrolls.
                let mut keys: BTreeSet<u16> = buttons.filter_map(|b| b.code()).collect();
                keys.extend(self.input().iter().flat_map(|i| &i.info.keys));
                (keys, BTreeSet::new())
            }
        };
        let mut output = UinputOutput::create(&mouse.name, &keys, &axes)?;
        // Without its name the virtual mouse only lacks the settings of the desktop.
        self.virtual_mouse = output.mouse_node().ok();
        Ok(Box::new(output))
    }

    fn movement(&mut self) -> Option<Box<dyn Movement>> {
        let (clock, wakeup) = (self.clock.clone(), self.wakeup.clone());
        let waits = self.waits.clone()?;
        let node = EvdevSource::for_native_path(self.input()?, clock, wakeup, waits).ok()?;
        Some(Box::new(node))
    }

    fn pointer_settings(&mut self) -> Box<dyn PointerSettings> {
        let real = self.mouse.input.as_ref().map(|input| &input.node);
        Box::new(Copied {
            real: real.and_then(|node| name_of(node)),
            virtual_mouse: self.virtual_mouse.as_deref().and_then(name_of),
            twins: self.twins.clone(),
        })
    }
}

/// Like `event5`.
fn name_of(node: &FilePath) -> Option<String> {
    Some(node.file_name()?.to_str()?.to_owned())
}

/// Whoever talks to the desktop copies them (`desktop::kwin::Pointers`). The mouse does not wait
/// for that.
struct Copied {
    real: Option<String>,
    virtual_mouse: Option<String>,
    twins: Twins,
}

impl PointerSettings for Copied {
    fn copy_to_virtual(&mut self) {
        if let (Some(real), Some(virtual_mouse)) = (&self.real, &self.virtual_mouse) {
            (self.twins)(real, Some(virtual_mouse));
        }
    }
}

impl Drop for Copied {
    fn drop(&mut self) {
        if let Some(real) = &self.real {
            (self.twins)(real, None);
        }
    }
}

/// As `lsusb` writes it.
pub fn model(id: &MouseId) -> String {
    let bus = match id.bus {
        Bus::Usb => "USB",
        Bus::Bluetooth => "Bluetooth",
    };
    let product = id.child.unwrap_or(id.product);
    format!("{bus} {:04x}:{product:04x}", id.vendor)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Another device may have this number next, and must not get our settings.
    #[test]
    fn says_when_the_virtual_mouse_goes() {
        let told = Arc::new(Mutex::new(vec![]));
        let to = told.clone();
        let mut copied = Copied {
            real: Some("event5".into()),
            virtual_mouse: Some("event20".into()),
            twins: Arc::new(move |real, twin| {
                let twin = twin.map(str::to_owned);
                to.lock().unwrap().push((real.to_owned(), twin));
            }),
        };
        copied.copy_to_virtual();
        drop(copied);
        let real = || "event5".to_owned();
        let all = [(real(), Some("event20".to_owned())), (real(), None)];
        assert_eq!(*told.lock().unwrap(), all);
    }
}
