//! Any order of clicks, mice, desktops and services that end: afterwards each desktop has what the person
//! had chosen there last, and nothing is noted. The desktops are made up here, and say what
//! `desktop/speed.rs` and `Pointers` in `desktop/kwin.rs` would: with a bus this would take minutes.
use crate::common::{Dice, Dir};
use ratonera_daemon::core::Core;
use ratonera_daemon::orders::speed::{Ask, Speed, SpeedKeeper};
use ratonera_daemon::orders::{Order, Seen};
use ratonera_daemon::simulated::Simulated;
use ratonera_daemon::store::Store;
use ratonera_model::clock::FakeClock;
use ratonera_model::ipc::MouseKey;
use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Debug)]
enum Event {
    Asked(Ask),
    IsHere(bool),
}

/// A desktop, and the part of the service that talks to it.
struct Desk {
    keeper: SpeedKeeper,
    /// By the input node of the mouse. Where there is one for all, it has no name.
    has: BTreeMap<String, f64>,
    /// What the person has chosen last.
    theirs: BTreeMap<String, f64>,
    is_here: bool,
    /// As it was said.
    can: Option<bool>,
    takes: bool,
    mice: Vec<(MouseKey, String)>,
    events: VecDeque<Event>,
    says: VecDeque<Speed>,
}

impl Desk {
    fn new(keeper: SpeedKeeper, has: &[(&str, f64)]) -> Self {
        let has: BTreeMap<_, _> = has
            .iter()
            .map(|(n, speed)| (n.to_string(), *speed))
            .collect();
        Desk {
            keeper,
            theirs: has.clone(),
            has,
            is_here: true,
            can: None,
            takes: true,
            mice: vec![],
            events: VecDeque::new(),
            says: VecDeque::new(),
        }
    }

    fn does_one(&mut self) {
        // `None`: what all of them have is said afterwards.
        let mut only = None;
        match self.events.pop_front() {
            None => return,
            Some(Event::IsHere(is_here)) => self.is_here = is_here,
            Some(Event::Asked(Ask::Mice(mice))) => self.mice = mice,
            Some(Event::Asked(Ask::Speed(whose, speed) | Ask::Back(whose, speed))) => {
                let its = self.mice.iter().find(|(key, _)| Some(*key) == whose);
                let node = its.map_or("", |(_, node)| node);
                if self.is_here
                    && self.takes
                    && let Some(has) = self.has.get_mut(node)
                {
                    *has = speed;
                }
                self.says.push_back(Speed::Done(whose));
                only = Some(whose);
            }
            Some(Event::Asked(_)) => {}
        }
        if self.can != Some(self.is_here) {
            self.can = Some(self.is_here);
            self.says.push_back(Speed::CanChange(self.is_here));
        }
        let mice = self.mice.iter().map(|(key, node)| (Some(*key), &**node));
        let all = self.keeper.is_for_all().then_some((None, ""));
        let all = all.into_iter().chain(mice);
        for (whose, node) in all.filter(|(whose, _)| only.is_none_or(|only| only == *whose)) {
            if let Some(speed) = self.has.get(node) {
                let speed = self.is_here.then_some(*speed);
                self.says.push_back(Speed::Is(whose, speed));
            }
        }
    }
}

struct World {
    dir: Dir,
    core: Core,
    /// The first one is there, and the other one at another time.
    desks: [Desk; 2],
    /// What has happened, for whoever has to find out why.
    log: Vec<String>,
}

fn seen(place: u32) -> Seen {
    let mut seen = Simulated::any_brand().seen(&place.to_string());
    seen.nodes = vec![PathBuf::from(format!("event{place}"))];
    // Each is a model of its own.
    seen.mouse.id.product = place as u16;
    seen
}

fn core(dir: &Dir) -> Core {
    let store = Store::new(&dir.0.join("config"), &dir.0.join("state"));
    Core::new(Arc::new(FakeClock::default()), store)
}

impl World {
    fn happens(&mut self, event: Event) {
        self.log.push(format!("{event:?}"));
        self.desks[0].events.push_back(event);
    }

    /// As `Shell` does it, after everything that happens.
    fn carry_out(&mut self) {
        for order in self.core.take_orders() {
            match order {
                Order::DesktopSpeed(whose, speed) => {
                    self.happens(Event::Asked(Ask::Speed(whose, speed)));
                }
                Order::DesktopSpeedBack(whose, speed) => {
                    self.happens(Event::Asked(Ask::Back(whose, speed)));
                }
                _ => {}
            }
        }
    }

    fn hears_one(&mut self) {
        let Some(said) = self.desks[0].says.pop_front() else {
            return;
        };
        self.log.push(format!("{said:?}"));
        match said {
            Speed::Is(whose, speed) => self.core.desktop_speed(whose, speed),
            Speed::Done(whose) => self.core.speed_order_is_done(whose),
            Speed::CanChange(true) => self.core.speed_is_kept_by(self.desks[0].keeper),
            Speed::CanChange(false) => self.core.no_desktop_speed(Some("gone".into())),
        }
        self.carry_out();
    }

