//! Touchpads: what the contract does not say, against made-up desktops. The main rule, that nothing
//! can switch one off, is checked by the made-up desktops themselves, at the end of every test.
use crate::common::*;
use crate::contract::{Desk, Laptop, TOUCHPAD, found};
use crate::shell::{Service, until, when};
use ratonera_daemon::core::Core;
use ratonera_daemon::desktop;
use ratonera_daemon::orders::Order;
use ratonera_daemon::orders::touchpad::{
    self, Ask, Change, Clicks, Found, Keeper, Outcome, Reading, Said, Setting, Value,
};
use ratonera_daemon::store::Store;
use ratonera_fakes::PrivateBus;
use ratonera_fakes::desktop::{KWin, Kind, Program, Touchpad};
use ratonera_fakes::gnome::Gnome;
use ratonera_ipc::contract::{TouchpadWorld, World};
use ratonera_ipc::*;
use ratonera_model::clock::FakeClock;
use ratonera_model::ipc::TouchpadKey;
use std::fs;
use std::sync::{Arc, mpsc};
use std::time::Instant;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

const NOTHING: TouchpadSettings = TouchpadSettings {
    speed: None,
    natural_scroll: None,
    scroll_speed: None,
    tap_to_click: None,
    ignore_while_typing: None,
    two_finger_right_click: None,
};

fn speed(speed: i8) -> TouchpadSettings {
    TouchpadSettings {
        speed: Some(speed),
        ..NOTHING
    }
}

fn number(value: f64) -> Value {
    Value::Number(value)
}

/// Any order of clicks, of changes by the person in the desktop, and of a desktop that does not take
/// them. In the end "as it was before Ratonera" is what the person chose last, everywhere.
fn anything_can_happen(new: fn() -> Laptop, offered: &[Setting]) {
    for seed in 1..6 {
        let mut dice = Dice(seed);
        let laptop = new();
        let window = World::connect(&laptop, Box::new(|_| {}));
        let key = window.state().unwrap().touchpads[0].key;
        let mut chosen: Vec<_> = offered.iter().map(|s| (*s, laptop.has(*s))).collect();
        let mut is_on = true;
        for _ in 0..60 {
            let (setting, choice) = &mut chosen[dice.roll(offered.len() as u32) as usize];
            match dice.roll(12) {
                0..=2 => {
                    let mine = match setting {
                        Setting::Speed => number(f64::from(dice.roll(81)) / 40.0 - 1.0),
                        Setting::ScrollSpeed => number(f64::from(dice.roll(50)) / 4.0),
                        _ => match laptop.has(*setting) {
                            Value::Clicks(_) => {
                                // MATE has only the first two.
                                let ways = if matches!(laptop.desk, Desk::Mate(_)) {
                                    2
                                } else {
                                    4
                                };
                                Value::Clicks(CLICKS[dice.roll(ways) as usize])
                            }
                            _ => Value::Switch(dice.roll(2) == 1),
                        },
                    };
                    // Nobody could tell that it was chosen once more.
                    if !laptop.has(*setting).is(mine) {
                        laptop.person(*setting, mine);
                        *choice = mine;
                    }
                }
                3 => {
                    is_on = dice.roll(2) == 1;
                    laptop.switch_touchpad(key, is_on);
                }
                4 => {
                    window.fix(Fix::TouchpadOn(key)).unwrap();
                    is_on = true;
                }
                5 => {
                    laptop.takes_changes(key, false);
                    window
                        .set_touchpad(key, speed(dice.roll(21) as i8 - 10))
                        .unwrap();
                    laptop.takes_changes(key, true);
                }
                8 => {
                    // It is made after all, when nobody waits for it any more.
                    let Some(gnome) = laptop.desk.gnome() else {
                        continue;
                    };
                    gnome.is_slow(true);
                    let speed = speed(dice.roll(21) as i8 - 10);
                    window.set_touchpad(key, speed).unwrap();
                    gnome.is_slow(false);
                    if dice.roll(2) == 0 {
                        window.look_at_desktop().unwrap();
                    }
                    gnome.arrives();
                }
                6 => window.look_at_desktop().unwrap(),
                7 => {
                    let before = window.state().unwrap().touchpads[0].before;
                    window.set_touchpad(key, before).unwrap();
                }
                _ => {
                    let on = |yes: u32| (yes < 2).then_some(yes == 1);
                    let wanted = TouchpadSettings {
                        speed: dice.roll(2).eq(&0).then(|| dice.roll(21) as i8 - 10),
                        natural_scroll: on(dice.roll(4)),
                        scroll_speed: (offered.contains(&Setting::ScrollSpeed)
                            && dice.roll(2) == 0)
                            .then(|| dice.roll(15) as u8),
                        tap_to_click: on(dice.roll(4)),
                        ignore_while_typing: on(dice.roll(4)),
                        two_finger_right_click: on(dice.roll(4)),
                    };
                    window.set_touchpad(key, wanted).unwrap();
                }
            }
            assert_eq!(
                laptop.is_touchpad_on(key),
                is_on,
                "nobody else decides this"
            );
        }
        window.look_at_desktop().unwrap();
        let before = window.state().unwrap().touchpads[0].before;
        window.set_touchpad(key, before).unwrap();
        let state = window.state().unwrap().touchpads.remove(0);
        assert_eq!((state.before, state.is_on), (NOTHING, is_on));
        for (setting, choice) in chosen {
            let has = laptop.has(setting);
            assert!(
                has.is(choice),
                "{seed}: {setting:?} is {has:?}, not {choice:?}"
            );
        }
        let notes = laptop.world.dir().join("state/touchpads.toml");
        assert!(!notes.exists(), "{seed}: nothing is owed");
    }
}

const CLICKS: [Clicks; 4] = [
    Clicks::Areas,
    Clicks::Fingers,
    Clicks::Default,
    Clicks::None,
];

const ON_GNOME: [Setting; 5] = [
    Setting::Speed,
    Setting::NaturalScroll,
    Setting::TapToClick,
    Setting::IgnoreWhileTyping,
    Setting::TwoFingerRightClick,
];

#[test]
fn anything_can_happen_on_kde() {
    let [a, b, c, d, e] = ON_GNOME;
    anything_can_happen(Laptop::kde, &[a, b, c, d, e, Setting::ScrollSpeed]);
}

#[test]
fn anything_can_happen_on_gnome() {
    anything_can_happen(Laptop::gnome, &ON_GNOME);
}

