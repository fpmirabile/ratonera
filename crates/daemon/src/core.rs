//! Decides everything that concerns more than one mouse or the desktop: which settings and which
//! profile each mouse has, and what the clients are told. It starts nothing, and waits for nothing
//! but the disk: a client may hear "saved" only when it is. So a slow disk stops the other clients
//! and `shell` for that long. The mice go on, each in its own thread.
//!
//! What happens comes in through its methods, and what has to be done goes out as `Order`s, so the
//! whole of it runs in a test at once.
//!
//! `shown` makes what the clients see, and `own` is "Set up buttons". The other parts have fields of
//! their own: `Touchpads`, `KeysToHold`, `StepsByModel` and `SpeedsBefore`.
mod own;
mod shown;

use crate::battery;
use crate::keys_to_hold::KeysToHold;
use crate::last_steps::StepsByModel;
use crate::orders::speed::SpeedKeeper;
use crate::orders::{App, Order, Rest, Seen, Starts, hold_key, touchpad};
use crate::own_files::{self, OwnFile};
use crate::speeds_before::{ALL_MICE, SpeedsBefore};
use crate::store::{Saved, Store};
use crate::touchpads::Touchpads;
use crate::{Command, End, Notice, Status};
use ratonera_ipc::{
    ActiveProfile, DESKTOP_SPEED, Error, Event, Fix, LISTENING, Link, Listener, PREVIEW, Program,
    Result, Revision, TouchpadSettings, Why,
};
use ratonera_model::clock::{Clock, Time};
use ratonera_model::ipc::{Battery, LOW_BATTERY, MouseKey, TouchpadKey, Unavailable};
use ratonera_model::{
    AllSettings, ButtonEvent, Config, DpiSettings, HoldKey, LastStep, LastSteps, Mouse, ProfileId,
    Settings, device,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

/// A program has to be in front this long, so that going through windows with Alt+Tab changes
/// nothing. Like the next one a guess, to be tried by people.
pub const SETTLE: Duration = Duration::from_millis(120);
/// The same for no program at all, as between closing one window and the next one.
pub const NOBODY: Duration = Duration::from_millis(400);
/// Programs to choose from for a profile.
const RECENT: usize = 10;
/// A mouse whose loop has ended although it is there is opened again after this time, then after
/// twice as long, and so on.
const RETRY: Duration = Duration::from_secs(1);
const RETRIES: u32 = 4;
/// A loop that lasted this long did work.
const WORKED: Duration = Duration::from_secs(60);
/// This many percent above `LOW_BATTERY` a battery has been charged, and can be low once more.
const CHARGED: u8 = 5;
/// What went wrong with one mouse, the latest first.
const PROBLEMS: usize = 3;
/// After it was given back, a mouse needs so long at most to say which speed it has by itself.
const SETTLED: Duration = Duration::from_secs(5);
/// How far `Fix::LookAgain` is. A look that was under way when somebody asked may have missed what
/// they have just plugged in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Look {
    Asked,
    /// With `Core::own_files`; it ends with `Core::seen`.
    Begun,
    Done,
}

pub struct Core {
    clock: Arc<dyn Clock>,
    store: Store,
    mice: BTreeMap<MouseKey, Known>,
    last_mouse: u32,
    saved: Saved,
    preview: Option<Preview>,
    /// The profile chosen in the window or with a button.
    by_hand: Option<ProfileId>,
    is_paused: bool,
    speeds_before: SpeedsBefore,
    /// The speed that all mice have together, where the desktop has only one. From -1 to 1, and `None` as
    /// long as it does not offer it.
    one_speed: Option<f64>,
    /// By `Known::number`, of those that are gone: it was said that the battery is low.
    said_low: BTreeSet<String>,
    /// Which mouse a client watches.
    watching: BTreeMap<u32, MouseKey>,
    clients: BTreeMap<u32, Arc<Listener>>,
    last_client: u32,
    /// `None`: none, or none that we know.
    front: Option<App>,
    /// Will be `front` at this time.
    next: Option<(Option<App>, Time)>,
    recent: Vec<Program>,
    locked: bool,
    rest: BTreeSet<Rest>,
    /// `None`: nobody knows yet.
    starts: Option<Starts>,
    /// See `State::is_new`.
    is_new: bool,
    look: Look,
    no_automatic_profiles: Option<String>,
    no_desktop_speed: Option<String>,
    /// Other programs that change mice.
    rivals: Vec<String>,
    /// The last program that a button should have started, and why it was not.
    not_started: Option<(String, String)>,
    touchpads: Touchpads,
    keys: KeysToHold,
    steps: StepsByModel,
    /// See `Store::note_given_back`.
    given_back: BTreeSet<String>,
    /// The person's own device files, as of the last look.
    own_files: Vec<OwnFile>,
    is_stopped: bool,
    orders: Vec<Order>,
    news: Vec<(u32, Event)>,
}

/// One connected mouse.
struct Known {
    seen: Seen,
    /// `Mouse::model`: what it has in the settings.
    id: String,
    /// As it was reached last, or else as `seen`.
    mouse: Mouse,
    is_running: bool,
    /// How many loops it has had. What an older one still says does not count.
    run: u32,
    started: Time,
    retry: Option<Time>,
    failures: u32,
    is_online: bool,
    status: Status,
    /// What Linux knows, where the mouse does not tell us itself.
    battery: Option<Battery>,
    /// As in the last status without "Precision mode".
    seen_steps: LastSteps,
    /// While it works by itself: the last of its steps, and which steps it has.
    own_step: Option<(DpiSettings, u16)>,
    /// The mouse works by itself since then: until it has settled, its speed is no news.
    by_itself: Time,
    limits: Vec<Unavailable>,
    /// From -1 to 1, and finer than `DESKTOP_SPEED`. Never one that is of all mice.
    desktop_speed: Option<f64>,
    /// Why its loop ended.
    ended: Option<String>,
    /// Why it works by itself although it has settings.
    stopped: Option<String>,
    problems: Vec<String>,
    listening: Option<Listening>,
    /// The profile its loop was last told.
    told: Option<ProfileId>,
    /// It was said that its battery is low.
    said_low: bool,
}

struct Preview {
    client: u32,
    settings: Settings,
    until: Time,
}

struct Listening {
    client: u32,
    until: Time,
    to: To,
}

#[derive(Clone, Copy, PartialEq)]
enum To {
    Record,
    /// `Session::find_buttons`. Nothing is held back before the left one works.
    FindLeft {
        is_down: bool,
    },
    FindOthers,
}

/// In the steps of `DESKTOP_SPEED`.
pub(crate) fn steps(speed: f64) -> i8 {
    // Between -10 and 10, so nothing is lost.
    (speed.clamp(-1.0, 1.0) * 10.0).round() as i8
}

fn refused<T>(why: &str) -> Result<T> {
    Err(Error::Refused(why.into()))
}

impl Core {
    pub fn new(clock: Arc<dyn Clock>, store: Store) -> Self {
        let mut core = Core {
            clock,
            is_new: !store.is_start_decided(),
            is_paused: store.is_paused(),
            saved: store.load(),
            keys: KeysToHold::new(&store),
            steps: StepsByModel::new(&store),
            given_back: store.given_back(),
            speeds_before: SpeedsBefore::new(&store),
            store,
            preview: None,
            by_hand: None,
            watching: BTreeMap::new(),
            mice: BTreeMap::new(),
            last_mouse: 0,
            one_speed: None,
            said_low: BTreeSet::new(),
            clients: BTreeMap::new(),
            last_client: 0,
            front: None,
            next: None,
            recent: vec![],
            locked: false,
            rest: BTreeSet::new(),
            starts: None,
            look: Look::Done,
            no_automatic_profiles: None,
            no_desktop_speed: None,
            rivals: vec![],
            not_started: None,
            touchpads: Touchpads::default(),
            own_files: vec![],
            is_stopped: false,
            orders: vec![],
            news: vec![],
        };
        core.forget_old();
        core
    }

