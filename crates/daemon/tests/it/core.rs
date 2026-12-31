//! What the core of the service decides, without any mouse, thread or waiting. What clients see of
//! it is in `contract`.
use crate::common::*;
use ratonera_daemon::core::{Core, NOBODY, SETTLE};
use ratonera_daemon::orders::speed::SpeedKeeper;
use ratonera_daemon::orders::{App, Order, Rest, Seen};
use ratonera_daemon::simulated::Simulated;
use ratonera_daemon::store::Store;
use ratonera_daemon::{Command, End, Notice, Status};
use ratonera_ipc::{ChangedSpeed, Error, Fix, Link, MouseState, Revision, Why};
use ratonera_model::clock::FakeClock;
use ratonera_model::ipc::{Battery, MouseKey};
use ratonera_model::{
    BTN_EXTRA, BTN_SIDE, ButtonId, Buttons, Config, DESKTOP, DpiSettings, Lifetime, Mouse, Path,
    Problems, Setting, Settings,
};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::Arc;

struct Test {
    core: Core,
    clock: FakeClock,
    dir: Dir,
    /// Of the last `Order::Start` for the first mouse.
    run: u32,
}

const FIRST: MouseKey = MouseKey(1);
const MODEL: &str = "usb-1234-5678";

fn doc(config: Config) -> Settings {
    asked_by("Factorio", document(MODEL, config))
}

fn seen(place: &str) -> Seen {
    Seen {
        nodes: vec![PathBuf::from(format!("event{place}"))],
        ..Simulated::any_brand().seen(place)
    }
}

fn settings() -> Config {
    let game = profile("game", &[(BTN_EXTRA, key(B))]);
    config(vec![profile("default", &[(BTN_SIDE, key(A))]), game])
}

fn app(key: &str) -> Option<App> {
    Some(App {
        keys: vec![key.into()],
        name: key.to_uppercase(),
        is_ours: key == "ratonera",
    })
}

impl Test {
    fn new() -> Self {
        Self::on(Dir::new())
    }

    /// A service that finds what an earlier one has left in these folders.
    fn on(dir: Dir) -> Self {
        let clock = FakeClock::default();
        let store =
            Store::new(&dir.0.join("config"), &dir.0.join("state")).for_session(&dir.0.join("run"));
        let core = Core::new(Arc::new(clock.clone()), store);
        Test {
            core,
            clock,
            dir,
            run: 0,
        }
    }

    /// One mouse in use.
    fn in_use() -> Self {
        let mut test = Self::new();
        test.core.seen(vec![seen("1")]);
        test.set(settings()).unwrap();
        test.orders();
        test
    }

    fn set(&mut self, config: Config) -> Result<Revision, Error> {
        let revision = self.core.state().revision;
        self.core.set_settings(revision, doc(config))
    }

    fn orders(&mut self) -> Vec<Order> {
        let orders = self.core.take_orders();
        for order in &orders {
            if let Order::Start {
                key: FIRST, run, ..
            } = order
            {
                self.run = *run;
            }
            // The desktop is done with it, and has not said yet what it has now.
            if let Order::DesktopSpeed(key, _) | Order::DesktopSpeedBack(key, _) = order {
                self.core.speed_order_is_done(*key);
            }
        }
        orders
    }

    fn why(&self) -> Why {
        self.core.state().profile.why
    }

    /// What the first mouse has to do by the settings.
    fn config(&mut self) -> Config {
        self.core.settings().1.config_of(MODEL).unwrap()
    }

    /// By the last loop of the first mouse.
    fn noticed(&mut self, notice: Notice) {
        self.core.noticed(FIRST, self.run, notice);
    }

    fn mouse(&self) -> MouseState {
        self.core.state().mice.remove(0)
    }

    fn pass(&mut self, time: std::time::Duration) -> Vec<Order> {
        self.clock.advance(time);
        self.core.tick();
        self.orders()
    }

    fn front(&mut self, name: &str) -> Vec<Order> {
        self.core.front(app(name));
        self.pass(SETTLE)
    }

    fn file(&self) -> PathBuf {
        self.dir.0.join("config/settings.toml")
    }
}

fn starts(orders: &[Order]) -> usize {
    let is_start = |o: &&Order| matches!(o, Order::Start { .. });
    orders.iter().filter(is_start).count()
}

fn profile_told(id: &str) -> Order {
    Order::Send(FIRST, Command::Profile(id.into()))
}

/// Somebody else's settings, for a mouse with more lights.
#[test]
fn a_file_with_lights_that_this_mouse_has_not() {
    let mut t = Test::in_use();
    let text = fs::read_to_string(t.file()).unwrap();
    let shiny = "[[profiles]]\nid = \"shiny\"\nname = \"Shiny\"\n\n[[profiles]]";
    let mut text = text.replacen("[[profiles]]", shiny, 1);
    text.push_str(
        r#"
[mice.usb-1234-5678.shiny]
lighting = { effect = { type = "cycle", period_ms = 5000 }, brightness = 50, idle_off_s = 0 }
"#,
    );
    fs::write(t.file(), text).unwrap();
    t.core.fix(Fix::LookAgain).unwrap();
    let config = t.config();
    assert_eq!(config.profiles.len(), 3);
    let in_force = Order::Send(FIRST, Command::Config(Some(config)));
    assert!(t.orders().contains(&in_force));
    let troubles = t.mouse().troubles;
    assert_eq!(troubles.len(), 1);
    assert!(troubles[0].found.contains("Shiny ("), "{troubles:?}");
}

/// One that was under way may have missed what was plugged in just before the click.
#[test]
fn only_a_look_that_begins_after_the_click_answers_it() {
    let mut t = Test::in_use();
    let is_looking = |t: &Test| t.core.state().is_looking;
    t.core.own_files(vec![]);
    t.core.fix(Fix::LookAgain).unwrap();
    assert!(t.orders().contains(&Order::Look));
    t.core.seen(vec![seen("1")]);
    assert!(is_looking(&t));
    t.core.own_files(vec![]);
    assert!(is_looking(&t));
    t.core.seen(vec![seen("1"), seen("2")]);
    assert!(!is_looking(&t));
    // Those that nobody asked for are not shown.
    t.core.own_files(vec![]);
    assert!(!is_looking(&t));
}

#[test]
fn a_low_battery_is_said_once() {
    let mut t = Test::in_use();
    let at = |t: &mut Test, percent, charging| {
        let battery = Battery {
            percent: Some(percent),
            level: None,
            charging,
        };
        t.noticed(Notice::Now(Status {
            battery: Some(battery),
            ..Status::default()
        }));
        let said = |o: Order| match o {
            Order::Notify { title, text } => Some((title, text)),
            _ => None,
        };
        t.orders().into_iter().filter_map(said).collect::<Vec<_>>()
    };
    assert_eq!(at(&mut t, 20, false), []);
    let title = "Some mouse: Battery low".to_owned();
    let said = [(title, "19% left. Charge it soon.".to_owned())];
    assert_eq!(at(&mut t, 19, false), said);
    // Also when the mouse sleeps and wakes up, or its number swings.
    for percent in [19, 18, 20, 19, 24, 19, 5] {
        assert_eq!(at(&mut t, percent, false), []);
    }
    assert_eq!(at(&mut t, 5, true), []);
    assert_eq!(at(&mut t, 19, false), said);
    assert_eq!(at(&mut t, 25, false), []);
    assert_eq!(at(&mut t, 19, false), said);

    // Another mouse of the same model has a battery of its own.
    let mut t = Test::new();
    t.core.seen(vec![seen("1"), seen("2")]);
    t.set(settings()).unwrap();
    t.orders();
    let of = |t: &mut Test, n, percent| {
        let battery = Battery {
            percent: Some(percent),
            level: None,
            charging: false,
        };
        let status = Status {
            battery: Some(battery),
            ..Status::default()
        };
        t.core.noticed(MouseKey(n), 1, Notice::Now(status));
        let is_said = |o: &Order| matches!(o, Order::Notify { .. });
        t.orders().iter().filter(|o| is_said(o)).count()
    };
    assert_eq!(
        [of(&mut t, 1, 10), of(&mut t, 2, 90), of(&mut t, 1, 9)],
        [1, 0, 0]
    );
    assert_eq!(of(&mut t, 2, 9), 1);

    // A mouse that nobody has set up is not our business.
    let mut t = Test::new();
    t.core.seen(vec![seen("1")]);
    t.orders();
    assert_eq!(at(&mut t, 5, false), []);
    t.set(settings()).unwrap();
    assert_eq!(at(&mut t, 5, false).len(), 1);
}