#[test]
fn anything_can_happen_on_mate() {
    anything_can_happen(Laptop::mate, &ON_GNOME);
}

/// The window shows steps, and KDE can have anything in between.
#[test]
fn values_between_the_steps() {
    let laptop = Laptop::kde();
    let window = World::connect(&laptop, Box::new(|_| {}));
    let key = window.state().unwrap().touchpads[0].key;
    for (setting, exact, place) in [
        (Setting::ScrollSpeed, 1.2, 4),
        (Setting::ScrollSpeed, 0.0, 0),
        (Setting::ScrollSpeed, -1.0, 0),
        (Setting::ScrollSpeed, 99.0, 14),
        (Setting::Speed, 0.25, 3),
        (Setting::Speed, -0.99, -10),
    ] {
        laptop.person(setting, number(exact));
        window.look_at_desktop().unwrap();
        let shown = window.state().unwrap().touchpads.remove(0);
        let to = |place: i8| match setting {
            Setting::Speed => speed(place),
            _ => TouchpadSettings {
                scroll_speed: Some(place as u8),
                ..NOTHING
            },
        };
        let has = match setting {
            Setting::Speed => shown.now.speed,
            _ => shown.now.scroll_speed.map(|p| p as i8),
        };
        assert_eq!(has, Some(place), "{exact}");
        // What is shown already is no reason to change anything.
        window.set_touchpad(key, to(place)).unwrap();
        assert_eq!(laptop.has(setting), number(exact));
        window.set_touchpad(key, to(5)).unwrap();
        assert_ne!(laptop.has(setting), number(exact));
        let before = window.state().unwrap().touchpads[0].before;
        assert_eq!(before, to(place));
        window.set_touchpad(key, before).unwrap();
        assert_eq!(laptop.has(setting), number(exact));
    }
}

/// GNOME has two more ways than the switch of the window shows.
#[test]
fn a_way_to_click_that_is_no_switch() {
    let laptop = Laptop::gnome();
    let window = World::connect(&laptop, Box::new(|_| {}));
    let key = window.state().unwrap().touchpads[0].key;
    let two_fingers = |on| TouchpadSettings {
        two_finger_right_click: Some(on),
        ..NOTHING
    };
    let setting = Setting::TwoFingerRightClick;
    for theirs in [Clicks::Default, Clicks::None, Clicks::Areas] {
        laptop.person(setting, Value::Clicks(theirs));
        window.look_at_desktop().unwrap();
        let shown = window.state().unwrap().touchpads.remove(0);
        assert_eq!(shown.now.two_finger_right_click, Some(false));
        window.set_touchpad(key, two_fingers(true)).unwrap();
        assert_eq!(laptop.has(setting), Value::Clicks(Clicks::Fingers));
        let before = window.state().unwrap().touchpads[0].before;
        assert_eq!(before, two_fingers(false));
        window.set_touchpad(key, before).unwrap();
        assert_eq!(laptop.has(setting), Value::Clicks(theirs));
    }
}

/// Nobody has looked since. To put back what was before would undo what the person did.
#[test]
fn putting_back_leaves_what_the_person_changed_since() {
    for laptop in [Laptop::kde(), Laptop::gnome(), Laptop::mate()] {
        let window = World::connect(&laptop, Box::new(|_| {}));
        let key = window.state().unwrap().touchpads[0].key;
        window.set_touchpad(key, speed(3)).unwrap();
        laptop.person(Setting::Speed, number(-0.4));
        let before = window.state().unwrap().touchpads[0].before;
        window.set_touchpad(key, before).unwrap();
        assert_eq!(laptop.has(Setting::Speed), number(-0.4));
        let now = window.state().unwrap().touchpads.remove(0);
        assert_eq!(
            (now.now.speed, now.before, now.not_taken),
            (Some(-4), NOTHING, false)
        );
    }
}

/// `core` alone. The desktop is this test.
struct Alone {
    core: Core,
    dir: Dir,
}

const KEY: TouchpadKey = TouchpadKey(1);

fn reading(speed: f64) -> Reading {
    Reading {
        id: Some(found(TOUCHPAD, &Touchpad::default()).model),
        which: WhichTouchpad::BuiltIn,
        is_on: true,
        off_with_mouse: false,
        values: [
            (Setting::Speed, number(speed)),
            (Setting::TapToClick, Value::Switch(true)),
        ]
        .into(),
    }
}

impl Alone {
    fn new(speed: f64) -> Self {
        let mut alone = Self::on(Dir::new());
        alone.read(speed);
        alone
    }

    fn on(dir: Dir) -> Self {
        let store = Store::new(&dir.0.join("config"), &dir.0.join("state"));
        let mut core = Core::new(Arc::new(FakeClock::default()), store);
        core.touchpads(vec![found(TOUCHPAD, &Touchpad::default())]);
        let mut alone = Alone { core, dir };
        assert!(matches!(alone.asks()[..], [Ask::Found(_)]));
        alone
    }

    fn asks(&mut self) -> Vec<Ask> {
        let orders = self.core.take_orders().into_iter();
        let ask = |order| match order {
            Order::Touchpad(ask) => ask,
            other => panic!("{other:?}"),
        };
        orders.map(ask).collect()
    }

    /// The only change that was ordered.
    fn change(&mut self) -> Change {
        let mut asks = self.asks();
        assert_eq!(asks.len(), 1, "{asks:?}");
        match asks.remove(0) {
            Ask::Change(change) => change,
            other => panic!("{other:?}"),
        }
    }

    fn read(&mut self, speed: f64) {
        let said = Said::Read(Keeper::Kde, vec![reading(speed)]);
        self.core.touchpad_said(said);
    }

    fn answer(&mut self, change: Change, outcome: Outcome) {
        self.core.touchpad_said(Said::Changed(change, outcome));
    }

    /// Now and before.
    fn speeds(&self) -> (Option<i8>, Option<i8>) {
        let touchpad = self.core.state().touchpads.remove(0);
        (touchpad.now.speed, touchpad.before.speed)
    }

    fn not_taken(&self) -> bool {
        self.core.state().touchpads[0].not_taken
    }

    /// It is killed at this moment, and starts again.
    fn killed(self) -> Self {
        Self::on(self.dir)
    }
}

