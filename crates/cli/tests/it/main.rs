//! The program itself, in a process of its own, with a simulated mouse behind a socket.
use ratonera_daemon::linux::{self, Folders, LinuxAccess};
use ratonera_daemon::made_up;
use ratonera_fakes::{Mouse, PrivateBus};
use ratonera_ipc::fake::FakeHost;
use ratonera_ipc::{Client, Session, serve};
use ratonera_model::clock::{Clock, SystemClock};
use ratonera_model::wake;
use ratonera_proto::hidpp::{HidppMouse, restores_owed};
use ratonera_proto::{Desired, NativeMouse};
use ratonera_sim::temp;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::sync::Arc;
use std::time::Duration;

const _: () = assert!(!ratonera_model::REAL_MICE);

/// A computer with one mouse, a G502 X PLUS behind a socket.
fn a_g502(test: &str) -> Mouse {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("cli-{test}"));
    let _ = std::fs::remove_dir_all(&root);
    let folders = Folders::below(&root);
    made_up::with_a_g502(&folders).unwrap();
    Mouse::new(root, &folders.dev.join("hidraw2"), folders.state)
}

/// As a program has it that has taken it over, with its special buttons silent. Dropped, it is as
/// if that program had crashed.
fn in_use(mouse: &Mouse) -> HidppMouse {
    let folders = Folders::below(&mouse.root);
    // Without its waker every wait would end at once, so this one stays until the end.
    let (_waker, wakeup) = wake::pair().unwrap();
    let connected = linux::scan(&folders, &[]).mice.remove(0);
    let clock = Arc::new(SystemClock::start());
    let access = LinuxAccess::new(folders, connected, clock.clone(), Arc::new(wakeup));
    let soon = || clock.now() + Duration::from_secs(5);
    let mut taken = access.hidpp(soon()).unwrap().unwrap();
    taken.take_over(Desired::default()).unwrap();
    assert_ne!(mouse.sim.table(), mouse.sim.stock_table());
    taken
}

fn ratonera(mouse: &Mouse, arguments: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ratonera"));
    command
        .args(arguments)
        .env("RATONERA_ROOT", &mouse.root)
        .env("XDG_STATE_HOME", mouse.root.join("home"));
    command
}

fn said(output: &Output) -> String {
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    text(&output.stdout) + &text(&output.stderr)
}

#[test]
fn restoring_what_a_crash_has_left() {
    let mouse = a_g502("crash");
    drop(in_use(&mouse));
    assert_eq!(restores_owed(&mouse.state).unwrap(), 1);
    let restored = ratonera(&mouse, &["restore"]).output().unwrap();
    let text = said(&restored);
    assert!(
        restored.status.success() && text.contains("I read it back to be sure"),
        "{text}"
    );
    mouse.is_as_found();
    let requests = mouse.sim.requests();
    let again = ratonera(&mouse, &["restore"]).output().unwrap();
    assert!(again.status.success() && said(&again).contains("Nothing to do"));
    assert_eq!(mouse.sim.requests(), requests);
}

