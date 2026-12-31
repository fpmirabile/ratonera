use ratonera_input::find::{Found, Node, NotForUs, Watch, nodes};
use ratonera_model::{BTN_LEFT, BTN_SIDE, Bus, ButtonId, DeviceSpec, MouseId, device};
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

/// What sysfs says about one node: `[bus, vendor, product]` and `[key, rel, abs]`.
#[derive(Clone, Copy)]
struct Described {
    place: &'static str,
    name: &'static str,
    id: [&'static str; 3],
    bits: [&'static str; 3],
}

const FIVE_BUTTONS: &str = "1f0000 0 0 0 0";

const CHEAP: Described = Described {
    place: "devices/pci0000:00/usb1/1-2/1-2:1.0/0003:1234:5678.0002/input/input7/event3",
    name: "Cheap Mouse",
    id: ["0003", "1234", "5678"],
    bits: [FIVE_BUTTONS, "1943", "0"],
};

/// Copied from sysfs of a real computer: the G502 X PLUS behind its receiver.
const G502: Described = Described {
    place: "devices/pci0000:00/0000:00:08.1/0000:78:00.4/usb3/3-2/3-2:1.2/0003:046D:C547.0003/0003:046D:4099.0004/input/input12/event5",
    name: "Logitech G502 X PLUS",
    id: ["0003", "046d", "4099"],
    bits: [
        "3f00733fff 0 0 483ffff17aff32d bfd4444600000000 ffff0001 130ff38b17d007 ffe77bfad9415fed fdbeffdf77cfffff fffffffffffffffe",
        "1943",
        "100000000",
    ],
};

/// The next two also from there: devices that a remote desktop program made.
const VIRTUAL_MOUSE: Described = Described {
    place: "devices/virtual/input/input49/event18",
    name: "mouce-library-fake-mouse",
    id: ["0006", "2222", "3333"],
    bits: ["70000 0 0 0 0", "143", "3"],
};

const LAPTOP_KEYBOARD: Described = Described {
    place: "devices/platform/i8042/serio0/input/input3/event3",
    name: "AT Translated Set 2 keyboard",
    id: ["0011", "0001", "0001"],
    bits: [
        "402000007 ff803078f800d001 feffffdfffcfffff fffffffffffffffe",
        "0",
        "0",
    ],
};

const LAPTOP_KEYBOARD_ELSEWHERE: Described = Described {
    place: "devices/platform/i8042/serio0/input/input3/event4",
    ..LAPTOP_KEYBOARD
};

/// Folders that look like `/sys` and `/dev/input`.
struct Tree(PathBuf);

impl Tree {
    fn new(test: &str) -> Self {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(test);
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("sys/class/input")).unwrap();
        fs::create_dir_all(root.join("dev")).unwrap();
        Tree(root)
    }

    fn plug(&self, d: Described) {
        let node = self.0.join("sys").join(d.place);
        let event = node.file_name().unwrap();
        // The kernel makes `device` a link to the folder above; a folder does as well here.
        let device = node.join("device");
        for folder in ["id", "capabilities"] {
            fs::create_dir_all(device.join(folder)).unwrap();
        }
        let write = |file: &str, text: &str| fs::write(device.join(file), format!("{text}\n"));
        write("name", d.name).unwrap();
        for (file, text) in ["bustype", "vendor", "product"].iter().zip(d.id) {
            write(&format!("id/{file}"), text).unwrap();
        }
        for (file, text) in ["key", "rel", "abs"].iter().zip(d.bits) {
            write(&format!("capabilities/{file}"), text).unwrap();
        }
        symlink(&node, self.0.join("sys/class/input").join(event)).unwrap();
        fs::write(self.0.join("dev").join(event), "").unwrap();
    }

    /// The node goes first; the description may still be there when we look.
    fn unplug(&self, d: Described, description_too: bool) {
        let node = self.0.join("sys").join(d.place);
        let event = node.file_name().unwrap();
        fs::remove_file(self.0.join("dev").join(event)).unwrap();
        if description_too {
            fs::remove_file(self.0.join("sys/class/input").join(event)).unwrap();
            fs::remove_dir_all(node).unwrap();
        }
    }

    fn watch(&self) -> Watch {
        Watch::new(&[&self.0.join("dev")]).unwrap()
    }

    /// With the device files of the program.
    fn mice(&self) -> Vec<Found> {
        self.mice_with(device::builtin())
    }

    /// In the order of their places.
    fn mice_with(&self, specs: &[DeviceSpec]) -> Vec<Found> {
        let all = nodes(&self.0.join("sys"), &self.0.join("dev")).unwrap();
        let mut mice: Vec<_> = { all.into_iter() }
            .filter_map(|(path, node)| Found::new(path, &node, specs))
            .collect();
        mice.sort_by(|a, b| a.place.cmp(&b.place));
        mice
    }
}

/// From a real laptop, except for the number of its bus.
const TOUCHPAD: Described = Described {
    place: "devices/platform/AMDI0010:01/i2c-1/i2c-ASUP1205:00/0018:093A:2008.0001/input/input16/event9",
    name: "ASUP1205:00 093A:2008 Touchpad",
    id: ["0018", "093a", "2008"],
    bits: ["e520 10000 0 0 0 0", "0", "2e0800000000003"],
};

#[test]
fn touchpads_and_what_only_looks_like_one() {
    assert!(read("touchpad", TOUCHPAD).is_touchpad());
    let ps2 = Described {
        place: "devices/platform/i8042/serio1/input/input5/event5",
        id: ["0011", "0002", "0007"],
        ..TOUCHPAD
    };
    assert!(read("touchpad-ps2", ps2).is_touchpad());
    // A tablet for drawing has a pen besides the finger.
    let tablet = Described {
        bits: ["e521 10000 0 0 0 0", "0", "3"],
        ..TOUCHPAD
    };
    let virtual_one = Described {
        place: "devices/virtual/input/input50/event19",
        ..TOUCHPAD
    };
    for (test, other) in [
        ("tablet", tablet),
        ("virtual-touchpad", virtual_one),
        ("no-touchpad", CHEAP),
        ("virtual-no-touchpad", VIRTUAL_MOUSE),
    ] {
        assert!(!read(test, other).is_touchpad(), "{test}");
    }
    let tree = Tree::new("screen");
    tree.plug(TOUCHPAD);
    let device = tree.0.join("sys").join(TOUCHPAD.place).join("device");
    fs::write(device.join("properties"), "2\n").unwrap();
    assert!(
        !Node::read(&tree.0.join("sys"), "event9")
            .unwrap()
            .is_touchpad()
    );
}

/// As many touchpads have it, here one on USB. Two devices of one model are not mixed up.
#[test]
fn the_mouse_inside_a_touchpad() {
    let touchpad = Described {
        place: "devices/usb1/1-2/1-2:1.0/0003:1234:5678.0002/input/input8/event4",
        id: CHEAP.id,
        ..TOUCHPAD
    };
    let mouse = Described {
        place: "devices/usb1/1-3/1-3:1.0/0003:1234:5678.0003/input/input9/event6",
        ..CHEAP
    };
    let tree = Tree::new("inside");
    let inside = Described {
        place: "devices/usb1/1-2/1-2:1.0/0003:1234:5678.0002/input/input7/event3",
        ..CHEAP
    };
    for device in [touchpad, inside, mouse] {
        tree.plug(device);
    }
    let all = nodes(&tree.0.join("sys"), &tree.0.join("dev")).unwrap();
    let belongs = |event: &str| {
        let (_, node) = all.iter().find(|(path, _)| path.ends_with(event)).unwrap();
        node.belongs_to_a_touchpad(&all)
    };
    assert!(belongs("event3") && !belongs("event6"));
}

fn read(test: &str, d: Described) -> Node {
    let tree = Tree::new(test);
    tree.plug(d);
    let event = Path::new(d.place).file_name().unwrap();
    Node::read(&tree.0.join("sys"), event.to_str().unwrap()).unwrap()
}

#[test]
fn an_ordinary_mouse() {
    let node = read("ordinary", CHEAP);
    assert_eq!(node.place, format!("/{}", CHEAP.place));
    let info = node.mouse().unwrap();
    assert_eq!(info.name, "Cheap Mouse");
    assert_eq!(info.keys, (BTN_LEFT..=0x114).collect());
    assert_eq!(info.axes, [0, 1, 6, 8, 11, 12].into());
    let id = MouseId {
        bus: Bus::Usb,
        vendor: 0x1234,
        product: 0x5678,
        child: None,
    };
    assert_eq!(info.id, id);
}

#[test]
fn our_g502_is_mouse_and_keyboard_in_one() {
    let node = read("g502", G502);
    assert!(node.keys.contains(&BTN_LEFT) && node.keys.contains(&BTN_SIDE));
    // Volume axis and all, under the name that the native path uses: the receiver's product, and
    // its own as the child.
    let info = node.mouse().unwrap();
    assert_eq!((info.id.product, info.id.child), (0xc547, Some(0x4099)));
    let spec = device::find(&info.id).unwrap();
    assert_eq!(spec.id, "g502-x-plus");

    // Its keys are only passed on: nothing but the 15 buttons besides the left one can be
    // reassigned, by whatever name.
    let keys = info.keyboard_keys();
    assert!(keys.contains(&30) && !keys.contains(&BTN_LEFT) && !keys.contains(&BTN_SIDE));
    let remappable = info.mouse(None).capabilities.buttons.unwrap().remappable;
    let buttons = (0x111..=0x11f).map(ButtonId::Linux);
    assert_eq!(remappable, buttons.collect::<Vec<_>>());
    let named = info
        .mouse(Some(spec))
        .capabilities
        .buttons
        .unwrap()
        .remappable;
    assert_eq!(
        named[..4],
        ["right", "middle", "back", "forward"].map(ButtonId::from)
    );
    assert_eq!(named.len(), 15);
}

/// agents/input.md, "The generic path", rule 5.
#[test]
fn a_mouse_with_keys_needs_a_device_file_or_consent() {
    let tree = Tree::new("mixed");
    tree.plug(CHEAP);
    tree.plug(G502);
    // A keyboard is none, whatever the files say.
    tree.plug(LAPTOP_KEYBOARD_ELSEWHERE);
    let ask = |specs: &[DeviceSpec]| {
        let ask = |f: &Found| (f.info.name.clone(), f.needs_consent);
        tree.mice_with(specs).iter().map(ask).collect::<Vec<_>>()
    };
    let cheap = (CHEAP.name.to_string(), false);
    let g502 = |needs_consent| (G502.name.to_string(), needs_consent);
    assert_eq!(ask(device::builtin()), [g502(false), cheap.clone()]);
    assert_eq!(ask(&[]), [g502(true), cheap.clone()]);
    // A file for another mouse does not count.
    let mut other = device::named("g502-x-plus").unwrap();
    other.matches.receiver = vec!["046d:409a".into()];
    assert_eq!(ask(&[other]), [g502(true), cheap]);
}

#[test]
fn everything_else_is_left_alone() {
    let why = |d| read("others", d).mouse().unwrap_err();
    assert_eq!(why(LAPTOP_KEYBOARD), NotForUs::NotAMouse);
    assert_eq!(why(VIRTUAL_MOUSE), NotForUs::Virtual);
    // Ours, and one that lies about its bus.
    let ours = Described {
        name: "Ratonera virtual mouse (Cheap Mouse)",
        id: ["0006", "0000", "0001"],
        bits: CHEAP.bits,
        ..VIRTUAL_MOUSE
    };
    assert_eq!(why(ours), NotForUs::Virtual);
    let liar = Described {
        place: VIRTUAL_MOUSE.place,
        ..CHEAP
    };
    assert_eq!(why(liar), NotForUs::Virtual);
    let track_point = Described {
        id: ["0011", "0002", "000a"],
        ..CHEAP
    };
    assert_eq!(why(track_point), NotForUs::UnknownBus);
    let tablet = Described {
        bits: [FIVE_BUTTONS, "103", "3"],
        ..CHEAP
    };
    assert_eq!(why(tablet), NotForUs::Absolute);
    for bits in [[FIVE_BUTTONS, "1", "0"], ["1e0000 0 0 0 0", "3", "0"]] {
        assert_eq!(why(Described { bits, ..CHEAP }), NotForUs::NotAMouse);
    }
    let touchpad = Described {
        bits: ["e520 10000 0 0 0 0", "0", "663800013000003"],
        ..CHEAP
    };
    assert_eq!(why(touchpad), NotForUs::NotAMouse);
    // Volume keys do not make a keyboard and are buttons like any other, letters do.
    let with_keys = |bits| {
        let d = Described {
            bits: [bits, "1943", "0"],
            ..CHEAP
        };
        let info = read("others", d).mouse().unwrap();
        info.keyboard_keys()
    };
    assert_eq!(with_keys("1f0000 0 0 e000000000000 0"), [].into());
    assert_eq!(with_keys("1f0000 0 0 0 40000000"), [30].into());
}

#[test]
fn bluetooth_mice_are_found_where_the_bluetooth_service_puts_them() {
    let low_energy = Described {
        place: "devices/virtual/misc/uhid/0005:1234:5678.0009/input/input30/event9",
        id: ["0005", "1234", "5678"],
        ..CHEAP
    };
    let info = read("bluetooth", low_energy).mouse().unwrap();
    assert_eq!((info.id.bus, info.id.child), (Bus::Bluetooth, None));
    let fake_usb = Described {
        id: CHEAP.id,
        ..low_energy
    };
    let elsewhere = Described {
        place: VIRTUAL_MOUSE.place,
        ..low_energy
    };
    for d in [fake_usb, elsewhere] {
        let why = read("bluetooth", d).mouse();
        assert_eq!(why, Err(NotForUs::Virtual));
    }
}

#[test]
fn only_the_device_directly_around_a_mouse_is_its_receiver() {
    let further_out = Described {
        place: "devices/usb1/0003:046D:C547.0003/usb2/0003:1234:5678.0004/input/input7/event3",
        ..CHEAP
    };
    let info = read("receiver", further_out).mouse().unwrap();
    assert_eq!((info.id.product, info.id.child), (0x5678, None));
}

#[test]
fn mice_come_and_go() {
    let tree = Tree::new("hotplug");
    // The kernel makes a second node for each mouse, for old programs.
    let old_style = Described {
        place: "devices/pci0000:00/usb1/1-2/1-2:1.0/0003:1234:5678.0002/input/input7/mouse0",
        ..CHEAP
    };
    for d in [CHEAP, old_style, G502, VIRTUAL_MOUSE] {
        tree.plug(d);
    }
    let watch = tree.watch();
    let first = tree.mice();
    // Each once, and not the virtual one.
    let [g502, cheap] = &first[..] else {
        panic!("{first:?}");
    };
    assert_eq!(g502.node, tree.0.join("dev/event5"));
    assert_eq!(cheap.node, tree.0.join("dev/event3"));
    assert!(!watch.happened().unwrap());

    // A second one of the same model.
    let twin = Described {
        place: "devices/pci0000:00/usb1/1-3/1-3:1.0/0003:1234:5678.0005/input/input50/event20",
        ..CHEAP
    };
    tree.plug(twin);
    assert!(watch.happened().unwrap());
    assert!(!watch.happened().unwrap(), "told once");
    let both = tree.mice();
    assert_eq!(both.len(), 3);
    assert_eq!(both[..2], first);
    assert_eq!(both[2].info, cheap.info);
    assert_ne!(both[2].place, cheap.place);

    // The node is gone but its description is not yet.
    tree.unplug(twin, false);
    assert!(watch.happened().unwrap());
    assert_eq!(tree.mice(), first);

    // Out and in again between two looks, with the same number: another device.
    tree.unplug(CHEAP, true);
    let again = Described {
        place: "devices/pci0000:00/usb1/1-2/1-2:1.0/0003:1234:5678.0006/input/input51/event3",
        ..CHEAP
    };
    tree.plug(again);
    let now = tree.mice();
    assert_eq!(now.len(), 2);
    assert_eq!((&now[0], &now[1].node), (g502, &cheap.node));
    assert_ne!(now[1].place, cheap.place);

    // Terminals and disks are none of our business.
    watch.happened().unwrap();
    for (node, matters) in [("tty7", false), ("sda1", false), ("hidraw4", true)] {
        fs::write(tree.0.join("dev").join(node), "").unwrap();
        assert_eq!(watch.happened().unwrap(), matters, "{node}");
    }
}

/// Whether there is a folder for them already or not.
#[test]
fn device_files_that_are_written_come_and_go_are_noticed() {
    let tree = Tree::new("device-files");
    let folder = tree.0.join("config/devices");
    let watch = tree.watch();
    assert!(watch.also_files(&folder).is_err(), "nothing around it");
    fs::create_dir(tree.0.join("config")).unwrap();
    watch.also_files(&folder).unwrap();
    assert!(!watch.happened().unwrap());
    // Whatever else is saved around it.
    fs::write(tree.0.join("config/.settings.toml.new"), "").unwrap();
    fs::rename(
        tree.0.join("config/.settings.toml.new"),
        tree.0.join("config/settings.toml"),
    )
    .unwrap();
    assert!(!watch.happened().unwrap());
    fs::create_dir(&folder).unwrap();
    assert!(watch.happened().unwrap());
    watch.also_files(&folder).unwrap();
    let file = |name: &str| folder.join(name);
    for (name, matters) in [("a.toml", true), (".a.toml.new", false), ("a.toml~", false)] {
        fs::write(file(name), "").unwrap();
        assert_eq!(watch.happened().unwrap(), matters, "{name}");
    }
    fs::read(file("a.toml")).unwrap();
    assert!(!watch.happened().unwrap(), "only read");
    fs::rename(file("a.toml"), file("a.toml.old")).unwrap();
    assert!(watch.happened().unwrap());
    fs::rename(file("a.toml.old"), file("b.toml")).unwrap();
    assert!(watch.happened().unwrap());
    fs::remove_file(file("b.toml")).unwrap();
    assert!(watch.happened().unwrap());
}

/// udev lets us use a node a moment after it appeared.
#[test]
fn a_permission_that_comes_after_the_node_is_noticed() {
    let tree = Tree::new("permission");
    tree.plug(CHEAP);
    let watch = tree.watch();
    assert!(!watch.happened().unwrap());
    let readable = fs::Permissions::from_mode(0o600);
    fs::set_permissions(tree.0.join("dev/event3"), readable).unwrap();
    assert!(watch.happened().unwrap());
}

#[test]
fn a_description_with_impossible_codes_does_not_hide_the_other_mice() {
    let tree = Tree::new("impossible");
    tree.plug(CHEAP);
    // The buttons of a mouse, but 0x10000 too high: more than an event can carry.
    let words = FIVE_BUTTONS.to_string() + &" 0".repeat(0x10000 / usize::BITS as usize);
    tree.plug(Described {
        place: "devices/pci0000:00/usb1/1-3/1-3:1.0/0003:1234:5678.0005/input/input50/event20",
        bits: [words.leak(), "1943", "0"],
        ..CHEAP
    });
    let mice = tree.mice();
    let nodes: Vec<_> = mice.iter().map(|f| &f.node).collect();
    assert_eq!(nodes, [&tree.0.join("dev/event3")]);
}
