//! Talks to the service, on a thread of its own because every call waits for the answer. One order
//! after the other, so what is read after a change includes it.
use crate::view::{App, Came, Failure, News, Repair, Request, Thing, Truth, Way};
use crate::{logs, programs};
use ratonera_ipc::{
    Bus, CLOSING, Client, Error, Event, FILE_NAME, Fix, Listener, OnlyWindow, Result, Session,
    SharedMouse, choose_file, read_settings, save_settings,
};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{Receiver, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

#[derive(Debug)]
pub enum Order {
    Ask(Request),
    /// From the service.
    Event(Event),
    /// What came of asking the person for the permission.
    Permission(Result<(), Failure>),
    /// What came of letting the person choose a file.
    Chosen(Way, Result<Option<PathBuf>>),
    /// See `logs::read`.
    Logs(std::result::Result<String, String>),
    End,
}

/// The way to the service.
pub trait Reach {
    /// Fails if there is no way at all, not if the service does not run.
    fn session(&mut self) -> Result<&dyn Session>;
    /// Returns when it runs.
    fn start_service(&mut self) -> Result<()>;
    fn restart_service(&mut self) -> Result<()>;
    /// Returns when it is gone. One that has gone already is no error.
    fn stop_service(&mut self) -> Result<()>;
    /// The programs that a button could open, by name. The service does not know how to start one.
    fn apps(&mut self) -> Vec<App>;
    /// The person's folder for downloads.
    fn downloads(&self) -> Option<PathBuf>;
}

/// How long a window that closes waits for the last change to be saved.
const LAST_ANSWER: Duration = Duration::from_secs(5);
/// And, to end it, for a service that is just being started.
const STARTING: Duration = Duration::from_secs(10);

/// When the window has closed: everything that was changed is saved. `only` lets the next start open a
/// window of its own. `is_over`: the person has ended all of Ratonera somewhere else. `bus` is where the
/// service is.
pub fn end(
    app: &crate::App,
    orders: &Sender<Order>,
    worker: JoinHandle<()>,
    only: Option<OnlyWindow>,
    is_over: bool,
    bus: Bus,
) {
    if app.quits() || is_over {
        if let Some(only) = &only {
            only.ends();
        }
        // Unless it ends by itself, the service waits until the name is free.
        let is_done = save_all(app, orders, &worker, CLOSING);
        if app.quits() {
            let starts = !is_done && app.view().is_starting_service();
            quit(bus, if starts { STARTING } else { Duration::ZERO });
        }
        drop(only);
    } else {
        drop(only);
        save_all(app, orders, &worker, LAST_ANSWER);
    }
}

/// On a way of its own: the worker may still wait for a service that does not answer, and is gone
/// with this program. An error means that there is none, or that it hangs. Then it has the call, and
/// ends when it goes on.
fn quit(bus: Bus, starts: Duration) {
    if let Ok(client) = Client::with_patience(bus, Box::new(drop), CLOSING) {
        let _ = client.quit(starts);
    }
}

/// `patience`: for a service that does not answer, or for one that is ending. Returns whether the
/// worker has done everything.
fn save_all(
    app: &crate::App,
    orders: &Sender<Order>,
    worker: &JoinHandle<()>,
    patience: Duration,
) -> bool {
    let end = Instant::now() + patience;
    app.finish(patience);
    let _ = orders.send(Order::End);
    while !worker.is_finished() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(5));
    }
    worker.is_finished()
}

/// Does orders until the last one.
pub fn work(
    mut reach: impl Reach,
    orders: Receiver<Order>,
    again: Sender<Order>,
    ask_permission: fn() -> Result<(), Failure>,
    choose: fn(Way) -> Result<Option<PathBuf>>,
    tell: impl Fn(News),
) {
    for order in orders {
        match order {
            Order::End => break,
            // The person takes their time with the password. Meanwhile the rest goes on.
            Order::Ask(Request::Repair(Repair::Fix(Fix::GivePermission))) => {
                let again = again.clone();
                std::thread::spawn(move || drop(again.send(Order::Permission(ask_permission()))));
            }
            Order::Ask(Request::OneFile(way, None)) => {
                let again = again.clone();
                std::thread::spawn(move || drop(again.send(Order::Chosen(way, choose(way)))));
            }
            Order::Ask(Request::Logs) => {
                let again = again.clone();
                std::thread::spawn(move || drop(again.send(Order::Logs(logs::read()))));
            }
            order => answer(&mut reach, order).into_iter().for_each(&tell),
        }
    }
}

