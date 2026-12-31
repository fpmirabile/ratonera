//! The settings of touchpads on GNOME and Cinnamon, which have one set for all of them. Both read
//! them through the program `gsettings`, which comes with them. It knows the defaults and what an
//! administrator has locked, and it writes what the person has for good.
//!
//! Sources: `gio/gsettings-tool.c` and `gio/gsettingsbackend.c` of glib 2.90.3; `org.gnome.desktop.peripherals.gschema.xml.in` of
//! gsettings-desktop-schemas 51.0 and the same file of cinnamon-desktop 6.8.4, with their enums; `engine/dconf-engine.c`
//! and `service/dconf-writer.c` of dconf 51.0.
use super::ANSWER;
use super::start::find;
use crate::orders::touchpad::{Change, Clicks, Keeper, Reading, Setting, Value};
use ratonera_ipc::WhichTouchpad;
use std::collections::BTreeMap;
use std::process::{Output, Stdio};
use tokio::process::Command;
use tokio::time::timeout;
use zbus::{Connection, MatchRule, Message, MessageStream};

fn schema(keeper: Keeper) -> &'static str {
    match keeper {
        Keeper::Cinnamon => "org.cinnamon.desktop.peripherals.touchpad",
        _ => "org.gnome.desktop.peripherals.touchpad",
    }
}

/// There is a key `scroll-speed` too, but mutter 51.2 does not read it.
const KEYS: [(Setting, &str); 5] = [
    (Setting::Speed, "speed"),
    (Setting::NaturalScroll, "natural-scroll"),
    (Setting::TapToClick, "tap-to-click"),
    (Setting::IgnoreWhileTyping, "disable-while-typing"),
    (Setting::TwoFingerRightClick, "click-method"),
];
const CLICKS: [(Clicks, &str); 4] = [
    (Clicks::Default, "'default'"),
    (Clicks::None, "'none'"),
    (Clicks::Areas, "'areas'"),
    (Clicks::Fingers, "'fingers'"),
];

/// `'enabled'`, `'disabled'` or `'disabled-on-external-mouse'`. Written in `switch_on` only.
const SEND_EVENTS: &str = "send-events";
const OFF: &str = "'disabled'";

/// Which settings it works on.
#[derive(Clone, Copy, PartialEq)]
enum Of {
    ThePerson,
    /// Nobody: it has only the defaults, and nothing that it does is kept.
    TheSchema,
}

/// `None` if it is not there or did not end by itself in time. Then a change can still come: dconf's
/// own service makes it, and the program only waits for that.
async fn run(path: &str, of: Of, args: &[&str]) -> Option<Output> {
    let mut program = Command::new(find("gsettings", path)?);
    if of == Of::TheSchema {
        program.env("GSETTINGS_BACKEND", "memory");
    }
    let output = program
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .output();
    let output = timeout(ANSWER, output).await.ok()?.ok()?;
    output.status.code().is_some().then_some(output)
}

/// Lines such as `org.gnome.desktop.peripherals.touchpad speed 0.0`.
fn parse(text: &str, schema: &str) -> Reading {
    let keys: BTreeMap<&str, &str> = { text.lines() }
        .filter_map(|line| line.strip_prefix(schema)?.trim().split_once(' '))
        .collect();
    let value = |key| match *keys.get(key)? {
        "true" => Some(Value::Switch(true)),
        "false" => Some(Value::Switch(false)),
        text => match CLICKS.iter().find(|(_, name)| *name == text) {
            Some((clicks, _)) => Some(Value::Clicks(*clicks)),
            None => { text.parse().ok() }
                .filter(|n: &f64| n.is_finite())
                .map(Value::Number),
        },
    };
    let mode = keys.get(SEND_EVENTS).copied();
    Reading {
        id: None,
        which: WhichTouchpad::All,
        is_on: mode != Some(OFF),
        off_with_mouse: mode == Some("'disabled-on-external-mouse'"),
        values: { KEYS.iter() }
            .filter_map(|(setting, key)| Some((*setting, value(key)?)))
            .collect(),
    }
}

async fn list(path: &str, of: Of, keeper: Keeper) -> Option<Reading> {
    let schema = schema(keeper);
    let output = run(path, of, &["list-recursively", schema]).await?;
    let text = String::from_utf8(output.stdout).ok()?;
    Some(parse(&text, schema)).filter(|reading| !reading.values.is_empty())
}

pub(super) async fn read(path: &str, keeper: Keeper) -> Option<Reading> {
    list(path, Of::ThePerson, keeper).await
}

