//! The Logitech driver against the simulated mouse: crashes, sleep, lost messages, other programs.
use crate::common::*;
use proptest::prelude::*;
use ratonera_input::InputEvent;
use ratonera_model::clock::Clock;
use ratonera_model::clock::{FakeClock, Time};
use ratonera_model::{BTN_SIDE, ButtonId};
use ratonera_proto::hidpp::{HidppMouse, PressedButtons, Transport};
use ratonera_proto::{Desired, Error, NativeEvent, NativeMouse, Result};
use ratonera_sim::hidpp::{Action, Asleep, Fault, Model, Setup, SimTransport};
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::Duration;

fn wish() -> Desired {
    Desired {
        dpi: Some(3200),
        report_rate_hz: Some(500),
        ..handle(&["back"])
    }
}

fn dpi(dpi: u16) -> Desired {
    Desired {
        dpi: Some(dpi),
        ..handle(&[])
    }
}

/// Linux tells which buttons are down, or not.
fn both_kernels(setup: Setup) -> impl Iterator<Item = Setup> {
    [false, true].into_iter().map(move |kernel_tells| Setup {
        kernel_tells,
        ..setup.clone()
    })
}

fn setups() -> impl Iterator<Item = (String, Setup)> {
    let readable = Setup::each().into_iter();
    readable
        .filter(|(_, s)| s.model.table_readable_onboard)
        .flat_map(|(name, setup)| {
            both_kernels(setup).map(move |setup| {
                (
                    format!("{name}, kernel tells: {}", setup.kernel_tells),
                    setup,
                )
            })
        })
}

fn assert_ours(b: &Bench, m: &mut HidppMouse) {
    b.click_first(m);
    assert!(!b.sim.is_on_its_own() && b.sim.is_spied_on());
    assert_eq!((b.sim.dpi(), b.sim.report_rate_hz()), (3200, 500));
    assert_eq!(b.sim.table()[3], 0, "back");
}

// ---- Crashes and the restore that is owed ----

#[test]
fn a_crash_is_settled_by_the_next_start() {
    for spec in every_mouse() {
        let slot_of_side = if spec.id == "g502-x-plus" {
            "back"
        } else {
            "side_back"
        };
        for (name, setup) in setups() {
            println!("{}: {name}", spec.id);
            let b = Bench::new(&spec, setup);
            let found = b.as_found();
            drop(b.taken(handle(&[slot_of_side])));
            assert_ne!(b.as_found(), found);
            assert_eq!(b.owed(), 1);

            let mut m = b.open().unwrap();
            assert!(m.mouse().capabilities.buttons.is_some(), "{:?}", m.limits());
            assert_eq!(b.owed(), 1, "looking is not restoring");
            m.hand_back(b.soon()).unwrap();
            assert_eq!(b.as_found(), found);
            assert_eq!(b.owed(), 0);
            b.press(&mut m, slot_of_side, true);
            b.press(&mut m, slot_of_side, false);
            let click = [true, false].map(|down| InputEvent::key(BTN_SIDE, down));
            assert_eq!(b.received(), click);

            // The same when the next start takes over at once.
            drop(b.taken(handle(&[slot_of_side])));
            let mut m = b.taken(handle(&["right"]));
            m.hand_back(b.soon()).unwrap();
            assert_eq!(b.as_found(), found);
            b.finish();
        }
    }
}

#[test]
fn a_restore_stays_owed_while_the_mouse_is_away() {
    for (name, setup) in setups() {
        println!("{name}");
        let b = Bench::new(&g502(), setup.clone());
        let found = b.as_found();
        let mut m = b.taken(wish());
        b.sim.act(Action::Sleep);
        let started = b.clock.now();
        let left = m.hand_back(started + 5 * S);
        if setup.unknowns.asleep == Asleep::Wakes {
            // Asking woke it, so it could be done.
            left.unwrap();
            assert_eq!(b.as_found(), found);
            continue;
        }
        assert!(matches!(left, Err(Error::Offline)));
        assert!(b.clock.now() <= started + 7 * S);
        assert_eq!(b.owed(), 1);
        drop(m);
        assert!(matches!(b.open(), Err(Error::Offline)));
        assert_eq!(b.owed(), 1);

        b.sim.act(Action::Wake);
        let mut m = b.open().unwrap();
        m.hand_back(b.soon()).unwrap();
        assert_eq!(b.as_found(), found);
        assert_eq!(b.owed(), 0);
        b.finish();
    }
}

#[test]
fn it_comes_back_while_the_hand_back_waits() {
    let b = Bench::new(&g502(), Setup::default());
    let found = b.as_found();
    let mut m = b.taken(wish());
    b.sim.act(Action::Sleep);
    b.sim.script(b.clock.now() + 3 * S, Action::Wake);
    m.hand_back(b.soon()).unwrap();
    assert_eq!((b.as_found(), b.owed()), (found, 0));
    b.finish();
}

/// The mouse leaves at every single moment of taking over and of handing back.
#[test]
fn interrupted_at_any_moment() {
    for action in [Action::Sleep, Action::SwitchOff, Action::Unplug] {
        for (back, setup) in [false, true]
            .into_iter()
            .flat_map(|back| both_kernels(Setup::default()).map(move |setup| (back, setup)))
        {
            for after in 0..150 {
                let b = Bench::new(&g502(), setup.clone());
                let found = b.as_found();
                let mut m = b.open().unwrap();
                if back {
                    m.take_over(wish()).unwrap();
                }
                b.sim.script(b.clock.now() + after * MS, action.clone());
                let done = if back {
                    m.hand_back(b.soon()).map(drop)
                } else {
                    m.take_over(wish())
                };
                b.clock.advance(S);
                // Whatever is not as found must be on record.
                if b.as_found() != found {
                    let what = format!("{action:?} after {after} ms, back: {back}, {done:?}");
                    assert_eq!(b.owed(), 1, "{what}");
                }
                drop(m);
                b.sim.act(match action {
                    Action::Sleep => Action::Wake,
                    Action::SwitchOff => Action::SwitchOn,
                    _ => Action::PlugIn,
                });
                b.open().unwrap().hand_back(b.soon()).unwrap();
                assert_eq!((b.as_found(), b.owed()), (found, 0));
                b.finish();
            }
        }
    }
}

#[test]
fn a_damaged_record() {
    let damage = |b: &Bench| {
        for file in std::fs::read_dir(&b.state).unwrap() {
            std::fs::write(file.unwrap().path(), "{\"mode\":1,\"table\":[0,0,0]").unwrap();
        }
    };
    // The device file knows the table.
    let mut b = Bench::new(&g502(), Setup::default());
    let found = b.as_found();
    let mut spec = g502();
    spec.factory_button_map = Some(b.sim.stock_table());
    b.spec = Some(spec);
    drop(b.taken(wish()));
    damage(&b);
    b.open().unwrap().hand_back(b.soon()).unwrap();
    assert_eq!((b.as_found(), b.owed()), (found.clone(), 0));

    // Nobody knows it: zeros are never written back, and it stays owed until the mouse is fine.
    b.spec = Some(g502());
    drop(b.taken(wish()));
    damage(&b);
    let mut m = b.open().unwrap();
    assert!(matches!(m.hand_back(b.soon()), Err(Error::Invalid(_))));
    assert_eq!(b.owed(), 1);
    assert!(b.sim.is_on_its_own());
    b.sim.act(Action::SwitchOff);
    b.sim.act(Action::SwitchOn);
    m.hand_back(b.soon()).unwrap();
    assert_eq!((b.as_found(), b.owed()), (found, 0));
    b.finish();
}

/// What is owed is filed under who the mouse is. Not knowing it for a moment is not the same as a
/// mouse that never says it.
#[test]
fn its_identity_cannot_be_read_for_a_moment() {
    for (fault, times) in [(Fault::Refused(8), 4), (Fault::RequestLost, 3)] {
        for before_the_crash in [true, false] {
            println!("{fault:?}, before the crash: {before_the_crash}");
            let b = Bench::new(&g502(), Setup::default());
            let found = b.as_found();
            let trouble = || b.sim.fault(0x0003, 0, 0, times, fault.clone());
            if before_the_crash {
                trouble();
            }
            drop(b.taken(wish()));
            b.sim.clear_faults();
            if !before_the_crash {
                trouble();
            }
            b.open().unwrap().hand_back(b.soon()).unwrap();
            assert_eq!((b.as_found(), b.owed()), (found, 0));
            b.finish();
        }
    }
    // If it lasts, that is an error, and nothing was touched.
    let b = Bench::new(&g502(), Setup::default());
    b.sim.fault(0x0003, 0, 0, 99, Fault::Refused(8));
    assert!(matches!(b.open(), Err(Error::Device { code: 8, .. })));
    assert_eq!(b.sim.writes(), []);
}

