//! "Set up buttons": the person's own device files, and looking for the buttons of a mouse.
use crate::common::*;
use crate::contract::Computer;
use ratonera_daemon::core::Core;
use ratonera_daemon::linux::{Folders, LinuxAccess, LinuxMice, scan, scan_to_hand_back};
use ratonera_daemon::orders::{Order, Rest, Seen};
use ratonera_daemon::own_files::{self, OwnFile};
use ratonera_daemon::shell::Mice;
use ratonera_daemon::simulated::Simulated;
use ratonera_daemon::store::Store;
use ratonera_daemon::{Command, End, Notice, Status, made_up};
use ratonera_ipc::*;
use ratonera_model::clock::{Clock, FakeClock, SystemClock};
use ratonera_model::ipc::MouseKey;
use ratonera_model::*;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path as FilePath, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const FIRST: MouseKey = MouseKey(1);
const MODEL: &str = "usb-1234-5678";

/// The left and the back button.
fn description(name: &str) -> Description {
    let button = |code, label: &str| DescribedButton {
        button: ButtonId::Linux(code),
        label: label.into(),
        hint: None,
        at: [0.5, 0.5],
    };
    Description {
        name: name.into(),
        buttons: vec![button(BTN_LEFT, "Left"), button(BTN_SIDE, "Thumb")],
    }
}

/// For the mouse of `Simulated::any_brand`.
fn file(id: &str, name: &str) -> DeviceSpec {
    let mouse = Simulated::any_brand().seen("1").mouse;
    let file = description(name).file(&mouse).unwrap();
    DeviceSpec {
        id: id.into(),
        ..file
    }
}

fn write(folder: &FilePath, file: &DeviceSpec) -> PathBuf {
    fs::create_dir_all(folder).unwrap();
    let path = folder.join(format!("{}.toml", file.id));
    fs::write(&path, file.text()).unwrap();
    path
}

/// The core, and a look at one mouse by a maker nobody knows whenever it asks for one.
struct Test {
    core: Core,
    clock: FakeClock,
    dir: Dir,
}

impl Test {
    fn new() -> Self {
        Self::on(Dir::new())
    }

    fn on(dir: Dir) -> Self {
        let clock = FakeClock::default();
        let store = Store::new(&dir.0.join("config"), &dir.0.join("state"));
        let core = Core::new(Arc::new(clock.clone()), store);
        let mut test = Test { core, clock, dir };
        test.look();
        test
    }

    fn look(&mut self) {
        let own = self.core.own_files(own_files::read_all(&self.devices()));
        self.core.seen(vec![self.sim(&own).seen("1")]);
    }

    /// `change` happens while the mouse is unplugged, or while the service does not run.
    fn meanwhile(mut self, is_off: bool, change: impl FnOnce(&Self)) -> Self {
        self.core.seen(vec![]);
        change(&self);
        if is_off {
            return Self::on(self.dir);
        }
        self.look();
        self
    }

    fn sim(&self, own: &[DeviceSpec]) -> Simulated {
        Simulated::any_brand().described(own)
    }

    fn orders(&mut self) -> Vec<Order> {
        let orders = self.core.take_orders();
        if orders.contains(&Order::Look) {
            self.look();
            return orders.into_iter().chain(self.orders()).collect();
        }
        orders
    }

    fn mouse(&self) -> MouseState {
        self.core.state().mice.remove(0)
    }

    fn devices(&self) -> PathBuf {
        self.dir.0.join("config/devices")
    }

    fn names(&self) -> Vec<String> {
        let files = fs::read_dir(self.devices()).unwrap();
        let names = files.map(|f| f.unwrap().file_name().into_string().unwrap());
        let mut names: Vec<_> = names.collect();
        names.sort();
        names
    }
}

fn restarts(orders: &[Order]) -> usize {
    let is_start = |o: &&Order| matches!(o, Order::Start { .. });
    orders.iter().filter(is_start).count()
}

#[test]
fn a_mistake_concerns_only_its_own_file() {
    let dir = Dir::new();
    let folder = dir.0.join("devices");
    assert!(own_files::read_all(&folder).is_empty(), "no such folder");
    let good = file("b-good", "Good");
    write(&folder, &good);
    // The same mouse again, and the name of one of ours.
    write(&folder, &file("c-twin", "Twin"));
    let mut taken = file("g502-x-plus", "Mine");
    taken.matches.usb = vec!["1234:9999".into()];
    write(&folder, &taken);
    fs::write(folder.join("a-wrong.toml"), good.text()).unwrap();
    fs::write(folder.join("d-many.toml"), "nmae = 1\nstatus = \"x\"\n").unwrap();
    fs::write(folder.join("e-binary.toml"), [0xff, 0xfe]).unwrap();
    fs::write(folder.join("f-big.toml"), " ".repeat(300_000)).unwrap();
    fs::create_dir(folder.join("h-folder.toml")).unwrap();
    // Whoever opens it waits for ever.
    let pipe = std::process::Command::new("mkfifo")
        .arg(folder.join("i-pipe.toml"))
        .status();
    assert!(pipe.unwrap().success());
    // Not device files.
    for name in [".b.toml", "b.toml.old", "b.toml~", "notes.txt"] {
        fs::write(folder.join(name), "?").unwrap();
    }
    let all = own_files::read_all(&folder);
    let wrong = |name: &str| {
        let is_it = |f: &&OwnFile| f.path.file_name().unwrap().to_str() == Some(name);
        let found = all.iter().find(is_it).expect(name);
        found.spec.clone().unwrap_err().0
    };
    assert_eq!(all.len(), 9);
    let used: Vec<_> = all.iter().filter_map(|f| f.spec.clone().ok()).collect();
    assert_eq!(used, [good]);
    assert!(wrong("a-wrong.toml")[0].contains("b-good.toml"));
    assert!(wrong("c-twin.toml")[0].contains("b-good.toml"));
    assert!(wrong("g502-x-plus.toml")[0].contains("another mouse"));
    assert!(wrong("d-many.toml").len() >= 4);
    assert_eq!(wrong("e-binary.toml").len(), 1);
    assert!(wrong("f-big.toml")[0].contains("too big"));
    assert_eq!(wrong("h-folder.toml").len(), 1);
    assert_eq!(wrong("i-pipe.toml").len(), 1);

    let mut t = Test::new();
    fs::rename(&folder, dir.0.join("config")).unwrap();
    fs::create_dir_all(t.dir.0.join("config")).unwrap();
    fs::rename(dir.0.join("config"), t.devices()).unwrap();
    t.look();
    assert_eq!(t.mouse().mouse.name, "Good");
    let troubles = t.core.state().troubles;
    assert_eq!(troubles.len(), 8);
    assert!(troubles.iter().all(|t| t.fix == Some(Fix::LookAgain)));
    assert!(t.mouse().troubles.is_empty());
}