    pub fn take_orders(&mut self) -> Vec<Order> {
        std::mem::take(&mut self.orders)
    }

    pub fn has_orders(&self) -> bool {
        !self.orders.is_empty()
    }

    /// To be told once nothing is locked any more.
    pub fn take_news(&mut self) -> Vec<(Arc<Listener>, Event)> {
        let news = std::mem::take(&mut self.news).into_iter();
        news.filter_map(|(client, event)| Some((self.clients.get(&client)?.clone(), event)))
            .collect()
    }

    /// When `tick` has something to do.
    pub fn next_deadline(&self) -> Option<Time> {
        let mice = self.mice.values().flat_map(|m| {
            let listening = m.listening.as_ref().map(|l| l.until);
            [listening, m.retry]
        });
        let front = self.next.as_ref().map(|(_, at)| *at);
        let preview = self.preview.as_ref().map(|p| p.until);
        mice.chain([front, preview]).flatten().min()
    }

    pub fn tick(&mut self) {
        let now = self.clock.now();
        if let Some((app, _)) = self.next.take_if(|(_, at)| *at <= now) {
            self.now_in_front(app);
        }
        self.drop_preview(|p| p.until <= now);
        self.steps.tick(&self.store, now);
        for key in self.keys() {
            let mouse = self.mice.get_mut(&key).expect("one of them");
            let listened = mouse.listening.as_ref().is_some_and(|l| l.until <= now);
            let retries = mouse.retry.take_if(|at| *at <= now).is_some();
            if listened {
                self.stop_listening(key);
            }
            if retries {
                self.start(key);
                self.follow_keys();
            }
        }
    }

    fn changed(&mut self) {
        self.follow_keys();
        if !self.is_stopped {
            let clients = self.clients.keys();
            self.news.extend(clients.map(|c| (*c, Event::Changed)));
        }
    }

    fn keys(&self) -> Vec<MouseKey> {
        self.mice.keys().copied().collect()
    }

    fn send(&mut self, key: MouseKey, command: Command) {
        if self.mice.get(&key).is_some_and(|m| m.is_running) {
            self.orders.push(Order::Send(key, command));
        }
    }
}

/// Mice.
impl Core {
    /// Other programs that run now and change mice too.
    pub fn rivals(&mut self, names: Vec<String>) {
        if self.rivals != names {
            self.rivals = names;
            self.changed();
        }
    }

    /// The names of the input nodes, like `event5`, of those that have one.
    pub fn input_nodes(&self) -> Vec<(MouseKey, String)> {
        let node = |m: &Known| {
            let mut names = m.seen.nodes.iter().filter_map(|n| n.file_name()?.to_str());
            names.find(|n| n.starts_with("event")).map(str::to_owned)
        };
        let mice = self.mice.iter();
        mice.filter_map(|(key, m)| Some((*key, node(m)?))).collect()
    }

    /// All that are there now.
    pub fn seen(&mut self, all: Vec<Seen>) {
        for key in self.keys() {
            let place = &self.mice[&key].seen.place;
            if !all.iter().any(|s| s.place == *place) {
                self.stop_listening(key);
                self.orders.push(Order::End(key));
                let gone = self.mice.remove(&key).filter(|m| m.said_low);
                self.said_low.extend(gone.map(|m| m.number()));
                self.watching.retain(|_, watched| *watched != key);
            }
        }
        for seen in all {
            let known = self.mice.iter().find(|(_, m)| m.seen.place == seen.place);
            match known.map(|(key, _)| *key) {
                Some(key) => self.seen_again(key, seen),
                None => self.seen_first(seen),
            }
        }
        if self.look == Look::Begun {
            self.look = Look::Done;
        }
        self.changed();
    }

    fn seen_first(&mut self, seen: Seen) {
        self.last_mouse += 1;
        let key = MouseKey(self.last_mouse);
        let id = seen.mouse.model();
        // Its device file may have changed while it was away or the service did not run.
        let number = number(&seen.mouse);
        let had = match self.store.file_before(&number) {
            Some(file) => vec![Some(file)],
            None => vec![device::find(&seen.mouse.id), None],
        };
        let problem = self.take_along(had, &seen.mouse);
        self.check_file(&seen.mouse);
        let known = Known {
            mouse: seen.mouse.clone(),
            seen,
            id,
            is_running: false,
            run: 0,
            started: Time::ZERO,
            retry: None,
            failures: 0,
            is_online: true,
            status: Status::default(),
            battery: None,
            seen_steps: LastSteps::new(),
            own_step: None,
            by_itself: Time::ZERO,
            limits: vec![],
            desktop_speed: None,
            ended: None,
            stopped: None,
            problems: problem.into_iter().collect(),
            listening: None,
            told: None,
            said_low: self.said_low.remove(&number),
        };
        self.mice.insert(key, known);
        self.start(key);
    }

    fn seen_again(&mut self, key: MouseKey, seen: Seen) {
        if self.mice[&key].seen.mouse.spec != seen.mouse.spec {
            return self.described_anew(key, seen);
        }
        let mouse = self.mice.get_mut(&key).expect("one of them");
        let moved = mouse.seen.nodes != seen.nodes;
        let allowed = mouse.seen.link != seen.link;
        mouse.seen = seen;
        if moved || (allowed && !mouse.is_running) {
            mouse.failures = 0;
            self.start(key);
        }
    }

    /// Opens a mouse, or opens it anew. Does nothing if it may not be used now.
    fn start(&mut self, key: MouseKey) {
        self.stop_listening(key);
        let now = self.clock.now();
        let link = self.link(&self.mice[&key]);
        let with_keys = self.mice[&key].seen.link == Link::AsksFirst;
        let config = self.config(&self.mice[&key]);
        let rests = !self.rest.is_empty();
        let steps = self.steps.of(&self.mice[&key].id);
        let mouse = self.mice.get_mut(&key).expect("one of them");
        mouse.retry = None;
        // One that was away is asked again.
        mouse.is_online = true;
        if rests || matches!(link, Link::NoPermission | Link::AsksFirst) {
            return;
        }
        mouse.is_running = true;
        mouse.run += 1;
        mouse.started = now;
        mouse.told = None;
        mouse.forget_status();
        mouse.seen_steps = steps.clone();
        // So that it is no news when the loop says the same.
        mouse.status.steps = steps.clone();
        self.orders.push(Order::Start {
            key,
            run: mouse.run,
            place: mouse.seen.place.clone(),
            config,
            steps,
            with_keys,
        });
        if self.locked {
            self.send(key, Command::Lock(true));
        }
        if self.is_watched(key) {
            self.send(key, Command::Watch(true));
        }
        self.tell_profile(key);
    }

    fn link(&self, mouse: &Known) -> Link {
        match mouse.seen.link {
            Link::AsksFirst if !self.may_use_with_keys(mouse) => Link::AsksFirst,
            // The question comes first here: the permission is for this one model.
            Link::NoPermission if mouse.seen.is_left_out && !self.may_use_with_keys(mouse) => {
                Link::AsksFirst
            }
            Link::NoPermission if !mouse.is_running => Link::NoPermission,
            _ if mouse.is_online => Link::Connected,
            _ => Link::Away,
        }
    }

    fn may_use_with_keys(&self, mouse: &Known) -> bool {
        self.store.may_use_with_keys(&mouse.number())
    }

