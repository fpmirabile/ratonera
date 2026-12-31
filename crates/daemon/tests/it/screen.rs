//! What a button of the mouse changes is on the screen for a moment, and nothing else is.
use crate::common::*;
use crate::contract::Computer;
use crate::shell::{Service, settings, until, use_it};
use ratonera_daemon::desktop::screen;
use ratonera_fakes::PrivateBus;
use ratonera_fakes::desktop::{Notifications, Osd, Program};
use ratonera_ipc::contract::World;
use ratonera_ipc::{Host, Session};
use ratonera_model::ipc::MouseKey;
use ratonera_model::{Action, BTN_EXTRA, BTN_SIDE, DpiSettings, Settings};
use std::time::Duration;
use tokio::sync::watch;

const FIRST: MouseKey = MouseKey(1);

struct Desk {
    world: Computer,
    session: Box<dyn Session>,
}

impl Desk {
    /// With a G502 X PLUS, of which nothing is changed.
    fn new() -> Self {
        let world = Computer::new();
        let session = Host::connect(&world, Box::new(|_| {}));
        World::pass(&world, 10 * S);
        Desk { world, session }
    }

    /// Its side buttons go through the steps, and a third profile has others.
    fn in_use() -> Self {
        let desk = Desk::new();
        let steps = |stages: &[u16], shift| DpiSettings {
            stages: stages.into(),
            active: 0,
            shift,
        };
        let buttons = [
            (BTN_SIDE, Action::DpiCycle),
            (BTN_EXTRA, Action::NextProfile),
        ];
        let mut all = ["Desktop", "Game", "Drawing"].map(|id| profile(id, &buttons));
        all[0].id = "default".into();
        all[0].dpi = Some(steps(&[800, 1600, 3200], 400));
        all[1].dpi = Some(steps(&[1000, 2000], 400));
        all[2].dpi = Some(steps(&[1000, 2000], 400));
        desk.set(|s| {
            *s = document("g502-x-plus", config(all.into()));
            s.profiles[1].apps = vec!["game".into()];
        });
        assert_eq!(desk.shown(), [""; 0]);
        desk
    }

    fn set(&self, change: impl FnOnce(&mut Settings)) {
        let (revision, mut settings) = self.session.settings().unwrap();
        change(&mut settings);
        self.session.set_settings(revision, settings).unwrap();
    }

    fn press(&self, id: &str) -> Vec<String> {
        self.world.button(FIRST, &id.into(), true);
        self.world.button(FIRST, &id.into(), false);
        self.shown()
    }

    fn shown(&self) -> Vec<String> {
        World::pass(&self.world, S);
        std::mem::take(&mut self.world.desk.lock().unwrap().shown)
    }
}

#[test]
fn the_step_that_a_button_chooses() {
    let desk = Desk::in_use();
    assert_eq!(desk.press("back"), ["1600 DPI"]);
    assert_eq!(desk.press("back"), ["3200 DPI"]);
    assert_eq!(desk.press("back"), ["800 DPI"]);
    // What needs no "Precision" to be told from one, and what has no step to go to.
    assert_eq!(desk.press("dpi_up"), ["1600 DPI"]);
    assert_eq!(desk.press("dpi_up"), ["3200 DPI"]);
    assert_eq!(desk.press("dpi_up"), [""; 0]);
    assert_eq!(desk.press("left"), [""; 0]);
}

#[test]
fn nothing_while_precision_is_held() {
    let desk = Desk::in_use();
    desk.press("back");
    assert_eq!(desk.press("dpi_shift"), [""; 0]);
    // Also if a step has the same speed, which is shown when it is chosen.
    desk.set(|s| {
        let part = s.change("g502-x-plus", &"default".into());
        part.dpi.as_mut().unwrap().shift = 800;
    });
    assert_eq!(desk.shown(), [""; 0]);
    assert_eq!(desk.press("dpi_shift"), [""; 0]);
    assert_eq!(desk.press("back"), ["3200 DPI"]);
    assert_eq!(desk.press("dpi_shift"), [""; 0]);
    assert_eq!(desk.press("back"), ["800 DPI"]);
    assert_eq!(desk.press("dpi_shift"), [""; 0]);
    assert_eq!(desk.press("dpi_up"), ["1600 DPI"]);
    assert_eq!(desk.press("dpi_down"), ["800 DPI"]);
}

