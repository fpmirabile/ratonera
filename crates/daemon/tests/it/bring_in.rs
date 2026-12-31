//! All settings in one file: what is written, what is kept, and what happens when that fails. What
//! clients see of it is in `contract`.
use crate::common::*;
use crate::contract::Computer;
use ratonera_daemon::core::Core;
use ratonera_daemon::orders::{Order, Seen};
use ratonera_daemon::simulated::Simulated;
use ratonera_daemon::store::Store;
use ratonera_ipc::*;
use ratonera_model::clock::FakeClock;
use ratonera_model::*;
use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::Arc;

const MODEL: &str = "usb-1234-5678";

struct Desk {
    world: Computer,
    session: Box<dyn Session>,
}

impl Desk {
    fn new() -> Self {
        let world = Computer::new();
        let session = Host::connect(&world, Box::new(|_| {}));
        Desk { world, session }
    }

    /// One mouse is described by the person and has settings.
    fn in_use() -> Self {
        let desk = Self::new();
        fs::create_dir_all(desk.path("config/devices")).unwrap();
        let file = own_file("acme", "Acme");
        fs::write(desk.path("config/devices/acme.toml"), file.text()).unwrap();
        desk.world.look();
        let (revision, _) = desk.session.settings().unwrap();
        let settings = settings("acme");
        desk.session.set_settings(revision, settings).unwrap();
        desk
    }

    fn path(&self, name: &str) -> PathBuf {
        self.world.dir().join(name)
    }

    fn all(&self) -> AllSettings {
        self.session.all_settings().unwrap()
    }

    /// Of the files below this folder.
    fn names(&self, folder: &str) -> Vec<String> {
        let files = fs::read_dir(self.path(folder)).into_iter().flatten();
        let names = files.map(|f| f.unwrap().file_name().into_string().unwrap());
        let mut names: Vec<_> = names.collect();
        names.sort();
        names
    }
}

fn own_file(id: &str, name: &str) -> DeviceSpec {
    let mouse = Simulated::any_brand().seen("1").mouse;
    let button = |code, label: &str| DescribedButton {
        button: ButtonId::Linux(code),
        label: label.into(),
        hint: None,
        at: [0.5, 0.5],
    };
    let description = Description {
        name: name.into(),
        buttons: vec![button(BTN_LEFT, "Left"), button(BTN_SIDE, "Thumb")],
    };
    DeviceSpec {
        id: id.into(),
        ..description.file(&mouse).unwrap()
    }
}

fn settings(model: &str) -> Settings {
    let part = profile("default", &[(BTN_SIDE, key(A))]);
    document(model, config(vec![part]))
}

fn core(dir: &Dir) -> Core {
    let store = Store::new(&dir.0.join("config"), &dir.0.join("state"));
    Core::new(Arc::new(FakeClock::default()), store)
}

/// For the same mouse, under another name.
fn others() -> AllSettings {
    AllSettings {
        settings: settings("other"),
        own_files: vec![own_file("other", "Other")],
    }
}

#[test]
fn to_another_computer() {
    let here = Desk::in_use();
    let key = here.world.state().mice[1].key;
    here.session.set_desktop_speed(key, 5).unwrap();
    let text = here.all().text(None);
    // Not where anything is, nor what the desktop had for this mouse before.
    let folder = here.world.dir().display().to_string();
    assert!(!text.contains(&folder), "{text}");
    assert!(!here.names("state").is_empty());
    for word in ["speed", "before", "place", "decided", "keys"] {
        assert!(!text.contains(word), "{word}: {text}");
    }

    let there = Desk::new();
    let all = AllSettings::parse(&text, None).unwrap();
    there.session.bring_in(all).unwrap();
    assert_eq!(there.all(), here.all());
    let mouse = &there.world.state().mice[1];
    assert_eq!(mouse.mouse.name, "Acme");
    assert!(
        mouse.in_use.is_some() && mouse.troubles.is_empty(),
        "{mouse:?}"
    );
    assert_eq!(mouse.speed.desktop, Some(0));
}

#[test]
fn the_old_ones_are_kept() {
    let desk = Desk::in_use();
    let before = desk.all();
    let mut kept = vec![];
    // One in each second would be kept too.
    for n in 0..3 {
        kept.push(desk.session.bring_in(others()).unwrap());
        assert_eq!(desk.all(), others(), "{n}");
        desk.session.bring_in(before.clone()).unwrap();
    }
    kept.sort();
    kept.dedup();
    assert_eq!(kept.len(), 3);
    let home = std::env::home_dir();
    for file in kept {
        let text = fs::read_to_string(&file).unwrap();
        assert_eq!(AllSettings::parse(&text, home.as_deref()).unwrap(), before);
        let mode = fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "for nobody else");
    }
    // Those with a mistake too, and what is written beside the values.
    let mine = "# for my left hand\n";
    let text = mine.to_owned() + &own_file("acme", "Acme").text();
    fs::write(desk.path("config/devices/acme.toml"), text).unwrap();
    fs::write(desk.path("config/devices/wrong.toml"), mine).unwrap();
    desk.session.bring_in(others()).unwrap();
    assert_eq!(desk.all(), others());
    assert!(desk.world.state().troubles.is_empty());
    let old = |n: &String| {
        let text = fs::read_to_string(desk.path("config/devices").join(n)).unwrap();
        n.contains(".old") && text.starts_with(mine)
    };
    let names = desk.names("config/devices");
    assert_eq!(names.iter().filter(|n| old(n)).count(), 2, "{names:?}");
}

