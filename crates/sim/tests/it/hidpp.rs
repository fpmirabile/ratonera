//! The Logitech driver against the simulated mouse: normal use.
use crate::common::{self, *};
use ratonera_input::InputEvent;
use ratonera_model::clock::Clock;
use ratonera_model::device::DpiRange;
use ratonera_model::ipc::{BatteryLevel, Topic};
use ratonera_model::{
    BTN_EXTRA, BTN_LEFT, BTN_SIDE, Config, DeviceSpec, DpiSettings, Lifetime, LightEffect, Path,
};
use ratonera_proto::hidpp::{HidppMouse, Transport, paired};
use ratonera_proto::{Desired, Error, NativeEvent, NativeMouse};
use ratonera_sim::hidpp::{Action, Battery, Fault, Model, Setup, SimTransport, Unknowns};

/// Take over, press everything, hand back.
fn whole_life(spec: &DeviceSpec, setup: Setup) {
    let seed = setup.seed;
    let b = Bench::new(spec, setup.clone());
    let found = b.as_found();
    let mut m = b.open().unwrap();
    assert_eq!(b.as_found(), found, "looking changed the mouse");
    if !setup.model.table_readable_onboard {
        return; // `a_mouse_that_answers_zeros`
    }
    b.received();

    let c = m.mouse().capabilities.clone();
    let buttons = c.buttons.unwrap();
    assert_eq!(buttons.path, Path::Native);
    assert_eq!(buttons.remappable.len(), spec.buttons.len() - 1);
    let dpi = c.dpi.unwrap();
    let rates = c.report_rates_hz.unwrap();
    // Nobody has reported whether the mouse keeps what the newer features set.
    let lifetime = match setup.extended {
        true => Lifetime::Stored,
        false => Lifetime::Temporary,
    };
    assert_eq!((dpi.lifetime, rates.lifetime), (lifetime, lifetime));
    assert_eq!(dpi.values, [spec.dpi.unwrap()]);
    assert_eq!(rates.values, spec.report_rates_hz);
    assert_eq!(m.battery().unwrap().percent.unwrap_or(47), 47);

    // First without any wish: nothing may feel different, except for who does the work.
    m.take_over(Desired::default()).unwrap();
    assert_eq!(
        (b.sim.dpi(), b.sim.report_rate_hz()),
        (found.dpi, found.rate)
    );
    assert_eq!(b.owed(), 1);
    let everything = buttons.remappable.iter().cloned().collect();
    let effect = LightEffect::Static { color: common::RED };
    let lighting = c.lights.is_some().then(|| lit(effect.clone()));
    for handled in [Default::default(), everything] {
        let desired = Desired {
            lighting: lighting.clone(),
            handled,
            dpi: Some(spec.dpi.unwrap().min),
            report_rate_hz: Some(500),
            watch: false,
        };
        m.set_desired(desired.clone());
        assert_eq!(b.events(&mut m, 100 * MS), []);
        assert_eq!(
            (b.sim.dpi(), b.sim.report_rate_hz()),
            (spec.dpi.unwrap().min, 500)
        );
        // Until the mouse has painted its own light once more, and we ours.
        assert_eq!(b.events(&mut m, S), []);
        assert!(shows(&b, lighting.is_some().then_some(&effect)));
        for button in &spec.buttons {
            let id = button.id.to_string();
            let events = [b.press(&mut m, &id, true), b.press(&mut m, &id, false)].concat();
            // Clicks by itself, or tells us. Never both, never neither.
            let ours = desired.handled.contains(&button.id) || button.code().is_none();
            let (told, clicked) = if ours {
                let both = vec![common::button(&id, true), common::button(&id, false)];
                (both, vec![])
            } else {
                let code = button.code().unwrap();
                let both = [InputEvent::key(code, true), InputEvent::key(code, false)];
                (vec![], both.to_vec())
            };
            assert_eq!((events, b.received()), (told, clicked), "{id}, seed {seed}");
        }
    }

    // Without a wish for the polling rate the mouse has its own again. What it may keep for good is
    // not written once more; no profile can ask for that either (`Config::validate`).
    m.set_desired(Desired::default());
    assert_eq!(b.events(&mut m, 100 * MS), []);
    let after = match lifetime {
        Lifetime::Temporary => (found.rate, Some(found.rate)),
        Lifetime::Stored => (500, None),
    };
    assert_eq!((b.sim.report_rate_hz(), m.own_report_rate_hz()), after);
    assert!(!b.sim.lights_are_claimed());

    m.hand_back(b.soon()).unwrap();
    assert_eq!(b.as_found(), found);
    assert_eq!(b.owed(), 0);
    b.press(&mut m, "left", true);
    b.press(&mut m, "left", false);
    assert_eq!(b.received().len(), 2);
    b.finish();
}

#[test]
fn every_mouse_with_every_unknown_behaviour() {
    for spec in every_mouse() {
        for (name, setup) in Setup::each() {
            println!("{}: {name}", spec.id);
            whole_life(&spec, setup);
        }
    }
}