/// The same for what decides which way the buttons take.
#[test]
fn busy_while_we_look_what_it_can_do() {
    for (feature, function) in [
        (0x8100, 0),
        (0x8110, 0),
        (0x8110, 3),
        (0x2201, 1),
        (0x8060, 0),
        (0x8071, 0),
        (0x8071, 7),
        (0x8081, 0),
    ] {
        let b = Bench::new(&g502(), Setup::default());
        let normal = b.open().unwrap().mouse().capabilities.clone();
        b.sim.fault(feature, function, 0, 4, Fault::Refused(8));
        assert_eq!(b.open().unwrap().mouse().capabilities, normal);
        b.finish();
    }
}

/// Nor is a lost answer a "no", even when the time to wait for a sleeping mouse is over by then.
#[test]
fn lost_while_we_look_what_it_can_do() {
    for (feature, function) in [
        (0x1004, 0),
        (0x1004, 1),
        (0x8100, 0),
        (0x8110, 0),
        (0x8110, 3),
        (0x2201, 1),
        (0x2201, 2),
        (0x8060, 0),
        (0x8071, 0),
        (0x8071, 7),
        (0x8081, 0),
    ] {
        for wait in [S, 5 * S] {
            let b = Bench::new(&g502(), Setup::default());
            let normal = b.open().unwrap();
            b.sim.fault(feature, function, 0, 3, Fault::RequestLost);
            let m = open_wakeable(&b, &Arc::default(), wait).unwrap();
            assert_eq!(m.mouse(), normal.mouse(), "{feature:#06x} {function}");
            assert_eq!(m.battery(), normal.battery());
            assert_eq!(m.limits(), normal.limits());
            b.finish();
        }
    }
    // If it lasts, the reason is the true one, and it does not take for ever.
    let b = Bench::new(&g502(), Setup::default());
    b.sim.fault(0x8110, 3, 0, 99, Fault::RequestLost);
    assert!(matches!(b.open(), Err(Error::Timeout)));
    assert!(b.clock.now() < 15 * S);
    assert_eq!(b.sim.writes(), []);
}

/// Whatever goes wrong and whenever someone wakes us: a mouse that answers is not called asleep.
#[test]
fn woken_while_opening_a_mouse_that_loses_answers() {
    let mut woken = 0;
    for (feature, function) in [(0x0003, 0), (0x8100, 0), (0x2201, 1)] {
        for moment in 1..90 {
            let b = Bench::new(&g502(), Setup::default());
            b.sim.fault(feature, function, 0, 5, Fault::RequestLost);
            let opened = open_wakeable(&b, &Arc::new(AtomicU32::new(moment)), 3 * S);
            let what = format!("{feature:#06x}, woken in wait {moment}");
            assert!(matches!(opened, Ok(_) | Err(Error::Woken)), "{what}");
            woken += u32::from(opened.is_err());
        }
    }
    assert!(woken > 20, "{woken}");
}

/// Every single answer takes long, so asking everything would take most of a minute.
#[test]
fn opening_does_not_take_for_ever() {
    let b = Bench::new(&g502(), Setup::default());
    for spec in [
        0x0000, 0x0001, 0x0003, 0x0005, 0x1004, 0x2201, 0x8060, 0x8100, 0x8110,
    ] {
        for function in 0..6 {
            b.sim.fault(spec, function, 0, 999, Fault::Late(900 * MS));
        }
    }
    for wait in [Duration::ZERO, S, 3600 * S] {
        let start = b.clock.now();
        assert!(matches!(b.open_for(wait), Err(Error::Timeout)));
        assert!(
            b.clock.now() <= start + 13 * S,
            "{:?}",
            b.clock.now() - start
        );
    }
    b.finish();
}

/// The time for trouble starts again after a sleep, or a mouse that wakes much later would have
/// none left. But not for one that comes and goes until the wait is over.
#[test]
fn asleep_in_the_middle_of_a_troubled_opening() {
    let b = Bench::new(&g502(), Setup::default());
    b.sim.fault(0x0003, 0, 0, 5, Fault::RequestLost);
    b.sim.script(5 * S, Action::Sleep);
    b.sim.script(1000 * S, Action::Wake);
    b.open_for(3600 * S).unwrap();
    assert!(b.clock.now() < 1003 * S, "{:?}", b.clock.now());

    let start = b.clock.now();
    for n in 0..1000 {
        b.sim.script(start + n * 120 * MS, Action::Sleep);
        b.sim.script(start + n * 120 * MS, Action::Wake);
    }
    let _ = b.open_for(S);
    assert!(
        b.clock.now() < start + 15 * S,
        "{:?}",
        b.clock.now() - start
    );
    b.finish();
}

#[test]
fn nothing_is_changed_if_it_cannot_be_recorded() {
    let b = Bench::new(&g502(), Setup::default());
    // A file where the folder should be.
    std::fs::write(&b.state, "").unwrap();
    let mut m = b.open();
    if let Ok(m) = &mut m {
        assert!(matches!(m.take_over(wish()), Err(Error::Io(_))));
    }
    assert_eq!(b.sim.writes(), []);
    std::fs::remove_file(&b.state).unwrap();
}

/// A mouse that another program already holds in host mode goes back to that.
#[test]
fn found_in_host_mode() {
    let b = Bench::new(&g502(), Setup::default());
    b.sim.act(Action::foreign_mode(2));
    let found = b.as_found();
    let mut m = b.in_use(wish());
    assert_ours(&b, &mut m);
    m.hand_back(b.soon()).unwrap();
    assert_eq!(b.as_found(), found);
    b.finish();
}

// ---- Faults ----

/// Every request of a whole life goes wrong once in every way. Either it works in spite of that,
/// or the mouse is as it was; nothing in between.
#[test]
fn one_fault_anywhere() {
    let calls: &[(u16, u8)] = &[
        (0x0000, 0),
        (0x0001, 1),
        (0x8100, 1),
        (0x8100, 2),
        (0x8110, 1),
        (0x8110, 2),
        (0x8110, 3),
        (0x8110, 4),
        (0x2201, 2),
        (0x2201, 3),
        (0x8060, 1),
        (0x8060, 2),
    ];
    let mut faults = vec![
        Fault::RequestLost,
        Fault::ReplyLost,
        Fault::Late(500 * MS),
        Fault::Late(1900 * MS),
        Fault::Twice,
        Fault::Ignored,
        Fault::First(Action::Noise(vec![0x11, 1, 2, 3])),
        Fault::First(Action::Noise(vec![0x11; 20])),
        Fault::First(Action::LinkUp),
        Fault::First(Action::press("forward")),
    ];
    faults.extend((1..=9).map(Fault::Refused));
    faults.extend([1, 4, 8, 9].map(Fault::OldError));
    for (feature, function) in calls {
        for fault in &faults {
            // A mouse that says yes to starting or stopping its button reports without doing it:
            // nothing can be read back to notice.
            if *feature == 0x8110 && *function <= 2 && *fault == Fault::Ignored {
                continue;
            }
            for (skip, setup) in
                (0..3).flat_map(|n| both_kernels(Setup::default()).map(move |setup| (n, setup)))
            {
                let what = format!("{feature:#06x} fn {function}, call {skip}, {fault:?}");
                let b = Bench::new(&g502(), setup);
                let found = b.as_found();
                let mut m = b.open().unwrap();
                b.sim.fault(*feature, *function, skip, 1, fault.clone());
                let taken = m.take_over(wish());
                b.sim.clear_faults();
                match &taken {
                    Ok(()) => assert_ours(&b, &mut m),
                    Err(_) => assert_eq!((b.as_found(), b.owed()), (found.clone(), 0), "{what}"),
                }
                // Our wish survives one more round, now while running.
                if taken.is_ok() {
                    m.set_desired(handle(&[]));
                    b.sim.fault(*feature, *function, 0, 1, fault.clone());
                    m.set_desired(wish());
                    b.events(&mut m, 10 * S);
                }
                b.sim.clear_faults();
                b.sim.fault(*feature, *function, skip, 1, fault.clone());
                let _ = m.hand_back(b.soon());
                b.sim.clear_faults();
                b.open().unwrap().hand_back(b.soon()).unwrap();
                assert_eq!((b.as_found(), b.owed()), (found, 0), "{what}");
                assert_eq!(b.sim.violations(), Vec::<String>::new(), "{what}");
            }
        }
    }
}

#[test]
fn a_late_answer_is_not_a_lost_mouse() {
    let b = Bench::new(&g502(), Setup::default());
    let mut m = b.taken(handle(&["back"]));
    b.sim.fault(0x2201, 3, 0, 1, Fault::Late(1900 * MS));
    b.sim.fault(0x0000, 1, 0, 9, Fault::RequestLost);
    m.set_desired(wish());
    assert_eq!(b.events(&mut m, 4 * S), []);
    assert_eq!(b.sim.dpi(), 3200);

    // One that never comes is, and not before two seconds.
    b.sim.clear_faults();
    b.sim.fault(0x2201, 3, 0, 1, Fault::ReplyLost);
    b.sim.fault(0x0000, 1, 0, 20, Fault::RequestLost);
    let asked = b.clock.now();
    m.set_desired(Desired {
        dpi: Some(800),
        ..wish()
    });
    assert_eq!(m.next_event(b.soon()).unwrap(), Some(NativeEvent::Offline));
    // After four quiet seconds one round trip goes to checking where the DPI feature is.
    assert_eq!(b.clock.now(), asked + 2 * S + 9 * MS);
    b.finish();
}

