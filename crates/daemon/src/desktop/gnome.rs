//! GNOME on Wayland: which window is in front. The shell itself tells nobody. An extension from
//! somebody else does, "Focused Window D-Bus". Who has it gets profiles that follow the app; it is
//! never installed or asked for. Facts with their sources: agents/desktops.md.
//!
//! **Everything it says has the title of the window in it.** Only `Front` reads that, and takes out the
//! class and the pid: the title gets no copy, so it can reach no log, no error and no file.
use super::{
    Focus, FocusSource, GNOME_SHELL, Late, Place, Window, forward, known, owner, owners, pause,
};
use serde::Deserialize;
use serde::de::{Deserializer, Error, Visitor};
use std::collections::HashMap;
use std::fmt;
use tokio::sync::mpsc::unbounded_channel;
use tokio::time::{Instant, timeout_at};
use zbus::zvariant::{OwnedValue, Signature, Type};
use zbus::{Connection, MatchRule, Message, MessageStream};

const EXTENSION: Place = Place {
    service: GNOME_SHELL,
    path: "/org/gnome/shell/extensions/FocusedWindow",
    interface: "org.gnome.shell.extensions.FocusedWindow",
};
/// What the shell says about all extensions.
const EXTENSIONS: Place = Place {
    service: GNOME_SHELL,
    path: "/org/gnome/Shell",
    interface: "org.gnome.Shell.Extensions",
};
const UUID: &str = "focused-window-dbus@flexagoon.com";

/// Longest text that is read. A real one has about 500 bytes, and mutter cuts titles.
const LONGEST: usize = 64 * 1024;
/// No program has a longer name.
const LONGEST_CLASS: usize = 1024;

/// The window in front, out of the JSON of the extension. `None` for `{}`, which is no window, and
/// also for what we do not understand: an error could quote it.
#[derive(Debug, PartialEq)]
struct Front(Option<Window>);

impl Type for Front {
    const SIGNATURE: &'static Signature = <&str>::SIGNATURE;
}

impl<'de> Deserialize<'de> for Front {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        struct Text;
        impl Visitor<'_> for Text {
            type Value = Front;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a text")
            }

            fn visit_str<E: Error>(self, text: &str) -> Result<Front, E> {
                Ok(Front(window(text)))
            }
        }
        from.deserialize_str(Text)
    }
}

fn window(text: &str) -> Option<Window> {
    /// All others are passed over.
    #[derive(Deserialize)]
    struct Said {
        wm_class: Option<String>,
        pid: Option<i64>,
    }
    let said = Some(text).filter(|text| text.len() <= LONGEST)?;
    let said: Said = serde_json::from_str(said).ok()?;
    let class = said.wm_class.filter(|class| class.len() <= LONGEST_CLASS);
    let pid = said.pid.and_then(|pid| u32::try_from(pid).ok());
    let window = Window {
        class: class.unwrap_or_default(),
        desktop_file: String::new(),
        pid: pid.filter(|pid| *pid > 0),
    };
    Some(window).filter(|window| *window != Window::default())
}

/// What became of the extension.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Extension {
    On,
    /// The person has it, and it does not work for now: GNOME switches it off while the screen is
    /// locked, and for a moment while it is updated. The next word follows.
    Rests,
    Off,
}

enum Event {
    /// GNOME has started, ended, or started again.
    Owner(Option<String>),
    /// Each with whoever says so.
    Extension(String, Extension),
    Focused(String, Option<Window>),
}

pub struct Gnome {
    pub bus: Connection,
}