    /// `run` is from the `Order::Start` of the loop that says it.
    pub fn noticed(&mut self, key: MouseKey, run: u32, notice: Notice) {
        let now = self.clock.now();
        // What a mouse says of itself can be what gives it something to do.
        let before = match notice {
            Notice::Reached(_) => self.configs(),
            _ => vec![],
        };
        let mouse = self.mice.get_mut(&key);
        let Some(mouse) = mouse.filter(|m| m.is_running && m.run == run) else {
            return;
        };
        match notice {
            Notice::Heard(event) => {
                if let Some(to) = &mut mouse.listening {
                    if to.to == To::FindOthers {
                        to.until = now + LISTENING;
                    }
                    self.news.push((to.client, Event::Heard(event)));
                }
                return;
            }
            Notice::Pressed(event) if mouse.mouse.is_left(&event.button) => {
                return self.left_moved(key, event);
            }
            Notice::Pressed(event) => {
                let to: Vec<_> = self.watchers(key).collect();
                let tell = |client| (client, Event::Pressed(event.clone()));
                self.news.extend(to.into_iter().map(tell));
                return;
            }
            Notice::Launch { program, args } => {
                self.orders.push(Order::Launch { program, args });
                return;
            }
            Notice::Reached(reached) => {
                mouse.ended = None;
                mouse.begins_by_itself(now);
                // Its loop may have forgotten that it was away, as it does while we rest.
                mouse.is_online = true;
                mouse.mouse = *reached;
                // The driver of its maker gets no file that is not for it, and the mouse has one.
                if mouse.mouse.spec.is_none() {
                    mouse.mouse.spec = mouse.seen.mouse.spec.clone();
                    mouse.mouse.name = mouse.seen.mouse.name.clone();
                }
                let mouse = mouse.mouse.clone();
                self.check_file(&mouse);
                self.follow(before, &BTreeSet::new());
            }
            Notice::Now(status) => {
                let chosen = status.chosen.clone();
                let before = std::mem::replace(&mut mouse.status, status);
                let steps = &mouse.status.steps;
                self.steps.heard(&mouse.id, &before.steps, steps, now);
                let profile = self.profile().id;
                if let Some(id) = chosen {
                    // So that it still knows after the mouse was opened anew.
                    self.mice.get_mut(&key).expect("looked up above").told = None;
                    self.by_hand = Some(id);
                    self.tell_profiles();
                }
                self.show_change(key, &before, &profile);
                self.say_low(key);
            }
            Notice::InUse(_) => {
                mouse.stopped = None;
                mouse.problems.clear();
            }
            Notice::Online => {
                mouse.is_online = true;
                mouse.by_itself = now;
                mouse.problems.clear();
                self.tell_profile(key);
            }
            Notice::Offline => {
                mouse.is_online = false;
                self.stop_listening(key);
                self.steps.note(&self.store);
            }
            Notice::Problem(what) => mouse.problem(what),
            Notice::DoesNotFit(problems) => {
                // It may speak of settings that we have replaced already, because we check too.
                let now = self.config(&self.mice[&key]);
                let mouse = self.mice.get_mut(&key).expect("looked up above");
                if now.is_none_or(|config| config.validate(&mouse.mouse).is_ok()) {
                    return;
                }
                mouse.problem(problems.0.join("; "));
            }
            Notice::Unavailable(what) => mouse.limits = what,
            // Which one, the next look tells.
            Notice::OtherProgram => self.orders.push(Order::Look),
            Notice::Stopped(why) => mouse.stopped = Some(why),
            Notice::Ended(End::Stopped) => return,
            Notice::Ended(end) => {
                mouse.is_running = false;
                mouse.forget_status();
                if now.saturating_sub(mouse.started) >= WORKED {
                    mouse.failures = 0;
                }
                if mouse.failures < RETRIES {
                    mouse.retry = Some(now + RETRY * 2u32.pow(mouse.failures));
                    mouse.failures += 1;
                }
                match end {
                    End::Failed(why) => mouse.ended = Some(why),
                    // Usually it is unplugged, and the next look says so.
                    _ => {
                        mouse.is_online = false;
                        self.orders.push(Order::Look);
                    }
                }
                self.stop_listening(key);
                self.steps.note(&self.store);
            }
        }
        self.changed();
    }

    /// If a button of this mouse has changed the profile, which was this one, or the speed: that is
    /// shown on the screen. The profile with its speed, where that is known.
    fn show_change(&mut self, key: MouseKey, before: &Status, profile: &ProfileId) {
        let dpi = self.new_step(key, before);
        let now = self.profile().id;
        let name = self.applied().profile(&now).map(|p| p.name.clone());
        let status = &self.mice[&key].status;
        let its = status
            .dpi
            .filter(|_| status.in_use.is_some() && !status.is_precise);
        let text = match (name.filter(|_| now != *profile), its) {
            (Some(name), Some(its)) => Some(format!("{name} · {its} DPI")),
            (Some(name), None) => Some(name),
            (None, _) => dpi.map(|dpi| format!("{dpi} DPI")),
        };
        let is_quiet = self.is_paused || self.locked || self.mice[&key].is_searched();
        if self.saved.settings.on_screen && !is_quiet {
            self.orders.extend(text.map(Order::Show));
        }
    }

    /// The speed, if a button of this mouse has just chosen it as a step.
    fn new_step(&mut self, key: MouseKey, before: &Status) -> Option<u16> {
        let (id, now) = (self.profile().id, self.clock.now());
        let mouse = self.mice.get_mut(&key).expect("one of them");
        let status = &mouse.status;
        if status.is_precise {
            return None;
        }
        let was_so = before.in_use == status.in_use && before.dpi.is_some();
        let dpi = status.dpi.filter(|dpi| was_so && before.dpi != Some(*dpi));
        if status.in_use.is_some() {
            let seen = std::mem::replace(&mut mouse.seen_steps, status.steps.clone());
            let last = status.steps.get(&id);
            return dpi.filter(|_| last.is_some() && last != seen.get(&id));
        }
        // It works by itself, and says its speed also when that is no step.
        let speed = status.dpi?;
        // It tells the step that it has now, and not always the same first one.
        let own = DpiSettings {
            active: 0,
            ..status.own_dpi.clone()?
        };
        if !own.stages.contains(&speed) {
            return None;
        }
        let last = mouse.own_step.replace((own.clone(), speed));
        let last = last.filter(|(of, _)| *of == own).map(|(_, dpi)| dpi);
        let has_settled = now >= mouse.by_itself + SETTLED;
        dpi.filter(|dpi| has_settled && last.or(before.dpi) != Some(*dpi))
    }

    /// The saved settings are others: the steps that no longer count do not come back, whatever is
    /// set next, and a mouse that was given back can be used again.
    fn forget_old(&mut self) {
        let saved = &self.saved;
        let settings = &saved.settings;
        // Then these are not what the person wants, and the file may be repaired.
        if saved.trouble.is_some() {
            return;
        }
        let has_more = settings.profiles.len() > 1;
        self.given_back.retain(|model| {
            let stays = has_more && settings.config_of(model).is_none();
            if !stays {
                self.store.forget_given_back(model);
            }
            stays
        });
        let is_old = |model: &str, id: &ProfileId, last: &LastStep| {
            let is_used = has_more && !self.given_back.contains(model);
            let is_used = is_used || settings.config_of(model).is_some();
            let set = settings.mouse_profile(model, id).dpi;
            let counts = is_used && settings.profile(id).is_some() && last.counts(set.as_ref());
            !counts && !saved.mice.contains_key(model)
        };
        self.forget_steps(self.steps.those(is_old));
    }

    /// `gone` is from `StepsByModel::those`. The mice of these models forget them too.
    fn forget_steps(&mut self, gone: Vec<(String, Vec<ProfileId>)>) {
        for (model, profiles) in gone {
            self.steps.forget(&model, &profiles, self.clock.now());
            for key in self.keys() {
                if self.mice[&key].id == model {
                    self.send(key, Command::ForgetSteps(profiles.clone()));
                }
            }
        }
    }

    /// One that did not answer keeps what it said before.
    pub fn batteries(&mut self, found: Vec<battery::Found>) {
        for (place, battery) in found {
            let of = self.mice.iter_mut().find(|(_, m)| m.seen.place == place);
            let Some((key, mouse)) = of.filter(|(_, m)| battery.is_some() && m.battery != battery)
            else {
                continue;
            };
            mouse.battery = battery;
            let key = *key;
            self.say_low(key);
            self.changed();
        }
    }