/// What the window has to know after this order.
pub fn answer(reach: &mut impl Reach, order: Order) -> Vec<News> {
    match order {
        Order::Ask(Request::Look) | Order::Event(Event::Changed) => vec![News::Now(look(reach))],
        // It may be back already, but it is another one.
        Order::Event(Event::Stopped) => {
            vec![News::Now(Err(Error::NotRunning)), News::Now(look(reach))]
        }
        Order::Event(Event::Pressed(event)) => vec![News::Pressed(event)],
        Order::Event(Event::Heard(event)) => vec![News::Heard(event)],
        Order::Event(Event::ListeningEnded) => vec![News::ListeningEnded],
        // Without a list the page still works.
        Order::Ask(Request::Programs) => {
            let programs = reach.session().and_then(|s| s.programs());
            vec![News::Programs(programs.unwrap_or_default())]
        }
        Order::Ask(Request::Apps) => vec![News::Apps(reach.apps())],
        Order::Ask(Request::Share(mouse)) => {
            let folder = reach.downloads().or_else(std::env::home_dir);
            let folder = folder.map_or(String::new(), |f| f.display().to_string());
            let shared = reach.session().and_then(|s| s.share_mouse(mouse));
            vec![News::Shared(mouse, shared.map(|shared| (shared, folder)))]
        }
        Order::Ask(Request::SaveShared(shared, folder)) => {
            vec![News::SharedSaved(save(&shared, &folder))]
        }
        Order::Ask(Request::OneFile(way, path)) => {
            let path = path.map_or(Err("Which file?".into()), |path| typed(&path, "The path"));
            let came = path.and_then(|path| one_file(reach, way, &path, false));
            vec![News::OneFile(way, came)]
        }
        Order::Chosen(way, chosen) => {
            let came = match chosen {
                Ok(Some(path)) => one_file(reach, way, &path, true),
                Ok(None) => Ok(Came::Nothing),
                Err(_) => {
                    let folder = reach.downloads().or_else(std::env::home_dir);
                    let path = folder.unwrap_or_default().join(FILE_NAME);
                    Ok(Came::NoDialog(path.display().to_string()))
                }
            };
            vec![News::OneFile(way, came)]
        }
        Order::Ask(Request::BringIn(all)) => {
            let done = reach.session().and_then(|service| {
                let old = Box::new(service.all_settings()?);
                let file = service.bring_in((*all).clone())?;
                let new = all.clone();
                Ok(News::Replaced { old, new, file })
            });
            let (news, result) = match done {
                Ok(news) => (Some(news), Ok(())),
                Err(e) => (None, Err(e)),
            };
            let answer = News::Answer {
                to: Request::BringIn(all),
                result,
                now: Some(look(reach)),
            };
            news.into_iter().chain([answer]).collect()
        }
        Order::Ask(to) => {
            let result = carry_out(reach, &to);
            // These change nothing that is read.
            let is_brief = matches!(
                to,
                Request::Watch(_)
                    | Request::Listen(..)
                    | Request::Find(_)
                    | Request::Try(_)
                    | Request::StopMacros
                    | Request::LookAtDesktop
            );
            let now = (!is_brief).then(|| look(reach));
            vec![News::Answer { to, result, now }]
        }
        Order::Permission(given) => {
            let look_again = |()| Ok(reach.session()?.fix(Fix::LookAgain)?);
            let result = given.and_then(look_again);
            vec![News::Permission(result, look(reach))]
        }
        Order::Logs(logs) => vec![News::Logs(logs)],
        Order::End => vec![],
    }
}

