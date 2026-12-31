//! The settings of touchpads on GNOME, Cinnamon and MATE, which have one set for all of them, and the
//! pointer speed of all mice there. All of it goes through the program `gsettings`, which comes with
//! them. It knows the defaults and what an administrator has locked, and it writes what the person has
//! for good.
//!
//! Sources: `gio/gsettings-tool.c` and `gio/gsettingsbackend.c` of glib 2.90.3;
//! `org.gnome.desktop.peripherals.gschema.xml.in` of gsettings-desktop-schemas 51.0 and the same file of
//! cinnamon-desktop 6.8.4, with their enums; `engine/dconf-engine.c` and `service/dconf-writer.c` of dconf
//! 51.0. MATE: `data/org.mate.peripherals-*.gschema.xml.in` and `plugins/mouse/msd-mouse-manager.c` of
//! mate-settings-daemon 1.28.0.
use super::start::find;
use super::{ANSWER, GNOME_SHELL, MATE_SETTINGS};
use crate::orders::speed::SpeedKeeper;
use crate::orders::touchpad::{Change, Clicks, Keeper, Reading, Setting, Value};
use ratonera_ipc::WhichTouchpad;
use std::collections::BTreeMap;
use std::process::{Output, Stdio};
use tokio::process::Command;
use tokio::time::timeout;
use zbus::{Connection, MatchRule, Message, MessageStream};

/// Where a desktop keeps the settings of its touchpads, and what it calls them.
struct Touchpads {
    schema: &'static str,
    /// Where dconf has it.
    folder: &'static str,
    keys: [(Setting, &'static str); 5],
    scale: Scale,
    clicks: &'static [(Clicks, &'static str)],
    /// What can switch it off, the value that does, and the one that `switch_on` writes.
    switch: [&'static str; 3],
}

/// There is a key `scroll-speed` too, but mutter 51.2 does not read it.
const GNOME: Touchpads = Touchpads {
    schema: "org.gnome.desktop.peripherals.touchpad",
    folder: "/org/gnome/desktop/peripherals/touchpad/",
    keys: [
        (Setting::Speed, "speed"),
        (Setting::NaturalScroll, "natural-scroll"),
        (Setting::TapToClick, "tap-to-click"),
        (Setting::IgnoreWhileTyping, "disable-while-typing"),
        (Setting::TwoFingerRightClick, "click-method"),
    ],
    scale: Scale::One,
    clicks: &[
        (Clicks::Default, "'default'"),
        (Clicks::None, "'none'"),
        (Clicks::Areas, "'areas'"),
        (Clicks::Fingers, "'fingers'"),
    ],
    switch: [SEND_EVENTS, "'disabled'", "'enabled'"],
};
const CINNAMON: Touchpads = Touchpads {
    schema: "org.cinnamon.desktop.peripherals.touchpad",
    folder: "/org/cinnamon/desktop/peripherals/touchpad/",
    ..GNOME
};
const MATE: Touchpads = Touchpads {
    schema: "org.mate.peripherals-touchpad",
    folder: "/org/mate/desktop/peripherals/touchpad/",
    keys: [
        (Setting::Speed, "motion-acceleration"),
        (Setting::NaturalScroll, "natural-scroll"),
        (Setting::TapToClick, "tap-to-click"),
        (Setting::IgnoreWhileTyping, "disable-while-typing"),
        (Setting::TwoFingerRightClick, "two-finger-click"),
    ],
    scale: Scale::Ten,
    // The number of the button. The two others are nothing that our switch could say.
    clicks: &[(Clicks::Areas, "0"), (Clicks::Fingers, "3")],
    switch: ["touchpad-enabled", "false", "true"],
};

fn touchpads(keeper: Keeper) -> &'static Touchpads {
    match keeper {
        // KDE has none of this.
        Keeper::Kde | Keeper::Gnome => &GNOME,
        Keeper::Cinnamon => &CINNAMON,
        Keeper::Mate => &MATE,
    }
}

