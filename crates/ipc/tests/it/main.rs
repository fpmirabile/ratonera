//! The contract, held against the fake host with and without a bus, and what only the bus has.
mod bus;
mod file_dialog;
mod private_bus;

use private_bus::PrivateBus;
use ratonera_ipc::contract::{OneSpeedWorld, TouchpadWorld, World};
use ratonera_ipc::fake::{FakeHost, gnome_touchpads, kde_touchpad};
use ratonera_ipc::{
    ActiveProfile, Client, Fix, Host, KeyToHold, Link, Listener, Server, Session, TouchpadSettings,
    TouchpadState, WhichTouchpad, serve, settings_text,
};
use ratonera_model::ipc::{MouseKey, TouchpadKey};
use ratonera_model::{Action, AllSettings, ButtonId, Settings, SharedProfile};
use std::sync::Arc;
use std::time::Duration;

struct Direct(FakeHost);

impl Direct {
    fn new() -> Self {
        let host = FakeHost::with_two_mice();
        host.in_front("desktop", "Desktop");
        Direct(host)
    }

    /// As on GNOME: only the mouse without a DPI shows it.
    fn with_one_speed() -> Self {
        let world = Self::new();
        let session = world.connect(Box::new(|_| {}));
        for mouse in session.state().unwrap().mice {
            let has_dpi = mouse.mouse.capabilities.dpi.is_some();
            world.0.edit(mouse.key, |m| {
                m.speed.is_for_all = true;
                m.speed.desktop = (!has_dpi).then_some(0);
            });
        }
        world
    }

    fn with(touchpad: TouchpadState) -> Self {
        let world = Self::new();
        world.0.plug_touchpad(TouchpadState {
            off_with_mouse: true,
            ..touchpad
        });
        world
    }
}

impl TouchpadWorld for Direct {
    fn change_in_desktop(&self, touchpad: TouchpadKey, settings: TouchpadSettings) {
        self.0.change_in_desktop(touchpad, |t| {
            let now = &mut t.now;
            now.speed = settings.speed.or(now.speed);
            now.natural_scroll = settings.natural_scroll.or(now.natural_scroll);
            now.scroll_speed = settings.scroll_speed.or(now.scroll_speed);
            now.tap_to_click = settings.tap_to_click.or(now.tap_to_click);
            now.ignore_while_typing = settings.ignore_while_typing.or(now.ignore_while_typing);
            let two_fingers = settings.two_finger_right_click;
            now.two_finger_right_click = two_fingers.or(now.two_finger_right_click);
        });
    }

    fn switch_touchpad(&self, touchpad: TouchpadKey, on: bool) {
        self.0.change_in_desktop(touchpad, |t| t.is_on = on);
    }

    fn is_touchpad_on(&self, touchpad: TouchpadKey) -> bool {
        self.0.in_desktop(touchpad).unwrap().is_on
    }

    fn takes_changes(&self, touchpad: TouchpadKey, takes: bool) {
        self.0.takes_changes(touchpad, takes);
    }
}

impl World for Direct {
    fn connect(&self, listener: Listener) -> Box<dyn Session> {
        self.0.connect(listener)
    }

    fn button(&self, mouse: MouseKey, button: &ButtonId, down: bool) {
        self.0.button(mouse, button, down);
    }

    fn has_acted(&self) -> bool {
        !self.0.presses().is_empty()
    }

    fn switch(&self, mouse: MouseKey, on: bool) {
        let link = if on { Link::Connected } else { Link::Away };
        self.0.edit(mouse, |m| m.link = link);
    }

    fn battery(&self, mouse: MouseKey, percent: u8, charging: bool) {
        self.0.edit(mouse, |m| {
            let battery = m.battery.get_or_insert_default();
            (battery.percent, battery.charging) = (Some(percent), charging);
        });
    }

    fn in_front(&self, key: &str, name: &str) {
        self.0.in_front(key, name);
    }

    fn pass(&self, time: Duration) {
        self.0.pass(time);
    }
}

/// The same with the bus in between.
struct OverTheBus {
    direct: Direct,
    _server: Server,
    bus: PrivateBus,
}

