//! Whatever the user does, nothing stays pressed.
use crate::common::*;
use proptest::collection::vec;
use proptest::prelude::*;
use ratonera_engine::{Effect, Engine, Event};
use ratonera_model::clock::Time;
use ratonera_model::*;
use std::collections::BTreeSet;

const MODES: [MacroMode; 4] = [
    MacroMode::Once,
    MacroMode::WhileHeld,
    MacroMode::Toggle,
    MacroMode::Times(3),
];

/// F8 and F9.
const KEYS: std::ops::RangeInclusive<u16> = 66..=67;

fn action(in_shift: bool) -> impl Strategy<Value = Action> {
    let mut simple = vec![
        Action::Default,
        Action::Disabled,
        Action::DpiUp,
        Action::DpiDown,
        Action::DpiCycle,
        Action::DpiShift,
        Action::MoveToScroll,
        Action::NextProfile,
        Action::SelectProfile { id: "p1".into() },
        play("m0"),
        play("m1"),
        play("m2"),
        play("m3"),
        Action::Mouse {
            button: MouseButton::Right,
        },
        Action::Mouse {
            button: MouseButton::ScrollUp,
        },
    ];
    if !in_shift {
        simple.push(Action::GShift);
    }
    // Few keys, so that they collide.
    prop_oneof![
        prop::sample::select(simple),
        (1u16..5, vec(1u16..5, 0..3)).prop_map(|(k, m)| key(k, &m)),
    ]
}

fn layer(in_shift: bool) -> impl Strategy<Value = Layer> {
    prop::collection::btree_map(BTN_RIGHT..=0x118, action(in_shift), 0..8)
        .prop_map(|m| m.into_iter().collect())
}

fn step() -> impl Strategy<Value = MacroStep> {
    prop_oneof![
        (1u16..5).prop_map(|key| MacroStep::KeyDown { key }),
        (1u16..5).prop_map(|key| MacroStep::KeyUp { key }),
        (0u32..50).prop_map(|ms| MacroStep::Delay { ms }),
        Just(MacroStep::MouseDown {
            button: MouseButton::Right
        }),
        Just(MacroStep::MouseDown {
            button: MouseButton::ScrollUp
        }),
    ]
}

fn configs() -> impl Strategy<Value = Config> {
    let layers = (layer(false), layer(true));
    (vec(layers, 2..4), vec(vec(step(), 0..8), MODES.len())).prop_map(|(profiles, macros)| {
        let profiles = profiles.into_iter().enumerate();
        let macros = macros.into_iter().enumerate();
        let profiles = profiles.map(|(i, (a, b))| Profile {
            // The third one has none.
            hold_key: KEYS.clone().nth(i),
            ..profile(&format!("p{i}"), dpi(&[800, 1600], 400), a, b)
        });
        config(
            profiles.collect(),
            macros
                .map(|(i, mut steps)| {
                    steps.push(MacroStep::KeyDown { key: 1 }); // a loop needs a press
                    a_macro(&format!("m{i}"), MODES[i], steps)
                })
                .collect(),
        )
    })
}

#[derive(Debug, Clone)]
enum Op {
    Button(u16, bool),
    Select(usize),
    Lost,
    StopMacros,
    NewConfig,
    Listen(bool),
    Lock(bool),
    HoldKey(u16, bool),
    Moved(i32, i32),
    /// Wake up when the engine asks, this many times.
    Wake(u8),
    /// Oversleep.
    Sleep(u64),
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        10 => (BTN_LEFT..=0x118, any::<bool>()).prop_map(|(b, d)| Op::Button(b, d)),
        2 => (0usize..5).prop_map(Op::Select),
        1 => Just(Op::Lost),
        1 => Just(Op::StopMacros),
        1 => Just(Op::NewConfig),
        1 => any::<bool>().prop_map(Op::Listen),
        1 => any::<bool>().prop_map(Op::Lock),
        2 => (KEYS, any::<bool>()).prop_map(|(k, d)| Op::HoldKey(k, d)),
        2 => (-30..30, -30..30).prop_map(|(x, y)| Op::Moved(x, y)),
        4 => (1u8..10).prop_map(Op::Wake),
        2 => (0u64..2000).prop_map(Op::Sleep),
    ]
}

/// What a program sees. Fails on a down of something down or an up of something up.
#[derive(Default)]
struct Desktop(BTreeSet<u16>);

impl Desktop {
    fn see(&mut self, effects: Vec<Effect>) {
        for e in effects {
            match e {
                Effect::Key { code, down: true } => assert!(self.0.insert(code), "{code} twice"),
                Effect::Key { code, down: false } => assert!(self.0.remove(&code), "{code} up"),
                _ => {}
            }
        }
    }
}

struct World {
    engine: Engine,
    desktop: Desktop,
    configs: [Config; 2],
    now: Time,
}

impl World {
    fn new(a: Config, b: Config) -> Self {
        World {
            engine: Engine::new(&mouse(), a.clone()).unwrap(),
            desktop: Desktop::default(),
            configs: [b, a],
            now: ms(0),
        }
    }