/// Without a restart of the service, and the same settings go on.
#[test]
fn a_file_that_changes_counts_at_once() {
    let mut t = Test::new();
    let config = config(vec![profile("default", &[(BTN_SIDE, key(A))])]);
    let revision = t.core.state().revision;
    let settings = document(MODEL, config);
    t.core.set_settings(revision, settings).unwrap();
    t.orders();
    let path = write(&t.devices(), &file(MODEL, "One"));
    t.look();
    assert_eq!(restarts(&t.orders()), 1);
    let now = t.mouse();
    assert_eq!((now.mouse.name.as_str(), now.configured), ("One", true));
    assert!(now.troubles.is_empty());
    // The same again is no change.
    t.look();
    assert_eq!(restarts(&t.orders()), 0);
    write(&t.devices(), &file(MODEL, "Two"));
    t.look();
    assert_eq!(restarts(&t.orders()), 1);
    assert_eq!(t.mouse().mouse.name, "Two");
    // Now it has a mistake, so the mouse is as without a file, and works.
    fs::write(&path, "name = \"Three\"").unwrap();
    t.look();
    assert_eq!(restarts(&t.orders()), 1);
    let now = t.mouse();
    assert_eq!(now.mouse.name, "Some mouse");
    assert_eq!(
        (now.described_by, now.configured),
        (DescribedBy::Nobody, true)
    );
    assert_eq!(t.core.state().troubles.len(), 1);

    // Another id, chosen by hand. While nobody may use the mouse it is not opened.
    fs::remove_file(path).unwrap();
    write(&t.devices(), &file("acme", "Four"));
    t.core.rest(Rest::Sleep, true);
    t.orders();
    t.look();
    assert_eq!(t.orders(), [Order::End(FIRST)]);
    assert!(t.core.all_rest());
    t.core.rest(Rest::Sleep, false);
    assert_eq!(restarts(&t.orders()), 1);
    assert!(
        t.mouse().configured,
        "they are for this mouse, whatever its id"
    );
}

/// What is written by hand around it stays, whatever happens to the file.
#[test]
fn adding_and_forgetting_lose_nothing() {
    let mut t = Test::new();
    fs::create_dir_all(t.devices()).unwrap();
    let path = t.devices().join(format!("{MODEL}.toml"));
    fs::write(&path, "half a file").unwrap();
    t.core.add_mouse(FIRST, &description("One")).unwrap();
    t.orders();
    let names = t.names();
    assert_eq!(names.len(), 2);
    let copy = t.devices().join(&names[1]);
    assert!(
        names[1].starts_with("usb-1234-5678.toml.broken-"),
        "{names:?}"
    );
    assert_eq!(fs::read_to_string(copy).unwrap(), "half a file");
    let by = DescribedBy::Person {
        file: path.display().to_string(),
        replaces_ours: false,
    };
    assert_eq!(t.mouse().described_by, by);

    // One with an id of its own, whose settings and speed belong to the mouse and not to the file.
    fs::remove_file(path).unwrap();
    write(&t.devices(), &file("acme", "Acme"));
    t.look();
    let mut part = MouseProfile::default();
    part.buttons.insert("back".into(), Action::Disabled);
    let mut settings = t.core.settings().1;
    settings
        .mice
        .insert("acme".into(), [(DESKTOP, part)].into());
    let revision = t.core.state().revision;
    t.core.set_settings(revision, settings).unwrap();
    t.core.desktop_speed(Some(FIRST), Some(0.3));
    t.core.set_desktop_speed(FIRST, -5).unwrap();
    t.core.forget_mouse(FIRST).unwrap();
    t.orders();
    assert!(t.names().contains(&"acme.toml.old".to_owned()));
    let settings = t.core.settings().1;
    let back = &settings.mice[MODEL][&DESKTOP].buttons;
    assert_eq!(back[&ButtonId::Linux(BTN_SIDE)], Action::Disabled);
    assert!(!settings.mice.contains_key("acme"));
    assert_eq!(t.mouse().speed.desktop_before, Some(3));
    // As the next service finds it.
    t = Test::on(t.dir);
    t.core.desktop_speed(Some(FIRST), Some(-0.5));
    assert_eq!(t.mouse().speed.desktop_before, Some(3));
    assert!(t.mouse().configured);
}

#[test]
fn a_file_that_cannot_be_written() {
    let mut t = Test::new();
    fs::create_dir_all(t.dir.0.join("config")).unwrap();
    fs::write(t.devices(), "in the way").unwrap();
    let before = t.core.state();
    t.orders();
    let failed = t.core.add_mouse(FIRST, &description("One"));
    assert!(matches!(failed, Err(Error::Failed(_))), "{failed:?}");
    assert_eq!(t.orders(), []);
    assert_eq!(t.core.state(), before);
}

