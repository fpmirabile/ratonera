//! The icon in the panel, asked for over a private bus as a panel does.
use crate::common::*;
use crate::shell::{self, Service, settings, until, use_it, when};
use ratonera_daemon::core::Core;
use ratonera_daemon::desktop::tray::Tray;
use ratonera_daemon::host::Shared;
use ratonera_daemon::orders::speed::SpeedKeeper;
use ratonera_daemon::simulated::Simulated;
use ratonera_daemon::store::Store;
use ratonera_fakes::PrivateBus;
use ratonera_fakes::desktop::{KWin, Kind, Line, Notifications, Panel, Program, Systemd};
use ratonera_ipc::{Client, MouseState, Session, State, Why};
use ratonera_model::clock::FakeClock;
use ratonera_model::ipc::MouseKey;
use ratonera_model::{
    Action, BTN_SIDE, ButtonId, Buttons, DpiSettings, Macro, MacroMode, MacroStep, Path, ProfileId,
};
use ratonera_sim::hidpp::{Action as Sim, Battery};
use ratonera_sim::temp;
use std::fs;
use std::sync::Arc;

/// A service with one mouse in use, and a panel that shows it.
fn start() -> (Service, Simulated, Panel, Client) {
    let mut panel = None;
    let (service, sim) = Service::start(|bus, _| panel = Some(Panel::start(bus)));
    let client = service.client();
    use_it(&client, settings());
    let panel = panel.unwrap();
    until("the icon", || panel.icons() == 1);
    shows(&panel, "default");
    (service, sim, panel, client)
}

/// Until this profile is in use.
fn shows(panel: &Panel, profile: &str) -> Line {
    let mut menu = panel.menu();
    until("the profile in the menu", || {
        menu = panel.menu();
        menu.find(&format!("Profile: {profile}")).is_some()
    });
    menu
}

/// The lines with the mark, in this list.
fn marked<'a>(menu: &'a Line, list: &str) -> Vec<&'a str> {
    let lines = menu.find(list).expect(list).inside.iter();
    lines
        .filter(|line| line.is_on == Some(true))
        .map(|line| line.label.as_str())
        .collect()
}

fn labels(menu: &Line) -> Vec<&str> {
    menu.inside.iter().map(|l| l.label.as_str()).collect()
}

fn click(panel: &Panel, label: &str) {
    let menu = panel.menu();
    panel.click(menu.find(label).expect(label).id);
}

#[test]
fn what_is_wanted_most_often() {
    let (mut service, sim, panel, _client) = start();
    let menu = shows(&panel, "default");
    let lines = labels(&menu);
    assert!(lines[0].starts_with("Logitech G502 X PLUS: "), "{lines:?}");
    assert!(lines[1].starts_with("DPI: "), "{lines:?}");
    let rest = ["", "Profile: default", "", "Open Ratonera", "Quit Ratonera"];
    assert_eq!(lines[2..], rest);
    let category = panel.property::<String>("Category");
    assert_eq!(category, "ApplicationStatus");
    assert_eq!(
        panel.property::<String>("IconName"),
        "io.github.ratonera-symbolic"
    );
    assert_eq!(panel.property::<String>("Status"), "Active");

    click(&panel, "Quit Ratonera");
    service.ends();
    assert!(logitech(&sim).is_on_its_own());
}