    /// Once until the battery has been charged. A mouse of which nobody wants anything is left out.
    fn say_low(&mut self, key: MouseKey) {
        let mouse = &self.mice[&key];
        let Some(battery) = mouse.battery() else {
            return;
        };
        if !battery.is_low() {
            // One that swings around the limit has not been charged.
            let much = |percent| percent >= LOW_BATTERY + CHARGED;
            if battery.charging || battery.percent.is_none_or(much) {
                self.mice.get_mut(&key).expect("one of them").said_low = false;
            }
            return;
        }
        if mouse.said_low || self.config(mouse).is_none() {
            return;
        }
        let percent = battery.percent.map(|p| format!("{p}% left. "));
        self.orders.push(Order::Notify {
            title: format!("{}: Battery low", mouse.mouse.name),
            text: format!("{}Charge it soon.", percent.unwrap_or_default()),
        });
        self.mice.get_mut(&key).expect("one of them").said_low = true;
    }

    /// Whether this mouse can use what the settings file says for it.
    fn check_file(&mut self, mouse: &Mouse) {
        let all = self.mice.values().map(|m| &m.mouse);
        self.store.check(&mut self.saved, mouse, all);
    }

    /// What is in force, a preview included.
    fn applied(&self) -> &Settings {
        let preview = self.preview.as_ref().map(|p| &p.settings);
        preview.unwrap_or(&self.saved.settings)
    }

    /// What this mouse has to do now. `None`: only its own work.
    fn config(&self, mouse: &Known) -> Option<Config> {
        if self.is_paused {
            return None;
        }
        match mouse.listening.as_ref().map(|l| l.to) {
            // Its settings rest.
            Some(To::FindLeft { .. }) => None,
            Some(To::FindOthers) => Some(Config::default()),
            Some(To::Record) | None => self.config_in(self.applied(), mouse),
        }
    }

    /// What it has to do by these settings.
    fn config_in(&self, settings: &Settings, mouse: &Known) -> Option<Config> {
        let id = &mouse.id;
        settings.config_of(id).or_else(|| {
            // What the file has for it may be anything.
            let is_unknown = self.saved.mice.contains_key(id);
            let is_free = is_unknown || self.given_back.contains(id);
            let is_used = !is_free && settings.has_work_for(&mouse.mouse);
            is_used.then(|| settings.config_anyway(id))
        })
    }

    fn configs(&self) -> Vec<(MouseKey, Option<Config>)> {
        let mice = self.mice.iter();
        mice.map(|(key, m)| (*key, self.config(m))).collect()
    }

    /// After a change of what is in force: `before` is from `configs`. Whoever has the same as before
    /// is left alone, because sent again it would end macros and forget the DPI that a button has
    /// chosen. Those in `anyway` need to hear it all the same.
    fn follow(&mut self, before: Vec<(MouseKey, Option<Config>)>, anyway: &BTreeSet<MouseKey>) {
        for (key, before) in before {
            let mouse = &self.mice[&key];
            let now = self.config(mouse);
            if now.is_none() && (self.is_paused || !mouse.is_searched()) {
                self.stop_listening(key);
            }
            if now != before || anyway.contains(&key) {
                self.apply(key);
            } else {
                self.tell_profile(key);
            }
        }
        self.changed();
    }

    fn drop_preview(&mut self, is_over: impl Fn(&Preview) -> bool) {
        if self.preview.as_ref().is_some_and(is_over) {
            let before = self.configs();
            self.preview = None;
            self.follow(before, &BTreeSet::new());
        }
    }

    fn apply(&mut self, key: MouseKey) {
        let mouse = &self.mice[&key];
        let config = self.config(mouse);
        if mouse.is_running {
            let is_over = config.is_none();
            self.send(key, Command::Config(config));
            let now = self.clock.now();
            let mouse = self.mice.get_mut(&key).expect("one of them");
            if is_over {
                mouse.begins_by_itself(now);
            } else {
                mouse.told = None;
            }
            self.tell_profile(key);
        } else {
            self.start(key);
        }
    }

    pub fn pause(&mut self, on: bool) {
        self.store.pause(on);
        if self.is_paused != on {
            let before = self.configs();
            self.preview = None;
            self.is_paused = on;
            self.follow(before, &BTreeSet::new());
        }
    }

    /// No mouse is used until this is over. `all_rest` says when all are handed back.
    pub fn rest(&mut self, why: Rest, on: bool) {
        let before = !self.rest.is_empty();
        if on {
            self.rest.insert(why);
        } else {
            self.rest.remove(&why);
        }
        let rests = !self.rest.is_empty();
        if rests == before {
            return;
        }
        self.steps.note(&self.store);
        for key in self.keys() {
            self.stop_listening(key);
            if self.mice[&key].is_running {
                self.send(key, Command::Rest(rests));
            } else if !rests {
                self.mice.get_mut(&key).expect("one of them").failures = 0;
                self.start(key);
            }
        }
        self.changed();
    }

    pub fn all_rest(&self) -> bool {
        self.mice.values().all(|m| m.status.rests || !m.is_running)
    }

    /// The screen is locked, or no longer.
    pub fn lock(&mut self, on: bool) {
        if self.locked == on {
            return;
        }
        self.locked = on;
        self.steps.note(&self.store);
        for key in self.keys() {
            self.stop_listening(key);
            self.send(key, Command::Lock(on));
        }
    }

    fn stop_listening(&mut self, key: MouseKey) {
        let mouse = self.mice.get(&key);
        if let Some(listening) = mouse.and_then(|m| m.listening.as_ref()) {
            self.news.push((listening.client, Event::ListeningEnded));
        }
        self.stop_listening_silently(key);
    }

    /// For a client that ends it itself, or is gone.
    fn stop_listening_silently(&mut self, key: MouseKey) {
        let mouse = self.mice.get_mut(&key);
        let Some(listening) = mouse.and_then(|m| m.listening.take()) else {
            return;
        };
        self.send(key, Command::Listen(false));
        if listening.to != To::Record && self.mice[&key].is_running {
            self.send(key, Command::Watch(self.is_watched(key)));
            self.apply(key);
        }
    }

    /// Only for who looks for buttons: everybody else hears nothing of the left one.
    fn left_moved(&mut self, key: MouseKey, event: ButtonEvent) {
        let until = self.clock.now() + LISTENING;
        let mouse = self.mice.get_mut(&key).expect("one of them");
        let Some(listening) = &mut mouse.listening else {
            return;
        };
        listening.to = match (listening.to, event.down) {
            (To::FindLeft { .. }, true) => To::FindLeft { is_down: true },
            (To::FindLeft { is_down: true }, false) => To::FindOthers,
            // It was down before anybody looked.
            _ => return,
        };
        listening.until = until;
        let client = listening.client;
        self.news.push((client, Event::Heard(event.clone())));
        if !event.down {
            self.send(key, Command::Watch(self.is_watched(key)));
            self.apply(key);
            self.send(key, Command::Listen(true));
        }
    }
}

/// Profiles, and the desktop.
impl Core {
    /// Another program came to the front, or none is there. What we were told last counts, after a
    /// moment without anything new.
    pub fn front(&mut self, app: Option<App>) {
        self.next = match app {
            Some(app) if app.is_ours => None,
            app if app == self.front => None,
            app => {
                let wait = if app.is_some() { SETTLE } else { NOBODY };
                Some((app, self.clock.now() + wait))
            }
        };
    }

    fn now_in_front(&mut self, app: Option<App>) {
        let before = self.asked_for().cloned();
        self.front = app;
        if let Some(app) = &self.front {
            let program = Program {
                key: app.keys[0].clone(),
                name: app.name.clone(),
                recent: true,
            };
            self.recent.retain(|p| p.key != program.key);
            self.recent.insert(0, program);
            self.recent.truncate(RECENT);
        }
        if self.asked_for() != before.as_ref() {
            self.by_hand = None;
        }
        self.tell_profiles();
        self.changed();
    }

