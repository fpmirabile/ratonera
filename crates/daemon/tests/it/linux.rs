//! Which mice there are and what is missing, from folders that look like `/sys`, `/dev` and
//! `/proc`.
use ratonera_daemon::linux::{
    Folders, LinuxAccess, LinuxMice, Scan, model, rivals, scan, scan_to_hand_back,
};
use ratonera_daemon::shell::Mice;
use ratonera_daemon::{Access, made_up};
use ratonera_ipc::Link;
use ratonera_model::clock::{Clock, FakeClock};
use ratonera_model::ipc::BatteryLevel;
use ratonera_model::{Bus, MouseId, device, wake};
use ratonera_proto::Error;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

fn computer(test: &str) -> Folders {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(test);
    let _ = fs::remove_dir_all(&root);
    let folders = Folders::below(&root);
    made_up::with_a_g502(&folders).unwrap();
    folders
}

fn look(folders: &Folders) -> Scan {
    scan(folders, device::builtin())
}

#[test]
fn both_nodes_of_one_mouse_are_one_mouse() {
    let folders = computer("one-mouse");
    let found = look(&folders);
    let [mouse] = &found.mice[..] else {
        panic!("{:?}", found.mice)
    };
    assert_eq!(mouse.name, "Logitech G502 X PLUS");
    assert_eq!(model(&mouse.id), "USB 046d:4099");
    assert_eq!(mouse.hidpp, Some((folders.dev.join("hidraw2"), 1)));
    let input = mouse.input.as_ref().unwrap();
    assert_eq!(input.node, folders.dev.join("input/event5"));
    assert!(!input.needs_consent && input.place.starts_with(&mouse.place));

    made_up::and_a_cheap_mouse(&folders).unwrap();
    let found = look(&folders);
    let [_, cheap] = &found.mice[..] else {
        panic!("{:?}", found.mice)
    };
    assert_eq!((cheap.name.as_str(), &cheap.hidpp), ("Cheap Mouse", &None));
}

/// Our udev rule opens the node of the maker's language only for mice that somebody has measured, so
/// for any other one nobody asks for that permission.
#[test]
fn a_logitech_mouse_that_nobody_has_measured_is_like_any_other() {
    let folders = computer("not-measured");
    let mut file = device::named("g502-x-plus").unwrap();
    let forbidden = |file| scan(&folders, &[file]).mice[0].forbidden(&folders);
    assert_eq!(forbidden(file.clone()), [folders.dev.join("hidraw2")]);
    file.family = None;
    let mouse = scan(&folders, std::slice::from_ref(&file)).mice.remove(0);
    assert!(mouse.hidpp.is_none() && mouse.input.is_some());
    // What is owed to it comes first, whatever its file says.
    let place = "sys/devices/usb3/3-2/3-2:1.2/0003:046D:C547.0003";
    let below = |name: &str| folders.dev.with_file_name(place).join(name);
    let unknown = below("0003:046D:4001.0004");
    fs::rename(below("0003:046D:4099.0004"), &unknown).unwrap();
    let mouse = scan_to_hand_back(&folders).mice.remove(0);
    assert!(mouse.spec.is_none() && mouse.hidpp.is_some());
    fs::rename(unknown, below("0003:046D:4099.0004")).unwrap();
    assert!(forbidden(file).is_empty());
}

/// Asked only on a cable. A receiver could have a keyboard behind it, and our rule opens none for this.
#[test]
fn which_logitech_mice_are_asked_what_they_are() {
    let id = |product, child| MouseId {
        bus: Bus::Usb,
        vendor: 0x046D,
        product,
        child,
    };
    assert!(device::describes_itself(&id(0xC08B, None)));
    assert!(!device::describes_itself(&id(0xC539, Some(0x407F))));
    assert!(!device::describes_itself(&id(0xC539, None)));
    assert!(!device::describes_itself(&id(0xC33F, None)), "a keyboard");
}

