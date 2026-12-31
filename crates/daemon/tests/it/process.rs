//! The program itself, in a process of its own on a made-up computer: a simulated mouse behind a
//! socket and a private bus. Nothing of the person's is in its reach.
use crate::common::*;
use crate::shell::until;
use ratonera_daemon::linux::Folders;
use ratonera_daemon::store::Store;
use ratonera_fakes::{Mouse, PrivateBus};
use ratonera_ipc::{Client, Error, Session};
use ratonera_model::{Action, BTN_SIDE, Config, device};
use ratonera_proto::hidpp::restores_owed;
use ratonera_sim::hidpp::Action as Sim;
use rustix::process::{Pid, Signal, kill_process};
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};

struct Computer {
    mouse: Mouse,
    bus: PrivateBus,
}

const ID: &str = "g502-x-plus";

fn settings() -> Config {
    config(vec![profile("default", &[(BTN_SIDE, key(A))])])
}

impl Computer {
    /// With settings from before for its mouse.
    fn new(test: &str) -> Self {
        let (mouse, bus) = (a_g502(test), PrivateBus::start());
        let socket = bus.socket().strip_prefix("unix:path=").unwrap();
        let socket = socket.split(',').next().unwrap();
        std::os::unix::fs::symlink(socket, mouse.root.join("bus")).unwrap();
        let folders = Folders::below(&mouse.root);
        let store = Store::new(&folders.config, &folders.state);
        let settings = document(ID, settings());
        store.save(&mut store.load(), settings).unwrap();
        Computer { mouse, bus }
    }

    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        command
            .env_clear()
            .env("RATONERA_ROOT", &self.mouse.root)
            .env("HOME", &self.mouse.root)
            .env("RATONERA_PATIENCE_MS", "1000")
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        command
    }

    fn start(&self) -> Child {
        self.command(RATONERAD).spawn().unwrap()
    }

    fn release(&self) -> Output {
        self.command(RATONERAD).arg("--release").output().unwrap()
    }

    fn client(&self) -> Client {
        let mut client = None;
        until("the service", || {
            client = Client::connect(self.bus.address(), Box::new(|_| {})).ok();
            client.as_ref().is_some_and(|c| c.state().is_ok())
        });
        client.unwrap()
    }

    /// Its side button is silent, because the service does its work.
    fn is_taken(&self) -> bool {
        self.mouse.sim.table() != self.mouse.sim.stock_table()
    }

    fn owed(&self) -> usize {
        restores_owed(&self.mouse.state).unwrap()
    }
}

const RATONERAD: &str = env!("CARGO_BIN_EXE_ratonerad");

fn signal(child: &Child, signal: Signal) {
    kill_process(Pid::from_child(child), signal).unwrap();
}