    /// The profile that the program in front asks for. `None`: the usual one.
    fn asked_for(&self) -> Option<&ProfileId> {
        let settings = Some(self.applied()).filter(|s| s.auto_switch)?;
        let keys = self.front.as_ref()?.keys.iter();
        let owner = |key: &String| {
            let has = |app: &String| app.to_lowercase() == *key;
            settings.profiles.iter().find(|p| p.apps.iter().any(has))
        };
        keys.filter_map(owner).next().map(|p| &p.id)
    }

    /// The one for all mice.
    fn profile(&self) -> ActiveProfile {
        let by_hand = self.by_hand.as_ref();
        let by_hand = by_hand.filter(|id| self.applied().profile(id).is_some());
        let because = || Why::Program(self.front.iter().map(|app| app.name.clone()).collect());
        let (id, why) = match (by_hand, self.asked_for()) {
            (Some(id), _) => (id, Why::ByHand),
            (None, Some(id)) => (id, because()),
            (None, None) => return ActiveProfile::default(),
        };
        let id = id.clone();
        ActiveProfile { id, why }
    }

    fn tell_profiles(&mut self) {
        for key in self.keys() {
            self.tell_profile(key);
        }
    }

    fn tell_profile(&mut self, key: MouseKey) {
        let mouse = &self.mice[&key];
        // Also during a pause: a press of its DPI button is one in this profile.
        let config = self.config_in(self.applied(), mouse);
        let wanted = config.map(|_| self.profile().id);
        // Any command has the loop of a mouse that sleeps ask it, and a pause leaves it alone.
        let waits = self.is_paused && !mouse.is_online;
        // Whoever looks for buttons needs none.
        if wanted == mouse.told || !mouse.is_running || mouse.is_searched() || waits {
            return;
        }
        if let Some(id) = &wanted {
            self.send(key, Command::Profile(id.clone()));
        }
        self.mice.get_mut(&key).expect("one of them").told = wanted;
    }

    /// `None`: profiles can follow the program in front.
    pub fn no_automatic_profiles(&mut self, why: Option<String>) {
        if self.no_automatic_profiles == why {
            return;
        }
        if why.is_some() {
            self.next = None;
            self.now_in_front(None);
        }
        self.no_automatic_profiles = why;
        self.changed();
    }

    /// This desktop is there and can change the speed.
    pub fn speed_is_kept_by(&mut self, keeper: SpeedKeeper) {
        if self.speeds_before.keeper() != keeper {
            self.speeds_before.is_kept_by(keeper);
            self.forget_speeds();
            self.changed();
        }
        self.no_desktop_speed(None);
    }

    /// Why the desktop cannot change the speed of a mouse.
    pub fn no_desktop_speed(&mut self, why: Option<String>) {
        if self.no_desktop_speed == why {
            return;
        }
        if why.is_some() {
            self.speeds_before.nothing_is_under_way();
            self.forget_speeds();
        }
        self.no_desktop_speed = why;
        self.changed();
    }

    fn forget_speeds(&mut self) {
        self.one_speed = None;
        self.mice.values_mut().for_each(|m| m.desktop_speed = None);
    }

    /// As the desktop has it, from -1 to 1. `None`: it does not offer it. No mouse: it has one for all.
    pub fn desktop_speed(&mut self, whose: Option<MouseKey>, speed: Option<f64>) {
        // The person sees what they have chosen. After the change it is said once more.
        if self.speeds_before.is_under_way(whose) {
            return;
        }
        let (model, known) = match whose.map(|key| self.mice.get_mut(&key)) {
            None => (ALL_MICE.to_owned(), &mut self.one_speed),
            Some(Some(mouse)) => (mouse.id.clone(), &mut mouse.desktop_speed),
            Some(None) => return,
        };
        let last = std::mem::replace(known, speed);
        let before = self.speeds_before.of(&model);
        if self.speeds_before.is_owed(&model) {
            let now = self.speeds_now(&model);
            (self.speeds_before).forget_if_theirs(&self.store, &model, &now);
        }
        let wanted = (self.speeds_before).heard(&self.store, &model, last, speed);
        if last != speed || before != self.speeds_before.of(&model) {
            self.changed();
        }
        if let Some(wanted) = wanted {
            self.speeds_before.is_ordered(&model, whose);
            self.orders.push(Order::DesktopSpeedBack(whose, wanted));
        }
    }

    pub fn is_speed_under_way(&self) -> bool {
        self.speeds_before.is_any_under_way()
    }

    /// Of all mice of this model that have one.
    fn speeds_now(&self, model: &str) -> Vec<f64> {
        let its = self.mice.values().filter(|m| m.id == model);
        match model {
            ALL_MICE => self.one_speed.into_iter().collect(),
            _ => its.filter_map(|m| m.desktop_speed).collect(),
        }
    }

    /// The desktop has carried out one `Order::DesktopSpeed` or `DesktopSpeedBack` for this mouse, or
    /// could not. It says afterwards what it has now.
    pub fn speed_order_is_done(&mut self, whose: Option<MouseKey>) {
        self.speeds_before.is_done(whose);
    }

    pub fn starts_with_system(&mut self, starts: Starts) {
        // Somebody has enabled it by hand, and that is a decision too.
        if starts == Ok(true) {
            let _ = self.start_is_decided();
        }
        let starts = Some(starts);
        if self.starts != starts {
            self.starts = starts;
            self.changed();
        }
    }

    /// Fails if that is forgotten when the service ends. The next time it tries again.
    fn start_is_decided(&mut self) -> Result<()> {
        if std::mem::take(&mut self.is_new) {
            self.changed();
        }
        self.store.start_is_decided()
    }

    /// What came of `Order::Launch`.
    pub fn launched(&mut self, program: String, result: std::result::Result<(), String>) {
        match result {
            Err(why) => self.not_started = Some((program, why)),
            // The same one works now.
            Ok(())
                if self
                    .not_started
                    .as_ref()
                    .is_some_and(|(p, _)| *p == program) =>
            {
                self.not_started = None;
            }
            Ok(()) => return,
        }
        self.changed();
    }
}

/// The keys that open the second actions: `KeysToHold` decides.
impl Core {
    /// After every change, because the settings, the profile, the mice and a pause all count.
    fn follow_keys(&mut self) {
        let parts = self.saved.settings.mice.values().flat_map(|m| m.values());
        // Those of mice that are not here have not been checked.
        let usable = |key: &u16| HoldKey::of(*key).is_some();
        let all: BTreeSet<_> = parts.filter_map(|p| p.hold_key).filter(usable).collect();
        let mut needed = BTreeSet::new();
        if !all.is_empty() && !self.is_paused {
            let (settings, profile) = (self.applied(), self.profile().id);
            let used = self.mice.values().filter(|m| m.is_running);
            let keys = used.filter_map(|m| settings.mouse_profile(&m.id, &profile).hold_key);
            needed = keys.filter(usable).collect();
        }
        let ask = (self.keys).follow(&self.store, &all, needed, self.is_paused);
        if let Some(ask) = ask {
            self.orders.push(Order::HoldKey(ask));
            let up = self.keys.let_go();
            self.keys_moved(up);
        }
    }

    pub fn key_said(&mut self, said: hold_key::Said) {
        let before = self.keys.state();
        let moved = self.keys.said(&self.store, said);
        self.keys_moved(moved);
        match self.keys.state() == before {
            true => self.follow_keys(),
            false => self.changed(),
        }
    }

    /// To every mouse: which of them has this key in its profile, its engine knows.
    fn keys_moved(&mut self, moved: Vec<(u16, bool)>) {
        for (code, down) in moved {
            for key in self.keys() {
                self.send(key, Command::HoldKey(code, down));
            }
        }
    }
}

