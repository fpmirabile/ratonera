//! The lights through the service: what the clients hear of them, and that the mouse gets its own
//! back. Each request, and what mice may do with it, is tested in
//! `crates/sim/tests/it/hidpp_lights.rs`.
use crate::common::*;
use ratonera_daemon::simulated::Simulated;
use ratonera_daemon::{Command, End, Notice};
use ratonera_model::*;
use ratonera_sim::hidpp::{Action as Sim, Fault, Glow};

const RED: LightEffect = LightEffect::Static {
    color: Rgb { r: 255, g: 0, b: 0 },
};
const WAVE: LightEffect = LightEffect::Wave {
    period_ms: 2000,
    reverse: false,
};

fn lit(id: &str, effect: LightEffect) -> Profile {
    Profile {
        lighting: Some(Lighting {
            effect,
            brightness: 100,
            idle_off_s: 0,
        }),
        ..profile(id, &[(BTN_SIDE, key(A))])
    }
}

fn glow(sim: &Simulated) -> Glow {
    logitech(sim).glow()
}

fn is_red(sim: &Simulated) -> bool {
    matches!(glow(sim), Glow::Effect(1, params) if params[..3] == [255, 0, 0])
}

fn is_wave(sim: &Simulated) -> bool {
    matches!(glow(sim), Glow::Effect(4, _))
}

#[test]
fn the_lights_in_force_are_told() {
    let dir = Dir::new();
    let sim = Simulated::g502_x_plus(&dir.0);
    // This mouse has eight lights.
    let cannot = LightEffect::PerLed {
        colors: vec![Rgb::default(); 3],
    };
    let config = config(vec![
        lit("red", RED),
        profile("own", &[]),
        lit("three", cannot),
        lit("wave", WAVE),
    ]);
    let mut mouse = sim.start(Some(config.clone()));
    let mut lights = |command: Option<Command>| {
        if let Some(command) = command {
            mouse.handle(command).unwrap();
        }
        sim.run(&mut mouse, S).unwrap();
        let news = mouse.take_news().into_iter().rev();
        let mut told = news.filter_map(|n| match n {
            Notice::Now(status) => Some(status.lighting),
            _ => None,
        });
        told.next().expect("something has changed")
    };
    let of = |at: usize| config.profiles[at].lighting.clone();
    let choose = |id: &str| Some(Command::Profile(id.into()));
    assert_eq!(lights(None), of(0));
    assert!(is_red(&sim));
    assert_eq!(lights(choose("own")), None);
    assert_eq!(glow(&sim), Glow::Own(0));
    assert_eq!(lights(choose("red")), of(0));
    assert_eq!(lights(choose("three")), None);
    assert_eq!(glow(&sim), Glow::Own(0));
    assert_eq!(lights(choose("wave")), of(3));
    assert!(is_wave(&sim));
    assert_eq!(lights(Some(Command::Config(None))), None);
    assert_eq!(glow(&sim), Glow::Own(0));
    assert!(logitech(&sim).violations().is_empty());
}

#[test]
fn the_mouse_gets_its_own_lights_back() {
    for effect in [RED, WAVE] {
        let dir = Dir::new();
        let sim = Simulated::g502_x_plus(&dir.0);
        let config = config(vec![lit("one", effect)]);
        let mut desk = Desk::start(sim.clone(), Some(config.clone()));
        assert!(logitech(&sim).lights_are_claimed());
        desk.stop();
        assert_eq!((glow(&sim), dir.owed()), (Glow::Own(0), 0));
        assert!(!logitech(&sim).lights_are_claimed());

        // It crashes, and the next one has nothing to do with this mouse.
        drop(Desk::start(sim.clone(), Some(config)));
        assert!(logitech(&sim).lights_are_claimed());
        assert_eq!(dir.owed(), 1);
        Desk::start(sim.clone(), None);
        assert_eq!((glow(&sim), dir.owed()), (Glow::Own(0), 0));
        assert!(!logitech(&sim).lights_are_claimed());
    }
}