/// Nobody else waits for it, and the state still fits through the bus.
#[test]
fn the_worst_file_of_the_greatest_size() {
    let mut t = Test::new();
    let key = "k".repeat(1000);
    let texts = [
        "=\n",
        "[[buttons]]\n",
        "buttons = [[]]\n",
        "x = [",
        &format!("{key} = 1\n"),
        &format!("[[leds]]\nid = \"{key}\"\n"),
    ];
    fs::create_dir_all(t.devices()).unwrap();
    for (n, text) in texts.iter().enumerate() {
        let mut text = text.repeat(own_files::MAX_BYTES as usize / text.len());
        // Every key once.
        if text.starts_with('k') {
            let lines = text.lines().enumerate();
            text = lines
                .map(|(n, line)| format!("{n}{}\n", &line[4..]))
                .collect();
        }
        let path = t.devices().join(format!("{n}.toml"));
        fs::write(&path, &text).unwrap();
        let start = std::time::Instant::now();
        let Problems(found) = own_files::read(&path).unwrap_err();
        // Without a limit it is more than half a minute.
        assert!(start.elapsed() < 10 * S, "{n}: {:?}", start.elapsed());
        assert!(found.len() <= Problems::MOST + 1, "{n}: {}", found.len());
        assert!(found.iter().all(|f| f.len() < 1000), "{n}: {found:?}");
    }
    for n in 0..100 {
        fs::write(t.devices().join(format!("more-{n}.toml")), "=").unwrap();
    }
    t.look();
    let troubles = t.core.state().troubles;
    assert_eq!(troubles.len(), 11, "{}", troubles.len());
    let last = &troubles.last().unwrap().found;
    assert!(last.contains("96 more"), "{last}");
    let texts = troubles.iter().map(|t| t.found.len() + t.advice.len());
    assert!(texts.sum::<usize>() < 16 * 1024);
}

/// The names that mice without a file have are names of mice too.
#[test]
fn a_file_with_the_number_of_another_mouse() {
    let mut t = Test::new();
    let mut other = file("usb-1234-9999", "Mine");
    let path = write(&t.devices(), &other);
    let Problems(found) = own_files::read(&path).unwrap_err();
    assert!(found[0].contains("another mouse"), "{found:?}");
    fs::remove_file(path).unwrap();
    // Behind a receiver, or one of several numbers that it has.
    for (id, usb, bluetooth, receiver, is_right) in [
        ("usb-1234-9999", "1234:9999", "", "", true),
        ("usb-1234-9999", "", "", "1234:9999", true),
        ("usb-1234-9999", "1234:5678", "1234:9999", "", false),
        ("bluetooth-1234-9999", "1234:5678", "1234:9999", "", true),
        ("bluetooth-1234-9999", "1234:9999", "", "", false),
        ("usb-1234-99999", "1234:5678", "", "", true),
    ] {
        let list = |id: &str| {
            (!id.is_empty())
                .then(|| id.to_owned())
                .into_iter()
                .collect()
        };
        other.id = id.into();
        other.matches.usb = list(usb);
        other.matches.bluetooth = list(bluetooth);
        other.matches.receiver = list(receiver);
        let path = write(&t.devices(), &other);
        assert_eq!(own_files::read(&path).is_ok(), is_right, "{id} {usb}");
        fs::remove_file(path).unwrap();
    }
    // One that is in the way when this mouse is added stays, as a copy.
    let mut other = file(MODEL, "Another");
    other.matches.usb = vec!["1234:9999".into()];
    write(&t.devices(), &other);
    t.look();
    t.core.add_mouse(FIRST, &description("One")).unwrap();
    t.orders();
    assert_eq!(t.mouse().mouse.name, "One");
    let names = t.names();
    assert_eq!(names.len(), 2, "{names:?}");
    let copy = fs::read_to_string(t.devices().join(&names[1])).unwrap();
    assert_eq!(copy, other.text());
}

impl Test {
    /// The back button of this model does something else.
    fn change(&mut self, model: &str) {
        let config = config(vec![profile("default", &[(BTN_SIDE, key(A))])]);
        let (revision, mut settings) = self.core.settings();
        settings.mice.extend(document(model, config).mice);
        self.core.set_settings(revision, settings).unwrap();
        self.orders();
    }

    fn models(&mut self) -> Vec<String> {
        self.core.settings().1.mice.into_keys().collect()
    }
}

fn allow(folder: &FilePath, is_allowed: bool) {
    let mode = if is_allowed { 0o755 } else { 0o555 };
    fs::set_permissions(folder, fs::Permissions::from_mode(mode)).unwrap();
}

/// Root may write anywhere.
fn is_kept_out(folder: &FilePath) -> bool {
    let probe = folder.join("probe");
    let is_out = fs::write(&probe, "").is_err();
    let _ = fs::remove_file(probe);
    is_out
}

#[test]
fn forgetting_does_all_or_nothing() {
    // The folder with the file, and that of the settings.
    for folder in ["config/devices", "config"] {
        let mut t = Test::new();
        let path = write(&t.devices(), &file("acme", "Acme"));
        t.look();
        t.change("acme");
        let before = (t.core.state(), t.core.settings(), t.names());
        let folder = t.dir.0.join(folder);
        allow(&folder, false);
        if is_kept_out(&folder) {
            let failed = t.core.forget_mouse(FIRST);
            assert!(matches!(failed, Err(Error::Failed(_))), "{failed:?}");
            t.look();
            t.orders();
            assert!(path.exists());
            let after = (t.core.state(), t.core.settings(), t.names());
            assert_eq!(after, before);
        }
        allow(&folder, true);
        t.core.forget_mouse(FIRST).unwrap();
        t.orders();
        assert_eq!(t.models(), [MODEL]);
        assert!(t.mouse().configured);
    }
}

