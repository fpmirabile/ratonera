//! A window shows what the buttons of a mouse do. That takes nothing away from the mouse, and one
//! that nobody has changed stays as it is.
use super::scrolling::{With, rel};
use crate::common::*;
use ratonera_daemon::simulated::{Device, Simulated};
use ratonera_daemon::{Access, Command, End, MouseLoop, Notice};
use ratonera_input::{
    Error, EventSource, Frame, PointerSettings, REL_X, REL_Y, Result, SourceInfo, VirtualOutput,
};
use ratonera_model::clock::Time;
use ratonera_model::*;
use ratonera_proto::NativeMouse;
use ratonera_sim::hidpp::{Action as Sim, Fault};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

fn side(sim: &Simulated, down: bool) -> Notice {
    let button = match sim.path() {
        Path::Native => "back".into(),
        Path::Generic => ButtonId::Linux(BTN_SIDE),
    };
    Notice::Pressed(ButtonEvent { button, down })
}

fn both(dir: &Dir) -> [Simulated; 2] {
    [Simulated::any_brand(), g502(telling(true), dir)]
}

/// It is told and does its own work, and all the rest is as if nobody was looking.
fn is_followed(desk: &mut Desk) {
    desk.received();
    desk.take_notices();
    for down in [true, false] {
        desk.button(BTN_SIDE, down);
        assert_eq!(desk.take_notices(), [side(&desk.sim, down)]);
        assert_eq!(desk.received(), [on_mouse(BTN_SIDE, down)]);
    }
    works_by_itself(desk);
}

fn works_by_itself(desk: &mut Desk) {
    assert!(!is_grabbed(&desk.sim));
    desk.click(BTN_LEFT);
    assert_eq!(desk.received(), click_of(BTN_LEFT));
    desk.sim.moves(3, 4);
    desk.wait(MS);
    assert_eq!(desk.received(), rel(&[(REL_X, 3), (REL_Y, 4)]));
    assert_eq!(desk.take_notices(), [], "the left one is not told");
}

fn is_untouched(desk: &Desk, dir: &Dir) {
    if let Device::Logitech { mouse, .. } = &desk.sim.device {
        assert_eq!(mouse.writes(), []);
        assert!(mouse.violations().is_empty());
    }
    assert_eq!(dir.owed(), 0);
}

#[test]
fn a_mouse_that_nobody_has_changed() {
    let dir = Dir::new();
    for sim in both(&dir) {
        let mut desk = Desk::start(sim, None);
        // Nobody is looking yet, and hears nothing of it later.
        desk.click(BTN_SIDE);
        assert_eq!(desk.received(), click_of(BTN_SIDE));
        assert_eq!(desk.take_notices(), []);
        desk.send(Command::Watch(true));
        is_followed(&mut desk);
        desk.send(Command::Watch(false));
        assert_eq!(desk.take_notices(), []);
        desk.click(BTN_SIDE);
        assert_eq!(desk.received(), click_of(BTN_SIDE));
        works_by_itself(&mut desk);
        assert_eq!(desk.mouse.is_idle(), desk.sim.path() == Path::Generic);
        desk.send(Command::Watch(true));
        is_followed(&mut desk);
        is_untouched(&desk, &dir);
    }
}

/// `Notice::Now` as a `Service` tells it.
fn dpi_now(desk: &mut Desk) -> Option<(Option<u16>, usize)> {
    let news = desk.mouse.take_news().into_iter();
    let mut now = news.filter_map(|n| match n {
        Notice::Now(status) => Some((status.dpi, status.own_dpi.unwrap().active)),
        _ => None,
    });
    now.next_back()
}

/// The buttons that change it are not seen themselves.
#[test]
fn its_own_dpi_steps() {
    let dir = Dir::new();
    for watched in [false, true] {
        let mut desk = Desk::start(g502(telling(false), &dir), None);
        desk.send(Command::Watch(watched));
        assert_eq!(dpi_now(&mut desk), Some((Some(1200), 1)));
        for (button, now) in [
            ("dpi_up", (Some(1600), 2)),
            ("dpi_up", (Some(2400), 3)),
            ("dpi_down", (Some(1600), 2)),
        ] {
            desk.sim.button(&button.into(), true);
            desk.sim.run(&mut desk.mouse, 100 * MS).unwrap();
            assert_eq!(dpi_now(&mut desk), Some(now), "{button}");
            desk.sim.button(&button.into(), false);
            desk.sim.run(&mut desk.mouse, 100 * MS).unwrap();
            assert_eq!(dpi_now(&mut desk), None);
        }
        // Moved all the time while it answers, and none of it gets lost.
        desk.sim.button(&"dpi_up".into(), true);
        for step in 0..100 {
            let sim = &desk.sim;
            let at = ratonera_model::clock::Clock::now(&sim.clock) + step * MS;
            logitech(sim).script(at, Sim::Move { x: 1, y: 0 });
        }
        desk.wait(200 * MS);
        assert_eq!(dpi_now(&mut desk), Some((Some(2400), 3)));
        assert_eq!(desk.received().len(), 100);
        is_untouched(&desk, &dir);
    }
}