#[test]
fn a_setting_that_fails_does_not_cost_the_buttons() {
    for fault in [Fault::Refused(5), Fault::Ignored] {
        let b = Bench::new(&g502(), Setup::default());
        let mut m = b.in_use(handle(&["back"]));
        b.sim.fault(0x2201, 3, 0, 9, fault);
        m.set_desired(wish());
        let events = b.events(&mut m, 20 * S);
        assert!(matches!(&events[..], [NativeEvent::Failed(why)] if why.contains("DPI")));
        assert_eq!(b.sim.report_rate_hz(), 500);
        assert_eq!(b.press(&mut m, "back", true), [button("back", true)]);
        b.press(&mut m, "back", false);
        // Another value gets another chance.
        b.sim.clear_faults();
        m.set_desired(Desired {
            dpi: Some(1600),
            ..wish()
        });
        assert_eq!(b.events(&mut m, S), []);
        assert_eq!(b.sim.dpi(), 1600);
        b.finish();
    }
}

/// Bad luck several times in a row is not the mouse refusing the value.
#[test]
fn a_setting_that_gets_lost_again_and_again() {
    for (feature, function) in [
        (0x2201, 2),
        (0x2201, 3),
        (0x8060, 1),
        (0x8060, 2),
        (0x8110, 4),
    ] {
        for (fault, times) in [(Fault::RequestLost, 4), (Fault::Refused(8), 6)] {
            let b = Bench::new(&g502(), Setup::default());
            let mut m = b.in_use(handle(&[]));
            b.sim.fault(feature, function, 0, times, fault);
            m.set_desired(wish());
            assert_eq!(b.events(&mut m, 30 * S), []);
            assert_ours(&b, &mut m);
            b.finish();
        }
    }
}

/// While the mouse sleeps, its slot gets another one, which keeps its features elsewhere.
#[test]
fn another_mouse_in_the_same_slot() {
    let b = Bench::new(&g502(), Setup::default());
    let mut m = b.taken(wish());
    b.sim.act(Action::Replace(99));
    let writes = b.sim.writes().len();
    let end = loop {
        match m.next_event(b.soon()) {
            Ok(Some(_)) => {}
            other => break other,
        }
    };
    assert!(matches!(end, Err(Error::Gone)));
    assert_eq!(b.sim.writes().len(), writes);
    drop(m);
    // The first mouse is still owed its restore; the new one is not touched by that.
    assert_eq!(b.owed(), 1);
    let found = b.as_found();
    let mut other = b.open().unwrap();
    other.hand_back(b.soon()).unwrap();
    assert_eq!((b.as_found(), b.owed()), (found, 1));
    b.finish();
}

/// The same, but the receiver does not say that the first one left, and a request is on its way:
/// by then everything before the lost one is done. No program could know about another mouse while
/// the message about it is still in the air, and nobody changes mice in those 9 ms.
/// Whatever is at the old index in the new mouse, a firmware update for example, gets nothing.
#[test]
fn another_mouse_while_a_request_is_on_its_way() {
    for seed in 2..200 {
        for (feature, function) in [(0x8110, 4), (0x2201, 3)] {
            for told in [true, false] {
                let b = Bench::new(&g502(), Setup::default());
                let mut m = b.in_use(handle(&["back", "right"]));
                b.sim.link_messages(false);
                b.sim.fault(feature, function, 0, 1, Fault::RequestLost);
                m.set_desired(wish());
                let now = b.clock.now();
                b.sim.script(now + 60 * MS, Action::Replace(seed));
                if told {
                    let link_up = vec![0x10, 1, 0x41, 0x04, 0x22, 0, 0];
                    b.sim.script(now + 61 * MS, Action::Noise(link_up));
                }
                while matches!(m.next_event(now + 20 * S), Ok(Some(_))) {}
                let what = format!("seed {seed}, {feature:#06x}, told: {told}");
                assert_eq!(b.sim.violations(), Vec::<String>::new(), "{what}");
            }
        }
    }
}

/// Nobody said a word about it, and we asked nothing meanwhile.
#[test]
fn another_mouse_behind_our_back() {
    for seed in 2..200 {
        let b = Bench::new(&g502(), Setup::default());
        let mut m = b.taken(handle(&["back"]));
        b.sim.link_messages(false);
        b.events(&mut m, 10 * S);
        b.sim.act(Action::Replace(seed));
        while matches!(m.next_event(b.clock.now() + 10 * S), Ok(Some(_))) {}
        m.set_desired(wish());
        while matches!(m.next_event(b.clock.now() + 10 * S), Ok(Some(_))) {}
        assert_eq!(b.sim.violations(), Vec::<String>::new(), "seed {seed}");
    }
}

#[test]
fn unplugged() {
    let b = Bench::new(&g502(), Setup::default());
    let mut m = b.taken(wish());
    b.sim.act(Action::Unplug);
    assert!(matches!(m.next_event(b.soon()), Err(Error::Gone)));
    assert!(m.hand_back(b.soon()).is_err());
    assert_eq!(b.owed(), 1);
}

// ---- Sleep and reconnecting ----

#[test]
fn everything_is_in_force_again_after_sleep_and_power_off() {
    for (name, setup) in setups() {
        for link_messages in [true, false] {
            for (down, up) in [
                (Action::Sleep, Action::Wake),
                (Action::Sleep, Action::press("left")),
                (Action::SwitchOff, Action::SwitchOn),
            ] {
                println!("{name}, link messages: {link_messages}, {down:?}, {up:?}");
                let b = Bench::new(&g502(), setup.clone());
                let mut m = b.in_use(wish());
                b.sim.link_messages(link_messages);
                b.sim.act(down.clone());
                let offline = b.events(&mut m, 60 * S);
                b.sim.act(up.clone());
                let events = [offline, b.events(&mut m, 10 * S)].concat();
                if link_messages {
                    assert_eq!(events, [NativeEvent::Offline, NativeEvent::Online]);
                }
                assert_ours(&b, &mut m);
                assert_eq!(b.press(&mut m, "left", false), []);
                assert_eq!(b.press(&mut m, "back", true), [button("back", true)]);
                assert_eq!(b.press(&mut m, "back", false), [button("back", false)]);
                b.finish();
            }
        }
    }
}

/// The button that wakes the mouse must not fire an action halfway through.
#[test]
fn waking_with_a_button() {
    for (name, setup) in setups() {
        println!("{name}");
        let b = Bench::new(&g502(), setup);
        let mut m = b.in_use(wish());
        b.sim.act(Action::Sleep);
        b.events(&mut m, 10 * S);
        b.sim.act(Action::press("back"));
        assert_eq!(b.events(&mut m, 5 * S), [NativeEvent::Online]);
        assert_eq!(b.press(&mut m, "back", false), []);
        assert_eq!(b.press(&mut m, "back", true), [button("back", true)]);
        assert_eq!(b.press(&mut m, "back", false), [button("back", false)]);
        b.finish();
    }
}

#[test]
fn a_mouse_that_goes_silent_with_a_button_down() {
    let b = Bench::new(&g502(), Setup::default());
    let mut m = b.in_use(wish());
    b.sim.link_messages(false);
    assert_eq!(b.press(&mut m, "back", true), [button("back", true)]);
    // Held for a long time, and nothing wrong with that.
    assert_eq!(b.events(&mut m, 60 * S), []);
    b.sim.act(Action::SwitchOff);
    let off = b.clock.now();
    assert_eq!(m.next_event(b.soon()).unwrap(), Some(NativeEvent::Offline));
    assert!(b.clock.now() <= off + 2 * S);
    b.finish();
}

/// A macro that repeats could otherwise go on for ever after the mouse is switched off.
#[test]
fn a_mouse_that_goes_silent_while_a_macro_repeats() {
    let b = Bench::new(&g502(), Setup::default());
    let mut m = b.taken(wish());
    b.sim.link_messages(false);
    let quiet = b.sim.requests();
    assert_eq!(b.events(&mut m, 60 * S), []);
    assert_eq!(b.sim.requests(), quiet, "nothing is asked for no reason");
    m.set_desired(Desired {
        watch: true,
        ..wish()
    });
    assert_eq!(b.events(&mut m, 60 * S), []);
    b.sim.act(Action::SwitchOff);
    let off = b.clock.now();
    assert_eq!(m.next_event(b.soon()).unwrap(), Some(NativeEvent::Offline));
    assert!(b.clock.now() <= off + 2 * S);
    b.finish();
}

/// Presses are ours as soon as the table is, even while the rest of the setup still runs.
#[test]
fn lost_again_before_it_was_set_up() {
    let b = Bench::new(&g502(), Setup::default());
    let mut m = b.in_use(wish());
    b.sim.act(Action::Sleep);
    assert_eq!(b.events(&mut m, S), [NativeEvent::Offline]);
    b.sim.fault(0x2201, 2, 0, 1, Fault::RequestLost);
    b.sim.act(Action::Wake);
    assert_eq!(b.events(&mut m, 500 * MS), []);
    assert_eq!(b.press(&mut m, "back", true), [button("back", true)]);
    b.sim.act(Action::SwitchOff);
    assert_eq!(b.events(&mut m, S), [NativeEvent::Offline]);
    b.finish();
}

