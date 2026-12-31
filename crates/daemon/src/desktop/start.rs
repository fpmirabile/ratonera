//! Starting with the system, and starting programs for the person: both through systemd where there
//! is one for the person's session, and without it in the way that every desktop has.
use super::{BUS, Place, is_late};
use crate::orders::Starts;
use ratonera_ipc::{ByHand, Line};
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use zbus::Connection;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

const SYSTEMD: Place = Place {
    service: "org.freedesktop.systemd1",
    path: "/org/freedesktop/systemd1",
    interface: "org.freedesktop.systemd1.Manager",
};
/// As packaging/ installs it.
const UNIT: &str = "ratonerad.service";
/// What starts our unit. The desktop has to start it, and not every one does.
const TARGET: &str = "graphical-session.target";
/// How the name on the bus ends that a manager of sessions has: `org.gnome.SessionManager` for GNOME,
/// Cinnamon and MATE, `org.xfce.SessionManager` for Xfce. Seen on them, and on neither Sway nor i3.
/// The other one is that of LXQt. Source: lxqt-session, `sessionapplication.cpp`.
const MANAGERS: [&str; 2] = [".SessionManager", "org.lxqt.session"];
const TOKEN: &str = "XDG_ACTIVATION_TOKEN";
/// Many programs only start another process and end, and that one has to live on. systemd before 250,
/// as on Ubuntu 22.04, does not know the first way and refuses the whole start; with the second one
/// it only loses sight of the other process. Source: systemd.service(5) and systemd.kill(5).
const LIVES_ON: [(&str, &str); 2] = [("ExitType", "cgroup"), ("KillMode", "process")];

/// For a desktop that starts nothing of ours by itself. It is shown too where the line is there
/// already, which nobody can tell.
fn by_hand() -> ByHand {
    let line = |desktop: &str, line: &str| Line {
        desktop: desktop.into(),
        line: line.into(),
    };
    ByHand {
        why:
            "Ratonera starts when the computer turns on only if the settings file of your desktop \
              has the line for it."
                .into(),
        lines: vec![
            line("Sway", "exec ratonerad"),
            line("i3", "exec --no-startup-id ratonerad"),
            // Newer ones have `hyprland.lua`, and start the target.
            line("Hyprland with hyprland.conf", "exec-once = ratonerad"),
        ],
    }
}

pub struct Start {
    pub bus: Option<Connection>,
    /// `~/.config/autostart`. Source: the desktop application autostart specification.
    pub autostart: PathBuf,
    /// This program.
    pub program: PathBuf,
    /// `PATH`
    pub path: String,
}

/// Fails if systemd takes too long: then nobody knows, and nothing may be built on it.
fn answer<T>(answer: zbus::Result<T>) -> Result<zbus::Result<T>, String> {
    match answer {
        Err(e) if is_late(&e) => Err("systemd does not answer.".into()),
        answer => Ok(answer),
    }
}

type Changes = Vec<(String, String, String)>;

impl Start {
    fn file(&self) -> PathBuf {
        self.autostart.join("ratonerad.desktop")
    }

    /// `None` if systemd does not know our unit: there is none, or this program is not installed.
    async fn is_enabled(&self) -> Result<Option<bool>, String> {
        let Some(bus) = &self.bus else {
            return Ok(None);
        };
        let state = answer(SYSTEMD.call::<String>(bus, "GetUnitFileState", &UNIT).await)?;
        // Not "enabled-runtime", which ends with the next start of the computer.
        Ok(state.ok().map(|state| state == "enabled"))
    }

    /// Whether this desktop starts our unit, if it is enabled: by `TARGET`, or because it reads the
    /// folder `autostart`, in which `packaging/autostart/` has a file that starts the same unit. So
    /// there is one switch for all desktops of a person, and never a second service. Yes if systemd
    /// does not know the target.
    async fn starts_units(&self, bus: &Connection) -> Result<bool, String> {
        let state = async {
            let path: OwnedObjectPath = SYSTEMD.call(bus, "LoadUnit", &TARGET).await?;
            let unit = Place {
                path: &path,
                interface: "org.freedesktop.DBus.Properties",
                ..SYSTEMD
            };
            let name = ("org.freedesktop.systemd1.Unit", "ActiveState");
            let state: OwnedValue = unit.call(bus, "Get", &name).await?;
            Ok(String::try_from(state)?)
        };
        let state = answer(state.await)?;
        if state.map_or(true, |s| s == "active" || s == "activating") {
            return Ok(true);
        }
        let names = BUS.call::<Vec<String>>(bus, "ListNames", &()).await;
        Ok(names.is_ok_and(|names| {
            let is_one = |name: &String| MANAGERS.iter().any(|end| name.ends_with(end));
            names.iter().any(is_one)
        }))
    }

    /// Fails with a text for the person.
    pub async fn look(&self) -> Result<Starts, String> {
        if self.file().exists() {
            return Ok(Ok(true));
        }
        let (Some(bus), Some(on)) = (&self.bus, self.is_enabled().await?) else {
            // Then it is a file of ours, as `switch` makes it.
            return Ok(Ok(false));
        };
        let starts_it = self.starts_units(bus).await?;
        Ok(if starts_it { Ok(on) } else { Err(by_hand()) })
    }

