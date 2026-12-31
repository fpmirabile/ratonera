//! The Logitech driver against the simulated mouse: what the first hardening round broke, and what
//! it could break in the code without any other test noticing.
use crate::common::*;
use ratonera_model::BTN_SIDE;
use ratonera_model::clock::{Clock, FakeClock, Time};
use ratonera_model::device::ButtonSpec;
use ratonera_proto::hidpp::{HidppMouse, PressedButtons, Transport, restores_owed};
use ratonera_proto::{Desired, Error, NativeEvent, NativeMouse, Result};
use ratonera_sim::hidpp::{Action, Asleep, Fault, Model, Setup, SimMouse, SimTransport, Unknowns};
use std::collections::{BTreeSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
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
        ..Desired::default()
    }
}

fn telling(kernel_tells: bool) -> Setup {
    Setup {
        kernel_tells,
        ..Setup::default()
    }
}

fn profile_stays_away() -> Setup {
    Setup::from(Model {
        leaving_loads_profile: false,
        ..Model::default()
    })
}

/// What OpenLogi does when it quits.
fn stop_reports() -> Action {
    Action::Foreign {
        feature: 0x8110,
        function: 2,
        params: vec![],
        software: 0x0B,
    }
}

/// The file with what is owed to the mouse.
fn record(b: &Bench) -> PathBuf {
    let files = std::fs::read_dir(&b.state).unwrap();
    let mut files = files.map(|f| f.unwrap().path());
    files.next().unwrap()
}

fn forget_record(b: &Bench) {
    std::fs::remove_dir_all(&b.state).unwrap();
}

// ---- What is owed ----

/// Someone clears the folder while the mouse is in use.
#[test]
fn the_record_disappears_while_in_use() {
    let b = Bench::new(&g502(), Setup::default());
    let found = b.as_found();
    let mut m = b.in_use(wish());
    forget_record(&b);
    m.hand_back(b.soon()).unwrap();
    assert_eq!((b.as_found(), b.owed()), (found.clone(), 0));

    // The same when the driver gives up by itself.
    let mut m = b.in_use(wish());
    forget_record(&b);
    b.sim.act(Action::foreign_mode(1));
    assert_eq!(b.events(&mut m, 5 * S), [NativeEvent::Interfered]);
    assert_eq!(b.owed(), 1, "nothing is changed without a record");
    forget_record(&b);
    b.sim.act(Action::foreign_mode(1));
    let events = b.events(&mut m, 5 * S);
    assert!(matches!(events[..], [NativeEvent::Stopped { .. }]));
    assert_eq!((b.as_found(), b.owed()), (found, 0));

    // While it is out of reach, what is owed is on record again, for the next start.
    let mut m = b.in_use(wish());
    forget_record(&b);
    b.sim.act(Action::Sleep);
    b.events(&mut m, S);
    assert!(matches!(m.hand_back(b.soon()), Err(Error::Offline)));
    assert_eq!(b.owed(), 1);
    b.finish();
}

/// If it cannot be written any more, buttons that are not silent yet stay so, and the user hears it.
#[test]
fn the_record_cannot_be_written_again() {
    let b = Bench::new(&g502(), Setup::default());
    let found = b.as_found();
    let mut m = b.in_use(wish());
    forget_record(&b);
    std::fs::write(&b.state, "").unwrap();
    b.sim.act(Action::SwitchOff);
    b.events(&mut m, S);
    b.sim.act(Action::SwitchOn);
    let events = b.events(&mut m, 20 * S);
    let [NativeEvent::Stopped { why, .. }, NativeEvent::Online] = &events[..] else {
        panic!("{events:?}");
    };
    assert!(why.contains("saved") && !why.contains("switch"), "{why}");
    assert_eq!(b.as_found(), found);
    std::fs::remove_file(&b.state).unwrap();

    // What we know ourselves is enough to put it back.
    let mut m = b.in_use(wish());
    forget_record(&b);
    std::fs::write(&b.state, "").unwrap();
    m.hand_back(b.soon()).unwrap();
    assert_eq!(b.as_found(), found);
    std::fs::remove_file(&b.state).unwrap();
    b.finish();
}

/// One mouse, the receiver and a cable. While the cable is in, the receiver says that it is gone.
struct Wire {
    mouse: SimTransport,
    cable_in: bool,
    to_radio: VecDeque<Vec<u8>>,
}

struct End {
    wire: Arc<Mutex<Wire>>,
    is_cable: bool,
    clock: FakeClock,
}

impl Transport for End {
    fn is_simulated(&self) -> bool {
        true
    }

    fn send(&mut self, report: &[u8]) -> Result<()> {
        let mut wire = self.wire.lock().unwrap();
        match (self.is_cable, wire.cable_in) {
            (true, false) => Err(Error::Gone),
            (false, true) => Ok(()),
            _ => wire.mouse.send(report),
        }
    }

    fn recv(&mut self, deadline: Time) -> Result<Option<Vec<u8>>> {
        let mut wire = self.wire.lock().unwrap();
        match (self.is_cable, wire.cable_in) {
            (true, false) => Err(Error::Gone),
            (true, true) => wire.mouse.recv(deadline),
            (false, cable_in) => match wire.to_radio.pop_front() {
                Some(report) => Ok(Some(report)),
                None if cable_in => {
                    self.clock.advance_to(deadline);
                    Ok(None)
                }
                None => wire.mouse.recv(deadline),
            },
        }
    }
}

