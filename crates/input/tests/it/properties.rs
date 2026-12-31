//! Whatever the hand does and whatever changes meanwhile: nothing stays pressed, no movement and
//! no left click is lost, and the mouse is only held back when needed.
use crate::common::*;
use proptest::collection::vec;
use proptest::prelude::*;
use ratonera_engine::Event;
use ratonera_input::*;
use ratonera_model::*;
use std::collections::{BTreeMap, BTreeSet};

fn action() -> impl Strategy<Value = Action> {
    let right = MouseButton::Right;
    prop::sample::select(vec![
        Action::Default,
        Action::Disabled,
        Action::GShift,
        Action::MoveToScroll,
        Action::NextProfile,
        key(A),
        key(48),
        Action::Mouse { button: right },
        Action::Macro { id: "once".into() },
        Action::Macro { id: "held".into() },
        Action::Macro { id: "loop".into() },
        Action::Macro { id: "some".into() },
    ])
}

fn configs() -> impl Strategy<Value = Config> {
    // Often empty, so that the grab comes and goes.
    let layer = || prop_oneof![Just(vec![]), vec((BTN_RIGHT..=BTN_EXTRA, action()), 1..4)];
    vec(layer(), 3).prop_map(|layers| {
        let steps = vec![
            MacroStep::KeyDown { key: A },
            MacroStep::Delay { ms: 15 },
            MacroStep::MouseDown {
                button: MouseButton::Right,
            },
        ];
        let modes = [
            ("once", MacroMode::Once),
            ("held", MacroMode::WhileHeld),
            ("loop", MacroMode::Toggle),
            ("some", MacroMode::Times(3)),
        ];
        let macros = modes.map(|(id, mode)| Macro {
            id: id.into(),
            name: id.into(),
            mode,
            steps: steps.clone(),
        });
        config(
            &[("p0", &layers[0]), ("p1", &layers[1]), ("p2", &layers[2])],
            macros.into(),
        )
    })
}

/// Milliseconds since the one before, and what happens at once: movement and changed buttons.
type Moment = (u64, i32, Vec<u16>);

/// `mixed`: with keys too, among them those that the buttons press.
fn moments(mixed: bool) -> impl Strategy<Value = Vec<Moment>> {
    let mut codes: Vec<_> = (BTN_LEFT..=BTN_EXTRA).collect();
    if mixed {
        codes.extend([A, 48, RARE]);
    }
    let buttons = prop_oneof![
        2 => Just(vec![]),
        3 => vec(prop::sample::select(codes), 1..3),
    ];
    vec((0u64..30, -3i32..4, buttons), 0..40)
}

#[derive(Debug, Clone)]
enum Op {
    Run(u64),
    Select(usize),
    NewConfig,
}

fn ops() -> impl Strategy<Value = Vec<Op>> {
    let op = prop_oneof![
        3 => (0u64..60).prop_map(Op::Run),
        2 => (0usize..3).prop_map(Op::Select),
        1 => Just(Op::NewConfig),
    ];
    vec(op, 0..30)
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum End {
    Unplug,
    Crash,
    Stop,
    /// Lets go of every button, waits, and changes to a profile that needs nothing.
    HandOff,
}

/// Writes the script. Returns the movement, the left clicks (and presses of a key that nothing
/// else sends) and the time of the end.
fn script(desk: &Desk, moments: Vec<Moment>, end: End) -> (i64, usize, u64) {
    let (mut at, mut moved, mut clicks) = (0, 0, 0);
    let mut held = BTreeSet::new();
    for (wait, x, buttons) in moments {
        at += wait;
        let mut frame = vec![];
        if x != 0 {
            frame.push(InputEvent::rel(REL_X, x));
            moved += i64::from(x);
        }
        for b in BTreeSet::from_iter(buttons) {
            let is_down = !held.remove(&b) && held.insert(b);
            clicks += usize::from(is_down && [BTN_LEFT, RARE].contains(&b));
            frame.push(InputEvent::key(b, is_down));
        }
        if !frame.is_empty() {
            desk.hand.script(ms(at), frame);
        }
    }
    if end == End::HandOff && !held.is_empty() {
        desk.hand.script(ms(at), held.into_iter().map(up).collect());
    }
    (moved, clicks, at)
}

proptest! {
    #![proptest_config(ProptestConfig { failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn nothing_stays_pressed_and_nothing_is_lost(
        (a, b) in (configs(), configs()),
        (mixed_node, moments) in any::<bool>().prop_flat_map(|m| (Just(m), moments(m))),
        ops in ops(),
        end in prop::sample::select(vec![End::Unplug, End::Crash, End::Stop, End::HandOff]),
    ) {
        let desk = if mixed_node { Desk::with(mixed()) } else { Desk::new() };
        let (moved, clicks, last) = script(&desk, moments, end);
        let scrolls = [&a, &b].into_iter().flat_map(|c| &c.profiles).any(|p| {
            p.buttons.values().any(|action| *action == Action::MoveToScroll)
        });
        let mut configs = [b, a.clone()];
        let mut m = desk.start(a);
        let mut now = 0;
        for op in ops {
            match op {
                Op::Run(time) => {
                    now += time;
                    desk.run(&mut m, now).unwrap();
                }
                Op::Select(i) => {
                    m.handle(Event::SelectProfile(format!("p{i}").into())).unwrap();
                }
                Op::NewConfig => {
                    configs.swap(0, 1);
                    m.set_config(configs[1].clone()).unwrap();
                }
            }
        }
        // Everything the hand did has arrived before the end comes.
        now = now.max(last) + 1;
        desk.run(&mut m, now).unwrap();
        match end {
            End::Unplug => {
                desk.hand.unplug();
                prop_assert!(matches!(m.step(ms(now)), Err(Error::Gone)));
            }
            End::Crash => drop(m),
            End::Stop => drop(m.stop()),
            End::HandOff => {
                m.set_config(Config::default()).unwrap();
                desk.run(&mut m, now + 1000).unwrap();
                prop_assert!(m.is_idle());
            }
        }
        prop_assert!(!desk.hand.is_grabbed());

        // Real and virtual mouse together, as a desktop counts them.
        let mut held: BTreeMap<(bool, u16), i32> = BTreeMap::new();
        let (mut seen, mut seen_clicks) = (0, 0);
        for (device, frame) in desk.desktop.take() {
            for e in frame {
                if e.kind == EV_REL {
                    let moves = e.code == REL_X;
                    seen += if moves { i64::from(e.value) } else { 0 };
                    continue;
                }
                seen_clicks += usize::from([BTN_LEFT, RARE].contains(&e.code) && e.value == 1);
                let count = held.entry((device == OutputDevice::Mouse, e.code)).or_default();
                *count += if e.value == 1 { 1 } else { -1 };
                prop_assert!((0..=2).contains(count), "{} is at {count}", e.code);
            }
        }
        // While it scrolls, the movement is no movement.
        prop_assert!(scrolls || seen == moved, "{seen} of {moved}");
        prop_assert_eq!(seen_clicks, clicks);
        // After a crash or a stop the hand may still be on a button of the real mouse.
        if matches!(end, End::Unplug | End::HandOff) {
            held.retain(|_, count| *count != 0);
            prop_assert!(held.is_empty(), "still held: {held:?}");
        }
    }
}