/// `'enabled'`, `'disabled'` or `'disabled-on-external-mouse'`.
const SEND_EVENTS: &str = "send-events";
/// Of MATE. With libinput it moves the right click to two fingers too, whatever the key for those says.
const THREE_FINGER_CLICK: &str = "three-finger-click";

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
fn parse(text: &str, all: &Touchpads) -> Reading {
    let keys: BTreeMap<&str, &str> = { text.lines() }
        .filter_map(|line| line.strip_prefix(all.schema)?.trim().split_once(' '))
        .collect();
    let has_third = keys
        .get(THREE_FINGER_CLICK)
        .is_some_and(|third| *third != "0");
    let value = |setting, key| {
        let text = *keys.get(key)?;
        match setting {
            Setting::Speed => all.scale.speed(text.parse().ok()?).map(Value::Number),
            Setting::TwoFingerRightClick if has_third => None,
            Setting::TwoFingerRightClick => {
                let clicks = all.clicks.iter().find(|(_, name)| *name == text);
                clicks.map(|(clicks, _)| Value::Clicks(*clicks))
            }
            _ => text.parse().ok().map(Value::Switch),
        }
    };
    let [switch, off, _] = all.switch;
    Reading {
        id: None,
        which: WhichTouchpad::All,
        is_on: keys.get(switch) != Some(&off),
        off_with_mouse: keys.get(SEND_EVENTS) == Some(&"'disabled-on-external-mouse'"),
        values: { all.keys.iter() }
            .filter_map(|(setting, key)| Some((*setting, value(*setting, *key)?)))
            .collect(),
    }
}

async fn list(path: &str, of: Of, keeper: Keeper) -> Option<Reading> {
    let all = touchpads(keeper);
    let output = run(path, of, &["list-recursively", all.schema]).await?;
    let text = String::from_utf8(output.stdout).ok()?;
    Some(parse(&text, all)).filter(|reading| !reading.values.is_empty())
}

pub(super) async fn read(path: &str, keeper: Keeper) -> Option<Reading> {
    list(path, Of::ThePerson, keeper).await
}

/// False if nobody knows what became of it.
pub(super) async fn write(path: &str, keeper: Keeper, change: &Change) -> bool {
    let all = touchpads(keeper);
    let Some((_, key)) = all
        .keys
        .iter()
        .find(|(setting, _)| *setting == change.setting)
    else {
        return true;
    };
    let is_it = |reading: Option<Reading>| {
        let value = reading.and_then(|reading| reading.values.get(&change.setting).copied());
        value.is_some_and(|value| value.is(change.to))
    };
    // Nobody says whether the person had chosen a value or never touched it. If the default were
    // written, the one of today would be theirs for ever. We ask for it first: whoever resets to find
    // out leaves the person with a value that is neither theirs nor ours if we end right then.
    if change.is_back && is_it(list(path, Of::TheSchema, keeper).await) {
        let reset = run(path, Of::ThePerson, &["reset", all.schema, key]).await;
        // An administrator can have another default, which only dconf knows.
        if reset.is_none() || is_it(read(path, keeper).await) {
            return reset.is_some();
        }
    }
    let value = match change.to {
        Value::Switch(on) => on.to_string(),
        // With a point also when it is a whole number.
        Value::Number(speed) => format!("{:?}", all.scale.number(speed)),
        Value::Clicks(clicks) => {
            let name = all.clicks.iter().find(|(c, _)| *c == clicks);
            name.map_or("", |(_, name)| name).to_owned()
        }
    };
    let set = ["set", all.schema, key, &value];
    run(path, Of::ThePerson, &set).await.is_some()
}

/// Only for one that is off: "off with a mouse" is the person's own choice.
pub(super) async fn switch_on(path: &str, keeper: Keeper) {
    let all = touchpads(keeper);
    let [switch, _, on] = all.switch;
    let set = ["set", all.schema, switch, on];
    run(path, Of::ThePerson, &set).await;
}