/// Without any permission, and for every brand. The G502 X PLUS tells us itself.
#[test]
fn batteries_that_linux_knows() {
    let folders = computer("batteries");
    made_up::and_a_cheap_mouse(&folders).unwrap();
    let mut mice = LinuxMice::new(folders.clone());
    let place = mice.look()[1].place.clone();
    let read = |mice: &LinuxMice| mice.batteries().unwrap()();
    assert_eq!(read(&mice), []);

    let (device, _) = place.rsplit_once("/input/").unwrap();
    let device = folders.sys.join(device.trim_start_matches('/'));
    let has = |folder: &str, files: [&str; 4]| {
        let folder = device.join(folder);
        fs::create_dir_all(&folder).unwrap();
        for (name, text) in ["type", "status", "capacity", "capacity_level"]
            .iter()
            .zip(files)
        {
            match text {
                "" => drop(fs::remove_file(folder.join(name))),
                _ => fs::write(folder.join(name), format!("{text}\n")).unwrap(),
            }
        }
    };
    // Of a keyboard on the same receiver.
    has(
        "0003:1234:0001.0002/power_supply/other",
        ["Battery", "Full", "99", ""],
    );
    has("power_supply/a-charger", ["Mains", "", "", ""]);
    assert_eq!(read(&mice), []);

    let says = |files| {
        has("power_supply/hid-1-battery", files);
        let [(at, battery)] = &read(&mice)[..] else {
            panic!("one battery")
        };
        assert_eq!(*at, place);
        battery.map(|b| (b.percent, b.level, b.charging))
    };
    use BatteryLevel::{Critical, Good, Low};
    for (files, expected) in [
        (
            ["Battery", "Discharging", "62", ""],
            Some((Some(62), None, false)),
        ),
        (
            ["Battery", "Charging", "5", "Low"],
            Some((Some(5), Some(Low), true)),
        ),
        // It is away, and this is what it said last.
        (
            ["Battery", "Unknown", "40", "Unknown"],
            Some((Some(40), None, false)),
        ),
        (
            ["Battery", "Discharging", "", "Normal"],
            Some((None, Some(Good), false)),
        ),
        (
            ["Battery", "Discharging", "0", "Critical"],
            Some((Some(0), Some(Critical), false)),
        ),
        // It has not said anything yet.
        (["Battery", "Unknown", "0", ""], None),
        (["Battery", "", "", ""], None),
        (["Battery", "Discharging", "101", "nonsense"], None),
    ] {
        assert_eq!(says(files), expected, "{files:?}");
    }
    fs::remove_file(folders.dev.join("input/event3")).unwrap();
    mice.look();
    assert!(
        mice.batteries().is_none(),
        "the G502 X PLUS tells us itself"
    );
}

/// It comes from the mouse, and goes to a terminal and a window.
#[test]
fn a_name_with_orders_for_the_terminal() {
    let folders = computer("evil-name");
    made_up::and_a_cheap_mouse(&folders).unwrap();
    let name = folders.sys.join("class/input/event3/device/name");
    fs::write(name, "Mouse\u{1b}]0;owned\u{7}\u{202e}x\n").unwrap();
    let found = look(&folders);
    let plain = "Mouse\\u{1b}]0;owned\\u{7}\\u{202e}x";
    assert_eq!(found.mice[1].name, plain);
    let seen = LinuxMice::new(folders).look();
    assert_eq!(seen[1].mouse.name, plain);
}

/// It is no mouse of ours, and neither is the mouse that it says to be as well.
#[test]
fn touchpads() {
    let folders = computer("touchpads");
    made_up::and_a_cheap_mouse(&folders).unwrap();
    made_up::and_a_touchpad_with_a_mouse(&folders).unwrap();
    let found = look(&folders);
    let mice: Vec<_> = found.mice.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(mice, ["Logitech G502 X PLUS", "Cheap Mouse"]);
    let mut touchpads = found.touchpads;
    touchpads.sort_by(|a, b| a.event.cmp(&b.event));
    let [external, built_in] = &touchpads[..] else {
        panic!("{touchpads:?}")
    };
    assert_eq!(built_in.event, "event9");
    let model = &built_in.model;
    assert_eq!((model.vendor, model.product), (0x093a, 0x2008));
    assert_eq!(model.name, "ASUP1205:00 093A:2008 Touchpad");
    assert_eq!(external.event, "event11");
}

#[test]
fn nothing_there() {
    let found = scan(&Folders::below(Path::new("/nowhere")), device::builtin());
    assert!(found.mice.is_empty() && found.receivers.is_empty());
}