#[test]
fn every_mouse_however_it_is_built() {
    for spec in every_mouse() {
        for seed in 0..20 {
            // See `dpi_buttons_are_not_left_dead`.
            let spec = match seed % 2 {
                0 => without_dpi_buttons(&spec),
                _ => spec.clone(),
            };
            whole_life(
                &spec,
                Setup {
                    seed,
                    extended: seed % 2 == 0,
                    battery_feature: [0x1000, 0x1001, 0x1004][seed as usize % 3],
                    unnamed_buttons: (seed % 4) as u8,
                    slot: [Some(1), None, Some(3)][seed as usize % 3],
                    ..Setup::default()
                },
            );
        }
    }
}

#[test]
fn looking_changes_nothing() {
    let b = Bench::new(&g502(), Setup::default());
    let mut m = b.open().unwrap();
    assert_eq!(m.mouse().name, "Logitech G502 X PLUS");
    // The mouse still runs its own DPI buttons, and we stay out of it. It only says so.
    let before = b.sim.dpi();
    assert_eq!(b.press(&mut m, "dpi_up", true), [NativeEvent::OwnDpi]);
    assert!(b.sim.dpi() > before);
    assert_eq!(b.press(&mut m, "dpi_up", false), []);
    m.set_desired(handle(&["back"]));
    m.hand_back(b.soon()).unwrap();
    assert_eq!(b.events(&mut m, S), []);
    assert_eq!(b.sim.writes(), []);
    assert_eq!(b.owed(), 0);
    b.finish();
}

#[test]
fn its_own_dpi_steps_after_it_was_ours() {
    let b = Bench::new(&g502(), Setup::default());
    let mut m = b.in_use(handle(&["back"]));
    m.hand_back(b.soon()).unwrap();
    assert_eq!(b.press(&mut m, "dpi_up", true), [NativeEvent::OwnDpi]);
    assert_eq!(b.press(&mut m, "dpi_up", false), []);
    b.finish();
}

/// Nothing is written for it. DPI shift is the unknown P12: the answer is as the mouse gives it, and it
/// is over with the button either way.
#[test]
fn its_own_dpi_steps_can_be_followed() {
    for shift_is_told in [true, false] {
        let unknowns = Unknowns {
            shift_is_told,
            ..Unknowns::default()
        };
        let b = Bench::new(&g502(), unknowns.into());
        let mut m = b.open().unwrap();
        let mut now = |b: &Bench, id: &str, down| {
            let events = b.press(&mut m, id, down);
            let own = m.own_dpi().unwrap().unwrap();
            (events, own.stages[own.active])
        };
        let told = || vec![NativeEvent::OwnDpi];
        assert_eq!(now(&b, "left", true), (vec![], 1200));
        assert_eq!(now(&b, "left", false), (vec![], 1200));
        for (id, dpi) in [("dpi_up", 1600), ("dpi_up", 2400), ("dpi_down", 1600)] {
            assert_eq!(now(&b, id, true), (told(), dpi), "{id}");
            assert_eq!(now(&b, id, false), (vec![], dpi));
        }
        let shifted = now(&b, "dpi_shift", true).0;
        assert_eq!(shifted.len(), usize::from(shift_is_told));
        assert_eq!(now(&b, "dpi_shift", false).1, 1600);
        // The profile button too: each stored profile has steps of its own.
        let profile = b.sim.profile();
        assert_eq!(now(&b, "profile_cycle", true).0, told());
        assert_ne!(b.sim.profile(), profile);
        assert_eq!(now(&b, "profile_cycle", false).0, vec![]);
        assert_eq!((b.sim.writes(), b.owed()), (vec![], 0));
        b.finish();
    }
}

#[test]
fn wishes_the_mouse_cannot_fulfil() {
    let b = Bench::new(&g502(), Setup::default());
    let mut m = b.open().unwrap();
    let dpi = |dpi| Desired {
        dpi: Some(dpi),
        ..Desired::default()
    };
    let rate = Desired {
        report_rate_hz: Some(8000),
        ..Desired::default()
    };
    let wrong = [
        handle(&["left"]),
        handle(&["linux:272"]),
        handle(&["no_such_button"]),
        dpi(26000),
        dpi(810),
        rate,
    ];
    for desired in wrong.clone() {
        assert!(matches!(m.take_over(desired), Err(Error::Refused(_))));
    }
    assert_eq!(b.sim.writes(), []);
    assert_eq!(b.owed(), 0);

    m.take_over(dpi(1600)).unwrap();
    b.click_first(&mut m);
    for mut desired in wrong {
        desired.handled.insert("back".into());
        m.set_desired(desired);
        let events = b.events(&mut m, 50 * MS);
        assert!(matches!(events[..], [NativeEvent::Failed(_)]), "{events:?}");
        assert_eq!(b.sim.dpi(), 1600);
        // What was right about the wish is done.
        assert_eq!(b.press(&mut m, "back", true), [button("back", true)]);
        assert_eq!(b.press(&mut m, "back", false), [button("back", false)]);
    }
    b.finish();
}

