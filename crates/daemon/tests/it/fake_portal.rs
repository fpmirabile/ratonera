//! The portal for global shortcuts, made up from what `agents/desktops.md` and the sources named
//! there say about the real ones. On a private bus only. No key is pressed anywhere: a test says that
//! one was.
use ratonera_fakes::PrivateBus;
use ratonera_fakes::desktop::Program;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex, MutexGuard};
use zbus::message::Header;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};
use zbus::{Connection, fdo, interface};

const NAME: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const SHORTCUTS: &str = "org.freedesktop.portal.GlobalShortcuts";
const REQUEST: &str = "org.freedesktop.portal.Request";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Keeps what it knows, and a refused shortcut without a key.
    Kde,
    /// Remembers no refusal.
    Gnome,
    /// Asks nobody, gives no key and does not say so.
    Hyprland,
    /// Sway, Cinnamon and others.
    NoShortcuts,
    /// It does not know programs from outside a sandbox by name, and does not need to.
    Old,
    /// Our desktop file is not installed.
    NoDesktopFile,
}

/// What the person does in the window of the desktop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Person {
    #[default]
    Agrees,
    Chooses(&'static str),
    Refuses,
    /// They are not asked: the part of the desktop that would do it answers with an error.
    Fails,
    /// Until `Portal::person`.
    Thinks,
}

type About = HashMap<String, OwnedValue>;

struct Question {
    request: OwnedObjectPath,
    from: String,
    /// With the keys that were asked for.
    ids: Vec<(String, String)>,
}

/// Survives a restart of the portal, like the settings of the desktop. Only what is `known`: see
/// `Portal::restarts`.
#[derive(Default)]
struct Inner {
    /// By id, the key.
    known: BTreeMap<String, String>,
    /// In the order they were asked, each with the ids that were new.
    questions: Vec<Vec<String>>,
    person: Person,
    open: Option<Question>,
    /// Who has said a name.
    apps: BTreeSet<String>,
    /// Who has asked anything.
    callers: BTreeSet<String>,
    /// Who has it, and its ids.
    sessions: HashMap<OwnedObjectPath, (String, Vec<String>)>,
    requests: u32,
}

pub struct Portal {
    program: Program,
    kind: Kind,
    inner: Arc<Mutex<Inner>>,
}

struct Registry(Arc<Mutex<Inner>>, Kind);

#[interface(name = "org.freedesktop.host.portal.Registry")]
impl Registry {
    fn register(
        &self,
        app: &str,
        _options: About,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<()> {
        assert_eq!(app, "io.github.ratonera");
        let mut inner = self.0.lock().unwrap();
        let from = header.sender().unwrap().to_string();
        if inner.apps.contains(&from) {
            return Err(fdo::Error::Failed("There is a name already".into()));
        }
        assert!(!inner.callers.contains(&from), "not the first question");
        inner.apps.insert(from.clone());
        if self.1 == Kind::NoDesktopFile {
            inner.apps.remove(&from);
            return Err(fdo::Error::Failed("Could not register app ID".into()));
        }
        Ok(())
    }
}

struct Shortcuts(Arc<Mutex<Inner>>, Kind);

impl Shortcuts {
    fn request(&self, header: &Header<'_>, options: &About) -> (OwnedObjectPath, String) {
        let from = header.sender().unwrap().to_string();
        let mut inner = self.0.lock().unwrap();
        inner.requests += 1;
        inner.callers.insert(from.clone());
        let token = <&str>::try_from(&options["handle_token"]).unwrap();
        assert!(token.chars().all(|c| c.is_ascii_alphanumeric()), "{token}");
        let us = from.trim_start_matches(':').replace('.', "_");
        let path = format!("{PATH}/request/{us}/{token}");
        (path.try_into().unwrap(), from)
    }
}

async fn respond(bus: &Connection, to: &str, request: &OwnedObjectPath, code: u32, with: Results) {
    let body = (code, with);
    bus.emit_signal(Some(to), request, REQUEST, "Response", &body)
        .await
        .unwrap();
}

type Results = HashMap<&'static str, Value<'static>>;

/// `a(sa{sv})`, as the desktop writes the keys.
fn shown(kind: Kind, keys: &[(String, String)]) -> Vec<(String, HashMap<String, Value<'static>>)> {
    let text = |key: &str| match kind {
        Kind::Hyprland => String::new(),
        _ if key.is_empty() => String::new(),
        Kind::Gnome => format!("Press {}", key.replace('_', " ")),
        _ => match key {
            "Insert" => "Ins".into(),
            "Page_Up" => "PgUp".into(),
            _ => key.into(),
        },
    };
    let about = |key: &str| {
        HashMap::from([
            ("description".to_owned(), Value::from("anything")),
            ("trigger_description".to_owned(), Value::from(text(key))),
        ])
    };
    keys.iter()
        .map(|(id, key)| (id.clone(), about(key)))
        .collect()
}

#[interface(name = "org.freedesktop.portal.GlobalShortcuts")]
impl Shortcuts {
    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        if self.1 == Kind::Kde { 2 } else { 1 }
    }

