//! One loop for one mouse.
mod scrolling;
mod silence;
mod watching;

use crate::common::*;
use ratonera_daemon::simulated::{Device, Simulated};
use ratonera_daemon::{Access, Command, End, MouseLoop, Notice};
use ratonera_input::{EventSource, InputEvent, OutputDevice, PointerSettings, VirtualOutput};
use ratonera_input::{REL_X, REL_Y};
use ratonera_model::clock::{Clock, Time};
use ratonera_model::*;
use ratonera_proto::NativeMouse;
use ratonera_proto::hidpp::HidppMouse;
use ratonera_sim::hidpp::{Action as Sim, Fault, Model, Setup};
use std::sync::Arc;
use std::time::Duration;

fn two_profiles() -> Config {
    config(vec![
        profile("desktop", &[(BTN_SIDE, Action::Default)]),
        profile("game", &[(BTN_SIDE, key(A))]),
    ])
}

#[test]
fn a_generic_mouse_is_left_alone_until_a_button_is_reassigned() {
    let mut desk = Desk::start(Simulated::any_brand(), Some(two_profiles()));
    let Device::Generic(hand) = desk.sim.device.clone() else {
        unreachable!()
    };
    let motion = vec![InputEvent::rel(REL_X, 3), InputEvent::rel(REL_Y, -1)];
    let check = |desk: &mut Desk, grabbed: bool| {
        assert_eq!(is_grabbed(&desk.sim), grabbed);
        assert_eq!(desk.mouse.is_idle(), !grabbed);
        // Movement arrives once either way.
        hand.script(desk.sim.clock.now(), motion.clone());
        desk.wait(MS);
        let frame = (OutputDevice::Mouse, motion.clone());
        assert_eq!(desk.sim.desktop.take(), [frame]);
        desk.click(BTN_SIDE);
        let expected = if grabbed {
            vec![on_keyboard(A, true), on_keyboard(A, false)]
        } else {
            click_of(BTN_SIDE)
        };
        assert_eq!(desk.received(), expected);
    };
    check(&mut desk, false);
    assert_eq!(desk.take_notices(), [], "it was not even opened");
    assert_eq!(desk.sim.settings.copies(), 0);
    desk.select("game");
    assert_eq!(desk.take_notices(), [Notice::InUse(Path::Generic)]);
    check(&mut desk, true);
    assert_eq!(desk.sim.settings.copies(), 1);
    desk.select("desktop");
    check(&mut desk, false);
    desk.select("game");
    check(&mut desk, true);
}

#[test]
fn a_configuration_that_does_not_fit() {
    let dir = Dir::new();
    let bad = config(vec![profile("one", &[(BTN_LEFT, key(A))])]);
    let logitechs = LINUX_TELLS.map(|tells| g502(telling(tells), &dir));
    for sim in [Simulated::any_brand()].into_iter().chain(logitechs) {
        let mut desk = Desk::start(sim, Some(bad.clone()));
        let refused = |n: &[Notice]| matches!(n, [Notice::DoesNotFit(why)] if why.to_string().contains("left"));
        assert!(refused(&desk.take_notices()));
        desk.click(BTN_LEFT);
        assert_eq!(desk.received(), click_of(BTN_LEFT));
        if desk.sim.path() == Path::Native {
            assert_eq!(logitech(&desk.sim).writes(), []);
        }

        // One that fits is used, and a bad one after it changes nothing.
        desk.send(Command::Config(Some(two_profiles())));
        desk.select("game");
        desk.click_first();
        desk.take_notices();
        desk.send(Command::Config(Some(bad.clone())));
        assert!(refused(&desk.take_notices()));
        desk.click(BTN_SIDE);
        assert_eq!(
            desk.received(),
            [on_keyboard(A, true), on_keyboard(A, false)]
        );
        desk.stop();
    }
}

#[test]
fn a_profile_chosen_before_the_mouse_was_there() {
    for linux_tells in LINUX_TELLS {
        let dir = Dir::new();
        let sim = g502(telling(linux_tells), &dir);
        logitech(&sim).act(Sim::Sleep);
        let mut desk = Desk::start(sim, None);
        desk.send(Command::Profile("game".into()));
        desk.send(Command::Config(Some(two_profiles())));
        logitech(&desk.sim).act(Sim::Wake);
        desk.wait(5 * S);
        let expected = [Notice::Offline, Notice::Online, Notice::InUse(Path::Native)];
        assert_eq!(desk.take_notices(), expected);
        desk.click_first();
        desk.click(BTN_SIDE);
        assert_eq!(
            desk.received(),
            [on_keyboard(A, true), on_keyboard(A, false)]
        );
    }
}