/// The mouse is given back, and whoever is looking goes on seeing it. Then it is ours again.
#[test]
fn a_pause_while_somebody_is_looking() {
    let dir = Dir::new();
    let ours = config(vec![profile("one", &[(BTN_SIDE, key(A))])]);
    for sim in both(&dir) {
        let mut desk = Desk::start(sim, Some(ours.clone()));
        desk.click_first();
        desk.send(Command::Watch(true));
        for _ in 0..2 {
            desk.wait(S);
            desk.take_notices();
            for down in [true, false] {
                desk.button(BTN_SIDE, down);
                assert_eq!(desk.received(), [on_keyboard(A, down)]);
                assert_eq!(desk.take_notices(), [side(&desk.sim, down)]);
            }
            desk.send(Command::Config(None));
            desk.wait(S);
            is_followed(&mut desk);
            assert_eq!(dir.owed(), 0);
            // With a button down at that moment: its release is told, by whoever it is.
            desk.button(BTN_SIDE, true);
            desk.send(Command::Config(Some(ours.clone())));
            desk.button(BTN_SIDE, false);
            let told = desk.take_notices().into_iter();
            let told: Vec<_> = told.filter(|n| matches!(n, Notice::Pressed(_))).collect();
            assert_eq!(told, [true, false].map(|down| side(&desk.sim, down)));
            assert_eq!(desk.received(), click_of(BTN_SIDE));
        }
    }
}

/// In use, but no button is reassigned: a mouse of any brand need not be taken for it.
#[test]
fn a_profile_without_buttons() {
    let two = config(vec![
        profile("nothing", &[]),
        profile("game", &[(BTN_SIDE, key(A))]),
    ]);
    let mut desk = Desk::start(Simulated::any_brand(), Some(two));
    desk.send(Command::Watch(true));
    is_followed(&mut desk);
    for _ in 0..2 {
        desk.select("game");
        desk.take_notices();
        desk.click(BTN_SIDE);
        let typed = [on_keyboard(A, true), on_keyboard(A, false)];
        assert_eq!(desk.received(), typed);
        let told = [true, false].map(|down| side(&desk.sim, down));
        assert_eq!(desk.take_notices(), told);
        desk.select("nothing");
        is_followed(&mut desk);
    }
    desk.send(Command::Watch(false));
    assert!(desk.mouse.is_idle());
}

#[test]
fn it_goes_on_when_the_mouse_comes_back() {
    let dir = Dir::new();
    let mut desk = Desk::start(g502(telling(true), &dir), None);
    desk.send(Command::Watch(true));
    for (away, back) in [(Sim::Sleep, Sim::Wake), (Sim::SwitchOff, Sim::SwitchOn)] {
        logitech(&desk.sim).act(away);
        desk.wait(5 * S);
        logitech(&desk.sim).act(back);
        desk.wait(5 * S);
        is_followed(&mut desk);
    }
    desk.send(Command::Rest(true));
    desk.send(Command::Rest(false));
    desk.wait(START);
    is_followed(&mut desk);
    is_untouched(&desk, &dir);
    desk.sim.unplug();
    assert_eq!(desk.try_wait(S), Err(End::Gone));
}

/// Nothing depends on it, so the mouse is well without, and the next one who looks tries again.
#[test]
fn when_its_input_node_cannot_be_read() {
    let dir = Dir::new();
    let sim = g502(telling(true), &dir);
    let mut fails = 1;
    let access = With(
        sim.clone(),
        Box::new(move |sim| {
            fails -= 1;
            (fails < 0).then(|| sim.movement())?
        }),
    );
    let mouse = MouseLoop::new(Box::new(access), Arc::new(sim.clock.clone()), None);
    let mut desk = Desk {
        sim,
        mouse,
        notices: vec![],
    };
    desk.wait(START);
    desk.send(Command::Watch(true));
    desk.click(BTN_SIDE);
    assert_eq!(desk.take_notices(), []);
    assert_eq!(desk.received(), click_of(BTN_SIDE));
    desk.send(Command::Watch(false));
    desk.send(Command::Watch(true));
    is_followed(&mut desk);
}