#[test]
fn another_profile() {
    let mut kwin = None;
    let mut panel = None;
    let (mut service, _sim) = Service::start(|bus, _| {
        kwin = Some(KWin::start(bus, Kind::Works));
        panel = Some(Panel::start(bus));
    });
    let (panel, client) = (panel.unwrap(), service.client());
    until("the icon", || panel.icons() == 1);
    // There is nothing to choose from.
    let menu = panel.menu();
    assert!(labels(&menu).iter().all(|line| !line.contains("Profile")));
    use_it(&client, settings());
    let itself = "Automatic";
    let can = |menu: &Line| menu.find(itself).is_some();
    until("KWin", || can(&panel.menu()));
    let menu = shows(&panel, "default");
    let list = menu.find("Profile: default").unwrap();
    assert_eq!(labels(list), [itself, "default", "game"]);
    assert_eq!(marked(&menu, "Profile: default"), [itself]);

    click(&panel, "game");
    let menu = shows(&panel, "game");
    assert_eq!(marked(&menu, "Profile: game"), ["game"]);
    let profile = client.state().unwrap().profile;
    assert_eq!((profile.id.as_str(), profile.why), ("game", Why::ByHand));
    click(&panel, itself);
    let menu = shows(&panel, "default");
    assert_eq!(marked(&menu, "Profile: default"), [itself]);

    // Nobody tells which program is in front, so nothing is chosen by itself.
    let (revision, mut settings) = client.settings().unwrap();
    settings.auto_switch = false;
    client.set_settings(revision, settings).unwrap();
    until("only the profiles", || !can(&panel.menu()));
    let menu = panel.menu();
    assert_eq!(marked(&menu, "Profile: default"), ["default"]);
    service.quit();
}

#[test]
fn another_speed() {
    let (mut service, sim, panel, client) = start();
    let of_mouse = |menu: &Line| menu.inside[1].clone();
    let speed = of_mouse(&panel.menu());
    let own = client.state().unwrap().mice[0].own_dpi.clone().unwrap();
    let names: Vec<_> = own.stages.iter().map(|dpi| dpi.to_string()).collect();
    assert_eq!(labels(&speed), names);
    let now = &names[own.active];
    assert_eq!(speed.label, format!("DPI: {now}"));
    assert_eq!(marked(&panel.menu(), &speed.label), [now]);

    let other = (own.active + 1) % own.stages.len();
    click(&panel, &names[other]);
    let label = format!("DPI: {}", names[other]);
    until("the other speed", || of_mouse(&panel.menu()).label == label);
    assert_eq!(marked(&panel.menu(), &label), [&names[other]]);
    let settings = client.settings().unwrap().1;
    let dpi = settings
        .mouse_profile("g502-x-plus", &"default".into())
        .dpi
        .unwrap();
    assert_eq!((dpi.active, &dpi.stages), (other, &own.stages));

    // A button of the mouse chooses another one, and the same line goes back.
    let revision = client.state().unwrap().revision;
    let button = if other == 0 { "dpi_up" } else { "dpi_down" };
    sim.button(&button.into(), true);
    sim.button(&button.into(), false);
    until("moved", || of_mouse(&panel.menu()).label != label);
    click(&panel, &names[other]);
    until("the saved speed", || of_mouse(&panel.menu()).label == label);
    assert_eq!(client.state().unwrap().revision, revision);

    // Another program would see the mouse's own speed while we pause.
    client.pause().unwrap();
    when(&client, "a pause", |s| s.paused);
    until("handed back", || logitech(&sim).is_on_its_own());
    until("no speed to choose", || {
        !of_mouse(&panel.menu()).label.starts_with("DPI")
    });
    client.resume().unwrap();
    until("the same speed", || of_mouse(&panel.menu()).label == label);
    assert!(!logitech(&sim).is_on_its_own());
    service.quit();
}