#[test]
fn a_mouse_without_a_device_file_that_does_not_tell_its_buttons() {
    for slot in [Some(1), None] {
        let setup = Setup {
            slot,
            unnamed_buttons: 1,
            ..Setup::default()
        };
        let mut b = Bench::new(&paper(), setup);
        b.spec = None;
        let mut m = b.open().unwrap();
        assert_eq!(m.mouse().name, "Logitech G305 (paper)");
        assert_eq!(m.mouse().capabilities, Default::default());
        assert_eq!(m.battery().unwrap().percent, Some(47));
        assert_eq!(m.limits().len(), 1);
        let refused = m.take_over(Desired::default());
        assert!(matches!(refused, Err(Error::Unsupported(_))));
        assert_eq!(b.sim.writes(), []);
        b.finish();
    }
}

/// Everything from the mouse itself: which buttons it has, what they do and where they report.
#[test]
fn a_mouse_without_a_device_file_describes_itself() {
    for (name, setup) in Setup::each() {
        let file = ratonera_model::device::named("g502-x-plus").unwrap();
        let mut b = Bench::new(&file, setup);
        b.spec = None;
        let m = b.open().unwrap();
        let learned = m.mouse().spec.clone().expect(name);
        assert_eq!(b.sim.writes(), [], "{name}: only reads");
        assert_eq!(learned.name, file.name, "{name}");
        for ours in &file.buttons {
            let same = |b: &&ratonera_model::device::ButtonSpec| b.spy_bit == ours.spy_bit;
            let b = learned.buttons.iter().find(same).expect(name);
            assert_eq!(
                (b.native, b.factory),
                (ours.native, ours.factory),
                "{name}: {}",
                ours.id
            );
        }
        assert_eq!(learned.buttons.len(), file.buttons.len(), "{name}");
        let learned = m.mouse().capabilities.clone();
        drop(m);
        b.spec = Some(file);
        let described = b.open().unwrap().mouse().capabilities.clone();
        assert_eq!(learned.dpi, described.dpi, "{name}");
        assert_eq!(
            learned.buttons.map(|b| b.remappable.len()),
            described.buttons.map(|b| b.remappable.len()),
            "{name}"
        );
    }
}

/// In host mode the mouse stops doing the work of its DPI buttons. A person's file cannot say how to
/// hear them, so the mouse is left as it is, whatever the file says or leaves out about them.
#[test]
fn a_file_of_the_person_never_costs_the_dpi_buttons() {
    let mut left_out = g502();
    left_out.family = None;
    left_out.buttons.iter_mut().for_each(|b| b.spy_bit = None);
    let mut guessed = left_out.clone();
    left_out.buttons.retain(|b| b.factory.is_none());
    for (b, code) in { guessed.buttons.iter_mut() }
        .filter(|b| b.code().is_none())
        .zip(277..)
    {
        (b.native, b.factory, b.linux_code) = (None, None, Some(code));
    }
    guessed.leds.clear();
    guessed.check().unwrap();
    for file in [left_out, guessed] {
        let mut b = Bench::new(&g502(), Setup::default());
        b.spec = Some(file);
        let mut m = b.open().unwrap();
        assert_eq!(m.mouse().capabilities, Default::default());
        let refused = m.take_over(Desired::default());
        assert!(matches!(refused, Err(Error::Unsupported(_))));
        let before = b.sim.dpi();
        b.press(&mut m, "dpi_up", true);
        b.press(&mut m, "dpi_up", false);
        assert!(b.sim.dpi() > before);
        assert_eq!(b.sim.writes(), []);
        b.finish();
    }
}

/// The device file calls the right button "left". Trusting it would silence the real left one.
#[test]
fn a_device_file_with_left_and_right_swapped() {
    for spec in every_mouse() {
        let mut b = Bench::new(&spec, Setup::default());
        let mut wrong = spec.clone();
        for id in ["left", "right"] {
            let other = if id == "left" { "right" } else { "left" };
            let bit = spec.button(&other.into()).unwrap().spy_bit;
            let button = wrong.buttons.iter_mut().find(|b| b.id == id.into());
            button.unwrap().spy_bit = bit;
        }
        b.spec = Some(wrong);
        let mut m = b.open().unwrap();
        assert_eq!(m.mouse().capabilities, Default::default());
        assert!(m.limits()[0].why.contains("left"), "{:?}", m.limits());
        assert!(m.take_over(handle(&["right"])).is_err());
        assert_eq!(b.sim.writes(), []);
        b.finish();
    }
}

/// It does not say what its buttons do. A device file that does is not enough to take it over.
#[test]
fn a_mouse_that_answers_zeros() {
    let mut b = Bench::new(&g502(), hides_its_table().into());
    for map in [None, Some(b.sim.stock_table())] {
        let mut spec = g502();
        spec.factory_button_map = map;
        spec.check().unwrap();
        b.spec = Some(spec);
        let mut m = b.open().unwrap();
        assert_eq!(m.mouse().capabilities, Default::default());
        let limits = m.limits();
        assert_eq!(limits.len(), 1);
        assert!(limits[0].why.contains("does not say what its buttons do"));
        assert!(m.take_over(Desired::default()).is_err());
        assert_eq!((b.sim.writes(), b.owed()), (vec![], 0));
    }
    b.finish();
}