/// Restarted so quickly that nobody noticed it leaving.
#[test]
fn restarted_with_a_button_down() {
    let b = Bench::new(&g502(), Setup::default());
    let mut m = b.in_use(wish());
    b.press(&mut m, "back", true);
    b.sim.link_messages(false);
    b.sim.act(Action::SwitchOff);
    b.sim.act(Action::SwitchOn);
    assert_eq!(b.events(&mut m, S), [button("back", false)]);
    assert_ours(&b, &mut m);
    b.finish();
}

#[test]
fn a_storm_of_link_messages_writes_nothing() {
    let b = Bench::new(&g502(), Setup::default());
    let mut m = b.in_use(wish());
    b.press(&mut m, "back", true);
    let writes = b.sim.writes().len();
    for n in 0..50 {
        b.sim.script(b.clock.now() + n * 7 * MS, Action::LinkUp);
    }
    assert_eq!(b.events(&mut m, 5 * S), []);
    // Only the button reports are started again: they cannot be read back.
    assert!(
        b.sim.writes()[writes..]
            .iter()
            .all(|w| (w.0, w.1) == (0x8110, 1))
    );
    assert_eq!(b.press(&mut m, "back", false), [button("back", false)]);
    b.finish();
}

/// The receiver may say at any moment that the link is up. The mouse did not go anywhere, so
/// nobody may hear that it is asleep.
#[test]
fn announcing_itself_is_not_leaving() {
    for after in 0..80 {
        for in_between in [1, 20] {
            println!("after {after} ms, and again {in_between} ms later");
            let b = Bench::new(&g502(), Setup::default());
            let found = b.as_found();
            let again = || {
                let now = b.clock.now();
                b.sim.script(now + after * MS, Action::LinkUp);
                b.sim
                    .script(now + (after + in_between) * MS, Action::LinkUp);
                b.sim.act(Action::LinkUp);
            };
            let settled = |m: &mut HidppMouse| assert_eq!(b.events(m, S), []);
            again();
            let mut m = b.open_for(Duration::ZERO).unwrap();
            settled(&mut m);
            again();
            assert_eq!(m.own_dpi().unwrap().unwrap().stages.len(), 5);
            settled(&mut m);
            again();
            m.take_over(wish()).unwrap();
            settled(&mut m);
            assert_ours(&b, &mut m);
            again();
            m.take_over(wish()).unwrap();
            settled(&mut m);
            again();
            m.hand_back(b.soon()).unwrap();
            settled(&mut m);
            assert_eq!((b.as_found(), b.owed()), (found, 0));
            b.finish();
        }
    }
    // The requests during which this was seen first.
    for (feature, function) in [
        (0x8100, 1),
        (0x8100, 2),
        (0x2201, 2),
        (0x8060, 1),
        (0x8110, 4),
    ] {
        let b = Bench::new(&g502(), Setup::default());
        let mut m = b.open().unwrap();
        let again = Fault::First(Action::LinkUp);
        b.sim.fault(feature, function, 0, 1, again);
        m.take_over(wish()).unwrap();
        assert_eq!(b.events(&mut m, S), []);
        assert_ours(&b, &mut m);
        b.finish();
    }
}

/// If it never stops, that is trouble, but not sleep. And it ends. Depending on how often it comes,
/// nothing gets done at all, or not even who the mouse is, or everything.
#[test]
fn announcing_itself_without_end() {
    let mut failed = [0; 4];
    for every in (1..20).map(|n| n * n * 3 * MS) {
        println!("every {every:?}");
        let b = Bench::new(&g502(), Setup::default());
        let found = b.as_found();
        let storm = || {
            let (start, mut at) = (b.clock.now(), Duration::ZERO);
            while at < 60 * S {
                b.sim.script(start + at, Action::LinkUp);
                at += every;
            }
        };
        let mut check = |which: usize, start: Time, done: Option<Error>| {
            assert!(
                b.clock.now() <= start + 20 * S,
                "{which}: {:?}",
                b.clock.now() - start
            );
            assert!(
                !matches!(done, Some(Error::Offline | Error::Gone)),
                "{which}"
            );
            failed[which] += u32::from(done.is_some());
            b.clock.advance(100 * S);
        };
        storm();
        check(0, b.clock.now(), b.open().err());
        let mut m = b.open().unwrap();
        storm();
        check(1, b.clock.now(), m.own_dpi().err());
        storm();
        let start = b.clock.now();
        let taken = m.take_over(wish());
        if taken.is_err() {
            assert_eq!((b.as_found(), b.owed()), (found.clone(), 0));
        }
        check(2, start, taken.err());
        m.take_over(wish()).unwrap();
        storm();
        let start = b.clock.now();
        let back = m.hand_back(b.soon());
        assert_eq!(b.owed(), usize::from(back.is_err()));
        check(3, start, back.err());
        m.hand_back(b.soon()).unwrap();
        assert_eq!((b.as_found(), b.owed()), (found, 0));
        b.finish();
    }
    assert!(failed.iter().all(|n| (1..19).contains(n)), "{failed:?}");
}

/// Who it is has to be asked again after such a message, and those answers can get lost too.
#[test]
fn announcing_itself_and_losing_answers() {
    for (fault, times) in [(Fault::RequestLost, 3), (Fault::Refused(8), 4)] {
        for later in [false, true] {
            println!("{fault:?}, after the first change: {later}");
            let b = Bench::new(&g502(), Setup::default());
            let mut m = b.open().unwrap();
            b.sim.fault(0x0003, 0, 0, times, fault.clone());
            if later {
                b.sim.fault(0x8110, 1, 0, 1, Fault::First(Action::LinkUp));
            } else {
                b.sim.act(Action::LinkUp);
            }
            m.take_over(wish()).unwrap();
            assert_ours(&b, &mut m);
            b.finish();
        }
    }
}

/// What announced itself may be another mouse, and that one is not ours to change. The message needs
/// 2 ms to reach us; nobody exchanges a mouse in less.
#[test]
fn another_mouse_just_before_it_is_taken_over() {
    // Since the message about it has arrived.
    for wait in [9, 12, 50] {
        let b = Bench::new(&g502(), Setup::default());
        let mut m = b.open().unwrap();
        b.sim.act(Action::Replace(99));
        b.clock.advance(wait * MS);
        assert!(matches!(m.own_dpi(), Err(Error::Gone | Error::Offline)));
        assert!(matches!(m.take_over(wish()), Err(Error::Gone)));
        assert_eq!((b.sim.writes(), b.owed()), (vec![], 0));
        b.finish();
    }
}

/// Lost answers to "where do you keep the feature that says you restarted?" are no "nowhere".
#[test]
fn a_restart_is_noticed_although_answers_got_lost() {
    let b = Bench::new(&g502(), Setup::default());
    let mut m = b.open().unwrap();
    // The only feature that `open` does not look for.
    b.sim.fault(0x0000, 0, 0, 3, Fault::RequestLost);
    m.take_over(wish()).unwrap();
    b.sim.link_messages(false);
    b.sim.act(Action::SwitchOff);
    b.sim.act(Action::SwitchOn);
    assert_eq!(b.events(&mut m, 5 * S), []);
    assert_ours(&b, &mut m);
    b.finish();
}

// ---- A kernel or a mouse that misbehaves ----

/// The simulated mouse on a node that fails when told to, and that counts.
struct Flawed {
    inner: SimTransport,
    /// Requests until `send` starts to fail.
    good: Arc<AtomicU32>,
    /// Only one fails, and then all is well.
    once: bool,
}

impl Transport for Flawed {
    fn is_simulated(&self) -> bool {
        true
    }

    fn send(&mut self, report: &[u8]) -> Result<()> {
        let good = self.good.load(Relaxed);
        if good == 0 {
            if self.once {
                self.good.store(u32::MAX, Relaxed);
            }
            // EPROTO
            return Err(Error::Io(std::io::Error::from_raw_os_error(71)));
        }
        self.good.store(good - 1, Relaxed);
        self.inner.send(report)
    }

    fn recv(&mut self, deadline: Time) -> Result<Option<Vec<u8>>> {
        self.inner.recv(deadline)
    }
}

fn open_flawed(b: &Bench, good: &Arc<AtomicU32>, once: bool) -> Result<HidppMouse> {
    let transport = Flawed {
        inner: b.sim.connect(),
        good: good.clone(),
        once,
    };
    HidppMouse::open(
        Box::new(transport),
        Arc::new(b.clock.clone()),
        b.sim.id(),
        b.sim.device(),
        b.spec.clone(),
        b.state.clone(),
        b.soon(),
    )
}