fn carry_out(reach: &mut impl Reach, request: &Request) -> Result<()> {
    match request {
        Request::Repair(Repair::StartService) => return reach.start_service(),
        Request::Repair(Repair::RestartService) => return reach.restart_service(),
        Request::Repair(Repair::StopService) => return reach.stop_service(),
        _ => {}
    }
    let service = reach.session()?;
    match request {
        Request::Save { based_on, settings } => {
            service.set_settings(*based_on, settings.clone()).map(drop)
        }
        Request::UseSavedDpi(mouse) => service.use_saved_dpi(*mouse),
        Request::Aside(Thing::Speed(mouse, speed)) => service.set_desktop_speed(*mouse, *speed),
        Request::Aside(Thing::Profile(profile)) => service.choose_profile(profile.as_ref()),
        Request::Aside(Thing::StartWithSystem(on)) => service.start_with_system(*on),
        Request::Aside(Thing::Description(mouse, Some(description))) => {
            service.add_mouse(*mouse, description.clone())
        }
        Request::Aside(Thing::Description(mouse, None)) => service.forget_mouse(*mouse),
        Request::GiveBack(Some(mouse)) => service.give_back(*mouse).map(drop),
        Request::GiveBack(None) => service.give_back_all().map(drop),
        Request::Watch(Some(mouse)) => service.watch(*mouse),
        Request::Watch(None) => service.end_watching(),
        Request::Listen(mouse, true) => service.listen(*mouse),
        Request::Listen(mouse, false) => service.end_listening(*mouse),
        Request::Find(mouse) => service.find_buttons(*mouse),
        Request::Try(Some(settings)) => service.preview((**settings).clone()),
        Request::Try(None) => service.end_preview(),
        Request::Resume => service.resume(),
        Request::StopMacros => service.stop_macros(),
        Request::SetTouchpad(touchpad, wanted) => service.set_touchpad(*touchpad, *wanted),
        Request::LookAtDesktop => service.look_at_desktop(),
        Request::Repair(Repair::Fix(fix)) => service.fix(*fix),
        // Done elsewhere: a touchpad and the document have requests of their own.
        Request::Look
        | Request::Programs
        | Request::Apps
        | Request::Logs
        | Request::Share(_)
        | Request::SaveShared(..)
        | Request::OneFile(..)
        | Request::BringIn(_)
        | Request::Repair(_)
        | Request::Aside(Thing::Settings(_) | Thing::All(_) | Thing::Touchpad(..)) => Ok(()),
    }
}

/// `folder` is what the person has typed. Returns where the file is.
fn save(shared: &SharedMouse, folder: &str) -> std::result::Result<String, String> {
    let folder = typed(folder, "A folder")?;
    let saved = shared.save(&folder);
    let saved = saved.map_err(|e| format!("Not saved in {}: {e}.", folder.display()))?;
    Ok(saved.display().to_string())
}

/// `what` it is.
fn typed(path: &str, what: &str) -> std::result::Result<PathBuf, String> {
    let path = match (path.strip_prefix('~'), std::env::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest.trim_start_matches('/')),
        _ => path.into(),
    };
    match path.is_absolute() {
        true => Ok(path),
        false => Err(format!("{what} has to begin with / or ~.")),
    }
}

/// `replaces`: the person was asked about a file that is there already.
fn one_file(
    reach: &mut impl Reach,
    way: Way,
    path: &Path,
    replaces: bool,
) -> std::result::Result<Came, String> {
    let service = reach.session().map_err(|e| e.to_string())?;
    match way {
        Way::Save => {
            save_settings(service, path, replaces)?;
            Ok(Came::Saved(path.display().to_string()))
        }
        Way::Bring => {
            let file = read_settings(service, path)?;
            let now = service.all_settings().map_err(|e| e.to_string())?;
            Ok(Came::Read(Box::new([now, file])))
        }
    }
}

/// In the window of the desktop. Blocks until the person has answered.
pub fn choose(way: Way) -> Result<Option<PathBuf>> {
    let (title, new) = match way {
        Way::Save => ("Save settings", Some(FILE_NAME)),
        Way::Bring => ("Load settings", None),
    };
    choose_file(Bus::Session, title, new)
}