/// Touchpads: `Touchpads` decides.
impl Core {
    fn with_touchpads<T>(&mut self, act: impl FnOnce(&mut Touchpads, &Store) -> T) -> T {
        let shown = |touchpads: &Touchpads| (touchpads.state(), touchpads.why_none());
        let before = shown(&self.touchpads);
        let result = act(&mut self.touchpads, &self.store);
        let asks = self.touchpads.take_asks().into_iter();
        self.orders.extend(asks.map(Order::Touchpad));
        if shown(&self.touchpads) != before {
            self.changed();
        }
        result
    }

    /// All that Linux has now.
    pub fn touchpads(&mut self, found: Vec<touchpad::Found>) {
        self.with_touchpads(|touchpads, _| touchpads.found(found));
    }

    pub fn touchpad_said(&mut self, said: touchpad::Said) {
        self.with_touchpads(|touchpads, store| touchpads.said(store, said));
    }

    pub fn set_touchpad(&mut self, key: TouchpadKey, wanted: TouchpadSettings) -> Result<()> {
        self.with_touchpads(|touchpads, store| touchpads.set(store, key, wanted))
    }

    /// The program and what it is told.
    pub fn touchpad_page(&self) -> Result<touchpad::Page> {
        let page = self.touchpads.page();
        page.ok_or_else(|| Error::Refused("There is no touchpad to open the settings of.".into()))
    }

    pub fn look_at_desktop(&mut self) {
        self.with_touchpads(|touchpads, _| touchpads.look());
        self.orders.push(Order::LookAtSpeeds);
    }
}

/// Clients. See `ratonera_ipc::Session` for what each has to do.
impl Core {
    pub fn connect(&mut self, listener: Listener) -> u32 {
        self.last_client += 1;
        self.clients.insert(self.last_client, Arc::new(listener));
        self.orders.push(Order::LookAtStart);
        self.last_client
    }

    pub fn leave(&mut self, client: u32) {
        self.clients.remove(&client);
        self.end_watching(client);
        self.drop_preview(|p| p.client == client);
        for key in self.keys() {
            let mouse = self.mice.get_mut(&key).expect("one of them");
            let listened = mouse.listening.as_ref().is_some_and(|l| l.client == client);
            if listened {
                self.stop_listening_silently(key);
            }
        }
    }

    pub fn stop(&mut self) {
        if !std::mem::replace(&mut self.is_stopped, true) {
            let clients = self.clients.keys();
            self.news.extend(clients.map(|c| (*c, Event::Stopped)));
            self.steps.note(&self.store);
            self.speeds_before.ends();
            self.orders.push(Order::Stop);
        }
    }

    pub fn is_stopped(&self) -> bool {
        self.is_stopped
    }

    fn mouse(&mut self, key: MouseKey) -> Result<&mut Known> {
        self.mice.get_mut(&key).ok_or(Error::NoSuchMouse)
    }

    /// Whoever changed the file by hand sees it as soon as somebody looks.
    fn read_again(&mut self) {
        if !self.store.is_changed(&self.saved) {
            return;
        }
        let before = self.configs();
        self.preview = None;
        let had_file = self.saved.has_file();
        self.saved = self.store.load();
        // Whoever deletes it wants everything as it was, as after `give_back_all`.
        if had_file && !self.saved.has_file() {
            // If it cannot be noted, those that are here get their speed all the same, and nobody
            // waits for an answer.
            let _ = self.speeds_before.owe_all(&self.store);
            let _ = self.put_speeds_back(self.with_speeds());
        }
        let mice: Vec<_> = self.mice.values().map(|m| m.mouse.clone()).collect();
        mice.iter().for_each(|mouse| self.check_file(mouse));
        self.follow(before, &BTreeSet::new());
        self.forget_old();
    }

    pub fn settings(&mut self) -> (Revision, Settings) {
        self.read_again();
        let settings = self.saved.settings.clone();
        (Revision::of(&settings), settings)
    }

    pub fn set_settings(&mut self, based_on: Revision, settings: Settings) -> Result<Revision> {
        let (now, old) = self.settings();
        if based_on != now {
            return Err(Error::Stale);
        }
        self.check(&settings)?;
        let before = self.configs();
        self.store.save(&mut self.saved, settings)?;
        self.saved_anew(&old, before);
        Ok(Revision::of(&self.saved.settings))
    }

    /// There are other settings than the `old` ones. `before` is from `configs`.
    fn saved_anew(&mut self, old: &Settings, before: Vec<(MouseKey, Option<Config>)>) {
        self.preview = None;
        let new = self.saved.settings.clone();
        let mut anyway = BTreeSet::new();
        for (key, _) in &before {
            let mouse = &self.mice[key];
            let is_other = self.config_in(&new, mouse) != self.config_in(old, mouse);
            let mouse = self.mice.get_mut(key).expect("one of them");
            if is_other {
                // It works by itself until it is told something.
                if mouse.stopped.is_some() || !mouse.is_running {
                    anyway.insert(*key);
                }
                mouse.begin_anew();
            }
        }
        anyway.retain(|key| self.config_in(&new, &self.mice[key]).is_some());
        self.follow(before, &anyway);
        self.forget_old();
    }

    pub fn all_settings(&mut self) -> AllSettings {
        let files = own_files::read_all(self.store.devices()).into_iter();
        AllSettings {
            settings: self.settings().1,
            own_files: files.filter_map(|f| f.spec.ok()).collect(),
        }
    }

    pub fn bring_in(&mut self, all: AllSettings) -> Result<String> {
        let checked = all.check();
        checked.map_err(|problems| Error::Refused(problems.to_string()))?;
        let old = self.all_settings();
        let kept = self.store.keep(&old)?;
        let mut before = self.configs();
        let files = self.store.replace_own_files(&all.own_files);
        let done = files.and_then(|files| {
            let saved = &mut self.saved;
            let saved = self.store.save_without(saved, all.settings, |_| true);
            saved.inspect_err(|_| files.take_back())
        });
        if let Err(e) = done {
            let _ = std::fs::remove_file(kept);
            return Err(e);
        }
        // One that has another file now is opened anew at the next look, with its new names.
        before.retain(|(key, _)| {
            let mouse = &self.mice[key].seen.mouse;
            let mut own = all.own_files.iter();
            let own = own.find(|file| file.matches.accepts(&mouse.id)).cloned();
            own.or_else(|| device::find(&mouse.id)) == mouse.spec
        });
        for (key, _) in &before {
            let mouse = self.mice[key].mouse.clone();
            self.check_file(&mouse);
        }
        self.saved_anew(&old.settings, before);
        self.orders.push(Order::Look);
        Ok(kept.display().to_string())
    }

    pub fn use_saved_dpi(&mut self, key: MouseKey) -> Result<()> {
        self.mouse(key)?;
        if self.config(&self.mice[&key]).is_some() {
            let mouse = self.mouse(key)?;
            mouse.begin_anew();
            let (id, profile) = (mouse.id.clone(), self.profile().id);
            // For a loop that begins now.
            self.steps.forget_one(&id, &profile, self.clock.now());
            // One that runs has these settings already, and goes back to their DPI.
            self.apply(key);
            self.changed();
        }
        Ok(())
    }

    fn check(&self, settings: &Settings) -> Result<()> {
        let mice = self.mice.values();
        let checked = settings.check_change(&self.saved.settings, mice.map(|m| &m.mouse));
        let Err(problems) = checked else {
            return Ok(());
        };
        let old = &self.saved.settings.mice;
        let is_silent = |m: &Known| !m.can_tell() && settings.mice.get(&m.id) != old.get(&m.id);
        if self.mice.values().any(is_silent) {
            return refused(
                "This mouse has not answered yet, so nobody knows what it can do. Move it to wake \
                 it up, and try again.",
            );
        }
        Err(Error::Refused(problems.to_string()))
    }

    pub fn give_back(&mut self, key: MouseKey) -> Result<Revision> {
        let id = self.mouse(key)?.id.clone();
        let mut settings = self.settings().1;
        let number = number(&self.mice[&key].mouse);
        let had = settings.mice.remove(&id).is_some() || self.saved.mice.contains_key(&id);
        // From before it had a file. The next start would take it for this one.
        let had_more = settings.mice.remove(&number).is_some();
        self.hand_back(settings, had || had_more, Some(&id))
    }

