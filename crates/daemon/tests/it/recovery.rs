//! Mice that disappear and programs that die.
use crate::common::*;
use ratonera_daemon::simulated::{Device, Simulated};
use ratonera_daemon::{Command, End, Notice};
use ratonera_model::clock::Clock;
use ratonera_model::*;
use ratonera_sim::hidpp::{Action as Sim, Asleep, Fault, Setup, Unknowns};

/// `A` while the side button is held; the front one starts and stops a macro that repeats.
fn holding() -> Config {
    let step = |key| [MacroStep::KeyDown { key }, MacroStep::Delay { ms: 1000 }];
    let toggle = Macro {
        id: "toggle".into(),
        name: "Toggle".into(),
        mode: MacroMode::Toggle,
        steps: step(B).into(),
    };
    let macro_ = Action::Macro {
        id: "toggle".into(),
    };
    Config {
        macros: vec![toggle],
        ..config(vec![profile(
            "one",
            &[(BTN_SIDE, key(A)), (BTN_EXTRA, macro_)],
        )])
    }
}

/// Keys and a click held, and a macro running.
fn hold_everything(desk: &mut Desk) {
    desk.click_first();
    desk.button(BTN_SIDE, true);
    desk.click(BTN_EXTRA);
    desk.button(BTN_LEFT, true);
}

/// How the simulated mouse may behave where nobody knows, with Linux telling which buttons are
/// down and without. The table must be readable: if it is not, the buttons are not offered before
/// the left one was confirmed.
fn setups() -> impl Iterator<Item = (String, Setup)> {
    let readable = Setup::each().into_iter();
    let readable = readable.filter(|(_, s)| s.model.table_readable_onboard);
    readable.flat_map(|(name, setup)| {
        LINUX_TELLS.map(|tells| {
            let setup = Setup {
                kernel_tells: tells,
                ..setup.clone()
            };
            (format!("{name}, Linux tells: {tells}"), setup)
        })
    })
}

/// The real program cannot always ask Linux which buttons are down. The mouse itself tells only
/// about changes, so until the first one a button that Linux sees may be down, and is not silenced.
/// That is the only difference, and only for that one press. A mouse that comes back with our
/// button table has nothing to be silenced.
#[test]
fn the_first_press_is_still_its_own() {
    let ours = || vec![on_keyboard(A, true), on_keyboard(A, false)];
    for (linux_tells, sleep_keeps_table) in [(false, false), (false, true), (true, false)] {
        let check = |desk: &mut Desk, when: &str, silenced: bool| {
            let when = format!("{when}, Linux tells: {linux_tells}, kept: {sleep_keeps_table}");
            desk.received();
            desk.click(BTN_SIDE);
            let first = if linux_tells || silenced {
                ours()
            } else {
                click_of(BTN_SIDE)
            };
            assert_eq!(desk.received(), first, "{when}");
            desk.click(BTN_SIDE);
            assert_eq!(desk.received(), ours(), "{when}");
        };
        let unknowns = Unknowns {
            sleep_keeps_table,
            ..Unknowns::default()
        };
        let setup = Setup {
            unknowns,
            ..telling(linux_tells)
        };
        let dir = Dir::new();
        let sim = g502(setup, &dir);
        let mut desk = Desk::start(sim.clone(), Some(holding()));
        check(&mut desk, "taken over", false);
        let leave = |desk: &mut Desk, away: Sim, back: Sim| {
            logitech(&sim).act(away);
            desk.wait(5 * S);
            logitech(&sim).act(back);
            desk.wait(5 * S);
        };
        leave(&mut desk, Sim::Sleep, Sim::Wake);
        check(&mut desk, "after sleeping", sleep_keeps_table);
        leave(&mut desk, Sim::SwitchOff, Sim::SwitchOn);
        check(&mut desk, "switched off and on", false);
        drop(desk);
        let mut desk = Desk::start(sim, Some(holding()));
        check(&mut desk, "after a crash", false);

        // Linux never sees this one, so it is ours at once.
        desk.send(Command::Config(None));
        desk.send(Command::Config(Some(Config::default())));
        let before = logitech(&desk.sim).dpi();
        desk.named(&"dpi_up".into(), true);
        assert!(logitech(&desk.sim).dpi() > before);
    }
}