/// The mouse was switched off while it was ours, and begins with another step than before.
#[test]
fn the_first_speed_of_a_mouse_by_itself_is_no_news() {
    let mut t = Test::in_use();
    let step = |t: &mut Test, active| {
        let stages = vec![800, 1600, 3200];
        let status = Status {
            dpi: Some(stages[active]),
            own_dpi: Some(DpiSettings {
                stages,
                active,
                shift: 400,
            }),
            ..Status::default()
        };
        t.noticed(Notice::Now(status));
        let is_shown = |o: &Order| matches!(o, Order::Show(_));
        t.orders().iter().filter(|o| is_shown(o)).count()
    };
    step(&mut t, 0);
    t.core.give_back(FIRST).unwrap();
    assert_eq!([step(&mut t, 0), step(&mut t, 1)], [0, 0]);
    t.pass(5 * S);
    assert_eq!([step(&mut t, 2), step(&mut t, 0)], [1, 1]);
    t.noticed(Notice::Offline);
    t.noticed(Notice::Online);
    assert_eq!(step(&mut t, 1), 0);
}

#[test]
fn stopping_macros_is_for_all_mice() {
    let mut t = Test::new();
    t.core.seen(vec![seen("1"), seen("2")]);
    t.orders();
    t.core.stop_macros();
    let all = [1, 2].map(|n| Order::Send(MouseKey(n), Command::StopMacros));
    assert_eq!(t.orders(), all);
}

/// Its names come with the best one first: a game of Steam has a number and a name of its own.
#[test]
fn a_program_with_several_names() {
    let mut t = Test::in_use();
    let (revision, mut all) = t.core.settings();
    let at = all.profiles.iter().position(|p| p.id.as_str() == "game");
    let at = at.unwrap();
    let mut first = all.profiles[at].clone();
    first.id = "steam".into();
    first.name = "Steam".into();
    first.apps = vec!["steam".into()];
    all.profiles.insert(at, first);
    t.core.set_settings(revision, all).unwrap();
    for (names, wanted) in [
        (&["factorio", "steam"][..], "game"),
        (&["steam", "factorio"], "steam"),
        (&["factorio"], "game"),
        (&["fact"], "default"),
    ] {
        let keys = names.iter().map(|n| (*n).into()).collect();
        t.core.front(app("x").map(|x| App { keys, ..x }));
        t.pass(SETTLE);
        assert_eq!(t.core.state().profile.id.as_str(), wanted, "{names:?}");
    }
}

#[test]
fn only_what_stays_in_front_counts() {
    let mut t = Test::in_use();
    assert_eq!(t.front("factorio"), [profile_told("game")]);
    assert_eq!(t.why(), Why::Program("FACTORIO".into()));
    // Going through the windows with Alt+Tab, back to where it began.
    for name in ["mail", "browser", "factorio"] {
        t.core.front(app(name));
        assert_eq!(t.pass(SETTLE - MS), []);
    }
    assert_eq!(t.pass(S), []);
    // Our own window is where the person changes the profile of the game.
    assert_eq!(t.front("ratonera"), []);
    // Between two windows there is none for a moment.
    t.core.front(None);
    assert_eq!(t.pass(NOBODY - MS), []);
    t.core.front(app("factorio"));
    assert_eq!(t.pass(S), []);
    t.core.front(None);
    assert_eq!(t.pass(NOBODY), [profile_told("default")]);
    let recent = |t: &Test| -> Vec<_> { t.core.recent().into_iter().map(|p| p.key).collect() };
    assert_eq!(recent(&t), ["factorio"]);
    for n in 0..30 {
        t.front(&format!("program {n}"));
    }
    let recent = recent(&t);
    assert_eq!((recent.len(), recent[0].as_str()), (10, "program 29"));
}

/// The extension of GNOME is switched off while a game is in front.
#[test]
fn when_nobody_tells_the_program_any_more_the_usual_profile_counts() {
    let mut t = Test::in_use();
    assert_eq!(t.front("factorio"), [profile_told("game")]);
    t.core
        .no_automatic_profiles(Some("Nobody tells it.".into()));
    assert_eq!(t.orders(), [profile_told("default")]);
    assert_eq!(t.why(), Why::Usual);
}

#[test]
fn a_choice_by_hand_lasts_until_another_program_asks() {
    let mut t = Test::in_use();
    // With a button of the mouse, which has changed already.
    let chosen = Status {
        chosen: Some("game".into()),
        ..Status::default()
    };
    t.noticed(Notice::Now(chosen));
    assert_eq!(t.why(), Why::ByHand);
    t.orders();
    // Neither of these asks for a profile.
    assert_eq!((t.front("mail"), t.front("browser")), (vec![], vec![]));
    // This one asks for the same one, so there is nothing to change.
    assert_eq!(t.front("factorio"), []);
    assert_eq!(t.why(), Why::Program("FACTORIO".into()));
    t.core.choose_profile(Some(&"default".into())).unwrap();
    assert_eq!(t.orders(), [profile_told("default")]);
    t.front("mail");
    assert_eq!(t.why(), Why::Usual);
}

/// The person has to agree to a mouse with keys, once, and may not be able to open one yet.
#[test]
fn a_mouse_that_may_not_be_used_yet() {
    let mut t = Test::new();
    let with = |link| Seen { link, ..seen("1") };
    t.core.seen(vec![with(Link::NoPermission)]);
    assert_eq!(
        (starts(&t.orders()), t.mouse().link),
        (0, Link::NoPermission)
    );
    assert_eq!(t.mouse().troubles[0].fix, Some(Fix::GivePermission));
    // The rule of the system comes a moment after the mouse.
    t.core.seen(vec![with(Link::Connected)]);
    assert_eq!((starts(&t.orders()), t.mouse().troubles.len()), (1, 0));

    let mut t = Test::new();
    t.core.seen(vec![with(Link::AsksFirst)]);
    assert_eq!((starts(&t.orders()), t.mouse().link), (0, Link::AsksFirst));
    let fix = t.mouse().troubles[0].fix;
    assert_eq!(fix, Some(Fix::UseWithKeys(FIRST)));
    t.core.fix(fix.unwrap()).unwrap();
    let orders = t.orders();
    assert!(
        matches!(
            orders[..],
            [Order::Start {
                with_keys: true,
                ..
            }]
        ),
        "{orders:?}"
    );
    // Also the next time, but not after it was given back.
    t.core.seen(vec![]);
    t.core.seen(vec![with(Link::AsksFirst)]);
    assert_eq!(starts(&t.orders()), 1);
    t.core.give_back(MouseKey(2)).unwrap();
    assert_eq!(t.orders(), [Order::End(MouseKey(2))]);
    assert_eq!(t.mouse().link, Link::AsksFirst);
}

/// The usual permission does not help with this one, so nobody is sent to get it. First the person
/// agrees, in clear words, and then Linux needs a line for this one model.
#[test]
fn a_mouse_that_linux_takes_for_a_whole_keyboard() {
    let mut t = Test::new();
    let with = |link, is_left_out| Seen {
        link,
        is_left_out,
        ..seen("1")
    };
    t.core.seen(vec![with(Link::NoPermission, true)]);
    let mouse = t.mouse();
    assert_eq!((mouse.link, mouse.rule), (Link::AsksFirst, None));
    let trouble = &mouse.troubles[0];
    assert!(trouble.found.contains("is also a keyboard"));
    assert!(trouble.advice.contains("do not type on it"));
    assert_eq!(trouble.fix, Some(Fix::UseWithKeys(FIRST)));
    t.core.fix(trouble.fix.unwrap()).unwrap();
    assert_eq!(starts(&t.orders()), 0);
    let mouse = t.mouse();
    assert_eq!(mouse.link, Link::NoPermission);
    assert_eq!(mouse.troubles[0].fix, None);
    assert!(mouse.troubles[0].advice.contains("ratonera status"));
    let rule = mouse.rule.unwrap();
    assert!(
        rule.contains("\"1234\"") && rule.contains("\"5678\""),
        "{rule}"
    );
    // With that line, once it was plugged in again.
    t.core.seen(vec![]);
    t.core.seen(vec![with(Link::AsksFirst, false)]);
    assert_eq!(starts(&t.orders()), 1);
    assert_eq!((t.mouse().link, t.mouse().rule), (Link::Connected, None));
}

/// What cannot be put away any more is said, and stops nothing.
#[test]
fn giving_back_goes_on_when_the_answer_about_keys_stays() {
    let mut t = Test::new();
    let asks = Seen {
        link: Link::AsksFirst,
        ..seen("1")
    };
    t.core.seen(vec![asks]);
    t.core.fix(Fix::UseWithKeys(FIRST)).unwrap();
    t.set(settings()).unwrap();
    t.orders();
    // A folder in the place of the file cannot be removed like one.
    let answer = t.dir.0.join("config/with-keys").join(MODEL);
    fs::remove_file(&answer).unwrap();
    fs::create_dir_all(answer.join("inside")).unwrap();
    let failed = t.core.give_back(FIRST);
    assert!(matches!(failed, Err(Error::Failed(_))), "{failed:?}");
    assert!(t.orders().contains(&Order::End(FIRST)));
    assert!(!t.mouse().configured);
    assert!(!fs::read_to_string(t.file()).unwrap().contains(MODEL));
}