#[test]
fn the_profile_that_a_button_chooses() {
    let desk = Desk::in_use();
    // With its speed, in one line.
    assert_eq!(desk.press("forward"), ["Game · 1000 DPI"]);
    assert_eq!(desk.press("back"), ["2000 DPI"]);
    assert_eq!(desk.press("forward"), ["Drawing · 1000 DPI"]);
    assert_eq!(desk.press("forward"), ["Desktop · 800 DPI"]);
    assert_eq!(desk.press("forward"), ["Game · 2000 DPI"]);
    assert_eq!(desk.press("back"), ["1000 DPI"]);
    // Not the one of "Precision mode", which is over in a moment.
    desk.world.button(FIRST, &"dpi_shift".into(), true);
    assert_eq!(desk.press("forward"), ["Drawing"]);
    desk.world.button(FIRST, &"dpi_shift".into(), false);
    assert_eq!(desk.shown(), [""; 0]);
}

/// A mouse whose DPI nobody knows.
#[test]
fn the_profile_without_a_speed() {
    let desk = Desk::new();
    let other = desk.session.state().unwrap().mice.remove(1);
    desk.set(|s| {
        let mut game = s.profiles[0].clone();
        (game.id, game.name) = ("game".into(), "Game".into());
        s.profiles.push(game);
        let part = s.change(&other.mouse.model(), &"default".into());
        part.buttons.insert(
            ratonera_model::ButtonId::Linux(BTN_EXTRA),
            Action::NextProfile,
        );
    });
    desk.shown();
    for down in [true, false] {
        let button = ratonera_model::ButtonId::Linux(BTN_EXTRA);
        desk.world.button(other.key, &button, down);
    }
    assert_eq!(desk.shown(), ["Game"]);
}

#[test]
fn what_others_change_is_not_shown() {
    let desk = Desk::in_use();
    let session = &desk.session;
    desk.press("back");
    // The program in front, there and back: each profile keeps the step that a button chose.
    desk.world.in_front("game", "The Game");
    assert_eq!(desk.press("back"), ["2000 DPI"]);
    desk.world.in_front("mail", "Mail");
    desk.world.in_front("game", "The Game");
    desk.world.in_front("mail", "Mail");
    assert_eq!(desk.shown(), [""; 0]);
    // The window.
    session.choose_profile(Some(&"Drawing".into())).unwrap();
    session.choose_profile(None).unwrap();
    session.use_saved_dpi(FIRST).unwrap();
    desk.set(|s| {
        let part = s.change("g502-x-plus", &"default".into());
        part.dpi.as_mut().unwrap().stages[0] = 900;
    });
    session.pause().unwrap();
    assert_eq!(desk.press("dpi_up"), [""; 0]);
    session.resume().unwrap();
    World::pass(&desk.world, 10 * S);
    assert_eq!(desk.shown(), [""; 0]);
    // The mouse was switched off.
    desk.press("back");
    desk.world.switch(FIRST, false);
    desk.world.switch(FIRST, true);
    assert_eq!(desk.shown(), [""; 0]);
    session.give_back(FIRST).unwrap();
    World::pass(&desk.world, 10 * S);
    assert_eq!(desk.shown(), [""; 0]);
}

/// Nothing is changed yet, and the person looks what its buttons do.
#[test]
fn a_mouse_that_works_by_itself() {
    let desk = Desk::new();
    let own = desk.session.state().unwrap().mice.remove(0).own_dpi;
    let own = own.unwrap();
    let at = |i: usize| format!("{} DPI", own.stages[i]);
    assert_eq!(desk.press("dpi_up"), [at(own.active + 1)]);
    assert_eq!(desk.press("dpi_down"), [at(own.active)]);
    // This one tells its slower speed too, and then nobody can tell it from a step. It is true.
    let slow = format!("{} DPI", own.shift);
    assert_eq!(desk.press("dpi_shift"), [slow.clone(), at(own.active)]);
    // A step with the same speed is not left out because of that.
    for i in (0..own.active).rev() {
        assert_eq!(desk.press("dpi_down"), [at(i)]);
    }
    assert_eq!(at(0), slow);
    assert_eq!(desk.press("dpi_shift"), [""; 0]);
}

/// It was in use, and is no longer.
#[test]
fn a_mouse_that_was_given_back() {
    let desk = Desk::in_use();
    desk.session.give_back(FIRST).unwrap();
    World::pass(&desk.world, 10 * S);
    let speed = || desk.session.state().unwrap().mice[0].speed.dpi.unwrap();
    let before = speed();
    let shown = desk.press("dpi_up");
    assert!(speed() > before, "{before}, {}", speed());
    assert_eq!(shown, [format!("{} DPI", speed())]);
    assert_eq!(desk.press("dpi_down"), [format!("{before} DPI")]);
}

#[test]
fn it_can_be_switched_off() {
    let desk = Desk::in_use();
    desk.set(|s| s.on_screen = false);
    assert_eq!(desk.press("back"), [""; 0]);
    assert_eq!(desk.press("forward"), [""; 0]);
    desk.set(|s| s.on_screen = true);
    assert_eq!(desk.shown(), [""; 0]);
    assert_eq!(desk.press("forward"), ["Drawing · 1000 DPI"]);
}