impl OverTheBus {
    fn new() -> Self {
        Self::of(Direct::new())
    }

    fn of(direct: Direct) -> Self {
        let bus = PrivateBus::start();
        let _server = serve(Arc::new(direct.0.clone()), bus.address()).unwrap();
        OverTheBus {
            direct,
            _server,
            bus,
        }
    }
}

impl World for OverTheBus {
    fn connect(&self, listener: Listener) -> Box<dyn Session> {
        Box::new(Client::connect(self.bus.address(), listener).unwrap())
    }

    fn button(&self, mouse: MouseKey, button: &ButtonId, down: bool) {
        self.direct.button(mouse, button, down);
    }

    fn has_acted(&self) -> bool {
        self.direct.has_acted()
    }

    fn switch(&self, mouse: MouseKey, on: bool) {
        self.direct.switch(mouse, on);
    }

    fn battery(&self, mouse: MouseKey, percent: u8, charging: bool) {
        self.direct.battery(mouse, percent, charging);
    }

    fn in_front(&self, key: &str, name: &str) {
        self.direct.in_front(key, name);
    }

    fn pass(&self, time: Duration) {
        self.direct.pass(time);
    }
}

impl OneSpeedWorld for Direct {
    fn unplug(&self, mouse: MouseKey) {
        self.0.unplug(mouse);
    }
}

impl OneSpeedWorld for OverTheBus {
    fn unplug(&self, mouse: MouseKey) {
        self.direct.unplug(mouse);
    }
}

impl TouchpadWorld for OverTheBus {
    fn change_in_desktop(&self, touchpad: TouchpadKey, settings: TouchpadSettings) {
        self.direct.change_in_desktop(touchpad, settings);
    }

    fn switch_touchpad(&self, touchpad: TouchpadKey, on: bool) {
        self.direct.switch_touchpad(touchpad, on);
    }

    fn is_touchpad_on(&self, touchpad: TouchpadKey) -> bool {
        self.direct.is_touchpad_on(touchpad)
    }

    fn takes_changes(&self, touchpad: TouchpadKey, takes: bool) {
        self.direct.takes_changes(touchpad, takes);
    }
}

mod direct {
    ratonera_ipc::contract_tests!(super::Direct::new());
}

mod over_the_bus {
    ratonera_ipc::contract_tests!(super::OverTheBus::new());
}

mod one_speed {
    ratonera_ipc::one_speed_contract_tests!(super::Direct::with_one_speed());
}

mod one_speed_over_the_bus {
    use super::*;
    ratonera_ipc::one_speed_contract_tests!(OverTheBus::of(Direct::with_one_speed()));
}

mod kde {
    use super::*;
    ratonera_ipc::touchpad_contract_tests!(Direct::with(kde_touchpad()));
}

mod kde_over_the_bus {
    use super::*;
    ratonera_ipc::touchpad_contract_tests!(OverTheBus::of(Direct::with(kde_touchpad())));
}

/// One set of settings for all touchpads, and no scroll speed.
mod gnome {
    use super::*;
    ratonera_ipc::touchpad_contract_tests!(Direct::with(gnome_touchpads()));
}

mod gnome_over_the_bus {
    use super::*;
    ratonera_ipc::touchpad_contract_tests!(OverTheBus::of(Direct::with(gnome_touchpads())));
}

#[test]
fn several_touchpads_have_settings_of_their_own() {
    let world = OverTheBus::new();
    let host = &world.direct.0;
    let external = host.plug_touchpad(TouchpadState {
        which: WhichTouchpad::External,
        ..kde_touchpad()
    });
    let built_in = host.plug_touchpad(kde_touchpad());
    let session = world.connect(Box::new(|_| {}));
    let keys = || {
        let touchpads = session.state().unwrap().touchpads;
        touchpads.iter().map(|t| t.key).collect::<Vec<_>>()
    };
    assert_eq!(keys(), [built_in, external], "built-in ones first");
    let slower = TouchpadSettings {
        speed: Some(-3),
        ..TouchpadSettings::default()
    };
    session.set_touchpad(external, slower).unwrap();
    let speeds = session.state().unwrap().touchpads;
    assert_eq!(
        speeds.iter().map(|t| t.now.speed).collect::<Vec<_>>(),
        [Some(0), Some(-3)]
    );
    host.unplug_touchpad(built_in);
    assert_eq!(keys(), [external]);
}