/// The DPI after each click.
fn dpi_after(desk: &mut Desk, buttons: &[&str]) -> Vec<u16> {
    let click = |button: &&str| {
        desk.named(&(*button).into(), true);
        desk.named(&(*button).into(), false);
        logitech(&desk.sim).dpi()
    };
    buttons.iter().map(click).collect()
}

/// By itself the mouse goes through its own steps, and so it does for us when nobody has chosen
/// others. In every way that leads to taking it over.
#[test]
fn dpi_buttons_go_on_as_before() {
    let clicks = ["dpi_down", "dpi_down", "dpi_up", "dpi_up", "dpi_up"];
    let steps = [800, 800, 1200, 1600, 2400];
    let dir = Dir::new();
    let mut alone = Desk::start(Simulated::g502_x_plus(&dir.0), None);
    assert_eq!(logitech(&alone.sim).dpi(), 1200);
    assert_eq!(dpi_after(&mut alone, &clicks), steps);

    // From where its owner has put it meanwhile.
    alone.send(Command::Config(Some(Config::default())));
    assert_eq!(alone.take_notices(), [Notice::InUse(Path::Native)]);
    assert_eq!(logitech(&alone.sim).dpi(), 2400);
    assert_eq!(dpi_after(&mut alone, &["dpi_down", "dpi_up"]), [1600, 2400]);

    let dir = Dir::new();
    let sim = Simulated::g502_x_plus(&dir.0);
    let mut desk = Desk::start(sim.clone(), Some(Config::default()));
    assert_eq!(logitech(&sim).dpi(), 1200, "taking it over changes nothing");
    assert_eq!(dpi_after(&mut desk, &clicks), steps);
    // Our 2400 is not what the mouse had before the crash.
    drop(desk);
    let mut desk = Desk::start(sim.clone(), Some(Config::default()));
    assert_eq!(logitech(&sim).dpi(), 1200);
    assert_eq!(dpi_after(&mut desk, &clicks), steps);

    // Used by itself for a while, and then again with us.
    desk.send(Command::Config(None));
    assert_eq!(logitech(&sim).dpi(), 1200);
    assert_eq!(dpi_after(&mut desk, &["dpi_up"]), [1600]);
    desk.send(Command::Config(Some(Config::default())));
    assert_eq!(logitech(&sim).dpi(), 1600);
    assert_eq!(dpi_after(&mut desk, &["dpi_up"]), [2400]);
}

/// A button of the mouse has moved it away from the saved step, and the window puts it back.
#[test]
fn the_same_settings_again_put_the_saved_dpi_back() {
    let dir = Dir::new();
    let mut steps = profile("default", &[(BTN_SIDE, key(A))]);
    steps.dpi = Some(DpiSettings {
        stages: vec![800, 1600, 2400],
        active: 1,
        shift: 400,
    });
    let config = config(vec![steps]);
    let mut desk = Desk::start(Simulated::g502_x_plus(&dir.0), Some(config.clone()));
    assert_eq!(logitech(&desk.sim).dpi(), 1600);
    assert_eq!(dpi_after(&mut desk, &["dpi_up"]), [2400]);
    // Others that say nothing about the DPI leave it as it is.
    let mut other = config.clone();
    other.profiles[0].buttons.clear();
    desk.send(Command::Config(Some(other)));
    assert_eq!(logitech(&desk.sim).dpi(), 2400);
    desk.send(Command::Config(Some(config.clone())));
    assert_eq!(logitech(&desk.sim).dpi(), 2400);
    desk.send(Command::Config(Some(config)));
    assert_eq!(logitech(&desk.sim).dpi(), 1600);
}

#[test]
fn dpi_and_report_rate_follow_the_profile() {
    let dir = Dir::new();
    let sim = Simulated::g502_x_plus(&dir.0);
    let found = inside(&sim);
    let game = Profile {
        dpi: Some(DpiSettings {
            stages: vec![800, 1600, 3200],
            active: 1,
            shift: 400,
        }),
        report_rate_hz: Some(500),
        ..profile("game", &[])
    };
    let config = config(vec![game, profile("desktop", &[])]);
    let mut desk = Desk::start(sim, Some(config));
    let dpi = |desk: &Desk| logitech(&desk.sim).dpi();
    assert_eq!(dpi(&desk), 1600);
    assert_eq!(logitech(&desk.sim).report_rate_hz(), 500);

    // In host mode the mouse has stopped doing these by itself.
    desk.named(&"dpi_up".into(), true);
    desk.named(&"dpi_up".into(), false);
    assert_eq!(dpi(&desk), 3200);
    desk.named(&"dpi_shift".into(), true);
    assert_eq!(dpi(&desk), 400);
    // This profile says nothing about the DPI, so it gets what the mouse has by itself: first its
    // slow pointer, because the button is still held, and then the DPI from before.
    desk.select("desktop");
    assert_eq!(dpi(&desk), 800);
    desk.named(&"dpi_shift".into(), false);
    assert_eq!(dpi(&desk), 1200);
    assert_eq!(logitech(&desk.sim).report_rate_hz(), 1000, "its own too");
    desk.select("game");
    assert_eq!(logitech(&desk.sim).report_rate_hz(), 500);
    assert_eq!(dpi(&desk), 3200, "the chosen step is remembered");
    desk.stop();
    assert_eq!(inside(&desk.sim), found);
}