impl FocusSource for Gnome {
    async fn run(self, tell: impl Fn(Focus) + Send + Sync + 'static) {
        let (events, mut arrived) = unbounded_channel();
        // Before anybody is asked, so that nothing falls in between.
        let streams = async {
            let switched = signals(&self.bus, EXTENSIONS, "ExtensionStateChanged").await?;
            let focused = signals(&self.bus, EXTENSION, "FocusChanged").await?;
            zbus::Result::Ok((owners(&self.bus, GNOME_SHELL).await?, switched, focused))
        };
        let Ok((changes, switched, focused)) = streams.await else {
            return tell(Focus::NotHere);
        };
        let _ = events.send(Event::Owner(owner(&self.bus, GNOME_SHELL).await));
        forward(changes, &events, |change| {
            let (_, _, now) = change
                .body()
                .deserialize::<(String, String, String)>()
                .ok()?;
            Some(Event::Owner(Some(now).filter(|name| !name.is_empty())))
        });
        forward(switched, &events, |signal| {
            Some(Event::Extension(sender(signal)?, extension(signal)?))
        });
        forward(focused, &events, |signal| {
            let Front(window) = signal.body().deserialize().ok()?;
            Some(Event::Focused(sender(signal)?, window))
        });
        // So that it ends with the bus.
        drop(events);

        let mut shell: Option<String> = None;
        // How often in a row there was no answer in time, and when it is asked again.
        let mut late: Option<(u32, Instant)> = None;
        loop {
            let event = match late {
                Some((_, at)) => timeout_at(at, arrived.recv()).await.map_err(|_| ()),
                None => Ok(arrived.recv().await),
            };
            let is_from_shell = |from: &String| shell.as_ref() == Some(from);
            let asks = match event {
                Err(()) => true,
                Ok(None) => return,
                Ok(Some(Event::Owner(now))) => {
                    let is_new = shell != now;
                    shell = now;
                    late = late.filter(|_| !is_new);
                    if shell.is_none() {
                        tell(Focus::NotHere);
                    }
                    is_new && shell.is_some()
                }
                Ok(Some(Event::Extension(from, now))) if is_from_shell(&from) => {
                    late = None;
                    if now == Extension::Off {
                        tell(Focus::NotHere);
                    }
                    now == Extension::On
                }
                Ok(Some(Event::Focused(from, window))) if is_from_shell(&from) => {
                    late = None;
                    tell(Focus::Works);
                    tell(Focus::Front(window));
                    false
                }
                Ok(Some(_)) => false,
            };
            if !asks {
                continue;
            }
            let Some(shell) = &shell else { continue };
            // By its own name, so that nobody else answers.
            let place = Place {
                service: shell,
                ..EXTENSION
            };
            let times = late.take().map_or(0, |(times, _)| times);
            match known(place.call(&self.bus, "Get", &()).await) {
                Ok(Some(Front(window))) => {
                    tell(Focus::Works);
                    tell(Focus::Front(window));
                }
                // Without the extension it says so at once.
                Ok(None) => tell(Focus::NotHere),
                Err(Late) => match pause(&self.bus, times) {
                    Some(pause) => late = Some((times + 1, Instant::now() + pause)),
                    None => tell(Focus::NotHere),
                },
            }
        }
    }
}

async fn signals(
    bus: &Connection,
    of: Place<'_>,
    name: &'static str,
) -> zbus::Result<MessageStream> {
    let rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(of.service.to_owned())?
        .path(of.path.to_owned())?
        .interface(of.interface.to_owned())?
        .member(name)?;
    // The shell has a word for each extension, and most are none of our business.
    let rule = match name {
        "ExtensionStateChanged" => rule.arg(0, UUID)?,
        _ => rule,
    };
    MessageStream::for_match_rule(rule.build(), bus, None).await
}

fn sender(signal: &Message) -> Option<String> {
    signal.header().sender().map(ToString::to_string)
}