#[test]
fn quick_clicks_become_one_change() {
    let mut alone = Alone::new(0.0);
    for step in 1..=5 {
        alone.core.set_touchpad(KEY, speed(step)).unwrap();
        assert_eq!(alone.speeds(), (Some(step), Some(0)));
    }
    let first = alone.change();
    assert_eq!((first.from, first.to), (number(0.0), number(0.1)));
    // A look that was under way says what was true before.
    alone.read(0.0);
    assert_eq!(alone.speeds(), (Some(5), Some(0)));
    alone.answer(first, Outcome::Done);
    let last = alone.change();
    assert_eq!((last.from, last.to), (number(0.1), number(0.5)));
    alone.answer(last, Outcome::Done);
    assert!(alone.asks().is_empty());
    assert_eq!(alone.speeds(), (Some(5), Some(0)));

    // Back before the first of them has arrived.
    alone.core.set_touchpad(KEY, speed(7)).unwrap();
    let there = alone.change();
    alone.core.set_touchpad(KEY, speed(0)).unwrap();
    assert_eq!(alone.speeds(), (Some(0), None));
    alone.answer(there, Outcome::Done);
    let back = alone.change();
    assert!(back.is_back && back.to == number(0.0));
    alone.answer(back, Outcome::Done);
    assert!(!alone.dir.0.join("state/touchpads.toml").exists());
}

/// Whatever the desktop has then, what was before is still known.
#[test]
fn killed_between_the_note_and_the_change() {
    // The first change, and it was not made.
    let mut alone = Alone::new(0.25);
    alone.core.set_touchpad(KEY, speed(5)).unwrap();
    let mut alone = alone.killed();
    alone.read(0.25);
    assert_eq!(alone.speeds(), (Some(3), None));

    // The first one was made, and nobody heard of it. The second was not.
    alone.core.set_touchpad(KEY, speed(5)).unwrap();
    let mut alone = alone.killed();
    alone.read(0.5);
    assert_eq!(alone.speeds(), (Some(5), Some(3)));
    alone.core.set_touchpad(KEY, speed(6)).unwrap();
    let mut alone = alone.killed();
    alone.read(0.5);
    assert_eq!(alone.speeds(), (Some(5), Some(3)));
    alone.core.set_touchpad(KEY, speed(6)).unwrap();
    let mut alone = alone.killed();
    alone.read(0.6);
    assert_eq!(alone.speeds(), (Some(6), Some(3)));

    // While it was being put back.
    alone.core.set_touchpad(KEY, speed(3)).unwrap();
    assert_eq!(alone.change().to, number(0.25));
    let mut alone = alone.killed();
    alone.read(0.6);
    assert_eq!(alone.speeds(), (Some(6), Some(3)));

    // The person changed it while no service ran.
    let mut alone = alone.killed();
    alone.read(-0.8);
    assert_eq!(alone.speeds(), (Some(-8), None));
    assert!(!alone.dir.0.join("state/touchpads.toml").exists());
}

#[test]
fn nothing_is_changed_without_a_note() {
    let mut alone = Alone::new(0.0);
    // Stands for a disk that takes nothing.
    fs::create_dir_all(&alone.dir.0).unwrap();
    fs::write(alone.dir.0.join("state"), "").unwrap();
    let before = alone.core.state();
    let wanted = TouchpadSettings {
        tap_to_click: Some(false),
        ..speed(5)
    };
    let refused = alone.core.set_touchpad(KEY, wanted);
    assert!(matches!(refused, Err(Error::Failed(why)) if why.contains("not changed")));
    assert_eq!((alone.core.state(), alone.asks()), (before, vec![]));
    fs::remove_file(alone.dir.0.join("state")).unwrap();
    alone.core.set_touchpad(KEY, wanted).unwrap();
    assert_eq!(alone.asks().len(), 2);
}

#[test]
fn notes_that_nobody_can_read() {
    let dir = Dir::new();
    let state = dir.0.join("state");
    let file = state.join("touchpads.toml");
    fs::create_dir_all(&state).unwrap();
    // A newer version may still need them.
    let mut alone = Alone::on(dir);
    let unknown = "version = 2\n\n[[notes]]\ndesktop = \"Haiku\"\nsetting = \"middle_click\"\n";
    for newer in ["version = 2\n", unknown] {
        fs::write(&file, newer).unwrap();
        alone = alone.killed();
        alone.read(0.0);
        let refused = alone.core.set_touchpad(KEY, speed(5));
        assert!(matches!(refused, Err(Error::Failed(why)) if why.contains("newer")));
        assert!(alone.asks().is_empty());
        assert_eq!(fs::read_to_string(&file).unwrap(), newer);
        assert_eq!(fs::read_dir(&state).unwrap().count(), 1);
    }
    // Half of a file helps nobody, but it is kept.
    fs::write(&file, "version = 1\n[[notes").unwrap();
    let mut alone = alone.killed();
    alone.read(0.0);
    alone.core.set_touchpad(KEY, speed(5)).unwrap();
    assert_eq!(fs::read_dir(&state).unwrap().count(), 2);
}

#[test]
fn a_desktop_that_goes_away_in_the_middle() {
    let mut alone = Alone::new(0.0);
    alone.core.set_touchpad(KEY, speed(5)).unwrap();
    let change = alone.change();
    alone.answer(change, Outcome::Unknown);
    assert_eq!((alone.speeds(), alone.not_taken()), ((Some(0), None), true));
    assert_eq!(alone.asks(), [Ask::Look]);
    alone.core.touchpad_said(Said::Nobody);
    // The page stays, and nothing can be changed.
    assert_eq!(alone.core.state().no_touchpads, None);
    let refused = alone.core.set_touchpad(KEY, speed(2));
    assert!(matches!(refused, Err(Error::Refused(_))));
    assert_eq!(alone.speeds(), (Some(0), None));
    // The next one that wants something finds out whether it is back.
    assert_eq!(alone.asks(), [Ask::Look]);
    // It had taken the change after all.
    alone.read(0.5);
    assert_eq!(alone.speeds(), (Some(5), Some(0)));
    alone.core.set_touchpad(KEY, speed(0)).unwrap();
}