    /// Returns how it is then. Fails with a text for the person.
    pub async fn switch(&self, on: bool) -> Result<Starts, String> {
        let now = self.look().await?;
        if on && now.is_err() {
            return Ok(now);
        }
        self.change(on).await?;
        self.look().await
    }

    async fn change(&self, on: bool) -> Result<(), String> {
        let does = if on { "cannot" } else { "will still" };
        let failed = |e: String| format!("Ratonera {does} start when the computer turns on: {e}.");
        if self.is_enabled().await?.is_some()
            && let Some(bus) = &self.bus
        {
            let done = if on {
                let body = (&[UNIT][..], false, false);
                let done = SYSTEMD.call::<(bool, Changes)>(bus, "EnableUnitFiles", &body);
                done.await.map(drop)
            } else {
                let body = (&[UNIT][..], false);
                let done = SYSTEMD.call::<Changes>(bus, "DisableUnitFiles", &body);
                done.await.map(drop)
            };
            answer(done)?.map_err(|e| failed(e.to_string()))?;
            // As `systemctl --user enable` does. The change counts without it too.
            let _ = SYSTEMD.call::<()>(bus, "Reload", &()).await;
            // One way is enough.
            return self.remove().map_err(|e| failed(e.to_string()));
        }
        let done = if on { self.write() } else { self.remove() };
        done.map_err(|e| failed(e.to_string()))
    }

    fn write(&self) -> io::Result<()> {
        let program = self.program.display().to_string();
        // The rules for quoting in `Exec`, and `%` stands for itself only twice.
        let mut quoted = String::new();
        for letter in program.chars() {
            if matches!(letter, '"' | '`' | '$' | '\\') {
                quoted.push('\\');
            }
            quoted.push(letter);
            if letter == '%' {
                quoted.push('%');
            }
        }
        // And once more, as in every value of such a file.
        let quoted = quoted.replace('\\', "\\\\");
        fs::create_dir_all(&self.autostart)?;
        fs::write(
            self.file(),
            format!(
                "[Desktop Entry]\nType=Application\nName=Ratonera\n\
                 Comment=Buttons and settings of your mouse\nExec=\"{quoted}\"\nNoDisplay=true\n"
            ),
        )
    }

    fn remove(&self) -> io::Result<()> {
        match fs::remove_file(self.file()) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    /// Starts a program for the person. It lives on when we end, and may do whatever they may.
    /// `token` lets its window come to the front on Wayland. Source: the protocol xdg-activation-v1,
    /// which names the variable.
    pub async fn launch(
        &self,
        program: &str,
        args: &[String],
        token: Option<&str>,
    ) -> Result<(), String> {
        let failed = |e: String| format!("{program} could not be started: {e}.");
        let file = find(program, &self.path);
        let file = file.ok_or_else(|| failed("there is no such app".into()))?;
        if let Some(bus) = &self.bus {
            for lives_on in LIVES_ON {
                match self
                    .through_systemd(bus, &file, args, token, lives_on)
                    .await
                {
                    Ok(()) => return Ok(()),
                    // Another start could be the second one.
                    Err(e) if is_late(&e) => {
                        return Err(format!("Nobody knows whether {program} has started."));
                    }
                    Err(_) => {}
                }
            }
        }
        let mut child = Command::new(&file)
            .args(args)
            .envs(token.map(|token| (TOKEN, token)))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            // Or it would write into our log, which people pass on.
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| failed(e.to_string()))?;
        // Somebody has to take note of its end.
        let waits = std::thread::Builder::new().name("launched".into());
        let _ = waits.spawn(move || child.wait());
        Ok(())
    }

    async fn through_systemd(
        &self,
        bus: &Connection,
        file: &Path,
        args: &[String],
        token: Option<&str>,
        lives_on: (&str, &str),
    ) -> zbus::Result<()> {
        static NEXT: AtomicU32 = AtomicU32::new(1);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("app-ratonera-{}-{n}.service", std::process::id());
        let file = file.to_string_lossy().into_owned();
        // systemd would put its own variables in, and takes two of them for one that is meant.
        // Source: systemd.service(5), "Command lines".
        let words = [&file].into_iter().chain(args);
        let line: Vec<String> = words.map(|word| word.replace('$', "$$")).collect();
        let token = token.map(|token| format!("{TOKEN}={token}"));
        let mut properties = vec![
            ("Description", Value::from("Started by Ratonera")),
            ("ExecStart", Value::from(vec![(file, line, false)])),
            (lives_on.0, Value::from(lives_on.1)),
            ("CollectMode", Value::from("inactive-or-failed")),
        ];
        properties.extend(token.map(|token| ("Environment", Value::from(vec![token]))));
        let others: Vec<(String, Vec<(String, Value<'_>)>)> = vec![];
        let body = (name, "fail", properties, others);
        SYSTEMD
            .call::<OwnedObjectPath>(bus, "StartTransientUnit", &body)
            .await
            .map(drop)
    }
}

/// `path` is `PATH`.
pub(super) fn find(program: &str, path: &str) -> Option<PathBuf> {
    let is_program = |file: &PathBuf| {
        fs::metadata(file).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    if program.contains('/') {
        return Some(PathBuf::from(program)).filter(is_program);
    }
    let folders = path.split(':').filter(|f| f.starts_with('/'));
    { folders.map(|folder| Path::new(folder).join(program)) }.find(is_program)
}