/// False if nobody knows what became of it.
pub(super) async fn write(path: &str, keeper: Keeper, change: &Change) -> bool {
    let Some((_, key)) = KEYS.iter().find(|(setting, _)| *setting == change.setting) else {
        return true;
    };
    let schema = schema(keeper);
    let is_it = |reading: Option<Reading>| {
        let value = reading.and_then(|reading| reading.values.get(&change.setting).copied());
        value.is_some_and(|value| value.is(change.to))
    };
    // Nobody says whether the person had chosen a value or never touched it. If the default were
    // written, the one of today would be theirs for ever. We ask for it first: whoever resets to find
    // out leaves the person with a value that is neither theirs nor ours if we end right then.
    if change.is_back && is_it(list(path, Of::TheSchema, keeper).await) {
        let reset = run(path, Of::ThePerson, &["reset", schema, key]).await;
        // An administrator can have another default, which only dconf knows.
        if reset.is_none() || is_it(read(path, keeper).await) {
            return reset.is_some();
        }
    }
    let value = match change.to {
        Value::Switch(on) => on.to_string(),
        // With a point also when it is a whole number.
        Value::Number(number) => format!("{number:?}"),
        Value::Clicks(clicks) => {
            let name = CLICKS.iter().find(|(c, _)| *c == clicks);
            name.map_or("", |(_, name)| name).to_owned()
        }
    };
    let set = ["set", schema, key, &value];
    run(path, Of::ThePerson, &set).await.is_some()
}

/// Only for one that is `OFF`: "off with a mouse" is the person's own choice.
pub(super) async fn switch_on(path: &str, keeper: Keeper) {
    let set = ["set", schema(keeper), SEND_EVENTS, "'enabled'"];
    run(path, Of::ThePerson, &set).await;
}

/// Whenever a setting of any program changes, which is when a person does something. The bus could
/// leave out the others, but zbus compares a path only with arguments that are declared as one.
pub(super) async fn changes(bus: &Connection) -> zbus::Result<MessageStream> {
    let rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .path("/ca/desrt/dconf/Writer/user")?
        .interface("ca.desrt.dconf.Writer")?
        .member("Notify")?
        .build();
    MessageStream::for_match_rule(rule, bus, None).await
}

/// The first argument is one key, or a folder with the names below it in the second.
pub(super) fn is_about(signal: &Message, keeper: Keeper) -> bool {
    let folder = format!("/{}/", schema(keeper).replace('.', "/"));
    let body = signal.body();
    let Ok((start, below, _)) = body.deserialize::<(&str, Vec<&str>, &str)>() else {
        return false;
    };
    let mut changed = below.iter().map(|name| format!("{start}{name}"));
    // Also a whole folder around ours that was put back.
    changed.any(|key| key.starts_with(&folder) || key.ends_with('/') && folder.starts_with(&key))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_it_prints() {
        let schema = schema(Keeper::Gnome);
        let line = |rest: &str| format!("{schema} {rest}\n");
        let text = line("click-method 'fingers'")
            + &line("disable-while-typing true")
            + &line("natural-scroll false")
            + &line("scroll-speed 1.0")
            + &line("send-events 'disabled-on-external-mouse'")
            + &line("speed -0.25")
            + &line("tap-to-click something new");
        let reading = parse(&text, schema);
        assert!(reading.is_on && reading.off_with_mouse);
        let values = [
            (Setting::Speed, Value::Number(-0.25)),
            (Setting::NaturalScroll, Value::Switch(false)),
            (Setting::IgnoreWhileTyping, Value::Switch(true)),
            (Setting::TwoFingerRightClick, Value::Clicks(Clicks::Fingers)),
        ];
        assert_eq!(reading.values, values.into());
        let reading = parse(&line("send-events 'disabled'"), schema);
        assert!(!reading.is_on && !reading.off_with_mouse && reading.values.is_empty());
    }

    #[test]
    fn which_changes_matter() {
        let is_about = |start: &str, below: &[&str], keeper| {
            let signal = Message::signal("/a", "a.b", "Notify").unwrap();
            is_about(&signal.build(&(start, below, "tag")).unwrap(), keeper)
        };
        let ours = "/org/gnome/desktop/peripherals/touchpad/";
        let speed = format!("{ours}speed");
        assert!(is_about(&speed, &[""], Keeper::Gnome));
        assert!(!is_about(&speed, &[""], Keeper::Cinnamon));
        assert!(is_about(ours, &["speed", "send-events"], Keeper::Gnome));
        let above = "/org/gnome/desktop/peripherals/";
        assert!(is_about(
            above,
            &["mouse/speed", "touchpad/speed"],
            Keeper::Gnome
        ));
        assert!(is_about(above, &[""], Keeper::Gnome));
        assert!(!is_about(above, &["mouse/speed"], Keeper::Gnome));
        assert!(!is_about(
            "/org/gnome/desktop/interface/font",
            &[""],
            Keeper::Gnome
        ));
    }
}