/// Nobody heard what became of a change. Until then what was before is not forgotten, whatever the
/// desktop has.
#[test]
fn a_change_that_comes_later() {
    let mut alone = Alone::new(0.25);
    let unknown = |alone: &mut Alone, to| {
        alone.core.set_touchpad(KEY, speed(to)).unwrap();
        let change = alone.change();
        alone.answer(change, Outcome::Unknown);
        assert_eq!(alone.asks(), [Ask::Look]);
    };
    unknown(&mut alone, 5);
    alone.read(0.25);
    assert_eq!(alone.speeds(), (Some(3), None));
    unknown(&mut alone, 7);
    alone.read(0.5);
    assert_eq!(alone.speeds(), (Some(5), Some(3)));
    alone.read(0.7);
    assert_eq!(alone.speeds(), (Some(7), Some(3)));
    // The person was quicker than ours.
    unknown(&mut alone, 6);
    alone.read(-0.4);
    assert_eq!(alone.speeds(), (Some(-4), None));
    alone.read(0.6);
    assert_eq!(alone.speeds(), (Some(6), Some(-4)));
    // One that is answered comes after all others. From then on everything else is the person's.
    alone.core.set_touchpad(KEY, speed(1)).unwrap();
    let change = alone.change();
    alone.answer(change, Outcome::Done);
    alone.read(0.6);
    assert_eq!(alone.speeds(), (Some(6), None));
}

/// It meets our own change, of which nobody had heard.
#[test]
fn our_own_change_is_not_the_persons() {
    let mut alone = Alone::new(0.0);
    alone.core.set_touchpad(KEY, speed(5)).unwrap();
    let change = alone.change();
    alone.answer(change, Outcome::Unknown);
    alone.asks();
    // KWin answers, and does not have it now.
    alone.core.touchpad_said(Said::Read(Keeper::Kde, vec![]));
    alone.core.set_touchpad(KEY, speed(2)).unwrap();
    let change = alone.change();
    alone.answer(change, Outcome::Was(number(0.5)));
    assert_eq!(alone.speeds(), (Some(2), Some(0)));
    let again = alone.change();
    assert_eq!((again.from, again.to), (number(0.5), number(0.2)));
    alone.answer(again, Outcome::Done);
    assert_eq!(alone.speeds(), (Some(2), Some(0)));

    // The same when it is what we want anyway.
    alone.core.set_touchpad(KEY, speed(5)).unwrap();
    let change = alone.change();
    alone.answer(change, Outcome::Unknown);
    alone.asks();
    alone.read(0.2);
    alone.core.set_touchpad(KEY, speed(5)).unwrap();
    let change = alone.change();
    alone.answer(change, Outcome::Was(number(0.5)));
    assert!(alone.asks().is_empty());
    assert_eq!(alone.speeds(), (Some(5), Some(0)));
}

/// What was only on the way is forgotten on disk too.
#[test]
fn a_new_start_knows_what_the_person_chose() {
    let mut alone = Alone::new(0.0);
    alone.core.set_touchpad(KEY, speed(1)).unwrap();
    alone.core.set_touchpad(KEY, speed(5)).unwrap();
    for _ in 0..2 {
        let change = alone.change();
        alone.answer(change, Outcome::Done);
    }
    assert_eq!(alone.speeds(), (Some(5), Some(0)));
    let mut alone = alone.killed();
    alone.read(0.1);
    assert_eq!(alone.speeds(), (Some(1), None));
}

/// Each time we come, somebody else was there.
#[test]
fn we_do_not_quarrel_with_another_program() {
    let mut alone = Alone::new(0.0);
    alone.core.set_touchpad(KEY, speed(5)).unwrap();
    let first = alone.change();
    alone.answer(first, Outcome::Was(number(-0.3)));
    assert_eq!(alone.speeds(), (Some(5), Some(-3)));
    let second = alone.change();
    assert_eq!((second.from, second.to), (number(-0.3), number(0.5)));
    alone.answer(second, Outcome::Was(number(-0.4)));
    assert!(alone.asks().is_empty());
    assert_eq!(
        (alone.speeds(), alone.not_taken()),
        ((Some(-4), None), true)
    );
}

#[test]
fn unplugged_and_plugged_in_again() {
    let mut alone = Alone::new(0.0);
    alone.core.set_touchpad(KEY, speed(5)).unwrap();
    let change = alone.change();
    alone.core.touchpads(vec![]);
    alone.answer(change, Outcome::Done);
    // The desktop has read it before it was gone.
    alone.read(0.5);
    let state = alone.core.state();
    assert_eq!((state.touchpads, state.no_touchpads), (vec![], None));
    assert!(matches!(
        alone.core.set_touchpad(KEY, speed(1)),
        Err(Error::NoSuchTouchpad)
    ));
    alone
        .core
        .touchpads(vec![found("event4", &Touchpad::default())]);
    // What was before is still known.
    alone.read(0.5);
    let state = alone.core.state();
    assert_eq!(state.touchpads[0].key, TouchpadKey(2));
    assert_eq!(alone.speeds(), (Some(5), Some(0)));
    // Another desktop takes over, and has no settings for it.
    alone.core.touchpad_said(Said::Read(Keeper::Gnome, vec![]));
    assert_eq!(alone.core.state().touchpads, []);
}

/// The task for touchpads against KWin.
struct Task {
    ask: UnboundedSender<Ask>,
    said: mpsc::Receiver<Said>,
    _us: Program,
}

impl Task {
    fn start(bus: &PrivateBus, path: String) -> Self {
        let us = Program::start(bus);
        let (ask, asked) = unbounded_channel();
        let (tell, said) = mpsc::channel();
        let tell = move |what| drop(tell.send(what));
        us.spawn(desktop::touchpad::run(us.bus.clone(), path, asked, tell));
        Task { ask, said, _us: us }
    }

    fn ask(&self, ask: Ask) -> Said {
        self.ask.send(ask).unwrap();
        self.said()
    }

    fn said(&self) -> Said {
        self.said.recv_timeout(4 * S).expect("no answer")
    }

    fn readings(&self, ask: Ask) -> Vec<Reading> {
        match self.ask(ask) {
            Said::Read(_, readings) => readings,
            other => panic!("{other:?}"),
        }
    }
}

fn to(touchpad: &Found, from: f64, to: f64) -> Change {
    Change {
        id: Some(touchpad.model.clone()),
        setting: Setting::Speed,
        from: number(from),
        to: number(to),
        is_back: false,
    }
}