#[test]
fn restoring_a_mouse_that_is_still_in_use() {
    let mouse = a_g502("two");
    let in_use = in_use(&mouse);
    let mut restore = ratonera(&mouse, &["restore"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(restore.stdout.take().unwrap());
    let mut text = String::new();
    while !text.contains("Not yet") {
        assert_ne!(lines.read_line(&mut text).unwrap(), 0, "{text}");
    }
    assert!(text.contains("another Ratonera"), "{text}");
    assert!(
        !mouse.sim.is_on_its_own(),
        "not under the feet of the other one"
    );
    drop(in_use);
    lines.read_to_string(&mut text).unwrap();
    assert!(restore.wait().unwrap().success(), "{text}");
    mouse.is_as_found();
}

#[test]
fn listing_opens_nothing() {
    let mouse = a_g502("list");
    let listed = ratonera(&mouse, &["list"]).output().unwrap();
    let text = said(&listed);
    assert!(
        text.contains("Logitech G502 X PLUS (USB 046d:4099)"),
        "{text}"
    );
    assert!(text.contains("Missing: nothing"), "{text}");
    assert_eq!(mouse.sim.requests(), 0);
}

/// For whoever writes a device file by hand: everything at once, and neither a mouse nor a service.
#[test]
fn device_files_are_checked() {
    let mouse = a_g502("check");
    let check = |file: &[&str]| {
        let words = [&["check"], file].concat();
        let output = ratonera(&mouse, &words).output().unwrap();
        (output.status.success(), said(&output))
    };
    let (is_right, text) = check(&[]);
    assert!(
        is_right && text.contains("no device files of your own"),
        "{text}"
    );
    let folder = mouse.root.join("config/devices");
    std::fs::create_dir_all(&folder).unwrap();
    let ours = ratonera_model::device::named("g502-x-plus").unwrap();
    let mine = ours.text().replace(&ours.name, "Mine");
    std::fs::write(folder.join("g502-x-plus.toml"), &mine).unwrap();
    let (is_right, text) = check(&[]);
    assert!(
        is_right && text.contains(": right. It is for Mine ("),
        "{text}"
    );
    assert!(text.contains("yours is used instead"), "{text}");
    assert!(!text.contains("Look again"), "{text}");

    // Allowed, but most likely not what was meant.
    let mut odd = ours.clone();
    odd.status = ratonera_model::device::Status::Verified;
    let button = odd.buttons.iter_mut().find(|b| b.factory.is_some());
    let button = button.unwrap();
    (button.factory, button.linux_code) = (None, Some(183));
    let elsewhere = mouse.root.join("odd");
    std::fs::create_dir_all(&elsewhere).unwrap();
    let file = elsewhere.join("g502-x-plus.toml");
    std::fs::write(&file, odd.text()).unwrap();
    let (is_right, text) = check(&[file.to_str().unwrap()]);
    assert!(is_right && text.contains("183 is not the code"), "{text}");
    assert!(text.contains("\"verified\" is only for"), "{text}");

    let wrong = folder.join("wrong.toml");
    let bad = mine
        .replace("status = ", "statsu = ")
        .replace("at = [", "at = [7, ");
    std::fs::write(&wrong, bad).unwrap();
    let (is_right, text) = check(&[]);
    assert!(
        !is_right && text.contains(": right. It is for Mine ("),
        "{text}"
    );
    let (is_right, text) = check(&[wrong.to_str().unwrap()]);
    let count = text.lines().filter(|line| line.starts_with("  ")).count();
    assert!(!is_right && count > ours.buttons.len(), "{text}");
    assert!(
        text.contains(&format!("wrong.toml: {count} mistakes")),
        "{text}"
    );
    assert!(
        text.contains("statsu") && !text.contains(": right."),
        "{text}"
    );
    let (is_right, text) = check(&["/nowhere/a.toml"]);
    assert!(!is_right && text.contains("cannot be read"), "{text}");

    // The list has the names from there.
    let text = said(&ratonera(&mouse, &["list"]).output().unwrap());
    assert!(text.contains("Mine (USB 046d:4099)"), "{text}");
    assert!(text.contains("described in a file of your own"), "{text}");
    assert_eq!(mouse.sim.requests(), 0);
}

/// Installed, `ratonerad` is a link to `ratonera`.
#[test]
fn one_file_with_two_names() {
    let mouse = a_g502("names");
    let link = mouse.root.join("ratonerad");
    std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_ratonera"), &link).unwrap();
    let help = Command::new(link).arg("--help").output().unwrap();
    let text = said(&help);
    assert!(
        help.status.success() && text.starts_with("Usage: ratonerad"),
        "{text}"
    );
}

/// The window here is a script, so nothing opens.
#[test]
fn without_a_command_it_opens_the_window() {
    let mouse = a_g502("window");
    let program = mouse.root.join("ratonera");
    temp::copy_program(env!("CARGO_BIN_EXE_ratonera"), &program);
    let run = |screen: Option<&str>| {
        let mut command = Command::new(&program);
        command.env_remove("WAYLAND_DISPLAY").env_remove("DISPLAY");
        command.envs(screen.map(|name| (name, "none")));
        command.output().unwrap()
    };
    let is_help = |run: &Output| {
        assert_eq!(run.status.code(), Some(2), "{}", said(run));
        assert!(said(run).starts_with("Usage: ratonera "), "{}", said(run));
    };
    is_help(&run(Some("DISPLAY"))); // not installed

    let window = mouse.root.join("ratonera-ui");
    temp::program(&window, "#!/bin/sh\necho the window\nexit 7\n");
    for screen in ["DISPLAY", "WAYLAND_DISPLAY"] {
        let run = run(Some(screen));
        assert_eq!(
            (said(&run).as_str(), run.status.code()),
            ("the window\n", Some(7))
        );
    }
    is_help(&run(None)); // over ssh
}

/// Whoever has a package has no folder with `install.sh`, and would get a second copy by it.
#[test]
fn how_to_get_the_permission_depends_on_what_is_installed() {
    use std::os::unix::fs::PermissionsExt;
    let mouse = a_g502("permission");
    let node = mouse.root.join("dev/hidraw2");
    std::fs::set_permissions(&node, PermissionsExt::from_mode(0o000)).unwrap();
    let place = mouse.root.join("usr");
    let helpers = place.join("lib/ratonera");
    for folder in [&place.join("bin"), &helpers] {
        std::fs::create_dir_all(folder).unwrap();
    }
    let program = place.join("bin/ratonera");
    temp::copy_program(env!("CARGO_BIN_EXE_ratonera"), &program);
    let list = || {
        let mut command = Command::new(&program);
        let command = command.arg("list").env("RATONERA_ROOT", &mouse.root);
        said(&command.output().unwrap())
    };
    let text = list();
    assert!(text.contains("Missing: permission for "), "{text}");
    assert!(text.contains("sudo ./packaging/install.sh"), "{text}");
    let helper = helpers.join("give-permission");
    std::fs::write(&helper, "").unwrap();
    let text = list();
    let command = format!("sudo {}", helper.display());
    assert!(text.contains(&command), "{text}");
    assert!(!text.contains("install.sh"), "{text}");
}

/// This is the program that all tests use.
#[test]
fn without_real_mice_nothing_is_tried() {
    let mouse = a_g502("no-real");
    let run = ratonera(&mouse, &["restore"])
        .env_remove("RATONERA_ROOT")
        .output()
        .unwrap();
    let text = said(&run);
    assert!(
        !run.status.success() && text.contains("without access to real mice"),
        "{text}"
    );
    let run = ratonera(&mouse, &["restroe"]).output().unwrap();
    assert_eq!(run.status.code(), Some(2));
}

/// `status`, `profile` and `restore` while the service runs, and without it.
#[test]
fn with_a_service_and_without() {
    let mouse = a_g502("service");
    let run = |arguments: &[&str]| {
        let output = ratonera(&mouse, arguments).output().unwrap();
        (output.status.success(), said(&output))
    };
    let (done, text) = run(&["status"]);
    assert!(!done && text.contains("is not running"), "{text}");
    assert!(run(&["restore"]).0);

    let bus = PrivateBus::start();
    let socket = bus.socket().strip_prefix("unix:path=").unwrap();
    let socket = socket.split(',').next().unwrap();
    std::os::unix::fs::symlink(socket, mouse.root.join("bus")).unwrap();
    let host = FakeHost::with_two_mice();
    let server = serve(std::sync::Arc::new(host.clone()), bus.address()).unwrap();
    let (done, text) = run(&["status"]);
    assert!(done && text.starts_with("Logitech G502 X PLUS"), "{text}");
    let (done, text) = run(&["profile", "nonsense"]);
    assert!(!done && text.contains("called \"nonsense\""), "{text}");
    let (done, text) = run(&["touchpad", "on"]);
    assert!(!done && text.contains("No touchpad"), "{text}");
    let touchpad = host.plug_touchpad(ratonera_ipc::fake::gnome_touchpads());
    host.change_in_desktop(touchpad, |t| t.is_on = false);
    let (done, text) = run(&["touchpad", "on"]);
    assert!(
        done && text.starts_with("Touchpad: GNOME was asked"),
        "{text}"
    );
    assert!(host.in_desktop(touchpad).unwrap().is_on);
    let (done, text) = run(&["touchpad", "restore"]);
    assert!(done && text.contains("nothing to restore"), "{text}");
    assert!(!run(&["touchpad", "off"]).0);
    // It runs but uses no mouse, so there is nothing in the way.
    assert!(run(&["restore"]).0);
    let client = Client::connect(bus.address(), Box::new(|_| {})).unwrap();
    let ours = client.state().unwrap().mice.remove(0);
    let (revision, mut settings) = client.settings().unwrap();
    let desktop = settings.change(&ours.mouse.model(), &ratonera_model::DESKTOP);
    desktop.report_rate_hz = Some(500);
    client.set_settings(revision, settings).unwrap();
    host.edit(ours.key, |m| m.simulated = false);
    let (done, text) = run(&["restore"]);
    assert!(
        !done && text.contains("systemctl --user stop ratonerad"),
        "{text}"
    );
    drop(server);
    assert!(run(&["restore"]).0);
    mouse.is_as_found();
}