#[test]
fn unplugged_with_keys_held() {
    let dir = Dir::new();
    let logitechs = LINUX_TELLS.map(|tells| g502(telling(tells), &dir));
    for sim in [Simulated::any_brand()].into_iter().chain(logitechs) {
        let mut desk = Desk::start(sim, Some(holding()));
        hold_everything(&mut desk);
        let before = desk.received();
        assert_eq!(still_down(&before), [A, B, BTN_LEFT].into());
        desk.sim.unplug();
        assert_eq!(desk.try_wait(S), Err(End::Gone));
        let all = [before, desk.received()].concat();
        assert!(still_down(&all).is_empty());
    }
    // The mouse with a memory is owed its hand-back.
    assert_eq!(dir.owed(), 1);
}

/// Not unplugged: the same loop goes on when the mouse returns.
#[test]
fn switched_off_with_keys_held() {
    for (name, setup) in setups() {
        for told in [true, false] {
            println!("{name}, the receiver tells: {told}");
            let dir = Dir::new();
            let mut desk = Desk::start(g502(setup.clone(), &dir), Some(holding()));
            hold_everything(&mut desk);
            let before = desk.received();
            assert_eq!(still_down(&before), [A, B, BTN_LEFT].into());
            desk.take_notices();
            logitech(&desk.sim).link_messages(told);
            logitech(&desk.sim).act(Sim::SwitchOff);
            // At most two seconds, also if only its silence gives it away.
            desk.wait(2 * S);
            assert_eq!(desk.take_notices(), [Notice::Offline]);
            let all = [before, desk.received()].concat();
            assert!(still_down(&all).is_empty());
            desk.wait(60 * S);
            assert_eq!(desk.received(), [], "the macro goes on without the mouse");

            logitech(&desk.sim).act(Sim::SwitchOn);
            desk.wait(5 * S);
            assert_eq!(desk.take_notices(), [Notice::Online]);
            desk.click_first();
            desk.click(BTN_SIDE);
            assert_eq!(
                desk.received(),
                [on_keyboard(A, true), on_keyboard(A, false)]
            );
            desk.stop();
            assert_eq!(dir.owed(), 0);
        }
    }
}

/// No button is down, so only the macro itself is a reason to ask whether the mouse is there.
#[test]
fn switched_off_silently_while_a_macro_repeats() {
    let dir = Dir::new();
    let mut desk = Desk::start(Simulated::g502_x_plus(&dir.0), Some(holding()));
    logitech(&desk.sim).link_messages(false);
    desk.click_first();
    desk.click(BTN_EXTRA);
    desk.wait(10 * S);
    let before = desk.received();
    assert_eq!(still_down(&before), [B].into());
    logitech(&desk.sim).act(Sim::SwitchOff);
    desk.wait(2 * S);
    assert!(still_down(&[before, desk.received()].concat()).is_empty());
}

#[test]
fn first_used_while_asleep() {
    let dir = Dir::new();
    let mut desk = Desk::start(Simulated::g502_x_plus(&dir.0), None);
    logitech(&desk.sim).act(Sim::Sleep);
    desk.wait(S);
    desk.send(Command::Config(Some(holding())));
    // Long after it stopped trying.
    desk.wait(600 * S);
    assert_eq!(desk.take_notices(), [Notice::Offline]);
    logitech(&desk.sim).act(Sim::Wake);
    desk.wait(5 * S);
    let expected = [Notice::Online, Notice::InUse(Path::Native)];
    assert_eq!(desk.take_notices(), expected);
}

/// In the middle of being taken over, where the driver only fails with "asleep".
#[test]
fn asleep_while_it_is_taken_over() {
    for (name, setup) in setups() {
        for (feature, function) in [(0x8100, 1), (0x8110, 1), (0x8110, 4)] {
            println!("{name}, {feature:#x} function {function}");
            let dir = Dir::new();
            let mut desk = Desk::start(g502(setup.clone(), &dir), None);
            logitech(&desk.sim).fault(feature, function, 0, 1, Fault::First(Sim::Sleep));
            desk.send(Command::Config(Some(holding())));
            desk.wait(600 * S);
            assert_eq!(desk.take_notices(), [Notice::Offline]);
            logitech(&desk.sim).act(Sim::Wake);
            desk.wait(5 * S);
            let expected = [Notice::Online, Notice::InUse(Path::Native)];
            assert_eq!(desk.take_notices(), expected);
            desk.click_first();
            desk.click(BTN_SIDE);
            assert_eq!(
                desk.received(),
                [on_keyboard(A, true), on_keyboard(A, false)]
            );
        }
    }
}