/// The step that a line of the menu goes back to is saved already, so nothing is saved for it: that
/// would put every mouse back.
#[test]
fn the_saved_speed_of_one_mouse_leaves_the_others_alone() {
    let (mut service, first, panel, client) = start();
    let second = shell::mouse(&service.dir.0.join("second"));
    service.plugs.plug("2", &second);
    let is_used = |m: &MouseState| m.in_use.is_some() && m.speed.dpi.is_some();
    let both = |s: &State| s.mice.len() == 2 && s.mice.iter().all(is_used);
    let state = when(&client, "the second", both);
    let own = state.mice[0].own_dpi.clone().unwrap();
    // As the menu does it for a step that is not saved.
    let (revision, mut settings) = client.settings().unwrap();
    settings.change("g502-x-plus", &"default".into()).dpi = Some(own.clone());
    let elsewhere = DpiSettings {
        stages: vec![3000],
        active: 0,
        shift: own.shift,
    };
    settings.change("g502-x-plus", &"game".into()).dpi = Some(elsewhere);
    client.set_settings(revision, settings).unwrap();
    let saved = own.stages[own.active];
    let dpi = |s: &State, n: usize| s.mice[n].speed.dpi;
    when(&client, "the saved ones", |s| {
        [0, 1].iter().all(|n| dpi(s, *n) == Some(saved))
    });
    let button = if own.active == 0 {
        "dpi_up"
    } else {
        "dpi_down"
    };
    for sim in [&first, &second] {
        sim.button(&button.into(), true);
        sim.button(&button.into(), false);
    }
    let moved = |s: &State| {
        [0, 1]
            .iter()
            .all(|n| dpi(s, *n).is_some_and(|now| now != saved))
    };
    let chosen = dpi(&when(&client, "other ones", moved), 1);
    let label = format!("DPI: {}", chosen.unwrap());
    until("the menu", || {
        let of_mouse = |line: &&Line| line.label == label;
        panel.menu().inside.iter().filter(of_mouse).count() == 2
    });
    // The first of the two.
    click(&panel, &saved.to_string());
    when(&client, "the saved one", |s| dpi(s, 0) == Some(saved));
    // What was sent to the second one before this has arrived when this has.
    client.choose_profile(Some(&"game".into())).unwrap();
    when(&client, "the game", |s| dpi(s, 1) == Some(3000));
    client.choose_profile(Some(&"default".into())).unwrap();
    let back = when(&client, "the usual one", |s| dpi(s, 1) != Some(3000));
    assert_eq!(dpi(&back, 1), chosen);
    service.quit();
}

/// Of a mouse whose DPI we cannot change.
#[test]
fn the_speed_of_the_desktop() {
    let sim = Simulated::any_brand();
    let mut core = Core::new(
        Arc::new(FakeClock::default()),
        Store::new("/nowhere".as_ref(), "/nowhere".as_ref()),
    );
    let mut seen = sim.seen("1");
    // It has said what it can do.
    seen.mouse.capabilities.buttons = Some(Buttons {
        path: Path::Generic,
        remappable: vec![],
    });
    core.seen(vec![seen]);
    core.desktop_speed(Some(MouseKey(1)), Some(0.3));
    let bus = PrivateBus::start();
    let panel = Panel::start(&bus);
    let program = Program::start(&bus);
    let host = Shared::new(core, || {}, Vec::new, |_| Ok(Ok(false)), |_| Ok(()));
    let tray = Tray {
        bus: program.bus.clone(),
        host: Arc::new(host.clone()),
        open: Arc::new(|_| {}),
    };
    program.spawn(tray.run());
    until("the icon", || panel.icons() == 1);
    let menu = panel.menu();
    let names = ["Slow", "-5", "Default", "+5", "Fast"];
    assert_eq!(labels(menu.find("Pointer speed: +3").unwrap()), names);
    host.with(|core| core.desktop_speed(Some(MouseKey(1)), Some(-0.5)));
    until("slower", || {
        panel.menu().find("Pointer speed: -5").is_some()
    });
    assert_eq!(marked(&panel.menu(), "Pointer speed: -5"), ["-5"]);
    host.with(|core| {
        core.speed_is_kept_by(SpeedKeeper::Gnome);
        core.desktop_speed(None, Some(-0.5));
    });
    let all = "Pointer speed, all mice: -5";
    until("whose it is", || panel.menu().find(all).is_some());
    host.with(|core| {
        core.speed_is_kept_by(SpeedKeeper::Kde);
        core.desktop_speed(Some(MouseKey(1)), Some(-0.5));
    });
    until("its own", || panel.menu().find(all).is_none());

    // There is nowhere to note the speed of now, and no window that could say so.
    let said = Notifications::start(&bus);
    click(&panel, "Fast");
    let shown = || said.shown.lock().unwrap().clone();
    until("the message", || !shown().is_empty());
    let (title, text) = shown().remove(0);
    assert_eq!(title, "That did not work");
    assert!(text.starts_with("The speed was not changed"), "{text}");
}