/// A file that is a link to one elsewhere: nobody is told when that changes.
#[test]
fn what_was_written_by_hand_meanwhile() {
    let mut t = Test::new();
    let mut acme = file("acme", "Acme");
    let elsewhere = write(&t.dir.0.join("elsewhere"), &acme);
    fs::create_dir_all(t.devices()).unwrap();
    symlink(&elsewhere, t.devices().join("acme.toml")).unwrap();
    t.look();
    t.orders();
    acme.matches.usb.push("1234:5679".into());
    acme.buttons[1].hint = Some("by hand".into());
    fs::write(&elsewhere, acme.text()).unwrap();
    for _ in 0..2 {
        let refused = t.core.add_mouse(FIRST, &description("Two"));
        assert!(matches!(refused, Err(Error::Refused(_))), "{refused:?}");
    }
    let refused = t.core.forget_mouse(FIRST);
    assert!(matches!(refused, Err(Error::Refused(_))), "{refused:?}");
    assert_eq!(fs::read_to_string(&elsewhere).unwrap(), acme.text());
    // It looks by itself, and then the person knows what is in there.
    assert!(t.orders().contains(&Order::Look));
    assert_eq!(t.mouse().mouse.spec, Some(acme.clone()));
    t.core.add_mouse(FIRST, &description("Two")).unwrap();
    t.orders();
    let now = t.mouse().mouse.spec.unwrap();
    assert_eq!((now.name.as_str(), now.matches), ("Two", acme.matches));

    // One that somebody has just made.
    let mut t = Test::new();
    let path = write(&t.devices(), &file("acme", "By hand"));
    let refused = t.core.add_mouse(FIRST, &description("One"));
    assert!(matches!(refused, Err(Error::Refused(_))), "{refused:?}");
    t.orders();
    assert_eq!(t.mouse().mouse.name, "By hand");
    // And one that is gone.
    fs::remove_file(path).unwrap();
    assert!(t.core.forget_mouse(FIRST).is_err());
    t.orders();
    assert_eq!(t.mouse().described_by, DescribedBy::Nobody);
}

/// By hand, as in docs/adding-a-mouse.md: the file has another id than the mouse had before.
#[test]
fn settings_go_with_the_mouse() {
    let mut t = Test::new();
    t.change(MODEL);
    t.core.desktop_speed(Some(FIRST), Some(0.3));
    t.core.set_desktop_speed(FIRST, -5).unwrap();
    let path = write(&t.devices(), &file("acme", "Acme"));
    // While the service does not run.
    t = Test::on(t.dir);
    t.core.desktop_speed(Some(FIRST), Some(-0.5));
    assert!(t.mouse().configured);
    assert_eq!(t.mouse().speed.desktop_before, Some(3));
    assert_eq!(t.models(), ["acme"]);
    // By the names in that file.
    let (revision, mut settings) = t.core.settings();
    let part = settings.change("acme", &DESKTOP);
    part.buttons = [("back".into(), Action::Disabled)].into();
    t.core.set_settings(revision, settings).unwrap();
    // It gets another name, then a mistake, and then it is gone.
    write(&t.devices(), &file("acme-two", "Acme"));
    fs::remove_file(path).unwrap();
    t.look();
    assert!(t.mouse().configured);
    assert_eq!(t.models(), ["acme-two"]);
    fs::write(t.devices().join("acme-two.toml"), "half a file").unwrap();
    t.look();
    let settings = t.core.settings().1;
    let back = &settings.mice[MODEL][&DESKTOP].buttons;
    assert_eq!(back[&ButtonId::Linux(BTN_SIDE)], Action::Disabled);
    assert_eq!(settings.mice.len(), 1);
    assert!(t.mouse().configured && t.mouse().troubles.is_empty());
}

/// The same, with nobody there to see how the file changes.
#[test]
fn settings_find_a_mouse_whose_file_changed_meanwhile() {
    for is_off in [false, true] {
        let mut t = Test::new();
        t.change(MODEL);
        t = t.meanwhile(is_off, |t| drop(write(&t.devices(), &file("acme", "Acme"))));
        assert_eq!(
            (t.models(), t.mouse().configured),
            (vec!["acme".into()], true)
        );
        // By the names in that file.
        let (revision, mut settings) = t.core.settings();
        settings.change("acme", &DESKTOP).buttons = [("back".into(), Action::Disabled)].into();
        t.core.set_settings(revision, settings).unwrap();
        t.core.desktop_speed(Some(t.mouse().key), Some(0.3));
        t.core.set_desktop_speed(t.mouse().key, -5).unwrap();
        t = t.meanwhile(is_off, |t| {
            fs::remove_file(t.devices().join("acme.toml")).unwrap();
            write(&t.devices(), &file("acme-two", "Acme"));
        });
        assert_eq!(
            (t.models(), t.mouse().configured),
            (vec!["acme-two".into()], true)
        );
        assert!(t.mouse().troubles.is_empty(), "{:?}", t.mouse().troubles);
        t = t.meanwhile(is_off, |t| {
            fs::remove_file(t.devices().join("acme-two.toml")).unwrap();
        });
        assert_eq!(
            (t.models(), t.mouse().configured),
            (vec![MODEL.into()], true)
        );
        let back = &t.core.settings().1.mice[MODEL][&DESKTOP].buttons;
        assert_eq!(back[&ButtonId::Linux(BTN_SIDE)], Action::Disabled);
        t.core.desktop_speed(Some(t.mouse().key), Some(-0.5));
        assert_eq!(t.mouse().speed.desktop_before, Some(3));

        // Given back is given back, whatever the file is called afterwards.
        t = t.meanwhile(is_off, |t| drop(write(&t.devices(), &file("acme", "Acme"))));
        t.core.give_back(t.mouse().key).unwrap();
        t = t.meanwhile(is_off, |t| {
            fs::remove_file(t.devices().join("acme.toml")).unwrap();
        });
        assert!(!t.mouse().configured);
    }
}