/// It is back before the driver has given up, which forgets what it had to say.
#[test]
fn a_short_sleep_while_it_is_taken_over() {
    let dir = Dir::new();
    let mut desk = Desk::start(Simulated::g502_x_plus(&dir.0), None);
    logitech(&desk.sim).fault(0x8110, 4, 0, 1, Fault::First(Sim::Sleep));
    logitech(&desk.sim).script(desk.sim.clock.now() + S, Sim::Wake);
    desk.send(Command::Config(Some(holding())));
    desk.wait(60 * S);
    let expected = [Notice::Offline, Notice::Online, Notice::InUse(Path::Native)];
    assert_eq!(desk.take_notices(), expected);
}

/// The first try fails because it sleeps, and the next ones for a reason that the user should know.
#[test]
fn a_problem_after_a_short_sleep() {
    let dir = Dir::new();
    let mut desk = Desk::start(Simulated::g502_x_plus(&dir.0), None);
    let mouse = logitech(&desk.sim).clone();
    mouse.fault(0x8110, 4, 0, 1, Fault::First(Sim::Sleep));
    // Not that first write, nor the one that puts the table back.
    mouse.fault(0x8110, 4, 2, 1000, Fault::Refused(5));
    mouse.script(desk.sim.clock.now() + S, Sim::Wake);
    desk.send(Command::Config(Some(holding())));
    desk.wait(60 * S);
    let said = desk.take_notices();
    assert!(
        matches!(
            &said[..],
            [Notice::Offline, Notice::Online, Notice::Problem(_)]
        ),
        "{said:?}"
    );
}

/// The screen is locked, and then no longer.
#[test]
fn everything_is_released_while_it_stays_in_use() {
    let dir = Dir::new();
    let logitechs = LINUX_TELLS.map(|tells| g502(telling(tells), &dir));
    for sim in [Simulated::any_brand()].into_iter().chain(logitechs) {
        let mut desk = Desk::start(sim, Some(holding()));
        desk.click_first();
        desk.button(BTN_SIDE, true);
        desk.click(BTN_EXTRA);
        let before = desk.received();
        assert_eq!(still_down(&before), [A, B].into());
        desk.send(Command::Lock(true));
        let all = [before, desk.received()].concat();
        assert!(still_down(&all).is_empty(), "{:?}", still_down(&all));
        desk.wait(60 * S);
        assert_eq!(desk.received(), [], "the macro goes on");
        // The hand lets go only now, which means nothing any more.
        desk.button(BTN_SIDE, false);
        assert_eq!(desk.received(), []);
        desk.send(Command::Lock(false));
        desk.click(BTN_SIDE);
        assert_eq!(
            desk.received(),
            [on_keyboard(A, true), on_keyboard(A, false)]
        );
        desk.stop();
    }
}

#[test]
fn a_crash_and_a_new_start() {
    for (name, setup) in setups() {
        // With and without wanting to use the mouse afterwards.
        for again in [None, Some(holding())] {
            println!("{name}, used again: {}", again.is_some());
            let dir = Dir::new();
            let sim = g502(setup.clone(), &dir);
            let found = inside(&sim);
            let mut desk = Desk::start(sim, Some(holding()));
            hold_everything(&mut desk);
            let before = desk.received();
            let Desk { sim, mouse, .. } = desk;
            drop(mouse);
            let after: Vec<_> = Desk::start(sim.clone(), None).received();
            // The kernel released our keys. The left click never was ours, and is still held.
            assert_eq!(still_down(&[before, after].concat()), [BTN_LEFT].into());
            for code in [BTN_LEFT, BTN_SIDE] {
                sim.button(&ButtonId::Linux(code), false);
            }
            assert_eq!((inside(&sim), dir.owed()), (found.clone(), 0));

            // Again, now with the start that matters. What the crash left behind must not be
            // taken for the normal state of the mouse.
            drop(Desk::start(sim.clone(), Some(holding())));
            assert_ne!(inside(&sim), found);
            assert_eq!(dir.owed(), 1);
            let mut desk = Desk::start(sim, again.clone());
            desk.click_first();
            desk.click(BTN_SIDE);
            let expected = match &again {
                Some(_) => vec![on_keyboard(A, true), on_keyboard(A, false)],
                None => click_of(BTN_SIDE),
            };
            assert_eq!(desk.received(), expected);
            desk.stop();
            assert_eq!((inside(&desk.sim), dir.owed()), (found, 0));
            assert_eq!(logitech(&desk.sim).violations(), Vec::<String>::new());
        }
    }
}