#[test]
fn only_the_right_touchpad_is_changed() {
    let bus = PrivateBus::start();
    let kwin = KWin::start(&bus, Kind::Works);
    let mine = Touchpad::default();
    let external = Touchpad {
        name: "Another one".into(),
        is_built_in: false,
        fingers: 0,
        ignore_while_typing: None,
        // As those of Apple: always with two fingers.
        two_finger_right_click: Some(true),
        has_click_areas: false,
        ..Touchpad::default()
    };
    // Two that are equal, and one that differs only by its name, as the mouse inside a touchpad.
    kwin.plug_touchpad("event4", mine.clone());
    kwin.plug_touchpad("event5", mine.clone());
    kwin.plug_touchpad("event6", external.clone());
    let there = vec![
        found("event4", &mine),
        found("event5", &mine),
        found("event6", &external),
    ];
    let task = Task::start(&bus, String::new());
    let readings = task.readings(Ask::Found(there.clone()));
    let [built_in, other] = &readings[..] else {
        panic!("{readings:?}")
    };
    assert_eq!(built_in.which, WhichTouchpad::BuiltIn);
    assert!(built_in.off_with_mouse && built_in.values.len() == 6);
    // An external one cannot be off with a mouse, whatever KWin has for it.
    assert_eq!(other.which, WhichTouchpad::External);
    let offered: Vec<_> = other.values.keys().copied().collect();
    let expected = [Setting::Speed, Setting::NaturalScroll, Setting::ScrollSpeed];
    assert_eq!((offered, other.off_with_mouse), (expected.into(), false));

    let change = to(&there[0], 0.0, 0.4);
    let done = Said::Changed(change.clone(), Outcome::Done);
    assert_eq!(task.ask(Ask::Change(change)), done);
    let speeds = || ["event4", "event5", "event6"].map(|n| kwin.touchpad(n, |_| {}).speed);
    assert_eq!(speeds(), [0.4, 0.4, 0.0]);

    // Another device has the number of one of them before Linux has told us.
    kwin.touchpad("event5", |t| *t = external.clone());
    let change = to(&there[0], 0.4, 0.6);
    let done = Said::Changed(change.clone(), Outcome::Done);
    assert_eq!(task.ask(Ask::Change(change)), done);
    assert_eq!(speeds(), [0.6, 0.0, 0.0]);

    // All are off, by the person. Only the one that is asked for is switched on.
    for event in ["event4", "event6"] {
        kwin.touchpad(event, |t| t.is_on = false);
    }
    let id = Some(external_model(&external));
    let said = task.ask(Ask::SwitchOn(id.clone()));
    assert_eq!(said, Said::SwitchedOn(id, Some(true)));
    let is_on = |event| kwin.touchpad(event, |_| {}).is_on;
    assert!(!is_on("event4") && is_on("event6"));
}

fn external_model(touchpad: &Touchpad) -> touchpad::Model {
    found("", touchpad).model
}

/// They can differ until KWin has loaded both again.
#[test]
fn two_equal_touchpads_that_differ() {
    let bus = PrivateBus::start();
    let kwin = KWin::start(&bus, Kind::Works);
    let mine = Touchpad::default();
    kwin.plug_touchpad("event4", mine.clone());
    kwin.plug_touchpad("event5", mine.clone());
    kwin.touchpad("event5", |t| (t.is_on, t.speed) = (false, -0.7));
    let there = ["event4", "event5"].map(|event| found(event, &mine));
    let task = Task::start(&bus, String::new());
    let readings = task.readings(Ask::Found(there.to_vec()));
    assert_eq!(readings.len(), 1);
    assert!(!readings[0].is_on, "one of them is off");
    let id = Some(there[0].model.clone());
    let said = task.ask(Ask::SwitchOn(id.clone()));
    assert_eq!(said, Said::SwitchedOn(id, Some(true)));
    assert_eq!(kwin.writes(), ["enabled true"], "only the one that was off");
    assert!(kwin.touchpad("event5", |_| {}).is_on);
    // The second follows the first.
    let change = to(&there[0], 0.0, 0.4);
    let done = Said::Changed(change.clone(), Outcome::Done);
    assert_eq!(task.ask(Ask::Change(change)), done);
    assert_eq!(kwin.touchpad("event5", |_| {}).speed, 0.4);
}

/// Nobody can say that it is off when nobody has answered.
#[test]
fn turned_on_while_the_desktop_does_not_answer() {
    let laptop = Laptop::kde();
    let Desk::Kde(kwin) = &laptop.desk else {
        unreachable!()
    };
    let window = World::connect(&laptop, Box::new(|_| {}));
    let key = window.state().unwrap().touchpads[0].key;
    kwin.has_touchpad(TOUCHPAD, false);
    window.fix(Fix::TouchpadOn(key)).unwrap();
    let state = window.state().unwrap().touchpads.remove(0);
    assert_eq!((state.is_on, state.not_taken), (true, true));
}

/// KWin restarts, and has no devices while another person is at the computer.
#[test]
fn kwin_without_devices_for_a_while() {
    let bus = PrivateBus::start();
    let kwin = KWin::start(&bus, Kind::Works);
    let mine = Touchpad::default();
    kwin.plug_touchpad(TOUCHPAD, mine.clone());
    let touchpad = found(TOUCHPAD, &mine);
    let task = Task::start(&bus, String::new());
    assert_eq!(task.readings(Ask::Found(vec![touchpad.clone()])).len(), 1);

    kwin.has_touchpad(TOUCHPAD, false);
    assert_eq!(task.readings(Ask::Look), []);
    let change = to(&touchpad, 0.0, 0.4);
    let said = task.ask(Ask::Change(change.clone()));
    assert_eq!(said, Said::Changed(change, Outcome::Unknown));
    kwin.has_touchpad(TOUCHPAD, true);
    assert!(matches!(task.said(), Said::Read(_, all) if all.len() == 1));

    let kwin = kwin.restarts(&bus);
    assert_eq!(task.said(), Said::Nobody);
    assert!(matches!(task.said(), Said::Read(_, all) if all.len() == 1));
    assert_eq!(kwin.writes(), [""; 0]);
}