#[test]
fn all_macros_stop() {
    let endless = Macro {
        id: "endless".into(),
        name: "Endless".into(),
        mode: MacroMode::Toggle,
        steps: vec![MacroStep::KeyDown { key: B }, MacroStep::Delay { ms: 9000 }],
    };
    let play = Action::Macro {
        id: "endless".into(),
    };
    let config = Config {
        macros: vec![endless],
        ..config(vec![profile("one", &[(BTN_SIDE, play)])])
    };
    let dir = Dir::new();
    for sim in [Simulated::g502_x_plus(&dir.0), Simulated::any_brand()] {
        let mut desk = Desk::start(sim, Some(config.clone()));
        desk.click_first();
        desk.click(BTN_SIDE);
        assert!(still_down(&desk.received()).contains(&B));
        desk.send(Command::StopMacros);
        assert_eq!(desk.received(), [on_keyboard(B, false)]);
        desk.wait(5 * S);
        assert_eq!(desk.received(), []);
        desk.stop();
    }
}

#[test]
fn another_program_twice() {
    let dir = Dir::new();
    let sim = Simulated::g502_x_plus(&dir.0);
    let found = inside(&sim);
    let toggle = Macro {
        id: "toggle".into(),
        name: "Toggle".into(),
        mode: MacroMode::Toggle,
        steps: vec![MacroStep::KeyDown { key: B }],
    };
    let macro_ = Action::Macro {
        id: "toggle".into(),
    };
    let config = Config {
        macros: vec![toggle],
        ..config(vec![profile("one", &[(BTN_SIDE, macro_)])])
    };
    let mut desk = Desk::start(sim, Some(config.clone()));
    desk.take_notices();
    logitech(&desk.sim).act(Sim::foreign_mode(1));
    desk.wait(5 * S);
    assert_eq!(desk.take_notices(), [Notice::OtherProgram]);

    desk.click_first();
    desk.click(BTN_SIDE);
    assert!(desk.received().contains(&on_keyboard(B, true)));
    logitech(&desk.sim).act(Sim::foreign_mode(1));
    desk.wait(5 * S);
    assert!(matches!(&desk.take_notices()[..], [Notice::Stopped(_)]));
    assert_eq!((inside(&desk.sim), dir.owed()), (found.clone(), 0));
    desk.received();
    // Nothing goes on, and nothing starts again by itself, also not after sleeping.
    logitech(&desk.sim).act(Sim::Sleep);
    desk.wait(S);
    logitech(&desk.sim).act(Sim::Wake);
    desk.wait(60 * S);
    assert_eq!(desk.received(), []);
    assert_eq!(inside(&desk.sim), found);

    // The user says "go on", with the DPI chosen on the mouse meanwhile.
    assert_eq!(dpi_after(&mut desk, &["dpi_up"]), [1600]);
    desk.take_notices();
    desk.send(Command::Config(Some(config)));
    assert_eq!(desk.take_notices(), [Notice::InUse(Path::Native)]);
    assert_eq!(logitech(&desk.sim).dpi(), 1600);
    desk.click_first();
    desk.click(BTN_SIDE);
    assert!(desk.received().contains(&on_keyboard(B, true)));
}

/// The person does nothing: no file, no describing in the window.
#[test]
fn a_logitech_mouse_without_a_file_is_set_up_by_itself() {
    for linux_tells in LINUX_TELLS {
        let dir = Dir::new();
        let mut settings = profile("default", &[(BTN_SIDE, key(B))]);
        settings.buttons.insert("dpi_up".into(), key(A));
        settings.dpi = Some(DpiSettings {
            stages: vec![1600],
            active: 0,
            shift: 800,
        });
        let sim = g502(telling(linux_tells), &dir).without_file();
        let mut desk = Desk::start(sim, Some(config(vec![settings])));
        assert_eq!(desk.take_notices(), [Notice::InUse(Path::Native)]);
        assert_eq!(logitech(&desk.sim).dpi(), 1600);
        desk.click_first();
        desk.click(BTN_SIDE);
        assert!(desk.received().contains(&on_keyboard(B, true)));
        // One that Linux never sees.
        desk.named(&"dpi_up".into(), true);
        assert!(desk.received().contains(&on_keyboard(A, true)));
        desk.named(&"dpi_up".into(), false);
        desk.stop();
        assert!(logitech(&desk.sim).is_on_its_own());
    }
}