/// The settings cannot be read at the moment when the mouse comes back under another name.
#[test]
fn settings_that_are_repaired_later_still_find_the_mouse() {
    let mut t = Test::new();
    write(&t.devices(), &file("acme", "Acme"));
    t.look();
    t.change("acme");
    let settings = t.dir.0.join("config/settings.toml");
    let good = fs::read_to_string(&settings).unwrap();
    t = t.meanwhile(true, |t| {
        fs::remove_file(t.devices().join("acme.toml")).unwrap();
        fs::write(&settings, "half a file").unwrap();
    });
    assert!(!t.mouse().configured);
    t = t.meanwhile(false, |_| fs::write(&settings, good).unwrap());
    assert_eq!(
        (t.models(), t.mouse().configured),
        (vec![MODEL.into()], true)
    );
}

/// Our file goes on being there for others of this model, so what is set for it stays too.
#[test]
fn a_file_in_place_of_ours_that_came_meanwhile() {
    let dir = Dir::new();
    let ours = device::named("g502-x-plus").unwrap();
    let new = || {
        let store = Store::new(&dir.0.join("config"), &dir.0.join("state"));
        Core::new(Arc::new(FakeClock::default()), store)
    };
    let seen = |spec: &DeviceSpec| {
        let mut seen = Simulated::g502_x_plus(&dir.0.join("sim")).seen("1");
        seen.mouse.spec = Some(spec.clone());
        seen.mouse.capabilities.buttons = Some(Buttons {
            path: Path::Native,
            remappable: ["back".into()].into(),
        });
        seen
    };
    let mut core = new();
    core.seen(vec![seen(&ours)]);
    let (revision, mut settings) = core.settings();
    settings.change(&ours.id, &DESKTOP).buttons = [("back".into(), Action::Disabled)].into();
    core.set_settings(revision, settings).unwrap();
    let mine = DeviceSpec {
        id: "my-g502".into(),
        ..ours.clone()
    };
    let mut core = new();
    core.seen(vec![seen(&mine)]);
    let models: Vec<_> = core.settings().1.mice.into_keys().collect();
    assert_eq!(models, [&ours.id, "my-g502"]);
    assert!(core.state().mice[0].configured);
    core.give_back(FIRST).unwrap();
    let mut core = new();
    core.seen(vec![seen(&mine)]);
    assert!(!core.state().mice[0].configured, "given back is given back");
}

#[test]
fn settings_that_are_there_already_stay() {
    let mut t = Test::new();
    t.change(MODEL);
    t.change("acme");
    let before = t.core.settings();
    let path = write(&t.devices(), &file("acme", "Acme"));
    t.look();
    assert_eq!(t.core.settings(), before);
    fs::remove_file(&path).unwrap();
    t.look();
    assert_eq!(t.core.settings(), before);
    // Given back is given back, also after the next start.
    write(&t.devices(), &file("acme", "Acme"));
    t.look();
    t.core.give_back(FIRST).unwrap();
    t = Test::on(t.dir);
    assert!(!t.mouse().configured);
}

/// Two mice had one file, and now it is only for one of them.
#[test]
fn settings_stay_with_the_other_mouse_too() {
    let mut t = Test::new();
    let mut acme = file("acme", "Acme");
    acme.matches.usb.push("1234:9999".into());
    write(&t.devices(), &acme);
    t.look();
    t.change("acme");
    acme.matches.usb.remove(0);
    write(&t.devices(), &acme);
    t.look();
    assert!(t.mouse().configured);
    assert_eq!(t.models(), ["acme", MODEL]);
}

#[test]
fn settings_that_cannot_go_with_the_mouse() {
    let mut t = Test::new();
    t.change(MODEL);
    let config = t.dir.0.join("config");
    write(&t.devices(), &file("acme", "Acme"));
    allow(&config, false);
    if is_kept_out(&config) {
        t.look();
        assert!(!t.mouse().configured);
        let troubles = t.mouse().troubles;
        assert!(troubles[0].advice.contains(MODEL), "{troubles:?}");
    }
    allow(&config, true);
    // A file with a mistake is the person's to repair, and not to be replaced by the way.
    let mut t = Test::new();
    t.change(MODEL);
    let settings = t.dir.0.join("config/settings.toml");
    fs::write(&settings, "half a file").unwrap();
    t = Test::on(t.dir);
    write(&t.devices(), &file("acme", "Acme"));
    t.look();
    assert_eq!(fs::read_to_string(settings).unwrap(), "half a file");
}

/// The earlier ones may have been written by hand.
#[test]
fn every_file_that_was_taken_away_stays() {
    let mut t = Test::new();
    for name in ["One", "Two", "Three"] {
        t.core.add_mouse(FIRST, &description(name)).unwrap();
        t.orders();
        t.core.forget_mouse(FIRST).unwrap();
        t.orders();
    }
    let names = t.names().into_iter();
    let read = |name| fs::read_to_string(t.devices().join(name)).unwrap();
    let files: Vec<_> = names
        .map(|n| DeviceSpec::parse(&read(n)).unwrap())
        .collect();
    let mut kept: Vec<_> = files.iter().map(|f| f.name.as_str()).collect();
    kept.sort();
    assert_eq!(kept, ["One", "Three", "Two"]);
    assert_eq!(t.mouse().described_by, DescribedBy::Nobody);
}

/// Whoever gets a shared file can put it into the project or into their own folder.
#[test]
fn a_shared_file_can_be_used() {
    for name in ["G502 X PLUS", "USB 1234 9999", "ACME", "鼠标"] {
        let mut t = Test::new();
        t.core.add_mouse(FIRST, &description(name)).unwrap();
        t.orders();
        let shared = t.core.share_mouse(FIRST).unwrap();
        let path = shared.save(&t.dir.0.join("shared")).unwrap();
        let spec = own_files::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(spec.name, name);
    }
}