/// It says less than usual for a while, as after a program has silenced its buttons.
#[test]
fn settings_that_did_not_fit_for_a_while() {
    let mut t = Test::in_use();
    let whole = t.mouse().mouse;
    let mut without_buttons = whole.clone();
    without_buttons.capabilities.buttons = None;
    let mut fewer = whole.clone();
    let buttons = fewer.capabilities.buttons.as_mut().unwrap();
    buttons
        .remappable
        .retain(|b| *b != ButtonId::Linux(BTN_SIDE));
    let reached = |mouse: &Mouse| Notice::Reached(Box::new(mouse.clone()));

    // Nothing can be told about them now, so they stay.
    t.noticed(reached(&without_buttons));
    assert!(t.mouse().configured && t.mouse().troubles.is_empty());
    assert_eq!(t.orders(), []);

    t.noticed(reached(&fewer));
    assert!(!t.mouse().configured && !t.mouse().troubles.is_empty());
    assert!(t.file().exists());
    t.orders();
    t.noticed(reached(&whole));
    assert!(t.mouse().configured && t.mouse().troubles.is_empty());
    let again = Order::Send(FIRST, Command::Config(Some(settings())));
    assert!(t.orders().contains(&again));
}

#[test]
fn a_loop_that_ends_is_started_again_but_not_for_ever() {
    let mut t = Test::in_use();
    let failed = || Notice::Ended(End::Failed("it is in use".into()));
    t.noticed(failed());
    assert!(t.mouse().troubles[0].advice.contains("it is in use"));
    for wait in [1, 2, 4, 8] {
        assert_eq!(starts(&t.pass(wait * S - MS)), 0);
        assert_eq!(starts(&t.pass(MS)), 1, "after {wait} s");
        t.noticed(failed());
    }
    assert_eq!(
        (t.core.next_deadline(), starts(&t.pass(3600 * S))),
        (None, 0)
    );
    // The person can, and then it is patient again.
    t.core.fix(Fix::LookAgain).unwrap();
    assert_eq!(starts(&t.orders()), 1);
    t.noticed(failed());
    assert_eq!(starts(&t.pass(S)), 1);
    // One that worked for a while begins from the start, however often that happens.
    for day in 1..=10 {
        t.clock.advance(24 * 3600 * S);
        t.noticed(failed());
        assert_eq!(starts(&t.pass(S)), 1, "day {day}");
    }
}

/// The window has it open meanwhile, and shows what is pressed.
#[test]
fn a_new_loop_knows_that_somebody_watches() {
    let mut t = Test::in_use();
    let client = t.core.connect(Box::new(|_| {}));
    t.core.watch(client, FIRST).unwrap();
    t.orders();
    let watch = Order::Send(FIRST, Command::Watch(true));
    t.noticed(Notice::Ended(End::Failed("a broken device".into())));
    assert!(t.pass(S).contains(&watch));
    // It is unplugged, and then the window goes to another page.
    t.core.seen(vec![]);
    t.core.end_watching(client);
    assert_eq!(t.orders(), [Order::End(FIRST)]);
}

/// Linux knows it, not the mouse's own driver.
#[test]
fn a_battery_that_linux_knows() {
    let mut t = Test::in_use();
    let battery = |percent| Battery {
        percent: Some(percent),
        level: None,
        charging: false,
    };
    let hears = |t: &mut Test, place: &str, battery| {
        t.core.batteries(vec![(place.into(), battery)]);
        let is_said = |o: &Order| matches!(o, Order::Notify { .. });
        let said = t.orders().iter().filter(|o| is_said(o)).count();
        (t.mouse().battery, said)
    };
    assert_eq!(
        hears(&mut t, "1", Some(battery(50))),
        (Some(battery(50)), 0)
    );
    assert_eq!(
        hears(&mut t, "gone", Some(battery(3))),
        (Some(battery(50)), 0)
    );
    // It sleeps and does not answer.
    assert_eq!(hears(&mut t, "1", None), (Some(battery(50)), 0));
    assert_eq!(
        hears(&mut t, "1", Some(battery(12))),
        (Some(battery(12)), 1)
    );
    assert_eq!(
        hears(&mut t, "1", Some(battery(11))),
        (Some(battery(11)), 0)
    );
    // What its loop says about the rest changes nothing about it.
    t.noticed(Notice::Now(Status::default()));
    assert_eq!(t.mouse().battery, Some(battery(11)));
}

/// One with a loose cable, or behind a switch that several computers share.
#[test]
fn a_low_battery_is_not_said_again_when_the_mouse_comes_back() {
    let mut t = Test::in_use();
    let comes_back = |t: &mut Test, place, percent| {
        t.core.seen(vec![]);
        t.core.seen(vec![seen(place)]);
        t.orders();
        let key = t.mouse().key;
        let status = Status {
            battery: Some(Battery {
                percent: Some(percent),
                level: None,
                charging: false,
            }),
            ..Status::default()
        };
        t.core.noticed(key, 1, Notice::Now(status));
        let is_said = |o: &Order| matches!(o, Order::Notify { .. });
        t.orders().iter().filter(|o| is_said(o)).count()
    };
    assert_eq!(comes_back(&mut t, "1", 19), 1);
    assert_eq!(comes_back(&mut t, "1", 18), 0);
    assert_eq!(comes_back(&mut t, "2", 17), 0);
    assert_eq!(comes_back(&mut t, "1", 90), 0, "charged");
    assert_eq!(comes_back(&mut t, "1", 19), 1);
}

/// It ends by itself just when a look orders a new one, which then has the mouse.
#[test]
fn the_last_word_of_an_older_loop() {
    let mut t = Test::in_use();
    let older = t.run;
    let moved = Seen {
        nodes: vec!["event9".into()],
        ..seen("1")
    };
    t.core.seen(vec![moved]);
    assert_eq!(starts(&t.orders()), 1);
    let last = [
        Notice::Offline,
        Notice::Ended(End::Failed("a broken device".into())),
    ];
    for notice in last {
        t.core.noticed(FIRST, older, notice);
    }
    let mouse = t.mouse();
    assert_eq!((mouse.link, mouse.troubles), (Link::Connected, vec![]));
    t.core.rest(Rest::Away, true);
    assert_eq!(t.orders(), [Order::Send(FIRST, Command::Rest(true))]);
    assert!(!t.core.all_rest());
}

#[test]
fn nothing_is_used_while_the_computer_sleeps_or_somebody_else_has_it() {
    let mut t = Test::in_use();
    let rest = |on| Order::Send(FIRST, Command::Rest(on));
    t.core.rest(Rest::Sleep, true);
    assert_eq!(t.orders(), [rest(true)]);
    assert!(!t.core.all_rest());
    let rests = Status {
        rests: true,
        ..Status::default()
    };
    t.noticed(Notice::Now(rests));
    assert!(t.core.all_rest());
    // A mouse that appears now has to wait.
    t.core.seen(vec![seen("1"), seen("2")]);
    assert_eq!(starts(&t.orders()), 0);
    // It wakes up, but in the session of another person.
    t.core.rest(Rest::Away, true);
    t.core.rest(Rest::Sleep, false);
    assert_eq!(t.orders(), []);
    t.core.rest(Rest::Away, false);
    let orders = t.orders();
    assert_eq!((orders.contains(&rest(false)), starts(&orders)), (true, 1));
}

#[test]
fn a_locked_screen_is_told_to_mice_that_come_later() {
    let mut t = Test::in_use();
    let lock = |key, on| Order::Send(key, Command::Lock(on));
    t.core.lock(true);
    // Said again with everything else that changes.
    t.core.lock(true);
    assert_eq!(t.orders(), [lock(FIRST, true)]);
    t.core.seen(vec![seen("1"), seen("2")]);
    let orders = t.orders();
    assert!(orders.contains(&lock(MouseKey(2), true)));
    assert!(matches!(t.core.listen(1, FIRST), Err(Error::Refused(_))));
}

/// A mouse that is told the same twice forgets the DPI that a button has chosen, and ends macros.
#[test]
fn a_preview_that_is_saved_is_not_told_again() {
    let mut t = Test::in_use();
    let told = |t: &mut Test| {
        let orders = t.orders();
        let configs = orders
            .iter()
            .filter(|o| matches!(o, Order::Send(_, Command::Config(_))));
        configs.count()
    };
    // Nothing is different yet.
    t.core.preview(1, doc(settings())).unwrap();
    assert_eq!(told(&mut t), 0);
    let mut next = settings();
    next.profiles[1].buttons.clear();
    t.core.preview(1, doc(next.clone())).unwrap();
    assert_eq!(told(&mut t), 1);
    t.set(next.clone()).unwrap();
    assert_eq!(told(&mut t), 0);
    // Nor without a preview: who wants the saved DPI back asks for that, with `use_saved_dpi`.
    t.set(next.clone()).unwrap();
    assert_eq!(told(&mut t), 0);

    t.core.preview(1, doc(settings())).unwrap();
    assert_eq!(told(&mut t), 1);
    t.core.end_preview(1);
    assert_eq!(told(&mut t), 1);
    t.core.preview(1, doc(settings())).unwrap();
    // It works by itself until it is told something.
    t.noticed(Notice::Stopped("another program".into()));
    t.orders();
    t.set(settings()).unwrap();
    assert_eq!(told(&mut t), 1);
}

