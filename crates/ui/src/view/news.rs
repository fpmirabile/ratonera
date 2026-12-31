//! What goes to the service and what comes back. Whatever is shown comes from here; only a change
//! that is on its way is shown before the service has confirmed it.
use super::describe::description_of;
use super::devices::charge;
use super::memory::Thing;
use super::one_file::{Came, Way};
use super::sets::Placing;
use super::touchpad::Touched;
use super::{Panel, Place, View};
use ratonera_ipc::{
    Error, Fix, Link, MouseState, Program, Result, Revision, SharedMouse, State, TouchpadSettings,
    Why,
};
use ratonera_model::ipc::{MouseKey, TouchpadKey};
use ratonera_model::{AllSettings, ButtonEvent, MouseId, Settings};

/// For the service. Each gets one `News::Answer`, except as noted.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    /// Answered with `News::Now`.
    Look,
    /// Answered with `News::Programs`.
    Programs,
    /// Answered with `News::Apps`.
    Apps,
    Save {
        based_on: Revision,
        settings: Settings,
    },
    /// A button of this mouse had moved the speed away from what is saved.
    UseSavedDpi(MouseKey),
    /// The speed of the desktop, the profile chosen by hand, starting with the system, or what the
    /// person says about a mouse.
    Aside(Thing),
    /// After everything of this mouse, or of all of them, is out of the settings: the speed exactly
    /// as the desktop had it, which `Thing::Speed` cannot say. All: also those not connected.
    GiveBack(Option<MouseKey>),
    /// The presses on this mouse, which go on doing their work.
    Watch(Option<MouseKey>),
    /// The buttons of the mouse tell the window that they are pressed, and do nothing else.
    Listen(MouseKey, bool),
    /// The same to find out which buttons there are, the left one first. `Listen(_, false)` ends it.
    Find(MouseKey),
    /// Settings to look at without saving them; `None` for the saved ones again.
    Try(Option<Box<Settings>>),
    StopMacros,
    /// The device file of a mouse that was added. Answered with `News::Shared`.
    Share(MouseKey),
    /// Into this folder. Answered with `News::SharedSaved`.
    SaveShared(SharedMouse, String),
    /// To save all settings, or to read those of such a file: this one, or one that the person
    /// chooses in a window of the desktop. Answered with `News::OneFile`.
    OneFile(Way, Option<String>),
    /// All of them in the place of what there is. When it is done, `News::Replaced` comes first.
    BringIn(Box<AllSettings>),
    /// After `ratonera pause`.
    Resume,
    /// Answered with `News::Logs`.
    Logs,
    /// These settings and no others.
    SetTouchpad(TouchpadKey, TouchpadSettings),
    /// What the person has changed in the desktop comes as `News::Now`.
    LookAtDesktop,
    /// `Fix::GivePermission` is answered with `News::Permission`.
    Repair(Repair),
}

/// What a button that solves a problem does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Repair {
    Fix(Fix),
    StartService,
    RestartService,
    /// No problem, but the person asks for it in the same way.
    StopService,
}

/// Why something is not repaired.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Failure {
    pub why: String,
    /// What does the same in a terminal; empty for nothing.
    pub command: String,
}

impl From<Error> for Failure {
    fn from(e: Error) -> Self {
        Self {
            why: e.to_string(),
            ..Self::default()
        }
    }
}

/// Everything the service knows, read at once.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Truth {
    pub state: State,
    pub settings: Settings,
    pub revision: Revision,
}