/// What stands for every mouse behind the receiver cannot have the name of one of them.
#[test]
fn a_receiver_is_no_mouse() {
    // One that only the kernel knows, and one that only we know.
    for (product, driver) in [("C5FF", "logitech-djreceiver"), ("C547", "hid-generic")] {
        let dir = Dir::new();
        let folders = Folders::below(&dir.0);
        made_up::with_a_g502(&folders).unwrap();
        made_up::and_only_a_receiver(&folders, product, driver).unwrap();
        let mut seen = LinuxMice::new(folders.clone()).look();
        seen.retain(|s| s.mouse.name == "Logitech USB Receiver");
        assert_eq!(seen.len(), 1);
        seen[0].link = Link::Connected;
        let store = Store::new(&folders.config, &folders.state);
        let mut core = Core::new(Arc::new(FakeClock::default()), store);
        core.seen(seen);
        core.take_orders();
        let client = core.connect(Box::new(|_| {}));
        for refused in [
            core.find_buttons(client, FIRST),
            core.add_mouse(FIRST, &description("Mine")),
        ] {
            let Err(Error::Refused(why)) = refused else {
                panic!("{refused:?}")
            };
            assert!(why.contains("receiver"), "{why}");
        }
        assert!(!folders.config.join("devices").exists());
    }
}

/// Whatever ends it, the last thing the mouse hears is what it has to do by the settings.
#[test]
fn looking_for_buttons_gives_everything_back() {
    type End_ = fn(&mut Test, u32);
    let ends: [(&str, bool, End_); 12] = [
        ("end", false, |t, c| t.core.end_listening(c, FIRST).unwrap()),
        ("leave", false, |t, c| t.core.leave(c)),
        ("time", true, |t, _| {
            t.clock.advance(LISTENING);
            t.core.tick();
        }),
        ("lock", true, |t, _| t.core.lock(true)),
        ("rest", true, |t, _| t.core.rest(Rest::Sleep, true)),
        ("pause", true, |t, _| t.core.pause(true)),
        ("give back", true, |t, _| {
            t.core.give_back(FIRST).map(drop).unwrap()
        }),
        ("all back", true, |t, _| {
            t.core.give_back_all().map(drop).unwrap()
        }),
        ("asleep", true, |t, _| {
            t.core.noticed(FIRST, 1, Notice::Offline)
        }),
        ("reconnect", true, |t, _| {
            t.core.fix(Fix::Reconnect(FIRST)).unwrap()
        }),
        ("unplugged", true, |t, _| t.core.seen(vec![])),
        ("failed", true, |t, _| {
            let end = End::Failed("on purpose".into());
            t.core.noticed(FIRST, 1, Notice::Ended(end));
        }),
    ];
    for (how, is_told, end) in ends {
        for (is_configured, is_watched, others) in [
            (false, false, false),
            (true, false, true),
            (true, true, false),
            (false, true, true),
        ] {
            let mut t = Test::new();
            let what = format!("{how}: {is_configured} {is_watched} {others}");
            let told = Arc::new(Mutex::new(vec![]));
            let to = told.clone();
            let client = t
                .core
                .connect(Box::new(move |event| to.lock().unwrap().push(event)));
            let watcher = t.core.connect(Box::new(|_| {}));
            if is_watched {
                t.core.watch(watcher, FIRST).unwrap();
            }
            if is_configured {
                let config = config(vec![profile("default", &[(BTN_SIDE, key(A))])]);
                let revision = t.core.state().revision;
                t.core
                    .set_settings(revision, document(MODEL, config))
                    .unwrap();
            }
            t.orders();
            t.core.find_buttons(client, FIRST).unwrap();
            let begun = t.orders();
            assert!(
                begun.contains(&Order::Send(FIRST, Command::Config(None))),
                "{what}"
            );
            assert_eq!(begun.last(), Some(&Order::Send(FIRST, Command::FindLeft)));
            if others {
                for down in [true, false] {
                    let button = ButtonId::Linux(BTN_LEFT);
                    let event = ButtonEvent { button, down };
                    t.core.noticed(FIRST, 1, Notice::Pressed(event));
                }
                let listens = Order::Send(FIRST, Command::Listen(true));
                assert_eq!(t.orders().last(), Some(&listens), "{what}");
            }
            t.core.take_news();
            end(&mut t, client);
            for (tell, event) in t.core.take_news() {
                tell(event);
            }
            let ended = told.lock().unwrap().contains(&Event::ListeningEnded);
            assert_eq!(ended, is_told, "{what}");
            let orders = t.orders();
            if how == "unplugged" {
                assert_eq!(orders.last(), Some(&Order::End(FIRST)));
                continue;
            }
            if how == "failed" {
                let is_sent = |o: &Order| matches!(o, Order::Send(..));
                assert!(!orders.iter().any(is_sent), "{what}");
                continue;
            }
            let last = |is_it: fn(&Command) -> bool| {
                let sent = orders.iter().rev().filter_map(|o| match o {
                    Order::Send(FIRST, command) => Some(command.clone()),
                    _ => None,
                });
                { sent }.find(is_it).expect(&what)
            };
            assert_eq!(
                last(|c| matches!(c, Command::Listen(_))),
                Command::Listen(false)
            );
            let watch = last(|c| matches!(c, Command::Watch(_) | Command::FindLeft));
            assert_eq!(watch, Command::Watch(is_watched), "{what}");
            let settings = t.core.settings().1;
            let real = settings.config_of(MODEL).filter(|_| how != "pause");
            assert_eq!(
                last(|c| matches!(c, Command::Config(_))),
                Command::Config(real),
                "{what}"
            );
        }
    }
}

/// The left button was already down when somebody began to look, and is let go now. That proves
/// nothing about it.
#[test]
fn half_a_click_is_no_click() {
    let mut t = Test::new();
    let client = t.core.connect(Box::new(|_| {}));
    t.core.find_buttons(client, FIRST).unwrap();
    t.orders();
    let left = |down| {
        let button = ButtonId::Linux(BTN_LEFT);
        Notice::Pressed(ButtonEvent { button, down })
    };
    t.core.noticed(FIRST, 1, left(false));
    assert_eq!(t.orders(), []);
    t.core.noticed(FIRST, 1, left(true));
    assert_eq!(t.orders(), []);
    t.core.noticed(FIRST, 1, left(false));
    assert!(!t.orders().is_empty());
}