fn hides_its_table() -> Model {
    Model {
        table_readable_onboard: false,
        spy_silences_onboard: true,
        ..Model::default()
    }
}

/// On such a mouse 0 does not silence, so the click arrives twice. No program can notice; only
/// test T3 with the real mouse can. What must hold is that nothing gets lost or stuck.
#[test]
fn a_model_that_cannot_be_silenced() {
    let setup = Setup::from(Model {
        zero_mutes: false,
        ..Model::default()
    });
    let b = Bench::new(&g502(), setup);
    let found = b.as_found();
    let mut m = b.taken(handle(&["back"]));
    b.press(&mut m, "left", true);
    b.press(&mut m, "left", false);
    let left = [true, false].map(|down| InputEvent::key(BTN_LEFT, down));
    assert_eq!(b.received(), left);
    b.press(&mut m, "back", true);
    b.press(&mut m, "back", false);
    assert_eq!(b.received().len(), 2);
    m.hand_back(b.soon()).unwrap();
    assert_eq!(b.as_found(), found);
    b.finish();
}

/// A mouse with plain buttons only and no way to hear them still gets DPI and polling rate.
#[test]
fn no_button_reports_but_nothing_to_lose() {
    let mut plain = paper();
    plain.buttons.retain(|b| b.factory.is_none());
    for (slot, button) in (0..).zip(&mut plain.buttons) {
        button.spy_bit = Some(slot);
    }
    for (spec, offered) in [(plain, true), (paper(), false)] {
        let setup = Setup {
            without: vec![0x8110],
            ..Setup::default()
        };
        let b = Bench::new(&spec, setup);
        let mut m = b.open().unwrap();
        let c = &m.mouse().capabilities;
        assert_eq!(c.buttons, None);
        assert_eq!(c.dpi.is_some(), offered);
        if offered {
            let found = b.as_found();
            m.take_over(Desired {
                dpi: Some(400),
                ..Desired::default()
            })
            .unwrap();
            assert_eq!(b.sim.dpi(), 400);
            m.hand_back(b.soon()).unwrap();
            assert_eq!(b.as_found(), found);
        }
        b.finish();
    }
}

#[test]
fn missing_features_are_not_offered() {
    let missing = |spec: &DeviceSpec, feature| {
        let setup = Setup {
            without: vec![feature],
            ..Setup::default()
        };
        let b = Bench::new(spec, setup);
        let mut m = b.open().unwrap();
        let c = m.mouse().capabilities.clone();
        let _ = m.take_over(Desired::default());
        b.events(&mut m, S);
        m.hand_back(b.soon()).unwrap();
        b.finish();
        (
            c.buttons.is_some(),
            c.dpi.is_some(),
            c.report_rates_hz.is_some(),
            m.battery().is_some(),
        )
    };
    let without = |feature| missing(&g502(), feature);
    let plain = without_dpi_buttons(&g502());
    assert_eq!(missing(&plain, 0x2201), (true, false, true, true));
    assert_eq!(without(0x8060), (true, true, false, true));
    assert_eq!(without(0x1004), (true, true, true, false));
    assert_eq!(without(0x0003), (true, true, true, true));
    assert_eq!(without(0x1D4B), (true, true, true, true));
    // Without these, taking over would cost buttons or might write into the mouse.
    assert_eq!(without(0x2201), (false, false, false, true));
    assert_eq!(without(0x8110), (false, false, false, true));
    assert_eq!(without(0x8100), (false, false, false, true));
}

/// What its DPI buttons go through before we take it over, so that they can go on like that.
#[test]
fn the_dpi_steps_it_has_by_itself() {
    let steps = |active| DpiSettings {
        stages: vec![800, 1200, 1600, 2400, 3200],
        active,
        shift: 800,
    };
    for spec in every_mouse() {
        let b = Bench::new(&spec, Setup::default());
        let mut m = b.open().unwrap();
        assert_eq!(m.own_dpi().unwrap(), Some(steps(1)));
        let mine = if spec.id == "g502-x-plus" {
            "dpi_up"
        } else {
            "dpi"
        };
        b.press(&mut m, mine, true);
        b.press(&mut m, mine, false);
        assert_eq!(b.sim.dpi(), 1600);
        assert_eq!(m.own_dpi().unwrap(), Some(steps(2)));
        assert_eq!(b.sim.writes(), []);

        // Our own changes are not what the mouse had, neither now nor after a crash.
        let wish = Desired {
            dpi: Some(3200),
            ..Desired::default()
        };
        m.take_over(wish).unwrap();
        assert_eq!(m.own_dpi().unwrap(), Some(steps(2)));
        assert_eq!(b.events(&mut m, S), []);
        assert_eq!(b.sim.dpi(), 3200);
        drop(m);
        assert_eq!(b.open().unwrap().own_dpi().unwrap(), Some(steps(2)));
        b.finish();
    }
}