/// The window says it again every few seconds while a hand holds one of its controls.
#[test]
fn a_preview_that_is_repeated_is_not_told_again() {
    let mut t = Test::in_use();
    let mut next = settings();
    next.profiles[1].buttons.clear();
    t.core.preview(1, doc(next.clone())).unwrap();
    assert_ne!(t.orders(), []);
    let problem = || Notice::Problem("lights: another app is changing them too".into());
    for _ in 0..3 {
        t.noticed(problem());
        t.clock.advance(5 * S);
        t.core.preview(1, doc(next.clone())).unwrap();
        assert_eq!(t.orders(), []);
    }
    assert_eq!(t.mouse().troubles.len(), 1);
    // The loop has these settings already, whatever is wrong with the lights.
    t.set(next.clone()).unwrap();
    t.orders();
    t.core.preview(1, doc(next.clone())).unwrap();
    t.orders();
    t.noticed(problem());
    t.core.end_preview(1);
    assert_eq!(t.orders(), []);
    // A new loop begins with the preview, so it needs no second word either.
    let mut other = next;
    other.profiles[1] = profile("game", &[(BTN_SIDE, key(B))]);
    t.core.preview(1, doc(other.clone())).unwrap();
    t.orders();
    t.noticed(Notice::Ended(End::Failed("a broken device".into())));
    t.core.preview(1, doc(other.clone())).unwrap();
    assert_eq!(t.orders(), []);
    let orders = t.pass(S);
    let begins =
        |o: &Order| matches!(o, Order::Start { config, .. } if config.as_ref() == Some(&other));
    assert!(orders.iter().any(begins), "{orders:?}");
    t.core.preview(1, doc(other.clone())).unwrap();
    assert_eq!(t.orders(), []);
}

/// The person opens the file in an editor while the service runs.
#[test]
fn settings_that_are_replaced_by_hand() {
    let mut t = Test::in_use();
    let old = t.core.state().revision;
    let text = fs::read_to_string(t.file()).unwrap();
    let edited = text.replace("Factorio", "tetris");
    let edited = edited.replace(&format!("key = {B}"), &format!("key = {C}"));
    fs::write(t.file(), edited).unwrap();
    // The window still has the old ones.
    assert_eq!(t.core.set_settings(old, doc(settings())), Err(Error::Stale));
    let new = t.config();
    assert_eq!(t.core.settings().1.profiles[1].apps, ["tetris"]);
    assert_ne!(new, settings());
    assert!(
        t.orders()
            .contains(&Order::Send(FIRST, Command::Config(Some(new))))
    );

    // A mistake: the last good ones stay in force, and nothing that the person wrote is lost.
    let broken = text.replace("[[profiles]]", "[[profiles]");
    fs::write(t.file(), &broken).unwrap();
    t.core.fix(Fix::LookAgain).unwrap();
    let state = t.core.state();
    assert!(
        state.mice[0].configured && !state.troubles.is_empty(),
        "{state:?}"
    );
    t.set(settings()).unwrap();
    let kept = fs::read_dir(t.file().parent().unwrap()).unwrap();
    let kept = kept.map(|e| fs::read_to_string(e.unwrap().path()).unwrap());
    assert!(kept.into_iter().any(|text| text == broken));

    // Deleted: then the mouse is no longer ours.
    fs::remove_file(t.file()).unwrap();
    t.orders();
    t.core.fix(Fix::LookAgain).unwrap();
    assert!(!t.mouse().configured);
    assert!(
        t.orders()
            .contains(&Order::Send(FIRST, Command::Config(None)))
    );
}

#[test]
fn two_of_the_same_model_share_their_settings() {
    let mut t = Test::in_use();
    t.core.seen(vec![seen("1"), seen("2")]);
    let state = t.core.state();
    assert!(state.mice.iter().all(|m| m.configured));
    t.orders();
    t.core.give_back(MouseKey(2)).unwrap();
    let none = |key| Order::Send(key, Command::Config(None));
    assert_eq!(t.orders(), [none(FIRST), none(MouseKey(2))]);
    assert!(t.core.settings().1.mice.is_empty());
}

/// KWin is not there when the mouse is given back, and the service ends before it comes.
#[test]
fn the_speed_of_the_desktop_is_put_back_when_that_is_possible() {
    let mut t = Test::in_use();
    let speed = |speed| [Order::DesktopSpeed(Some(FIRST), speed)];
    t.core.desktop_speed(Some(FIRST), Some(0.25));
    t.core.set_desktop_speed(FIRST, 4).unwrap();
    t.core.set_desktop_speed(FIRST, 5).unwrap();
    assert_eq!(t.orders(), [speed(0.4), speed(0.5)].concat());
    t.core.no_desktop_speed(Some("KWin has gone.".into()));
    t.core.give_back(FIRST).unwrap();
    assert_eq!(t.orders(), [Order::Send(FIRST, Command::Config(None))]);

    let mut t = Test::on(t.dir);
    t.core.seen(vec![seen("1")]);
    t.orders();
    t.core.desktop_speed(Some(FIRST), Some(0.5));
    assert_eq!(t.orders(), [Order::DesktopSpeedBack(Some(FIRST), 0.25)]);
    t.core.desktop_speed(Some(FIRST), Some(0.25));
    // From here on it is the person's, whatever they choose.
    t.core.no_desktop_speed(Some("KWin has gone.".into()));
    t.core.desktop_speed(Some(FIRST), Some(0.7));
    let mut t = Test::on(t.dir);
    t.core.seen(vec![seen("1")]);
    t.orders();
    t.core.desktop_speed(Some(FIRST), Some(0.7));
    assert_eq!(t.orders(), []);
}

/// Each click counts from what is shown.
#[test]
fn an_older_speed_does_not_replace_a_newer_one() {
    let mut t = Test::in_use();
    t.core.desktop_speed(Some(FIRST), Some(0.0));
    let shown = |t: &Test| t.mouse().speed.desktop;
    for speed in [1, 2] {
        t.core.set_desktop_speed(FIRST, speed).unwrap();
    }
    t.core.take_orders();
    for (speed, seen) in [(0.0, 2), (0.1, 2), (0.3, 3)] {
        t.core.desktop_speed(Some(FIRST), Some(speed));
        assert_eq!(shown(&t), Some(seen));
        t.core.speed_order_is_done(Some(FIRST));
    }
}

/// The desktop is slower than the person. What it had for a moment would count as theirs afterwards.
#[test]
fn a_speed_stays_noted_while_a_change_is_under_way() {
    let mut t = Test::in_use();
    t.core.desktop_speed(Some(FIRST), Some(0.25));
    let mut slow = vec![];
    for _ in 0..2 {
        t.core.set_desktop_speed(FIRST, 5).unwrap();
        let note = fs::read_to_string(t.dir.0.join("state/speeds").join(MODEL)).unwrap();
        assert_eq!(note, "0.25\n\n0.5");
        t.core.give_back(FIRST).unwrap();
        slow.extend(t.core.take_orders());
    }
    let mut last = 0.0;
    for order in slow {
        if let Order::DesktopSpeed(key, speed) | Order::DesktopSpeedBack(key, speed) = order {
            t.core.speed_order_is_done(key);
            t.core.desktop_speed(key, Some(speed));
            last = speed;
        }
        // Before the last one is carried out.
        if last == 0.5 {
            assert_eq!(t.mouse().speed.desktop_before, Some(3));
        }
    }
    assert_eq!((last, t.mouse().speed.desktop_before), (0.25, None));

    // The one of another mouse of this model is under way.
    t.core.seen(vec![seen("1"), seen("2")]);
    t.core.desktop_speed(Some(MouseKey(2)), Some(0.25));
    t.core.set_desktop_speed(FIRST, 6).unwrap();
    t.core.give_back(FIRST).unwrap();
    t.core.take_orders();
    t.core.speed_order_is_done(Some(FIRST));
    t.core.speed_order_is_done(Some(FIRST));
    t.core.desktop_speed(Some(FIRST), Some(0.25));
    assert_eq!(t.mouse().speed.desktop_before, Some(3));
    t.core.speed_order_is_done(Some(MouseKey(2)));
    t.core.desktop_speed(Some(MouseKey(2)), Some(0.25));
    assert_eq!(t.mouse().speed.desktop_before, None);

    // A desktop that has gone does nothing any more.
    t.core.set_desktop_speed(FIRST, 6).unwrap();
    t.core.no_desktop_speed(Some("KWin has gone.".into()));
    t.core.give_back(FIRST).unwrap();
    t.core.desktop_speed(Some(FIRST), Some(0.25));
    assert_eq!(t.mouse().speed.desktop_before, None);
}

