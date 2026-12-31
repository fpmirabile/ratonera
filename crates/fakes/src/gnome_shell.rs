//! GNOME's shell as far as extensions go, with "Focused Window D-Bus" in it. What it says and when is
//! as seen in GNOME 51.2 (agents/desktops.md).
use crate::PrivateBus;
use crate::desktop::{Program, while_it};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use zbus::interface;
use zbus::zvariant::Value;

const UUID: &str = "focused-window-dbus@flexagoon.com";
const EXTENSION: &str = "/org/gnome/shell/extensions/FocusedWindow";

struct State {
    front: String,
    asked: u32,
    hangs: bool,
}

struct FocusedWindow(Arc<Mutex<State>>);

#[interface(name = "org.gnome.shell.extensions.FocusedWindow")]
impl FocusedWindow {
    #[zbus(name = "Get")]
    async fn get(&self) -> String {
        self.0.lock().unwrap().asked += 1;
        while_it(|| self.0.lock().unwrap().hangs).await;
        self.0.lock().unwrap().front.clone()
    }
}

/// Without any object nobody would answer. The real one says at once that there is no extension.
struct Extensions;

#[interface(name = "org.gnome.Shell.Extensions")]
impl Extensions {}

pub struct Shell {
    program: Program,
    state: Arc<Mutex<State>>,
    /// Its object is there.
    is_on: Mutex<bool>,
}

/// What the extension says about a window, with what we never want to know.
pub fn json(class: &str, pid: u32, title: &str) -> String {
    format!(
        r#"{{"title":{title:?},"wm_class":{class:?},"wm_class_instance":{class:?},"pid":{pid},"id":1912211715,"width":410,"focus":true,"display":{{}},"role":null,"area":{{}}}}"#
    )
}

impl Shell {
    /// The extension is not switched on yet.
    pub fn start(bus: &PrivateBus) -> Self {
        let mut shell = Self::without_the_name(bus);
        shell.program = shell.program.has_the_name("org.gnome.Shell");
        shell
    }

    /// Another program that says the same.
    pub fn without_the_name(bus: &PrivateBus) -> Self {
        Shell {
            program: Program::start(bus).serves("/org/gnome/Shell", Extensions),
            state: Arc::new(Mutex::new(State {
                front: "{}".into(),
                asked: 0,
                hangs: false,
            })),
            is_on: Mutex::new(false),
        }
    }

    /// Another app comes to the front. Without the extension nobody hears it.
    pub fn front(&self, json: &str) {
        self.state.lock().unwrap().front = json.into();
        if *self.is_on.lock().unwrap() {
            let of = "org.gnome.shell.extensions.FocusedWindow";
            self.program.signal(EXTENSION, of, "FocusChanged", &json);
        }
    }

    /// To one program alone, whether it wants to hear it or not.
    pub fn says_to(&self, whom: &str, json: &str) {
        let of = "org.gnome.shell.extensions.FocusedWindow";
        let bus = &self.program.bus;
        let sent = bus.emit_signal(Some(whom), EXTENSION, of, "FocusChanged", &json);
        self.program.wait(sent).unwrap();
    }

    fn object(&self, there: bool) {
        let bus = &self.program.bus;
        let mut is_on = self.is_on.lock().unwrap();
        if there && !*is_on {
            let object = FocusedWindow(self.state.clone());
            self.program.serve(EXTENSION, object);
        } else if !there && *is_on {
            let removed = async {
                bus.object_server()
                    .remove::<FocusedWindow, _>(EXTENSION)
                    .await
            };
            assert!(self.program.wait(removed).unwrap());
        }
        *is_on = there;
    }

    /// A number of `ExtensionState`, and whether the person wants it.
    fn tells(&self, state: f64, enabled: bool) {
        let about: HashMap<&str, Value<'_>> = [
            ("uuid", UUID.into()),
            ("state", state.into()),
            ("enabled", enabled.into()),
            ("error", "".into()),
        ]
        .into();
        let of = "org.gnome.Shell.Extensions";
        let body = (UUID, about);
        self.program
            .signal("/org/gnome/Shell", of, "ExtensionStateChanged", &body);
    }

    /// The person does it, in the settings of GNOME.
    pub fn switch(&self, on: bool) {
        if on {
            self.tells(2., true);
            self.tells(8., true);
            self.object(true);
            self.tells(1., true);
        } else {
            self.tells(1., false);
            self.tells(7., false);
            self.object(false);
            self.tells(2., false);
        }
    }

    pub fn lock(&self, on: bool) {
        if on {
            self.tells(7., true);
            self.object(false);
            self.tells(2., true);
        } else {
            self.tells(8., true);
            self.object(true);
            self.tells(1., true);
        }
    }

    /// The person removes it.
    pub fn remove(&self) {
        self.lock(true);
        self.tells(99., true);
    }

    /// How often somebody asked for the window. Not while it is off: then nobody hears it.
    pub fn asked(&self) -> u32 {
        self.state.lock().unwrap().asked
    }

    pub fn hangs(&self, hangs: bool) {
        self.state.lock().unwrap().hangs = hangs;
    }
}