/// A program that a button can open.
#[derive(Debug, Clone, PartialEq)]
pub struct App {
    pub name: String,
    pub program: String,
    pub args: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum News {
    Now(Result<Truth>),
    Answer {
        to: Request,
        result: Result<()>,
        /// After it. `None` if it cannot have changed.
        now: Option<Result<Truth>>,
    },
    /// What came of asking the person for the permission, and what the service says then.
    Permission(Result<(), Failure>, Result<Truth>),
    Programs(Vec<Program>),
    Apps(Vec<App>),
    /// A button of the mouse that is watched. It has done its work.
    Pressed(ButtonEvent),
    /// While we listen.
    Heard(ButtonEvent),
    ListeningEnded,
    /// With the folder for downloads.
    Shared(MouseKey, Result<(SharedMouse, String)>),
    /// The file, or why there is none.
    SharedSaved(std::result::Result<String, String>),
    OneFile(Way, std::result::Result<Came, String>),
    /// The newest lines of the service, or why there are none.
    Logs(std::result::Result<String, String>),
    /// What was there until the service had these, and the file where it is kept.
    Replaced {
        old: Box<AllSettings>,
        new: Box<AllSettings>,
        file: String,
    },
}

const STARTS_NOW: &str =
    "Ratonera starts when the computer turns on. You can change that in Settings.";

/// Whether the service can be reached.
#[derive(Debug, Clone, PartialEq, Default)]
pub(super) enum Service {
    /// Nobody has answered yet.
    #[default]
    Asked,
    /// It did not run when the window opened. Nobody can have stopped it on purpose since then, so
    /// it is started without a click.
    Starting,
    Running,
    Down(Error),
}

/// `what` is what it is about, if that is not on the page.
pub(super) fn not_changed(what: Option<&str>, why: &str) -> String {
    match what {
        None => format!("Not changed: {why}"),
        Some(what) => format!("{what} not changed: {why}"),
    }
}

/// A value that is not confirmed yet.
pub(super) struct Wanted {
    pub(super) thing: Thing,
    is_sent: bool,
    /// The service has it, but looks at the mouse a moment later. Until then its last word is from
    /// before.
    is_taken: bool,
    /// So many answers come first: to older requests about the same thing. The service answers in
    /// order, and two of them can ask for the same value.
    older: usize,
}

/// What came of the document that was sent.
struct Saved {
    sent: Settings,
    result: Result<()>,
    /// All of it came from a file. What does not fit a mouse was left out then.
    is_from_file: bool,
}

/// Starting with the computer, which the window turns on by itself the first time ever.
#[derive(Clone, Copy, PartialEq, Default)]
pub(super) enum FirstStart {
    #[default]
    Undecided,
    /// By the window and not by the person, and the service has not answered yet.
    Asked,
    Decided,
}

impl FirstStart {
    /// The service has answered, or never will. Returns whether anybody waited for it.
    fn end(&mut self) -> bool {
        let was_asked = *self == FirstStart::Asked;
        if was_asked {
            *self = FirstStart::Decided;
        }
        was_asked
    }
}

impl View {
    /// For the service, each one once.
    pub fn take_requests(&mut self) -> Vec<Request> {
        self.leave_lost_set();
        self.leave_lost_panel();
        if self.service == Service::Running {
            self.save();
            self.watch_buttons();
        }
        // It would not hear of a change that comes after it.
        if self.stops && !self.is_saving() {
            self.stops = false;
            self.repair(Repair::StopService);
        }
        if self.shares && !self.is_saving() {
            self.shares = false;
            self.requests.extend(self.shown.map(Request::Share));
        }
        std::mem::take(&mut self.requests)
    }

    /// `now_ms` as for `View::key`.
    pub fn hear(&mut self, news: News, now_ms: u64) {
        match news {
            News::Now(now) => self.look(now, None),
            News::Answer { to, result, now } => {
                let saved = self.answered(to, result);
                if let Some(now) = now {
                    self.look(now, saved);
                }
            }
            News::Permission(result, now) => {
                self.tried(Repair::Fix(Fix::GivePermission), result);
                self.look(now, None);
            }
            News::Programs(programs) => self.programs = programs,
            News::Apps(apps) => self.apps = apps,
            News::Pressed(event) => self.pressed(event),
            News::Heard(event) => self.heard(&event, now_ms),
            News::ListeningEnded => {
                self.presses.ended();
                self.finds_no_more();
            }
            News::Shared(of, result) => self.shared(of, result),
            News::SharedSaved(saved) => self.shared_is_saved(saved),
            News::OneFile(way, came) => self.file_came(way, came),
            News::Logs(logs) => self.logs = Some(logs),
            News::Replaced { old, new, file } => self.replaced(&old, &new, file),
        }
        if !self.is_waiting() {
            self.is_slow = false;
        }
        // Nothing is claimed before it is so.
        if !self.is_saving() && self.service == Service::Running {
            self.all_is_saved();
        }
    }

    /// Something was asked, and what is shown depends on the answer.
    pub fn is_waiting(&self) -> bool {
        let is_opening = matches!(self.service, Service::Asked | Service::Starting);
        self.is_saving() || self.repairs.is_waiting() || is_opening
    }

    /// The answer takes so long that a person would wonder.
    pub fn is_late(&mut self) {
        self.is_slow = self.is_waiting();
        if self.is_slow && self.waits_for_password() {
            self.hide_toast();
        }
    }