/// Nobody carries out what comes after the end, so nobody may wait for it. The next service does it.
#[test]
fn who_stops_does_not_wait_for_what_is_ordered_afterwards() {
    let mut t = Test::in_use();
    t.core.desktop_speed(Some(FIRST), Some(0.25));
    t.core.set_desktop_speed(FIRST, 5).unwrap();
    t.orders();
    t.core.no_desktop_speed(Some("KWin has gone.".into()));
    t.core.give_back(FIRST).unwrap();
    t.core.stop();
    t.core.desktop_speed(Some(FIRST), Some(0.5));
    assert!(!t.core.is_speed_under_way());
    let mut t = Test::on(t.dir);
    t.core.seen(vec![seen("1")]);
    t.orders();
    t.core.desktop_speed(Some(FIRST), Some(0.5));
    assert_eq!(t.orders(), [Order::DesktopSpeedBack(Some(FIRST), 0.25)]);
}

/// What the person sets in the desktop afterwards counts, whether anybody was there to see it or not.
#[test]
fn what_the_person_has_chosen_since_is_not_replaced() {
    type Act = fn(&mut Test, MouseKey);
    let give_back: Act = |t, key| assert!(t.core.give_back(key).is_ok());
    let give_back_all: Act = |t, _| assert!(t.core.give_back_all().is_ok());
    let set: Act = |t, key| t.core.set_desktop_speed(key, 6).unwrap();
    let nothing: Act = |_, _| {};
    let refused: Act = |t, key| {
        t.core.give_back(key).unwrap();
        t.orders();
        t.core.desktop_speed(Some(key), Some(1.0));
    };
    let away: Act = |t, _| {
        t.core.seen(vec![]);
        t.core.give_back_all().unwrap();
    };
    // The desktop had -0.25 and has 1.0 from us. Then what happens, what it has when the mouse comes back,
    // what the person does, what the desktop is told, and which step is noted after all that.
    for (before, now, then, told, noted) in [
        (away, 0.4, nothing, None, None),
        (away, 1.0, nothing, Some(-0.25), Some(-3)),
        (away, -0.25, nothing, None, None),
        (refused, 0.4, nothing, None, None),
        (nothing, 0.4, give_back, None, None),
        (nothing, 0.4, give_back_all, None, None),
        (nothing, 1.0, give_back, Some(-0.25), Some(-3)),
        (nothing, 0.4, set, Some(0.6), Some(4)),
        (nothing, 1.0, set, Some(0.6), Some(-3)),
    ] {
        for is_same_service in [true, false] {
            let mut t = Test::in_use();
            t.core.desktop_speed(Some(FIRST), Some(-0.25));
            t.core.set_desktop_speed(FIRST, 10).unwrap();
            t.orders();
            t.core.desktop_speed(Some(FIRST), Some(1.0));
            before(&mut t, FIRST);
            t.core.seen(vec![]);
            if !is_same_service {
                t = Test::on(t.dir);
            }
            t.core.seen(vec![seen("1")]);
            let key = t.mouse().key;
            t.orders();
            t.core.desktop_speed(Some(key), Some(now));
            then(&mut t, key);
            let orders = t.orders().into_iter().filter_map(|order| match order {
                Order::DesktopSpeed(_, speed) | Order::DesktopSpeedBack(_, speed) => Some(speed),
                _ => None,
            });
            assert_eq!(orders.collect::<Vec<_>>(), Vec::from_iter(told));
            assert_eq!(t.mouse().speed.desktop_before, noted, "{now} {told:?}");
        }
    }
}

/// As with a note of 0.6.0: nobody knows what was ours.
#[test]
fn a_note_that_does_not_say_what_was_ours() {
    let t = Test::in_use();
    let speeds = t.dir.0.join("state/speeds");
    fs::create_dir_all(&speeds).unwrap();
    fs::write(
        speeds.join(MODEL),
        "-0.25
put it back",
    )
    .unwrap();
    let mut t = Test::on(t.dir);
    t.core.seen(vec![seen("1")]);
    t.orders();
    t.core.desktop_speed(Some(FIRST), Some(0.4));
    assert_eq!(t.orders(), [Order::DesktopSpeedBack(Some(FIRST), -0.25)]);
}

/// The service was killed before the change, or the desktop refused it: that is still ours.
#[test]
fn the_speed_before_the_last_one_is_ours_too() {
    let mut t = Test::in_use();
    t.core.desktop_speed(Some(FIRST), Some(-0.25));
    for speed in [5, 6] {
        t.core.set_desktop_speed(FIRST, speed).unwrap();
        t.orders();
        t.core.desktop_speed(Some(FIRST), Some(0.5));
    }
    t.core.give_back(FIRST).unwrap();
    let back = Order::DesktopSpeedBack(Some(FIRST), -0.25);
    assert!(t.orders().contains(&back));
}

/// The page shows only steps. Ctrl+Z sends the one that it showed.
#[test]
fn going_back_to_the_step_of_before_is_exact() {
    let mut t = Test::in_use();
    let before = -0.264_705_88;
    t.core.desktop_speed(Some(FIRST), Some(before));
    let shown = t.mouse().speed.desktop.unwrap();
    t.core.set_desktop_speed(FIRST, 5).unwrap();
    t.core.set_desktop_speed(FIRST, shown).unwrap();
    let orders = [
        Order::DesktopSpeed(Some(FIRST), 0.5),
        Order::DesktopSpeedBack(Some(FIRST), before),
    ];
    assert_eq!(t.orders(), orders);
}

/// It is not connected while the person gives all mice back.
#[test]
fn a_mouse_that_is_away_gets_its_speed_back_when_it_comes() {
    let mut t = Test::in_use();
    t.core.desktop_speed(Some(FIRST), Some(0.25));
    t.core.set_desktop_speed(FIRST, 4).unwrap();
    t.core.seen(vec![]);
    t.core.give_back_all().unwrap();
    let mut t = Test::on(t.dir);
    t.core.seen(vec![seen("1")]);
    t.orders();
    t.core.desktop_speed(Some(FIRST), Some(0.4));
    assert_eq!(t.orders(), [Order::DesktopSpeedBack(Some(FIRST), 0.25)]);
}

/// Without the file the mouse is no longer ours, just as after "Reset this mouse".
#[test]
fn whoever_deletes_the_settings_gets_the_speed_back_too() {
    let mut t = Test::in_use();
    t.core.desktop_speed(Some(FIRST), Some(0.25));
    t.core.set_desktop_speed(FIRST, 4).unwrap();
    t.orders();
    fs::remove_file(t.file()).unwrap();
    t.core.fix(Fix::LookAgain).unwrap();
    assert!(
        t.orders()
            .contains(&Order::DesktopSpeedBack(Some(FIRST), 0.25))
    );
}

/// KWin says what the speed is now, also when it has refused to change it.
#[test]
fn a_speed_that_the_desktop_does_not_take_back_stays_noted() {
    let mut t = Test::in_use();
    t.core.desktop_speed(Some(FIRST), Some(0.25));
    t.core.set_desktop_speed(FIRST, 4).unwrap();
    t.core.give_back(FIRST).unwrap();
    t.orders();
    t.core.desktop_speed(Some(FIRST), Some(0.4));
    // No second try by itself, which could go on for ever.
    assert_eq!(t.orders(), []);
    let mouse = t.mouse();
    assert_eq!(mouse.speed.desktop_before, Some(3));
    // Nobody is told that all is as it was, and one click tries again.
    assert_eq!(mouse.troubles[0].fix, Some(Fix::LookAgain));
    t.core.fix(Fix::LookAgain).unwrap();
    assert!(
        t.orders()
            .contains(&Order::DesktopSpeedBack(Some(FIRST), 0.25))
    );
    t.core.desktop_speed(Some(FIRST), Some(0.25));
    assert_eq!(t.mouse().speed.desktop_before, None);
    assert_eq!(t.mouse().troubles, []);
}

/// As we advise when a newer Ratonera wrote the settings.
#[test]
fn whoever_puts_newer_settings_away_gets_the_speed_back() {
    let mut t = Test::in_use();
    t.core.desktop_speed(Some(FIRST), Some(0.25));
    t.core.set_desktop_speed(FIRST, 4).unwrap();
    fs::write(t.file(), "version = 3").unwrap();
    let mut t = Test::on(t.dir);
    t.core.seen(vec![seen("1")]);
    t.core.desktop_speed(Some(FIRST), Some(0.4));
    t.orders();
    fs::remove_file(t.file()).unwrap();
    t.core.fix(Fix::LookAgain).unwrap();
    assert!(
        t.orders()
            .contains(&Order::DesktopSpeedBack(Some(FIRST), 0.25))
    );
    t.core.desktop_speed(Some(FIRST), Some(0.25));
    assert_eq!(t.mouse().speed.desktop_before, None);
}