#[test]
fn a_node_that_starts_to_fail() {
    let good = Arc::new(AtomicU32::new(9999));
    let b = Bench::new(&g502(), Setup::default());
    let found = b.as_found();
    let mut m = open_flawed(&b, &good, false).unwrap();
    m.take_over(handle(&["back"])).unwrap();
    good.store(0, Relaxed);
    m.set_desired(wish());
    assert!(matches!(m.next_event(b.soon()), Err(Error::Io(_))));
    assert!(matches!(m.hand_back(b.soon()), Err(Error::Io(_))));
    assert_eq!(b.owed(), 1);
    // It was only for a moment.
    good.store(9999, Relaxed);
    m.hand_back(b.soon()).unwrap();
    assert_eq!((b.as_found(), b.owed()), (found, 0));
    b.finish();
}

/// A single write that fails, as USB can make it, costs no more than a message lost on the radio.
#[test]
fn one_write_that_fails() {
    let mut last = 0;
    for good in 0.. {
        let left = Arc::new(AtomicU32::new(good));
        let b = Bench::new(&g502(), Setup::default());
        let found = b.as_found();
        let mut m = open_flawed(&b, &left, true).unwrap();
        m.take_over(wish()).unwrap();
        if left.load(Relaxed) < 9999 {
            last = good;
            break;
        }
        assert_ours(&b, &mut m);
        m.hand_back(b.soon()).unwrap();
        assert_eq!((b.as_found(), b.owed()), (found, 0), "write {good}");
        b.finish();
    }
    assert!(last > 30, "{last}");

    let good = Arc::new(AtomicU32::new(u32::MAX));
    let b = Bench::new(&g502(), Setup::default());
    let mut m = open_flawed(&b, &good, true).unwrap();
    m.take_over(wish()).unwrap();
    for dpi in [800, 1600] {
        good.store(0, Relaxed);
        m.set_desired(Desired {
            dpi: Some(dpi),
            ..wish()
        });
        assert_eq!(b.events(&mut m, S), []);
        assert_eq!(b.sim.dpi(), dpi);
    }
    b.finish();
}

/// Without 0x0001 no index can be checked. That must end, not ask for ever.
#[test]
fn a_device_without_a_list_of_features() {
    let setup = Setup {
        without: vec![0x0001],
        ..Setup::default()
    };
    let b = Bench::new(&g502(), setup);
    let good = Arc::new(AtomicU32::new(50));
    let opened = open_flawed(&b, &good, false);
    assert!(matches!(opened, Err(Error::Unsupported(_))));
    b.finish();
}

/// The buttons are what matters. A DPI that cannot be read must not keep the mouse from them.
#[test]
fn a_setting_that_fails_while_handing_back() {
    for (feature, function) in [(0x2201, 2), (0x2201, 3), (0x8060, 1), (0x8060, 2)] {
        for fault in [Fault::Refused(5), Fault::RequestLost] {
            let b = Bench::new(&g502(), Setup::default());
            let found = b.as_found();
            let mut m = b.taken(wish());
            b.sim.fault(feature, function, 0, 99, fault);
            m.hand_back(b.clock.now() + 20 * S).unwrap();
            assert_eq!((b.as_found(), b.owed()), (found, 0));
            b.finish();
        }
    }
}

// ---- Being woken ----

/// The simulated mouse, of which a wait can end early, as with a real one after `Waker::wake`.
struct Wakeable {
    inner: SimTransport,
    clock: FakeClock,
    /// How many waits from now, starting with 1; 0 for never.
    wake_in: Arc<AtomicU32>,
    /// Woken in the very moment in which the wait is over anyway.
    at_the_end: bool,
    woken: bool,
}

impl Transport for Wakeable {
    fn is_simulated(&self) -> bool {
        true
    }

    fn send(&mut self, report: &[u8]) -> Result<()> {
        self.inner.send(report)
    }

    fn recv(&mut self, deadline: Time) -> Result<Option<Vec<u8>>> {
        self.woken = false;
        if deadline <= self.clock.now() {
            return self.inner.recv(deadline);
        }
        let left = self.wake_in.load(Relaxed);
        if self.at_the_end {
            let heard = self.inner.recv(deadline)?;
            if heard.is_none() {
                self.wake_in.store(left.saturating_sub(1), Relaxed);
                self.woken = left == 1;
            }
            return Ok(heard);
        }
        self.wake_in.store(left.saturating_sub(1), Relaxed);
        if left == 1 {
            self.woken = true;
            return Ok(None);
        }
        self.inner.recv(deadline)
    }

    fn woken(&mut self) -> bool {
        self.woken
    }

    fn pressed(&mut self) -> Option<PressedButtons> {
        self.inner.pressed()
    }
}

fn open_wakeable(b: &Bench, wake_in: &Arc<AtomicU32>, wait: Duration) -> Result<HidppMouse> {
    open_woken(b, wake_in, wait, false)
}

fn open_woken(
    b: &Bench,
    wake_in: &Arc<AtomicU32>,
    wait: Duration,
    at_the_end: bool,
) -> Result<HidppMouse> {
    let transport = Wakeable {
        inner: b.sim.connect(),
        clock: b.clock.clone(),
        wake_in: wake_in.clone(),
        at_the_end,
        woken: false,
    };
    let clock = Arc::new(b.clock.clone());
    let (id, device, state) = (b.sim.id(), b.sim.device(), b.state.clone());
    let deadline = b.clock.now() + wait;
    let spec = b.spec.clone();
    HidppMouse::open(
        Box::new(transport),
        clock,
        id,
        device,
        spec,
        state,
        deadline,
    )
}

#[test]
fn woken_at_any_moment() {
    let wake_in = Arc::new(AtomicU32::new(0));
    let mut early = 0;
    for moment in 1..60 {
        let b = Bench::new(&g502(), Setup::default());
        let found = b.as_found();
        let mut m = open_wakeable(&b, &wake_in, 5 * S).unwrap();
        wake_in.store(moment, Relaxed);
        m.take_over(wish()).unwrap();
        assert_ours(&b, &mut m);
        wake_in.store(moment, Relaxed);
        m.set_desired(handle(&["forward"]));
        // Whoever waits is told once, and nothing is forgotten.
        let end = b.clock.now() + 200 * MS;
        while b.clock.now() < end {
            assert_eq!(m.next_event(end).unwrap(), None);
            early += u32::from(b.clock.now() < end);
        }
        wake_in.store(0, Relaxed);
        assert_eq!(b.press(&mut m, "forward", true), [button("forward", true)]);
        assert_eq!(
            b.press(&mut m, "forward", false),
            [button("forward", false)]
        );
        wake_in.store(moment, Relaxed);
        m.hand_back(b.soon()).unwrap();
        assert_eq!((b.as_found(), b.owed()), (found, 0));
        wake_in.store(0, Relaxed);
        b.finish();
    }
    assert!(early > 0, "no wait ended early");
}

/// While a button is held the driver asks every second whether the mouse is there. A wake-up in
/// the moment when that is due must not be taken for the end of the wait.
#[test]
fn woken_when_something_else_is_due_too() {
    for moment in 1..6 {
        let b = Bench::new(&g502(), Setup::default());
        let wake_in = Arc::new(AtomicU32::new(0));
        let mut m = open_woken(&b, &wake_in, 5 * S, true).unwrap();
        m.take_over(handle(&["back"])).unwrap();
        b.click_first(&mut m);
        assert_eq!(b.press(&mut m, "back", true), [button("back", true)]);
        wake_in.store(moment, Relaxed);
        let start = b.clock.now();
        assert_eq!(m.next_event(start + 600 * S).unwrap(), None);
        assert!(b.clock.now() < start + 10 * S, "{:?}", b.clock.now());
        b.finish();
    }
}

/// Otherwise nobody could stop a program that waits for a mouse to wake up. Only when the time is
/// over is the mouse called asleep.
#[test]
fn woken_while_opening_a_mouse_that_sleeps() {
    let b = Bench::new(&g502(), Setup::default());
    b.sim.act(Action::Sleep);
    let wake_in = Arc::new(AtomicU32::new(0));
    let waits = |moment| {
        wake_in.store(moment, Relaxed);
        let before = b.clock.now();
        let opened = open_wakeable(&b, &wake_in, 3600 * S);
        match moment {
            0 => assert!(matches!(opened, Err(Error::Offline))),
            _ => assert!(matches!(opened, Err(Error::Woken))),
        }
        b.clock.now() - before
    };
    assert_eq!(waits(0), 3600 * S);
    assert_eq!(waits(1), Duration::ZERO);
    // While it asks whether the mouse is there, and in the long wait that follows.
    assert!((2..9).all(|moment| waits(moment) < 3 * S));
}

/// The same when it falls asleep only after we were woken, in the middle of asking it things.
#[test]
fn woken_while_opening_a_mouse_that_falls_asleep() {
    let mut asleep = 0;
    for after in [1, 5, 10, 20, 40] {
        for moment in 1..50 {
            let b = Bench::new(&g502(), Setup::default());
            b.sim.script(after * MS, Action::Sleep);
            let wake_in = Arc::new(AtomicU32::new(moment));
            let opened = open_wakeable(&b, &wake_in, 3600 * S);
            if wake_in.load(Relaxed) == 0 {
                let what = format!("asleep after {after} ms, woken in wait {moment}");
                assert!(b.clock.now() < 10 * S, "{what}");
                assert!(matches!(opened, Ok(_) | Err(Error::Woken)), "{what}");
                asleep += u32::from(opened.is_err());
            }
        }
    }
    assert!(asleep > 20, "{asleep}");
}