/// `state` is a number of `ExtensionState` in `js/misc/extensionUtils.js` of gnome-shell, `enabled`
/// what the person wants. Seen in 51.2: 7 and 2 when the screen is locked, 8 and 1 afterwards, 99 when
/// it is removed.
fn extension(signal: &Message) -> Option<Extension> {
    let body = signal.body();
    let (_, about) = body
        .deserialize::<(&str, HashMap<String, OwnedValue>)>()
        .ok()?;
    let state = about.get("state").and_then(|s| f64::try_from(s).ok());
    let is_wanted = about.get("enabled").and_then(|on| bool::try_from(on).ok());
    let is = |number: f64| state == Some(number);
    Some(if is_wanted == Some(false) {
        Extension::Off
    } else if is(1.) {
        Extension::On
    } else if is(2.) || is(7.) || is(8.) {
        Extension::Rests
    } else {
        Extension::Off
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const TITLE: &str = "Letter to Anna";

    fn read(text: &str) -> zbus::Result<Front> {
        let signal = Message::signal("/a", "a.b", "FocusChanged")?.build(&text)?;
        signal.body().deserialize()
    }

    #[test]
    fn only_the_class_and_the_pid_are_read() {
        let window = |class: &str, pid| {
            let class = class.into();
            let desktop_file = String::new();
            Some(Window {
                class,
                desktop_file,
                pid,
            })
        };
        let long = "x".repeat(LONGEST_CLASS + 1);
        let endless = format!(r#"{{"title":"{}","wm_class":"a"}}"#, "x".repeat(LONGEST));
        for (text, front) in [
            (
                r#"{"title":"T","wm_class":"Mail","pid":7,"id":1,"area":{}}"#,
                window("Mail", Some(7)),
            ),
            // A window that wants to be taken for another one.
            (
                r#"{"title":"\",\"wm_class\":\"Bank","wm_class":"Mail"}"#,
                window("Mail", None),
            ),
            (r#"{"wm_class":null,"pid":7}"#, window("", Some(7))),
            (r#"{"wm_class":"Mail","pid":-1}"#, window("Mail", None)),
            (
                r#"{"wm_class":"Mail","pid":99999999999}"#,
                window("Mail", None),
            ),
            (
                &format!(r#"{{"wm_class":"{long}","pid":7}}"#),
                window("", Some(7)),
            ),
            (&endless, None),
            ("{}", None),
            ("", None),
            ("[1]", None),
            (r#"{"wm_class":"Mail","wm_class":"Bank"}"#, None),
        ] {
            assert_eq!(read(text).unwrap(), Front(front), "{text:.99}");
        }
    }

    /// `serde_json` quotes what it did not expect. It stops here.
    #[test]
    fn whether_the_extension_is_on() {
        for (state, enabled, is) in [
            (1., true, Extension::On),
            (2., true, Extension::Rests),
            (7., true, Extension::Rests),
            (8., true, Extension::Rests),
            (3., true, Extension::Off),
            (99., true, Extension::Off),
            // The person has switched it off, and it has not ended yet.
            (1., false, Extension::Off),
            (7., false, Extension::Off),
        ] {
            let about = HashMap::from([
                ("state", zbus::zvariant::Value::from(state)),
                ("enabled", enabled.into()),
            ]);
            let signal = Message::signal("/a", "a.b", "Changed").unwrap();
            let signal = signal.build(&("its name", about)).unwrap();
            assert!(extension(&signal) == Some(is), "{state} {enabled}");
        }
    }

    #[test]
    fn nothing_that_it_says_quotes_a_title() {
        let has_title = |what: &str| what.contains("Anna");
        for text in [
            format!(r#"{{"title":"{TITLE}","wm_class":"Mail","pid":7}}"#),
            format!(r#"{{"title":"{TITLE}","wm_class":"Mail","pid":"{TITLE}"}}"#),
            format!(r#"{{"title":"{TITLE}","wm_class":{{"{TITLE}":1}}}}"#),
            format!(r#"{{"title":"{TITLE}","#),
            format!(r#""{TITLE}""#),
        ] {
            let said = format!("{:?}", read(&text));
            assert!(!has_title(&said), "{said}");
        }
        // With something else around it.
        let signal = Message::signal("/a", "a.b", "FocusChanged").unwrap();
        let signal = signal.build(&(vec![TITLE], TITLE)).unwrap();
        let error = signal.body().deserialize::<Front>().unwrap_err();
        assert!(!has_title(&format!("{error} {error:?}")), "{error:?}");
    }
}
