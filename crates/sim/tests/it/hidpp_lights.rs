//! The lights: with every behaviour that nobody has measured, and when something goes wrong.
//! Nothing here says that a real mouse does the same.
use crate::common::*;
use ratonera_model::clock::{Clock, Time};
use ratonera_model::ipc::Topic;
use ratonera_model::{Lifetime, LightEffect, LightKind, Lighting, Rgb};
use ratonera_proto::hidpp::{HidppMouse, Transport};
use ratonera_proto::{Desired, NativeEvent, NativeMouse, Result};
use ratonera_sim::hidpp::{Action, Battery, Fault, Glow, Setup, SimTransport, Unknowns};
use std::sync::Arc;

const WAVE: LightEffect = LightEffect::Wave {
    period_ms: 5000,
    reverse: false,
};
const STILL: LightEffect = LightEffect::Static { color: RED };

fn wish(effect: LightEffect) -> Desired {
    Desired {
        lighting: Some(lit(effect)),
        ..handle(&["back"])
    }
}

/// A colour for each light.
fn picture() -> LightEffect {
    let is_picture = |e: &LightEffect| e.kind() == LightKind::PerLed;
    every_light().into_iter().find(is_picture).unwrap()
}

/// Without the mouse that does not say what its buttons do: it is never ours.
fn setups() -> impl Iterator<Item = (&'static str, Setup)> {
    let all = Setup::each().into_iter();
    all.filter(|(_, s)| s.model.table_readable_onboard)
}

fn failures(events: &[NativeEvent]) -> Vec<&str> {
    let failed = events.iter().filter_map(|event| match event {
        NativeEvent::Failed(why) => Some(why.as_str()),
        _ => None,
    });
    failed.collect()
}

/// Requests that change the lights, since the first `from` of them.
fn sent(b: &Bench, from: usize) -> Vec<(u16, u8, Vec<u8>)> {
    let writes = b.sim.writes().into_iter();
    let lights = writes.filter(|(f, ..)| (0x8070..0x8100).contains(f));
    let all = lights.map(|(feature, function, p)| (feature, function, p.to_vec()));
    all.skip(from).collect()
}

fn light_writes(b: &Bench) -> usize {
    sent(b, 0).len()
}

/// The parameters, filled up with zeros.
fn of(feature: u16, function: u8, start: &[u8]) -> (u16, u8, Vec<u8>) {
    let mut params = start.to_vec();
    params.resize(16, 0);
    (feature, function, params)
}

fn is_dark(b: &Bench) -> bool {
    match b.sim.glow() {
        Glow::Effect(id, _) => id == 0,
        Glow::Each(all) => all.values().all(|c| *c == [0; 3]),
        Glow::Resting => true,
        Glow::Own(_) => false,
    }
}

#[test]
fn what_is_offered() {
    let b = Bench::new(&g502(), Setup::default());
    let lights = b
        .open()
        .unwrap()
        .mouse()
        .capabilities
        .lights
        .clone()
        .unwrap();
    assert_eq!(lights.lifetime, Lifetime::Temporary);
    let all = [
        LightKind::Off,
        LightKind::Static,
        LightKind::PerLed,
        LightKind::Breathing,
        LightKind::Cycle,
        LightKind::Wave,
        LightKind::Signature,
    ];
    assert_eq!(lights.values.effects, all.into());
    assert_eq!(lights.values.each, ORDER);
    assert_eq!(lights.values.idle_off_from_s, Some(60));
    b.finish();

    // The older feature: no light of its own, and no word about rest.
    let setup = Setup {
        light_zones: true,
        ..Setup::default()
    };
    let b = Bench::new(&g502(), setup);
    let lights = b
        .open()
        .unwrap()
        .mouse()
        .capabilities
        .lights
        .clone()
        .unwrap();
    let kinds: Vec<_> = lights.values.effects.into_iter().collect();
    assert_eq!(
        kinds,
        [
            LightKind::Off,
            LightKind::Static,
            LightKind::Breathing,
            LightKind::Cycle
        ]
    );
    assert_eq!(
        (lights.values.each, lights.values.idle_off_from_s),
        (vec![], None)
    );
    b.finish();

    // A mouse without lights is no reason for a word.
    let b = Bench::new(&paper(), Setup::default());
    let m = b.open().unwrap();
    assert_eq!(m.mouse().capabilities.lights, None);
    assert!(m.limits().iter().all(|l| l.about != Topic::Lights));
}

/// The simulated mouse, taken for a real one.
struct Real(SimTransport);

impl Transport for Real {
    fn send(&mut self, report: &[u8]) -> Result<()> {
        self.0.send(report)
    }
    fn recv(&mut self, deadline: Time) -> Result<Option<Vec<u8>>> {
        self.0.recv(deadline)
    }
}

/// As the program opens a real one.
fn open_real(b: &Bench) -> HidppMouse {
    HidppMouse::open(
        Box::new(Real(b.sim.connect())),
        Arc::new(b.clock.clone()),
        b.sim.id(),
        1,
        b.spec.clone(),
        b.state.clone(),
        b.soon(),
    )
    .unwrap()
}

/// All that a simulated one is offered, and not a word about its lights before somebody has chosen some.
#[test]
fn a_real_mouse_keeps_its_lights_until_somebody_chooses() {
    let b = Bench::new(&g502(), Setup::default());
    let found = b.as_found();
    let mut m = open_real(&b);
    let lights = m.mouse().capabilities.lights.clone().unwrap().values;
    assert_eq!(lights.effects.len(), 7);
    assert!(m.limits().iter().all(|l| l.about != Topic::Lights));
    m.take_over(handle(&["back"])).unwrap();
    b.events(&mut m, 5 * S);
    b.sim.act(Action::Sleep);
    b.events(&mut m, 5 * S);
    b.sim.act(Action::Wake);
    b.events(&mut m, 5 * S);
    assert_eq!(light_writes(&b), 0);
    for effect in every_light() {
        m.set_desired(wish(effect.clone()));
        assert_eq!(b.events(&mut m, 2 * S), []);
        assert!(shows(&b, Some(&effect)));
    }
    // "Device default": one request, and then nothing more.
    let before = light_writes(&b);
    m.set_desired(handle(&["back"]));
    assert_eq!(b.events(&mut m, 60 * S), []);
    assert_eq!(sent(&b, before), [of(0x8071, 5, &[1, 0, 0])]);
    assert!(shows(&b, None));
    m.hand_back(b.soon()).unwrap();
    assert_eq!(b.as_found(), found);
    b.finish();
}