// ---- Other programs ----

#[test]
fn another_program_is_undone_once() {
    let b = Bench::new(&g502(), Setup::default());
    let found = b.as_found();
    let mut m = b.in_use(wish());
    // Like Solaar after a connection: several settings in a row are one visit.
    b.sim.act(Action::foreign_mode(1));
    b.sim.act(Action::Foreign {
        feature: 0x2201,
        function: 3,
        params: vec![0, 0x03, 0x20],
        software: 0x0B,
    });
    b.sim
        .script(b.clock.now() + 200 * MS, Action::foreign_mode(1));
    assert_eq!(b.events(&mut m, 5 * S), [NativeEvent::Interfered]);
    assert_ours(&b, &mut m);

    // Again: we stop, with every button as it was.
    b.press(&mut m, "back", true);
    b.sim.act(Action::foreign_mode(1));
    // The release comes first, and handing the mouse back only after it was heard: somebody may hold
    // the movement of the mouse until then.
    let (soon, writes) = (b.soon(), b.sim.writes());
    assert_eq!(m.next_event(soon).unwrap(), Some(button("back", false)));
    assert_eq!(b.sim.writes(), writes);
    let events = b.events(&mut m, 5 * S);
    let [NativeEvent::Stopped { why, .. }] = &events[..] else {
        panic!("{events:?}");
    };
    assert!(why.contains("another app"));
    assert_eq!((b.as_found(), b.owed()), (found, 0));
    let requests = b.sim.requests();
    b.sim.act(Action::foreign_mode(2));
    b.events(&mut m, 60 * S);
    assert_eq!(b.sim.requests(), requests);
    b.finish();
}

/// Whoever holds the movement of the mouse has to hear of it before that, also if there is no button
/// to be reported up. Then the next call does it, whichever it is.
#[test]
fn giving_up_is_said_before_the_mouse_is_handed_back() {
    let stopped = || {
        let b = Bench::new(&g502(), Setup::default());
        let found = b.as_found();
        let mut m = b.in_use(wish());
        b.sim.act(Action::foreign_mode(1));
        assert_eq!(b.events(&mut m, 5 * S), [NativeEvent::Interfered]);
        b.sim.act(Action::foreign_mode(1));
        let (soon, writes) = (b.soon(), b.sim.writes());
        let said = m.next_event(soon).unwrap();
        assert!(
            matches!(said, Some(NativeEvent::Stopped { .. })),
            "{said:?}"
        );
        assert_eq!(b.sim.writes(), writes);
        (b, m, found)
    };
    let (b, mut m, found) = stopped();
    assert_eq!(b.events(&mut m, S), []);
    assert_eq!((b.as_found(), b.owed()), (found, 0));
    b.finish();

    let (b, mut m, found) = stopped();
    m.hand_back(b.soon()).unwrap();
    assert_eq!((b.as_found(), b.owed()), (found, 0));
    b.finish();

    let (b, mut m, _) = stopped();
    m.take_over(wish()).unwrap();
    assert_eq!(b.events(&mut m, 5 * S), []);
    assert_ours(&b, &mut m);
    b.finish();

    // It does not work, and is still owed.
    let (b, mut m, _) = stopped();
    b.sim.fault(0x8100, 2, 0, 100_000, Fault::RequestLost);
    let said = b.events(&mut m, 5 * S);
    let [NativeEvent::Failed(why)] = &said[..] else {
        panic!("{said:?}");
    };
    assert!(why.contains("switch the mouse off"), "{why}");
    assert_eq!(b.owed(), 1);
    b.sim.clear_faults();
    m.hand_back(b.soon()).unwrap();
    b.finish();
}

#[test]
fn an_occasional_visit_is_no_fight() {
    let b = Bench::new(&g502(), Setup::default());
    let mut m = b.in_use(wish());
    for _ in 0..5 {
        b.sim.act(Action::foreign_mode(1));
        assert_eq!(b.events(&mut m, 120 * S), [NativeEvent::Interfered]);
        assert_ours(&b, &mut m);
    }
    b.finish();
}

#[test]
fn answers_to_other_programs_are_not_ours() {
    let b = Bench::new(&g502(), Setup::default());
    let mut m = b.open().unwrap();
    // The kernel reads the DPI while we do.
    let read = Action::Foreign {
        feature: 0x2201,
        function: 2,
        params: vec![],
        software: 1,
    };
    b.sim.fault(0x2201, 2, 0, 9, Fault::First(read));
    m.take_over(wish()).unwrap();
    assert_ours(&b, &mut m);
    b.finish();
}

/// Between switching on and our taking over, the mouse's own DPI button still works. What the person
/// chose with it is the mouse's own from then on, if it keeps its step at all (P5).
#[test]
fn a_dpi_step_chosen_before_we_are_back() {
    for (keeps_step, crashes) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut setup = Setup::default();
        setup.unknowns.leaving_keeps_step = keeps_step;
        let b = Bench::new(&g502(), setup);
        let mut m = b.in_use(wish());
        for action in [Action::SwitchOff, Action::SwitchOn] {
            b.sim.act(action);
        }
        b.sim.act(Action::press("dpi_down"));
        b.sim.act(Action::release("dpi_down"));
        b.events(&mut m, 5 * S);
        assert_ours(&b, &mut m);
        if crashes {
            drop(m);
            m = b.open().unwrap();
        }
        assert_eq!(m.hand_back(b.soon()).unwrap(), Vec::<String>::new());
        assert_eq!(b.sim.dpi(), if keeps_step { 800 } else { 1200 });
        assert_eq!(b.owed(), 0);
        b.finish();
    }
}

/// After such a silence nobody looks for it any more, and on its own it says nothing about itself. But
/// whoever wants something from it now has it asked again.
#[test]
fn silent_for_longer_than_anybody_looks() {
    for slot in [Some(1), None] {
        for silent in [100, 140, 300] {
            let b = Bench::new(
                &g502(),
                Setup {
                    slot,
                    ..Setup::default()
                },
            );
            let found = b.as_found();
            let mut m = b.in_use(wish());
            let fall_silent = |m: &mut HidppMouse| {
                for (feature, function) in [(0x0000, 1), (0x8100, 2), (0x8110, 2), (0x2201, 2)] {
                    b.sim.fault(feature, function, 0, 999, Fault::RequestLost);
                }
                assert!(m.hand_back(b.soon()).is_err());
                b.events(m, silent * S);
                b.sim.clear_faults();
            };
            fall_silent(&mut m);
            m.hand_back(b.soon()).unwrap();
            assert_eq!((b.as_found(), b.owed()), (found, 0), "{silent} s");

            m.take_over(wish()).unwrap();
            fall_silent(&mut m);
            m.hand_back(b.soon()).unwrap();
            m.take_over(wish()).unwrap();
            assert_ours(&b, &mut m);

            // One that is ours, and is only to do something else.
            b.sim.fault(0x0000, 1, 0, 999, Fault::RequestLost);
            b.sim.fault(0x2201, 3, 0, 999, Fault::RequestLost);
            m.set_desired(dpi(800));
            b.events(&mut m, silent * S);
            b.sim.clear_faults();
            m.set_desired(dpi(1600));
            b.events(&mut m, 5 * S);
            assert_eq!(b.sim.dpi(), 1600, "{silent} s");
            b.finish();
        }
    }
}

// ---- Late answers ----

/// Answers in the right order, but so late that new questions are on their way before them, once the
/// link came up in between. None may be taken for the answer to a newer question: with a wrong place
/// for a feature, a harmless request goes to a harmful one.
#[test]
fn all_answers_come_late() {
    for lag in [900, 1100, 1275, 1500, 2100] {
        // What matters is where the hand-back falls into the round of questions and answers.
        for back in (0..5).flat_map(|n| (0..100).map(move |more| n * lag + more)) {
            let what = format!("{lag} ms late, handed back {back} ms after the link came up");
            let b = Bench::new(&g502(), Setup::default());
            let found = b.as_found();
            let mut m = b.taken(wish());
            b.sim.lag(lag * MS);
            b.sim.act(Action::LinkUp);
            b.events(&mut m, back * MS);
            for wait in [1, 2, 4] {
                if m.hand_back(b.soon()).is_ok() {
                    let _ = m.own_dpi();
                    break;
                }
                b.events(&mut m, wait * S);
            }
            assert_eq!(b.sim.violations(), Vec::<String>::new(), "{what}");
            b.sim.lag(Duration::ZERO);
            b.events(&mut m, 20 * S);
            m.hand_back(b.soon()).unwrap();
            assert_eq!((b.as_found(), b.owed()), (found, 0), "{what}");
            b.finish();
        }
    }
}