#[test]
fn gnome_says_when_something_changes() {
    let bus = PrivateBus::start();
    let gnome = Gnome::start(&bus);
    let task = Task::start(&bus, gnome.path());
    let there = vec![found(TOUCHPAD, &Touchpad::default())];
    assert_eq!(task.readings(Ask::Found(there)).len(), 1);
    let ours = "/org/gnome/desktop/peripherals/touchpad/speed";
    // Another setting starts no program.
    gnome.tells("/org/gnome/desktop/peripherals/mouse/speed");
    gnome.write("speed", "-0.5");
    gnome.tells(ours);
    let Said::Read(Keeper::Gnome, readings) = task.said() else {
        panic!("something else")
    };
    assert_eq!(readings[0].values[&Setting::Speed], number(-0.5));
    assert_eq!(gnome.calls(), ["list-recursively"; 2]);
    // Without a touchpad nobody cares any more.
    task.ask.send(Ask::Found(vec![])).unwrap();
    let on = Said::SwitchedOn(None, Some(true));
    // Only after this answer it is sure that it has heard of it.
    assert_eq!(task.ask(Ask::SwitchOn(None)), on);
    gnome.tells(ours);
    // Nothing is said before this answer.
    assert_eq!(task.ask(Ask::SwitchOn(None)), on);
    assert_eq!(gnome.calls(), ["list-recursively"; 4]);
}

/// Whoever drags the slider in GNOME's page changes the setting many times.
#[test]
fn many_signals_are_one_look() {
    let bus = PrivateBus::start();
    let gnome = Gnome::start(&bus);
    let task = Task::start(&bus, gnome.path());
    let there = vec![found(TOUCHPAD, &Touchpad::default())];
    assert_eq!(task.readings(Ask::Found(there)).len(), 1);
    gnome.while_it_waits(|| {
        for step in 1..=60 {
            gnome.write("speed", &format!("{:?}", f64::from(step) / 100.0));
            gnome.tells("/org/gnome/desktop/peripherals/touchpad/speed");
        }
    });
    let is_last = |said: &Said| {
        matches!(said, Said::Read(_, readings)
            if readings[0].values[&Setting::Speed].is(number(0.6)))
    };
    while !is_last(&task.said()) {}
    // This waits behind every look that is due.
    task.ask.send(Ask::SwitchOn(None)).unwrap();
    while !matches!(task.said(), Said::SwitchedOn(..)) {}
    // One for the first signal and one for the rest. On a busy computer they come in a few parts.
    let programs = gnome.calls().len();
    assert!(programs <= 10, "{programs} programs");
}

/// Neither the program nor the service lives until the desktop has made the change.
#[test]
fn nobody_hears_what_became_of_it() {
    let laptop = Laptop::gnome();
    let Desk::Gnome(gnome) = &laptop.desk else {
        unreachable!()
    };
    gnome.write("speed", "0.25");
    let window = World::connect(&laptop, Box::new(|_| {}));
    window.look_at_desktop().unwrap();
    let key = window.state().unwrap().touchpads[0].key;
    let speeds = || {
        window.look_at_desktop().unwrap();
        let state = window.state().unwrap().touchpads.remove(0);
        (state.now.speed, state.before.speed)
    };
    gnome.is_slow(true);
    window.set_touchpad(key, speed(8)).unwrap();
    assert_eq!(speeds(), (Some(3), None));
    assert!(window.state().unwrap().touchpads[0].not_taken);
    gnome.arrives();
    assert_eq!(speeds(), (Some(8), Some(3)));
    // Whatever happens while it is put back, the desktop never has a third value.
    window.set_touchpad(key, speed(3)).unwrap();
    assert_eq!(gnome.read("speed"), "0.8");
    assert_eq!(speeds(), (Some(8), Some(3)));
    gnome.arrives();
    assert_eq!(
        (gnome.read("speed").as_str(), speeds()),
        ("0.25", (Some(3), None))
    );
}

/// Budgie has the name of GNOME's shell too, and takes its own right after it.
#[test]
fn budgie_is_not_gnome() {
    for is_first in [true, false] {
        let bus = PrivateBus::start();
        let gnome = Gnome::start(&bus);
        let budgie = || Program::start(&bus).has_the_name("org.budgie_desktop.BudgieWM");
        let already = is_first.then(budgie);
        let task = Task::start(&bus, gnome.path());
        let said = task.ask(Ask::Found(there()));
        assert_eq!(matches!(said, Said::Read(..)), !is_first);
        let _budgie = already.unwrap_or_else(|| {
            let budgie = budgie();
            assert_eq!(task.said(), Said::AnotherDesktop);
            budgie
        });
        assert_eq!(task.ask(Ask::Look), Said::AnotherDesktop);
        let mut core = Alone::new(0.0).core;
        core.touchpad_said(Said::AnotherDesktop);
        let state = core.state();
        assert_eq!(state.touchpads, []);
        assert_eq!(state.no_touchpads.as_deref(), Some(NOT_YET));
    }
}

/// Nobody can ask whether a value was chosen, so a default is not written down as if it were.
#[test]
fn a_default_stays_a_default() {
    let laptop = Laptop::gnome();
    let Desk::Gnome(gnome) = &laptop.desk else {
        unreachable!()
    };
    let window = World::connect(&laptop, Box::new(|_| {}));
    let key = window.state().unwrap().touchpads[0].key;
    let there_and_back = || {
        let calls = laptop.writes().len();
        window.set_touchpad(key, speed(5)).unwrap();
        let before = window.state().unwrap().touchpads[0].before;
        window.set_touchpad(key, before).unwrap();
        laptop.writes().split_off(calls)
    };
    assert_eq!(there_and_back(), ["speed 0.5", "speed"]);
    // The person's own is written at once: the default in between would be the only one left if we
    // ended there.
    gnome.write("speed", "0.25");
    window.look_at_desktop().unwrap();
    assert_eq!(there_and_back(), ["speed 0.5", "speed 0.25"]);
}

/// The same on MATE, whose numbers are others. "As delivered" is one that its slider does not have.
#[test]
fn a_default_of_mate_stays_a_default() {
    let laptop = Laptop::mate();
    let mate = laptop.desk.gnome().unwrap();
    let window = World::connect(&laptop, Box::new(|_| {}));
    let key = window.state().unwrap().touchpads[0].key;
    assert_eq!(mate.read("motion-acceleration"), "-1.0");
    let all = TouchpadSettings {
        speed: Some(5),
        natural_scroll: Some(true),
        tap_to_click: Some(true),
        ignore_while_typing: Some(true),
        two_finger_right_click: Some(true),
        ..NOTHING
    };
    window.set_touchpad(key, all).unwrap();
    let mut writes = laptop.writes();
    writes.sort();
    let wanted = [
        "disable-while-typing true",
        "motion-acceleration 7.75",
        "natural-scroll true",
        "tap-to-click true",
        "two-finger-click 3",
    ];
    assert_eq!(writes, wanted);
    let before = window.state().unwrap().touchpads[0].before;
    window.set_touchpad(key, before).unwrap();
    let mut back = laptop.writes().split_off(writes.len());
    back.sort();
    assert_eq!(back, wanted.map(|write| write.split_once(' ').unwrap().0));
    assert_eq!(mate.read("motion-acceleration"), "-1.0");
    // The person's own, between two of our steps.
    mate.write("motion-acceleration", "3.61");
    window.look_at_desktop().unwrap();
    window.set_touchpad(key, speed(5)).unwrap();
    let before = window.state().unwrap().touchpads[0].before;
    window.set_touchpad(key, before).unwrap();
    assert_eq!(mate.read("motion-acceleration"), "3.61");
}