    async fn create_session(
        &self,
        options: About,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> fdo::Result<OwnedObjectPath> {
        let (request, from) = self.request(&header, &options);
        let needs_name = !matches!(self.1, Kind::Old);
        if needs_name && !self.0.lock().unwrap().apps.contains(&from) {
            return Err(fdo::Error::AccessDenied("An app id is required".into()));
        }
        let token = <&str>::try_from(&options["session_handle_token"]).unwrap();
        let session = request.as_str().replace("/request/", "/session/");
        assert!(session.ends_with(token));
        let path: OwnedObjectPath = session.clone().try_into().unwrap();
        let of = (from.clone(), vec![]);
        self.0.lock().unwrap().sessions.insert(path, of);
        let with = HashMap::from([("session_handle", Value::from(session))]);
        // Before what the call returns: a program that listens too late would miss it.
        respond(bus, &from, &request, 0, with).await;
        Ok(request)
    }

    async fn bind_shortcuts(
        &self,
        session: OwnedObjectPath,
        shortcuts: Vec<(String, About)>,
        _parent: &str,
        options: About,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> OwnedObjectPath {
        let (request, from) = self.request(&header, &options);
        assert!(!shortcuts.is_empty(), "some portals crash");
        let wanted = |(id, about): (String, About)| {
            assert!(<&str>::try_from(&about["description"]).is_ok_and(|d| !d.is_empty()));
            let key = <&str>::try_from(&about["preferred_trigger"]).unwrap();
            (id, key.to_owned())
        };
        let ids: Vec<_> = shortcuts.into_iter().map(wanted).collect();
        let (question, person) = {
            let mut inner = self.0.lock().unwrap();
            let bound = &mut inner.sessions.get_mut(&session).unwrap().1;
            assert!(bound.is_empty(), "bound twice");
            *bound = ids.iter().map(|(id, _)| id.clone()).collect();
            if self.1 == Kind::Kde {
                let bound = bound.clone();
                inner.known.retain(|id, _| bound.contains(id));
            }
            let new = |(id, _): &&(String, String)| !inner.known.contains_key(id);
            let new: Vec<_> = ids.iter().filter(new).map(|(id, _)| id.clone()).collect();
            let is_asked = !new.is_empty() && self.1 != Kind::Hyprland;
            let fails = inner.person == Person::Fails;
            let person = match is_asked {
                true => inner.person,
                false => Person::Agrees,
            };
            if is_asked && !fails {
                inner.questions.push(new);
            }
            let question = Question {
                request: request.clone(),
                from,
                ids,
            };
            (question, person)
        };
        if person == Person::Thinks {
            self.0.lock().unwrap().open = Some(question);
        } else {
            answer(bus, &self.0, self.1, question, person).await;
        }
        request
    }
}

/// The person closes the window of the desktop.
async fn answer(
    bus: &Connection,
    inner: &Arc<Mutex<Inner>>,
    kind: Kind,
    question: Question,
    person: Person,
) {
    let Question {
        request, from, ids, ..
    } = question;
    let (code, keys) = {
        let mut inner = inner.lock().unwrap();
        let known = &mut inner.known;
        // One that is known makes a yes of it: `xdg-desktop-portal-kde`, `globalshortcuts.cpp`.
        let knows_one = ids.iter().any(|(id, _)| known.contains_key(id));
        for (id, key) in &ids {
            if known.contains_key(id) {
                continue;
            }
            match person {
                Person::Agrees => drop(known.insert(id.clone(), key.clone())),
                Person::Chooses(key) => drop(known.insert(id.clone(), key.into())),
                Person::Refuses if kind == Kind::Kde => {
                    known.insert(id.clone(), String::new());
                }
                Person::Refuses | Person::Fails => {}
                Person::Thinks => unreachable!(),
            }
        }
        let key = |id: &String| known.get(id).cloned().unwrap_or_default();
        let keys: Vec<_> = ids.iter().map(|(id, _)| (id.clone(), key(id))).collect();
        match (person, kind) {
            (Person::Refuses, Kind::Kde) if !knows_one => (1, vec![]),
            (Person::Refuses, Kind::Kde) => (0, keys),
            (Person::Refuses | Person::Fails, _) => (2, vec![]),
            _ => (0, keys),
        }
    };
    let mut with = HashMap::new();
    if code == 0 {
        with.insert("shortcuts", Value::from(shown(kind, &keys)));
    }
    respond(bus, &from, &request, code, with).await;
}

impl Portal {
    pub fn start(bus: &PrivateBus, kind: Kind) -> Self {
        Self::with(bus, kind, Arc::default())
    }

    fn with(bus: &PrivateBus, kind: Kind, inner: Arc<Mutex<Inner>>) -> Self {
        let mut program = Program::start(bus);
        if kind != Kind::NoShortcuts {
            program = program.serves(PATH, Shortcuts(inner.clone(), kind));
        }
        if kind != Kind::Old {
            program.serve(PATH, Registry(inner.clone(), kind));
        }
        if kind == Kind::Hyprland {
            program = program.has_the_name("org.freedesktop.impl.portal.desktop.hyprland");
        }
        Portal {
            program: program.has_the_name(NAME),
            kind,
            inner,
        }
    }

    /// It crashes, and all sessions with it. `None` until it starts again.
    pub fn crashes(self) -> impl FnOnce(&PrivateBus) -> Self {
        let (kind, inner) = (self.kind, self.inner.clone());
        {
            let mut inner = inner.lock().unwrap();
            inner.sessions.clear();
            inner.apps.clear();
            inner.callers.clear();
            inner.open = None;
        }
        let bus = self.program.bus.clone();
        self.program.wait(bus.close()).unwrap();
        drop(self);
        move |bus| Self::with(bus, kind, inner)
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap()
    }

    /// What they do from now on, also with a question that is open.
    pub fn person(&self, does: Person) {
        let open = {
            let mut inner = self.inner();
            inner.person = does;
            inner.open.take()
        };
        if let Some(question) = open {
            let answer = answer(&self.program.bus, &self.inner, self.kind, question, does);
            self.program.wait(answer);
        }
    }

    /// The ids that were new, for each time that the person was asked.
    pub fn questions(&self) -> Vec<Vec<String>> {
        self.inner().questions.clone()
    }

    /// The question is still on the screen: whoever asked it is there.
    pub fn is_asking(&self) -> bool {
        let from = self.inner().open.as_ref().map(|q| q.from.clone());
        from.is_some_and(|from| self.is_there(&from))
    }

    fn is_there(&self, who: &str) -> bool {
        let bus = &self.program.bus;
        let dbus = "org.freedesktop.DBus";
        let asked = bus.call_method(Some(dbus), "/", Some(dbus), "NameHasOwner", &who);
        let answer = self.program.wait(asked).unwrap();
        answer.body().deserialize().unwrap()
    }

    /// Of the sessions that are open, with their ids.
    pub fn sessions(&self) -> Vec<Vec<String>> {
        self.open().into_iter().map(|(.., ids)| ids).collect()
    }

    fn open(&self) -> Vec<(OwnedObjectPath, String, Vec<String>)> {
        let all = self.inner().sessions.clone().into_iter();
        all.map(|(path, (who, ids))| (path, who, ids))
            .filter(|(_, who, _)| self.is_there(who))
            .collect()
    }

    /// The one that is open, and who has it.
    pub fn session(&self) -> (OwnedObjectPath, String) {
        let (path, who, _) = self.open().swap_remove(0);
        (path, who)
    }

    /// How many questions there were in all, of every kind.
    pub fn requests(&self) -> u32 {
        self.inner().requests
    }

    /// The desktop says that this key went down or up. Returns whether anybody was told.
    pub fn key(&self, key: &str, down: bool) -> bool {
        let known = self.inner().known.clone();
        let name = if down { "Activated" } else { "Deactivated" };
        let mut is_told = false;
        for (session, who, ids) in self.open() {
            for id in ids
                .iter()
                .filter(|id| known.get(*id).is_some_and(|k| k == key))
            {
                let body = (&session, id, 7u64, HashMap::<&str, Value<'_>>::new());
                self.emit(&who, PATH, SHORTCUTS, name, &body);
                is_told = true;
            }
        }
        is_told
    }

    /// The person gives every shortcut this key in the settings of the desktop. Empty: none.
    pub fn assign(&self, key: &str) {
        self.inner()
            .known
            .values_mut()
            .for_each(|k| *k = key.into());
        for (session, who, ids) in self.open() {
            let keys: Vec<_> = ids.into_iter().map(|id| (id, key.to_owned())).collect();
            let body = (&session, shown(self.kind, &keys));
            self.emit(&who, PATH, SHORTCUTS, "ShortcutsChanged", &body);
        }
    }

    /// The desktop ends all sessions by itself.
    pub fn closes(&self) {
        for (session, who, _) in self.open() {
            let of = "org.freedesktop.portal.Session";
            let about = HashMap::<&str, Value<'_>>::new();
            self.emit(&who, session.as_str(), of, "Closed", &(about,));
            self.inner().sessions.remove(&session);
        }
    }

    fn emit<B>(&self, to: &str, path: &str, of: &str, name: &str, body: &B)
    where
        B: serde::Serialize + zbus::zvariant::DynamicType,
    {
        let signal = self.program.bus.emit_signal(Some(to), path, of, name, body);
        self.program.wait(signal).unwrap();
    }
}