/// An answer that is late but still comes is waited for. What was asked meanwhile, whether the mouse
/// is there at all, must not make us ask again.
#[test]
fn nothing_is_written_twice_because_answers_are_late() {
    let b = Bench::new(&g502(), Setup::default());
    let mut m = b.in_use(handle(&["forward"]));
    for lag in [250, 600, 1000, 1700] {
        b.sim.lag(lag * MS);
        for desired in [
            wish(),
            Desired {
                dpi: Some(800),
                report_rate_hz: Some(1000),
                ..handle(&["forward"])
            },
        ] {
            let before = b.sim.writes().len();
            m.set_desired(desired);
            assert_eq!(b.events(&mut m, 60 * S), []);
            let writes: Vec<_> = b.sim.writes()[before..]
                .iter()
                .map(|w| (w.0, w.1))
                .collect();
            assert_eq!(
                writes,
                [(0x8110, 4), (0x2201, 3), (0x8060, 2)],
                "{lag} ms late"
            );
        }
    }
    b.finish();
}

/// The answer from before the hand-back, "it is in host mode", comes when we ask what to put back
/// the next time. Then the mouse would be left in host mode, with silent buttons, and nobody told.
#[test]
fn a_late_answer_about_the_mode() {
    for late in (100..=2500).step_by(4) {
        for skip in 0..3 {
            let b = Bench::new(&g502(), Setup::default());
            let found = b.as_found();
            let mut m = b.in_use(wish());
            b.sim.fault(0x8100, 2, skip, 1, Fault::Late(late * MS));
            b.sim.act(Action::LinkUp);
            b.events(&mut m, 20 * MS);
            for _ in 0..3 {
                let _ = m.hand_back(b.soon());
                let _ = m.take_over(wish());
            }
            b.events(&mut m, 5 * S);
            m.hand_back(b.soon()).unwrap();
            let what = format!("{late} ms late, answer {skip}");
            assert_eq!((b.as_found(), b.owed()), (found, 0), "{what}");
            b.finish();
        }
    }
}

/// The same several times in a row, with more answers under way than there are marks to tell them
/// apart. The record must hold what the mouse had, never what we have set.
#[test]
fn more_late_answers_than_marks() {
    for (feature, function) in [(0x8100, 2), (0x2201, 2), (0x8060, 1)] {
        for late in (700..=4900).step_by(105) {
            for (skip, times) in (0..2).flat_map(|skip| (4..12).map(move |times| (skip, times))) {
                let b = Bench::new(&g502(), Setup::default());
                let found = b.as_found();
                let mut m = b.in_use(wish());
                b.sim
                    .fault(feature, function, skip, times, Fault::Late(late * MS));
                b.sim.act(Action::LinkUp);
                b.events(&mut m, 20 * MS);
                for _ in 0..4 {
                    let _ = m.hand_back(b.soon());
                    let _ = m.take_over(wish());
                }
                b.sim.clear_faults();
                b.events(&mut m, 20 * S);
                let lost = m.hand_back(b.soon()).unwrap();
                let what = format!("{feature:#06x}, {times} are {late} ms late, after {skip}");
                assert_eq!((b.as_found(), b.owed()), (found, 0), "{what}: {lost:?}");
                b.finish();
            }
        }
    }
}

/// A mouse that keeps our DPI and polling rate when it leaves host mode, on a radio so slow that the
/// time for the hand-back ends before all has been read. Nobody may believe that it worked.
#[test]
fn what_cannot_be_read_is_not_called_restored() {
    let mut told = 0;
    for lag in (150..=900).step_by(5) {
        let setup = Setup::from(Model {
            leaving_loads_profile: false,
            ..Model::default()
        });
        let b = Bench::new(&g502(), setup);
        let found = b.as_found();
        let mut m = b.in_use(wish());
        b.sim.lag(lag * MS);
        let back = m.hand_back(b.soon());
        b.sim.lag(Duration::ZERO);
        b.events(&mut m, 5 * S);
        let what = format!("{lag} ms late: {back:?}");
        let Ok(lost) = back else {
            assert_eq!(b.owed(), 1, "{what}");
            assert_eq!(m.hand_back(b.soon()).unwrap(), Vec::<String>::new());
            assert_eq!((b.as_found(), b.owed()), (found, 0), "{what}");
            continue;
        };
        let says = |setting| lost.iter().any(|lost| lost.starts_with(setting));
        assert!(b.sim.dpi() == found.dpi || says("DPI"), "{what}");
        assert!(
            b.sim.report_rate_hz() == found.rate || says("polling rate"),
            "{what}"
        );
        told += lost.len();
        b.finish();
    }
    assert!(told > 0, "the radio was never slow enough");
}

// ---- Everything at once ----

#[derive(Debug, Clone)]
enum Op {
    Hand(Action),
    Wish(u16, u16, BTreeSet<ButtonId>),
    /// Which of `every_light`, or none.
    Light(usize),
    Wait(u32),
    Fault(u16, u8, Fault),
    /// Kill the program and start it again.
    Crash,
}

fn op() -> impl Strategy<Value = Op> {
    let any_button = || {
        let ids: Vec<ButtonId> = g502().buttons.into_iter().map(|b| b.id).collect();
        proptest::sample::select(ids)
    };
    let hand = prop_oneof![
        6 => any_button().prop_map(Action::Press),
        6 => any_button().prop_map(Action::Release),
        1 => Just(Action::Sleep),
        2 => Just(Action::Wake),
        1 => Just(Action::SwitchOff),
        2 => Just(Action::SwitchOn),
        1 => Just(Action::LinkUp),
        1 => proptest::collection::vec(any::<u8>(), 0..24).prop_map(Action::Noise),
    ];
    let fault = prop_oneof![
        Just(Fault::RequestLost),
        Just(Fault::ReplyLost),
        (1u32..1900).prop_map(|ms| Fault::Late(ms * MS)),
        Just(Fault::Twice),
        Just(Fault::Refused(8)),
        Just(Fault::OldError(9)),
        Just(Fault::First(Action::LinkUp)),
    ];
    let calls = vec![
        (0x0000, 0),
        (0x0000, 1),
        (0x0001, 1),
        (0x0003, 0),
        (0x8100, 1),
        (0x8100, 2),
        (0x8110, 1),
        (0x8110, 3),
        (0x8110, 4),
        (0x2201, 2),
        (0x2201, 3),
        (0x8071, 1),
        (0x8071, 5),
        (0x8081, 1),
        (0x8081, 7),
    ];
    let handled = proptest::collection::btree_set(any_button(), 0..5).prop_map(|mut ids| {
        ids.remove(&"left".into());
        ids
    });
    prop_oneof![
        8 => hand.prop_map(Op::Hand),
        3 => (1u16..=32, 0usize..4, handled).prop_map(|(dpi, rate, ids)| {
            Op::Wish(dpi * 100, [125, 250, 500, 1000][rate], ids)
        }),
        2 => (0usize..9).prop_map(Op::Light),
        6 => (0u32..3000).prop_map(Op::Wait),
        2 => (proptest::sample::select(calls), fault).prop_map(|((f, n), fault)| Op::Fault(f, n, fault)),
        1 => Just(Op::Crash),
    ]
}

