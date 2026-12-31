#![warn(clippy::unwrap_used)]
mod check;
mod computer;
mod list;
mod rescue;
mod service;

use computer::Linux;
use ratonera_daemon::linux::Folders;
use ratonera_ipc::{Bus, Client, Error, Session};
use ratonera_model::REAL_MICE;
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::Duration;

#[cfg(test)]
const _: () = assert!(!REAL_MICE);

const USAGE: &str = "\
Usage: ratonera [command]

Without a command it opens the window.

  status       show your devices, their state, and what is wrong with them
  profile      show the profiles
      <name>   activate this one
      --auto   switch automatically when you open an app
  pause        pause Ratonera until resume or the next login: mice use their own settings
  resume       resume Ratonera
  touchpad on       turn the touchpad on, also without a mouse
  touchpad restore  restore the original settings of the touchpad
  list         show the mice that are connected and what is missing to use them;
               opens no mouse
  check [file] say what is wrong with a device file, all at once; without a file, with
               every one of your own (docs/adding-a-mouse.md of the project says how to write one)
  share        show the custom layout of each connected mouse, to share it; sends nothing
      <folder> save it there
  save <file>  save all settings to a file, for another computer or as a backup
  load <file>  show what is in such a file; changes nothing
      --yes    load it in place of your settings, of which a backup is kept
  restore      reset every mouse that Ratonera has changed; safe at any time
  --version    show which version this is

If a mouse does not work as always: switch it off, wait 5 seconds, switch it on.";

/// How to get the permission that a mouse needs.
fn permission() -> String {
    let program = std::env::current_exe().unwrap_or_default();
    // `/usr/bin/ratonera` belongs to `/usr/lib/ratonera/`.
    let place = program.parent().and_then(Path::parent);
    let helper = place.map(|p| p.join("lib/ratonera/give-permission"));
    match helper.filter(|helper| helper.is_file()) {
        Some(helper) => format!(
            "To allow it, once: open the window and press \"Allow\", or run  sudo {}",
            helper.display()
        ),
        // Built and not installed, or installed without the window.
        None => "To allow it, once: open a terminal in the folder of Ratonera, \
             run  sudo ./packaging/install.sh  (or sudo ./install.sh in a downloaded release), \
             then unplug the receiver or the cable of the mouse and plug it in again."
            .into(),
    }
}

/// The service is installed as another name of this file. See `ratonera_daemon::program`.
fn is_the_service() -> bool {
    let called = std::env::args_os().next().map(PathBuf::from);
    called.is_some_and(|name| name.file_name() == Some("ratonerad".as_ref()))
}

fn main() -> ExitCode {
    if is_the_service() {
        return ratonera_daemon::program::main();
    }
    let arguments: Vec<_> = std::env::args_os().skip(1).collect();
    let words: Vec<&str> = arguments.iter().filter_map(|a| a.to_str()).collect();
    match &words[..] {
        _ if words.len() < arguments.len() => usage(),
        [] => window(),
        ["--version" | "-V"] => {
            println!("ratonera {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        ["--help" | "-h" | "help"] => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        ["list"] => with_folders(|folders| {
            list::list(&folders, &mut say);
            ExitCode::SUCCESS
        }),
        ["check"] => with_folders(|folders| code(check::all(&folders.config, &mut say))),
        ["check", file] => code(check::file(file.as_ref(), &mut say)),
        ["share"] => with_service(|service| service::share(service, None, &mut say)),
        ["share", folder] if !folder.starts_with('-') => {
            with_service(|service| service::share(service, Some(folder.as_ref()), &mut say))
        }
        ["save", file] if !file.starts_with('-') => {
            with_service(|service| service::save(service, file.as_ref(), &mut say))
        }
        ["load", file, yes @ ..] if matches!(yes, [] | ["--yes"]) && !file.starts_with('-') => {
            with_service(|service| service::load(service, file.as_ref(), !yes.is_empty(), &mut say))
        }
        ["status"] => with_service(|service| service::status(service, &mut say)),
        ["profile"] => with_service(|service| service::profiles(service, &mut say)),
        ["profile", "--auto"] => with_service(|service| service::choose(service, None, &mut say)),
        ["profile", name] if !name.starts_with('-') => {
            with_service(|service| service::choose(service, Some(name), &mut say))
        }
        ["pause"] => with_service(|service| service::pause(service, true, &mut say)),
        ["resume"] => with_service(|service| service::pause(service, false, &mut say)),
        ["touchpad", "on"] => with_service(|service| service::touchpad_on(service, &mut say)),
        ["touchpad", "restore"] => {
            with_service(|service| service::restore_touchpad(service, &mut say))
        }
        ["restore"] => restore(),
        _ => usage(),
    }
}