fn said(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn ends_cleanly_when_asked() {
    std::thread::scope(|scope| {
        for how in [Signal::TERM, Signal::INT, Signal::HUP] {
            scope.spawn(move || {
                let computer = Computer::new(&format!("ends-{}", how.as_raw()));
                let child = computer.start();
                until("the mouse in use", || computer.is_taken());
                assert_eq!(computer.owed(), 1);
                signal(&child, how);
                let output = child.wait_with_output().unwrap();
                assert!(output.status.success(), "{}", said(&output));
                computer.mouse.is_as_found();
                // As systemd does after every end. There is nothing left to do.
                assert!(computer.release().status.success());
                computer.mouse.is_as_found();
            });
        }
    });
}

/// By hand, by the bus or by systemd, it is the same program, and systemd starts it again only after a
/// failure.
#[test]
fn quitting_is_a_good_end() {
    let unit = include_str!("../../../../packaging/systemd/ratonerad.service");
    assert!(unit.contains("\nRestart=on-failure\n"));
    let computer = Computer::new("quits");
    let child = computer.start();
    let client = computer.client();
    until("the mouse in use", || computer.is_taken());
    client.quit_all().unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{}", said(&output));
    computer.mouse.is_as_found();
    // Whoever still listens does not bring it back.
    assert_eq!(client.state(), Err(Error::NotRunning));

    // As soon as it can hear it.
    let child = computer.start();
    computer.client().quit_all().unwrap();
    assert!(child.wait_with_output().unwrap().status.success());
    computer.mouse.is_as_found();
}

/// In the middle of whatever it does. The next process puts back what this one still owes.
#[test]
fn killed_in_every_phase() {
    std::thread::scope(|scope| {
        for n in 0..12 {
            scope.spawn(move || {
                let computer = Computer::new(&format!("killed-{n}"));
                let mut child = computer.start();
                std::thread::sleep(n * n * MS);
                signal(&child, Signal::KILL);
                child.wait().unwrap();
                let output = computer.release();
                assert!(output.status.success(), "{}", said(&output));
                computer.mouse.is_as_found();
            });
            scope.spawn(move || {
                let computer = Computer::new(&format!("killed-at-the-end-{n}"));
                let mut child = computer.start();
                until("the mouse in use", || computer.is_taken());
                signal(&child, Signal::TERM);
                std::thread::sleep(n * 2 * MS);
                signal(&child, Signal::KILL);
                child.wait().unwrap();
                assert!(computer.release().status.success());
                computer.mouse.is_as_found();
            });
        }
    });
}

/// Nobody knows then whether something is owed. A folder that is a link to itself stops root too.
#[test]
fn a_state_folder_that_cannot_be_read_is_no_good_end() {
    let computer = Computer::new("unreadable");
    let state = &computer.mouse.state;
    std::fs::remove_dir_all(state).unwrap();
    std::os::unix::fs::symlink(state, state).unwrap();
    let output = computer.release();
    std::fs::remove_file(state).unwrap();
    assert!(!output.status.success());
    let said = said(&output);
    assert!(said.contains(state.to_str().unwrap()), "{said}");
}

#[test]
fn killed_and_started_again() {
    let computer = Computer::new("again");
    let mut first = computer.start();
    until("the mouse in use", || computer.is_taken());
    signal(&first, Signal::KILL);
    first.wait().unwrap();
    assert_eq!((computer.is_taken(), computer.owed()), (true, 1));
    let second = computer.start();
    let client = computer.client();
    until("in use again", || {
        client
            .state()
            .unwrap()
            .mice
            .first()
            .is_some_and(|m| m.in_use.is_some())
    });
    signal(&second, Signal::TERM);
    assert!(second.wait_with_output().unwrap().status.success());
    computer.mouse.is_as_found();
}

#[test]
fn a_second_one_leaves_the_first_alone() {
    let computer = Computer::new("second");
    let first = computer.start();
    until("the mouse in use", || computer.is_taken());
    let second = computer.start().wait_with_output().unwrap();
    assert_eq!(second.status.code(), Some(1));
    assert!(said(&second).starts_with("Ratonera's service is already running"));
    // Not even this one takes the mouse away from it.
    let release = computer.release();
    assert!(!release.status.success());
    assert!(
        said(&release).contains("already using this mouse"),
        "{}",
        said(&release)
    );
    assert!(computer.is_taken());
    signal(&first, Signal::TERM);
    first.wait_with_output().unwrap();
    computer.mouse.is_as_found();
}

/// Whoever logs out of Sway and in again at once: the service of before still gives its mice back.
#[test]
fn a_new_one_waits_for_the_old_one_to_end() {
    let computer = Computer::new("turn");
    let old = computer.start();
    until("the mouse in use", || computer.is_taken());
    let new = { computer.command(RATONERAD) }
        .env("RATONERA_PATIENCE_MS", "20000")
        .spawn()
        .unwrap();
    // It has looked, and has not given up.
    std::thread::sleep(100 * MS);
    signal(&old, Signal::TERM);
    assert!(old.wait_with_output().unwrap().status.success());
    until("the mouse in use again", || computer.is_taken());
    signal(&new, Signal::TERM);
    let new = new.wait_with_output().unwrap();
    assert!(new.status.success(), "{}", said(&new));
    computer.mouse.is_as_found();
}

#[test]
fn without_a_bus() {
    let mut computer = Computer::new("no-bus");
    computer.bus.end();
    let output = computer.start().wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(1), "{}", said(&output));
    computer.mouse.is_as_found();
}