/// Our part of a desktop, on a bus of its own.
struct Ours {
    texts: watch::Sender<String>,
    _program: Program,
}

impl Ours {
    fn on(bus: &PrivateBus, patience: Option<Duration>) -> Self {
        let program = Program::patient(bus, patience);
        let (texts, shown) = watch::channel(String::new());
        program.spawn(screen::run(program.bus.clone(), shown));
        Ours {
            texts,
            _program: program,
        }
    }

    fn show(&self, text: &str) {
        self.texts.send_replace(text.into());
    }
}

#[test]
fn on_plasma_in_its_own_display() {
    let bus = PrivateBus::start();
    let (osd, said) = (Osd::start(&bus), Notifications::start(&bus));
    let ours = Ours::on(&bus, None);
    for text in ["1600 DPI", "Game"] {
        ours.show(text);
        until("the display", || {
            osd.shown().last().is_some_and(|s| s == text)
        });
    }
    assert_eq!(osd.shown(), ["1600 DPI", "Game"]);
    assert_eq!(said.shown.lock().unwrap().len(), 0);
}

#[test]
fn elsewhere_as_a_message_that_takes_the_place_of_the_last() {
    let bus = PrivateBus::start();
    let ours = Ours::on(&bus, None);
    // Nobody is there yet.
    ours.show("800 DPI");
    let said = Notifications::start(&bus);
    for (n, text) in ["1600 DPI", "3200 DPI", "Game"].into_iter().enumerate() {
        ours.show(text);
        until("the message", || {
            said.moments().last().is_some_and(|m| m.0 == text)
        });
        // As the first one, whose number is 1.
        assert_eq!(said.moments().last().unwrap().1, u32::from(n > 0));
    }
}

/// Whatever is chosen meanwhile, there is no queue of old values afterwards.
#[test]
fn a_desktop_that_hangs() {
    let bus = PrivateBus::start();
    let osd = Osd::start(&bus);
    let ours = Ours::on(&bus, Some(4 * S));
    osd.hangs(true);
    ours.show("0 DPI");
    until("the first", || osd.asked() == 1);
    for n in 1..=50 {
        ours.show(&format!("{n} DPI"));
    }
    osd.hangs(false);
    until("the last", || {
        osd.shown().last().is_some_and(|s| s == "50 DPI")
    });
    assert_eq!(osd.shown(), ["0 DPI", "50 DPI"]);
}

/// It answers when nobody remembers the presses any more. What was sent cannot be taken back, and
/// nothing is sent after it.
#[test]
fn a_desktop_that_hangs_for_long() {
    let bus = PrivateBus::start();
    let osd = Osd::start(&bus);
    let patience = 20 * MS;
    let ours = Ours::on(&bus, Some(patience));
    osd.hangs(true);
    ours.show("1 DPI");
    until("the first", || osd.asked() == 1);
    for n in 2..=5 {
        std::thread::sleep(2 * patience);
        ours.show(&format!("{n} DPI"));
    }
    osd.hangs(false);
    until("the first", || !osd.shown().is_empty());
    // It works again. This may come before we have heard of that.
    until("a new one", || {
        ours.show("6 DPI");
        osd.shown().len() > 1
    });
    assert_eq!(osd.shown()[..2], ["1 DPI", "6 DPI"]);
}

/// Nobody answers for one that has gone, so the next text goes to the one that is there.
#[test]
fn a_desktop_that_hangs_and_is_started_again() {
    let bus = PrivateBus::start();
    let osd = Osd::start(&bus);
    let ours = Ours::on(&bus, Some(20 * MS));
    osd.hangs(true);
    ours.show("1 DPI");
    until("the first", || osd.asked() == 1);
    drop(osd);
    let osd = Osd::start(&bus);
    until("a new one", || {
        ours.show("2 DPI");
        !osd.shown().is_empty()
    });
    assert!(osd.shown().iter().all(|text| text == "2 DPI"));
}

/// All of it, with threads and real time.
#[test]
fn from_the_mouse_to_the_screen() {
    let mut osd = None;
    let (mut service, sim) = Service::start(|bus, _| osd = Some(Osd::start(bus)));
    let (osd, client) = (osd.unwrap(), service.client());
    use_it(&client, settings());
    for down in [true, false] {
        sim.button(&"dpi_up".into(), down);
    }
    until("the display", || !osd.shown().is_empty());
    let dpi = client.state().unwrap().mice[0].speed.dpi.unwrap();
    assert_eq!(osd.shown(), [format!("{dpi} DPI")]);
    service.quit();
}