fn look(reach: &mut impl Reach) -> Result<Truth> {
    let service = reach.session()?;
    let state = service.state()?;
    let (revision, settings) = service.settings()?;
    Ok(Truth {
        state,
        settings,
        revision,
    })
}

/// Shorter than `Client` would wait: a person is looking.
const PATIENCE: Duration = Duration::from_secs(5);

/// The service on the bus.
pub struct OnBus {
    bus: Bus,
    client: Option<Client>,
    events: Sender<Order>,
    downloads: Option<PathBuf>,
}

impl OnBus {
    pub fn new(bus: Bus, events: Sender<Order>, downloads: Option<PathBuf>) -> Self {
        OnBus {
            bus,
            client: None,
            events,
            downloads,
        }
    }

    fn client(&mut self) -> Result<&Client> {
        if self.client.is_none() {
            let events = self.events.clone();
            let listener: Listener = Box::new(move |e| drop(events.send(Order::Event(e))));
            let client = Client::with_patience(self.bus.clone(), listener, PATIENCE)?;
            self.client = Some(client);
        }
        Ok(self.client.as_ref().expect("connected above"))
    }
}

impl Reach for OnBus {
    fn session(&mut self) -> Result<&dyn Session> {
        Ok(self.client()?)
    }

    fn start_service(&mut self) -> Result<()> {
        self.client()?.start_service()
    }

    fn restart_service(&mut self) -> Result<()> {
        self.client()?.restart_service()
    }

    fn stop_service(&mut self) -> Result<()> {
        self.client()?.stop_service()
    }

    fn apps(&mut self) -> Vec<App> {
        programs::installed(&programs::folders())
    }

    fn downloads(&self) -> Option<PathBuf> {
        self.downloads.clone()
    }
}

/// Asks for the password in the way of the system and applies the rule of the package. Blocks until
/// the person has answered.
pub fn ask_permission() -> Result<(), Failure> {
    let program = std::env::current_exe().unwrap_or_default();
    // `/usr/bin/ratonera-ui` belongs to `/usr/lib/ratonera/`.
    let place = program.parent().and_then(Path::parent);
    let helper = place.map(|p| p.join("lib/ratonera/give-permission"));
    run_as_root("pkexec", &helper.unwrap_or_default())
}

fn run_as_root(pkexec: &str, helper: &Path) -> Result<(), Failure> {
    let only = |why: &str| {
        Err(Failure {
            why: why.into(),
            command: String::new(),
        })
    };
    if !helper.is_file() {
        return only(
            "The part that gives the permission is not installed. Install Ratonera again.",
        );
    }
    let failed = |why: &str| {
        Err(Failure {
            why: format!("{why} This does the same in a terminal:"),
            command: format!("sudo {}", helper.display()),
        })
    };
    let status = Command::new(pkexec).arg(helper).status();
    // Source of the codes: pkexec(1), "Return value".
    match status.map(|s| s.code()) {
        Ok(Some(0)) => Ok(()),
        Ok(Some(126)) => only("The password was not given, so nothing has changed."),
        Ok(_) => failed("That did not work."),
        Err(_) => failed("Your system has no window that asks for the password."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// With programs that only answer, in place of the one that asks for the password.
    #[test]
    fn every_way_the_password_window_can_end_is_explained() {
        let folder = std::env::temp_dir().join(format!("ratonera-ui-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let helper = folder.join("give-permission");
        let missing = run_as_root("true", &helper).unwrap_err().why;
        assert!(missing.contains("not installed"), "{missing}");
        // Run with `sh`, it ends with this code.
        fs::write(&helper, "exit 126").unwrap();
        assert_eq!(run_as_root("true", &helper), Ok(()));
        let not_given = run_as_root("sh", &helper).unwrap_err();
        assert!(not_given.why.contains("nothing has changed"));
        assert_eq!(not_given.command, "");
        for other in ["false", "no-such-program"] {
            let command = run_as_root(other, &helper).unwrap_err().command;
            assert_eq!(command, format!("sudo {}", helper.display()));
        }
        fs::remove_dir_all(folder).unwrap();
    }
}