    pub(super) fn waits_for_password(&self) -> bool {
        let permission = Repair::Fix(Fix::GivePermission);
        self.repairs.waits_for(permission) && !self.is_saving()
    }

    pub fn is_known_late(&self) -> bool {
        self.is_slow
    }

    /// Whether a change is not confirmed yet, so that the window may not close.
    pub fn is_saving(&self) -> bool {
        let document = &self.document;
        // In doubt it waits for the service, which may never come back.
        let is_unsaved = document.is_unsaved() && !document.in_doubt;
        is_unsaved
            || document.sent.is_some()
            || document.brings_in.is_some()
            || !self.wanted.iter().all(|w| w.is_taken)
            || self.goes_back.is_some()
            || self.touched.values().any(Touched::is_unsettled)
    }

    // Every change

    /// Every change goes through here. It is shown at once and sent; the service checks it, and only
    /// when it has it a screen reader hears `said`. Returns whether it changes anything.
    pub(super) fn change(&mut self, said: String, wanted: Vec<Thing>) -> bool {
        let change = |after: Thing| {
            let before = self.shown_now(&after)?;
            (before != after).then_some([before, after])
        };
        let changes: Vec<_> = wanted.into_iter().filter_map(change).collect();
        if changes.is_empty() {
            return false;
        }
        let after: Vec<Thing> = changes.iter().map(|[_, after]| after.clone()).collect();
        self.history.add(changes);
        after.into_iter().for_each(|thing| self.want(thing));
        // What was said before may be old by now.
        self.hide_toast();
        self.announce_when_saved(said);
        true
    }

    /// The same for the document.
    pub(super) fn change_settings(
        &mut self,
        said: String,
        edit: impl FnOnce(&mut Settings),
    ) -> bool {
        let mut next = self.document.shown.clone();
        edit(&mut next);
        self.change(said, vec![Thing::Settings(next)])
    }

    /// The value of the same thing, with the changes that are on their way. `None`: it is not
    /// offered here.
    pub(super) fn shown_now(&self, like: &Thing) -> Option<Thing> {
        let wanted = self.wanted.iter().find(|w| w.thing.is_same(like));
        if let Some(wanted) = wanted {
            return Some(wanted.thing.clone());
        }
        match like {
            Thing::Settings(_) | Thing::All(_) => {
                Some(Thing::Settings(self.document.shown.clone()))
            }
            Thing::Touchpad(key, ..) => Some(self.touched.get(key)?.thing(*key)),
            Thing::Speed(..)
            | Thing::Profile(_)
            | Thing::StartWithSystem(_)
            | Thing::Description(..) => self.asides().into_iter().find(|thing| thing.is_same(like)),
        }
    }

    /// As the service has them.
    fn asides(&self) -> Vec<Thing> {
        let state = &self.state;
        let speeds = state.mice.iter();
        let speeds = speeds.filter_map(|m| Some(Thing::Speed(m.key, m.speed.desktop?)));
        let descriptions = state.mice.iter();
        let descriptions = descriptions.map(|m| Thing::Description(m.key, description_of(m)));
        let by_hand = (state.profile.why == Why::ByHand).then(|| state.profile.id.clone());
        let start = state.starts_with_system.map(Thing::StartWithSystem);
        speeds
            .chain([Thing::Profile(by_hand)])
            .chain(start)
            .chain(descriptions)
            .collect()
    }

    pub(super) fn want(&mut self, thing: Thing) {
        match thing {
            Thing::Settings(settings) => self.document.shown = settings,
            Thing::All(all) => {
                self.document.shown = all.settings.clone();
                self.document.brings_in = Some(all);
            }
            Thing::Touchpad(key, wanted, before_mac) => {
                if let Some(touched) = self.touched.get_mut(&key) {
                    touched.want(wanted, before_mac);
                }
            }
            thing => {
                let old = self.wanted.extract_if(.., |w| w.thing.is_same(&thing));
                let older = old.map(|w| w.older + usize::from(w.is_sent && !w.is_taken));
                let older = older.sum();
                self.wanted.push(Wanted {
                    thing,
                    is_sent: false,
                    is_taken: false,
                    older,
                });
            }
        }
    }

    /// Not of something that is not in sight.
    fn has_history(&self) -> bool {
        self.describing().is_none() && self.service == Service::Running
    }