/// A simulated mouse of which something can be out of order.
struct Special {
    sim: Simulated,
    /// The virtual devices cannot be made this many times.
    no_output: u32,
    /// Nobody has described the Logitech mouse, and Linux shows its buttons through this one.
    undescribed: Option<Simulated>,
}

impl Access for Special {
    fn native(&mut self, deadline: Time) -> Option<ratonera_proto::Result<Box<dyn NativeMouse>>> {
        let (
            Some(_),
            Device::Logitech {
                mouse, state_dir, ..
            },
        ) = (&self.undescribed, &self.sim.device)
        else {
            return self.sim.native(deadline);
        };
        let opened = HidppMouse::open(
            Box::new(mouse.connect()),
            Arc::new(self.sim.clock.clone()),
            mouse.id(),
            mouse.device(),
            None,
            state_dir.clone(),
            deadline,
        );
        Some(opened.map(|m| Box::new(m) as Box<dyn NativeMouse>))
    }

    fn generic(&mut self) -> Option<Mouse> {
        self.undescribed.as_mut().unwrap_or(&mut self.sim).generic()
    }

    fn source(&mut self) -> ratonera_input::Result<Box<dyn EventSource>> {
        self.undescribed.as_mut().unwrap_or(&mut self.sim).source()
    }

    fn output(&mut self, mouse: &Mouse) -> ratonera_input::Result<Box<dyn VirtualOutput>> {
        if self.no_output > 0 {
            self.no_output -= 1;
            return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied).into());
        }
        self.undescribed
            .as_mut()
            .unwrap_or(&mut self.sim)
            .output(mouse)
    }

    fn pointer_settings(&mut self) -> Box<dyn PointerSettings> {
        self.sim.pointer_settings()
    }
}

/// Without permission for uinput, silenced buttons would do nothing.
#[test]
fn no_virtual_devices_no_changes() {
    // One each, or the second would find what the first one still owes.
    let dirs = [Dir::new(), Dir::new()];
    for (sim, tries) in [
        (Simulated::g502_x_plus(&dirs[0].0), 3),
        // More than it tries.
        (Simulated::g502_x_plus(&dirs[1].0), 7),
        (Simulated::any_brand(), 1),
    ] {
        let access = Special {
            sim: sim.clone(),
            no_output: tries,
            undescribed: None,
        };
        let clock = Arc::new(sim.clock.clone());
        let config = config(vec![profile("one", &[(BTN_SIDE, key(A))])]);
        let mouse = MouseLoop::new(Box::new(access), clock, Some(config.clone()));
        let mut desk = Desk {
            sim,
            mouse,
            notices: vec![],
        };
        desk.wait(START);
        // Said once, however often it is tried.
        assert!(matches!(&desk.take_notices()[..], [Notice::Problem(_)]));
        desk.click(BTN_SIDE);
        assert_eq!(desk.received(), click_of(BTN_SIDE));
        if desk.sim.path() == Path::Native {
            assert_eq!(logitech(&desk.sim).writes(), []);
        }
        desk.wait(600 * S);
        let expected = match (desk.sim.path(), tries) {
            (Path::Native, 3) => vec![Notice::InUse(Path::Native)],
            _ => vec![],
        };
        assert_eq!(desk.take_notices(), expected);
        if tries == 1 {
            // A repair sends the configuration again.
            desk.send(Command::Config(Some(config)));
            assert_eq!(desk.take_notices(), [Notice::InUse(Path::Generic)]);
        }
    }
}

/// What a crash left behind needs no virtual devices.
#[test]
fn no_virtual_devices_after_a_crash() {
    let dir = Dir::new();
    let sim = Simulated::g502_x_plus(&dir.0);
    let found = inside(&sim);
    let config = config(vec![profile("one", &[(BTN_SIDE, key(A))])]);
    drop(Desk::start(sim.clone(), Some(config.clone())));
    assert_eq!(dir.owed(), 1);
    let access = Special {
        sim: sim.clone(),
        no_output: u32::MAX,
        undescribed: None,
    };
    let clock = Arc::new(sim.clock.clone());
    let mut mouse = MouseLoop::new(Box::new(access), clock, Some(config));
    sim.run(&mut mouse, S).unwrap();
    assert_eq!((inside(&sim), dir.owed()), (found, 0));
}

/// It has a button of which it does not say what it does.
fn one_that_cannot_describe_itself(dir: &Dir) -> Simulated {
    let setup = Setup {
        unnamed_buttons: 1,
        ..Setup::default()
    };
    g502(setup, dir)
}