/// Where a desktop keeps the pointer speed of all its mice.
pub(super) struct MouseSpeed {
    pub keeper: SpeedKeeper,
    /// Its name on the bus.
    pub service: &'static str,
    schema: &'static str,
    key: &'static str,
    scale: Scale,
    /// Where dconf has it.
    pub folder: &'static str,
}

pub(super) const MOUSE: [MouseSpeed; 3] = [
    MouseSpeed {
        keeper: SpeedKeeper::Gnome,
        service: GNOME_SHELL,
        schema: "org.gnome.desktop.peripherals.mouse",
        key: "speed",
        scale: Scale::One,
        folder: "/org/gnome/desktop/peripherals/mouse/",
    },
    MouseSpeed {
        keeper: SpeedKeeper::Cinnamon,
        service: "org.Cinnamon",
        schema: "org.cinnamon.desktop.peripherals.mouse",
        key: "speed",
        scale: Scale::One,
        folder: "/org/cinnamon/desktop/peripherals/mouse/",
    },
    MouseSpeed {
        keeper: SpeedKeeper::Mate,
        service: MATE_SETTINGS,
        schema: "org.mate.peripherals-mouse",
        key: "motion-acceleration",
        scale: Scale::Ten,
        folder: "/org/mate/desktop/peripherals/mouse/",
    },
];

/// The numbers of a desktop for a speed.
#[derive(Clone, Copy)]
enum Scale {
    /// From -1 to 1, as we have it.
    One,
    /// From 1 to 10, and -1 for "as delivered", which is the middle. Source: `set_motion_libinput`.
    Ten,
}

impl Scale {
    /// `None` for a number that the desktop's own page cannot have written: then nobody knows how to put
    /// it back.
    fn speed(self, number: f64) -> Option<f64> {
        let speed = match self {
            Scale::One => number,
            Scale::Ten if number == -1.0 => 0.0,
            Scale::Ten => rounded((number - 1.0) / 4.5 - 1.0),
        };
        (-1.0..=1.0).contains(&speed).then_some(speed)
    }

    fn number(self, speed: f64) -> f64 {
        match self {
            Scale::One => speed,
            Scale::Ten => rounded((speed + 1.0) * 4.5 + 1.0),
        }
    }
}

/// So that what goes there and back is the same number again.
fn rounded(number: f64) -> f64 {
    (number * 1e9).round() / 1e9
}

/// `None` if nobody can tell, or this desktop has no such setting.
async fn speed_of(path: &str, of: Of, mouse: &MouseSpeed) -> Option<f64> {
    let output = run(path, of, &["get", mouse.schema, mouse.key]).await?;
    let number = String::from_utf8(output.stdout).ok()?.trim().parse().ok()?;
    mouse.scale.speed(number)
}

pub(super) async fn speed(path: &str, mouse: &MouseSpeed) -> Option<f64> {
    speed_of(path, Of::ThePerson, mouse).await
}

/// A speed, and whose it is.
#[derive(Clone, Copy)]
pub(super) enum To {
    /// In our window.
    Chosen(f64),
    /// What the person had. As in `write`, nobody says whether they had chosen it.
    Before(f64),
}

pub(super) async fn set_speed(path: &str, mouse: &MouseSpeed, to: To) {
    let (To::Chosen(speed) | To::Before(speed)) = to;
    let is_back = matches!(to, To::Before(_));
    if is_back && speed_of(path, Of::TheSchema, mouse).await == Some(speed) {
        let reset = run(path, Of::ThePerson, &["reset", mouse.schema, mouse.key]).await;
        // An administrator can have another default, which only dconf knows. Without an answer the reset
        // may still come, and nobody writes a default as if the person had chosen it.
        if reset.is_none() || speed_of(path, Of::ThePerson, mouse).await == Some(speed) {
            return;
        }
    }
    // With a point also when it is a whole number.
    let number = format!("{:?}", mouse.scale.number(speed));
    let set = ["set", mouse.schema, mouse.key, &number];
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

/// Where dconf has the settings of touchpads.
pub(super) fn folder(keeper: Keeper) -> &'static str {
    touchpads(keeper).folder
}

