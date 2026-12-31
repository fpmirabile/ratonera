//! What Linux says about a computer, in made-up folders, for tests of `linux` and of whole
//! processes. Nothing in it is a device.
use crate::linux::{Folders, LinuxAccess, LinuxMice};
use crate::orders::{Seen, touchpad};
use crate::shell::{Mice, Reached};
use crate::{Access, Twins, battery};
use ratonera_input::fake::{FakeDesktop, FakeOutput};
use ratonera_input::find::Watch;
use ratonera_input::{EventSource, Movement, PointerSettings, VirtualOutput};
use ratonera_model::clock::Time;
use ratonera_model::wake::Wakeup;
use ratonera_model::{DeviceSpec, Mouse};
use ratonera_proto::NativeMouse;
use std::fs;
use std::io;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::sync::Arc;

struct Input<'a> {
    place: &'a str,
    event: &'static str,
    /// Bus, vendor and product.
    id: [&'a str; 3],
    name: &'static str,
    /// `key`, `rel` and `abs`.
    bits: [&'static str; 3],
}

const RECEIVER: &str = "devices/usb3/3-2/3-2:1.2/0003:046D:C547.0003";
/// 046d:c547, both HID++ reports. As read from the real one.
const DESCRIPTOR: &[u8] = &[
    0x06, 0x00, 0xff, 0x09, 0x01, 0xa1, 0x01, 0x85, 0x10, 0x95, 0x06, 0x75, 0x08, 0x15, 0x00, 0x26,
    0xff, 0x00, 0x09, 0x01, 0x81, 0x00, 0x09, 0x01, 0x91, 0x00, 0xc0, 0x06, 0x00, 0xff, 0x09, 0x02,
    0xa1, 0x01, 0x85, 0x11, 0x95, 0x13, 0x75, 0x08, 0x15, 0x00, 0x26, 0xff, 0x00, 0x09, 0x02, 0x81,
    0x00, 0x09, 0x02, 0x91, 0x00, 0xc0,
];
const G502: Input = Input {
    place: "devices/usb3/3-2/3-2:1.2/0003:046D:C547.0003/0003:046D:4099.0004/input/input12",
    event: "event5",
    id: ["0003", "046d", "4099"],
    name: "Logitech G502 X PLUS",
    bits: [
        "3f00733fff 0 0 483ffff17aff32d bfd4444600000000 ffff0001 130ff38b17d007 ffe77bfad9415fed fdbeffdf77cfffff fffffffffffffffe",
        "1943",
        "100000000",
    ],
};
const TOUCHPAD: Input = Input {
    place: "devices/i2c/0018:093A:2008.0001/input/input15",
    event: "event9",
    id: ["0018", "093a", "2008"],
    name: "ASUP1205:00 093A:2008 Touchpad",
    bits: ["e520 10000 0 0 0 0", "0", "2e0800000000003"],
};
const VIRTUAL_MOUSE: Input = Input {
    place: "devices/virtual/input/input49",
    event: "event18",
    id: ["0006", "2222", "3333"],
    name: "mouce-library-fake-mouse",
    bits: ["70000 0 0 0 0", "143", "3"],
};
const CHEAP: Input = Input {
    place: "devices/usb1/1-2/1-2:1.0/0003:1234:5678.0002/input/input7",
    event: "event3",
    id: ["0003", "1234", "5678"],
    name: "Cheap Mouse",
    bits: ["1f0000 0 0 0 0", "1943", "0"],
};

/// Two nodes of one device by a maker nobody knows.
const WITH_A_MOUSE: [Input; 2] = [
    Input {
        place: "devices/usb1/1-5/1-5:1.0/0003:1234:567B.0007/input/input10",
        event: "event10",
        id: ["0003", "1234", "567b"],
        name: "Some Touchpad Mouse",
        bits: ["30000 0 0 0 0", "3", "0"],
    },
    Input {
        place: "devices/usb1/1-5/1-5:1.0/0003:1234:567B.0007/input/input11",
        event: "event11",
        id: ["0003", "1234", "567b"],
        name: "Some Touchpad",
        bits: TOUCHPAD.bits,
    },
];

/// Both by a maker nobody knows. The first has all the keys of a keyboard, the second one only two.
const WITH_KEYS: [Input; 2] = [
    Input {
        place: "devices/usb1/1-3/1-3:1.0/0003:1234:5679.0005/input/input8",
        event: "event6",
        id: ["0003", "1234", "5679"],
        name: "Mouse with a keyboard",
        bits: ["1f0000 0 0 0 fffffffffffffffe", "1943", "0"],
    },
    Input {
        place: "devices/usb1/1-4/1-4:1.0/0003:1234:567A.0006/input/input9",
        event: "event7",
        id: ["0003", "1234", "567a"],
        name: "Mouse with two keys",
        bits: ["1f0000 0 0 0 c0000000", "1943", "0"],
    },
];

/// A G502 X PLUS behind its receiver at `hidraw2` and `event5`, a touchpad, and a virtual mouse of
/// another program, as on a real computer. The node `hidraw2` itself is
/// left out.
pub fn with_a_g502(folders: &Folders) -> io::Result<()> {
    for folder in [
        &folders.dev.join("input"),
        &folders.proc,
        &folders.sys.join("class/input"),
    ] {
        fs::create_dir_all(folder)?;
    }
    fs::write(folders.dev.join("uinput"), "")?;
    let sys = fs::canonicalize(&folders.sys)?;
    let driver = sys.join("drivers/logitech-djreceiver");
    fs::create_dir_all(&driver)?;
    let receiver = sys.join(RECEIVER);
    let mouse = receiver.join("0003:046D:4099.0004");
    for (device, node, phys) in [
        (&receiver, "hidraw2", "usb-2/input2"),
        (&mouse, "hidraw3", "usb-2/input2:1"),
    ] {
        fs::create_dir_all(device)?;
        fs::write(device.join("report_descriptor"), DESCRIPTOR)?;
        fs::write(device.join("uevent"), format!("HID_PHYS={phys}\n"))?;
        symlink(&driver, device.join("driver"))?;
        let class = sys.join("class/hidraw").join(node);
        fs::create_dir_all(&class)?;
        symlink(device, class.join("device"))?;
    }
    for input in [G502, TOUCHPAD, VIRTUAL_MOUSE] {
        plug(folders, &sys, &input)?;
    }
    Ok(())
}

/// A mouse with five buttons, by a maker nobody knows, at `event3`.
pub fn and_a_cheap_mouse(folders: &Folders) -> io::Result<()> {
    plug(folders, &fs::canonicalize(&folders.sys)?, &CHEAP)
}

/// At `event10` and `event11`.
pub fn and_a_touchpad_with_a_mouse(folders: &Folders) -> io::Result<()> {
    let sys = fs::canonicalize(&folders.sys)?;
    WITH_A_MOUSE
        .iter()
        .try_for_each(|input| plug(folders, &sys, input))
}

/// At `event6` and `event7`.
pub fn and_mice_with_keys(folders: &Folders) -> io::Result<()> {
    let sys = fs::canonicalize(&folders.sys)?;
    WITH_KEYS
        .iter()
        .try_for_each(|mouse| plug(folders, &sys, mouse))
}

/// A Logitech receiver with this product, at `event12`, whose mice the kernel does not show.
pub fn and_only_a_receiver(folders: &Folders, product: &str, driver: &str) -> io::Result<()> {
    let sys = fs::canonicalize(&folders.sys)?;
    let device = format!("devices/usb2/2-1/2-1:1.2/0003:046D:{product}.0008");
    let whole = sys.join(&device);
    fs::create_dir_all(&whole)?;
    fs::write(whole.join("report_descriptor"), DESCRIPTOR)?;
    let driver = sys.join("drivers").join(driver);
    fs::create_dir_all(&driver)?;
    symlink(driver, whole.join("driver"))?;
    let class = sys.join("class/hidraw/hidraw8");
    fs::create_dir_all(&class)?;
    symlink(&whole, class.join("device"))?;
    let input = Input {
        place: &format!("devices/usb2/2-1/2-1:1.0/0003:046D:{product}.0009/input/input13"),
        event: "event12",
        id: ["0003", "046d", &product.to_lowercase()],
        name: "Logitech USB Receiver",
        bits: CHEAP.bits,
    };
    plug(folders, &sys, &input)
}

fn plug(folders: &Folders, sys: &Path, input: &Input) -> io::Result<()> {
    let device = sys.join(input.place);
    for folder in ["id", "capabilities", input.event] {
        fs::create_dir_all(device.join(folder))?;
    }
    let files = ["id/bustype", "id/vendor", "id/product"]
        .into_iter()
        .zip(input.id);
    let bits = ["capabilities/key", "capabilities/rel", "capabilities/abs"];
    for (file, text) in files
        .chain(bits.into_iter().zip(input.bits))
        .chain([("name", input.name)])
    {
        fs::write(device.join(file), format!("{text}\n"))?;
    }
    let event = device.join(input.event);
    symlink("..", event.join("device"))?;
    symlink(&event, sys.join("class/input").join(input.event))?;
    fs::write(folders.dev.join("input").join(input.event), "")
}

/// The mice of a made-up computer. Their nodes are sockets with a simulated mouse behind them, and
/// what they send reaches nobody.
pub struct MadeUpMice(pub LinuxMice);

impl Mice for MadeUpMice {
    fn own_files(&mut self, own: Vec<DeviceSpec>) {
        self.0.own_files(own);
    }

    fn look(&mut self) -> Vec<Seen> {
        self.0.look()
    }

    fn touchpads(&self) -> Vec<touchpad::Found> {
        self.0.touchpads()
    }

    fn batteries(&self) -> Option<battery::Read> {
        self.0.batteries()
    }

    fn watch(&self) -> io::Result<Option<Watch>> {
        self.0.watch()
    }

    fn rivals(&self) -> Vec<String> {
        self.0.rivals()
    }

    fn reach(&self, place: &str, _: bool, wakeup: Arc<Wakeup>, _: Twins) -> Option<Reached> {
        let access = Unheard(self.0.access(place, wakeup)?);
        Some((Box::new(access), self.0.clock()))
    }
}

struct Unheard(LinuxAccess);

impl Access for Unheard {
    fn native(&mut self, deadline: Time) -> Option<ratonera_proto::Result<Box<dyn NativeMouse>>> {
        self.0.native(deadline)
    }

    fn generic(&mut self) -> Option<Mouse> {
        self.0.generic()
    }

    fn source(&mut self) -> ratonera_input::Result<Box<dyn EventSource>> {
        self.0.source()
    }

    fn output(&mut self, _: &Mouse) -> ratonera_input::Result<Box<dyn VirtualOutput>> {
        Ok(Box::new(FakeOutput::new(FakeDesktop::default())))
    }

    fn pointer_settings(&mut self) -> Box<dyn PointerSettings> {
        self.0.pointer_settings()
    }

    fn movement(&mut self) -> Option<Box<dyn Movement>> {
        self.0.movement()
    }
}