/// A real computer keeps the serial number of a mouse beside its name. None of it may get into a
/// file that is made to be given away, nor may any other name of this one mouse.
#[test]
fn no_serial_number_in_a_file() {
    const SERIAL: &str = "SERIAL-4711";
    let dir = Dir::new();
    let folders = Folders::below(&dir.0);
    made_up::with_a_g502(&folders).unwrap();
    made_up::and_a_cheap_mouse(&folders).unwrap();
    let device = fs::canonicalize(folders.sys.join("class/input/event3/device")).unwrap();
    let hid = device.parent().unwrap().parent().unwrap();
    let phys = format!("usb-0000:00:14.0-{SERIAL}/input0");
    fs::write(device.join("uniq"), SERIAL).unwrap();
    fs::write(device.join("phys"), &phys).unwrap();
    fs::write(
        hid.join("uevent"),
        format!("HID_UNIQ={SERIAL}\nHID_PHYS={phys}\n"),
    )
    .unwrap();
    fs::write(hid.parent().unwrap().join("serial"), SERIAL).unwrap();

    let mut mice = LinuxMice::new(folders.clone());
    let store = Store::new(&folders.config, &folders.state);
    let mut core = Core::new(Arc::new(FakeClock::default()), store);
    let mut seen = mice.look();
    seen.retain(|s| s.mouse.name == "Cheap Mouse");
    // Nobody can open this one, and the test does not have to.
    seen[0].link = Link::Connected;
    let place = seen[0].place.clone();
    core.seen(seen);
    core.add_mouse(FIRST, &description("My mouse")).unwrap();
    let own = own_files::read_all(&folders.config.join("devices"));
    mice.own_files(core.own_files(own));
    let mut seen = mice.look();
    seen.retain(|s| s.mouse.name == "My mouse");
    core.seen(seen);
    let shared = core.share_mouse(FIRST).unwrap();
    let path = folders.config.join("devices/usb-1234-5678.toml");
    let file = fs::read_to_string(path).unwrap();
    let state = format!("{:?}", core.state());
    for text in [&file, &shared.text, &shared.file, &state] {
        for private in [SERIAL, "14.0", place.as_str(), "event3"] {
            assert!(!text.contains(private), "{private} in {text}");
        }
    }
    // Nothing but what the person said and what every mouse of this model has.
    assert!(file.contains("usb = [\"1234:5678\"]"), "{file}");
    // Where the file is has the person's name in it.
    assert!(!shared.text.contains(dir.0.to_str().unwrap()));
}

/// Another file than ours for a mouse that we know. The person hears which one is used.
#[test]
fn a_file_of_the_person_comes_before_ours() {
    let computer = a_g502("own-file");
    let folders = Folders::below(&computer.root);
    let mut own = device::named("g502-x-plus").unwrap();
    own.name = "Mine".into();
    own.family = None;
    own.factory_button_map = None;
    own.buttons.iter_mut().for_each(|b| b.spy_bit = None);
    own.buttons.retain(|b| b.code().is_some());
    write(&folders.config.join("devices"), &own);
    let store = Store::new(&folders.config, &folders.state);
    let mut core = Core::new(Arc::new(FakeClock::default()), store);
    let mut mice = LinuxMice::new(folders.clone());
    let own = core.own_files(own_files::read_all(&folders.config.join("devices")));
    mice.own_files(own.clone());
    let seen = mice.look();
    assert_eq!(seen[0].mouse.name, "Mine");
    core.seen(seen);
    let by = core.state().mice.remove(0).described_by;
    assert!(
        matches!(&by, DescribedBy::Person { replaces_ours: true, file } if file.ends_with("g502-x-plus.toml")),
        "{by:?}"
    );
    // It says nothing about the maker's protocol: such a file is no reason to talk to a mouse.
    assert_eq!(scan(&folders, &own).mice[0].hidpp, None);
    // What is owed to the mouse is handed back all the same, and the driver writes nothing else.
    let clock = Arc::new(SystemClock::start());
    let (_waker, wakeup) = wake::pair().unwrap();
    let mut found = scan_to_hand_back(&folders).mice.remove(0);
    found.spec = own.first().cloned();
    let access = LinuxAccess::new(folders, found, clock.clone(), Arc::new(wakeup));
    let opened = access.hidpp(clock.now() + Duration::from_secs(5)).unwrap();
    let opened = ratonera_proto::NativeMouse::mouse(&opened.unwrap()).clone();
    assert_eq!((opened.spec, opened.capabilities.buttons), (None, None));
    computer.is_as_found();
}

#[test]
fn a_file_that_was_written_by_hand() {
    let world = Computer::new();
    let folder = world.dir().join("config/devices");
    write(&folder, &file(MODEL, "By hand"));
    world.look();
    let state = world.state();
    let mouse = state
        .mice
        .iter()
        .find(|m| m.mouse.name == "By hand")
        .unwrap();
    let buttons = mouse.mouse.capabilities.buttons.as_ref().unwrap();
    assert!(buttons.remappable.contains(&"back".into()));
    assert_eq!(state.mice.len(), 2);
}

/// Consent is for the mouse and not for a file, which anybody could have given to the person.
#[test]
fn a_file_is_no_answer_to_the_question_about_keys() {
    let dir = Dir::new();
    let folders = Folders::below(&dir.0);
    made_up::with_a_g502(&folders).unwrap();
    made_up::and_mice_with_keys(&folders).unwrap();
    let mut own = file("mine", "Mine");
    own.matches.usb = vec!["1234:5679".into(), "1234:567a".into()];
    let mut mice = LinuxMice::new(folders);
    mice.own_files(vec![own]);
    let seen: Vec<Seen> = mice.look();
    let links = seen.iter().filter(|s| s.mouse.name == "Mine");
    assert_eq!(
        links.map(|s| s.link).collect::<Vec<_>>(),
        [Link::AsksFirst; 2]
    );
}