/// Becomes the window, which is installed next to this program. Without it or without a screen there
/// is only the terminal.
fn window() -> ExitCode {
    let is_set = |name| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    let has_screen = is_set("WAYLAND_DISPLAY") || is_set("DISPLAY");
    let file = std::env::current_exe().map(|own| own.with_file_name("ratonera-ui"));
    match file {
        Ok(file) if has_screen && file.is_file() => {
            let error = Command::new(file).exec();
            eprintln!("The window could not be opened: {error}");
            ExitCode::FAILURE
        }
        _ => usage(),
    }
}

fn usage() -> ExitCode {
    eprintln!("{USAGE}");
    ExitCode::from(2)
}

/// One line on the terminal. Unlike `println!`, survives a terminal that is gone: the mouse matters
/// more.
fn say(text: &str) {
    let mut out = std::io::stdout().lock();
    let _ = { out.write_all(format!("{text}\n").as_bytes()) }.and_then(|()| out.flush());
}

fn code(is_well: bool) -> ExitCode {
    if is_well {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// The folders of a made-up computer, for the tests that need whole processes. The installed
/// program does not look at it.
const MADE_UP: &str = "RATONERA_ROOT";

fn made_up() -> Option<PathBuf> {
    std::env::var_os(MADE_UP)
        .filter(|_| !REAL_MICE)
        .map(PathBuf::from)
}

fn bus() -> Bus {
    match made_up() {
        Some(root) => Bus::At(format!("unix:path={}", root.join("bus").display())),
        None => Bus::Session,
    }
}

fn service() -> ratonera_ipc::Result<Client> {
    Client::with_patience(bus(), Box::new(|_| {}), Duration::from_secs(3))
}

fn with_service(run: impl FnOnce(&dyn Session) -> ratonera_ipc::Result<()>) -> ExitCode {
    // Without a bus there is no service either.
    let service = service().map_err(|_| Error::NotRunning);
    match service.and_then(|service| run(&service)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            say(&service::advice(&e));
            ExitCode::FAILURE
        }
    }
}

/// Without a service, or with one that does not answer, the mouse itself will tell.
fn service_has_a_mouse() -> bool {
    let state = service().and_then(|service| service.state());
    state.is_ok_and(|state| service::has_a_mouse(&state))
}

fn restore() -> ExitCode {
    if !REAL_MICE && made_up().is_none() {
        eprintln!(
            "This program was built without access to real mice, as for tests. For the real ones:\n  \
             cargo build --release --locked -p ratonera-cli --features real-mice"
        );
        return ExitCode::FAILURE;
    }
    if service_has_a_mouse() {
        say(service::STOP_IT);
        return ExitCode::FAILURE;
    }
    with_folders(|folders| match Linux::new(folders) {
        Ok(computer) => code(rescue::restore(&computer, &mut say)),
        Err(e) => {
            eprintln!("It cannot start: {e}");
            ExitCode::FAILURE
        }
    })
}

fn with_folders(run: impl FnOnce(Folders) -> ExitCode) -> ExitCode {
    let folders = match made_up() {
        Some(root) => Some(Folders::below(&root)),
        None => Folders::of_this_computer(),
    };
    folders.map_or_else(
        || {
            eprintln!("I do not know your home folder: HOME is not set.");
            ExitCode::FAILURE
        },
        run,
    )
}