#[test]
fn dpi_steps_that_cannot_be_read() {
    let ready_made = DpiSettings {
        stages: vec![400, 800, 1200, 1600, 3200],
        active: 2,
        shift: 400,
    };
    // Refused, or an answer that does not fit its checksum.
    for (function, fault) in [
        (4, Fault::Refused(5)),
        (5, Fault::Refused(5)),
        (5, Fault::Ignored),
    ] {
        let b = Bench::new(&g502(), Setup::default());
        let mut m = b.open().unwrap();
        b.sim.fault(0x8100, function, 0, 1, fault);
        assert_eq!(m.own_dpi().unwrap(), Some(ready_made.clone()));
        b.finish();
    }
    // Lost is not the same: asking again helps.
    let b = Bench::new(&g502(), Setup::default());
    let mut m = b.open().unwrap();
    b.sim.fault(0x8100, 5, 0, 3, Fault::RequestLost);
    assert!(matches!(m.own_dpi(), Err(Error::Timeout)));
    assert_eq!(m.own_dpi().unwrap().unwrap().stages.len(), 5);
    b.sim.act(Action::Sleep);
    assert!(matches!(m.own_dpi(), Err(Error::Offline)));
    b.finish();
}

/// It is somewhere else than the steps, and the mouse says no steps: it stays where it is.
#[test]
fn a_dpi_between_the_steps() {
    let b = Bench::new(&g502(), Setup::default());
    b.sim.act(Action::Foreign {
        feature: 0x2201,
        function: 3,
        params: vec![0, 0x03, 0xE8],
        software: 0x0B,
    });
    let mut m = b.open().unwrap();
    b.sim.fault(0x8100, 4, 0, 1, Fault::Refused(5));
    let own = m.own_dpi().unwrap().unwrap();
    assert_eq!((own.stages.len(), own.stages[own.active]), (5, 1000));
    // A profile may have them, or the mouse could not be used with any.
    let mut config = Config::default();
    config.profiles[0].dpi = Some(own);
    config.validate(m.mouse()).unwrap();
    b.finish();
}

/// In host mode the mouse stops its DPI buttons, and here nobody could do their work instead.
#[test]
fn dpi_buttons_are_not_left_dead() {
    let newer = Setup {
        extended: true,
        ..Setup::default()
    };
    let no_dpi = Setup {
        without: vec![0x2201],
        ..Setup::default()
    };
    for (setup, reason) in [(newer, "stores"), (no_dpi, "not replace")] {
        for spec in every_mouse() {
            let b = Bench::new(&spec, setup.clone());
            let mut m = b.open().unwrap();
            assert_eq!(m.mouse().capabilities, Default::default());
            assert!(
                m.limits()[0].why.contains("DPI buttons"),
                "{:?}",
                m.limits()
            );
            // The true one of the two, for whoever only knows that it is some mouse.
            let any_brand: &dyn NativeMouse = &m;
            assert!(
                any_brand.limits()[0].why.contains(reason),
                "{:?}",
                m.limits()
            );
            let refused = m.take_over(Desired::default());
            assert!(matches!(refused, Err(Error::Unsupported(_))));
            assert_eq!(m.own_dpi().unwrap(), None);
            assert_eq!(b.sim.writes(), []);
            b.finish();
        }
    }
}

/// The window shows a reason where it belongs, without reading its text.
#[test]
fn each_reason_says_what_it_is_about() {
    for (spec, about) in [
        (g502(), vec![Topic::Speed, Topic::Buttons]),
        (without_dpi_buttons(&g502()), vec![Topic::Speed]),
    ] {
        let b = Bench::new(&spec, Setup::default());
        // Not a list of DPI values: it goes backwards.
        let list = vec![0, 0x0C, 0x80, 0x03, 0x20, 0, 0];
        b.sim.fault(0x2201, 1, 0, 9, Fault::Answers(list));
        let m = b.open().unwrap();
        assert_eq!(m.mouse().capabilities.dpi, None);
        let found: Vec<_> = m.limits().iter().map(|l| l.about).collect();
        assert_eq!(found, about, "{:?}", m.limits());
        b.finish();
    }
}

/// Such lists need several pages, and an item may be split between two of them.
#[test]
fn dpi_in_several_ranges() {
    let range = |min, max, step| DpiRange { min, max, step };
    let ranges = vec![
        range(100, 200, 1),
        range(200, 500, 2),
        range(500, 1000, 5),
        range(1000, 2000, 10),
        range(2000, 5000, 20),
        range(5000, 32000, 100),
    ];
    for extended in [false, true] {
        let setup = Setup {
            extended,
            dpi_ranges: ranges.clone(),
            ..Setup::default()
        };
        let spec = match extended {
            true => without_dpi_buttons(&g502()),
            false => g502(),
        };
        let b = Bench::new(&spec, setup);
        let mut m = b.open().unwrap();
        let c = &m.mouse().capabilities;
        assert_eq!(c.dpi.as_ref().unwrap().values, ranges);
        for dpi in [102, 505, 32000] {
            m.take_over(Desired {
                dpi: Some(dpi),
                ..Desired::default()
            })
            .unwrap();
            assert_eq!(b.sim.dpi(), dpi);
        }
        b.finish();
    }
}