#[test]
fn a_crash_with_the_mouse_asleep() {
    let crash_then_sleep = |s: &Simulated, m| {
        drop(m);
        logitech(s).act(Sim::Sleep);
    };
    let sleep_then_crash = |s: &Simulated, m| {
        logitech(s).act(Sim::Sleep);
        drop(m);
    };
    for (name, setup) in setups() {
        for again in [None, Some(holding())] {
            for (first, waking) in [(true, Sim::Wake), (false, Sim::press("left"))] {
                println!("{name}, used again: {}, {waking:?}", again.is_some());
                let dir = Dir::new();
                let sim = g502(setup.clone(), &dir);
                let found = inside(&sim);
                let desk = Desk::start(sim.clone(), Some(holding()));
                if first {
                    crash_then_sleep(&sim, desk.mouse);
                } else {
                    sleep_then_crash(&sim, desk.mouse);
                }

                let mut desk = Desk::start(sim, again.clone());
                desk.wait(60 * S);
                if setup.unknowns.asleep != Asleep::Wakes {
                    assert_eq!(desk.take_notices(), [Notice::Offline]);
                    assert_eq!(dir.owed(), 1, "it is on record until it is done");
                    // It is left to sleep, except for one question at the start of each wait.
                    let asked = logitech(&desk.sim).requests();
                    desk.wait(3600 * S);
                    assert!(logitech(&desk.sim).requests() <= asked + 10);
                }
                logitech(&desk.sim).act(waking.clone());
                desk.wait(10 * S);
                logitech(&desk.sim).act(Sim::release("left"));
                desk.click_first();
                desk.click(BTN_SIDE);
                let expected = match &again {
                    Some(_) => vec![on_keyboard(A, true), on_keyboard(A, false)],
                    None => {
                        assert_eq!((inside(&desk.sim), dir.owed()), (found.clone(), 0));
                        click_of(BTN_SIDE)
                    }
                };
                assert_eq!(desk.received(), expected);
                desk.stop();
                assert_eq!((inside(&desk.sim), dir.owed()), (found, 0));
                assert_eq!(logitech(&desk.sim).violations(), Vec::<String>::new());
            }
        }
    }
}

/// The radio loses a few messages just while the mouse is opened. A loop that ended for it would
/// leave the mouse unused, and after a crash with silent buttons.
#[test]
fn trouble_while_it_is_opened() {
    for (feature, function, times, fault) in [
        (0x0003, 0, 3, Fault::RequestLost),
        (0x0003, 0, 3, Fault::ReplyLost),
        (0x0005, 2, 3, Fault::RequestLost),
        // More than one opening puts up with, which takes long enough to say something.
        (0x0003, 0, 24, Fault::RequestLost),
        // More than one, but quickly.
        (0x8100, 0, 30, Fault::Refused(8)),
    ] {
        let is_long = times == 24;
        for crashed in [false, true] {
            for config in [None, Some(holding())] {
                let used = config.is_some();
                println!("{feature:#x}, {fault:?} {times} times, crashed: {crashed}, used: {used}");
                let dir = Dir::new();
                let sim = Simulated::g502_x_plus(&dir.0);
                let found = inside(&sim);
                if crashed {
                    drop(Desk::start(sim.clone(), Some(holding())));
                    assert_eq!(dir.owed(), 1);
                }
                logitech(&sim).fault(feature, function, 0, times, fault.clone());
                let mut desk = Desk::start(sim, config);
                desk.wait(60 * S);
                let mut said = desk.take_notices();
                if is_long {
                    assert!(matches!(said.remove(0), Notice::Problem(_)));
                    assert_eq!(said.remove(0), Notice::Online);
                }
                if used {
                    assert_eq!(said, [Notice::InUse(Path::Native)]);
                    desk.stop();
                    said = desk.take_notices();
                }
                assert_eq!(said, []);
                assert_eq!((inside(&desk.sim), dir.owed()), (found, 0));
            }
        }
    }
}