/// Only while there is something to stop.
#[test]
fn a_macro_that_goes_on() {
    let (mut service, sim, panel, client) = start();
    let mut config = settings();
    config.macros = vec![Macro {
        id: "again".into(),
        name: "Again".into(),
        mode: MacroMode::Toggle,
        steps: vec![
            MacroStep::KeyDown { key: A },
            MacroStep::Delay { ms: 20 },
            MacroStep::KeyUp { key: A },
            MacroStep::Delay { ms: 20 },
        ],
    }];
    let plays = Action::Macro { id: "again".into() };
    let side = ButtonId::Linux(BTN_SIDE);
    config.profiles[0].buttons.insert(side.clone(), plays);
    use_it(&client, config);
    let stop = "Stop all macros";
    assert!(panel.menu().find(stop).is_none());
    sim.button(&side, true);
    sim.button(&side, false);
    until("the line", || panel.menu().find(stop).is_some());
    click(&panel, stop);
    until("no such line", || panel.menu().find(stop).is_none());
    service.quit();
}

/// The menu has changed after the person opened it.
#[test]
fn a_click_on_an_old_menu_does_nothing_else() {
    let (mut service, _sim, panel, client) = start();
    let old = shows(&panel, "default");
    let (revision, mut fewer) = client.settings().unwrap();
    fewer.remove_profile(&"game".into());
    client.set_settings(revision, fewer).unwrap();
    until("the new menu", || panel.menu().find("game").is_none());
    panel.click(old.find("game").unwrap().id);
    std::thread::sleep(50 * MS);
    let state = client.state().unwrap();
    assert_eq!(state.profile.id, "default".into());
    assert!(state.mice[0].configured && state.troubles.is_empty());
    // The same line has the same number.
    let new = panel.menu();
    for line in ["Quit Ratonera", "Open Ratonera"] {
        assert_eq!(new.find(line).unwrap().id, old.find(line).unwrap().id);
    }
    service.quit();
}

#[test]
fn opens_the_window() {
    let (mut systemd, mut panel) = (None, None);
    let (mut service, _sim) = Service::with(vec![], |bus, _| {
        systemd = Some(Systemd::start(bus));
        panel = Some(Panel::start(bus));
        // Whoever works on Ratonera may well have it in /usr/bin.
        "/nowhere".into()
    });
    let client = service.client();
    let panel = panel.unwrap();
    until("the icon", || panel.icons() == 1);
    when(&client, "systemd", |s| s.starts_with_system.is_some());
    panel.activate(None);
    // It is not there, and that is said.
    let state = when(&client, "the trouble", |s| !s.troubles.is_empty());
    let found = &state.troubles[0].found;
    let why = "ratonera-ui could not be started: there is no such app.";
    assert_eq!(found, why);
    assert!(systemd.unwrap().asked.lock().unwrap().started.is_empty());
    service.quit();
}

#[test]
fn a_panel_that_comes_late_and_starts_again() {
    let (mut service, _sim) = Service::start(|_, _| {});
    let client = service.client();
    use_it(&client, settings());
    assert!(client.state().unwrap().troubles.is_empty());
    for _ in 0..2 {
        let panel = Panel::start(&service.bus);
        until("the icon", || panel.icons() == 1);
        shows(&panel, "default");
        assert_eq!(panel.icons(), 1);
        panel.ends();
    }
    // Nobody looks now, and the service does not mind.
    client.choose_profile(Some(&"game".into())).unwrap();
    let panel = Panel::start(&service.bus);
    until("the icon", || panel.icons() == 1);
    shows(&panel, "game");
    service.quit();
}