/// The run of the loop that was started last, and the DPI steps that it got.
fn begun(orders: &[Order]) -> (u32, LastSteps) {
    let start = |o: &Order| match o {
        Order::Start { run, steps, .. } => Some((*run, steps.clone())),
        _ => None,
    };
    orders.iter().rev().find_map(start).unwrap()
}

/// The mouse tells which step was chosen last on it. `None`: none any more.
fn says(t: &mut Test, run: u32, dpi: Option<u16>) -> LastSteps {
    let step = dpi.map(|dpi| LastStep {
        stage: 1,
        dpi,
        instead_of: None,
    });
    let status = Status {
        steps: step
            .map(|step| (DESKTOP.to_owned(), step))
            .into_iter()
            .collect(),
        ..Status::default()
    };
    t.core.noticed(FIRST, run, Notice::Now(status.clone()));
    status.steps
}

/// The DPI step that a button chose last, for a mouse whose file gets another id.
#[test]
fn the_last_step_goes_with_the_mouse() {
    let mut t = Test::new();
    t.change(MODEL);
    t.core.fix(Fix::Reconnect(FIRST)).unwrap();
    let chosen = says(&mut t, 1, Some(1600));
    let path = write(&t.devices(), &file("acme", "Acme"));
    t.look();
    let (run, steps) = begun(&t.orders());
    assert_eq!(steps, chosen);
    // What is known for the other name already stays, as in the settings.
    says(&mut t, run, Some(800));
    fs::remove_file(path).unwrap();
    t.look();
    assert_eq!(begun(&t.orders()).1, chosen);
}

/// The next service looks for it only under the new name.
#[test]
fn the_last_step_is_noted_under_the_new_name() {
    let mut t = Test::new();
    t.change(MODEL);
    t.core.fix(Fix::Reconnect(FIRST)).unwrap();
    let chosen = says(&mut t, 1, Some(1600));
    let wait = |t: &mut Test| {
        t.clock.advance(Duration::from_secs(10));
        t.core.tick();
    };
    wait(&mut t);
    write(&t.devices(), &file("acme", "Acme"));
    t.look();
    wait(&mut t);
    // Killed, so nothing is written at the end.
    let mut next = Test::on(t.dir);
    assert_eq!(begun(&next.orders()).1, chosen);
}

/// A name under which nothing is known any more does not keep the step from going along.
#[test]
fn a_step_that_is_gone_makes_room_for_another() {
    for by_the_person in [false, true] {
        let mut t = Test::new();
        t.change(MODEL);
        t.core.fix(Fix::Reconnect(FIRST)).unwrap();
        let chosen = says(&mut t, 1, Some(1600));
        let path = write(&t.devices(), &file("acme", "Acme"));
        t.look();
        let (run, _) = begun(&t.orders());
        says(&mut t, run, Some(1600));
        if by_the_person {
            t.core.use_saved_dpi(FIRST).unwrap();
        } else {
            // As after it was given back.
            says(&mut t, run, None);
        }
        fs::remove_file(path).unwrap();
        t.look();
        assert_eq!(begun(&t.orders()).1, chosen);
        write(&t.devices(), &file("acme", "Acme"));
        t.look();
        assert_eq!(begun(&t.orders()).1, chosen, "{by_the_person}");
    }
}

/// Services before this one have written empty ones.
#[test]
fn an_empty_place_on_the_disk_makes_room_too() {
    let mut t = Test::new();
    t.change(MODEL);
    t.core.fix(Fix::Reconnect(FIRST)).unwrap();
    let chosen = says(&mut t, 1, Some(1600));
    t.core.stop();
    let noted = t.dir.0.join("state/dpi-steps.toml");
    let text = fs::read_to_string(&noted).unwrap();
    fs::write(&noted, text + "\n[acme]\n").unwrap();
    let mut t = Test::on(t.dir);
    write(&t.devices(), &file("acme", "Acme"));
    t.look();
    assert_eq!(begun(&t.orders()).1, chosen);
}

/// Or a mouse that comes later under the old name would get a speed that was never its own.
#[test]
fn the_old_speed_is_noted_only_under_the_new_name() {
    let mut t = Test::new();
    t.core.desktop_speed(Some(FIRST), Some(0.3));
    t.core.set_desktop_speed(FIRST, -5).unwrap();
    write(&t.devices(), &file("acme", "Acme"));
    t.look();
    let speeds = fs::read_dir(t.dir.0.join("state/speeds")).unwrap();
    let names = speeds.map(|f| f.unwrap().file_name().into_string().unwrap());
    assert_eq!(names.collect::<Vec<_>>(), ["acme"]);
    assert_eq!(t.mouse().speed.desktop_before, Some(3));
}

/// Two of one model get their speed back, and a file gives them a name before both have it.
#[test]
fn a_speed_that_is_on_its_way_belongs_to_the_new_name_too() {
    let mut t = Test::new();
    let [one, other] = [1, 2].map(MouseKey);
    let look = |t: &mut Test| {
        let own = t.core.own_files(own_files::read_all(&t.devices()));
        let sim = t.sim(&own);
        t.core.seen(vec![sim.seen("1"), sim.seen("2")]);
    };
    look(&mut t);
    for key in [one, other] {
        t.core.desktop_speed(Some(key), Some(0.3));
        t.core.set_desktop_speed(key, -5).unwrap();
        t.core.speed_order_is_done(Some(key));
    }
    t.core.give_back_all().unwrap();
    write(&t.devices(), &file("acme", "Acme"));
    look(&mut t);
    t.core.speed_order_is_done(Some(one));
    t.core.desktop_speed(Some(one), Some(0.3));
    let note = t.dir.0.join("state/speeds/acme");
    assert!(note.exists(), "the other one does not have it yet");
    t.core.speed_order_is_done(Some(other));
    t.core.desktop_speed(Some(other), Some(0.3));
    assert!(!note.exists());
}