/// The driver knows the mouse but cannot offer its buttons, so they take the generic path. What a
/// crash left behind, when it still could, is settled first.
#[test]
fn a_family_mouse_that_does_not_offer_its_buttons() {
    let dir = Dir::new();
    let sim = one_that_cannot_describe_itself(&dir);
    let found = inside(&sim);
    let config = config(vec![profile("one", &[(BTN_SIDE, key(A))])]);
    drop(Desk::start(sim.clone(), Some(config.clone())));
    assert_eq!(dir.owed(), 1);

    let node = Simulated {
        clock: sim.clock.clone(),
        ..Simulated::any_brand()
    };
    let access = Special {
        sim: sim.clone(),
        no_output: 0,
        undescribed: Some(node.clone()),
    };
    let clock = Arc::new(sim.clock.clone());
    let mut mouse = MouseLoop::new(Box::new(access), clock, Some(config));
    mouse.step(sim.clock.now() + 10 * S).unwrap();
    mouse.step(sim.clock.now() + S).unwrap();
    let said = mouse.take_notices();
    let [Notice::Unavailable(why), Notice::InUse(Path::Generic)] = &said[..] else {
        panic!("{said:?}");
    };
    assert!(why[0].why.contains("described the buttons"), "{why:?}");
    assert_eq!((inside(&sim), dir.owed()), (found, 0));
}

/// The generic path goes on without it, but the restore is still owed: nothing may sound as if that
/// was over.
#[test]
fn a_restore_that_never_works() {
    let dir = Dir::new();
    let sim = one_that_cannot_describe_itself(&dir);
    let config = config(vec![profile("one", &[(BTN_SIDE, key(A))])]);
    drop(Desk::start(sim.clone(), Some(config.clone())));
    logitech(&sim).fault(0x8110, 2, 0, 1000, Fault::RequestLost);
    let access = Special {
        sim: sim.clone(),
        no_output: 0,
        undescribed: Some(Simulated {
            clock: sim.clock.clone(),
            ..Simulated::any_brand()
        }),
    };
    let clock = Arc::new(sim.clock.clone());
    let mut mouse = MouseLoop::new(Box::new(access), clock, Some(config));
    let mut said = vec![];
    for _ in 0..10 {
        mouse.step(sim.clock.now() + 10 * S).unwrap();
        said.extend(mouse.take_notices());
    }
    let [
        Notice::Unavailable(_),
        Notice::Problem(why),
        Notice::InUse(Path::Generic),
    ] = &said[..]
    else {
        panic!("{said:?}");
    };
    assert!(why.contains("off and on"), "{why}");
    assert_eq!(dir.owed(), 1);
}

/// It wakes up, and falls asleep again before we are done with it.
#[test]
fn awake_only_for_a_moment() {
    let dir = Dir::new();
    let sim = Simulated::g502_x_plus(&dir.0);
    let config = config(vec![profile("one", &[(BTN_SIDE, key(A))])]);
    drop(Desk::start(sim.clone(), Some(config)));
    assert_eq!(dir.owed(), 1);
    let access = Special {
        sim: sim.clone(),
        no_output: 0,
        undescribed: Some(sim.clone()),
    };
    let clock = Arc::new(sim.clock.clone());
    let mut mouse = MouseLoop::new(Box::new(access), clock, None);
    let said = |mouse: &mut MouseLoop| {
        sim.run(mouse, 10 * S).unwrap();
        let mut said = mouse.take_notices();
        said.retain(|n| matches!(n, Notice::Offline | Notice::Online));
        said
    };
    logitech(&sim).act(Sim::Sleep);
    assert_eq!(said(&mut mouse), [Notice::Offline]);
    logitech(&sim).fault(0x8110, 4, 0, 1, Fault::First(Sim::Sleep));
    logitech(&sim).act(Sim::Wake);
    assert_eq!(said(&mut mouse), [Notice::Online, Notice::Offline]);
    logitech(&sim).act(Sim::Wake);
    assert_eq!(said(&mut mouse), [Notice::Online]);
    assert_eq!(dir.owed(), 0);
}

#[test]
fn a_mouse_that_nothing_can_be_done_for() {
    let dir = Dir::new();
    let sim = one_that_cannot_describe_itself(&dir);
    let access = Special {
        sim: sim.clone(),
        no_output: 0,
        undescribed: Some(sim.clone()),
    };
    let clock = Arc::new(sim.clock.clone());
    let mut mouse = MouseLoop::new(Box::new(access), clock, None);
    sim.run(&mut mouse, 10 * S).unwrap();
    let said = mouse.take_notices();
    assert!(matches!(said[..], [Notice::Unavailable(_)]), "{said:?}");
    assert_eq!(logitech(&sim).writes(), []);
    sim.unplug();
    assert_eq!(sim.run(&mut mouse, S), Err(End::Gone));
}