/// The restore belongs to the mouse, not to the connection: over the cable it is settled, and then
/// the mouse returns to a session that knows nothing of that.
#[test]
fn handed_back_over_the_cable_meanwhile() {
    let b = Bench::new(&g502(), Setup::default());
    let found = b.as_found();
    let wire = Arc::new(Mutex::new(Wire {
        mouse: b.sim.connect(),
        cable_in: false,
        to_radio: VecDeque::new(),
    }));
    let open = |is_cable| {
        let end = End {
            wire: wire.clone(),
            is_cable,
            clock: b.clock.clone(),
        };
        let (clock, id) = (Arc::new(b.clock.clone()), b.sim.id());
        let (spec, state) = (b.spec.clone(), b.state.clone());
        HidppMouse::open(Box::new(end), clock, id, 1, spec, state, b.soon()).unwrap()
    };
    let cable = |cable_in: bool| {
        let mut wire = wire.lock().unwrap();
        wire.cable_in = cable_in;
        let flags = if cable_in { 0x62 } else { 0x22 };
        let link = vec![0x10, 1, 0x41, 0x04, flags, 0, 0];
        wire.to_radio.push_back(link);
    };
    let mut radio = open(false);
    radio.take_over(handle(&["back"])).unwrap();
    cable(true);
    assert_eq!(b.events(&mut radio, S), [NativeEvent::Offline]);
    open(true).hand_back(b.soon()).unwrap();
    assert_eq!((b.as_found(), b.owed()), (found.clone(), 0));

    cable(false);
    assert_eq!(b.events(&mut radio, S), [NativeEvent::Online]);
    assert_ne!(b.as_found(), found);
    assert_eq!(b.owed(), 1, "changed, so it must be on record");
    radio.hand_back(b.soon()).unwrap();
    assert_eq!((b.as_found(), b.owed()), (found, 0));
    b.finish();
}