/// With a button for three fingers, MATE leaves the right click at two whatever their own key says.
#[test]
fn a_setting_that_is_not_offered_any_more() {
    let laptop = Laptop::mate();
    let mate = laptop.desk.gnome().unwrap();
    let window = World::connect(&laptop, Box::new(|_| {}));
    let now = || {
        window.look_at_desktop().unwrap();
        window.state().unwrap().touchpads.remove(0)
    };
    let two_fingers = |on| TouchpadSettings {
        two_finger_right_click: Some(on),
        ..NOTHING
    };
    let key = now().key;
    window.set_touchpad(key, two_fingers(true)).unwrap();
    assert_eq!(now().before, two_fingers(false));
    mate.write("three-finger-click", "2");
    let without = now();
    assert_eq!(without.now.two_finger_right_click, None);
    assert_eq!((without.before, without.not_taken), (NOTHING, false));
    assert!(window.set_touchpad(key, two_fingers(false)).is_err());
    // What was there before is not forgotten.
    mate.write("three-finger-click", "0");
    let again = now();
    assert_eq!(again.now.two_finger_right_click, Some(true));
    assert_eq!(again.before, two_fingers(false));
    window.set_touchpad(key, again.before).unwrap();
    assert_eq!(mate.read("two-finger-click"), "0");
}

/// The programs that run for one click, with the look that dconf's signal brings.
#[test]
fn what_a_change_costs_on_gnome() {
    let bus = PrivateBus::start();
    let gnome = Gnome::start(&bus);
    gnome.write("speed", "0.25");
    let task = Task::start(&bus, gnome.path());
    task.readings(Ask::Found(there()));
    let (look, defaults) = ("list-recursively", "memory list-recursively");
    let costs = |from: f64, to: f64, is_back, programs: &[&str]| {
        let calls = gnome.calls().len();
        let change = Change {
            id: None,
            setting: Setting::Speed,
            from: number(from),
            to: number(to),
            is_back,
        };
        let done = Said::Changed(change.clone(), Outcome::Done);
        assert_eq!(task.ask(Ask::Change(change)), done);
        assert!(matches!(task.said(), Said::Read(..)));
        assert_eq!(gnome.calls().split_off(calls), programs);
    };
    costs(0.25, 0.5, false, &[look, "set speed 0.5", look, look]);
    let back = [look, defaults, "set speed 0.25", look, look];
    costs(0.5, 0.25, true, &back);
    costs(
        0.25,
        0.0,
        true,
        &[look, defaults, "reset speed", look, look, look],
    );
}

fn there() -> Vec<Found> {
    vec![found(TOUCHPAD, &Touchpad::default())]
}

const NOT_YET: &str = "Ratonera cannot change the touchpad on this desktop yet. The desktop's own \
    settings can.";

#[test]
fn desktops_that_cannot_do_it() {
    // None that we know.
    let (service, _sim) = Service::with(there(), |_, _| String::new());
    let client = service.client();
    let why = |s: &State| s.no_touchpads.as_deref() == Some(NOT_YET);
    assert_eq!(when(&client, "the reason", why).touchpads, []);
    assert!(matches!(
        client.fix(Fix::TouchpadSettings),
        Err(Error::Refused(_))
    ));
    // GNOME without its program.
    let mut gnome = None;
    let (service, _sim) = Service::with(there(), |bus, _| {
        gnome = Some(Gnome::start(bus));
        String::new()
    });
    when(&service.client(), "the reason", why);
    // KDE, which does not have this touchpad.
    let mut kwin = None;
    let (service, _sim) = Service::with(there(), |bus, _| {
        kwin = Some(KWin::start(bus, Kind::Works));
        String::new()
    });
    let client = service.client();
    when(&client, "the reason", why);
    // It gets it a moment after Linux.
    let kwin = kwin.unwrap();
    kwin.plug_touchpad(TOUCHPAD, Touchpad::default());
    let is_there = |s: &State| s.touchpads.len() == 1 && s.no_touchpads.is_none();
    when(&client, "the touchpad", is_there);
}

/// Neither KDE nor GNOME hears of us, and there is nothing on disk.
#[test]
fn without_a_touchpad_nobody_is_asked() {
    let (mut kwin, mut gnome) = (None, None);
    let (mut service, _sim) = Service::with(vec![], |bus, _| {
        let fake = KWin::start(bus, Kind::Works);
        // KWin has one that Linux does not have for us.
        fake.plug_touchpad(TOUCHPAD, Touchpad::default());
        kwin = Some(fake);
        let fake = gnome.insert(Gnome::start(bus));
        fake.path()
    });
    let client = service.client();
    when(&client, "KDE", |s| s.no_automatic_profiles.is_none());
    client.look_at_desktop().unwrap();
    client.fix(Fix::LookAgain).unwrap();
    let state = client.state().unwrap();
    assert_eq!((state.touchpads, state.no_touchpads), (vec![], None));
    service.quit();
    assert_eq!(kwin.unwrap().seat.lock().unwrap().looks, 0);
    assert_eq!(gnome.unwrap().calls(), [""; 0]);
    assert!(!service.dir.0.join("state/touchpads.toml").exists());
}