/// 0x8070: nobody has tried it. When `lights::PROVEN` changes, so does this.
#[test]
fn an_older_real_mouse_is_not_offered_lights() {
    let setup = Setup {
        light_zones: true,
        ..Setup::default()
    };
    let b = Bench::new(&g502(), setup);
    let mut m = open_real(&b);
    assert_eq!(m.mouse().capabilities.lights, None);
    let why = m.limits().iter().find(|l| l.about == Topic::Lights);
    assert!(why.unwrap().why.contains("not tested yet"));
    // Whoever asks all the same gets everything else.
    m.take_over(wish(STILL)).unwrap();
    let events = b.events(&mut m, S);
    assert_eq!(
        failures(&events),
        ["lights: its lights cannot be changed here"]
    );
    b.click_first(&mut m);
    assert_eq!(b.press(&mut m, "back", true), [button("back", true)]);
    b.press(&mut m, "back", false);
    m.set_desired(wish(WAVE));
    b.events(&mut m, 5 * S);
    m.hand_back(b.soon()).unwrap();
    assert_eq!(light_writes(&b), 0);
    b.finish();
}

/// Version 0.6 and older could take the lights of mice that are not offered any. If such a program
/// did not end well, the mouse gets them back all the same, also if what it noted is damaged.
#[test]
fn lights_that_an_older_version_still_owes() {
    let red = [0, 1, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let zones = |function, params: &[u8]| Action::Foreign {
        feature: 0x8070,
        function,
        params: params.to_vec(),
        software: 0x0B,
    };
    for (light_zones, is_damaged) in [(false, false), (false, true), (true, false), (true, true)] {
        let setup = Setup {
            light_zones,
            ..Setup::default()
        };
        let b = Bench::new(&g502(), setup);
        let found = b.as_found();
        let mut m = open_real(&b);
        m.take_over(Desired::default()).unwrap();
        let file = std::fs::read_dir(&b.state).unwrap().next().unwrap();
        let file = file.unwrap().path();
        let owed = std::fs::read_to_string(&file).unwrap();
        assert!(!owed.contains("lights"), "{owed}");
        m.hand_back(b.soon()).unwrap();
        drop(m);
        let requests = match light_zones {
            true => [zones(8, &[1, 1]), zones(3, &red)],
            false => [
                foreign(5, &[1, 3, 4]),
                foreign(1, &[&red[..], &[1]].concat()),
            ],
        };
        for request in requests {
            b.sim.act(request);
        }
        assert!(b.sim.lights_are_claimed());
        let owed = match is_damaged {
            true => "{".into(),
            false => owed.replacen('{', "{\"lights\":true,", 1),
        };
        std::fs::write(&file, owed).unwrap();
        let mut m = open_real(&b);
        assert_eq!(m.hand_back(b.soon()).unwrap(), Vec::<String>::new());
        assert_eq!((b.as_found(), b.owed()), (found, 0));
        b.finish();
    }
}

/// The computer goes to sleep and gives the mouse one second, just when a request about the lights is
/// on its way. Nobody needs the answer to it any more.
#[test]
fn a_picture_that_gets_lost_does_not_hold_up_the_rest() {
    let faults = [
        Fault::ReplyLost,
        Fault::RequestLost,
        Fault::Late(150 * MS),
        Fault::Late(5 * S),
    ];
    let requests = [(0x8071, 1), (0x8081, 1), (0x8081, 7)].into_iter();
    let requests = requests.flat_map(|n| faults.iter().map(move |f| (n, f.clone())));
    for ((feature, function), fault) in requests {
        for wait in [0, 5, 20, 40, 70, 100, 200, 300] {
            println!("{feature:#06x} {function} {fault:?} {wait}");
            let b = Bench::new(&g502(), Setup::default());
            let found = b.as_found();
            let mut m = b.in_use(wish(STILL));
            b.events(&mut m, 2 * S);
            b.sim.fault(feature, function, 0, 1, fault.clone());
            m.set_desired(wish(picture()));
            b.events(&mut m, wait * MS);
            let start = b.clock.now();
            assert_eq!(m.hand_back(start + S).unwrap(), Vec::<String>::new());
            // Half a second of it is how long the mouse takes to let go.
            assert!(b.clock.now() - start < 800 * MS);
            assert_eq!((b.as_found(), b.owed()), (found, 0));
            b.finish();
        }
        // Nor does what the person does with the DPI wait for long.
        let b = Bench::new(&g502(), Setup::default());
        let mut m = b.in_use(wish(STILL));
        b.events(&mut m, 2 * S);
        b.sim.fault(feature, function, 0, 1, fault);
        m.set_desired(wish(picture()));
        b.events(&mut m, 20 * MS);
        m.set_desired(Desired {
            dpi: Some(400),
            ..wish(picture())
        });
        b.events(&mut m, 350 * MS);
        assert_eq!(b.sim.dpi(), 400);
        b.events(&mut m, 2 * S);
        assert!(shows(&b, Some(&picture())), "{:?}", b.sim.glow());
        b.finish();
    }
}

/// The same with an answer that is not about the lights: a DPI change just before the computer
/// sleeps. Without a second for it the mouse would sleep in host mode and with our lights.
#[test]
fn a_lost_answer_does_not_use_up_the_time_before_sleep() {
    for (feature, function) in [(0x2201, 3), (0x2201, 2), (0x8060, 1), (0x8060, 2)] {
        for fault in [Fault::ReplyLost, Fault::RequestLost] {
            for wait in [0, 5, 10, 20, 40, 100, 200, 300] {
                println!("{feature:#06x} {function} {fault:?} {wait}");
                let b = Bench::new(&g502(), Setup::default());
                let found = b.as_found();
                let mut m = b.in_use(wish(WAVE));
                b.events(&mut m, 2 * S);
                b.sim.fault(feature, function, 0, 1, fault.clone());
                m.set_desired(Desired {
                    dpi: Some(400),
                    report_rate_hz: Some(500),
                    ..wish(WAVE)
                });
                b.events(&mut m, wait * MS);
                let start = b.clock.now();
                assert_eq!(m.hand_back(start + S).unwrap(), Vec::<String>::new());
                // Also when the answer that gets lost is one of the hand-back itself, and the mouse
                // takes half a second to let go of its lights.
                let took = b.clock.now() - start;
                assert!(took <= S, "{took:?}");
                assert_eq!((b.as_found(), b.owed()), (found, 0));
                b.finish();
            }
        }
    }
}

/// "My lights again" takes this mouse half a second to answer, while it answers a ping at once.
#[test]
fn letting_go_takes_half_a_second() {
    let b = Bench::new(&g502(), Setup::default());
    let found = b.as_found();
    let mut m = b.in_use(wish(WAVE));
    b.events(&mut m, 2 * S);
    let before = light_writes(&b);
    m.set_desired(handle(&["back"]));
    assert_eq!(b.events(&mut m, 2 * S), []);
    let release = of(0x8071, 5, &[1, 0, 0]);
    // Asked once, and not again because of the wait.
    assert_eq!(sent(&b, before), [release]);
    m.set_desired(wish(WAVE));
    b.events(&mut m, S);
    // And one second is enough for all of it when the computer goes to sleep.
    let start = b.clock.now();
    assert_eq!(m.hand_back(start + S).unwrap(), Vec::<String>::new());
    let took = b.clock.now() - start;
    assert!((500 * MS..800 * MS).contains(&took), "{took:?}");
    assert_eq!((b.as_found(), b.owed()), (found, 0));

    // One that gets lost is asked for again, also in that one second.
    let mut m = b.in_use(wish(WAVE));
    b.events(&mut m, 2 * S);
    for fault in [Fault::RequestLost, Fault::ReplyLost] {
        for time in [S, 5 * S] {
            b.sim.fault(0x8071, 5, 0, 1, fault.clone());
            let end = b.clock.now() + time;
            assert_eq!(m.hand_back(end).unwrap(), Vec::<String>::new());
            assert!(b.sim.is_on_its_own() && !b.sim.lights_are_claimed());
            m.take_over(wish(WAVE)).unwrap();
            b.events(&mut m, 2 * S);
        }
    }
    // One that never comes is said, once the mouse has answered something else instead.
    b.sim.fault(0x8071, 5, 0, u32::MAX, Fault::ReplyLost);
    let lost = m.hand_back(b.soon()).unwrap();
    assert!(lost[0].contains("lights"), "{lost:?}");
    b.sim.clear_faults();
    m.hand_back(b.soon()).unwrap();
    b.finish();
}

/// All that is sent for each effect, byte by byte: agents/lights.md, 5.1 and 5.3.
#[test]
fn the_requests_of_each_effect() {
    let claim = of(0x8071, 5, &[1, 3, 4]);
    let effect = |start: &[u8]| {
        let mut p = start.to_vec();
        p.resize(12, 0);
        p.push(1);
        of(0x8071, 1, &p)
    };
    let [red, green, blue] = [RED.r / 2, RED.g / 2, RED.b / 2];
    let color = |n: u8| [n * 10, 0, 100 - n * 5];
    let four = |from: usize| {
        let lights = (from..from + 4).flat_map(|at| {
            let [r, g, b] = color(at as u8 + 1);
            [ORDER[at], r, g, b]
        });
        of(0x8081, 1, &lights.collect::<Vec<_>>())
    };
    let frame = vec![four(0), four(4), of(0x8081, 7, &[])];
    let expected = [
        vec![effect(&[0, 1, red, green, blue, 2])],
        vec![effect(&[0, 0])],
        [vec![effect(&[0xFF, 4])], frame.clone()].concat(),
        vec![effect(&[0, 2, RED.r, RED.g, RED.b, 0x0B, 0xB8, 0, 50])],
        vec![effect(&[0, 3, 0, 0, 0, 0, 0, 0x13, 0x88, 50])],
        vec![effect(&[0xFF, 0, 0, 0, 0, 0, 0, 0, 0x88, 1, 50, 0x13])],
        vec![effect(&[0xFF, 0, 0, 0, 0, 0, 0, 0, 0xD0, 6, 50, 0x07])],
        vec![effect(&[0xFF, 2, 0, 0, 0, 0, 0, 0, 32, 50])],
    ];
    assert_eq!(expected.len(), every_light().len());
    for (light, expected) in every_light().into_iter().zip(expected) {
        println!("{light:?}");
        let b = Bench::new(&g502(), Setup::default());
        let mut m = b.in_use(handle(&["back"]));
        b.events(&mut m, 2 * S);
        // The mouse was moved just now, so its lights have full power, which is asked and not set.
        m.set_desired(wish(light.clone()));
        b.events(&mut m, 900 * MS);
        let first = [vec![claim.clone()], expected.clone()].concat();
        assert_eq!(sent(&b, 0), first);
        // Once more after a second, and then nothing for as long as a hand is on the mouse.
        b.events(&mut m, 200 * MS);
        assert_eq!(sent(&b, first.len()), expected);
        let requests = b.sim.requests();
        for _ in 0..18 {
            b.events(&mut m, 30 * S);
            b.sim.act(Action::Wake);
        }
        assert_eq!(b.sim.requests(), requests);
        assert!(shows(&b, Some(&light)));
        // Another color for a light needs no preparing.
        if light == picture() {
            let before = light_writes(&b);
            let colors = vec![RED; 8];
            m.set_desired(wish(LightEffect::PerLed { colors }));
            b.events(&mut m, 100 * MS);
            assert_eq!(light_writes(&b) - before, 3);
        }
        m.hand_back(b.soon()).unwrap();
        b.finish();
    }
}

fn foreign(function: u8, params: &[u8]) -> Action {
    Action::Foreign {
        feature: 0x8071,
        function,
        params: params.to_vec(),
        software: 0x0B,
    }
}

/// What was seen on the real mouse: in onboard mode, after a minute without a hand on it, a fixed
/// colour was accepted and its own light went on. The same requests as then; and then as we send them.
#[test]
fn a_color_that_is_accepted_and_not_seen() {
    let red = [0, 1, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];
    let resting = || {
        let b = Bench::new(&g502(), Setup::default());
        b.clock.advance(70 * S);
        b
    };
    let b = resting();
    b.sim.act(foreign(5, &[1, 3, 4]));
    b.sim.act(foreign(1, &red));
    b.clock.advance(20 * S);
    assert!(b.sim.lights_are_claimed());
    assert_eq!(b.sim.glow(), Glow::Own(0));
    // It was not lost: with full power it is there.
    b.sim.act(foreign(8, &[1, 1]));
    assert!(matches!(b.sim.glow(), Glow::Effect(1, p) if p[..3] == [255, 0, 0]));

    // The other cause: the mouse paints its own light after a change of its mode.
    let b = Bench::new(&g502(), Setup::default());
    b.sim.act(foreign(5, &[1, 3, 4]));
    b.sim.act(Action::foreign_mode(2));
    b.clock.advance(20 * MS);
    b.sim.act(foreign(1, &red));
    assert!(matches!(b.sim.glow(), Glow::Effect(1, _)));
    b.clock.advance(S);
    assert_eq!(b.sim.glow(), Glow::Own(0));

    // The service, with every effect: soon, and still there after the mouse has painted.
    for light in every_light() {
        println!("{light:?}");
        let b = resting();
        let mut m = b.taken(wish(light.clone()));
        b.events(&mut m, 100 * MS);
        assert!(shows(&b, Some(&light)), "{:?}", b.sim.glow());
        let power = of(0x8071, 8, &[1, 1]);
        assert_eq!(sent(&b, 0)[..2], [of(0x8071, 5, &[1, 3, 4]), power]);
        b.events(&mut m, 700 * MS);
        assert!(shows(&b, None), "it has painted over ours");
        b.events(&mut m, 300 * MS);
        assert!(shows(&b, Some(&light)), "{:?}", b.sim.glow());
        m.hand_back(b.soon()).unwrap();
        b.finish();
    }
}

/// Somebody who tries one after the other gets the last one, wherever the ones before were.
#[test]
fn a_change_of_mind() {
    let color = |r| LightEffect::Static {
        color: Rgb { r, g: 0, b: 0 },
    };
    for wait in (0..60).step_by(4) {
        let b = Bench::new(&g502(), Setup::default());
        let mut m = b.in_use(wish(color(100)));
        b.events(&mut m, 2 * S);
        for (light, r) in every_light().into_iter().zip(1..) {
            m.set_desired(wish(light));
            b.events(&mut m, wait * MS);
            m.set_desired(wish(color(100)));
            b.events(&mut m, 60 * MS);
            assert!(shows(&b, Some(&color(100))), "{wait}: {:?}", b.sim.glow());
            m.set_desired(wish(picture()));
            b.events(&mut m, wait * MS);
            m.set_desired(wish(color(r)));
            b.events(&mut m, wait * MS);
            m.set_desired(wish(picture()));
            b.events(&mut m, 80 * MS);
            assert!(shows(&b, Some(&picture())), "{wait}: {:?}", b.sim.glow());
        }
        b.finish();
    }
}

/// Everything a person does with lights, with each unknown the other way round.
#[test]
fn every_effect_with_every_unknown_behaviour() {
    for (name, setup) in setups() {
        let unknowns = setup.unknowns;
        let b = Bench::new(&g502(), setup);
        let found = b.as_found();
        let mut m = b.taken(Desired::default());
        assert_eq!(b.owed(), 1);
        b.events(&mut m, S);
        assert_eq!(light_writes(&b), 0, "{name}: nobody has asked for lights");
        for effect in every_light() {
            println!("{name}: {effect:?}");
            m.set_desired(wish(effect.clone()));
            assert_eq!(failures(&b.events(&mut m, 100 * MS)), Vec::<&str>::new());
            assert!(shows(&b, Some(&effect)), "{:?}", b.sim.glow());

            b.sim.act(Action::Sleep);
            b.events(&mut m, 10 * S);
            b.sim.act(Action::Wake);
            b.events(&mut m, 2 * S);
            assert!(shows(&b, Some(&effect)), "after sleep: {:?}", b.sim.glow());

            // It is switched off, and what lights up first is its own.
            b.sim.act(Action::SwitchOff);
            assert!(shows(&b, None));
            b.events(&mut m, 10 * S);
            b.sim.act(Action::SwitchOn);
            b.events(&mut m, 2 * S);
            assert!(
                shows(&b, Some(&effect)),
                "after switching on: {:?}",
                b.sim.glow()
            );

            // A profile without lights.
            m.set_desired(handle(&["back"]));
            b.events(&mut m, 100 * MS);
            assert!(!b.sim.lights_are_claimed());
            assert!(shows(&b, None) || unknowns.release_keeps_colour);
            m.set_desired(wish(effect.clone()));
            // The mouse may still be about to answer that it has let go.
            b.events(&mut m, S);
            assert!(shows(&b, Some(&effect)));

            // A crash. Whoever comes next gives the lights back too.
            drop(m);
            assert_eq!(b.owed(), 1);
            let mut next = b.open().unwrap();
            assert_eq!(next.hand_back(b.soon()).unwrap(), Vec::<String>::new());
            assert_eq!((b.as_found(), b.owed()), (found.clone(), 0));
            m = next;
            m.take_over(wish(effect)).unwrap();
            b.events(&mut m, 100 * MS);
        }
        assert_eq!(m.hand_back(b.soon()).unwrap(), Vec::<String>::new());
        assert_eq!((b.as_found(), b.owed()), (found, 0));
        // Then the mouse is left alone.
        let requests = b.sim.requests();
        b.events(&mut m, 1000 * S);
        assert_eq!(b.sim.requests(), requests, "{name}");
        if !unknowns.colour_survives_power_off && !unknowns.picture_survives_power_off {
            assert!(matches!(b.sim.glow(), Glow::Own(0) | Glow::Resting));
        }
        b.finish();
    }
}

/// Nobody touches the mouse: the lights go off in time, the mouse can sleep, and nobody disturbs it.
#[test]
fn a_mouse_that_lies_still() {
    for (name, setup) in setups() {
        for effect in every_light() {
            println!("{name}: {effect:?}");
            let b = Bench::new(&g502(), setup.clone());
            let mut m = b.taken(wish(effect.clone()));
            b.sim.act(Action::Wake);
            b.events(&mut m, 59 * S);
            assert!(shows(&b, Some(&effect)));
            // The mouse says so after 60 s, and is asked to say when it moves again.
            b.events(&mut m, 2 * S);
            let requests = b.sim.requests();
            b.events(&mut m, 55 * S);
            assert_eq!(b.sim.requests(), requests);
            assert!(shows(&b, Some(&effect)));
            b.events(&mut m, 10 * S);
            assert!(is_dark(&b), "{:?}", b.sim.glow());
            let requests = b.sim.requests();
            b.events(&mut m, 170 * S);
            assert_eq!(b.sim.requests(), requests);

            // Movement brings them back at once. It is told eight times and answered once.
            b.sim.act(Action::Wake);
            b.events(&mut m, 200 * MS);
            assert!(shows(&b, Some(&effect)), "{:?}", b.sim.glow());
            if effect == STILL {
                // One of them only makes sure where the feature is, after such a long silence.
                assert_eq!(b.sim.requests(), requests + 3);
            }

            // Now for so long that it wants to sleep.
            b.events(&mut m, 299 * S);
            b.sim.act(Action::Sleep);
            b.events(&mut m, 100 * S);
            assert!(b.sim.is_asleep(), "{name}: kept awake");
            let requests = b.sim.requests();
            b.events(&mut m, 10_000 * S);
            assert!(b.sim.is_asleep());
            // Nor does the driver do more than look a few times whether it is really away.
            assert!(b.sim.requests() - requests < 20);
            b.sim.act(Action::Wake);
            b.events(&mut m, 2 * S);
            assert!(shows(&b, Some(&effect)), "{:?}", b.sim.glow());
            m.hand_back(b.soon()).unwrap();
            b.finish();
        }
    }
}

/// Somebody who wants the lights always on gets that, for as long as the mouse does not sleep.
#[test]
fn lights_that_never_go_off() {
    for effect in every_light() {
        let b = Bench::new(&g502(), Setup::default());
        let lighting = Lighting {
            idle_off_s: 0,
            ..lit(effect.clone())
        };
        let mut m = b.taken(Desired {
            lighting: Some(lighting),
            ..Desired::default()
        });
        b.events(&mut m, 100 * S);
        let requests = b.sim.requests();
        b.events(&mut m, 10_000 * S);
        assert!(shows(&b, Some(&effect)));
        assert_eq!(b.sim.requests(), requests);
        b.finish();
    }
}

/// A mouse that says nothing about rest, because it was lying still already when we asked. Our claim
/// must not keep it awake for ever.
#[test]
fn a_mouse_that_does_not_say_that_it_lies_still() {
    let unknowns = Unknowns {
        tells_rest_late: false,
        claim_keeps_awake: true,
        ..Unknowns::default()
    };
    let b = Bench::new(&g502(), unknowns.into());
    b.clock.advance(100 * S);
    let mut m = b.taken(wish(WAVE));
    b.events(&mut m, 599 * S);
    assert!(shows(&b, Some(&WAVE)));
    b.sim.act(Action::Sleep);
    assert!(!b.sim.is_asleep());
    b.events(&mut m, 500 * S);
    assert!(b.sim.is_asleep());
    b.finish();
}

/// Busy is no reason to stop.
#[test]
fn a_mouse_that_is_busy() {
    for (feature, function) in [
        (0x8071, 5),
        (0x8071, 8),
        (0x8071, 1),
        (0x8081, 1),
        (0x8081, 7),
    ] {
        let b = Bench::new(&g502(), Setup::default());
        b.sim.fault(feature, function, 0, 6, Fault::Refused(8));
        let mut m = b.taken(wish(picture()));
        assert_eq!(b.events(&mut m, 5 * S), []);
        assert!(shows(&b, Some(&picture())), "{:?}", b.sim.glow());
        b.finish();
    }
}

/// The mouse plays all of them by itself, so none costs more than a still colour as far as anybody
/// knows, and none goes off with a low battery.
#[test]
fn a_low_battery_changes_no_lights() {
    for effect in every_light() {
        let b = Bench::new(&g502(), Setup::default());
        let mut m = b.in_use(wish(effect.clone()));
        b.events(&mut m, 2 * S);
        let writes = light_writes(&b);
        for (percent, charging) in [(12, false), (3, false), (3, true), (90, false)] {
            b.sim.act(Action::Battery(Battery { percent, charging }));
            // Ends at once to tell of the battery.
            assert_eq!(b.events(&mut m, 100 * MS), []);
            assert_eq!(m.battery().unwrap().charging, charging);
            b.events(&mut m, 5 * S);
            assert!(shows(&b, Some(&effect)));
        }
        assert_eq!(light_writes(&b), writes);
        b.finish();
    }
}

/// Whatever the mouse refuses about its lights, it keeps everything else, and hears no more of it.
#[test]
fn a_mouse_that_refuses_its_lights() {
    let calls = [
        (0x8071, 5, WAVE),
        (0x8071, 1, WAVE),
        (0x8071, 1, picture()),
        (0x8081, 1, picture()),
        (0x8081, 7, picture()),
    ];
    let faults = [Fault::Refused(5), Fault::Refused(8), Fault::Refused(2)];
    for ((feature, function, light), fault) in calls
        .iter()
        .flat_map(|c| faults.iter().map(move |f| (c.clone(), f)))
    {
        println!("{feature:#x} {function} {light:?} {fault:?}");
        let b = Bench::new(&g502(), Setup::default());
        let found = b.as_found();
        b.sim.fault(feature, function, 0, u32::MAX, fault.clone());
        let mut m = b.open().unwrap();
        m.take_over(wish(light)).unwrap();
        b.received();
        let events = b.events(&mut m, 20 * S);
        assert_eq!(events.len(), 1, "{events:?}");
        assert!(failures(&events)[0].starts_with("lights: "));
        let requests = b.sim.requests();
        b.events(&mut m, 30 * S);
        assert_eq!(b.sim.requests(), requests);
        b.click_first(&mut m);
        assert_eq!(b.press(&mut m, "back", true), [button("back", true)]);
        b.press(&mut m, "back", false);
        // The hand-back says what it could not do, and does the rest.
        let lost = m.hand_back(b.soon()).unwrap();
        assert_eq!(lost.len(), usize::from(function == 5), "{lost:?}");
        assert!(b.sim.is_on_its_own());
        assert_eq!((b.sim.table(), b.owed()), (found.table, 0));
        b.finish();
    }
}

/// Other mice may not know the power of their lights. Then the effect is sent without it.
#[test]
fn a_mouse_that_does_not_tell_the_power_of_its_lights() {
    for skip in [0, 1] {
        for fault in [Fault::Refused(7), Fault::Refused(5), Fault::Refused(8)] {
            let b = Bench::new(&g502(), Setup::default());
            if skip == 1 {
                b.clock.advance(70 * S);
            }
            b.sim.fault(0x8071, 8, skip, u32::MAX, fault);
            let mut m = b.taken(wish(WAVE));
            assert_eq!(b.events(&mut m, 10 * S), []);
            let wave = |w: &(u16, u8, Vec<u8>)| (w.0, w.1, w.2[0]) == (0x8071, 1, 0xFF);
            assert!(sent(&b, 0).iter().any(wave));
            m.hand_back(b.soon()).unwrap();
            b.finish();
        }
    }
}

/// No room on the disk for what to give back later: then the lights are not touched.
#[test]
fn nothing_without_a_record() {
    let b = Bench::new(&g502(), Setup::default());
    let mut m = b.in_use(handle(&["back"]));
    std::fs::remove_dir_all(&b.state).unwrap();
    std::fs::write(&b.state, "").unwrap();
    m.set_desired(wish(STILL));
    let events = b.events(&mut m, S);
    assert!(
        failures(&events)[0].contains("cannot be saved"),
        "{events:?}"
    );
    assert_eq!(light_writes(&b), 0);
    std::fs::remove_file(&b.state).unwrap();
    m.hand_back(b.soon()).unwrap();
    b.finish();
}

/// It is painting, and we do not paint over it, also if we were about to send ours once more. The
/// buttons stay ours.
#[test]
fn another_program_with_the_same_idea() {
    let paint = |red| foreign(1, &[0, 1, red, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]);
    for after in [300 * MS, 2 * S] {
        let b = Bench::new(&g502(), Setup::default());
        let found = b.as_found();
        let mut m = b.in_use(handle(&["back"]));
        b.events(&mut m, 2 * S);
        m.set_desired(wish(WAVE));
        b.events(&mut m, after);
        b.sim.act(foreign(5, &[1, 3, 5]));
        b.sim.act(paint(9));
        let events = b.events(&mut m, 5 * S);
        assert_eq!(events.len(), 1);
        assert!(failures(&events)[0].contains("another app"));
        assert!(matches!(b.sim.glow(), Glow::Effect(1, p) if p[0] == 9));
        let requests = b.sim.requests();
        for red in 10..200 {
            b.sim.act(paint(red));
            assert_eq!(b.events(&mut m, 100 * MS), []);
        }
        assert_eq!(b.sim.requests(), requests);
        assert_eq!(b.press(&mut m, "back", true), [button("back", true)]);
        b.press(&mut m, "back", false);
        // Whoever chooses something else means it.
        m.set_desired(wish(STILL));
        b.events(&mut m, S);
        assert!(shows(&b, Some(&STILL)));
        m.hand_back(b.soon()).unwrap();
        assert_eq!(b.as_found(), found);
        b.finish();
    }
}

/// Another program sends the mouse back to its own mode while a wave runs. We put it back once, and
/// the mouse paints its own light after that.
#[test]
fn the_lights_after_a_change_of_the_mode() {
    let b = Bench::new(&g502(), Setup::default());
    let mut m = b.in_use(wish(WAVE));
    b.events(&mut m, 2 * S);
    b.sim.act(Action::foreign_mode(1));
    assert_eq!(b.events(&mut m, 5 * S), [NativeEvent::Interfered]);
    assert!(!b.sim.is_on_its_own());
    assert!(shows(&b, Some(&WAVE)), "{:?}", b.sim.glow());
    m.hand_back(b.soon()).unwrap();
    b.finish();
}

const RELEASE: [u8; 3] = [1, 0, 0];

/// To give the lights back takes the mouse half a second, or for ever if its answer gets lost. The DPI and
/// the buttons of the next profile do not wait for that.
#[test]
fn nothing_waits_for_the_lights_to_be_given_back() {
    for fault in [None, Some(Fault::ReplyLost), Some(Fault::RequestLost)] {
        for lights_again in [false, true] {
            println!("{fault:?}, {lights_again}");
            let b = Bench::new(&g502(), Setup::default());
            let found = b.as_found();
            let mut m = b.in_use(wish(WAVE));
            b.events(&mut m, 2 * S);
            let from = light_writes(&b);
            if let Some(fault) = &fault {
                b.sim.fault(0x8071, 5, 0, 1, fault.clone());
            }
            m.set_desired(handle(&["back"]));
            assert_eq!(b.events(&mut m, 20 * MS), []);
            // Somebody has gone on already, to a profile with another button.
            m.set_desired(Desired {
                dpi: Some(3200),
                lighting: lights_again.then(|| lit(STILL)),
                ..handle(&["back", "forward"])
            });
            assert_eq!(b.events(&mut m, 80 * MS), []);
            assert_eq!(b.sim.dpi(), 3200);
            b.received();
            assert_eq!(b.press(&mut m, "forward", true), [button("forward", true)]);
            assert_eq!(
                b.press(&mut m, "forward", false),
                [button("forward", false)]
            );
            assert_eq!(b.received(), []);

            // The lights come after that, and no claim while the mouse may still be letting go.
            let all = sent(&b, from);
            assert!(all.iter().all(|w| *w == of(0x8071, 5, &RELEASE)), "{all:?}");
            b.events(&mut m, 5 * S);
            assert_eq!(b.sim.lights_are_claimed(), lights_again);
            assert!(
                shows(&b, lights_again.then_some(&STILL)),
                "{:?}",
                b.sim.glow()
            );
            assert_eq!(m.hand_back(b.soon()).unwrap(), Vec::<String>::new());
            assert_eq!((b.as_found(), b.owed()), (found, 0));
            b.finish();
        }
    }
}

/// "Device default" is one request, however often the mouse sleeps after it.
#[test]
fn given_back_once() {
    let b = Bench::new(&g502(), Setup::default());
    let found = b.as_found();
    let mut m = b.in_use(wish(WAVE));
    b.events(&mut m, 2 * S);
    let from = light_writes(&b);
    m.set_desired(handle(&["back"]));
    b.events(&mut m, S);
    let sleeps = [Action::Sleep, Action::Wake];
    let switched = [Action::SwitchOff, Action::SwitchOn];
    for action in [sleeps.clone(), switched, sleeps].concat() {
        b.sim.act(action);
        b.events(&mut m, 10 * S);
    }
    assert_eq!(m.hand_back(b.soon()).unwrap(), Vec::<String>::new());
    assert_eq!(sent(&b, from), [of(0x8071, 5, &RELEASE)]);
    assert_eq!((b.as_found(), b.owed()), (found, 0));

    // One that the mouse may never have got is sent again when it is back.
    let mut m = b.in_use(wish(WAVE));
    b.events(&mut m, 2 * S);
    b.sim.fault(0x8071, 5, 0, 1, Fault::RequestLost);
    m.set_desired(handle(&["back"]));
    b.events(&mut m, 20 * MS);
    let from = light_writes(&b);
    b.sim.act(Action::Sleep);
    b.events(&mut m, 10 * S);
    b.sim.act(Action::Wake);
    b.events(&mut m, 10 * S);
    assert_eq!(sent(&b, from), [of(0x8071, 5, &RELEASE)]);
    b.finish();
}

/// What was left to another program stays with it when the mouse has slept, and when we end.
#[test]
fn another_program_keeps_the_lights() {
    let theirs = |b: &Bench| {
        b.sim.act(foreign(5, &[1, 3, 5]));
        b.sim
            .act(foreign(1, &[0, 1, 9, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]));
    };
    let is_theirs = |b: &Bench| matches!(b.sim.glow(), Glow::Effect(1, p) if p[0] == 9);
    for chooses in [false, true] {
        let b = Bench::new(&g502(), Setup::default());
        let mut m = b.in_use(wish(WAVE));
        b.events(&mut m, 2 * S);
        theirs(&b);
        assert_eq!(failures(&b.events(&mut m, 5 * S)).len(), 1);
        let writes = light_writes(&b);
        for (away, back) in [
            (Action::Sleep, Action::Wake),
            (Action::SwitchOff, Action::SwitchOn),
        ] {
            b.sim.act(away);
            b.events(&mut m, 10 * S);
            b.sim.act(back);
            b.events(&mut m, 2 * S);
            theirs(&b);
            let events = b.events(&mut m, 5 * S);
            assert_eq!(failures(&events), Vec::<&str>::new());
        }
        assert_eq!(light_writes(&b), writes);
        assert!(is_theirs(&b));
        if chooses {
            // Somebody does choose, and may go back to what it was before.
            for effect in [STILL, WAVE] {
                m.set_desired(wish(effect.clone()));
                b.events(&mut m, 2 * S);
                assert!(shows(&b, Some(&effect)), "{:?}", b.sim.glow());
            }
        }
        assert_eq!(m.hand_back(b.soon()).unwrap(), Vec::<String>::new());
        assert_eq!((is_theirs(&b), b.owed()), (!chooses, 0));
        b.finish();
    }
}

/// The mouse paints its own light over ours half a second after it woke up. However long the radio needs for
/// our colors just then, a second later all of ours is sent once more, from the start.
#[test]
fn answers_get_lost_while_the_colors_are_sent() {
    let lost = [Fault::ReplyLost, Fault::RequestLost, Fault::Refused(8)];
    let late = [100, 200, 300, 450].map(|ms| Fault::Late(ms * MS));
    for fault in lost.into_iter().chain(late) {
        // How often in each of the requests that make up the picture.
        for n in 0..4u32.pow(3) {
            let times = [n % 4, n / 4 % 4, n / 16];
            let b = Bench::new(&g502(), Setup::default());
            let mut m = b.in_use(wish(picture()));
            b.events(&mut m, 3 * S);
            b.sim.act(Action::Sleep);
            b.events(&mut m, 10 * S);
            let requests = [(0x8071, 1), (0x8081, 1), (0x8081, 7)];
            for ((feature, function), times) in requests.into_iter().zip(times) {
                b.sim.fault(feature, function, 0, times, fault.clone());
            }
            b.sim.act(Action::Wake);
            let said = b.events(&mut m, 20 * S);
            assert_eq!(failures(&said), Vec::<&str>::new(), "{times:?} {fault:?}");
            let glow = b.sim.glow();
            assert!(shows(&b, Some(&picture())), "{times:?} {fault:?}: {glow:?}");
            b.finish();
        }
    }
}

/// Dark after the time that somebody chose, and not before. A minute later the lights are the mouse's own,
/// in case it cannot sleep otherwise; then only Linux can tell that somebody moves it.
#[test]
fn dark_when_somebody_wants_it() {
    for claim_keeps_awake in [false, true] {
        for minutes in [1, 5, 10, 30] {
            println!("{claim_keeps_awake}, {minutes}");
            let unknowns = Unknowns {
                claim_keeps_awake,
                ..Unknowns::default()
            };
            let b = Bench::new(&g502(), unknowns.into());
            let lighting = Lighting {
                idle_off_s: 60 * minutes,
                ..lit(WAVE)
            };
            let mut m = b.in_use(Desired {
                lighting: Some(lighting),
                ..Desired::default()
            });
            let dark = u32::from(minutes) * 60 * S;
            b.events(&mut m, dark - S);
            assert!(shows(&b, Some(&WAVE)), "{:?}", b.sim.glow());
            // The word that it lies still can come a moment late.
            b.events(&mut m, 2 * S);
            assert!(is_dark(&b), "{:?}", b.sim.glow());
            let lets_go = dark.max(300 * S) + 60 * S;
            b.events(&mut m, lets_go - dark - 2 * S);
            assert!(b.sim.lights_are_claimed() && is_dark(&b) && !m.is_silent());
            // `next_event` ends early, so that whoever calls it can look at the input node.
            let end = b.clock.now() + 100 * S;
            assert_eq!(m.next_event(end).unwrap(), None);
            assert!(b.clock.now() < end && m.is_silent());
            assert!(!b.sim.lights_are_claimed());

            b.sim.act(Action::Wake);
            m.moved();
            assert!(!m.is_silent());
            b.events(&mut m, 100 * MS);
            assert!(shows(&b, Some(&WAVE)), "{:?}", b.sim.glow());

            // It falls asleep after that, and tells by itself that it is back.
            b.events(&mut m, lets_go + 10 * S);
            assert!(m.is_silent());
            b.sim.act(Action::Sleep);
            b.events(&mut m, 1000 * S);
            assert!(b.sim.is_asleep() && !m.is_silent());
            b.sim.act(Action::Wake);
            b.events(&mut m, 2 * S);
            assert!(shows(&b, Some(&WAVE)), "{:?}", b.sim.glow());
            m.hand_back(b.soon()).unwrap();
            b.finish();
        }
    }
}

/// The evidence is from one model. A file of the person's own for another one changes nothing about that,
/// whatever it is called; nor does one for that model take anything away.
#[test]
fn only_a_mouse_that_somebody_has_looked_at() {
    let lights = |m: &HidppMouse| m.mouse().capabilities.lights.clone();
    let why = |m: &HidppMouse| {
        let limit = m.limits().iter().find(|l| l.about == Topic::Lights);
        limit.map(|l| l.why.clone()).unwrap_or_default()
    };
    let mut other = g502();
    other.matches.usb = vec!["046d:c0fe".into()];
    other.matches.receiver = vec!["046d:40fe".into()];
    let b = Bench::new(&other, Setup::default());
    let mut m = open_real(&b);
    assert_eq!(lights(&m), None);
    assert!(why(&m).contains("not tested yet"), "{}", why(&m));
    m.take_over(wish(STILL)).unwrap();
    b.events(&mut m, 5 * S);
    m.hand_back(b.soon()).unwrap();
    assert_eq!(light_writes(&b), 0);
    b.finish();

    let mut own = g502();
    own.id = "mine".into();
    let b = Bench::new(&own, Setup::default());
    assert!(lights(&open_real(&b)).is_some());

    // The same model, but it says of its lights that they can keep an effect.
    let b = Bench::new(&g502(), Setup::default());
    // The mouse itself and the five effects of all lights together come first.
    let answer = Fault::Answers(vec![0, 0xFF, 0, 1, 4, 1, 1]);
    b.sim.fault(0x8071, 0, 6, 1, answer);
    let m = open_real(&b);
    assert_eq!(lights(&m), None);
    assert!(why(&m).contains("can keep"), "{}", why(&m));
    assert_eq!(light_writes(&b), 0);
    b.finish();
}

#[test]
fn an_older_mouse_with_zones() {
    let setup = Setup {
        light_zones: true,
        ..Setup::default()
    };
    let b = Bench::new(&g502(), setup);
    let found = b.as_found();
    let mut m = b.in_use(Desired::default());
    b.events(&mut m, S);
    // Of these mice nobody has seen the byte for "change to it at once", so it stays 0.
    let is_shown = |effect: &LightEffect| match (effect, b.sim.glow()) {
        (LightEffect::Static { color }, Glow::Effect(1, p)) => {
            p == [color.r / 2, color.g / 2, color.b / 2, 0, 0, 0, 0, 0, 0, 0]
        }
        _ => shows(&b, Some(effect)),
    };
    for effect in every_light() {
        m.set_desired(wish(effect.clone()));
        let events = b.events(&mut m, 100 * MS);
        if matches!(
            effect,
            LightEffect::PerLed { .. } | LightEffect::Wave { .. } | LightEffect::Signature
        ) {
            // Left out, and said.
            assert_eq!(failures(&events).len(), 1);
            assert!(shows(&b, None));
        } else {
            assert_eq!(events, []);
            assert!(is_shown(&effect), "{:?}", b.sim.glow());
        }
    }
    m.set_desired(wish(STILL));
    // It never says that it rests, so they stay on, and nobody asks.
    b.events(&mut m, 2 * S);
    let requests = b.sim.requests();
    b.events(&mut m, 2000 * S);
    assert_eq!(b.sim.requests(), requests);
    assert!(is_shown(&STILL));
    drop(m);
    b.open().unwrap().hand_back(b.soon()).unwrap();
    assert_eq!(b.as_found(), found);
    b.finish();
}