/// Starting the service again is no reason to take the mice, and a new session is.
#[test]
fn a_pause_lasts_until_the_next_login() {
    let mut t = Test::in_use();
    t.core.pause(true);
    assert_eq!(t.orders(), [Order::Send(FIRST, Command::Config(None))]);
    let begins = |dir: Dir| {
        let mut t = Test::on(dir);
        t.core.seen(vec![seen("1")]);
        let config = t.orders().into_iter().find_map(|o| match o {
            Order::Start { config, .. } => Some(config),
            _ => None,
        });
        (t, config.unwrap())
    };
    let (t, config) = begins(t.dir);
    assert_eq!((t.core.state().paused, config), (true, None));
    assert!(t.mouse().configured);
    // Linux empties the folder of the session when it ends.
    fs::remove_dir_all(t.dir.0.join("run")).unwrap();
    let (mut t, config) = begins(t.dir);
    assert_eq!((t.core.state().paused, config), (false, Some(settings())));
    t.core.pause(true);
    t.core.pause(false);
    let (t, _) = begins(t.dir);
    assert!(!t.core.state().paused);
}

/// To be told anything ends macros and forgets the DPI that a button has chosen.
#[test]
fn a_change_for_one_mouse_does_not_disturb_the_others() {
    const SECOND: MouseKey = MouseKey(2);
    let mut t = Test::in_use();
    let mut second = seen("2");
    second.mouse.id.product = 0x9999;
    let other = second.mouse.model();
    t.core.seen(vec![seen("1"), second]);
    let (revision, mut new) = t.core.settings();
    let desktop = new.change(&other, &DESKTOP);
    desktop.buttons.insert(ButtonId::Linux(BTN_SIDE), key(B));
    t.orders();
    t.core.set_settings(revision, new.clone()).unwrap();
    let orders = t.orders();
    let config = Command::Config(new.config_of(&other));
    assert_eq!(orders[0], Order::Send(SECOND, config));
    let is_first = |o: &Order| matches!(o, Order::Send(FIRST, _));
    assert!(!orders.iter().any(is_first), "{orders:?}");

    // One profile for all: what a button of one chooses, the others hear.
    let chosen = Status {
        chosen: Some("game".into()),
        ..Status::default()
    };
    t.noticed(Notice::Now(chosen));
    let told = Order::Send(SECOND, Command::Profile("game".into()));
    assert!(t.orders().contains(&told));
}

/// A click on the step that is saved already, after a button of each mouse chose another one.
#[test]
fn going_back_to_the_saved_speed_is_for_one_mouse() {
    let mut t = Test::in_use();
    let mut second = seen("2");
    second.mouse.id.product = 0x9999;
    let other = second.mouse.model();
    t.core.seen(vec![seen("1"), second]);
    let (revision, mut new) = t.core.settings();
    let desktop = new.change(&other, &DESKTOP);
    desktop.buttons.insert(ButtonId::Linux(BTN_SIDE), key(B));
    let revision = t.core.set_settings(revision, new.clone()).unwrap();
    t.orders();
    // The same settings again say nothing new to either.
    t.core.set_settings(revision, new).unwrap();
    let tells = |o: &Order| matches!(o, Order::Send(_, Command::Config(_)));
    assert!(!t.orders().iter().any(tells));
    t.core.use_saved_dpi(FIRST).unwrap();
    // The loop knows by the same configuration that this is meant.
    let config = Order::Send(FIRST, Command::Config(Some(settings())));
    assert_eq!(t.orders(), [config, profile_told("default")]);
    t.core.pause(true);
    t.orders();
    t.core.use_saved_dpi(FIRST).unwrap();
    assert_eq!(t.orders(), []);
}

/// Otherwise the window would show a change that did not last.
#[test]
fn a_switch_that_the_system_does_not_keep() {
    let mut t = Test::new();
    t.core.starts_with_system(Ok(false));
    assert!(t.core.state().is_new);
    let kept = t.core.switched_start(true, Ok(false));
    assert!(matches!(kept, Err(Error::Failed(_))), "{kept:?}");
    assert_eq!(t.core.state().starts_with_system, Some(false));
    assert_eq!(t.core.switched_start(true, Ok(true)), Ok(()));
    assert_eq!(t.core.state().starts_with_system, Some(true));
    // Nobody decides it for the person any more.
    assert!(!t.core.state().is_new && !Test::on(t.dir).core.state().is_new);
}

/// Otherwise the person could never have it back.
#[test]
fn a_speed_that_cannot_be_noted_is_not_changed() {
    let mut t = Test::in_use();
    fs::write(t.dir.0.join("state/speeds"), "in the way").unwrap();
    t.core.desktop_speed(Some(FIRST), Some(0.0));
    let failed = t.core.set_desktop_speed(FIRST, 4);
    assert!(matches!(failed, Err(Error::Failed(_))), "{failed:?}");
    assert_eq!(t.mouse().speed.desktop, Some(0));
    assert_eq!(t.orders(), []);
}

/// A mistake in the settings file is no wish to have the mouse back.
#[test]
fn settings_that_cannot_be_read_change_no_speed() {
    let mut t = Test::in_use();
    t.core.desktop_speed(Some(FIRST), Some(0.0));
    t.core.set_desktop_speed(FIRST, 4).unwrap();
    fs::write(t.file(), "version = 3").unwrap();
    let mut t = Test::on(t.dir);
    t.core.seen(vec![seen("1")]);
    t.orders();
    t.core.desktop_speed(Some(FIRST), Some(0.4));
    assert_eq!(t.orders(), []);
    assert_eq!(t.mouse().speed.desktop_before, Some(0));
}

#[test]
fn a_program_that_did_not_start_is_told_until_it_does() {
    let mut t = Test::new();
    let failed = || Err("game could not be started: no reason.".to_owned());
    let told = |t: &Test| -> Vec<String> {
        let troubles = t.core.state().troubles.into_iter();
        troubles.map(|t| t.found).collect()
    };
    t.core.launched("game".into(), failed());
    t.core.launched("another".into(), Ok(()));
    assert_eq!(told(&t), ["game could not be started: no reason."]);
    t.core.launched("game".into(), Ok(()));
    assert_eq!(told(&t), [""; 0]);
    t.core.launched("game".into(), failed());
    t.core.fix(Fix::Close).unwrap();
    assert_eq!(told(&t), [""; 0]);
}

/// The loop speaks of settings that were replaced before it said so.
#[test]
fn a_complaint_that_comes_too_late() {
    let mut t = Test::in_use();
    let complaint = || Notice::DoesNotFit(Problems(vec!["no such button".into()]));
    t.noticed(complaint());
    assert_eq!(t.mouse().troubles, []);
    // And now it speaks of those in force: the mouse offers no buttons for a while.
    let mut without = t.mouse().mouse;
    without.capabilities.buttons = None;
    t.noticed(Notice::Reached(Box::new(without)));
    t.noticed(complaint());
    let why = &t.mouse().troubles[0].advice;
    assert!(why.contains("no such button"), "{why}");
}

#[test]
fn other_programs_that_change_mice() {
    let mut t = Test::new();
    t.core.seen(vec![seen("1")]);
    t.core.rivals(vec!["Solaar".into(), "Piper".into()]);
    // While we use nothing they do no harm.
    assert_eq!(t.core.state().troubles, []);
    t.set(settings()).unwrap();
    let found = t.core.state().troubles.remove(0).found;
    assert!(
        found.starts_with("Solaar and Piper are also running"),
        "{found}"
    );
    t.core.rivals(vec![]);
    assert_eq!(t.core.state().troubles, []);
}

/// The disk is nearly full: the settings still fit, and the note about the speed does not.
#[test]
fn a_mouse_is_handed_back_whatever_fails_beside_it() {
    for all in [false, true] {
        let mut t = Test::in_use();
        t.core.desktop_speed(Some(FIRST), Some(0.25));
        t.core.set_desktop_speed(FIRST, 5).unwrap();
        t.orders();
        let speeds = t.dir.0.join("state/speeds");
        let allow = |mode| fs::set_permissions(&speeds, fs::Permissions::from_mode(mode)).unwrap();
        allow(0o500);
        let done = match all {
            true => t.core.give_back_all(),
            false => t.core.give_back(FIRST),
        };
        allow(0o700);
        let wanted = [
            Order::DesktopSpeedBack(Some(FIRST), 0.25),
            Order::Send(FIRST, Command::Config(None)),
        ];
        assert_eq!((t.orders(), t.mouse().configured), (wanted.into(), false));
        let why = done.unwrap_err().to_string();
        assert!(why.contains("could not be noted"), "{why}");
        assert!(!why.contains("not changed"), "{why}");
    }
}