/// The whole service with its threads.
#[test]
fn the_service_on_kde() {
    let mut kwin = None;
    let (mut service, _sim) = Service::with(there(), |bus, _| {
        let fake = KWin::start(bus, Kind::Works);
        fake.plug_touchpad(TOUCHPAD, Touchpad::default());
        kwin = Some(fake);
        String::new()
    });
    let mut kwin = kwin.unwrap();
    let client = service.client();
    let state = when(&client, "the touchpad", |s| !s.touchpads.is_empty());
    let key = state.touchpads[0].key;
    for step in 1..=5 {
        client.set_touchpad(key, speed(step)).unwrap();
    }
    until("the change", || {
        kwin.touchpad(TOUCHPAD, |_| {}).speed == 0.5
    });

    // The page stays while KWin is away, and follows what it has afterwards.
    kwin.touchpad(TOUCHPAD, |t| t.natural_scroll = true);
    kwin = kwin.restarts(&service.bus);
    let is_new = |s: &State| s.touchpads[0].now.natural_scroll == Some(true);
    let state = when(&client, "KWin again", is_new);
    assert_eq!(
        (state.touchpads[0].key, state.touchpads[0].before),
        (key, speed(0))
    );

    // With its key, by somebody who has only a keyboard. KDE tells nobody.
    kwin.touchpad(TOUCHPAD, |t| t.is_on = false);
    client.fix(Fix::TouchpadOn(key)).unwrap();
    until("on again", || kwin.touchpad(TOUCHPAD, |_| {}).is_on);

    // It hangs. Nobody waits for it: neither the click nor the end.
    kwin.seat.lock().unwrap().hangs = true;
    let start = Instant::now();
    client.set_touchpad(key, speed(-5)).unwrap();
    assert_eq!(client.state().unwrap().touchpads[0].now.speed, Some(-5));
    service.quit();
    assert!(start.elapsed() < S, "{:?}", start.elapsed());
    kwin.seat.lock().unwrap().hangs = false;
    let notes = fs::read_to_string(service.dir.0.join("state/touchpads.toml")).unwrap();
    assert!(
        notes.contains("before = 0.0") && notes.contains("desktop = \"KDE\""),
        "{notes}"
    );
}

/// KDE writes its file and tells nobody. Nobody clicks in our window either, and it does not have the
/// keyboard.
#[test]
fn what_the_person_changes_in_kde_is_seen_at_once() {
    let mut kwin = None;
    let (mut service, _sim) = Service::with(there(), |bus, _| {
        let fake = KWin::start(bus, Kind::Works);
        fake.plug_touchpad(TOUCHPAD, Touchpad::default());
        kwin = Some(fake);
        String::new()
    });
    let kwin = kwin.unwrap();
    let folder = service.dir.0.join("kde");
    let file = folder.join("kcminputrc");
    assert!(!file.exists(), "it is not there before the first change");
    let client = service.client();
    let state = when(&client, "the touchpad", |s| !s.touchpads.is_empty());
    let key = state.touchpads[0].key;
    // The service looks once when it begins to watch.
    until("the first looks", || kwin.seat.lock().unwrap().looks >= 2);
    kwin.seat.lock().unwrap().settings = Some(folder.clone());
    let shows = |what, wanted: i8| {
        when(&client, what, |s| s.touchpads[0].now.speed == Some(wanted));
    };
    let set = |speed: f64| kwin.touchpad(TOUCHPAD, |t| t.speed = speed);

    set(0.3);
    shows("the first change", 3);
    set(-0.4);
    shows("a file in the place of the old one", -4);
    fs::remove_file(&file).unwrap();
    set(0.6);
    shows("a new file", 6);

    // A slider that is moved: a few looks, and the last value counts.
    std::thread::sleep(200 * MS);
    let looks = kwin.seat.lock().unwrap().looks;
    for step in 0..60 {
        set(f64::from(step) / 100.0);
        std::thread::sleep(MS);
    }
    set(0.8);
    shows("the last of many", 8);
    let more = kwin.seat.lock().unwrap().looks - looks;
    assert!(more <= 3, "{more} looks for one burst");

    // Ours is written into the same file, and stays what was chosen here.
    client.set_touchpad(key, speed(2)).unwrap();
    until("our change", || {
        kwin.touchpad(TOUCHPAD, |_| {}).speed == 0.2
    });
    std::thread::sleep(200 * MS);
    let touchpad = client.state().unwrap().touchpads.remove(0);
    assert_eq!((touchpad.now.speed, touchpad.before), (Some(2), speed(8)));

    // Files of other programs are none of its business.
    let looks = kwin.seat.lock().unwrap().looks;
    for name in ["kwinrc", "kcminputrc.lock", "kdeglobals"] {
        fs::write(folder.join(name), "").unwrap();
    }
    std::thread::sleep(200 * MS);
    assert_eq!(kwin.seat.lock().unwrap().looks, looks);
    service.quit();
}

/// GNOME says each change, so there is no file to watch.
#[test]
fn what_the_person_changes_in_gnome_is_seen_at_once() {
    let mut gnome = None;
    let (mut service, _sim) =
        Service::with(there(), |bus, _| gnome.insert(Gnome::start(bus)).path());
    let gnome = gnome.unwrap();
    let client = service.client();
    when(&client, "the touchpad", |s| !s.touchpads.is_empty());
    let key = "/org/gnome/desktop/peripherals/touchpad/speed";
    for step in [3, -4, 6, 1, 8_i8] {
        gnome.write("speed", &format!("{:?}", f64::from(step) / 10.0));
        gnome.tells(key);
    }
    when(&client, "the last of them", |s| {
        s.touchpads[0].now.speed == Some(8)
    });
    service.quit();
}

#[test]
fn the_service_on_gnome() {
    let mut gnome = None;
    let (mut service, _sim) =
        Service::with(there(), |bus, _| gnome.insert(Gnome::start(bus)).path());
    let gnome = gnome.unwrap();
    let client = service.client();
    let state = when(&client, "the touchpad", |s| !s.touchpads.is_empty());
    let own = &state.touchpads[0];
    assert_eq!(
        (own.which, own.desktop.as_str()),
        (WhichTouchpad::All, "GNOME")
    );
    client.set_touchpad(own.key, speed(-5)).unwrap();
    until("the change", || gnome.read("speed") == "-0.5");
    when(&client, "the change in the state", |s| {
        s.touchpads[0].before == speed(0)
    });
    // Here the desktop says it, and nobody has to look.
    gnome.write("send-events", "'disabled'");
    gnome.tells("/org/gnome/desktop/peripherals/touchpad/send-events");
    when(&client, "off", |s| !s.touchpads[0].is_on);
    client.fix(Fix::TouchpadOn(own.key)).unwrap();
    when(&client, "on", |s| s.touchpads[0].is_on);
    assert_eq!(gnome.read("send-events"), "'enabled'");
    service.quit();
}