#[test]
fn opening_the_settings_of_the_desktop_arrives() {
    let world = OverTheBus::of(Direct::with(kde_touchpad()));
    let session = world.connect(Box::new(|_| {}));
    session.fix(Fix::TouchpadSettings).unwrap();
    assert_eq!(world.direct.0.touchpad_settings_opened(), 1);
}

/// The tests of a window or a tray ask the `FakeHost` whether the call has arrived.
#[test]
fn stopping_macros_arrives() {
    let world = OverTheBus::new();
    let session = world.connect(Box::new(|_| {}));
    session.stop_macros().unwrap();
    assert_eq!(world.direct.0.macro_stops(), 1);
}

/// As KDE and GNOME write them, and what the person has chosen there instead.
#[test]
fn the_name_of_the_key_to_hold() {
    let (f8, page_up, insert) = (66, 104, 110);
    let ready = |key, text: &str| KeyToHold::Ready([(key, text.into())].into());
    for (key, text, shown) in [
        (f8, "F8", "F8"),
        (f8, "Press F8", "F8"),
        (f8, "", "F8"),
        (f8, "F9", "F9"),
        (f8, "Shift+F8", "Shift+F8"),
        (f8, "Press <Shift>F8", "Shift+F8"),
        (f8, "Press <Shift><Control>F8", "Shift+Control+F8"),
        (59, "F11", "F11"),
        (page_up, "PgUp", "Page Up"),
        (page_up, "Press Page Up", "Page Up"),
        (insert, "Ins", "Insert"),
    ] {
        assert_eq!(ready(key, text).name(key), shown, "{text}");
    }
    assert_eq!(KeyToHold::Unknown.name(f8), "F8");
    assert_eq!(ready(f8, "F8").problem(f8), None);
    assert!(ready(f8, "").problem(f8).is_some_and(|(_, again)| again));
    let answer = ready(f8, "F9");
    let text = serde_json::to_string(&answer).unwrap();
    assert_eq!(serde_json::from_str::<KeyToHold>(&text).unwrap(), answer);
}

/// Programs of other versions and files of other computers have them too.
#[test]
fn how_names_are_written() {
    let mut settings = Settings::default();
    settings.profiles.push(SharedProfile {
        id: "game".into(),
        name: "Game".into(),
        apps: vec![],
    });
    let part = settings.change("usb-1234-5678", &"game".into());
    let chooses = Action::SelectProfile { id: "game".into() };
    part.buttons.insert(ButtonId::Linux(275), chooses);
    assert_eq!(
        serde_json::to_string(&settings).unwrap(),
        concat!(
            r#"{"version":2,"auto_switch":true,"#,
            r#""profiles":[{"id":"default","name":"Desktop","apps":[]},"#,
            r#"{"id":"game","name":"Game","apps":[]}],"macros":[],"#,
            r#""mice":{"usb-1234-5678":{"game":{"dpi":null,"report_rate_hz":null,"#,
            r#""lighting":null,"buttons":{"linux:275":{"type":"select_profile","id":"game"}},"#,
            r#""shift_buttons":{}}}}}"#
        )
    );
    assert_eq!(
        serde_json::to_string(&ActiveProfile::default()).unwrap(),
        r#"{"id":"default","why":"usual"}"#
    );
    let all = AllSettings {
        settings,
        own_files: vec![],
    };
    let text = settings_text(&all).unwrap();
    let mouse = "[settings.mice.usb-1234-5678.game.buttons.\"linux:275\"]\n\
                 type = \"select_profile\"\nid = \"game\"\n";
    assert!(text.contains(mouse), "{text}");
    let home = std::env::home_dir();
    assert_eq!(AllSettings::parse(&text, home.as_deref()), Ok(all));
}