/// Valid, but not what this mouse had. Writing that back would leave dead buttons for good.
#[test]
fn a_record_that_does_not_fit_the_mouse() {
    let tables: &[&str] = &[
        "[1,2,3]",
        "[2,1,3,4,5,6,7,8,9,10,11]",
        "[1,0,0,0,0,0,0,0,0,0,0]",
        "[1,2,3,4,5,6,7,8,9,10,11,12]",
        "null",
    ];
    for table in tables {
        for is_measured in [false, true] {
            println!("{table}, the device file knows it: {is_measured}");
            let mut b = Bench::new(&g502(), Setup::default());
            let found = b.as_found();
            if is_measured {
                let map = Some(b.sim.stock_table());
                b.spec.as_mut().unwrap().factory_button_map = map;
            }
            drop(b.taken(handle(&["back"])));
            let ours = b.sim.table();
            let text = format!(r#"{{"mode":1,"table":{table},"dpi":1200,"report_rate_hz":1000}}"#);
            std::fs::write(record(&b), text).unwrap();
            let mut m = b.open().unwrap();
            let back = m.hand_back(b.soon());
            if !is_measured {
                assert!(matches!(back, Err(Error::Invalid(_))), "{back:?}");
                assert_eq!((b.sim.table(), b.owed()), (ours, 1));
                b.sim.act(Action::SwitchOff);
                b.sim.act(Action::SwitchOn);
                m.hand_back(b.soon()).unwrap();
            }
            assert_eq!((b.as_found(), b.owed()), (found, 0));
            b.finish();
        }
    }
}

/// The device file may describe fewer slots than the mouse has.
#[test]
fn a_measured_table_that_is_too_short() {
    let mut b = Bench::new(&g502(), Setup::default());
    let mut spec = g502();
    spec.buttons.retain(|b| b.spy_bit < Some(5));
    spec.factory_button_map = Some(vec![1, 2, 3, 4, 5]);
    spec.check().unwrap();
    b.spec = Some(spec);
    drop(b.taken(handle(&["back"])));
    let ours = b.sim.table();
    std::fs::write(record(&b), "").unwrap();
    let back = b.open().unwrap().hand_back(b.soon());
    assert!(matches!(back, Err(Error::Invalid(_))), "{back:?}");
    assert_eq!((b.sim.table(), b.owed()), (ours, 1));
    b.finish();
}

/// "0 for none" is something a mouse may say by itself about a slot. Then switching it off and on,
/// which we tell the user to do, must be enough.
#[test]
fn a_mouse_with_a_zero_of_its_own() {
    let stock = vec![1, 2, 3, 4, 5, 6, 0, 8, 9, 10, 11];
    let setup = Setup {
        stock_table: Some(stock.clone()),
        ..Setup::default()
    };
    let b = Bench::new(&g502(), setup);
    let found = b.as_found();
    assert_eq!(found.table, stock);
    drop(b.taken(handle(&["back"])));
    std::fs::write(record(&b), "").unwrap();
    // Before that nobody can say what the buttons did.
    let mut m = b.open().unwrap();
    assert!(matches!(m.hand_back(b.soon()), Err(Error::Invalid(_))));
    b.sim.act(Action::SwitchOff);
    b.sim.act(Action::SwitchOn);
    let mut m = b.open().unwrap();
    m.hand_back(b.soon()).unwrap();
    assert_eq!((b.as_found(), b.owed()), (found, 0));
    m.take_over(handle(&["back"])).unwrap();
    b.finish();
}

#[test]
fn silent_buttons_without_a_record() {
    let b = Bench::new(&g502(), Setup::default());
    let mut m = b.in_use(handle(&["back"]));
    b.events(&mut m, S);
    drop(m);
    forget_record(&b);
    let mut m = b.open().unwrap();
    assert_eq!(m.mouse().capabilities.buttons, None);
    assert!(m.limits()[0].why.contains("silenced"));
    assert!(m.take_over(Desired::default()).is_err());
    b.finish();
}

// ---- Handing back in time, and all of it ----

/// It announces itself while the hand-back waits for an answer to something else.
#[test]
fn announcing_itself_around_a_hand_back() {
    let half = MS / 2;
    for second in 0..40 {
        for after in 0..60 {
            let b = Bench::new(&g502(), Setup::default());
            let found = b.as_found();
            let mut m = b.in_use(handle(&["back"]));
            b.events(&mut m, S);
            b.sim.act(Action::LinkUp);
            b.sim.script(b.clock.now() + second * half, Action::LinkUp);
            b.events(&mut m, after * half + Duration::from_nanos(1));
            m.hand_back(b.soon()).unwrap();
            assert_eq!((b.as_found(), b.owed()), (found, 0));
            assert_eq!(b.events(&mut m, S), []);
            b.finish();
        }
    }
}

/// What announced itself then may be another mouse, which gets nothing.
#[test]
fn another_mouse_just_before_a_hand_back() {
    for after in 0..60 {
        let b = Bench::new(&g502(), Setup::default());
        let mut m = b.in_use(handle(&["back"]));
        b.events(&mut m, S);
        // So that a request is on its way.
        b.sim.act(Action::LinkUp);
        b.events(&mut m, after * MS / 4);
        b.sim.act(Action::Replace(99));
        // The message about it has arrived.
        b.clock.advance(10 * MS);
        let (found, writes) = (b.as_found(), b.sim.writes().len());
        assert!(matches!(m.hand_back(b.soon()), Err(Error::Gone)));
        assert_eq!((b.as_found(), b.sim.writes().len()), (found, writes));
        assert_eq!(b.owed(), 1);
        b.finish();
    }
}

const USED: [(u16, u8); 15] = [
    (0x0000, 0),
    (0x0001, 1),
    (0x0003, 0),
    (0x2201, 2),
    (0x2201, 3),
    (0x8060, 1),
    (0x8060, 2),
    (0x8100, 0),
    (0x8100, 1),
    (0x8100, 2),
    (0x8110, 0),
    (0x8110, 1),
    (0x8110, 2),
    (0x8110, 3),
    (0x8110, 4),
];

/// Not much longer than it may take, and not given up while there is time.
#[test]
fn the_hand_back_uses_the_time_it_has() {
    for (fault, times, works) in [
        (Fault::Late(950 * MS), 9999, false),
        (Fault::Refused(8), 3, true),
        (Fault::Refused(8), 9999, false),
        (Fault::ReplyLost, 2, false),
    ] {
        println!("{fault:?} {times} times");
        let b = Bench::new(&g502(), Setup::default());
        let found = b.as_found();
        let mut m = b.in_use(wish());
        b.events(&mut m, 10 * S);
        for (feature, function) in USED {
            b.sim.fault(feature, function, 0, times, fault.clone());
        }
        let start = b.clock.now();
        let back = m.hand_back(start + 5 * S);
        let took = b.clock.now() - start;
        assert!(took <= 5 * S + 100 * MS, "{took:?}");
        assert!(back.is_ok() || took >= 4 * S, "{back:?} after {took:?}");
        assert_eq!(b.owed(), usize::from(back.is_err()));
        assert!(back.is_ok() || !works, "{back:?}");
        b.sim.clear_faults();
        m.hand_back(b.soon()).unwrap();
        assert_eq!((b.as_found(), b.owed()), (found, 0));
        b.finish();
    }
}

/// If leaving host mode does not bring back the stored profile, nobody else puts these right.
#[test]
fn a_setting_that_is_not_put_back_at_once() {
    for (feature, name) in [(0x2201, "DPI"), (0x8060, "polling rate")] {
        let function = if feature == 0x2201 { 3 } else { 2 };
        for fault in [
            Fault::Refused(5),
            Fault::Refused(8),
            Fault::OldError(1),
            Fault::Ignored,
        ] {
            for times in [1, 2, 9999] {
                println!("{name}, {fault:?} {times} times");
                let b = Bench::new(&g502(), profile_stays_away());
                let found = b.as_found();
                let mut m = b.in_use(wish());
                b.sim.fault(feature, function, 0, times, fault.clone());
                let lost = m.hand_back(b.soon()).unwrap();
                // The buttons do not wait for it.
                assert!(b.sim.is_on_its_own());
                assert_eq!((b.sim.table(), b.owed()), (found.table.clone(), 0));
                if times == 9999 {
                    assert!(lost.len() == 1 && lost[0].contains(name), "{lost:?}");
                } else {
                    assert_eq!((b.as_found(), lost), (found, Vec::<String>::new()));
                }
                assert_eq!(b.events(&mut m, S), []);
                b.finish();
            }
        }
    }
}

/// The person has chosen another step than the one with which the stored profile begins. Leaving host
/// mode may load that one, after the DPI had been put back.
#[test]
fn a_dpi_step_from_before_survives_the_hand_back() {
    for leaving_keeps_step in [false, true] {
        let setup = Setup::from(Unknowns {
            leaving_keeps_step,
            ..Unknowns::default()
        });
        for desired in [handle(&["back"]), wish()] {
            let b = Bench::new(&g502(), setup.clone());
            b.sim.act(Action::press("dpi_up"));
            b.sim.act(Action::release("dpi_up"));
            let found = b.as_found();
            assert_eq!(found.dpi, 1600);
            let mut m = b.in_use(desired);
            assert_eq!(m.hand_back(b.soon()).unwrap(), [""; 0]);
            assert_eq!((b.as_found(), b.owed()), (found, 0), "{leaving_keeps_step}");
            b.finish();
        }
    }
}

/// Such as the click that makes the first change. Linux knows of it, so it is no reason to doubt the DPI. DPI
/// shift is: what was read while it was down is not what the person chose.
#[test]
fn a_button_that_is_down_while_the_dpi_is_read() {
    for (held, dpi) in [("left", 1600), ("dpi_shift", 1200)] {
        let b = Bench::new(&g502(), telling(true));
        for action in [Action::press("dpi_up"), Action::release("dpi_up")] {
            b.sim.act(action);
        }
        b.sim.act(Action::press(held));
        let mut m = b.taken(handle(&["back"]));
        b.press(&mut m, held, false);
        assert_eq!(m.hand_back(b.soon()).unwrap(), [""; 0]);
        assert_eq!((b.sim.dpi(), b.owed()), (dpi, 0), "{held}");
        b.finish();
    }
}

/// Then it is at least said, and the buttons are back all the same.
#[test]
fn a_dpi_that_is_not_taken_outside_host_mode() {
    let b = Bench::new(
        &g502(),
        Setup::from(Model {
            dpi_onboard: false,
            ..Model::default()
        }),
    );
    b.sim.act(Action::press("dpi_up"));
    b.sim.act(Action::release("dpi_up"));
    let mut m = b.in_use(handle(&["back"]));
    let lost = m.hand_back(b.soon()).unwrap();
    assert!(lost.len() == 1 && lost[0].contains("DPI"), "{lost:?}");
    assert!(b.sim.is_on_its_own());
    assert_eq!((b.sim.table(), b.owed()), (b.sim.stock_table(), 0));
    b.finish();
}

// ---- Out of reach, or only silent for a moment ----

/// It was awake all the time, so nothing will announce it.
#[test]
fn silent_for_a_moment_is_not_asleep() {
    // `pings`: those of the first silence, and those of the first look after it.
    for (fault, pings) in [(Fault::OldError(9), [2, 2]), (Fault::RequestLost, [6, 1])] {
        // While it is in use.
        let b = Bench::new(&g502(), Setup::default());
        let found = b.as_found();
        let mut m = b.in_use(handle(&[]));
        b.sim.fault(0x8110, 4, 0, 1, fault.clone());
        b.sim
            .fault(0x0000, 1, 0, pings[0] + pings[1], fault.clone());
        m.set_desired(handle(&["back"]));
        let events = b.events(&mut m, 60 * S);
        assert_eq!(events, [NativeEvent::Offline, NativeEvent::Online]);
        b.click_first(&mut m);
        assert_eq!(b.press(&mut m, "back", true), [button("back", true)]);
        b.press(&mut m, "back", false);

        // A hand-back.
        b.sim.fault(0x8110, 4, 0, 1, fault.clone());
        b.sim.fault(0x0000, 1, 0, pings[0], fault);
        m.hand_back(b.soon()).unwrap();
        assert_eq!((b.as_found(), b.owed()), (found, 0));
        b.finish();
    }
}

/// But it may as well be asleep without the receiver saying so. It is not asked for ever.
#[test]
fn a_mouse_that_stays_silent_is_left_alone() {
    for asleep in [Asleep::Silence, Asleep::Unreachable] {
        let unknowns = Unknowns {
            asleep,
            ..Unknowns::default()
        };
        let setup = Setup {
            unknowns,
            ..Setup::default()
        };
        let b = Bench::new(&g502(), setup);
        let mut m = b.in_use(wish());
        b.sim.link_messages(false);
        b.sim.act(Action::SwitchOff);
        m.set_desired(Desired {
            watch: true,
            ..dpi(800)
        });
        assert_eq!(b.events(&mut m, 5 * S), [NativeEvent::Offline]);
        let requests = b.sim.requests();
        assert_eq!(b.events(&mut m, 24 * 3600 * S), []);
        assert!(b.sim.requests() <= requests + 6);
        b.finish();
    }
}

#[test]
fn an_event_is_enough_to_come_back() {
    let b = Bench::new(&g502(), Setup::default());
    let mut m = b.in_use(wish());
    b.press(&mut m, "back", true);
    b.sim.fault(0x0000, 1, 0, 99, Fault::RequestLost);
    assert_eq!(b.events(&mut m, 5 * S), [NativeEvent::Offline]);
    b.sim.clear_faults();
    b.press(&mut m, "back", false);
    assert_eq!(b.events(&mut m, S), [NativeEvent::Online]);
    assert_eq!(b.press(&mut m, "back", true), [button("back", true)]);
    b.finish();
}

#[test]
fn a_mouse_that_just_woke_up_gets_a_moment() {
    let b = Bench::new(&g502(), Setup::default());
    let mut m = b.in_use(wish());
    b.sim.act(Action::Sleep);
    b.events(&mut m, S);
    b.sim.act(Action::Wake);
    let requests = b.sim.requests();
    b.events(&mut m, 100 * MS);
    assert_eq!(b.sim.requests(), requests);
    b.events(&mut m, 10 * MS);
    assert!(b.sim.requests() > requests);
    b.finish();
}

#[test]
fn unpaired_from_the_receiver() {
    let b = Bench::new(&g502(), Setup::default());
    let mut m = b.in_use(wish());
    b.sim.act(Action::Noise(vec![0x10, 1, 0x40, 0x02, 0, 0, 0]));
    assert!(matches!(m.next_event(b.soon()), Err(Error::Gone)));
    b.finish();
}

#[test]
fn another_mouse_that_only_announces_itself() {
    let b = Bench::new(&g502(), Setup::default());
    let mut m = b.in_use(wish());
    b.sim.link_messages(false);
    b.sim.act(Action::Replace(99));
    let link_up = vec![0x10, 1, 0x41, 0x04, 0x22, 0, 0];
    b.sim.act(Action::Noise(link_up));
    let (found, writes) = (b.as_found(), b.sim.writes().len());
    let end = loop {
        match m.next_event(b.soon()) {
            Ok(Some(_)) => {}
            other => break other,
        }
    };
    assert_eq!((b.as_found(), b.sim.writes().len()), (found, writes));
    assert!(matches!(end, Err(Error::Gone)));
    b.finish();
}

// ---- Long use ----

#[test]
fn occasional_trouble_does_not_add_up() {
    let b = Bench::new(&g502(), Setup::default());
    let mut m = b.in_use(wish());
    for day in 0..5 {
        b.sim.fault(0x8100, 2, 0, 1, Fault::Refused(5));
        b.sim.act(Action::LinkUp);
        assert_eq!(b.events(&mut m, 86_400 * S), [], "day {day}");
    }
    b.finish();
}

#[test]
fn a_visit_after_each_sleep_is_no_fight() {
    let b = Bench::new(&g502(), Setup::default());
    let mut m = b.in_use(wish());
    for _ in 0..3 {
        b.sim.act(Action::foreign_mode(1));
        assert_eq!(b.events(&mut m, 5 * S), [NativeEvent::Interfered]);
        b.sim.act(Action::Sleep);
        b.events(&mut m, 5 * S);
        b.sim.act(Action::Wake);
        assert_eq!(b.events(&mut m, 5 * S), [NativeEvent::Online]);
    }
    b.finish();
}

/// Counts how often anyone waits for the mouse.
struct Counted {
    inner: SimTransport,
    waits: Arc<AtomicU32>,
}

impl Transport for Counted {
    fn is_simulated(&self) -> bool {
        true
    }

    fn send(&mut self, report: &[u8]) -> Result<()> {
        self.inner.send(report)
    }

    fn recv(&mut self, deadline: Time) -> Result<Option<Vec<u8>>> {
        self.waits.fetch_add(1, Relaxed);
        self.inner.recv(deadline)
    }
}

/// "Light" in agents/architecture.md: no periodic polling.
#[test]
fn a_mouse_nobody_touches_wakes_nobody() {
    for (used, asleep) in [(false, false), (false, true), (true, false), (true, true)] {
        let b = Bench::new(&g502(), Setup::default());
        let waits = Arc::new(AtomicU32::new(0));
        let transport = Counted {
            inner: b.sim.connect(),
            waits: waits.clone(),
        };
        let (clock, id) = (Arc::new(b.clock.clone()), b.sim.id());
        let (spec, state) = (b.spec.clone(), b.state.clone());
        let opened = HidppMouse::open(Box::new(transport), clock, id, 1, spec, state, b.soon());
        let mut m = opened.unwrap();
        if used {
            m.take_over(wish()).unwrap();
        }
        if asleep {
            b.sim.act(Action::Sleep);
        }
        b.events(&mut m, 10 * S);
        waits.store(0, Relaxed);
        assert_eq!(b.events(&mut m, 28 * 24 * 3600 * S), []);
        assert_eq!(waits.load(Relaxed), 1, "used: {used}, asleep: {asleep}");
    }
}

/// After a crash the driver hands the mouse back by itself, and then nobody gets an answer from it.
#[test]
fn a_setting_that_is_lost_before_the_next_session() {
    for works in [true, false] {
        let b = Bench::new(&g502(), profile_stays_away());
        drop(b.in_use(wish()));
        let mut m = b.open().unwrap();
        b.sim.fault(0x8060, 2, 0, 9999, Fault::Refused(5));
        if !works {
            b.sim.fault(0x8110, 1, 0, 9999, Fault::Refused(5));
        }
        assert_eq!(m.take_over(Desired::default()).is_ok(), works);
        let events = b.events(&mut m, S);
        let told = |why: &String| why.contains("polling rate");
        assert!(
            matches!(&events[..], [NativeEvent::Failed(why)] if told(why)),
            "{events:?}"
        );
        b.finish();
    }
}

/// While we wait for something of our own, such as a mouse that is busy, a visit still counts.
#[test]
fn visits_while_we_wait_for_something_else() {
    let b = Bench::new(&g502(), Setup::default());
    let mut m = b.in_use(wish());
    let mut said = vec![];
    for dpi in [800, 1200] {
        b.sim.fault(0x2201, 3, 0, 4, Fault::Refused(8));
        m.set_desired(Desired {
            dpi: Some(dpi),
            ..wish()
        });
        said.extend(b.events(&mut m, 400 * MS));
        b.sim.act(Action::foreign_mode(1));
        said.extend(b.events(&mut m, 5 * S));
    }
    assert!(
        matches!(
            &said[..],
            [NativeEvent::Interfered, NativeEvent::Stopped { .. }]
        ),
        "{said:?}"
    );
    b.finish();
}

// ---- Being asked something at a bad moment ----

/// The answer to a request that was on its way counts, although nobody was waiting for it in
/// particular.
#[test]
fn asked_while_a_request_is_on_its_way() {
    for after in 0..=15 {
        let b = Bench::new(&g502(), Setup::default());
        let mut m = b.in_use(wish());
        b.events(&mut m, S);
        b.sim.act(Action::LinkUp);
        assert_eq!(b.events(&mut m, after * MS), []);
        m.own_dpi().unwrap();
        assert_eq!(b.events(&mut m, 5 * S), [], "after {after} ms");
        assert_eq!((b.sim.dpi(), b.sim.report_rate_hz()), (3200, 500));
        b.finish();
    }
}

/// The look at the buttons before the table is written finds all this at once. Each message counts
/// before anything is asked: it may be another mouse.
#[test]
fn announced_twice_while_a_wish_waits() {
    let b = Bench::new(&g502(), telling(true));
    let mut m = b.in_use(handle(&[]));
    b.sim.act(Action::press("dpi_up"));
    b.sim.act(Action::LinkUp);
    b.sim.act(Action::LinkUp);
    // They arrive while nobody listens.
    b.clock.advance(10 * MS);
    m.set_desired(handle(&["back"]));
    assert_eq!(b.events(&mut m, S), [button("dpi_up", true)]);
    assert_eq!(b.press(&mut m, "back", true), [button("back", true)]);
    b.finish();
}

/// It has answered before the time is over, and gets the little more that the rest needs.
#[test]
fn back_at_the_end_of_a_hand_back() {
    // The first question after waking up is lost, and then it has to say who it is.
    for before in 285..=370 {
        let b = Bench::new(&g502(), Setup::default());
        let found = b.as_found();
        let mut m = b.in_use(wish());
        b.sim.act(Action::Sleep);
        b.events(&mut m, S);
        let end = b.clock.now() + 5 * S;
        b.sim.script(end - before * MS, Action::Wake);
        m.hand_back(end).unwrap();
        assert_eq!((b.as_found(), b.owed()), (found, 0), "{before} ms before");
        assert!(b.clock.now() < end + S);
        b.finish();
    }
}

// ---- A value that the mouse accepts and does not keep ----

#[test]
fn a_mouse_that_never_keeps_the_dpi() {
    let b = Bench::new(&g502(), Setup::default());
    let mut m = b.in_use(handle(&["back"]));
    b.sim.fault(0x2201, 3, 0, 99_999, Fault::Ignored);
    for n in 0..400 {
        m.set_desired(dpi(if n % 2 == 0 { 800 } else { 1600 }));
        let events = b.events(&mut m, S);
        assert!(matches!(events[..], [NativeEvent::Failed(_)]), "change {n}");
    }
    b.finish();
}

/// Each new value has its own second try, and the third is not made.
#[test]
fn a_dpi_that_is_not_kept_at_first() {
    let b = Bench::new(&g502(), Setup::default());
    let mut m = b.in_use(Desired::default());
    b.events(&mut m, S);
    for (value, times) in [(3200, 1), (1600, 1000), (800, 1), (2400, 1000), (400, 1)] {
        b.sim.fault(0x2201, 3, 0, times, Fault::Ignored);
        let before = b.sim.requests();
        m.set_desired(dpi(value));
        let events = b.events(&mut m, 10 * S);
        assert_eq!(events.len(), usize::from(times > 1), "{value}: {events:?}");
        assert_eq!(b.sim.dpi() == value, times == 1);
        // Two round trips for each try, and one to look where the feature is.
        assert!(b.sim.requests() - before <= 5);
        b.sim.clear_faults();
    }
    b.finish();
}

#[test]
fn a_mouse_that_never_keeps_host_mode() {
    let b = Bench::new(&g502(), Setup::default());
    let mut m = b.open().unwrap();
    b.sim.fault(0x8100, 1, 0, 100_000, Fault::Ignored);
    let start = b.sim.requests();
    assert!(m.take_over(wish()).is_err());
    assert!(b.sim.requests() - start < 100);
    b.finish();
}

fn power_cycle(b: &Bench, m: &mut HidppMouse) {
    b.sim.act(Action::SwitchOff);
    b.events(m, 10 * S);
    b.sim.act(Action::SwitchOn);
    b.events(m, 10 * S);
}

#[test]
fn the_dpi_survives_a_power_cycle() {
    // The last one we set, although the wish now is "leave it as it is".
    let b = Bench::new(&g502(), Setup::default());
    let mut m = b.in_use(dpi(3200));
    m.set_desired(Desired::default());
    b.events(&mut m, S);
    power_cycle(&b, &mut m);
    assert_eq!(b.sim.dpi(), 3200);
    b.finish();

    // The one it had when it was taken over.
    let b = Bench::new(&g502(), Setup::default());
    let mut m = b.open().unwrap();
    let stored = b.sim.dpi();
    b.press(&mut m, "dpi_up", true);
    b.press(&mut m, "dpi_up", false);
    let had = b.sim.dpi();
    assert_ne!(had, stored);
    m.take_over(Desired::default()).unwrap();
    power_cycle(&b, &mut m);
    assert_eq!(b.sim.dpi(), had);
    b.finish();
}

#[test]
fn another_program_changes_one_setting() {
    for (feature, function, params) in [(0x2201, 3, vec![0, 0x03, 0x20]), (0x8060, 2, vec![1])] {
        let b = Bench::new(&g502(), Setup::default());
        let mut m = b.in_use(wish());
        b.sim.act(Action::Foreign {
            feature,
            function,
            params,
            software: 0x0B,
        });
        assert_eq!(b.events(&mut m, 5 * S), [NativeEvent::Interfered]);
        assert_eq!((b.sim.dpi(), b.sim.report_rate_hz()), (3200, 500));
        b.finish();
    }
}

#[test]
fn a_report_rate_that_fails_is_told() {
    let b = Bench::new(&g502(), Setup::default());
    let mut m = b.in_use(handle(&["back"]));
    b.sim.fault(0x8060, 2, 0, 9, Fault::Refused(5));
    m.set_desired(wish());
    let events = b.events(&mut m, 20 * S);
    assert!(matches!(&events[..], [NativeEvent::Failed(why)] if why.contains("rate")));
    b.finish();
}

// ---- Buttons ----

/// Letting go of one button must not press another that was already down, whatever made us lose
/// sight of them.
#[test]
fn two_silent_buttons_held_while_nobody_listens() {
    type Lose = fn(&Bench, &mut HidppMouse);
    let reports_stop: Lose = |b, m| {
        b.sim.act(stop_reports());
        b.events(m, 5 * S);
    };
    let not_used_for_a_while: Lose = |b, m| {
        m.hand_back(b.soon()).unwrap();
        b.events(m, 10 * S);
        m.take_over(handle(&["back", "forward"])).unwrap();
        b.events(m, 10 * S);
    };
    let out_of_range: Lose = |b, m| {
        let link = |flags| Action::Noise(vec![0x10, 1, 0x41, 0x04, flags, 0, 0]);
        b.sim.act(link(0x62));
        b.events(m, 2 * S);
        b.sim.act(link(0x22));
        b.events(m, 5 * S);
    };
    for lose in [reports_stop, not_used_for_a_while, out_of_range] {
        for tells in [false, true] {
            for (first, second) in [("back", "forward"), ("forward", "back"), ("back", "dpi_up")] {
                println!("kernel tells: {tells}, {first} goes up before {second}");
                let b = Bench::new(&g502(), telling(tells));
                let mut m = b.in_use(handle(&["back", "forward"]));
                b.press(&mut m, first, true);
                b.press(&mut m, second, true);
                lose(&b, &mut m);
                assert_eq!(b.press(&mut m, first, false), []);
                assert_eq!(b.press(&mut m, second, false), []);
                assert_eq!(b.press(&mut m, second, true), [button(second, true)]);
                assert_eq!(b.press(&mut m, second, false), [button(second, false)]);
                b.finish();
            }
        }
    }
}

/// They went up unseen. That can cost the first press soon afterwards, but not one hour later.
#[test]
fn pressed_long_after_nobody_listened() {
    for tells in [false, true] {
        let b = Bench::new(&g502(), telling(tells));
        let mut m = b.in_use(handle(&["back", "forward"]));
        b.press(&mut m, "back", true);
        b.press(&mut m, "forward", true);
        // Out of range, so that nobody can hear the releases.
        let link = |flags| Action::Noise(vec![0x10, 1, 0x41, 0x04, flags, 0, 0]);
        b.sim.act(link(0x62));
        b.events(&mut m, S);
        b.sim.act(stop_reports());
        b.sim.act(Action::release("back"));
        b.sim.act(Action::release("forward"));
        b.sim.act(link(0x22));
        b.events(&mut m, 3600 * S);
        assert_eq!(b.press(&mut m, "back", true), [button("back", true)]);
        assert_eq!(b.press(&mut m, "back", false), [button("back", false)]);
        b.finish();
    }
}

/// Notes whether there was a record each time somebody looks at the buttons or writes the table.
struct Ordered {
    inner: SimTransport,
    sim: SimMouse,
    state: PathBuf,
    log: Arc<Mutex<Vec<(&'static str, usize)>>>,
}

impl Transport for Ordered {
    fn is_simulated(&self) -> bool {
        true
    }

    fn send(&mut self, report: &[u8]) -> Result<()> {
        let before = self.sim.writes().len();
        self.inner.send(report)?;
        let writes = self.sim.writes();
        if writes[before..].iter().any(|w| (w.0, w.1) == (0x8110, 4)) {
            let entry = ("table", restores_owed(&self.state).unwrap());
            self.log.lock().unwrap().push(entry);
        }
        Ok(())
    }

    fn recv(&mut self, deadline: Time) -> Result<Option<Vec<u8>>> {
        self.inner.recv(deadline)
    }

    fn pressed(&mut self) -> Option<PressedButtons> {
        let entry = ("buttons", restores_owed(&self.state).unwrap());
        self.log.lock().unwrap().push(entry);
        self.inner.pressed()
    }
}

/// Writing it can take a while, in which a button could go down and then lose its release.
#[test]
fn the_record_is_written_before_we_look_at_the_buttons() {
    let b = Bench::new(&g502(), telling(true));
    let log = Arc::new(Mutex::new(vec![]));
    let transport = Ordered {
        inner: b.sim.connect(),
        sim: b.sim.clone(),
        state: b.state.clone(),
        log: log.clone(),
    };
    let (clock, id) = (Arc::new(b.clock.clone()), b.sim.id());
    let (spec, state) = (b.spec.clone(), b.state.clone());
    let opened = HidppMouse::open(Box::new(transport), clock, id, 1, spec, state, b.soon());
    let mut m = opened.unwrap();
    m.take_over(handle(&[])).unwrap();
    b.events(&mut m, S);
    forget_record(&b);
    log.lock().unwrap().clear();
    m.set_desired(handle(&["back"]));
    b.events(&mut m, S);
    let log = log.lock().unwrap();
    assert_eq!(log[..2], [("buttons", 1), ("table", 1)]);
    b.finish();
}

/// A new table must not swallow a release, however the mouse answers to it.
#[test]
fn no_click_is_cut_off_by_a_new_table() {
    let faults = [
        None,
        Some(Fault::Refused(6)),
        Some(Fault::Refused(8)),
        Some(Fault::RequestLost),
        Some(Fault::ReplyLost),
    ];
    for tells in [false, true] {
        for quiet in [0, 10] {
            for fault in &faults {
                for after in (0..60).chain((60..1500).step_by(20)) {
                    let b = Bench::new(&g502(), telling(tells));
                    let mut m = b.in_use(handle(&[]));
                    b.events(&mut m, quiet * S);
                    if let Some(f) = fault {
                        b.sim.fault(0x8110, 4, 0, 1, f.clone());
                    }
                    m.set_desired(handle(&["back"]));
                    let now = b.clock.now();
                    b.sim.script(now + after * MS, Action::press("back"));
                    b.sim
                        .script(now + (after + 400) * MS, Action::release("back"));
                    b.events(&mut m, 5 * S);
                    let mut stuck = b.sim.pressed();
                    if !tells {
                        stuck.retain(|code| !b.sim.unforeseen().contains(code));
                    }
                    let what = format!("tells {tells}, quiet {quiet}, {fault:?}, after {after} ms");
                    assert_eq!(stuck, BTreeSet::new(), "{what}");
                    b.finish();
                }
            }
        }
    }
}

/// While the reports are off, what Linux said about the buttons gets old.
#[test]
fn pressed_after_another_program_stopped_the_reports() {
    for after in (0..1200).step_by(10) {
        let b = Bench::new(&g502(), telling(true));
        let mut m = b.open().unwrap();
        b.sim.fault(0x8110, 3, 0, 1, Fault::First(stop_reports()));
        let now = b.clock.now();
        b.sim.script(now + after * MS, Action::press("back"));
        b.sim.script(now + 3 * S, Action::release("back"));
        m.take_over(handle(&["back"])).unwrap();
        b.events(&mut m, 5 * S);
        assert_eq!(b.sim.pressed(), BTreeSet::new(), "after {after} ms");
        assert_eq!(b.press(&mut m, "back", true), [button("back", true)]);
        b.finish();
    }
}

/// The table may have been read before the reports were on again. What Linux said then is no longer
/// true, so both are asked once more, or the first press would still be the mouse's own.
#[test]
fn the_reports_stop_while_we_look_at_the_table() {
    let b = Bench::new(&g502(), telling(true));
    // The special buttons are silent already, so the table is not read again because of them.
    let mut m = b.in_use(handle(&[]));
    b.events(&mut m, 10 * S);
    b.sim.fault(0x8110, 3, 0, 1, Fault::First(stop_reports()));
    b.sim.act(Action::LinkUp);
    m.set_desired(handle(&["back"]));
    b.events(&mut m, 5 * S);
    assert_eq!(b.press(&mut m, "back", true), [button("back", true)]);
    b.finish();
}

#[test]
fn a_click_during_a_question_keeps_its_order() {
    for after in 0..40 {
        let b = Bench::new(&g502(), Setup::default());
        let mut m = b.in_use(handle(&["back"]));
        b.events(&mut m, S);
        let now = b.clock.now();
        b.sim.script(now + after * MS, Action::press("back"));
        b.sim
            .script(now + (after + 4) * MS, Action::release("back"));
        m.own_dpi().unwrap();
        let click = [button("back", true), button("back", false)];
        assert_eq!(b.events(&mut m, S), click, "{after}");
        b.finish();
    }
}

// ---- A mouse that says strange things ----

/// It says that the feature we look for is where a harmful one lives. Only the mouse can tell us
/// that this is wrong, so we have to ask it before we send anything there.
#[test]
fn a_wrong_answer_never_leads_to_a_harmful_feature() {
    for harmful in [0x00D0, 0x1802, 0x1500, 0x1E00, 0x1806] {
        for skip in 2..14 {
            let b = Bench::new(&g502(), Setup::default());
            let there = b.sim.index_of(harmful).unwrap();
            b.sim.fault(0x0000, 0, skip, 1, Fault::Answers(vec![there]));
            let mut m = b.open().unwrap();
            m.take_over(wish()).unwrap();
            assert_eq!(b.sim.violations(), Vec::<String>::new(), "{harmful:#06x}");
        }
    }
}

/// Every feature but the list of features is said to be a firmware update.
#[test]
fn a_mouse_that_contradicts_itself_about_its_features() {
    let b = Bench::new(&g502(), Setup::default());
    let update = Fault::Answers(vec![0x00, 0xD0]);
    b.sim.fault(0x0001, 1, 0, 9999, update);
    assert!(matches!(b.open(), Err(Error::Invalid(_))));
    // Two questions about where, one about what, and that three times.
    assert!(b.sim.requests() < 50);
    b.finish();
}

/// From 0x80 up, that byte is not an index but a command of HID++ 1.0, and some of them write.
#[test]
fn an_index_that_is_none() {
    for index in [0x80, 0x82, 0x8F, 0xFF] {
        let b = Bench::new(&g502(), Setup::default());
        b.sim.fault(0x0000, 0, 0, 2, Fault::Answers(vec![index]));
        b.open().unwrap();
        assert_eq!(b.sim.violations(), Vec::<String>::new(), "{index:#04x}");
        b.sim.fault(0x0000, 0, 0, 99, Fault::Answers(vec![index]));
        assert!(b.open().is_err());
        assert_eq!(b.sim.violations(), Vec::<String>::new(), "{index:#04x}");
    }
}

#[test]
fn a_keyboard() {
    for kind in [0, 1, 2, 4] {
        let b = Bench::new(&g502(), Setup::default());
        b.sim.fault(0x0005, 2, 0, 9, Fault::Answers(vec![kind]));
        assert!(matches!(b.open(), Err(Error::Unsupported(_))));
        assert_eq!(b.sim.writes(), []);
        b.finish();
    }
}

#[test]
fn an_impossible_number_of_buttons() {
    for count in [0, 17, 255] {
        let b = Bench::new(&g502(), Setup::default());
        b.sim.fault(0x8110, 0, 0, 9, Fault::Answers(vec![count]));
        let m = b.open().unwrap();
        assert_eq!(m.mouse().capabilities.buttons, None);
        assert!(m.limits()[0].why.contains("not readable"));
        b.finish();
    }
}

/// It changes its mind about the left button after we have looked.
#[test]
fn another_left_button_while_it_is_taken_over() {
    let b = Bench::new(&g502(), Setup::default());
    let found = b.as_found();
    let mut m = b.open().unwrap();
    let swapped = vec![2, 1, 3, 4, 5, 6, 7, 8, 9, 10, 11];
    b.sim.fault(0x8110, 3, 0, 1, Fault::Answers(swapped));
    let taken = m.take_over(handle(&["back"]));
    assert!(matches!(&taken, Err(Error::Refused(why)) if why.contains("left")));
    assert_eq!((b.as_found(), b.owed()), (found, 0));
    let tables = b.sim.writes();
    let tables = tables.iter().filter(|w| (w.0, w.1) == (0x8110, 4));
    assert_eq!(tables.count(), 1, "only the one that puts it back");
    b.finish();
}

#[test]
fn a_device_file_that_cannot_hear_a_special_button() {
    let is_special = |b: &&ButtonSpec| b.factory.is_some() || b.code().is_none();
    let spec = g502();
    let special: Vec<_> = { spec.buttons.iter().filter(is_special) }
        .map(|b| b.id.clone())
        .collect();
    for id in ["dpi_up", "dpi_down", "dpi_shift", "profile_cycle"] {
        assert!(special.contains(&id.into()), "{id}");
    }
    for id in special {
        let mut b = Bench::new(&g502(), Setup::default());
        let mut spec = g502();
        let deaf = spec.buttons.iter_mut().find(|b| b.id == id);
        deaf.unwrap().spy_bit = None;
        b.spec = Some(spec);
        let m = b.open().unwrap();
        assert_eq!(m.mouse().capabilities.buttons, None, "{id:?}");
        assert!(m.limits()[0].why.contains("special"), "{id:?}");
        b.finish();
    }
}

/// Not only the driver's own idea of it: what programs believe to be down.
#[test]
fn nothing_stays_down_after_all_this() {
    let b = Bench::new(&g502(), telling(true));
    let mut m = b.in_use(handle(&[]));
    b.press(&mut m, "back", true);
    assert_eq!(b.sim.pressed(), BTreeSet::from([BTN_SIDE]));
    m.set_desired(handle(&["back"]));
    b.events(&mut m, S);
    forget_record(&b);
    m.hand_back(b.soon()).unwrap();
    b.press(&mut m, "back", false);
    assert_eq!(b.sim.pressed(), BTreeSet::new());
    b.finish();
}