/// The journal can be read by others than the person, and is sent along with reports of problems.
#[test]
fn the_log_does_not_say_what_is_in_the_settings() {
    // A mistake in what one mouse has, and one in what all share.
    let of_one = document(
        ID,
        config(vec![profile("default", &[(BTN_SIDE, key(9999))])]),
    );
    let mut shared = settings();
    shared.profiles.push(profile("private", &[]));
    let mut shared = document(ID, shared);
    for profile in &mut shared.profiles {
        profile.name = "Private profile".into();
        profile.apps = vec!["secret-program".into()];
    }
    for (test, wrong, says) in [
        ("log-one", of_one, "9999"),
        ("log-shared", shared, "secret-program"),
    ] {
        let computer = Computer::new(test);
        let folders = Folders::below(&computer.mouse.root);
        let store = Store::new(&folders.config, &folders.state);
        store.save(&mut store.load(), wrong).unwrap();
        let child = computer.start();
        let client = computer.client();
        // The window still says all of it.
        until("the trouble", || {
            let state = client.state().unwrap();
            let of_mice = state.mice.iter().flat_map(|m| &m.troubles);
            let mut all = of_mice.chain(&state.troubles);
            all.any(|t| t.found.contains(says))
        });
        signal(&child, Signal::TERM);
        let log = said(&child.wait_with_output().unwrap());
        assert!(log.contains("ratonera status"), "{log}");
        for private in ["9999", "secret-program", "Private profile", "linux:"] {
            assert!(!log.contains(private), "{log}");
        }
    }
}

/// Nor which programs the person starts, also when one of them is not there.
#[test]
fn the_log_does_not_say_which_program_is_missing() {
    let computer = Computer::new("log-launch");
    let mut with = settings();
    let secret = Action::Launch {
        program: "secret-program".into(),
        args: vec!["secret-page".into()],
    };
    with.profiles[0].buttons = profile("", &[(BTN_SIDE, secret)]).buttons;
    let folders = Folders::below(&computer.mouse.root);
    let store = Store::new(&folders.config, &folders.state);
    store.save(&mut store.load(), document(ID, with)).unwrap();
    let child = computer.start();
    let client = computer.client();
    until("the mouse in use", || computer.is_taken());
    // More than once, because the first ones can be too early.
    until("the trouble", || {
        computer.mouse.sim.act(Sim::press("back"));
        computer.mouse.sim.act(Sim::release("back"));
        let troubles = client.state().unwrap().troubles;
        troubles.iter().any(|t| t.found.contains("secret-program"))
    });
    signal(&child, Signal::TERM);
    let log = said(&child.wait_with_output().unwrap());
    assert!(log.contains("An app could not be started"), "{log}");
    assert!(!log.contains("secret"), "{log}");
}

/// Nobody reads what it says, or it cannot be kept: that is no reason to leave the mice.
#[test]
fn a_log_that_cannot_be_written() {
    let computer = Computer::new("log-full");
    let full = std::fs::File::options()
        .write(true)
        .open("/dev/full")
        .unwrap();
    let mut child = computer
        .command(RATONERAD)
        .stderr(Stdio::from(full))
        .spawn()
        .unwrap();
    until("the mouse in use", || computer.is_taken());
    assert!(computer.client().state().is_ok());
    signal(&child, Signal::TERM);
    assert!(child.wait().unwrap().success());
    computer.mouse.is_as_found();

    // As with `ratonerad 2>&1 | less` in a terminal that is closed.
    let computer = Computer::new("log-gone");
    let mut child = computer.start();
    until("the mouse in use", || computer.is_taken());
    drop(child.stderr.take());
    signal(&child, Signal::HUP);
    assert!(child.wait().unwrap().success());
    computer.mouse.is_as_found();
}