/// Whatever cannot be written, everything stays as it was.
#[test]
fn if_it_fails_nothing_has_changed() {
    let desk = Desk::in_use();
    let before = desk.all();
    for (folder, says) in [
        ("state/backups", "Nothing has changed"),
        ("config/devices", ""),
        ("config", "not saved"),
    ] {
        let lock = |mode| fs::set_permissions(desk.path(folder), Permissions::from_mode(mode));
        fs::create_dir_all(desk.path(folder)).unwrap();
        let files = desk.names("config/devices");
        let kept = desk.names("state/backups");
        lock(0o500).unwrap();
        let failed = desk.session.bring_in(others()).unwrap_err();
        lock(0o700).unwrap();
        assert!(
            matches!(&failed, Error::Failed(why) if why.contains(says)),
            "{failed}"
        );
        assert_eq!(desk.names("config/devices"), files);
        assert_eq!(desk.names("state/backups"), kept);
        assert_eq!(desk.all(), before);
        assert!(desk.world.state().mice[1].in_use.is_some());
    }
}

/// So many macros of `steps` steps each, of the kind that takes the most room in a file.
fn long_macros(macros: usize) -> Vec<Macro> {
    let of = |n| Macro {
        id: format!("m{n}"),
        name: "Long".into(),
        mode: MacroMode::Once,
        steps: vec![MacroStep::Delay { ms: 1 }; 500],
    };
    (0..macros).map(of).collect()
}

#[test]
fn many_long_macros_come_back_too() {
    let desk = Desk::in_use();
    let (revision, mut settings) = desk.session.settings().unwrap();
    // About as much as the bus carries.
    settings.macros = long_macros(80);
    desk.session.set_settings(revision, settings).unwrap();
    let before = desk.all();
    let file = desk.path("mine.toml");
    save_settings(&*desk.session, &file, false).unwrap();
    assert_eq!(read_settings(&*desk.session, &file).unwrap(), before);
    let kept = desk.session.bring_in(others()).unwrap();
    let kept = read_settings(&*desk.session, kept.as_ref()).unwrap();
    assert_eq!(kept, before);
}

/// A file that was written by hand can have more. Without a way back nothing is brought in.
#[test]
fn what_cannot_be_kept_is_not_replaced() {
    let desk = Desk::in_use();
    let (revision, mut settings) = desk.session.settings().unwrap();
    settings.macros = long_macros(200);
    desk.session.set_settings(revision, settings).unwrap();
    let (before, kept) = (desk.all(), desk.names("state/backups"));
    let failed = desk.session.bring_in(others()).unwrap_err().to_string();
    assert!(failed.starts_with("Nothing has changed"), "{failed}");
    assert!(failed.contains("too large"), "{failed}");
    assert_eq!(desk.all(), before);
    assert_eq!(desk.names("state/backups"), kept);
    let file = desk.path("mine.toml");
    let failed = save_settings(&*desk.session, &file, false).unwrap_err();
    assert!(failed.contains("too large") && !file.exists(), "{failed}");
}

#[test]
fn a_device_file_that_is_too_large_is_refused() {
    let desk = Desk::in_use();
    let before = desk.all();
    let mut all = others();
    let ids = (0..8000).map(|n| format!("4321:{n:04x}"));
    all.own_files[0].matches.usb.extend(ids);
    let refused = desk.session.bring_in(all).unwrap_err();
    assert!(matches!(&refused, Error::Refused(why) if why.contains("too big")));
    assert_eq!(desk.all(), before);
}

#[test]
fn a_settings_file_that_cannot_be_used_is_not_lost() {
    let desk = Desk::in_use();
    fs::write(desk.path("config/settings.toml"), "version = 99\n").unwrap();
    let refused = desk.session.bring_in(others()).unwrap_err();
    assert!(refused.to_string().contains("newer Ratonera"), "{refused}");
    assert_eq!(desk.names("config/devices"), ["acme.toml"]);

    fs::write(desk.path("config/settings.toml"), "a mistake").unwrap();
    desk.session.bring_in(others()).unwrap();
    assert_eq!(desk.all(), others());
    let names = desk.names("config");
    let broken = names.iter().find(|n| n.contains("broken")).unwrap();
    let text = fs::read_to_string(desk.path("config").join(broken)).unwrap();
    assert_eq!(text, "a mistake");
}

/// Its buttons have other names in the settings now, which only the new file knows. So it hears
/// nothing before the next look has found that.
#[test]
fn a_mouse_with_another_file_waits_for_the_next_look() {
    let dir = Dir::new();
    let mut core = core(&dir);
    core.seen(vec![Simulated::any_brand().seen("1")]);
    let mut all = others();
    let part = all.settings.mice.get_mut("other").unwrap();
    let part = part.get_mut(&DESKTOP).unwrap();
    part.buttons = [("back".into(), key(A))].into();
    // It has the same name with and without its file.
    all.own_files[0].id = MODEL.into();
    let part = all.settings.mice.remove("other").unwrap();
    all.settings.mice.insert(MODEL.into(), part);
    core.take_orders();
    core.bring_in(all).unwrap();
    assert_eq!(core.state().mice[0].troubles, []);
    assert_eq!(core.take_orders(), [Order::Look]);
}

/// Its owner has to say yes on this computer, whatever a file says.
#[test]
fn a_mouse_with_keys_is_still_asked_about() {
    let dir = Dir::new();
    let mut core = core(&dir);
    let seen = Seen {
        link: Link::AsksFirst,
        ..Simulated::any_brand().seen("1")
    };
    core.seen(vec![seen]);
    core.bring_in(AllSettings {
        settings: settings(MODEL),
        ..AllSettings::default()
    })
    .unwrap();
    let mouse = core.state().mice.remove(0);
    assert_eq!((mouse.link, mouse.in_use), (Link::AsksFirst, None));
    let starts = |o: &Order| matches!(o, Order::Start { .. });
    assert!(!core.take_orders().iter().any(starts));
}