/// The mouse plays it. So the service has nothing to do for it, whatever happens in front of the
/// screen, and it stays as the person wanted it.
#[test]
fn a_wave_needs_nobody() {
    let dir = Dir::new();
    let sim = Simulated::g502_x_plus(&dir.0);
    let mut desk = Desk::start(sim.clone(), Some(config(vec![lit("wave", WAVE)])));
    desk.wait(2 * S);
    let requests = logitech(&sim).requests();
    desk.send(Command::Lock(true));
    // A desk that vibrates: the mouse never says that it lies still.
    for _ in 0..8 {
        logitech(&sim).act(Sim::Wake);
        desk.wait(30 * S);
    }
    desk.send(Command::Lock(false));
    desk.wait(S);
    assert!(is_wave(&sim));
    assert_eq!(logitech(&sim).requests(), requests);
    // It has slept.
    logitech(&sim).act(Sim::Sleep);
    desk.wait(60 * S);
    logitech(&sim).act(Sim::Wake);
    assert_eq!(glow(&sim), Glow::Own(0));
    desk.wait(2 * S);
    assert!(is_wave(&sim));
    desk.stop();
    assert_eq!(glow(&sim), Glow::Own(0));
}

/// It lay there for so long that the lights are off and its own again, so that it can sleep. It does not,
/// and whoever moves it sees them at once, without a click.
#[test]
fn moved_after_a_long_rest() {
    let dir = Dir::new();
    let sim = Simulated::g502_x_plus(&dir.0);
    let mut red = lit("red", RED);
    red.lighting.as_mut().unwrap().idle_off_s = 300;
    let mut desk = Desk::start(sim.clone(), Some(config(vec![red])));
    for _ in 0..3 {
        desk.wait(290 * S);
        assert!(is_red(&sim));
        desk.wait(100 * S);
        assert!(!is_red(&sim) && !logitech(&sim).lights_are_claimed());
        // Nobody asks it anything meanwhile.
        let requests = logitech(&sim).requests();
        desk.wait(3600 * S);
        assert_eq!(logitech(&sim).requests(), requests);
        sim.moves(1, 0);
        desk.wait(200 * MS);
        assert!(is_red(&sim), "{:?}", glow(&sim));
    }
    desk.stop();
    assert_eq!((glow(&sim), dir.owed()), (Glow::Own(0), 0));
    assert!(logitech(&sim).violations().is_empty());
}

/// The radio loses a part of the colours just before the computer sleeps. The mouse has to be its own
/// by then: nobody would be there to give it back.
#[test]
fn a_lost_picture_before_the_computer_sleeps() {
    let dir = Dir::new();
    let sim = Simulated::g502_x_plus(&dir.0);
    let colors = vec![Rgb { r: 9, g: 9, b: 9 }; 8];
    let each = lit("each", LightEffect::PerLed { colors });
    let is_each = || matches!(glow(&sim), Glow::Each(lights) if lights.len() == 8);
    let mut desk = Desk::start(sim.clone(), Some(config(vec![lit("wave", WAVE), each])));
    desk.wait(2 * S);
    logitech(&sim).fault(0x8081, 1, 0, 1, Fault::ReplyLost);
    // `select` waits for longer.
    desk.mouse.handle(Command::Profile("each".into())).unwrap();
    desk.wait(30 * MS);
    assert!(!is_each());
    desk.send(Command::Rest(true));
    assert_eq!((glow(&sim), dir.owed()), (Glow::Own(0), 0));
    assert!(logitech(&sim).is_on_its_own() && !logitech(&sim).lights_are_claimed());
    desk.send(Command::Rest(false));
    desk.wait(3 * S);
    assert!(is_each());
    desk.stop();
}

#[test]
fn a_mouse_that_refuses_its_lights_keeps_the_rest() {
    let dir = Dir::new();
    let sim = Simulated::g502_x_plus(&dir.0);
    logitech(&sim).fault(0x8071, 5, 0, 1000, Fault::Refused(2));
    let mut desk = Desk::start(sim.clone(), Some(config(vec![lit("red", RED)])));
    desk.wait(10 * S);
    let said = desk.take_notices();
    let of_lights = |n: &&Notice| matches!(n, Notice::Problem(why) if why.contains("lights"));
    assert_eq!(said.iter().filter(of_lights).count(), 1, "{said:?}");
    assert!(said.contains(&Notice::InUse(Path::Native)), "{said:?}");
    desk.click_first();
    desk.click(BTN_SIDE);
    assert_eq!(
        desk.received(),
        [on_keyboard(A, true), on_keyboard(A, false)]
    );
    logitech(&sim).clear_faults();
    assert_eq!(desk.mouse.handle(Command::Stop), Err(End::Stopped));
    assert_eq!(dir.owed(), 0);
}