    pub fn can_undo(&self) -> bool {
        self.has_history() && self.history.can_undo()
    }

    pub fn undo(&mut self) {
        if self.has_history()
            && let Some(before) = self.history.undo()
        {
            before.into_iter().for_each(|thing| self.want(thing));
            self.announce_when_saved("Undone".into());
        }
    }

    pub fn redo(&mut self) {
        if self.has_history()
            && let Some(after) = self.history.redo()
        {
            after.into_iter().for_each(|thing| self.want(thing));
            self.announce_when_saved("Redone".into());
        }
    }

    /// The person asked for it and it did not happen. What was asked for with it is no longer true
    /// either.
    pub(super) fn fail(&mut self, why: String) {
        self.words.announce_nothing_more();
        self.tell(why);
    }

    // To the service

    /// The document one at a time: each is based on what came of the one before, and clicks that are
    /// faster than the service travel together.
    fn save(&mut self) {
        self.save_touchpads();
        let document = &mut self.document;
        if document.sent.is_none()
            && !document.in_doubt
            && let Some(all) = document.brings_in.take()
        {
            // As if the document was saved, because it is.
            document.sent = Some(all.settings.clone());
            self.requests.push(Request::BringIn(all));
        }
        if document.sent.is_none() && document.is_unsaved() && !document.in_doubt {
            document.sent = Some(document.shown.clone());
            self.requests.push(Request::Save {
                based_on: document.revision,
                settings: document.shown.clone(),
            });
        }
        let is_saved = document.sent.is_none() && !document.is_unsaved();
        for wanted in self.wanted.iter_mut().filter(|w| !w.is_sent) {
            // The profile may be a new one.
            if is_saved || !matches!(wanted.thing, Thing::Profile(_)) {
                wanted.is_sent = true;
                self.requests.push(Request::Aside(wanted.thing.clone()));
            }
        }
        if !self.is_saving() {
            for mouse in std::mem::take(&mut self.gives_back) {
                let mice = &self.document.shown.mice;
                let is_out = match mouse {
                    None => mice.is_empty(),
                    Some(key) => { self.state.mice.iter().find(|m| m.key == key) }
                        .is_some_and(|m| !mice.contains_key(&m.mouse.model())),
                };
                // Unless Ctrl+Z was faster.
                if is_out {
                    self.requests.push(Request::GiveBack(mouse));
                }
            }
        }
    }

    // From the service

    /// The one that an answer about this thing is for, unless another has replaced it.
    fn answered_one(&mut self, thing: &Thing) -> Option<usize> {
        let place = self.wanted.iter().position(|w| w.thing.is_same(thing))?;
        let wanted = &mut self.wanted[place];
        if wanted.older > 0 {
            wanted.older -= 1;
            return None;
        }
        wanted.is_sent.then_some(place)
    }

    /// Returns what came of the document that was sent, if it was that.
    fn answered(&mut self, to: Request, result: Result<()>) -> Option<Saved> {
        match to {
            Request::Save { .. } | Request::BringIn(_) => {
                self.tried_is_over(result.is_ok());
                return Some(Saved {
                    sent: self.document.sent.take()?,
                    result,
                    is_from_file: matches!(to, Request::BringIn(_)),
                });
            }
            Request::Aside(ref thing @ Thing::Description(key, _)) if result.is_ok() => {
                if let Some(place) = self.answered_one(thing) {
                    self.wanted[place].is_taken = true;
                }
                let mice = &self.state.mice;
                let id = mice.iter().find(|m| m.key == key).map(|m| m.mouse.id);
                self.described.take_if(|(of, _)| Some(*of) == id);
            }
            Request::Aside(thing) => {
                if let Some(place) = self.answered_one(&thing) {
                    self.wanted.remove(place);
                }
                let is_start = matches!(thing, Thing::StartWithSystem(_));
                let is_own = is_start && self.first_start.end();
                match result {
                    // Nobody has asked for it, and it cannot be seen here.
                    Ok(()) if is_own && self.state.starts_with_system == Some(false) => {
                        self.tell(STARTS_NOW);
                    }
                    Ok(()) => {}
                    Err(_) if is_own => {}
                    Err(e) => self.fail(e.to_string()),
                }
            }
            Request::UseSavedDpi(_) => {
                self.goes_back = None;
                if let Err(e) = result {
                    self.fail(not_changed(None, &e.to_string()));
                }
            }
            Request::Repair(repair) => self.tried(repair, result.map_err(Failure::from)),
            Request::Listen(_, true) if result.is_err() => self.presses.refused(),
            Request::Find(_) => {
                if let Err(e) = result {
                    self.presses.search_refused();
                    self.finds_no_more();
                    self.tell(e.to_string());
                }
            }
            Request::Try(Some(_)) => self.tried_lights(result),
            Request::StopMacros | Request::Resume | Request::GiveBack(_) => {
                if let Err(e) = result {
                    self.fail(e.to_string());
                }
            }
            Request::SetTouchpad(key, wanted) => self.touchpad_answered(key, wanted, result),
            // The page goes on with what it has, and a preview ends by itself.
            _ => {}
        }
        None
    }