#[test]
fn a_held_button_keeps_its_job_until_it_goes_up() {
    let b = Bench::new(&g502(), Setup::default());
    let mut m = b.in_use(handle(&["back"]));
    let code = |code, down| vec![InputEvent::key(code, down)];

    // Ours when pressed, so ours when released, although the wish changes in between.
    assert_eq!(b.press(&mut m, "back", true), [button("back", true)]);
    m.set_desired(handle(&["forward"]));
    assert_eq!(b.events(&mut m, 100 * MS), []);
    assert_eq!(b.press(&mut m, "back", false), [button("back", false)]);
    assert_eq!(b.received(), []);
    assert_eq!(b.press(&mut m, "back", true), []);
    assert_eq!(b.received(), code(BTN_SIDE, true));

    // The other way round: the mouse clicked, so the mouse releases.
    m.set_desired(handle(&["back"]));
    assert_eq!(b.events(&mut m, 100 * MS), []);
    // Others are not kept waiting.
    b.press(&mut m, "forward", true);
    assert_eq!(b.received(), code(BTN_EXTRA, true));
    assert_eq!(b.press(&mut m, "back", false), []);
    assert_eq!(b.received(), code(BTN_SIDE, false));
    assert_eq!(b.press(&mut m, "back", true), [button("back", true)]);
    assert_eq!(b.press(&mut m, "back", false), [button("back", false)]);
    b.press(&mut m, "forward", false);
    assert_eq!(b.received(), code(BTN_EXTRA, false));
    b.finish();
}

#[test]
fn only_the_last_wish_is_sent() {
    let b = Bench::new(&g502(), Setup::default());
    let mut m = b.taken(Desired::default());
    let before = b.sim.writes().len();
    for dpi in [100, 200, 300, 800] {
        m.set_desired(Desired {
            dpi: Some(dpi),
            ..Desired::default()
        });
    }
    b.events(&mut m, 100 * MS);
    let sent = b.sim.writes()[before..].to_vec();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(b.sim.dpi(), 800);
    // `None` means "leave it as it is", not "as it was".
    m.set_desired(Desired::default());
    b.events(&mut m, 100 * MS);
    assert_eq!(b.sim.dpi(), 800);
    b.finish();
}

#[test]
fn a_press_does_not_wait_for_an_answer() {
    let b = Bench::new(&g502(), Setup::default());
    let mut m = b.in_use(handle(&["back"]));
    b.sim.fault(0x2201, 3, 0, 1, Fault::ReplyLost);
    m.set_desired(Desired {
        dpi: Some(3200),
        ..handle(&["back"])
    });
    let pressed = b.clock.now() + 10 * MS;
    b.sim.script(pressed, Action::press("back"));
    assert_eq!(m.next_event(b.soon()).unwrap(), Some(button("back", true)));
    assert!(b.clock.now() < pressed + 10 * MS);
    b.finish();
}

#[test]
fn never_keeps_the_mouse_awake() {
    let b = Bench::new(&g502(), Setup::default());
    let mut m = b.taken(handle(&["back"]));
    b.events(&mut m, S);
    let requests = b.sim.requests();
    assert_eq!(b.events(&mut m, 600 * S), []);
    b.sim.act(Action::Sleep);
    assert_eq!(b.events(&mut m, 600 * S), [NativeEvent::Offline]);
    assert_eq!(b.sim.requests(), requests);
    b.finish();
}

#[test]
fn the_battery_tells_by_itself() {
    for battery_feature in [0x1000, 0x1001, 0x1004] {
        let setup = Setup {
            battery_feature,
            ..Setup::default()
        };
        let b = Bench::new(&g502(), setup);
        let mut m = b.open().unwrap();
        b.events(&mut m, S);
        let requests = b.sim.requests();
        b.sim.act(Action::Battery(Battery {
            percent: 9,
            charging: true,
        }));
        b.events(&mut m, S);
        let battery = m.battery().unwrap();
        assert!(battery.charging);
        match battery_feature {
            0x1000 => assert_eq!(battery.percent, Some(9)),
            0x1001 => assert_eq!((battery.percent, battery.level), (None, None)),
            _ => assert_eq!(battery.level, Some(BatteryLevel::Critical)),
        }
        assert_eq!(b.sim.requests(), requests);
        // Nobody hears what happens while it sleeps, so it is asked once more, and only once.
        b.sim.act(Action::Sleep);
        b.events(&mut m, S);
        b.sim.act(Action::Battery(Battery {
            percent: 47,
            charging: false,
        }));
        b.sim.act(Action::Wake);
        b.events(&mut m, S);
        assert!(!m.battery().unwrap().charging);
        let requests = b.sim.requests();
        b.events(&mut m, 3600 * S);
        assert_eq!(b.sim.requests(), requests);
        b.finish();
    }
}