/// Not a byte can be written any more.
#[test]
fn a_full_disk() {
    let computer = Computer::new("full");
    let file = computer.mouse.root.join("config/settings.toml");
    let before = std::fs::read_to_string(&file).unwrap();
    let line = "trap '' XFSZ; ulimit -f 0; exec \"$0\"";
    let child = computer
        .command("/bin/sh")
        .args(["-c", line, RATONERAD])
        .spawn()
        .unwrap();
    let client = computer.client();
    let mut mouse = None;
    until("the mouse", || {
        mouse = client.state().unwrap().mice.into_iter().next();
        let known = |m: &ratonera_ipc::MouseState| m.mouse.capabilities.buttons.is_some();
        mouse
            .as_ref()
            .is_some_and(|m| known(m) && !m.troubles.is_empty())
    });
    // What it would owe cannot be written down, so it takes nothing.
    computer.mouse.is_as_found();
    let mut new = settings();
    new.profiles[0].name = "New".into();
    let error = client
        .set_settings(client.state().unwrap().revision, document(ID, new))
        .unwrap_err();
    assert!(
        matches!(&error, Error::Failed(why) if !why.is_empty()),
        "{error:?}"
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
    assert_eq!(client.settings().unwrap().1, document(ID, settings()));
    signal(&child, Signal::TERM);
    child.wait_with_output().unwrap();
    computer.mouse.is_as_found();
}

#[test]
fn a_mouse_that_is_gone_when_we_want_to_put_it_back() {
    let computer = Computer::new("gone");
    let mut child = computer.start();
    until("the mouse in use", || computer.is_taken());
    signal(&child, Signal::KILL);
    child.wait().unwrap();
    let node = |name: &str| computer.mouse.root.join("sys/class").join(name);
    std::fs::rename(node("hidraw"), node("unplugged")).unwrap();
    let output = computer.release();
    assert!(!output.status.success() && computer.owed() == 1);
    assert!(said(&output).contains("not connected"), "{}", said(&output));
    std::fs::rename(node("unplugged"), node("hidraw")).unwrap();
    assert!(computer.release().status.success());
    computer.mouse.is_as_found();
}

#[test]
fn simulated_mice() {
    let bus = PrivateBus::start();
    let dir = Dir::new();
    std::fs::create_dir_all(&dir.0).unwrap();
    let child = Command::new(RATONERAD)
        .args(["--sim", "3"])
        .env_clear()
        .env("HOME", &dir.0)
        .env("DBUS_SESSION_BUS_ADDRESS", bus.socket())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut client = None;
    until("three mice", || {
        client = Client::connect(bus.address(), Box::new(|_| {})).ok();
        let state = client.as_ref().and_then(|c| c.state().ok());
        state.is_some_and(|s| {
            let answers = |m: &ratonera_ipc::MouseState| m.mouse.capabilities.buttons.is_some();
            s.mice.len() == 3 && s.mice.iter().all(|m| m.simulated && answers(m))
        })
    });
    let client = client.unwrap();
    let revision = client.state().unwrap().revision;
    client
        .set_settings(revision, document(ID, settings()))
        .unwrap();
    signal(&child, Signal::TERM);
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success() && said(&output).starts_with("SIMULATION"));
    assert!(dir.0.join(".config/ratonera-sim/settings.toml").exists());
    for theirs in [".config/ratonera", ".local/state/ratonera"] {
        assert!(!dir.0.join(theirs).exists());
    }
}

#[test]
fn without_real_mice_it_opens_none() {
    let dir = Dir::new();
    let run = |argument: Option<&str>| {
        let mut command = Command::new(RATONERAD);
        command.args(argument).env_clear().env("HOME", &dir.0);
        command.output().unwrap()
    };
    for argument in [None, Some("--release")] {
        let output = run(argument);
        assert_eq!(output.status.code(), Some(1));
        assert!(said(&output).contains("without access to real mice"));
    }
    assert_eq!(run(Some("--nonsense")).status.code(), Some(2));
    assert!(!Path::new(&dir.0).exists());
    assert!(device::builtin().iter().any(|d| d.id == ID));
}