/// Every read of its input node fails at once.
struct Unreadable(Simulated, Arc<AtomicU32>);

impl Access for Unreadable {
    fn native(&mut self, deadline: Time) -> Option<ratonera_proto::Result<Box<dyn NativeMouse>>> {
        self.0.native(deadline)
    }
    fn generic(&mut self) -> Option<Mouse> {
        self.0.generic()
    }
    fn source(&mut self) -> Result<Box<dyn EventSource>> {
        self.1.fetch_add(1, Relaxed);
        Ok(Box::new(Unread(self.0.source()?)))
    }
    fn output(&mut self, mouse: &Mouse) -> Result<Box<dyn VirtualOutput>> {
        self.0.output(mouse)
    }
    fn pointer_settings(&mut self) -> Box<dyn PointerSettings> {
        self.0.pointer_settings()
    }
}

struct Unread(Box<dyn EventSource>);

impl EventSource for Unread {
    fn info(&self) -> &SourceInfo {
        self.0.info()
    }
    fn next_frame(&mut self, _: Time) -> Result<Option<Frame>> {
        Err(Error::Io(std::io::Error::other("on purpose, for a test")))
    }
    fn grab(&mut self) -> Result<()> {
        self.0.grab()
    }
    fn ungrab(&mut self) -> Result<()> {
        self.0.ungrab()
    }
}

/// The same for a mouse of any brand. It must not be opened again and again without end.
#[test]
fn when_every_read_fails() {
    let sim = Simulated::any_brand();
    let opened = Arc::new(AtomicU32::new(0));
    let access = Unreadable(sim.clone(), opened.clone());
    let mut mouse = MouseLoop::new(Box::new(access), Arc::new(sim.clock.clone()), None);
    mouse.step(MS).unwrap();
    for times in 1..3 {
        mouse.handle(Command::Watch(true)).unwrap();
        for _ in 0..1000 {
            mouse.step(S).unwrap();
        }
        assert!(mouse.is_idle());
        assert_eq!(opened.load(Relaxed), times);
        assert_eq!(mouse.take_notices(), []);
        mouse.handle(Command::Watch(false)).unwrap();
    }
}

/// Nor a mouse that has been given up, and which only its input node could bring back.
#[test]
fn when_every_read_of_a_mouse_that_was_given_up_fails() {
    let dir = Dir::new();
    let sim = g502(telling(true), &dir);
    logitech(&sim).fault(0x0003, 0, 0, 9999, Fault::RequestLost);
    let opened = Arc::new(AtomicU32::new(0));
    let access = Unreadable(sim.clone(), opened.clone());
    let mut mouse = MouseLoop::new(Box::new(access), Arc::new(sim.clock.clone()), None);
    sim.run(&mut mouse, 300 * S).unwrap();
    assert!(mouse.is_idle());
    assert_eq!(opened.load(Relaxed), 1);
}

/// It can come before the mouse was reached, at the start and after a rest.
#[test]
fn looking_for_the_left_button_at_once() {
    for rests in [false, true] {
        let sim = Simulated::any_brand();
        let mouse = sim.start(None);
        let mut desk = Desk {
            sim,
            mouse,
            notices: vec![],
        };
        if rests {
            desk.wait(START);
            desk.send(Command::Rest(true));
            desk.mouse.handle(Command::Rest(false)).unwrap();
        }
        desk.send(Command::FindLeft);
        let left = |down| {
            let button = ButtonId::Linux(BTN_LEFT);
            Notice::Pressed(ButtonEvent { button, down })
        };
        desk.click(BTN_LEFT);
        assert_eq!(desk.take_notices(), [left(true), left(false)], "{rests}");
        assert_eq!(desk.received(), click_of(BTN_LEFT));
        // Not for whoever only watches, wherever the loop is by then.
        desk.send(Command::Watch(true));
        desk.send(Command::Rest(true));
        desk.send(Command::Rest(false));
        is_followed(&mut desk);
    }
}