proptest! {
    // About 12,000 steps. Set `PROPTEST_CASES` after changing the driver: a bug was once found
    // only after 3,400 runs.
    #![proptest_config(ProptestConfig {
        cases: std::env::var("PROPTEST_CASES").map_or(200, |n| n.parse().unwrap()),
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    /// Whatever happens, once it is quiet the mouse is as last wished; downs and ups alternate;
    /// after the hand-back it is as found, and nothing forbidden was ever sent.
    #[test]
    fn soak(which in 0usize..64, seed: u64, ops in proptest::collection::vec(op(), 1..125)) {
        let (_, mut setup) = setups().nth(which % setups().count()).unwrap();
        setup.seed = seed;
        let kernel_tells = seed % 2 == 0;
        setup.kernel_tells = kernel_tells;
        let keeps_colour = setup.unknowns.release_keeps_colour;
        let keeps_step = setup.unknowns.leaving_keeps_step;
        let b = Bench::new(&g502(), setup);
        let mut found = b.as_found();
        let mut m = b.taken(Desired::default());
        let mut last = Desired { dpi: Some(1200), report_rate_hz: Some(1000), ..Desired::default() };
        m.set_desired(last.clone());
        let mut down = BTreeSet::new();
        let note = |down: &mut BTreeSet<ButtonId>, events: Vec<NativeEvent>| {
            for e in events {
                match e {
                    NativeEvent::Button(e) if e.down => prop_assert!(down.insert(e.button)),
                    NativeEvent::Button(e) => prop_assert!(down.remove(&e.button)),
                    NativeEvent::Offline => down.clear(),
                    _ => {}
                }
            }
            Ok(())
        };
        for op in ops {
            match op {
                Op::Hand(action) => b.sim.act(action),
                Op::Wish(dpi, rate, handled) => {
                    last = Desired {
                        dpi: Some(dpi),
                        report_rate_hz: Some(rate),
                        handled,
                        watch: dpi % 200 == 0,
                        ..last
                    };
                    m.set_desired(last.clone());
                }
                Op::Light(which) => {
                    last.lighting = every_light().get(which).cloned().map(lit);
                    m.set_desired(last.clone());
                }
                Op::Wait(ms) => note(&mut down, b.events(&mut m, ms * MS))?,
                Op::Fault(feature, function, fault) => b.sim.fault(feature, function, 0, 1, fault),
                Op::Crash => {
                    drop(m);
                    down.clear();
                    b.sim.clear_faults();
                    for wake in [Action::SwitchOn, Action::Wake] {
                        b.sim.act(wake);
                    }
                    m = b.open().unwrap();
                    m.take_over(last.clone()).unwrap();
                }
            }
        }
        // The hand lets go, and the mouse is moved a little.
        for button in &g502().buttons {
            b.sim.act(Action::Release(button.id.clone()));
        }
        b.sim.clear_faults();
        note(&mut down, b.events(&mut m, 5 * S))?;
        let mut stuck = b.sim.pressed();
        if !kernel_tells {
            stuck.retain(|code| !b.sim.unforeseen().contains(code));
        }
        prop_assert_eq!(stuck, BTreeSet::new());
        for wake in [Action::SwitchOn, Action::Wake, Action::LinkUp] {
            b.sim.act(wake);
        }
        note(&mut down, b.events(&mut m, 10 * S))?;
        prop_assert!(down.is_empty(), "held: {:?}", down);
        prop_assert_eq!(Some(b.sim.dpi()), last.dpi);
        prop_assert_eq!(Some(b.sim.report_rate_hz()), last.report_rate_hz);
        let light = last.lighting.as_ref().map(|l| &l.effect);
        // Then only the hand-back brings the mouse's own ones back.
        let lingers = light.is_none() && keeps_colour && !b.sim.lights_are_claimed();
        prop_assert!(lingers || shows(&b, light), "{:?} instead of {light:?}", b.sim.glow());
        b.received();
        for button in &g502().buttons {
            let id = button.id.to_string();
            let ours = last.handled.contains(&button.id) || button.code().is_none();
            let told = b.press(&mut m, &id, true).len() + b.press(&mut m, &id, false).len();
            let clicked = b.received().len();
            prop_assert_eq!((told, clicked), if ours { (2, 0) } else { (0, 2) }, "{}", id);
        }
        m.hand_back(b.soon()).unwrap();
        if keeps_step {
            // See `a_dpi_step_chosen_before_we_are_back`.
            found.dpi = [800, 1200, 1600, 2400, 3200][b.sim.dpi_step()];
        }
        prop_assert_eq!((b.as_found(), b.owed()), (found, 0));
        prop_assert_eq!(b.sim.violations(), Vec::<String>::new());
    }
}

#[derive(Debug, Clone)]
enum Radio {
    TakeOver(bool),
    /// With so much time for it.
    HandBack(u32),
    /// Everything comes so much later, in order.
    Lag(u32),
    /// The next answers to one question do, and others overtake them.
    Late(usize, u32, u32),
    Lost(usize, u32),
    Hand(Action),
    Wait(u32),
    Crash,
}

const ASKED: [(u16, u8); 10] = [
    (0x0000, 0),
    (0x0000, 1),
    (0x8100, 1),
    (0x8100, 2),
    (0x8110, 3),
    (0x8110, 4),
    (0x2201, 2),
    (0x2201, 3),
    (0x8060, 1),
    (0x8060, 2),
];

fn radio() -> impl Strategy<Value = Radio> {
    let hand = prop_oneof![
        3 => Just(Action::LinkUp),
        1 => Just(Action::Sleep),
        2 => Just(Action::Wake),
        1 => Just(Action::SwitchOff),
        2 => Just(Action::SwitchOn),
    ];
    prop_oneof![
        3 => any::<bool>().prop_map(Radio::TakeOver),
        3 => (500u32..6000).prop_map(Radio::HandBack),
        1 => (0u32..2700).prop_map(Radio::Lag),
        1 => Just(Radio::Lag(0)),
        3 => (0..ASKED.len(), 1u32..9, 100u32..4900).prop_map(|(at, n, ms)| Radio::Late(at, n, ms)),
        2 => (0..ASKED.len(), 1u32..9).prop_map(|(at, n)| Radio::Lost(at, n)),
        2 => hand.prop_map(Radio::Hand),
        3 => (0u32..4000).prop_map(Radio::Wait),
        1 => Just(Radio::Crash),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: std::env::var("PROPTEST_CASES").map_or(200, |n| n.parse().unwrap()),
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    #[test]
    fn a_bad_radio(which in 0usize..64, ops in proptest::collection::vec(radio(), 1..60)) {
        on_a_bad_radio(which, ops)?;
    }
}

/// Whenever the driver says that the mouse was handed back, it is as it was, or what is not was
/// named. Once the radio is good, it can be taken over and handed back.
fn on_a_bad_radio(which: usize, ops: Vec<Radio>) -> std::result::Result<(), TestCaseError> {
    let (_, setup) = setups().nth(which % setups().count()).unwrap();
    let b = Bench::new(&g502(), setup);
    let found = b.as_found();
    let mut lost: BTreeSet<&str> = BTreeSet::new();
    let note = |lost: &mut BTreeSet<&str>, said: &[String]| {
        let names = ["DPI", "polling rate"].into_iter();
        lost.extend(names.filter(|name| said.iter().any(|said| said.starts_with(name))));
    };
    let check = |lost: &mut BTreeSet<&str>, said: Vec<String>| {
        note(lost, &said);
        let now = b.as_found();
        prop_assert!(
            now.alone && now.table == found.table && !now.spied,
            "{now:?}"
        );
        prop_assert!(
            now.dpi == found.dpi || lost.contains("DPI"),
            "{} DPI",
            now.dpi
        );
        let same_rate = now.rate == found.rate || lost.contains("polling rate");
        prop_assert!(same_rate, "{} Hz", now.rate);
        prop_assert_eq!(b.owed(), 0);
        Ok(())
    };
    let mut m = b.open().unwrap();
    for op in ops {
        match op {
            Radio::TakeOver(other) => {
                let _ = m.take_over(if other { dpi(800) } else { wish() });
            }
            Radio::HandBack(ms) => {
                if let Ok(mut said) = m.hand_back(b.clock.now() + ms * MS) {
                    said.extend(failures(b.events(&mut m, Duration::ZERO)));
                    check(&mut lost, said)?;
                }
            }
            Radio::Lag(ms) => b.sim.lag(ms * MS),
            Radio::Late(at, times, ms) => {
                let (feature, function) = ASKED[at];
                b.sim
                    .fault(feature, function, 0, times, Fault::Late(ms * MS));
            }
            Radio::Lost(at, times) => {
                let (feature, function) = ASKED[at];
                b.sim.fault(feature, function, 0, times, Fault::RequestLost);
            }
            Radio::Hand(action) => b.sim.act(action),
            Radio::Wait(ms) => note(&mut lost, &failures(b.events(&mut m, ms * MS))),
            Radio::Crash => {
                note(&mut lost, &failures(b.events(&mut m, Duration::ZERO)));
                drop(m);
                b.sim.clear_faults();
                b.sim.lag(Duration::ZERO);
                for wake in [Action::SwitchOn, Action::Wake] {
                    b.sim.act(wake);
                }
                // What was late is still under way.
                b.clock.advance(5 * S);
                m = b.open().unwrap();
            }
        }
    }
    b.sim.clear_faults();
    b.sim.lag(Duration::ZERO);
    for wake in [Action::SwitchOn, Action::Wake] {
        b.sim.act(wake);
    }
    let said = failures(b.events(&mut m, 10 * S));
    let said = said
        .into_iter()
        .chain(m.hand_back(b.soon()).unwrap())
        .collect();
    check(&mut lost, said)?;
    // One that was silent is asked again since then.
    b.events(&mut m, S);
    m.take_over(wish()).unwrap();
    assert_ours(&b, &mut m);
    let said = m.hand_back(b.soon()).unwrap();
    check(&mut lost, said)?;
    prop_assert_eq!(b.sim.violations(), Vec::<String>::new());
    Ok(())
}

/// Two answers come more than five seconds late. Taken for newer ones, they made us ask at a wrong
/// place. Found by `a_bad_radio`.
#[test]
fn answers_that_are_very_late() {
    use Radio::*;
    let link_up = || Hand(Action::LinkUp);
    let first = vec![
        Late(0, 2, 4575),
        Lag(741),
        Wait(1),
        HandBack(500),
        HandBack(500),
    ];
    let second = vec![
        Late(0, 2, 3516),
        Lag(2516),
        Wait(1),
        HandBack(500),
        link_up(),
    ];
    for (start, rest) in [
        (first, vec![link_up(), HandBack(500), TakeOver(false)]),
        (second, vec![HandBack(500), HandBack(500), TakeOver(false)]),
    ] {
        on_a_bad_radio(0, [start, rest].concat()).unwrap();
    }
}

fn failures(events: Vec<NativeEvent>) -> Vec<String> {
    let failed = |event| match event {
        NativeEvent::Failed(why) => Some(why),
        _ => None,
    };
    events.into_iter().filter_map(failed).collect()
}
