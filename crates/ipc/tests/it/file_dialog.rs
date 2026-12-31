//! Choosing a file with a made-up portal, on a bus of its own.
use crate::private_bus::PrivateBus;
use ratonera_ipc::choose_file;
use std::collections::HashMap;
use std::sync::mpsc::{Sender, channel};
use std::thread::JoinHandle;
use tokio::sync::oneshot;
use zbus::message::Header;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};
use zbus::{Connection, connection::Builder};

const NAME: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";

type Options = HashMap<String, OwnedValue>;

#[derive(Clone, Copy)]
enum Person {
    Chooses(&'static str),
    ChangesTheirMind,
    /// Something else ends the dialog.
    CannotDecide,
    /// The portal crashes while the dialog is open.
    SeesItCrash,
}

struct Portal {
    person: Person,
    asked: Sender<Asked>,
}

impl Portal {
    async fn ask(
        &self,
        method: &'static str,
        title: String,
        options: Options,
        header: Header<'_>,
        connection: &Connection,
    ) -> OwnedObjectPath {
        let text = |name: &str| match options.get(name).map(|v| &**v) {
            Some(Value::Str(text)) => text.to_string(),
            _ => String::new(),
        };
        let mut names: Vec<_> = options.keys().cloned().collect();
        names.sort();
        names.push(text("current_name"));
        self.asked.send((method, title, names)).unwrap();
        let sender = header.sender().unwrap().to_string();
        let to = sender.trim_start_matches(':').replace('.', "_");
        let handle = format!("{PATH}/request/{to}/{}", text("handle_token"));
        let (code, uris) = match self.person {
            Person::Chooses(uri) => (0u32, vec![uri]),
            Person::ChangesTheirMind => (1, vec![]),
            Person::CannotDecide => (2, vec![]),
            Person::SeesItCrash => {
                connection.release_name(NAME).await.unwrap();
                return handle.try_into().unwrap();
            }
        };
        let body = (code, HashMap::from([("uris", Value::from(uris))]));
        let request = "org.freedesktop.portal.Request";
        // Faster than the answer to the call.
        connection
            .emit_signal(
                Some(sender.as_str()),
                handle.as_str(),
                request,
                "Response",
                &body,
            )
            .await
            .unwrap();
        handle.try_into().unwrap()
    }
}

#[zbus::interface(name = "org.freedesktop.portal.FileChooser")]
impl Portal {
    async fn open_file(
        &self,
        parent: String,
        title: String,
        options: Options,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> OwnedObjectPath {
        assert_eq!(parent, "");
        let method = "OpenFile";
        self.ask(method, title, options, header, connection).await
    }

    async fn save_file(
        &self,
        parent: String,
        title: String,
        options: Options,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> OwnedObjectPath {
        assert_eq!(parent, "");
        let method = "SaveFile";
        self.ask(method, title, options, header, connection).await
    }
}

struct Running(Option<oneshot::Sender<()>>, Option<JoinHandle<()>>);

impl Drop for Running {
    fn drop(&mut self) {
        drop(self.0.take());
        self.1.take().unwrap().join().unwrap();
    }
}

fn start(bus: &PrivateBus, portal: Portal) -> Running {
    let (stop, stopped) = oneshot::channel();
    let (ready, is_ready) = channel();
    let address = bus.socket().to_owned();
    let thread = std::thread::spawn(move || {
        let mut runtime = tokio::runtime::Builder::new_current_thread();
        runtime.enable_all().build().unwrap().block_on(async {
            let builder = Builder::address(&*address).unwrap();
            let builder = builder.name(NAME).unwrap();
            let builder = builder.serve_at(PATH, portal).unwrap();
            let _connection = builder.build().await.unwrap();
            ready.send(()).unwrap();
            let _ = stopped.await;
        });
    });
    is_ready.recv().unwrap();
    Running(Some(stop), Some(thread))
}

/// The method, the title and the options.
type Asked = (&'static str, String, Vec<String>);

/// What the person did, and what the portal was asked.
fn choose(person: Person, new: Option<&str>) -> (Result<Option<String>, String>, Asked) {
    let bus = PrivateBus::start();
    let (asked, was_asked) = channel();
    let _portal = start(&bus, Portal { person, asked });
    let chosen = choose_file(bus.address(), "Which one?", new);
    let chosen = chosen.map(|file| file.map(|f| f.to_str().unwrap().to_owned()));
    (chosen.map_err(|e| e.to_string()), was_asked.recv().unwrap())
}

#[test]
fn a_file_is_chosen() {
    let uri = "file:///home/me/M%C3%BAsica%20y%20m%C3%A1s/100%25.toml";
    let file = Ok(Some("/home/me/Música y más/100%.toml".to_owned()));
    let (chosen, (method, title, options)) = choose(Person::Chooses(uri), None);
    assert_eq!(chosen, file);
    assert_eq!((method, title.as_str()), ("OpenFile", "Which one?"));
    assert_eq!(options, ["filters", "handle_token", ""]);
    let (chosen, (method, _, options)) = choose(Person::Chooses(uri), Some("new.toml"));
    assert_eq!(chosen, file);
    assert_eq!(method, "SaveFile");
    assert_eq!(options, ["current_name", "handle_token", "new.toml"]);
}

#[test]
fn no_file_is_chosen() {
    let (chosen, _) = choose(Person::ChangesTheirMind, None);
    assert_eq!(chosen, Ok(None));
    for person in [
        Person::CannotDecide,
        Person::SeesItCrash,
        Person::Chooses("https://example.org/x"),
        Person::Chooses("file:///x%"),
    ] {
        let (chosen, _) = choose(person, None);
        let why = chosen.unwrap_err();
        assert!(why.starts_with("No window to choose a file"), "{why}");
    }
}

#[test]
fn a_desktop_without_a_portal() {
    let bus = PrivateBus::start();
    assert!(choose_file(bus.address(), "Which one?", None).is_err());
}