    pub fn give_back_all(&mut self) -> Result<Revision> {
        let mut settings = self.settings().1;
        let had = !settings.mice.is_empty() || !self.saved.mice.is_empty();
        settings.mice.clear();
        self.hand_back(settings, had, None)
    }

    /// `settings` are those without the mice of this model; `None`: without any.
    fn hand_back(
        &mut self,
        settings: Settings,
        is_change: bool,
        id: Option<&str>,
    ) -> Result<Revision> {
        let is_it = |m: &Known| id.is_none_or(|id| m.id == *id);
        for key in self.keys() {
            if is_it(&self.mice[&key]) {
                self.stop_listening(key);
            }
        }
        let before = self.configs();
        let ids = self.mice.values().filter(|m| is_it(m));
        let ids: BTreeSet<_> = ids.map(|m| m.id.clone()).collect();
        // By these settings they would be used again at once, or when they come. Never the names that
        // the settings have: those can be from a stranger. One that is there may still tell us that it
        // has such a button.
        let mut used = BTreeSet::new();
        if settings.profiles.len() > 1 {
            used.clone_from(&ids);
            if id.is_none() {
                let own = self.own_files.iter().filter_map(|f| f.spec.as_ref().ok());
                let all = device::builtin().iter().chain(own);
                let all = all.filter(|file| file.has(device::Factory::NextProfile));
                used.extend(all.map(|file| file.id.clone()));
            }
        }
        if is_change {
            let is_gone = |model: &str| id.is_none_or(|id| id == model);
            let saved = &mut self.saved;
            self.store.save_without(saved, settings, is_gone)?;
        }
        self.preview = None;
        // From here on the mouse is given back. What fails is said, and stops nothing.
        let mut done = Ok(());
        for model in used {
            done = done.and(self.store.note_given_back(&model));
            self.given_back.insert(model);
        }
        let is_its = |model: &str, _: &ProfileId, _: &LastStep| id.is_none_or(|id| id == model);
        self.forget_steps(self.steps.those(is_its));
        if id.is_none() {
            done = done.and(self.store.forget_with_keys(None));
            done = done.and(self.speeds_before.owe_all(&self.store));
        } else {
            let numbers = self.mice.values().filter(|m| is_it(m)).map(Known::number);
            for number in numbers.collect::<BTreeSet<_>>() {
                done = done.and(self.store.forget_with_keys(Some(&number)));
            }
        }
        let is_for_all = self.speeds_before.keeper().is_for_all();
        let speeds = match id {
            None => self.with_speeds(),
            // The one of all mice was not changed for a mouse whose page does not have it.
            Some(id) if is_for_all => {
                let mut its = self.mice.values().filter(|m| m.id == id);
                let is_its = its.any(|m| self.offered_speed(m).is_some());
                BTreeSet::from_iter(is_its.then(|| ALL_MICE.to_owned()))
            }
            Some(_) => ids,
        };
        done = done.and(self.put_speeds_back(speeds));
        for key in self.keys() {
            let mouse = self.mice.get_mut(&key).expect("one of them");
            if is_it(mouse) {
                mouse.begin_anew();
            }
            if is_it(mouse) && mouse.seen.link == Link::AsksFirst && mouse.is_running {
                self.orders.push(Order::End(key));
                self.mouse(key)?.is_running = false;
                self.mouse(key)?.status = Status::default();
            }
        }
        self.follow(before, &BTreeSet::new());
        self.forget_old();
        done.map(|()| Revision::of(&self.saved.settings))
    }

    /// The orders go out also if this fails, see `SpeedsBefore::owe`.
    fn put_speeds_back(&mut self, models: BTreeSet<String>) -> Result<()> {
        let mut done = Ok(());
        for model in models {
            let now = self.speeds_now(&model);
            (self.speeds_before).forget_if_theirs(&self.store, &model, &now);
            let Some(before) = self.speeds_before.of(&model).map(|before| before.speed) else {
                continue;
            };
            done = done.and(self.speeds_before.owe(&self.store, &model));
            let one = (model == ALL_MICE).then_some((None, &mut self.one_speed));
            let its = self.mice.iter_mut().filter(|(_, m)| m.id == model);
            let its = its.map(|(key, m)| (Some(*key), &mut m.desktop_speed));
            for (whose, now) in one.into_iter().chain(its) {
                if let Some(now) = now {
                    *now = before;
                    self.speeds_before.is_ordered(&model, whose);
                    self.orders.push(Order::DesktopSpeedBack(whose, before));
                }
            }
        }
        done
    }

    /// All that can have a speed on this desktop now: the models that are there, or `ALL_MICE`, which
    /// needs none.
    fn with_speeds(&self) -> BTreeSet<String> {
        match self.speeds_before.keeper().is_for_all() {
            true => [ALL_MICE.to_owned()].into(),
            false => self.mice.values().map(|m| m.id.clone()).collect(),
        }
    }

    /// What the page of this mouse has. One that is for all mice is not there, where the mouse has a DPI
    /// or has not said yet whether it does: nobody would look for it there.
    fn offered_speed(&self, mouse: &Known) -> Option<f64> {
        let has_no_dpi = mouse.can_tell() && mouse.mouse.capabilities.dpi.is_none();
        match self.speeds_before.keeper().is_for_all() {
            true => self.one_speed.filter(|_| has_no_dpi),
            false => mouse.desktop_speed,
        }
    }

    pub fn set_desktop_speed(&mut self, key: MouseKey, speed: i8) -> Result<()> {
        let mouse = self.mice.get(&key).ok_or(Error::NoSuchMouse)?;
        if !DESKTOP_SPEED.contains(&speed) {
            return refused("There is no such speed.");
        }
        let Some(now) = self.offered_speed(mouse) else {
            return refused("This desktop does not let Ratonera change the speed of this mouse.");
        };
        let is_for_all = self.speeds_before.keeper().is_for_all();
        let model = if is_for_all { ALL_MICE } else { &mouse.id }.to_owned();
        let all = self.speeds_now(&model);
        (self.speeds_before).forget_if_theirs(&self.store, &model, &all);
        // The page shows a step, and whoever goes back to that of before wants exactly what it was.
        let before = self.speeds_before.of(&model).map(|before| before.speed);
        let before = before.filter(|before| steps(*before) == speed);
        let speed = before.unwrap_or(f64::from(speed) / 10.0);
        (self.speeds_before).about_to_change(&self.store, &model, now, speed)?;
        let whose = (!is_for_all).then_some(key);
        match whose {
            None => self.one_speed = Some(speed),
            Some(key) => self.mouse(key)?.desktop_speed = Some(speed),
        }
        self.speeds_before.is_ordered(&model, whose);
        self.orders.push(match before {
            Some(before) => Order::DesktopSpeedBack(whose, before),
            None => Order::DesktopSpeed(whose, speed),
        });
        self.changed();
        Ok(())
    }

    pub fn preview(&mut self, client: u32, settings: Settings) -> Result<()> {
        if self.preview.as_ref().is_some_and(|p| p.client != client) {
            return Err(Error::Busy);
        }
        if self.is_paused {
            return refused("Ratonera is paused.");
        }
        self.check(&settings)?;
        // The window repeats it while a hand is on a control.
        let is_repeated = self.applied() == &settings;
        let before = self.configs();
        self.preview = Some(Preview {
            client,
            settings,
            until: self.clock.now() + PREVIEW,
        });
        if !is_repeated {
            self.follow(before, &BTreeSet::new());
        }
        Ok(())
    }

    pub fn end_preview(&mut self, client: u32) {
        self.drop_preview(|p| p.client == client);
    }

    fn is_watched(&self, key: MouseKey) -> bool {
        self.watchers(key).next().is_some()
    }

    fn watchers(&self, key: MouseKey) -> impl Iterator<Item = u32> {
        let watching = self.watching.iter();
        watching
            .filter(move |(_, watched)| **watched == key)
            .map(|(client, _)| *client)
    }