    /// Until nothing is left to do.
    fn settle(&mut self) {
        for _ in 0..1000 {
            match &self.desks[0] {
                desk if !desk.says.is_empty() => self.hears_one(),
                desk if !desk.events.is_empty() => self.desks[0].does_one(),
                // Or whoever quits waits for nothing.
                _ => return assert!(!self.core.is_speed_under_way(), "{:#?}", self.log),
            }
        }
        panic!("it never rests: {:#?}", self.log);
    }

    fn plug(&mut self, places: &[u32]) {
        self.core
            .seen(places.iter().map(|place| seen(*place)).collect());
        self.carry_out();
        self.happens(Event::Asked(Ask::Mice(self.core.input_nodes())));
    }

    /// The service was killed. The next one knows only what is on the disk.
    fn starts_again(&mut self, places: &[u32]) {
        self.core = core(&self.dir);
        let desk = &mut self.desks[0];
        // The end of the change that was being made.
        desk.does_one();
        desk.events.clear();
        desk.says.clear();
        (desk.can, desk.mice) = (None, vec![]);
        self.plug(places);
    }

    /// In the settings of the desktop.
    fn person_chooses(&mut self, place: usize, speed: f64) {
        let desk = &mut self.desks[0];
        let node = desk.has.keys().nth(place % desk.has.len()).unwrap().clone();
        self.log.push(format!("the person: {speed} for {node:?}"));
        desk.has.insert(node.clone(), speed);
        desk.theirs.insert(node, speed);
    }
}

fn any_order(seed: u32, steps: u32) {
    let mut dice = Dice(seed.wrapping_mul(2_654_435_761) | 1);
    let mut desks = [
        Desk::new(SpeedKeeper::Gnome, &[("", -0.264_705)]),
        Desk::new(SpeedKeeper::Kde, &[("event1", 0.123), ("event2", 0.0)]),
    ];
    desks.rotate_left(dice.roll(2) as usize);
    let dir = Dir::new();
    let mut world = World {
        core: core(&dir),
        dir,
        desks,
        log: vec![],
    };
    let mut there = vec![1, 2];
    world.plug(&there);
    for step in 0..steps {
        let mice = world.core.state().mice;
        let key = (!mice.is_empty()).then(|| mice[dice.roll(mice.len() as u32) as usize].key);
        match (dice.roll(20), key) {
            (0..=3, Some(key)) => {
                let speed = dice.roll(21) as i8 - 10;
                // Refused while the desktop has not said that it can.
                let done = world.core.set_desktop_speed(key, speed);
                world.log.push(format!("set {key:?} to {speed}: {done:?}"));
            }
            (4 | 5, Some(key)) => {
                world.log.push(format!("reset {key:?}"));
                world.core.give_back(key).unwrap();
            }
            (0..=6, _) => {
                world.log.push("reset all".into());
                world.core.give_back_all().unwrap();
            }
            (7..=10, _) => world.desks[0].does_one(),
            (11 | 12, _) => world.hears_one(),
            (13, _) => {
                there = (1..3).filter(|_| dice.roll(3) > 0).collect();
                world.plug(&there);
            }
            (14, _) => {
                // The service sees first that it was gone.
                world.settle();
                world.happens(Event::IsHere(!world.desks[0].is_here));
            }
            (15, _) => world.desks[0].takes = dice.roll(3) > 0,
            (16, _) => {
                // What is still on its way would replace it, and nobody could tell.
                world.settle();
                // Never one of our steps.
                world.person_chooses(dice.roll(2) as usize, f64::from(step) / 100.0 + 0.005);
                match dice.roll(2) {
                    0 => world.happens(Event::Asked(Ask::Look)),
                    // No service was there to see it.
                    _ => world.starts_again(&there),
                }
                world.settle();
            }
            (17, _) => {
                world.log.push("killed".into());
                world.desks.rotate_left((dice.roll(3) == 0).into());
                world.starts_again(&there);
            }
            _ => world.settle(),
        }
        world.carry_out();
    }
    // Everything works again, and the person wants all as it was.
    for _ in 0..2 {
        world.desks[0].takes = true;
        world.happens(Event::IsHere(true));
        world.plug(&[1, 2]);
        world.settle();
        world.log.push("reset all".into());
        world.core.give_back_all().unwrap();
        world.carry_out();
        world.settle();
        let notes = match world.desks[0].keeper.is_for_all() {
            true => "speeds-gnome",
            false => "speeds",
        };
        let left = std::fs::read_dir(world.dir.0.join("state").join(notes));
        let left = left.map_or(0, Iterator::count);
        assert_eq!(left, 0, "{notes}, {seed}, {steps}: {:#?}", world.log);
        world.desks.reverse();
        world.starts_again(&[1, 2]);
    }
    world.settle();
    for desk in &world.desks {
        assert_eq!(desk.has, desk.theirs, "{seed}, {steps}: {:#?}", world.log);
    }
}

#[test]
fn the_person_gets_back_what_they_chose_last() {
    // The short ones first, because they say more.
    for steps in [6, 12, 25, 60] {
        for seed in 1..=300 {
            any_order(seed, steps);
        }
    }
}