/// Whether it can be about what is in `folder`. The first argument is one key, or a folder with the
/// names below it in the second.
pub(super) fn is_about(signal: &Message, folder: &str) -> bool {
    let body = signal.body();
    let Ok((start, below, _)) = body.deserialize::<(&str, Vec<&str>, &str)>() else {
        return false;
    };
    let mut changed = below.iter().map(|name| format!("{start}{name}"));
    // Also a whole folder around ours that was put back.
    changed.any(|key| key.starts_with(folder) || key.ends_with('/') && folder.starts_with(&key))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_it_prints() {
        let line = |rest: &str| format!("{} {rest}\n", GNOME.schema);
        let text = line("click-method 'fingers'")
            + &line("disable-while-typing true")
            + &line("natural-scroll false")
            + &line("scroll-speed 1.0")
            + &line("send-events 'disabled-on-external-mouse'")
            + &line("speed -0.25")
            + &line("tap-to-click something new");
        let reading = parse(&text, &GNOME);
        assert!(reading.is_on && reading.off_with_mouse);
        let values = [
            (Setting::Speed, Value::Number(-0.25)),
            (Setting::NaturalScroll, Value::Switch(false)),
            (Setting::IgnoreWhileTyping, Value::Switch(true)),
            (Setting::TwoFingerRightClick, Value::Clicks(Clicks::Fingers)),
        ];
        assert_eq!(reading.values, values.into());
        let reading = parse(&line("send-events 'disabled'"), &GNOME);
        assert!(!reading.is_on && !reading.off_with_mouse && reading.values.is_empty());
    }

    /// MATE has a number for each button that a press with so many fingers can be.
    #[test]
    fn two_fingers_on_mate() {
        for (two, three, is) in [
            (0, 0, Some(Clicks::Areas)),
            (3, 0, Some(Clicks::Fingers)),
            // Neither yes nor no.
            (1, 0, None),
            (2, 0, None),
            // Our "off" would change nothing.
            (0, 2, None),
            (3, 2, None),
        ] {
            let line = |key: &str, n| format!("{} {key} {n}\n", MATE.schema);
            let text = line("two-finger-click", two) + &line(THREE_FINGER_CLICK, three);
            let values = parse(&text, &MATE).values;
            let has = values.get(&Setting::TwoFingerRightClick).copied();
            assert_eq!(has, is.map(Value::Clicks), "{two} {three}");
        }
    }

    #[test]
    fn the_speed_of_mate() {
        let mate = Scale::Ten;
        for (number, speed) in [
            (-1.0, 0.0),
            (1.0, -1.0),
            (10.0, 1.0),
            (5.5, 0.0),
            (3.7, -0.4),
        ] {
            assert_eq!(mate.speed(number), Some(speed), "{number}");
        }
        // Without a unit that its page has. Older drivers of X took them.
        for number in [0.0, 0.5, 10.5, f64::NAN, f64::INFINITY] {
            assert_eq!(mate.speed(number), None, "{number}");
        }
        // What was read can be written, and is the same when it is read again.
        for step in 0..=1000 {
            let speed = mate.speed(1.0 + 9.0 * f64::from(step) / 1000.0).unwrap();
            assert_eq!(mate.speed(mate.number(speed)), Some(speed));
        }
    }

    #[test]
    fn which_changes_matter() {
        let is_about = |start: &str, below: &[&str], keeper| {
            let signal = Message::signal("/a", "a.b", "Notify").unwrap();
            is_about(
                &signal.build(&(start, below, "tag")).unwrap(),
                folder(keeper),
            )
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