/// Not only that they cannot be changed, but the reason that the driver has.
#[test]
fn why_the_buttons_cannot_be_changed() {
    let dir = Dir::new();
    let newer = Setup {
        extended: true,
        ..Setup::default()
    };
    let mut desk = Desk::start(g502(newer, &dir), Some(two_profiles()));
    let said = desk.take_notices();
    let [Notice::Unavailable(why)] = &said[..] else {
        panic!("{said:?}");
    };
    let expected = "stores every change of its DPI";
    assert!(why.len() == 1 && why[0].why.contains(expected), "{why:?}");
    // Said once, although it is opened again each time it wakes up.
    for _ in 0..2 {
        logitech(&desk.sim).act(Sim::Sleep);
        desk.wait(S);
        logitech(&desk.sim).act(Sim::Wake);
        desk.wait(5 * S);
        assert_eq!(desk.take_notices(), [Notice::Offline, Notice::Online]);
    }
    assert_eq!(logitech(&desk.sim).writes(), []);
    desk.stop();
}

/// What the driver tells the user to do has to help while Ratonera runs.
#[test]
fn switched_off_and_on_as_we_said() {
    for again_by_command in [false, true] {
        let dir = Dir::new();
        let sim = g502(telling(true), &dir);
        let mut game = two_profiles();
        game.default_profile = "game".into();
        drop(Desk::start(sim.clone(), Some(game)));
        // Nobody knows any more what the silent buttons did.
        std::fs::remove_dir_all(&dir.0).unwrap();
        let mut desk = Desk::start(sim, Some(two_profiles()));
        let said = desk.take_notices();
        let [Notice::Unavailable(why)] = &said[..] else {
            panic!("{said:?}");
        };
        assert!(why[0].why.contains("off and on"), "{why:?}");

        logitech(&desk.sim).link_messages(!again_by_command);
        logitech(&desk.sim).act(Sim::SwitchOff);
        desk.wait(5 * S);
        logitech(&desk.sim).act(Sim::SwitchOn);
        desk.wait(5 * S);
        let mut said = desk.take_notices();
        if again_by_command {
            // The receiver told us nothing, so somebody has to ask.
            assert_eq!(said, []);
            desk.send(Command::Config(Some(two_profiles())));
            desk.wait(S);
            said = desk.take_notices();
        } else {
            assert_eq!(said.remove(0), Notice::Offline);
            assert_eq!(said.remove(1), Notice::Online);
        }
        let over = Notice::Unavailable(vec![]);
        assert_eq!(said, [over, Notice::InUse(Path::Native)]);
        desk.stop();
        assert_eq!(dir.owed(), 0);
    }
}

/// Nothing is offered for this mouse any more, but its buttons are still silent after a crash, and
/// they stay so. Only the person can end that, and has to hear how.
#[test]
fn a_mouse_without_native_buttons_that_cannot_be_put_back() {
    let mut game = two_profiles();
    game.default_profile = "game".into();
    for fault in [Fault::RequestLost, Fault::Refused(5)] {
        let dir = Dir::new();
        let mut sim = Simulated::g502_x_plus(&dir.0);
        drop(Desk::start(sim.clone(), Some(game.clone())));
        let Device::Logitech { spec, .. } = &mut sim.device else {
            panic!("a generic mouse");
        };
        spec.buttons.clear();
        logitech(&sim).fault(0x8110, 2, 0, 9999, fault);
        let mut desk = Desk::start(sim, None);
        desk.wait(120 * S);
        let said = desk.take_notices();
        let told = said
            .iter()
            .filter(|n| matches!(n, Notice::Problem(why) if why.contains("off and on")));
        assert_eq!(told.count(), 1, "{said:?}");
        assert_eq!(dir.owed(), 1);
    }
}

/// Openings that failed before the mouse fell asleep are over: what comes after it gets as many
/// tries as ever.
#[test]
fn as_many_tries_after_a_sleep() {
    let dir = Dir::new();
    let sim = Simulated::g502_x_plus(&dir.0);
    let mouse = logitech(&sim).clone();
    mouse.fault(0x0003, 0, 0, 9999, Fault::RequestLost);
    // Ten openings or so, both times.
    mouse.script(30 * S, Sim::Sleep);
    let mut desk = Desk::start(sim, Some(two_profiles()));
    desk.wait(60 * S);
    assert!(desk.take_notices().contains(&Notice::Offline));
    mouse.act(Sim::Wake);
    desk.wait(30 * S);
    mouse.clear_faults();
    desk.wait(10 * S);
    let said = desk.take_notices();
    assert!(said.contains(&Notice::InUse(Path::Native)), "{said:?}");
}