    fn event(&mut self, event: Event) {
        self.desktop.see(self.engine.handle(event, self.now));
    }

    fn tick(&mut self) {
        let effects = self.engine.tick(self.now);
        // A step of each of the four macros, and one of the wheel for each of the nine buttons.
        assert!(effects.len() <= 13, "a burst: {effects:?}");
        self.desktop.see(effects);
        assert!(self.engine.next_deadline().is_none_or(|d| d > self.now));
    }

    fn wake(&mut self) -> bool {
        let Some(due) = self.engine.next_deadline() else {
            return false;
        };
        self.now = due.max(self.now);
        self.tick();
        true
    }

    fn run(&mut self, op: Op) {
        match op {
            Op::Button(b, d) => self.event(button(b, d)),
            Op::Select(i) => self.event(select(&format!("p{i}"))),
            Op::Lost => {
                self.event(Event::ReleaseAll);
                assert!(self.desktop.0.is_empty());
                assert!(!self.engine.holds_movement());
                assert_eq!(self.engine.next_deadline(), None);
            }
            Op::StopMacros => {
                self.event(Event::StopMacros);
                assert!(!self.engine.is_looping());
            }
            Op::NewConfig => {
                self.configs.swap(0, 1);
                let next = self.configs[1].clone();
                self.desktop
                    .see(self.engine.set_config(next, self.now).unwrap());
            }
            Op::Listen(on) => self.event(Event::Listen(on)),
            Op::Lock(on) => self.event(Event::Lock(on)),
            Op::HoldKey(key, down) => self.event(Event::HoldKey { key, down }),
            Op::Moved(x, y) => {
                let held = self.engine.holds_movement();
                let effects = self.engine.handle(Event::Moved { x, y }, self.now);
                let scrolls = |e: &Effect| matches!(e, Effect::FineScroll { .. });
                assert!(held || !effects.iter().any(scrolls), "{effects:?}");
                self.desktop.see(effects);
            }
            Op::Wake(times) => {
                for _ in 0..times {
                    self.wake();
                }
            }
            Op::Sleep(for_ms) => {
                self.now += ms(for_ms);
                self.tick();
            }
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig { failure_persistence: None, ..ProptestConfig::default() })]

    /// The mouse disappears at the end.
    #[test]
    fn nothing_is_held_after_a_disconnect(
        a in configs(), b in configs(), ops in vec(op(), 0..60),
    ) {
        let mut w = World::new(a, b);
        ops.into_iter().chain([Op::Lost]).for_each(|op| w.run(op));
        prop_assert_ne!(w.engine.dpi(), Some(400), "the slow pointer stayed on");
    }

    /// Whatever happened to the profile, the shift layer and the settings while buttons were down,
    /// nothing of it is left: from here on it does the same as an engine that has just begun.
    #[test]
    fn nothing_is_left_of_the_past(
        a in configs(), b in configs(), ops in vec(op(), 0..60),
    ) {
        let mut w = World::new(a, b);
        ops.into_iter().for_each(|op| w.run(op));
        w.event(Event::Listen(false));
        w.event(Event::Lock(false));
        for b in BTN_LEFT..=0x118 {
            w.event(button(b, false));
        }
        KEYS.for_each(|key| w.event(Event::HoldKey { key, down: false }));
        prop_assert!(!w.engine.holds_movement());
        w.event(Event::StopMacros);
        prop_assert!(w.desktop.0.is_empty(), "held: {:?}", w.desktop.0);
        prop_assert_eq!(w.engine.next_deadline(), None);

        let mut new = Engine::new(&mouse(), w.configs[1].clone()).unwrap();
        new.handle(select(w.engine.profile().id.as_str()), w.now);
        for b in (BTN_LEFT..=0x118).chain(BTN_LEFT..=0x118) {
            for down in [true, false] {
                let wanted = new.handle(button(b, down), w.now);
                let effects = w.engine.handle(button(b, down), w.now);
                prop_assert_eq!(&effects, &wanted, "button {}", b);
                w.now += ms(7);
            }
        }
    }

    /// The user takes the hand off the mouse and changes the profile, which stops toggles.
    #[test]
    fn nothing_is_held_with_the_hand_off(
        a in configs(), b in configs(), ops in vec(op(), 0..60),
    ) {
        let mut w = World::new(a, b);
        ops.into_iter().for_each(|op| w.run(op));
        for b in BTN_LEFT..=0x118 {
            w.event(button(b, false));
        }
        prop_assert!(!w.engine.holds_movement());
        let other = if w.engine.profile().id == "p0".into() { "p1" } else { "p0" };
        w.event(select(other));
        for _ in 0..200 {
            if !w.wake() {
                break;
            }
        }
        prop_assert_eq!(w.engine.next_deadline(), None);
        prop_assert!(w.desktop.0.is_empty(), "held: {:?}", w.desktop.0);
    }
}