/// As when the person logs in: the service looks for the panel at the moment in which it comes.
#[test]
fn a_panel_that_comes_at_the_same_moment() {
    let core = Core::new(
        Arc::new(FakeClock::default()),
        Store::new("/nowhere".as_ref(), "/nowhere".as_ref()),
    );
    let host = Shared::new(core, || {}, Vec::new, |_| Ok(Ok(false)), |_| Ok(()));
    let bus = PrivateBus::start();
    for _ in 0..100 {
        let program = Program::start(&bus);
        let tray = Tray {
            bus: program.bus.clone(),
            host: Arc::new(host.clone()),
            open: Arc::new(|_| {}),
        };
        let panel = Panel::start_with(&bus, || program.spawn(tray.run()));
        until("the icon", || panel.icons() > 0);
        std::thread::sleep(2 * MS);
        assert_eq!(panel.icons(), 1);
        panel.ends();
    }
}

fn battery(percent: u8, charging: bool) -> Sim {
    Sim::Battery(Battery { percent, charging })
}

#[test]
fn a_low_battery_is_seen_and_said_once() {
    let (mut panel, mut said) = (None, None);
    let (mut service, sim) = Service::start(|bus, _| {
        panel = Some(Panel::start(bus));
        said = Some(Notifications::start(bus));
    });
    let (panel, said) = (panel.unwrap(), said.unwrap());
    let client = service.client();
    use_it(&client, settings());
    until("the icon", || panel.icons() == 1);
    logitech(&sim).act(battery(12, false));
    until("a warning", || {
        panel.property::<String>("Status") == "NeedsAttention"
    });
    let menu = panel.menu();
    assert_eq!(labels(&menu)[0], "Logitech G502 X PLUS: 12%, low");
    let shown = || said.shown.lock().unwrap().clone();
    until("the message", || !shown().is_empty());
    logitech(&sim).act(battery(11, false));
    until("the next number", || {
        labels(&panel.menu())[0].contains("11%")
    });
    assert_eq!(shown().len(), 1);
    logitech(&sim).act(battery(11, true));
    until("no warning", || {
        panel.property::<String>("Status") == "Active"
    });
    service.quit();
}

/// The program of the window itself looks whether there is one (`ratonera_ipc::only_window`).
#[test]
fn the_window_gets_the_token_of_the_click() {
    let (mut systemd, mut panel) = (None, None);
    let programs = Dir::new();
    fs::create_dir_all(&programs.0).unwrap();
    let window = programs.0.join("ratonera-ui");
    temp::program(&window, "");
    let (mut service, _sim) = Service::with(vec![], |bus, _| {
        systemd = Some(Systemd::start(bus));
        panel = Some(Panel::start(bus));
        programs.0.display().to_string()
    });
    let asked = systemd.as_ref().unwrap().asked.clone();
    let (client, panel) = (service.client(), panel.unwrap());
    until("the icon", || panel.icons() == 1);
    when(&client, "systemd", |s| s.starts_with_system.is_some());
    panel.activate(Some("one"));
    panel.activate(None);
    panel.gives("another");
    click(&panel, "Open Ratonera");
    until("three starts", || asked.lock().unwrap().started.len() == 3);
    let asked = asked.lock().unwrap();
    assert!(
        asked
            .started
            .iter()
            .all(|line| line[..] == [window.display().to_string()])
    );
    // They can overtake each other.
    let mut tokens = asked.environments.concat();
    tokens.sort();
    let variable = |token| format!("XDG_ACTIVATION_TOKEN={token}");
    assert_eq!(tokens, ["another", "one"].map(variable));
    drop(asked);
    service.quit();
}

/// Nothing reaches the panel while nothing happens.
#[test]
fn is_silent_when_nothing_changes() {
    let (mut service, _sim, panel, client) = start();
    let choose = |profile: Option<&str>| {
        let profile = profile.map(ProfileId::from);
        client.choose_profile(profile.as_ref()).unwrap();
    };
    assert!(panel.signals_after(|| choose(None)).is_empty());
    let signals = panel.signals_after(|| choose(Some("game")));
    assert_eq!(signals, ["LayoutUpdated"]);
    // Nor does it get more to show for every change there ever was.
    let lines = panel.lines();
    for profile in ["default", "game", "default"] {
        choose(Some(profile));
        shows(&panel, profile);
    }
    assert_eq!(panel.lines(), lines);
    service.quit();
}
