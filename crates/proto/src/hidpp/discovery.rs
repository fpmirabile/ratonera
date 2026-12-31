//! Finds Logitech mice by reading sysfs. Opens no device and sends nothing, so it also finds a
//! mouse that is asleep. Whether a candidate really is a mouse is decided by asking it.
use super::DIRECT;
use ratonera_model::{Bus, MouseId};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

const LOGITECH: u16 = 0x046D;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// `/dev/hidrawN`. The number changes with every connection: scan again instead of keeping it.
    pub node: PathBuf,
    /// Starts with `/devices/`. The input nodes of the mouse are below it, and no others are, so
    /// two mice of one model can be told apart.
    pub place: String,
    pub seat: Seat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seat {
    /// Something talks to us through this node. `device` is the device byte of its messages.
    Mouse { id: MouseId, device: u8 },
    /// A receiver whose mice the kernel does not show: it has none, or the kernel does not know
    /// this receiver. `paired` tells.
    Receiver { product: u16 },
}

/// `sysfs` is `/sys`. Problems with one device hide only that device.
pub fn scan(sysfs: &Path) -> Vec<Candidate> {
    let Ok(nodes) = fs::read_dir(sysfs.join("class/hidraw")) else {
        return vec![];
    };
    let mut found: Vec<Candidate> = nodes
        .filter_map(|node| {
            let node = node.ok()?;
            let device = node.path().join("device").canonicalize().ok()?;
            let node = Path::new("/dev").join(node.file_name());
            let seats = candidates(&device)?.into_iter();
            let root = sysfs.canonicalize().ok()?;
            Some(seats.filter_map(move |(at, seat)| {
                let at = at.strip_prefix(&root).ok()?;
                Some(Candidate {
                    node: node.clone(),
                    place: format!("/{}", at.display()),
                    seat,
                })
            }))
        })
        .flatten()
        .collect();
    found.sort_by(|a, b| a.node.cmp(&b.node));
    found
}

/// Each with the folder that `Candidate::place` names.
fn candidates(device: &Path) -> Option<Vec<(PathBuf, Seat)>> {
    let (bus, vendor, product) = hid_name(device)?;
    // A mouse behind a receiver has a node of its own, with all its movement on it. The receiver's
    // node carries the same messages without that (hid-logitech-dj.c), so only that one is used.
    if (bus, vendor) != (0x0003, LOGITECH) || device.parent().and_then(hid_name).is_some() {
        return None;
    }
    if !speaks_hidpp(&fs::read(device.join("report_descriptor")).ok()?) {
        return None;
    }
    let id = |child| MouseId {
        bus: Bus::Usb,
        vendor,
        product,
        child,
    };
    let mut children: Vec<(PathBuf, Seat)> = fs::read_dir(device)
        .ok()?
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            let (_, LOGITECH, wpid) = hid_name(&path)? else {
                return None;
            };
            let seat = Seat::Mouse {
                id: id(Some(wpid)),
                device: slot(&path)?,
            };
            Some((path, seat))
        })
        .collect();
    children.sort_by_key(|(_, seat)| match seat {
        Seat::Mouse { device, .. } => *device,
        Seat::Receiver { .. } => 0,
    });
    if !children.is_empty() {
        return Some(children);
    }
    // Above it are the USB interface and the USB device. A mouse on a cable has its movement on
    // another interface.
    let whole = device.ancestors().nth(2)?.to_owned();
    let driver = device.join("driver").canonicalize().ok();
    if driver.is_some_and(|d| d.ends_with("logitech-djreceiver")) {
        return Some(vec![(whole, Seat::Receiver { product })]);
    }
    let seat = Seat::Mouse {
        id: id(None),
        device: DIRECT,
    };
    Some(vec![(whole, seat)])
}

/// Bus, vendor and product, from a folder named like `0003:046D:C547.0003`.
fn hid_name(device: &Path) -> Option<(u16, u16, u16)> {
    let (numbers, _) = device.file_name()?.to_str()?.split_once('.')?;
    let mut numbers = numbers.split(':').map(|n| u16::from_str_radix(n, 16).ok());
    let name = (numbers.next()??, numbers.next()??, numbers.next()??);
    numbers.next().is_none().then_some(name)
}