/// Written by hand, for a mouse that is not connected.
const MISSPELLED: &str = r#"
[mice.g502-x-plus.default]
report_rate_hz = 500
[mice.g502-x-plus.default.buttons]
middle = { type = "disabled" }
back = { type = "disbled" }
"#;

#[test]
fn a_mistake_for_a_mouse_that_is_away_is_said_and_kept() {
    let mut t = Test::in_use();
    let text = fs::read_to_string(t.file()).unwrap() + MISSPELLED;
    fs::write(t.file(), text).unwrap();
    t.core.fix(Fix::LookAgain).unwrap();
    // More often than there are backups.
    for n in 0..7 {
        let said = t.core.state().troubles;
        assert_eq!(said.len(), 1, "after {n} changes: {said:?}");
        assert!(said[0].found.contains("g502-x-plus"), "{said:?}");
        assert!(said[0].found.contains("disbled"), "{said:?}");
        assert_eq!(t.mouse().troubles, []);
        let mut config = settings();
        config.profiles[1].name = format!("Game {n}");
        t.set(config).unwrap();
        let text = fs::read_to_string(t.file()).unwrap();
        for part in ["report_rate_hz = 500", "middle", "disbled"] {
            assert!(text.contains(part), "{text}");
        }
    }
    // Nothing was replaced, so there is nothing to keep a copy of.
    assert_eq!(copies(&t), 0);
    let mut t = Test::on(t.dir);
    t.core.seen(vec![seen("1")]);
    assert_eq!(t.core.state().troubles.len(), 1);

    // Whoever wants every mouse back wants this one back too.
    t.core.give_back_all().unwrap();
    assert_eq!(t.core.state().troubles, []);
    let text = fs::read_to_string(t.file()).unwrap();
    assert!(!text.contains("g502-x-plus"), "{text}");
    assert_eq!(copies(&t), 1);
}

/// Of a settings file with a mistake.
fn copies(t: &Test) -> usize {
    let files = fs::read_dir(t.dir.0.join("config")).unwrap();
    let names = files.map(|f| f.unwrap().file_name().into_string().unwrap());
    names.filter(|name| name.contains(".broken-")).count()
}

/// This mouse without its side button.
fn without_side(mouse: &Mouse) -> Mouse {
    let mut fewer = mouse.clone();
    let buttons = fewer.capabilities.buttons.as_mut().unwrap();
    { &mut buttons.remappable }.retain(|b| *b != ButtonId::Linux(BTN_SIDE));
    fewer
}

/// Something else is changed while it says less than usual.
#[test]
fn what_did_not_fit_for_a_while_comes_back_after_other_changes() {
    let mut t = Test::in_use();
    let whole = t.mouse().mouse;
    t.noticed(Notice::Reached(Box::new(without_side(&whole))));
    assert!(!t.mouse().configured);
    let (revision, mut other) = t.core.settings();
    other.profiles[0].name = "Another name".into();
    other.remove_profile(&"game".into());
    t.core.set_settings(revision, other).unwrap();
    assert_eq!(t.mouse().troubles.len(), 1);
    t.noticed(Notice::Reached(Box::new(whole)));
    assert_eq!(t.mouse().troubles, []);
    let config = t.config();
    let names: Vec<_> = config.profiles.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["Another name"]);
    assert_eq!(config.profiles[0].buttons, settings().profiles[0].buttons);
}

#[test]
fn a_second_mouse_that_can_do_less_takes_nothing_from_the_first() {
    let mut t = Test::in_use();
    let mut second = seen("2");
    second.mouse = without_side(&second.mouse);
    t.core.seen(vec![seen("1"), second.clone()]);
    assert_eq!(t.config(), settings());
    let told = Order::Send(FIRST, Command::Config(None));
    assert!(!t.orders().contains(&told));
    // Also when it is there first.
    let mut t = Test::on(t.dir);
    t.core.seen(vec![second, seen("1")]);
    assert_eq!(t.config(), settings());
    let state = t.core.state();
    assert!(
        state.mice.iter().all(|m| m.troubles.is_empty()),
        "{state:?}"
    );
}

/// The note about it could not be written at first.
#[test]
fn switched_off_once_it_stays_off() {
    let mut t = Test::new();
    let state = t.dir.0.join("state");
    fs::create_dir_all(&t.dir.0).unwrap();
    fs::write(&state, "in the way").unwrap();
    t.core.switched_start(true, Ok(true)).unwrap();
    // Nobody may believe that it stays off.
    let off = t.core.switched_start(false, Ok(false));
    assert!(matches!(off, Err(Error::Failed(_))), "{off:?}");
    assert_eq!(t.core.state().starts_with_system, Some(false));
    fs::remove_file(state).unwrap();
    t.core.switched_start(false, Ok(false)).unwrap();
    assert!(!Test::on(t.dir).core.state().is_new);
}

/// With `systemctl --user enable`, in a terminal.
#[test]
fn whoever_enables_it_by_hand_has_decided() {
    let mut t = Test::new();
    t.core.starts_with_system(Ok(false));
    assert!(t.core.state().is_new);
    t.core.starts_with_system(Ok(true));
    t.core.starts_with_system(Ok(false));
    assert!(!t.core.state().is_new);
    assert!(!Test::on(t.dir).core.state().is_new);
}

/// What the desktop had before is on the disk before anybody changes it, and stays there until the
/// desktop says that it has it again. So whenever the service is killed, the next one knows.
#[test]
fn the_speed_before_is_noted_before_it_is_changed_and_until_it_is_back() {
    let mut t = Test::in_use();
    let note = |t: &Test, model: &str| {
        fs::read_to_string(t.dir.0.join("state/speeds").join(model)).unwrap_or_default()
    };
    let first_line = |t: &Test| {
        note(t, MODEL)
            .split_inclusive('\n')
            .next()
            .unwrap()
            .to_owned()
    };
    // For two mice of one model the first change counts.
    t.core.seen(vec![seen("1"), seen("2")]);
    let other = MouseKey(2);
    t.core.desktop_speed(Some(FIRST), Some(0.25));
    t.core.desktop_speed(Some(other), Some(0.7));
    t.orders();
    let speed = Order::DesktopSpeed;
    assert_eq!(note(&t, MODEL), "");
    for (key, wanted) in [(FIRST, 4), (other, 5), (FIRST, 6)] {
        t.core.set_desktop_speed(key, wanted).unwrap();
        // The orders are carried out only after this.
        assert_eq!(first_line(&t), "0.25\n");
        assert_eq!(t.orders(), [speed(Some(key), f64::from(wanted) / 10.0)]);
    }

    // It is owed before the desktop is asked, and both mice get it.
    t.core.give_back(FIRST).unwrap();
    assert_eq!(note(&t, MODEL), "0.25\nput it back\n0.4 0.6");
    let config = |key| Order::Send(key, Command::Config(None));
    let both = [FIRST, other].map(|key| Order::DesktopSpeedBack(Some(key), 0.25));
    assert_eq!(
        t.orders(),
        [both.as_slice(), &[config(FIRST), config(other)]].concat()
    );
    assert_eq!(t.mouse().speed.desktop, Some(3));
    // The desktop has something else, so it is still owed. Asked once more, the desktop gets it again.
    t.core.desktop_speed(Some(FIRST), Some(0.6));
    assert_eq!(note(&t, MODEL), "0.25\nput it back\n0.4 0.6");
    t.core.fix(Fix::LookAgain).unwrap();
    let again: Vec<_> = { t.orders().into_iter() }
        .filter(|o| matches!(o, Order::DesktopSpeedBack(..)))
        .collect();
    assert_eq!(again, both);

    // Changed before that: what was owed is still what the person had, and is not owed any more.
    t.core.set_desktop_speed(FIRST, -3).unwrap();
    assert_eq!(note(&t, MODEL), "0.25\n\n-0.3");
    t.orders();
    t.core.desktop_speed(Some(FIRST), Some(0.25));
    assert_eq!(first_line(&t), "0.25\n", "nobody has given it back");
    t.core.give_back(FIRST).unwrap();
    t.orders();
    t.core.desktop_speed(Some(FIRST), Some(0.25));
    assert_eq!(note(&t, MODEL), "", "it has it");
    assert_eq!(t.mouse().speed.desktop_before, None);
}