    pub fn watch(&mut self, client: u32, key: MouseKey) -> Result<()> {
        self.mouse(key)?;
        if self.watching.get(&client) == Some(&key) {
            return Ok(());
        }
        self.end_watching(client);
        // Whoever looks for the left button watches already.
        let is_first = !self.is_watched(key) && !self.mice[&key].finds_left();
        self.watching.insert(client, key);
        if is_first {
            self.send(key, Command::Watch(true));
        }
        Ok(())
    }

    pub fn end_watching(&mut self, client: u32) {
        if let Some(key) = self.watching.remove(&client)
            && !self.is_watched(key)
            && !self.mice[&key].finds_left()
        {
            self.send(key, Command::Watch(false));
        }
    }

    pub fn listen(&mut self, client: u32, key: MouseKey) -> Result<()> {
        let until = self.clock.now() + LISTENING;
        let mouse = self.may_listen(client, key)?;
        if self.config(mouse).is_none() || mouse.is_searched() {
            return refused("Ratonera does not hold the buttons of this mouse right now.");
        }
        let begins = mouse.listening.is_none();
        let to = To::Record;
        self.mouse(key)?.listening = Some(Listening { client, until, to });
        if begins {
            self.send(key, Command::Listen(true));
        }
        Ok(())
    }

    /// If it answers now, and to nobody else.
    fn may_listen(&self, client: u32, key: MouseKey) -> Result<&Known> {
        let mouse = self.mice.get(&key).ok_or(Error::NoSuchMouse)?;
        if mouse.listening.as_ref().is_some_and(|l| l.client != client) {
            return Err(Error::Busy);
        }
        let is_there = self.link(mouse) == Link::Connected && mouse.is_running;
        if !is_there || !self.rest.is_empty() || self.locked {
            return refused("The mouse does not answer right now.");
        }
        Ok(mouse)
    }

    pub fn find_buttons(&mut self, client: u32, key: MouseKey) -> Result<()> {
        self.may_be_described(key)?;
        let mouse = self.may_listen(client, key)?;
        if self.is_paused {
            return refused("Ratonera is paused.");
        }
        if mouse.mouse.capabilities.buttons.is_none() {
            return refused("The buttons of this mouse cannot be changed yet.");
        }
        self.stop_listening_silently(key);
        let until = self.clock.now() + LISTENING;
        let to = To::FindLeft { is_down: false };
        self.mouse(key)?.listening = Some(Listening { client, until, to });
        self.apply(key);
        self.send(key, Command::FindLeft);
        Ok(())
    }

    pub fn end_listening(&mut self, client: u32, key: MouseKey) -> Result<()> {
        let listening = &self.mouse(key)?.listening;
        if listening.as_ref().is_some_and(|l| l.client == client) {
            self.stop_listening_silently(key);
        }
        Ok(())
    }

    pub fn choose_profile(&mut self, profile: Option<&ProfileId>) -> Result<()> {
        if profile.is_some_and(|id| self.saved.settings.profile(id).is_none()) {
            return refused("There is no such profile.");
        }
        self.by_hand = profile.cloned();
        // A button may have chosen another one just now.
        self.mice.values_mut().for_each(|m| m.told = None);
        self.tell_profiles();
        self.changed();
        Ok(())
    }

    /// On all mice.
    pub fn stop_macros(&mut self) {
        for key in self.keys() {
            self.send(key, Command::StopMacros);
        }
    }

    /// The latest first.
    pub fn recent(&self) -> Vec<Program> {
        self.recent.clone()
    }

    /// Before somebody uses the switch.
    pub fn can_start_with_system(&self) -> Result<()> {
        match &self.starts {
            None => refused("Ratonera cannot start when the computer turns on here."),
            Some(Err(by_hand)) => refused(&by_hand.why),
            Some(Ok(_)) => Ok(()),
        }
    }

    /// What came of it.
    pub fn switched_start(&mut self, wanted: bool, now: Starts) -> Result<()> {
        let is_done = now == Ok(wanted);
        self.starts_with_system(now);
        self.can_start_with_system()?;
        if !is_done {
            let why = "The system took the change and did not keep it.";
            return Err(Error::Failed(why.into()));
        }
        let noted = self.start_is_decided();
        // Forgotten, it is switched on once more: what it is already.
        if wanted { Ok(()) } else { noted }
    }

    pub fn fix(&mut self, fix: Fix) -> Result<()> {
        let mut done = Ok(());
        match fix {
            Fix::GivePermission => {
                return refused("This needs your password, which the service cannot ask for.");
            }
            Fix::Reconnect(key) => {
                self.stop_listening(key);
                let rests = !self.rest.is_empty();
                let mouse = self.mouse(key)?;
                mouse.begin_anew();
                if mouse.is_running && !rests {
                    self.send(key, Command::Rest(true));
                    self.send(key, Command::Rest(false));
                } else {
                    self.start(key);
                }
            }
            Fix::UseWithKeys(key) => {
                let mouse = self.mouse(key)?;
                let asks = mouse.seen.link == Link::AsksFirst || mouse.seen.is_left_out;
                if asks && !mouse.is_running {
                    let number = mouse.number();
                    self.store.use_with_keys(&number)?;
                    for key in self.keys() {
                        if self.mice[&key].number() == number {
                            self.mouse(key)?.failures = 0;
                            self.apply(key);
                        }
                    }
                }
            }
            Fix::Close => self.not_started = None,
            Fix::AskForKey => self.keys.ask_again(&self.store),
            Fix::TouchpadOn(key) => {
                return self.with_touchpads(|touchpads, _| touchpads.switch_on(key));
            }
            // `host` opens it, because the client waits for what comes of it.
            Fix::TouchpadSettings => return self.touchpad_page().map(drop),
            Fix::LookAgain => {
                self.look_at_desktop();
                self.orders.push(Order::LookAtStart);
                self.read_again();
                let mut owed = self.with_speeds();
                owed.retain(|model| self.speeds_before.is_owed(model));
                done = done.and(self.put_speeds_back(owed));
                self.look = Look::Asked;
                self.orders.push(Order::Look);
                for key in self.keys() {
                    if !self.mice[&key].is_running {
                        self.mouse(key)?.failures = 0;
                        self.start(key);
                    }
                }
            }
        }
        self.changed();
        done
    }
}

/// What it is called in the settings without any device file.
fn number(mouse: &Mouse) -> String {
    let without = Mouse {
        spec: None,
        ..mouse.clone()
    };
    without.model()
}

impl Known {
    fn battery(&self) -> Option<Battery> {
        self.status.battery.or(self.battery)
    }

    fn number(&self) -> String {
        number(&self.seen.mouse)
    }

    /// Somebody looks for its buttons.
    fn is_searched(&self) -> bool {
        self.listening.as_ref().is_some_and(|l| l.to != To::Record)
    }

    fn finds_left(&self) -> bool {
        let to = self.listening.as_ref().map(|l| l.to);
        matches!(to, Some(To::FindLeft { .. }))
    }

    /// What nobody can know without a loop.
    fn forget_status(&mut self) {
        self.status = Status {
            battery: self.status.battery,
            own_dpi: self.status.own_dpi.take(),
            ..Status::default()
        };
    }

    /// We know what it can do: it needs no asking, or somebody could ask it.
    fn can_tell(&self) -> bool {
        self.mouse.capabilities.buttons.is_some() || self.mouse != self.seen.mouse
    }

    /// Whatever went wrong before, it is tried once more.
    fn begin_anew(&mut self) {
        self.stopped = None;
        self.problems.clear();
        self.failures = 0;
    }

    fn begins_by_itself(&mut self, now: Time) {
        self.own_step = None;
        self.by_itself = now;
    }

    fn problem(&mut self, what: String) {
        self.problems.retain(|p| *p != what);
        self.problems.insert(0, what);
        self.problems.truncate(PROBLEMS);
    }
}
