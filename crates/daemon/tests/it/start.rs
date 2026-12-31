//! Starting with the system and starting programs, one question at a time, against a made-up systemd.
//! The service around it is in `shell`.
use crate::common::*;
use ratonera_daemon::desktop::start::Start;
use ratonera_fakes::PrivateBus;
use ratonera_fakes::desktop::{Asked, Program, Systemd};
use ratonera_sim::temp;
use std::fs;
use std::process::Command;
use std::sync::MutexGuard;
use std::time::Duration;

/// For systemd, instead of the seconds of the service.
const PATIENCE: Duration = Duration::from_millis(50);

struct Starts {
    _bus: PrivateBus,
    us: Program,
    systemd: Systemd,
    start: Start,
    dir: Dir,
}

fn starts() -> Starts {
    let (bus, dir) = (PrivateBus::start(), Dir::new());
    let systemd = Systemd::start(&bus);
    let us = Program::patient(&bus, PATIENCE);
    let start = Start {
        bus: Some(us.bus.clone()),
        autostart: dir.0.join("autostart"),
        program: "/usr/bin/ratonerad".into(),
        path: "/usr/bin:/bin".into(),
    };
    fs::create_dir_all(&dir.0).unwrap();
    Starts {
        _bus: bus,
        us,
        systemd,
        start,
        dir,
    }
}

impl Starts {
    fn asked(&self) -> MutexGuard<'_, Asked> {
        self.systemd.asked.lock().unwrap()
    }

    fn switch(&self, on: bool) {
        assert_eq!(self.us.wait(self.start.switch(on)), Ok(Ok(on)));
    }
}

/// It has started it, and takes its time to say so.
#[test]
fn a_program_is_not_started_twice() {
    let t = starts();
    t.asked().hangs_at = "StartTransientUnit";
    let file = t.dir.0.join("started by us").display().to_string();
    let done =
        t.us.wait(t.start.launch("touch", std::slice::from_ref(&file), None));
    let why = "Nobody knows whether touch has started.";
    assert_eq!(done, Err(why.to_owned()));
    assert_eq!(t.asked().started.len(), 1);
    std::thread::sleep(PATIENCE);
    assert!(!fs::exists(file).unwrap());
}

/// As a child of ours it could not use `sudo`, and would end with us.
#[test]
fn an_old_systemd_starts_programs_too() {
    let t = starts();
    t.asked().is_old = true;
    let file = t.dir.0.join("started by us").display().to_string();
    let done =
        t.us.wait(t.start.launch("touch", std::slice::from_ref(&file), None));
    assert_eq!(done, Ok(()));
    assert_eq!(t.asked().started.len(), 1);
    std::thread::sleep(PATIENCE);
    assert!(!fs::exists(file).unwrap());
}