/// It answers, but never with who it is. The user hears it once and soon, and can try again.
#[test]
fn a_mouse_that_cannot_be_opened() {
    let dir = Dir::new();
    let sim = Simulated::g502_x_plus(&dir.0);
    logitech(&sim).fault(0x0003, 0, 0, 9999, Fault::RequestLost);
    let mut desk = Desk::start(sim, Some(holding()));
    desk.wait(13 * S);
    let said = desk.take_notices();
    assert!(matches!(&said[..], [Notice::Problem(_)]), "{said:?}");
    // Not the end of trying, but the end of talking about it.
    let asked = logitech(&desk.sim).requests();
    desk.wait(45 * S);
    assert!(logitech(&desk.sim).requests() > asked);
    assert_eq!(desk.take_notices(), []);
    let asked = logitech(&desk.sim).requests();
    desk.wait(3600 * S);
    assert_eq!(logitech(&desk.sim).requests(), asked);

    logitech(&desk.sim).clear_faults();
    desk.send(Command::Config(Some(holding())));
    desk.wait(5 * S);
    assert_eq!(desk.take_notices(), [Notice::InUse(Path::Native)]);
}

/// What failed before a long sleep says nothing about the time after it.
#[test]
fn trouble_before_and_after_a_sleep() {
    let dir = Dir::new();
    let sim = Simulated::g502_x_plus(&dir.0);
    let mouse = logitech(&sim).clone();
    mouse.fault(0x0003, 0, 0, 9999, Fault::RequestLost);
    // In the last opening before it would be left alone.
    mouse.script(40 * S, Sim::Sleep);
    let mut desk = Desk::start(sim, Some(holding()));
    desk.wait(60 * S);
    let said = desk.take_notices();
    let expected = matches!(&said[..], [Notice::Problem(_), Notice::Offline]);
    assert!(expected, "{said:?}");
    mouse.clear_faults();
    // Two openings fail and the next one does not.
    mouse.fault(0x0003, 0, 0, 18, Fault::RequestLost);
    mouse.act(Sim::Wake);
    desk.wait(60 * S);
    let said = desk.take_notices();
    let in_use = Notice::InUse(Path::Native);
    let expected =
        matches!(&said[..], [Notice::Problem(_), Notice::Online, last] if *last == in_use);
    assert!(expected, "{said:?}");
}

/// The receiver only repeats that the mouse is there. That is no reason to call it asleep.
#[test]
fn announcing_itself_while_it_is_taken_over() {
    for linux_tells in LINUX_TELLS {
        for (feature, function) in [
            (0x8100, 1),
            (0x8100, 2),
            (0x8100, 4),
            (0x8100, 5),
            (0x8110, 4),
            (0x2201, 2),
            (0x8060, 1),
        ] {
            let dir = Dir::new();
            let sim = g502(telling(linux_tells), &dir);
            let mut desk = Desk::start(sim, None);
            let mouse = logitech(&desk.sim).clone();
            mouse.fault(feature, function, 0, 1, Fault::First(Sim::LinkUp));
            desk.send(Command::Config(Some(holding())));
            desk.wait(5 * S);
            let said = desk.take_notices();
            let when = format!("{feature:#x} function {function}");
            assert_eq!(said, [Notice::InUse(Path::Native)], "{when}");
        }
    }
}

/// Its DPI steps are read before the first change. As long as that fails nothing is taken over, but
/// what an earlier crash left behind does not wait for it.
#[test]
fn trouble_with_its_own_dpi() {
    for (times, crashed) in [(3, false), (3, true), (1000, false), (1000, true)] {
        println!("lost {times} times, crashed: {crashed}");
        let dir = Dir::new();
        let sim = Simulated::g502_x_plus(&dir.0);
        let found = inside(&sim);
        if crashed {
            drop(Desk::start(sim.clone(), Some(holding())));
            assert_ne!(inside(&sim), found);
        }
        logitech(&sim).fault(0x8100, 5, 0, times, Fault::RequestLost);
        let mut desk = Desk::start(sim, Some(holding()));
        desk.wait(15 * S - 500 * MS);
        let said = desk.take_notices();
        assert!(matches!(said[0], Notice::Problem(_)), "{said:?}");
        if times == 3 {
            assert_eq!(said[1..], [Notice::InUse(Path::Native)]);
        } else {
            assert_eq!(said.len(), 1, "{said:?}");
            assert_eq!((inside(&desk.sim), dir.owed()), (found, 0));
        }
    }
}