#[test]
fn asking_the_receiver_who_is_there() {
    let setup = Setup {
        slot: Some(3),
        ..Setup::default()
    };
    let b = Bench::new(&g502(), setup);
    b.sim.act(Action::Sleep);
    let found = paired(Box::new(b.sim.connect()), &b.clock).unwrap();
    assert_eq!(found, [(3, 0x4099)]);
    b.finish();
}

#[test]
fn waits_for_a_sleeping_mouse() {
    let b = Bench::new(&g502(), Setup::default());
    b.sim.act(Action::Sleep);
    assert!(matches!(b.open(), Err(Error::Offline)));
    b.sim.script(b.clock.now() + 3 * S, Action::Wake);
    let mut m: HidppMouse = b.open().unwrap();
    m.take_over(handle(&["back"])).unwrap();
    b.finish();
}

/// The simulator has its own list of what must never be sent. If it noticed nothing, every other
/// test here would prove less than it seems to.
#[test]
fn the_simulator_notices_what_must_never_be_sent() {
    let b = Bench::new(&g502(), Setup::default());
    let mut node = b.sim.connect();
    let mut ask = |index: u8, function: u8, params: &[u8]| {
        send(&mut node, index, function, params);
        node.recv(b.soon()).unwrap().unwrap()
    };
    let left_silenced: &[u8] = &[0, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
    let forbidden: &[(u16, u8, &[u8])] = &[
        (0x00D0, 0, &[]),
        (0x1802, 0, &[]),
        (0x1500, 0, &[]),
        (0x1805, 0, &[]),
        (0x1E00, 1, &[]),
        (0x0020, 1, &[]),
        (0x2121, 1, &[]),
        (0x8071, 1, &[]),
        (0x8081, 7, &[1]),
        (0x8100, 6, &[]),
        (0x8100, 7, &[]),
        (0x8100, 8, &[]),
        (0x8100, 1, &[3]),
        (0x8110, 4, &[0; 11]),
        (0x8110, 4, left_silenced),
    ];
    for (n, (feature, function, params)) in forbidden.iter().enumerate() {
        let at = ask(0, 0, &feature.to_be_bytes())[4];
        assert_ne!(at, 0, "{feature:#06x} is there to be avoided");
        assert_eq!(b.sim.violations().len(), n);
        ask(at, *function, params);
        let found = b.sim.violations();
        assert_eq!(found.len(), n + 1, "{feature:#06x} function {function}");
    }
}

fn send(node: &mut SimTransport, index: u8, function: u8, params: &[u8]) {
    let mut report = vec![0x11, 1, index, function << 4 | 0x0C];
    report.extend(params);
    report.resize(20, 0);
    node.send(&report).unwrap();
}

/// What agents/real-devices.md says of the real one, row by row, in the bytes of the mouse. If
/// this fails, the simulator tells our code about another mouse.
#[test]
fn it_answers_like_the_real_one() {
    let b = Bench::new(&g502(), Setup::default());
    let mut node = b.sim.connect();
    // The parameters of the answer, or the code of the error.
    let mut ask = |feature: u16, function: u8, params: &[u8]| {
        let index = b.sim.index_of(feature).unwrap();
        send(&mut node, index, function, params);
        let start = b.clock.now();
        loop {
            let reply = node.recv(b.soon()).unwrap().expect("an answer");
            let took = b.clock.now() - start;
            assert!((4 * MS..=13 * MS).contains(&took), "{took:?}");
            let call = function << 4 | 0x0C;
            match reply[2..] {
                [0xFF | 0x8F, i, c, code, ..] if (i, c) == (index, call) => return Err(code),
                [i, c, ..] if (i, c) == (index, call) => return Ok(reply[4..].to_vec()),
                // The mouse has something to say of its own.
                _ => {}
            }
        }
    };
    assert_eq!(ask(0x0000, 1, &[0, 0, 7]).unwrap()[..3], [4, 2, 7]);
    let firmware = [0, 1].map(|part| ask(0x0003, 1, &[part]).unwrap()[1..8].to_vec());
    assert_eq!(firmware, [*b"MPM\x27\0\0\x16", *b"BL1\x42\0\0\x16"]);
    let present = [
        0x0001, 0x0003, 0x0005, 0x1D4B, 0x0020, 0x1004, 0x2201, 0x2121, 0x8071, 0x8081, 0x8100,
        0x8110, 0x8060, 0x1500, 0x00D0, 0x1802, 0x1806, 0x1805, 0x1E00,
    ];
    let absent = [0x1B04, 0x8010, 0x1001, 0x2202, 0x8061, 0x8090];
    let count = ask(0x0001, 0, &[]).unwrap()[0];
    let features = (1..=count).map(|at| ask(0x0001, 1, &[at]).unwrap());
    let features: Vec<_> = features.map(|f| u16::from_be_bytes([f[0], f[1]])).collect();
    assert_eq!(features.len(), present.len());
    assert!(present.iter().all(|f| features.contains(f)));
    assert!(absent.iter().all(|f| !features.contains(f)));
    // Format 5, five profiles, 11 buttons, 16 parts of 255 bytes.
    let memory = ask(0x8100, 0, &[]).unwrap();
    assert_eq!((memory[1], memory[3], memory[5]), (5, 5, 11));
    assert_eq!((memory[6], memory[7], memory[8]), (16, 0, 255));
    let places = (0..16).flat_map(|sector| {
        let parts = (0..15).map(|n| 16 * n).chain([239]);
        parts.map(move |at| [0, sector, 0, at])
    });
    let places: Vec<_> = places.collect();
    let before: Vec<_> = places.iter().map(|at| ask(0x8100, 5, at)).collect();
    assert!(before.iter().all(Result::is_ok));

    // By itself, with the first of its profiles.
    assert_eq!(ask(0x8100, 2, &[]).unwrap()[0], 1);
    assert_eq!(ask(0x8100, 4, &[]).unwrap()[..2], [0, 1]);
    assert_eq!(ask(0x2201, 2, &[]).unwrap()[1..3], 1200u16.to_be_bytes());
    assert_eq!(ask(0x8060, 1, &[]).unwrap()[0], 1);

    // On its own it takes a DPI, but no polling rate.
    let [high, low] = 2400u16.to_be_bytes();
    ask(0x2201, 3, &[0, high, low]).unwrap();
    assert_eq!(ask(0x8060, 2, &[2]), Err(2));
    ask(0x8100, 1, &[2]).unwrap();
    assert_eq!(ask(0x8100, 4, &[]).unwrap()[..2], [0, 0]);
    assert_eq!(ask(0x2201, 2, &[]).unwrap()[1..3], [high, low]);
    ask(0x8060, 2, &[2]).unwrap();
    assert_eq!(ask(0x8060, 1, &[]).unwrap()[0], 2);

    // Switched off, the receiver answers in its place. On again, the mouse is there at once, with
    // its own DPI.
    b.sim.act(Action::SwitchOff);
    assert_eq!(ask(0x0000, 1, &[]), Err(8));
    b.sim.act(Action::SwitchOn);
    assert_eq!(ask(0x0000, 1, &[]).unwrap()[..2], [4, 2]);
    assert_eq!(ask(0x2201, 2, &[]).unwrap()[1..3], 1200u16.to_be_bytes());
    assert_eq!(ask(0x8060, 1, &[]).unwrap()[0], 1);
    let after: Vec<_> = places.iter().map(|at| ask(0x8100, 5, at)).collect();
    assert_eq!(after, before);
    b.finish();
}

/// It says by itself when it is switched off and on.
#[test]
fn it_says_that_it_goes_like_the_real_one() {
    let b = Bench::new(&g502(), Setup::default());
    let mut node = b.sim.connect();
    b.sim.act(Action::SwitchOff);
    let report = node.recv(b.soon()).unwrap().unwrap();
    assert_eq!((report[2], report[4] & 0x40), (0x41, 0x40));
    b.sim.act(Action::SwitchOn);
    let back = [(); 2].map(|()| node.recv(b.soon()).unwrap().unwrap());
    assert_eq!((back[0][2], back[0][4] & 0x40), (0x41, 0));
    assert_eq!(Some(back[1][2]), b.sim.index_of(0x1D4B));
}

/// The steps are those of the profile that the person had chosen. In host mode the mouse does not
/// say any more which one that is, so it has to be remembered, also after a crash.
#[test]
fn the_dpi_steps_of_the_second_profile() {
    let b = Bench::new(&g502(), Setup::default());
    // Both profiles are the same, so the first one is damaged to tell them apart.
    b.sim.scribble(1);
    b.sim.act(Action::press("profile_cycle"));
    b.sim.act(Action::release("profile_cycle"));
    assert_eq!(b.sim.profile(), 2);
    let mut m = b.open().unwrap();
    let own = m.own_dpi().unwrap();
    assert_eq!(own.as_ref().unwrap().stages, [800, 1200, 1600, 2400, 3200]);
    m.take_over(Desired::default()).unwrap();
    assert_eq!(m.own_dpi().unwrap(), own);
    drop(m);
    assert_eq!(b.open().unwrap().own_dpi().unwrap(), own);
    b.finish();
}

/// Another program left it in host mode: the list of the profiles is not taken for one of them.
#[test]
fn the_dpi_steps_of_a_mouse_found_in_host_mode() {
    let b = Bench::new(&g502(), Setup::default());
    b.sim.act(Action::foreign_mode(2));
    let mut m = b.open().unwrap();
    assert_eq!(
        m.own_dpi().unwrap().unwrap().stages,
        [400, 800, 1200, 1600, 3200]
    );
    b.finish();
}