/// The kernel ends `HID_PHYS` of a mouse behind a receiver with `:<slot>`, from 1 to 7
/// (`DJ_DEVICE_INDEX_MIN` and `_MAX` in hid-logitech-dj.c, Linux v6.18). `DIRECT` would be the
/// receiver itself.
fn slot(device: &Path) -> Option<u8> {
    let uevent = fs::read_to_string(device.join("uevent")).ok()?;
    let phys = uevent.lines().find_map(|l| l.strip_prefix("HID_PHYS="))?;
    let slot = phys.rsplit_once(':')?.1.parse().ok()?;
    (1..=7).contains(&slot).then_some(slot)
}

/// Both HID++ reports, by number and size, in both directions. Interface numbers differ between
/// mice and are not looked at. Items: "Device Class Definition for HID 1.11", section 6.2.2.
fn speaks_hidpp(descriptor: &[u8]) -> bool {
    let (mut id, mut size, mut count) = (0, 0, 0);
    let mut bits: BTreeMap<(u8, u32), u32> = BTreeMap::new();
    let mut rest = descriptor;
    while let [prefix, tail @ ..] = rest {
        const LONG_ITEM: u8 = 0xFE;
        let length = match prefix & 0b11 {
            _ if *prefix == LONG_ITEM => return false,
            3 => 4,
            n => usize::from(n),
        };
        let Some((data, tail)) = tail.split_at_checked(length) else {
            return false;
        };
        let value = data
            .iter()
            .rev()
            .fold(0u32, |value, byte| value << 8 | u32::from(*byte));
        match prefix & 0xFC {
            0x84 => id = value,
            0x74 => size = value,
            0x94 => count = value,
            direction @ (0x80 | 0x90) => {
                let total: &mut u32 = bits.entry((direction, id)).or_default();
                *total = total.saturating_add(size.saturating_mul(count));
            }
            _ => {}
        }
        rest = tail;
    }
    [0x80, 0x90].iter().all(|direction| {
        bits.get(&(*direction, 0x10)) == Some(&(6 * 8))
            && bits.get(&(*direction, 0x11)) == Some(&(19 * 8))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hidpp::tests::TempDir;
    use proptest::prelude::*;
    use std::os::unix::fs::symlink;

    /// As read from the receiver 046d:c547.
    const HIDPP: &[u8] = &[
        0x06, 0x00, 0xff, 0x09, 0x01, 0xa1, 0x01, 0x85, 0x10, 0x95, 0x06, 0x75, 0x08, 0x15, 0x00,
        0x26, 0xff, 0x00, 0x09, 0x01, 0x81, 0x00, 0x09, 0x01, 0x91, 0x00, 0xc0, 0x06, 0x00, 0xff,
        0x09, 0x02, 0xa1, 0x01, 0x85, 0x11, 0x95, 0x13, 0x75, 0x08, 0x15, 0x00, 0x26, 0xff, 0x00,
        0x09, 0x02, 0x81, 0x00, 0x09, 0x02, 0x91, 0x00, 0xc0,
    ];

    struct Tree(TempDir);

    impl Tree {
        fn new() -> Self {
            Tree(TempDir::new())
        }

        /// `place` is a path below `devices`.
        fn add(&self, hidraw: u8, place: &str, descriptor: &[u8], driver: &str, phys: &str) {
            let root = self.0.path().canonicalize().unwrap();
            let device = root.join("devices").join(place);
            fs::create_dir_all(&device).unwrap();
            fs::write(device.join("report_descriptor"), descriptor).unwrap();
            let uevent = format!("DRIVER={driver}\nHID_PHYS={phys}\n");
            fs::write(device.join("uevent"), uevent).unwrap();
            let driver = root.join("drivers").join(driver);
            fs::create_dir_all(&driver).unwrap();
            symlink(driver, device.join("driver")).unwrap();
            let node = root.join(format!("class/hidraw/hidraw{hidraw}"));
            fs::create_dir_all(&node).unwrap();
            symlink(device, node.join("device")).unwrap();
        }

        fn scan(&self) -> Vec<(String, Seat)> {
            let shown = |c: Candidate| (c.node.display().to_string(), c.seat);
            super::scan(self.0.path()).into_iter().map(shown).collect()
        }
    }

    fn mouse(product: u16, child: Option<u16>, device: u8) -> Seat {
        let id = MouseId {
            bus: Bus::Usb,
            vendor: LOGITECH,
            product,
            child,
        };
        Seat::Mouse { id, device }
    }

    /// The layout of a real computer with this receiver, a touchpad and nothing else.
    #[test]
    fn a_mouse_behind_a_receiver() {
        let t = Tree::new();
        let dj = "logitech-djreceiver";
        t.add(0, "usb3/0003:046D:C547.0001", &[5, 1], dj, "usb-2/input0");
        t.add(2, "usb3/0003:046D:C547.0003", HIDPP, dj, "usb-2/input2");
        let child = "usb3/0003:046D:C547.0003/0003:046D:4099.0004";
        t.add(3, child, HIDPP, "logitech-hidpp-device", "usb-2/input2:1");
        let touchpad = "i2c/0018:093A:2008.0006";
        t.add(5, touchpad, HIDPP, "hid-multitouch", "i2c");
        let expected = mouse(0xC547, Some(0x4099), 1);
        assert_eq!(t.scan(), [("/dev/hidraw2".into(), expected)]);
    }

    #[test]
    fn only_slots_that_a_receiver_has() {
        for (slot, exists) in [("1", true), ("7", true), ("0", false), ("8", false)]
            .into_iter()
            .chain([("200", false), ("255", false), ("256", false), ("", false)])
        {
            let t = Tree::new();
            let dj = "logitech-djreceiver";
            t.add(2, "usb3/0003:046D:C547.0003", HIDPP, dj, "usb-2/input2");
            let child = "usb3/0003:046D:C547.0003/0003:046D:4099.0004";
            let phys = format!("usb-2/input2:{slot}");
            t.add(3, child, HIDPP, "logitech-hidpp-device", &phys);
            let expected = match exists {
                true => mouse(0xC547, Some(0x4099), slot.parse().unwrap()),
                false => Seat::Receiver { product: 0xC547 },
            };
            assert_eq!(t.scan(), [("/dev/hidraw2".into(), expected)], "{slot}");
        }
    }

    #[test]
    fn cables_receivers_and_other_brands() {
        let t = Tree::new();
        let generic = "hid-generic";
        t.add(1, "usb1/0003:046D:C095.0001", HIDPP, generic, "a");
        t.add(4, "usb2/0003:1532:C095.0002", HIDPP, generic, "b");
        let dj = "logitech-djreceiver";
        t.add(7, "usb4/0003:046D:C53F.0009", HIDPP, dj, "c");
        assert_eq!(
            t.scan(),
            [
                ("/dev/hidraw1".into(), mouse(0xC095, None, DIRECT)),
                ("/dev/hidraw7".into(), Seat::Receiver { product: 0xC53F }),
            ]
        );
        assert!(super::scan(Path::new("/nowhere")).is_empty());
    }

    #[test]
    fn report_sizes_count() {
        assert!(speaks_hidpp(HIDPP));
        for at in 0..HIDPP.len() {
            let mut cut = HIDPP.to_vec();
            cut.truncate(at);
            assert!(!speaks_hidpp(&cut) || at >= HIDPP.len() - 1);
        }
        let mut other = HIDPP.to_vec();
        other[10] = 5;
        assert!(!speaks_hidpp(&other));
    }

    proptest! {
        #[test]
        fn any_descriptor_is_survived(bytes in proptest::collection::vec(any::<u8>(), 0..200)) {
            speaks_hidpp(&bytes);
        }
    }
}
