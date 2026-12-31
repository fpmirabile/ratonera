//! The program `ratonerad`. It is here and not in `main.rs` because the installed `ratonera` contains
//! it too: one file with two names is 3 MB less than two files.
use crate::desktop::apps::Places;
use crate::desktop::x11::X11;
use crate::linux::{Folders, LinuxMice};
use crate::log::log;
use crate::made_up::MadeUpMice;
use crate::release;
use crate::shell::{self, Desktop, Mice, Outside};
use crate::simulated::SimulatedMice;
use crate::store::Store;
use ratonera_ipc::Bus;
use ratonera_model::REAL_MICE;
use std::env;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

#[cfg(test)]
const _: () = assert!(!REAL_MICE);

const USAGE: &str = "\
Usage: ratonerad [option]

Ratonera's service: it keeps your mice as you have set them up. The window and the command
'ratonera' talk to it. Without an option it runs until it is told to end, and then puts
every mouse back.

  --sim [number]  with this many simulated mice, or two; touches no real device
                  and nothing of your desktop
  --release       put back what a service that has crashed left behind, and end";

const NO_HOME: &str = "I do not know your home folder: HOME is not set.";

/// The folders of a made-up computer, for the tests that need whole processes. The installed
/// program does not look at it.
const MADE_UP: &str = "RATONERA_ROOT";
/// There, `--release` waits only so many milliseconds for the mouse, and a service for the one before.
const PATIENCE: &str = "RATONERA_PATIENCE_MS";
/// Handing a mouse back takes 5 s at most, and the end of the desktop has to be noticed first.
const TURN: Duration = Duration::from_secs(10);

/// `ratonerad`, with what stands after its name.
pub fn main() -> ExitCode {
    let words: Vec<_> = env::args_os().skip(1).collect();
    let words: Vec<&str> = words.iter().map(|w| w.to_str().unwrap_or("?")).collect();
    let done = match &words[..] {
        [] => computer().and_then(|(folders, root)| {
            let bus = { root.as_deref() }.map_or(Bus::Session, |root| at(root, "bus"));
            // After a fast new login the service of the session before is still at its end.
            ratonera_ipc::wait_for_turn(bus, patience(TURN));
            shell::run(real(folders, root))
        }),
        ["--sim"] => simulated(2),
        ["--sim", count] if count.parse().is_ok_and(|n: usize| n <= 100) => {
            simulated(count.parse().unwrap_or(2))
        }
        ["--release"] => computer().and_then(|(folders, _)| {
            release::release(folders, patience(release::PATIENCE)).map_err(|why| {
                format!(
                    "The mouse could not be put back: {why}. Switching it off and on does that, \
                     and so does the next start of Ratonera."
                )
            })
        }),
        ["--help" | "-h"] => {
            println!("{USAGE}");
            Ok(())
        }
        _ => {
            log(USAGE);
            return ExitCode::from(2);
        }
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            log(&why);
            // The unit relies on this one: starting again does not help.
            ExitCode::FAILURE
        }
    }
}

/// This, or what the test says.
fn patience(real: Duration) -> Duration {
    let made_up = env::var(PATIENCE).ok().filter(|_| !REAL_MICE);
    let made_up = made_up.and_then(|ms| ms.parse().ok());
    made_up.map_or(real, Duration::from_millis)
}

/// With the folder of a made-up one.
fn computer() -> Result<(Folders, Option<PathBuf>), String> {
    let made_up = env::var_os(MADE_UP).filter(|_| !REAL_MICE);
    match made_up.map(PathBuf::from) {
        Some(root) => Ok((Folders::below(&root), Some(root))),
        None if REAL_MICE => Ok((Folders::of_this_computer().ok_or(NO_HOME)?, None)),
        None => Err(
            "This program was built without access to real mice, as for tests. \
                     With simulated ones: ratonerad --sim"
                .into(),
        ),
    }
}

fn real(folders: Folders, made_up: Option<PathBuf>) -> Outside {
    let store = Store::new(&folders.config, &folders.state).for_session(&folders.locks);
    let saved = store.load();
    if saved.trouble.is_some() || !saved.mice.is_empty() {
        log("Some of the settings cannot be used. ratonera status says why.");
    }
    let path = env::var("PATH").unwrap_or_default();
    let runtime = folders.locks.clone();
    match made_up {
        Some(root) => Outside {
            store,
            places: Places {
                proc: folders.proc.clone(),
                data: vec![root.join("share")],
                steam: vec![],
            },
            bus: at(&root, "bus"),
            desktop: Some(Desktop {
                system_bus: Some(address(&root, "system-bus")),
                wayland: Some(root.join("wayland")),
                x11: Some(X11 {
                    socket: root.join("X0"),
                    authority: root.join("Xauthority"),
                    data: vec![root.join("share")],
                    patience: shell::SWITCHING,
                }),
                runtime,
                autostart: root.join("autostart"),
                settings: root.join("kde"),
                path,
                patience: shell::SWITCHING,
            }),
            mice: Box::new(MadeUpMice(LinuxMice::new(folders))),
        },
        None => Outside {
            mice: Box::new(LinuxMice::new(folders)) as Box<dyn Mice>,
            store,
            places: Places::of_this_computer(),
            bus: Bus::Session,
            desktop: Some(Desktop::of_this_computer(runtime, path)),
        },
    }
}

fn address(root: &Path, socket: &str) -> String {
    format!("unix:path={}", root.join(socket).display())
}

fn at(root: &Path, socket: &str) -> Bus {
    Bus::At(address(root, socket))
}

fn simulated(count: usize) -> Result<(), String> {
    let folders = Folders::of_this_computer().ok_or(NO_HOME)?;
    // Never next to what is owed to a real mouse, or to the settings of one.
    let state = folders.state.with_file_name("ratonera-sim");
    let config = folders.config.with_file_name("ratonera-sim");
    log("SIMULATION: these are not your mice.");
    shell::run(Outside {
        mice: Box::new(SimulatedMice::new(count, &state)),
        store: Store::new(&config, &state),
        places: Places::of_this_computer(),
        bus: Bus::Session,
        desktop: None,
    })
}