/// A bad radio, for longer than anybody tries, and after a crash with silent buttons. Once it is good
/// again, whoever moves the mouse gets it back, and nobody has to save anything for that.
#[test]
fn moved_after_it_was_given_up() {
    let mut game = two_profiles();
    game.default_profile = "game".into();
    for used in [false, true] {
        let dir = Dir::new();
        let sim = g502(telling(true), &dir);
        let found = inside(&sim);
        drop(Desk::start(sim.clone(), Some(game.clone())));
        logitech(&sim).lag(600 * MS);
        let mut desk = Desk::start(sim, used.then(|| game.clone()));
        desk.wait(1200 * S);
        let said = desk.take_notices();
        assert!(matches!(&said[..], [Notice::Problem(_)]), "{said:?}");
        // It lies there, and is left alone.
        let asked = logitech(&desk.sim).requests();
        desk.wait(3600 * S);
        assert_eq!(logitech(&desk.sim).requests(), asked);
        // Moved all the time while nothing gets better, it is asked now and then, and only read.
        for _ in 0..600 {
            desk.sim.moves(1, 0);
            desk.wait(S);
        }
        let asked = logitech(&desk.sim).requests() - asked;
        assert!((10..1000).contains(&asked), "{asked}");
        assert_eq!(desk.take_notices(), []);

        logitech(&desk.sim).lag(Duration::ZERO);
        for action in [Sim::SwitchOff, Sim::SwitchOn] {
            logitech(&desk.sim).act(action);
            desk.wait(60 * S);
        }
        desk.sim.moves(1, 0);
        desk.wait(10 * S);
        let in_use = used.then_some(Notice::InUse(Path::Native));
        let said: Vec<_> = [Notice::Online].into_iter().chain(in_use).collect();
        assert_eq!(desk.take_notices(), said);
        desk.stop();
        assert_eq!((inside(&desk.sim), dir.owed()), (found, 0));
        assert!(logitech(&desk.sim).violations().is_empty());
    }
}

/// The node of a mouse that was just plugged in, before udev has given us permission for it. A new
/// loop then does it, once the permission is there.
#[test]
fn an_input_node_that_cannot_be_opened_yet() {
    struct TooEarly(Simulated);
    impl Access for TooEarly {
        fn native(&mut self, _: Time) -> Option<ratonera_proto::Result<Box<dyn NativeMouse>>> {
            None
        }
        fn generic(&mut self) -> Option<Mouse> {
            self.0.generic()
        }
        fn source(&mut self) -> ratonera_input::Result<Box<dyn EventSource>> {
            Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied).into())
        }
        fn output(&mut self, mouse: &Mouse) -> ratonera_input::Result<Box<dyn VirtualOutput>> {
            self.0.output(mouse)
        }
        fn pointer_settings(&mut self) -> Box<dyn PointerSettings> {
            self.0.pointer_settings()
        }
    }
    let sim = Simulated::any_brand();
    let config = config(vec![profile("one", &[(BTN_SIDE, key(A))])]);
    let access = Box::new(TooEarly(sim.clone()));
    let mut mouse = MouseLoop::new(access, Arc::new(sim.clock.clone()), Some(config));
    let end = sim.run(&mut mouse, S);
    assert!(
        matches!(&end, Err(End::Failed(why)) if why.contains("denied")),
        "{end:?}"
    );
}

/// Known limit, until test P12 tells how to notice it: the DPI that a held DPI shift button has set
/// is taken for the one that the mouse had. It comes right when the mouse goes back to its own
/// profile, if leaving host mode does that (P5).
#[test]
fn the_known_limit_with_dpi_shift_held() {
    for (leaving_loads_profile, afterwards) in [(true, 1200), (false, 800)] {
        let dir = Dir::new();
        let setup = Setup::from(Model {
            leaving_loads_profile,
            ..Model::default()
        });
        let mut desk = Desk::start(g502(setup, &dir), None);
        assert_eq!(logitech(&desk.sim).dpi(), 1200);
        desk.named(&"dpi_shift".into(), true);
        desk.send(Command::Config(Some(two_profiles())));
        desk.named(&"dpi_shift".into(), false);
        assert_eq!(logitech(&desk.sim).dpi(), 800);
        desk.stop();
        assert_eq!((logitech(&desk.sim).dpi(), dir.owed()), (afterwards, 0));
    }
}