/// The device file is gone, so nothing is offered here any more, but the restore is still owed.
#[test]
fn trouble_while_it_is_only_put_back() {
    let dir = Dir::new();
    let mut sim = Simulated::g502_x_plus(&dir.0);
    let found = inside(&sim);
    drop(Desk::start(sim.clone(), Some(holding())));
    let Device::Logitech { spec, .. } = &mut sim.device else {
        panic!("a generic mouse");
    };
    spec.buttons.clear();
    logitech(&sim).fault(0x8110, 2, 0, 3, Fault::RequestLost);
    let mut mouse = sim.start(None);
    // The generic path may not have this one.
    sim.run(&mut mouse, 60 * S).unwrap();
    assert_eq!((inside(&sim), dir.owed()), (found, 0));
    let said = mouse.take_notices();
    assert!(matches!(said[..], [Notice::Unavailable(_)]), "{said:?}");
}

/// A click of the mouse's owner before everything is set up starts something, and then the mouse
/// is lost again before it was ever called online. The macro must not go on for ever.
#[test]
fn a_macro_started_before_the_mouse_was_ready() {
    for linux_tells in LINUX_TELLS {
        started_before_ready(linux_tells);
    }
}

fn started_before_ready(linux_tells: bool) {
    let mut started = 0;
    for after in (0..400).step_by(10) {
        println!("clicked {after} ms after waking up, Linux tells: {linux_tells}");
        let dir = Dir::new();
        let sim = g502(telling(linux_tells), &dir);
        let mut desk = Desk::start(sim, Some(holding()));
        logitech(&desk.sim).act(Sim::Sleep);
        desk.wait(10 * S);
        desk.take_notices();
        // Setting the DPI again takes long enough for a whole click.
        logitech(&desk.sim).fault(0x2201, 2, 0, 1, Fault::RequestLost);
        logitech(&desk.sim).act(Sim::Wake);
        desk.wait(after * MS);
        desk.click_first();
        desk.click(BTN_EXTRA);
        let ready = desk.take_notices().contains(&Notice::Online);
        logitech(&desk.sim).act(Sim::SwitchOff);
        desk.wait(3 * S);
        let events = desk.received();
        assert!(still_down(&events).is_empty(), "{events:?}");
        if ready {
            assert_eq!(desk.take_notices(), [Notice::Offline]);
        } else {
            // The user was told when it fell asleep, and nothing else since.
            assert_eq!(desk.take_notices(), []);
            started += usize::from(events.contains(&on_keyboard(B, true)));
        }
        desk.wait(600 * S);
        assert_eq!(desk.received(), [], "the macro goes on without the mouse");
    }
    assert!(started > 0);
}

/// The mouse pressed it, so the mouse releases it, and the next click is ours.
#[test]
fn held_while_it_is_taken_over() {
    for (name, setup) in setups() {
        println!("{name}");
        let dir = Dir::new();
        let mut desk = Desk::start(g502(setup, &dir), None);
        desk.button(BTN_SIDE, true);
        desk.send(Command::Config(Some(holding())));
        desk.wait(2 * S);
        assert_eq!(desk.take_notices(), [Notice::InUse(Path::Native)]);
        assert_eq!(desk.received(), [on_mouse(BTN_SIDE, true)]);
        desk.button(BTN_SIDE, false);
        assert_eq!(desk.received(), [on_mouse(BTN_SIDE, false)]);
        desk.click(BTN_SIDE);
        let ours = [on_keyboard(A, true), on_keyboard(A, false)];
        assert_eq!(desk.received(), ours);
    }
}