/// The person passes on what is in our log, and nobody told them that other programs write there.
#[test]
fn a_program_without_systemd_does_not_write_into_our_log() {
    let mut t = starts();
    t.start.bus = None;
    let file = t.dir.0.join("where").display().to_string();
    let script = format!(
        "for n in 0 1 2; do readlink /proc/$$/fd/$n; done >'{file}.new'; mv '{file}.new' '{file}'"
    );
    // `readlink` is about the shell, whose own output goes nowhere else.
    let args = ["-c".to_owned(), script];
    assert_eq!(t.us.wait(t.start.launch("sh", &args, None)), Ok(()));
    let is_there = || fs::exists(&file).unwrap();
    for _ in 0..200 {
        if is_there() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let where_to = fs::read_to_string(&file).unwrap();
    assert_eq!(
        where_to.lines().next_back(),
        Some("/dev/null"),
        "{where_to}"
    );
}

/// Otherwise the service would start in two ways, or be shown as switched off.
#[test]
fn nothing_is_switched_while_systemd_does_not_answer() {
    let t = starts();
    t.asked().hangs_at = "GetUnitFileState";
    let why = || "systemd does not answer.".to_owned();
    assert_eq!(t.us.wait(t.start.look()), Err(why()));
    for on in [true, false] {
        assert_eq!(t.us.wait(t.start.switch(on)), Err(why()));
    }
    assert!(!t.dir.0.join("autostart").exists());
    t.asked().hangs_at = "";
    assert_eq!(t.us.wait(t.start.look()), Ok(Ok(false)));
    t.switch(true);
    assert!(t.asked().enabled);
}

/// The program may have been installed since the person switched it on.
#[test]
fn one_way_to_start_is_enough() {
    let mut t = starts();
    let bus = t.start.bus.take();
    t.start.program = "/opt/100%/a \"b\"/ratonerad".into();
    t.switch(true);
    let file = t.dir.0.join("autostart/ratonerad.desktop");
    let text = fs::read_to_string(&file).unwrap();
    // `%` would be a place for the names of files.
    let line = r#"Exec="/opt/100%%/a \\"b\\"/ratonerad""#;
    assert!(text.lines().any(|l| l == line), "{text}");
    t.start.bus = bus;
    t.switch(true);
    assert!(t.asked().enabled && !file.exists());
}

#[test]
fn enabled_until_the_next_start_is_not_enabled() {
    let t = starts();
    t.asked().is_runtime = true;
    assert_eq!(t.us.wait(t.start.look()), Ok(Ok(false)));
    t.switch(true);
    assert!(t.asked().enabled);
}

/// Xfce, MATE and LXQt do not tell systemd that they have started. They have a manager of sessions,
/// and with it a folder for what starts together with them: there our file starts the same unit.
#[test]
fn a_desktop_with_a_manager_of_sessions_needs_no_line() {
    for name in [
        "org.xfce.SessionManager",
        "org.gnome.SessionManager",
        "org.lxqt.session",
    ] {
        let t = starts();
        t.asked().no_target = true;
        assert!(matches!(t.us.wait(t.start.look()), Ok(Err(_))));
        let _manager = Program::start(&t._bus).has_the_name(name);
        assert_eq!(t.us.wait(t.start.look()), Ok(Ok(false)), "{name}");
        t.switch(true);
        // Nothing for one desktop only, so that it counts in the next one of this person too.
        assert!(t.asked().enabled && !t.dir.0.join("autostart").exists());
        t.switch(false);
        assert!(!t.asked().enabled);
    }
}

/// What the packages put there for such desktops. It has to obey the switch, which is the unit.
#[test]
fn the_file_in_autostart_starts_only_what_is_switched_on() {
    let file = "../../packaging/autostart/io.github.ratonera.service.desktop";
    let text = fs::read_to_string(file).unwrap();
    // A desktop that lets systemd read the folder starts the unit by itself. GNOME read it itself
    // until version 48, and has its own word for that.
    for skip in ["X-systemd-skip=true", "X-GNOME-HiddenUnderSystemd=true"] {
        assert!(text.lines().any(|l| l == skip), "{text}");
    }
    let exec = text.lines().find_map(|l| l.strip_prefix("Exec=")).unwrap();
    let script = exec.strip_prefix("sh -c \"").unwrap();
    let script = script.strip_suffix('"').unwrap();
    // Nothing that would have to be quoted once more.
    assert!(!script.contains(['"', '`', '$', '\\', '%']), "{script}");
    let dir = Dir::new();
    fs::create_dir_all(&dir.0).unwrap();
    let (systemctl, log) = (dir.0.join("systemctl"), dir.0.join("log"));
    // Who logs out and in again at once meets the service of before, which has lost its X server.
    // Where the target is active, it has started the unit, and "start" does nothing then. If the
    // target is still that of the session before, nobody else starts it.
    let restart = "--user --no-block restart ratonerad.service\n";
    let start = "--user --no-block start ratonerad.service\n";
    let cases = [
        (true, false, restart),
        (true, true, start),
        (false, false, ""),
        (false, true, ""),
    ];
    for (is_on, target, wanted) in cases {
        let made_up = format!(
            "#!/bin/sh\ncase \"$*\" in *is-enabled*) {is_on} ;; *is-active*) {target} ;; *) echo \"$*\" >>\"{}\" ;; esac\n",
            log.display()
        );
        temp::program(&systemctl, &made_up);
        fs::write(&log, "").unwrap();
        let path = format!("{}:/usr/bin:/bin", dir.0.display());
        let mut shell = Command::new("/bin/sh");
        shell.args(["-c", script]).env("PATH", path);
        shell.status().unwrap();
        let started = fs::read_to_string(&log).unwrap();
        assert_eq!(started, wanted);
    }
}