#[test]
fn what_the_person_may_not_use() {
    let folders = computer("permission");
    let mouse = look(&folders).mice.remove(0);
    fs::write(folders.dev.join("hidraw2"), "").unwrap();
    assert_eq!(
        mouse.forbidden(&folders),
        [""; 0].map(std::path::PathBuf::from)
    );
    // Root may use everything.
    let input = folders.dev.join("input/event5");
    fs::set_permissions(&input, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::File::open(&input).is_err() {
        assert_eq!(mouse.forbidden(&folders), [input]);
    }
    fs::remove_file(folders.dev.join("uinput")).unwrap();
    assert!(
        mouse
            .forbidden(&folders)
            .contains(&folders.dev.join("uinput"))
    );
}

/// The person is only asked for what can be done afterwards. Our udev rule leaves out what udev takes
/// for a keyboard, and nothing that we can offer changes that.
#[test]
fn mice_with_keys_that_nobody_may_open() {
    let folders = computer("with-keys");
    made_up::and_mice_with_keys(&folders).unwrap();
    let mut mice = LinuxMice::new(folders.clone());
    let mut links = || {
        let mut seen = mice.look();
        seen.retain(|s| s.mouse.name.starts_with("Mouse with"));
        [0, 1].map(|n| (seen[n].link, seen[n].is_left_out))
    };
    assert_eq!(links(), [(Link::AsksFirst, false); 2]);
    let nodes = ["event6", "event7"].map(|name| folders.dev.join("input").join(name));
    for node in &nodes {
        fs::set_permissions(node, fs::Permissions::from_mode(0o000)).unwrap();
    }
    // Root may use everything.
    if fs::File::open(&nodes[0]).is_err() {
        assert_eq!(
            links(),
            [(Link::NoPermission, true), (Link::NoPermission, false)]
        );
    }
}

#[test]
fn programs_that_would_disturb() {
    let folders = computer("rivals");
    let process = |id: &str, comm: &str, line: &str| {
        let folder = folders.proc.join(id);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("comm"), format!("{comm}\n")).unwrap();
        fs::write(folder.join("cmdline"), line.replace(' ', "\0")).unwrap();
    };
    process("1", "systemd", "/sbin/init");
    // Only about it.
    process("20", "vim", "vim /home/me/solaar");
    process("21", "python3", "python3 -u notes.py solaar");
    process("self", "solaar", "solaar");
    assert!(rivals(&folders.proc).is_empty());
    process(
        "30",
        "python3",
        "/usr/bin/python3 /usr/bin/solaar --window=hide",
    );
    process("31", "openrgb", "/usr/bin/openrgb --server");
    process(
        "32",
        "input-remapper-",
        "/usr/bin/python3 /usr/bin/input-remapper-service",
    );
    let found: Vec<_> = rivals(&folders.proc).into_iter().collect();
    assert_eq!(found, ["Input Remapper", "OpenRGB", "Solaar"]);
}

/// A program built like this one cannot reach a device, even if someone gives it the real folders.
/// Here the nodes are plain files, which would open.
#[test]
fn nothing_real_can_be_opened_from_a_test() {
    let folders = computer("not-real");
    fs::write(folders.dev.join("hidraw2"), "").unwrap();
    let clock = Arc::new(FakeClock::default());
    let (_waker, wakeup) = wake::pair().unwrap();
    let mouse = look(&folders).mice.remove(0);
    let mut access = LinuxAccess::new(folders, mouse, clock.clone(), Arc::new(wakeup));
    let deadline = clock.now() + Duration::from_secs(1);
    let native = access.native(deadline).unwrap();
    assert!(matches!(native.err(), Some(Error::Io(_))));
    let mouse = access.generic().unwrap();
    for refused in [access.source().err(), access.output(&mouse).err()] {
        let refused = refused.unwrap().to_string();
        assert!(refused.contains("without access to real mice"), "{refused}");
    }
}

/// Another device got its numbers.
#[test]
fn a_mouse_that_was_plugged_in_again_is_another_connection() {
    let folders = computer("again");
    let mut mouse = look(&folders).mice.remove(0);
    mouse.place += "5";
    let (_waker, wakeup) = wake::pair().unwrap();
    let clock = Arc::new(FakeClock::default());
    let access = LinuxAccess::new(folders, mouse, clock, Arc::new(wakeup));
    let opened = access.hidpp(Duration::from_secs(1)).unwrap();
    assert!(matches!(opened.err(), Some(Error::Gone)));
}