#[test]
fn held_while_the_mouse_comes_back() {
    for (name, setup) in setups() {
        for after in [0, 50, 100, 150, 300] {
            println!("{name}, pressed after {after} ms");
            let dir = Dir::new();
            let mut desk = Desk::start(g502(setup.clone(), &dir), Some(holding()));
            logitech(&desk.sim).act(Sim::SwitchOff);
            desk.wait(10 * S);
            logitech(&desk.sim).act(Sim::SwitchOn);
            desk.wait(after * MS);
            desk.button(BTN_SIDE, true);
            desk.wait(3 * S);
            desk.button(BTN_SIDE, false);
            assert!(still_down(&desk.received()).is_empty());
            desk.click(BTN_SIDE);
            let ours = [on_keyboard(A, true), on_keyboard(A, false)];
            assert_eq!(desk.received(), ours);
        }
    }
}

/// Two buttons are down when the mouse comes back. Releasing one must not start the other.
#[test]
fn letting_go_of_one_button_does_not_press_another() {
    for linux_tells in LINUX_TELLS {
        letting_go(linux_tells);
    }
}

fn letting_go(linux_tells: bool) {
    let dir = Dir::new();
    let mut desk = Desk::start(g502(telling(linux_tells), &dir), Some(holding()));
    logitech(&desk.sim).act(Sim::SwitchOff);
    desk.wait(S);
    logitech(&desk.sim).act(Sim::SwitchOn);
    logitech(&desk.sim).act(Sim::press("right"));
    desk.button(BTN_SIDE, true);
    desk.wait(5 * S);
    desk.button(BTN_RIGHT, false);
    desk.button(BTN_SIDE, false);
    let events = desk.received();
    assert!(still_down(&events).is_empty());
    assert!(!events.contains(&on_keyboard(A, true)), "{events:?}");
    desk.click(BTN_SIDE);
    let ours = [on_keyboard(A, true), on_keyboard(A, false)];
    assert_eq!(desk.received(), ours);
}

/// The kernel does it all here.
#[test]
fn a_crash_on_the_generic_path() {
    let mut desk = Desk::start(Simulated::any_brand(), Some(holding()));
    desk.button(BTN_SIDE, true);
    let before = desk.received();
    let Desk { sim, mouse, .. } = desk;
    assert!(is_grabbed(&sim));
    drop(mouse);
    assert!(!is_grabbed(&sim));
    let after = sim.desktop.take();
    assert_eq!(after, [(before[0].0, vec![on_keyboard(A, false).1])]);
    sim.button(&ButtonId::Linux(BTN_SIDE), false);

    let mut desk = Desk::start(sim, Some(holding()));
    desk.received();
    desk.click(BTN_SIDE);
    assert_eq!(
        desk.received(),
        [on_keyboard(A, true), on_keyboard(A, false)]
    );
}

#[test]
fn stopped_while_asleep() {
    let dir = Dir::new();
    let sim = Simulated::g502_x_plus(&dir.0);
    let found = inside(&sim);
    let mut desk = Desk::start(sim, Some(holding()));
    logitech(&desk.sim).act(Sim::Sleep);
    desk.wait(S);
    desk.take_notices();
    desk.stop();
    assert!(matches!(&desk.notices[..], [Notice::Problem(why)] if why.contains("off and on")));
    assert_eq!(dir.owed(), 1);
    logitech(&desk.sim).act(Sim::Wake);
    let desk = Desk::start(desk.sim, None);
    assert_eq!((inside(&desk.sim), dir.owed()), (found, 0));
}

#[test]
fn no_longer_used() {
    let dir = Dir::new();
    let logitechs = LINUX_TELLS.map(|tells| g502(telling(tells), &dir));
    let found = inside(&logitechs[0]);
    for sim in [Simulated::any_brand()].into_iter().chain(logitechs) {
        let mut desk = Desk::start(sim, Some(holding()));
        desk.click_first();
        desk.button(BTN_SIDE, true);
        desk.send(Command::Config(None));
        desk.button(BTN_SIDE, false);
        assert!(still_down(&desk.received()).is_empty());
        desk.click(BTN_SIDE);
        assert_eq!(desk.received(), click_of(BTN_SIDE));
        if desk.sim.path() == Path::Native {
            assert_eq!((inside(&desk.sim), dir.owed()), (found.clone(), 0));
        } else {
            assert!(!is_grabbed(&desk.sim));
        }
        desk.send(Command::Config(Some(holding())));
        desk.click_first();
        desk.click(BTN_SIDE);
        assert_eq!(
            desk.received(),
            [on_keyboard(A, true), on_keyboard(A, false)]
        );
        desk.stop();
    }
}