    fn look(&mut self, now: Result<Truth>, saved: Option<Saved>) {
        let truth = match now {
            Ok(truth) => truth,
            Err(e) => return self.lost(e, saved.is_some()),
        };
        if self.service != Service::Running {
            self.service = Service::Running;
            self.repairs.forget_failure();
        }
        let profile = self.profile_id();
        let shown = self.mouse().filter(|_| self.place == Place::Mouse);
        let before = shown.map(|m| (m.mouse.id, m.link, self.title()));
        let old = std::mem::replace(&mut self.state, truth.state);
        let wrong = self.hear_settings(truth.settings, truth.revision, saved);
        self.hear_descriptions();
        let mice = self.state.mice.iter().map(|m| (m.key, m.mouse.id));
        self.history.hear_numbers(&mice.collect::<Vec<_>>());
        self.hear_asides();
        self.hear_touchpads(&old.touchpads);
        if let Some(why) = wrong {
            self.fail(why);
        }
        self.start_with_system_at_first();
        self.pick();
        self.leave_lost_field();
        self.ask_for_programs();
        if self.is_trying() && self.profile_id() != profile {
            // The lights under the hand are those of the other one.
            self.stop_trying();
        }
        self.tell_what_happened(before);
        self.tell_what_is_low(&old.mice);
        self.tell_what_is_new();
    }

    /// Once, when it becomes so.
    fn tell_what_is_low(&mut self, before: &[MouseState]) {
        let is_low = |m: &MouseState| charge(m).is_some_and(|c| c.is_low);
        let was_fine = |m: &&MouseState| {
            let was = before.iter().find(|o| o.key == m.key);
            was.is_some_and(|was| !is_low(was))
        };
        let low = self.state.mice.iter().filter(was_fine).find(|m| is_low(m));
        if let Some(low) = low {
            self.announce(format!("{}: Battery low", super::short(&low.mouse.name)));
        }
    }

    /// Returns what the person has to know.
    fn hear_settings(
        &mut self,
        truth: Settings,
        revision: Revision,
        saved: Option<Saved>,
    ) -> Option<String> {
        let document = &mut self.document;
        let wrong = match saved {
            Some(Saved {
                sent,
                result,
                is_from_file,
            }) => {
                // An error may come too late to be true, but not if nothing was different.
                if truth == sent && (result.is_ok() || truth != document.truth) {
                    document.confirm(truth, revision);
                    return None;
                }
                match result {
                    Err(e) => Some(not_changed(None, &e.to_string())),
                    // Its page says what was left out.
                    Ok(()) if is_from_file => {
                        self.history.now_is(&truth);
                        None
                    }
                    Ok(()) => Some(Error::Stale.to_string()),
                }
            }
            // It may be from before the change that is on its way.
            None if document.sent.is_some() => return None,
            None if document.in_doubt => {
                (truth != document.shown).then(|| not_changed(None, "the service did not answer"))
            }
            None if truth == document.truth => {
                document.revision = revision;
                document.is_known = true;
                return None;
            }
            // The page shows it.
            None if !document.is_unsaved() => {
                if document.is_known {
                    self.words.announce(Error::Stale.to_string());
                }
                None
            }
            None => document.is_known.then(|| Error::Stale.to_string()),
        };
        document.is_known = true;
        document.go_to(truth.clone(), revision);
        self.history.go_to(&Thing::Settings(truth));
        wrong
    }

    /// Those that the service has looked at by now.
    fn hear_descriptions(&mut self) {
        let mice = &self.state.mice;
        self.wanted.retain(|w| match &w.thing {
            Thing::Description(key, wanted) if w.is_taken => {
                { mice.iter().find(|m| m.key == *key) }
                    .is_some_and(|m| description_of(m) != *wanted)
            }
            _ => true,
        });
    }