/// As on GNOME. The first one has a DPI, the two others are of different models without one.
#[test]
fn one_speed_for_all_mice() {
    let (mut t, dir) = (Test::new(), "state/speeds-gnome/all-mice");
    let note = |t: &Test| fs::read_to_string(t.dir.0.join(dir)).unwrap_or_default();
    let plain = |place: &str, product| {
        let mut seen = Simulated::any_brand().seen(place);
        seen.mouse.id.product = product;
        seen.mouse.capabilities.buttons = Some(Buttons {
            path: Path::Generic,
            remappable: vec![ButtonId::Linux(BTN_SIDE)],
        });
        seen
    };
    let mut with_dpi = plain("1", 0x0100);
    with_dpi.mouse.capabilities.dpi = Some(Setting {
        values: vec![],
        lifetime: Lifetime::Temporary,
    });
    let mice = [with_dpi, plain("2", 0x0101), plain("3", 0x0102)];
    t.core.seen(mice.to_vec());
    let [second, third] = [MouseKey(2), MouseKey(3)];
    let hears = |t: &mut Test, speed| t.core.desktop_speed(None, Some(speed));
    let speeds = |t: &Test| -> Vec<_> {
        let mice = t.core.state().mice.into_iter();
        mice.map(|m| (m.speed.desktop, m.speed.desktop_before))
            .collect()
    };
    let is_changed = |t: &Test| t.core.state().changed_speed;
    t.core.speed_is_kept_by(SpeedKeeper::Gnome);
    hears(&mut t, 0.25);
    t.orders();
    let own = [(None, None), (Some(3), None), (Some(3), None)];
    assert_eq!(speeds(&t), own);
    assert_eq!(is_changed(&t), ChangedSpeed::None);
    assert!(t.core.set_desktop_speed(FIRST, 4).is_err());

    // The page of the other one shows it too, and what was there before is that of both.
    t.core.set_desktop_speed(second, 4).unwrap();
    let now = |speed| [(None, None), (Some(speed), Some(3)), (Some(speed), Some(3))];
    assert_eq!(speeds(&t), now(4));
    t.core.set_desktop_speed(third, 6).unwrap();
    assert_eq!(speeds(&t), now(6));
    assert_eq!(is_changed(&t), ChangedSpeed::OfAll);
    assert_eq!(note(&t), "0.25\n\n0.4 0.6");
    let speed = |speed| Order::DesktopSpeed(None, speed);
    assert_eq!(t.orders(), [speed(0.4), speed(0.6)]);
    hears(&mut t, 0.6);

    // Not with a mouse whose page does not have it.
    let back = Order::DesktopSpeedBack(None, 0.25);
    t.core.give_back(FIRST).unwrap();
    assert!(!t.orders().contains(&back));
    t.core.give_back(second).unwrap();
    assert_eq!(note(&t), "0.25\nput it back\n0.4 0.6");
    assert!(t.orders().contains(&back));
    hears(&mut t, 0.25);
    assert_eq!(note(&t), "");
    assert_eq!(speeds(&t), own);

    // KDE knows nothing of all that.
    t.core.set_desktop_speed(second, 4).unwrap();
    t.core.speed_is_kept_by(SpeedKeeper::Kde);
    assert_eq!(speeds(&t), [(None, None); 3]);
    assert_eq!(is_changed(&t), ChangedSpeed::OfSome);
    t.core.speed_is_kept_by(SpeedKeeper::Gnome);
    hears(&mut t, 0.4);
    assert_eq!(speeds(&t), now(4));
}

/// It would stay for every other mouse, and nobody could take it back.
#[test]
fn the_speed_of_all_mice_goes_back_without_a_mouse() {
    let back = Order::DesktopSpeedBack(None, 0.25);
    let changed = || {
        let mut t = Test::new();
        let mut plain = seen("1");
        plain.mouse.capabilities.buttons = Some(Buttons {
            path: Path::Generic,
            remappable: vec![ButtonId::Linux(BTN_SIDE)],
        });
        t.core.seen(vec![plain]);
        t.core.speed_is_kept_by(SpeedKeeper::Gnome);
        t.core.desktop_speed(None, Some(0.25));
        t.core.set_desktop_speed(FIRST, 4).unwrap();
        t.orders();
        t.core.desktop_speed(None, Some(0.4));
        t.core.seen(vec![]);
        t.orders();
        t
    };
    let mut t = changed();
    assert_eq!(t.core.state().changed_speed, ChangedSpeed::OfAll);
    t.core.give_back_all().unwrap();
    assert_eq!(t.orders(), std::slice::from_ref(&back));
    // It was refused. That is on no page of a mouse.
    t.core.desktop_speed(None, Some(0.4));
    assert_eq!(t.orders(), []);
    let state = t.core.state();
    assert_eq!(state.changed_speed, ChangedSpeed::OfAll);
    assert_eq!(state.troubles[0].fix, Some(Fix::LookAgain));
    t.core.fix(Fix::LookAgain).unwrap();
    assert!(t.orders().contains(&back));
    t.core.desktop_speed(None, Some(0.25));
    let state = t.core.state();
    assert_eq!(state.changed_speed, ChangedSpeed::None);
    assert_eq!(state.troubles, []);

    // The desktop was not there, and comes to another service.
    let mut t = changed();
    t.core.no_desktop_speed(Some("It has gone.".into()));
    t.core.give_back_all().unwrap();
    assert_eq!(t.orders(), []);
    let mut t = Test::on(t.dir);
    t.core.speed_is_kept_by(SpeedKeeper::Gnome);
    t.core.desktop_speed(None, Some(0.4));
    assert_eq!(t.orders(), [back]);
}

/// Also of one that is not there.
#[test]
fn giving_all_back_owes_the_speed_of_every_mouse() {
    let mut t = Test::in_use();
    t.core.desktop_speed(Some(FIRST), Some(0.25));
    t.core.set_desktop_speed(FIRST, 4).unwrap();
    let speeds = t.dir.0.join("state/speeds");
    fs::write(speeds.join("usb-1111-2222"), "-0.5\n").unwrap();
    let mut t = Test::on(t.dir);
    t.core.seen(vec![seen("1")]);
    t.core.desktop_speed(Some(FIRST), Some(0.4));
    assert_eq!(t.core.state().changed_speed, ChangedSpeed::OfSome);
    t.orders();
    t.core.give_back_all().unwrap();
    let note = |model: &str| fs::read_to_string(speeds.join(model)).unwrap();
    assert_eq!(note("usb-1111-2222"), "-0.5\nput it back");
    assert_eq!(note(MODEL), "0.25\nput it back\n0.4");
    let config = Order::Send(FIRST, Command::Config(None));
    assert_eq!(
        t.orders(),
        [Order::DesktopSpeedBack(Some(FIRST), 0.25), config]
    );
    t.core.desktop_speed(Some(FIRST), Some(0.25));
    assert_eq!(t.core.state().changed_speed, ChangedSpeed::None);
}

/// Whoever uses two of them has a speed in each, and "Reset all mice" is for all.
#[test]
fn each_desktop_has_a_folder_of_its_own() {
    let folders = ["speeds", "speeds-gnome", "speeds-cinnamon", "speeds-mate"];
    let mut plain = seen("1");
    plain.mouse.capabilities.buttons = Some(Buttons {
        path: Path::Generic,
        remappable: vec![],
    });
    let mut t = Test::new();
    t.core.seen(vec![plain]);
    for (keeper, folder) in SpeedKeeper::ALL.into_iter().zip(folders) {
        t.core.speed_is_kept_by(keeper);
        let whose = (!keeper.is_for_all()).then_some(FIRST);
        t.core.desktop_speed(whose, Some(0.25));
        assert_eq!(t.mouse().speed.desktop_before, None, "{keeper:?}");
        t.core.set_desktop_speed(FIRST, 4).unwrap();
        assert!(t.dir.0.join("state").join(folder).exists());
    }
    t.core.no_desktop_speed(Some("It has gone.".into()));
    t.core.give_back_all().unwrap();
    for folder in folders {
        let mut notes = fs::read_dir(t.dir.0.join("state").join(folder)).unwrap();
        let note = fs::read_to_string(notes.next().unwrap().unwrap().path()).unwrap();
        assert!(
            notes.next().is_none() && note.contains("put it back"),
            "{folder}: {note}"
        );
    }
}

/// What could not be noted is not known either: the second click must not go through without a note.
#[test]
fn a_speed_that_cannot_be_noted_is_not_changed_by_a_second_click() {
    let mut t = Test::in_use();
    let speeds = t.dir.0.join("state/speeds");
    fs::write(&speeds, "in the way").unwrap();
    t.core.desktop_speed(Some(FIRST), Some(0.0));
    for _ in 0..2 {
        assert!(t.core.set_desktop_speed(FIRST, 4).is_err());
        assert_eq!(t.mouse().speed.desktop_before, None);
    }
    assert_eq!(t.orders(), []);
    fs::remove_file(&speeds).unwrap();
    t.core.set_desktop_speed(FIRST, 4).unwrap();
    assert_eq!(fs::read_to_string(speeds.join(MODEL)).unwrap(), "0\n\n0.4");
    assert_eq!(t.orders(), [Order::DesktopSpeed(Some(FIRST), 0.4)]);
}