/// The buttons do not wait for a polling rate that the mouse does not take back, but the user hears
/// of it, whichever way it is handed back.
#[test]
fn a_report_rate_that_is_not_put_back() {
    let mut fast = two_profiles();
    fast.profiles[0].report_rate_hz = Some(500);
    let lost = |said: &[Notice]| {
        let mut problems = said.iter().filter(|n| matches!(n, Notice::Problem(_)));
        let one = problems.next().cloned();
        assert_eq!(problems.next(), None, "{said:?}");
        matches!(one, Some(Notice::Problem(why)) if why.contains("polling rate"))
    };
    for way in ["not used any more", "stopped", "crashed", "another program"] {
        let dir = Dir::new();
        let setup = Setup::from(Model {
            leaving_loads_profile: false,
            ..Model::default()
        });
        let sim = g502(setup, &dir);
        let mut desk = Desk::start(sim.clone(), Some(fast.clone()));
        desk.take_notices();
        logitech(&sim).fault(0x8060, 2, 0, 9999, Fault::Refused(5));
        match way {
            "not used any more" => desk.send(Command::Config(None)),
            "stopped" => desk.stop(),
            "crashed" => {
                drop(desk);
                desk = Desk::start(sim, Some(two_profiles()));
            }
            _ => {
                for _ in 0..2 {
                    logitech(&sim).act(Sim::foreign_mode(1));
                    desk.wait(3 * S);
                }
            }
        }
        let said = desk.take_notices();
        assert!(lost(&said), "{way}: {said:?}");
        assert_eq!(logitech(&desk.sim).report_rate_hz(), 500);
    }
}

/// The radio was away for minutes just while the mouse changed hands, and the receiver said nothing.
/// It is not asked for ever, but whoever changes something then must not talk to nobody.
#[test]
fn silent_for_minutes_while_it_changes_hands() {
    let ours = || Some(config(vec![profile("a", &[(BTN_SIDE, key(A))])]));
    for back in [false, true] {
        for silent in [100, 160, 300] {
            let dir = Dir::new();
            let sim = g502(telling(true), &dir);
            let found = inside(&sim);
            let mut desk = Desk::start(sim, if back { ours() } else { None });
            for (feature, function) in [(0x0000, 1), (0x8100, 2), (0x8110, 2), (0x2201, 2)] {
                logitech(&desk.sim).fault(feature, function, 0, 9999, Fault::RequestLost);
            }
            desk.send(Command::Config(if back { None } else { ours() }));
            desk.wait(silent * S);
            assert!(desk.take_notices().contains(&Notice::Offline));
            logitech(&desk.sim).clear_faults();
            desk.send(Command::Config(ours()));
            desk.wait(10 * S);
            let said = [Notice::Online, Notice::InUse(Path::Native)];
            assert_eq!(desk.take_notices(), said, "back: {back}, {silent} s");
            desk.click(BTN_SIDE);
            let a_click = [on_keyboard(A, true), on_keyboard(A, false)];
            assert_eq!(desk.received(), a_click);
            desk.stop();
            assert_eq!((inside(&desk.sim), dir.owed()), (found, 0));
        }
    }
}

/// The computer wakes up with a locked screen, and nobody says it a second time: whoever opens the
/// mouse then has to know.
#[test]
fn opened_while_the_screen_is_locked() {
    let dir = Dir::new();
    for sim in [Simulated::any_brand(), g502(telling(true), &dir)] {
        let mut desk = Desk::start(sim, Some(config(vec![profile("a", &[(BTN_SIDE, key(A))])])));
        for command in [
            Command::Rest(true),
            Command::Lock(true),
            Command::Rest(false),
        ] {
            desk.send(command);
        }
        desk.wait(START);
        desk.click(BTN_SIDE);
        assert_eq!(desk.received(), []);
        desk.send(Command::Lock(false));
        desk.click(BTN_SIDE);
        let a_click = [on_keyboard(A, true), on_keyboard(A, false)];
        assert_eq!(desk.received(), a_click);
    }
}

/// The screen locks while a key is held, then the computer sleeps, on both ways to a mouse.
#[test]
fn locked_and_asleep() {
    let dir = Dir::new();
    let a_click = [on_keyboard(A, true), on_keyboard(A, false)];
    for sim in [Simulated::any_brand(), g502(telling(true), &dir)] {
        let mut desk = Desk::start(sim, Some(config(vec![profile("a", &[(BTN_SIDE, key(A))])])));
        desk.button(BTN_SIDE, true);
        assert_eq!(desk.received(), [on_keyboard(A, true)]);
        desk.send(Command::Lock(true));
        assert_eq!(desk.received(), [on_keyboard(A, false)]);
        desk.button(BTN_SIDE, false);
        desk.click(BTN_SIDE);
        assert_eq!(desk.received(), []);
        // The left button goes on, for the password field.
        desk.click(BTN_LEFT);
        assert!(!desk.received().is_empty());
        desk.send(Command::Lock(false));
        desk.click(BTN_SIDE);
        assert_eq!(desk.received(), a_click);

        desk.button(BTN_SIDE, true);
        desk.received();
        desk.send(Command::Rest(true));
        assert_eq!(desk.received(), [on_keyboard(A, false)]);
        assert_eq!(dir.owed(), 0);
        // Nobody listens to it, for as long as it takes.
        desk.wait(3600 * S);
        desk.button(BTN_SIDE, false);
        desk.received();
        desk.send(Command::Rest(false));
        desk.wait(S);
        desk.click(BTN_SIDE);
        assert_eq!(desk.received(), a_click);
    }
}