    /// What changed there without us cannot be taken back here.
    fn hear_asides(&mut self) {
        for thing in self.asides() {
            if !self.wanted.iter().any(|w| w.thing.is_same(&thing)) {
                self.history.go_to(&thing);
            }
        }
        if self.state.starts_with_system.is_none() {
            self.history.forget(&Thing::StartWithSystem(true));
        }
    }

    /// Installed means active: whoever opens the window for the first time ever wants to use it.
    fn start_with_system_at_first(&mut self) {
        let is_asked = |w: &Wanted| matches!(w.thing, Thing::StartWithSystem(_));
        if !self.state.is_new
            || self.wanted.iter().any(is_asked)
            || self.first_start != FirstStart::Undecided
        {
            return;
        }
        if self.state.starts_with_system.is_none() {
            return;
        }
        // Not in the history: nobody has clicked anything that could be taken back.
        self.want(Thing::StartWithSystem(true));
        self.first_start = FirstStart::Asked;
    }

    fn lost(&mut self, e: Error, was_saving: bool) {
        if self.service == Service::Asked && e == Error::NotRunning {
            self.service = Service::Starting;
            return self.repair(Repair::StartService);
        }
        let is_unsaved = e == Error::NotRunning && (was_saving || self.is_saving());
        let is_unsaved = is_unsaved || self.has_unsaved_description();
        self.keep_describing();
        if self.service == Service::Running {
            match is_unsaved {
                true => self.tell("Your last change may not have been saved."),
                false => self.hide_toast(),
            }
        }
        // One that is still on its way gets an answer of its own.
        self.document.in_doubt |= was_saving;
        self.goes_back = None;
        if e == Error::NotRunning {
            self.forget_service();
        }
        self.first_start.end();
        self.words.announce_nothing_more();
        self.presses.lost();
        // They say why.
        if self.panel != Panel::Logs {
            self.panel = Panel::Closed;
        }
        self.has_profile_menu = false;
        (self.sliding, self.looked) = (None, None);
        self.placing = Placing::Nothing;
        self.words.stop_explaining();
        self.forget_trying();
        self.service = Service::Down(e);
    }

    /// Another one may give the same numbers to other mice.
    pub(super) fn forget_service(&mut self) {
        self.document = Default::default();
        self.history.clear();
        self.wanted.clear();
        self.touched.clear();
        self.silent.clear();
        self.state = State::default();
    }

    /// Which page there is: the same mouse if it came back under another number, and another device
    /// while the one that was there is gone.
    fn pick(&mut self) {
        let mice = &self.state.mice;
        let with = |id: Option<MouseId>| {
            let mouse = id.and_then(|id| mice.iter().find(|m| m.mouse.id == id));
            mouse.map(|m| m.key)
        };
        let is_there = |key: &MouseKey| mice.iter().any(|m| m.key == *key);
        let found = { self.shown.filter(is_there) }.or_else(|| with(self.last_shown));
        let back = with(self.missed).filter(|_| !self.is_chosen);
        if found != self.shown {
            self.keep_describing();
        }
        if found.is_none() && self.place == Place::Mouse {
            (self.missed, self.is_chosen) = (self.last_shown, false);
            self.go_to(Place::Nothing);
        }
        self.show(found);
        let has_mice = !self.state.mice.is_empty();
        if let Some(back) = back.filter(|_| !self.place.is_of_ratonera()) {
            self.missed = None;
            self.go_to_mouse(back);
        } else if self.place == Place::Nothing
            || (self.place == Place::Touchpad && !self.is_chosen && has_mice)
        {
            self.go_to_a_device();
        }
        self.describe_again();
    }

    /// `before`: the mouse on the page.
    fn tell_what_happened(&mut self, before: Option<(MouseId, Link, String)>) {
        let Some((id, link, name)) = before else {
            return;
        };
        let now = { self.state.mice.iter().find(|m| m.mouse.id == id) }.map(|m| m.link);
        if now == Some(link) {
            return;
        }
        self.presses.forget_held();
        let name = super::short(&name);
        match now {
            None | Some(Link::Away) => self.announce(format!("{name}: Disconnected")),
            Some(Link::Connected) if link == Link::Away => {
                self.announce(format!("{name}: Connected"));
            }
            // The page says it.
            _ => {}
        }
    }
}
