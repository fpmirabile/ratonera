//! What is wrong, in plain words, and the one button that solves it when a button can.
//! The exact words live here; `agents/window.md`, "Words", has the rules for them.
use super::news::{Failure, Repair, Request, Service};
use super::{Place, View};
use ratonera_ipc::{Error, Fix, Link, MouseState, RULES, Trouble};
use ratonera_model::ipc::Topic;

/// In place of a page that has nothing to show yet.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Notice {
    pub title: String,
    pub text: String,
    /// For those who want to know more, in smaller letters.
    pub details: String,
    /// For a terminal, after the text; empty for none.
    pub command: String,
    /// The word on the button; empty when only the person can do something.
    pub button: String,
    /// The service may have written down why.
    pub has_logs: bool,
}

/// Something that the person has to know now, above the page.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Found {
    pub found: String,
    pub advice: String,
    /// For a terminal, after the advice; empty for none.
    pub command: String,
    /// Empty when only the person can do something.
    pub button: String,
    /// The one of the page that most people want: it solves what is wrong.
    pub is_strong: bool,
    /// Something is wrong, and not only as the person wanted it.
    pub is_fault: bool,
}

/// What its button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Does {
    Nothing,
    Repair(Repair),
    Resume,
    StopPlacing,
}

/// What was asked for with the button of something that is wrong, and what came of it.
#[derive(Default)]
pub(super) struct Repairs {
    /// Not answered yet.
    waiting: Vec<Repair>,
    /// The last one that did not work.
    failed: Option<(Repair, Failure)>,
    /// If the service still has another version than the window, doing it again is no help.
    was_restarted: bool,
}

pub(super) const ONE_MOMENT: &str = "One moment...";

/// What the bus says when no file tells it how to start the service: dbus-broker (`src/bus/driver.c`,
/// version 37) and dbus-daemon. The name of the error says less: dbus-broker uses the same one for a
/// service that fails.
const NOT_INSTALLED: [&str; 2] = [
    "The name is not activatable",
    "was not provided by any .service files",
];

/// The service gives a reason as a part of a sentence, for the terminal. On a page it is a whole one.
pub(super) fn sentence(why: &str) -> String {
    let mut rest = why.chars();
    let first = rest.next().map(char::to_uppercase).into_iter().flatten();
    let end = if why.ends_with('.') { "" } else { "." };
    first.chain(rest).collect::<String>() + end
}

fn word(repair: Repair) -> &'static str {
    match repair {
        Repair::Fix(Fix::Reconnect(_)) => "Reconnect",
        Repair::Fix(Fix::LookAgain) => "Refresh",
        Repair::Fix(Fix::UseWithKeys(_)) => "Enable",
        Repair::Fix(Fix::GivePermission) => "Allow",
        Repair::Fix(Fix::Close) => "OK",
        Repair::Fix(Fix::AskForKey) => "Ask again",
        Repair::Fix(Fix::TouchpadOn(_)) => "Turn on",
        Repair::Fix(Fix::TouchpadSettings) => "Open settings",
        Repair::StartService => "Start",
        Repair::RestartService => "Restart",
        Repair::StopService => "Stop",
    }
}

fn trouble(found: &str, advice: &str, fix: Fix) -> Trouble {
    Trouble {
        found: found.into(),
        advice: advice.into(),
        fix: Some(fix),
    }
}

/// The mouse has not said yet what it can do, so there is nothing to change on its page.
pub(super) fn is_unknown(mouse: &MouseState) -> bool {
    mouse.mouse.capabilities.buttons.is_none()
}

fn reasons(mouse: &MouseState, about: Topic) -> String {
    let reasons = mouse.unavailable.iter().filter(|u| u.about == about);
    let reasons: Vec<String> = reasons.map(|u| sentence(&u.why)).collect();
    reasons.join(" ")
}

/// It has just been plugged in, or it is off, which takes the service a few seconds.
pub(super) fn is_silent(mouse: &MouseState) -> bool {
    is_unknown(mouse) && reasons(mouse, Topic::Buttons).is_empty()
}

/// What the service has found about it, the most important first.
fn troubles_of(mouse: &MouseState) -> Vec<Trouble> {
    let mut found = mouse.troubles.clone();
    // The service knows better why a mouse does not answer.
    if !found.is_empty() {
        return found;
    }
    match mouse.link {
        Link::NoPermission => found.push(trouble(
            "Ratonera needs permission to use this mouse",
            "Your system asks for your password once.",
            Fix::GivePermission,
        )),
        Link::AsksFirst => found.push(trouble(
            "Use this mouse with Ratonera?",
            "It also has keys. What you type is never stored.",
            Fix::UseWithKeys(mouse.key),
        )),
        Link::Connected | Link::Away => {}
    }
    found
}

/// What a click in Ratonera solves needs no reason beside it. That one is in the log, and in
/// `ratonera status`.
fn in_short(mut trouble: Trouble) -> Trouble {
    if let Some(Fix::Reconnect(_)) = trouble.fix {
        trouble.advice.clear();
    }
    trouble
}

/// Linux takes the mouse for a whole keyboard, and the person has said that it is not one. Only they
/// can let it in, for this one model, so there is a command in place of a button.
fn rule_for(mouse: &MouseState, trouble: &mut Trouble) -> String {
    let rule = mouse.rule.as_ref().filter(|_| trouble.fix.is_none());
    let Some(rule) = rule else {
        return String::new();
    };
    trouble.advice = "Run this once in a terminal, then reconnect the mouse. It allows this model \
                      only."
        .into();
    format!("echo '{rule}' | sudo tee -a {RULES} && sudo udevadm control --reload")
}

fn is_of_touchpad(repair: Repair) -> bool {
    matches!(
        repair,
        Repair::Fix(Fix::TouchpadOn(_) | Fix::TouchpadSettings | Fix::Close)
    )
}

fn starts_service(repair: Repair) -> bool {
    matches!(repair, Repair::StartService | Repair::RestartService)
}

fn looks_for_mice(repair: Repair) -> bool {
    matches!(repair, Repair::Fix(Fix::LookAgain | Fix::Reconnect(_)))
}

impl Repairs {
    pub(super) fn is_waiting(&self) -> bool {
        !self.waiting.is_empty()
    }

    pub(super) fn waits_for(&self, repair: Repair) -> bool {
        self.waiting.contains(&repair)
    }

    pub(super) fn waits_for_service(&self) -> bool {
        self.is_starting_service() || self.waits_for(Repair::StopService)
    }

    pub(super) fn is_looking(&self) -> bool {
        self.waiting.iter().any(|r| looks_for_mice(*r))
    }

    fn is_starting_service(&self) -> bool {
        self.waiting.iter().any(|r| starts_service(*r))
    }

    /// Whatever it was, it is over.
    pub(super) fn forget_failure(&mut self) {
        self.failed = None;
    }

    /// Returns whether it may begin now.
    fn begin(&mut self, repair: Repair) -> bool {
        // Twice would ask for the password twice. The person may leave that question open for as long
        // as they like, so a touchpad does not wait for it, and the end of the service neither.
        let is_apart = |r| is_of_touchpad(r) || r == Repair::StopService;
        let is_in_the_way = |r: &Repair| {
            let go_together = looks_for_mice(*r) && looks_for_mice(repair);
            *r == repair || !(is_apart(*r) || is_apart(repair) || go_together)
        };
        if self.waiting.iter().any(is_in_the_way) {
            return false;
        }
        self.waiting.push(repair);
        self.failed
            .take_if(|(r, _)| is_of_touchpad(*r) == is_of_touchpad(repair));
        true
    }
}

impl View {
    /// Without it nobody knows which devices and profiles there are.
    pub fn is_running(&self) -> bool {
        self.service == Service::Running
    }

    /// Why the mouse on the page cannot do this here, in whole sentences; empty if nobody has said
    /// why.
    pub(super) fn reasons(&self, about: Topic) -> String {
        self.mouse().map_or(String::new(), |m| reasons(m, about))
    }

    /// Those of what is on the page, what concerns no single device, and a touchpad that is off: beside
    /// a mouse too, where the window opens. The other devices show their state beside the page.
    fn bars(&self) -> Vec<(Found, Does)> {
        if !self.is_running() {
            return vec![];
        }
        let mut bars = vec![];
        if let Some(what) = self.about_placing() {
            let found = Found {
                found: what,
                button: "Cancel".into(),
                ..Found::default()
            };
            bars.push((found, Does::StopPlacing));
        }
        // What the desktop does with a touchpad goes on, and the settings say it themselves.
        if self.state.paused && !matches!(self.place, Place::Touchpad | Place::Settings) {
            let found = Found {
                found: "Ratonera is paused".into(),
                button: "Resume".into(),
                ..Found::default()
            };
            bars.push((found, Does::Resume));
        }
        let mut found = vec![];
        // One that is unknown has the whole page for it.
        let mouse = self
            .mouse()
            .filter(|m| self.place == Place::Mouse && !is_unknown(m));
        if let Some(mouse) = mouse {
            for mut t in troubles_of(mouse).into_iter().map(in_short) {
                let command = rule_for(mouse, &mut t);
                if !found.iter().any(|(other, _)| *other == t) {
                    found.push((t, command));
                }
            }
        }
        let of_all = self.state.troubles.iter();
        found.extend(of_all.map(|t| (t.clone(), String::new())));
        for (i, touchpad) in self.state.touchpads.iter().enumerate() {
            let what = match self.place {
                Place::Touchpad if Some(touchpad.key) == self.chosen_touchpad => {
                    "This touchpad is off".into()
                }
                Place::Mouse if self.state.touchpads.len() == 1 => "The touchpad is off".into(),
                Place::Mouse => format!("{} is off", self.touchpad_name(i)),
                _ => continue,
            };
            if !touchpad.is_on {
                found.push((
                    trouble(&what, "", Fix::TouchpadOn(touchpad.key)),
                    String::new(),
                ));
            }
        }
        bars.extend(
            found
                .into_iter()
                .map(|(t, command)| self.show_trouble(t, command)),
        );
        bars.extend(self.failure_alone(&bars));
        bars
    }

    /// It has been asked for and has not answered yet.
    pub fn is_starting_service(&self) -> bool {
        self.repairs.is_starting_service()
    }

    /// `command` does what no button can; empty for none.
    fn show_trouble(&self, t: Trouble, command: String) -> (Found, Does) {
        let repair = t.fix.map(Repair::Fix);
        let failed = self.repairs.failed.clone();
        let failed = failed.filter(|(tried, _)| Some(*tried) == repair);
        let Failure { why, command } = failed.map(|(_, why)| why).unwrap_or(Failure {
            why: t.advice,
            command,
        });
        let found = Found {
            button: repair.map_or("", |r| self.word(r)).into(),
            found: t.found,
            advice: why,
            command,
            is_fault: true,
            is_strong: false,
        };
        (found, repair.map_or(Does::Nothing, Does::Repair))
    }

    /// Something was tried that nothing on the page speaks of, such as "Refresh".
    fn failure_alone(&self, bars: &[(Found, Does)]) -> Option<(Found, Does)> {
        let (repair, failure) = self.repairs.failed.clone()?;
        let is_said = bars.iter().any(|(_, does)| *does == Does::Repair(repair));
        let is_in_notice = self.notice().is_some();
        let is_elsewhere = self.place == Place::Touchpad && !is_of_touchpad(repair);
        if is_said || is_in_notice || is_elsewhere {
            return None;
        }
        let found = match repair {
            Repair::Fix(Fix::Reconnect(_)) => "The mouse did not reconnect",
            _ => "That did not work",
        };
        let found = Found {
            found: found.into(),
            advice: failure.why,
            command: failure.command,
            button: self.word(repair).into(),
            is_fault: true,
            is_strong: false,
        };
        Some((found, Does::Repair(repair)))
    }

    /// The most important first.
    pub fn troubles(&self) -> Vec<Found> {
        let mut bars = self.bars();
        let solves = |(found, does): &&mut (Found, Does)| {
            let ends = [Does::StopPlacing, Does::Repair(Repair::Fix(Fix::Close))];
            !found.button.is_empty() && !ends.contains(does)
        };
        if let Some((first, _)) = bars.iter_mut().find(solves) {
            first.is_strong = true;
        }
        bars.into_iter().map(|(found, _)| found).collect()
    }

    /// The button of the one at this place.
    pub fn fix(&mut self, i: usize) {
        match self.bars().get(i).map(|(_, does)| *does) {
            Some(Does::Repair(repair)) => self.repair(repair),
            Some(Does::Resume) => self.resume(),
            Some(Does::StopPlacing) => self.stop_placing(),
            Some(Does::Nothing) | None => {}
        }
    }

    pub(super) fn word(&self, repair: Repair) -> &'static str {
        match self.repairs.waits_for(repair) {
            true => ONE_MOMENT,
            false => word(repair),
        }
    }

    pub(super) fn repair(&mut self, repair: Repair) {
        if self.repairs.begin(repair) {
            self.requests.push(Request::Repair(repair));
        }
    }

    pub(super) fn tried(&mut self, repair: Repair, result: Result<(), Failure>) {
        self.repairs.waiting.retain(|r| *r != repair);
        match result {
            Ok(()) => self.repaired(repair),
            // The button for it is no answer to something that is wrong.
            Err(why) if repair == Repair::Fix(Fix::TouchpadSettings) => self.tell(why.why),
            Err(why) => self.repairs.failed = Some((repair, why)),
        }
    }

    fn repaired(&mut self, repair: Repair) {
        let is_opening = self.service == Service::Starting;
        self.hide_toast();
        match repair {
            Repair::Fix(Fix::Reconnect(_)) => self.announce("Reconnected"),
            Repair::Fix(Fix::GivePermission) => self.announce("Permission granted"),
            // Nobody has asked for it.
            Repair::StartService if is_opening => {}
            Repair::StartService | Repair::RestartService => self.announce("Ratonera is running"),
            Repair::StopService => self.announce("Ratonera is stopped"),
            // `hear_touchpads` says what came of a touchpad.
            Repair::Fix(_) => {}
        }
        if let Repair::Fix(Fix::TouchpadOn(key)) = repair {
            self.touchpad_switched_on(key);
        }
        if starts_service(repair) {
            // The new one gives its own numbers to the mice.
            self.forget_service();
            self.repairs.was_restarted |= repair == Repair::RestartService;
        }
    }

    /// `None`: the page has something to show.
    pub fn notice(&self) -> Option<Notice> {
        if !self.is_running() {
            // The settings say it themselves.
            let is_here = self.place != Place::Settings;
            return self.notice_without_service().filter(|_| is_here);
        }
        if self.place == Place::Nothing {
            return Some(self.with_repair("No mouse connected", "", Repair::Fix(Fix::LookAgain)));
        }
        self.unknown_mouse().map(|(found, _)| Notice {
            title: found.found,
            text: found.advice,
            command: found.command,
            button: found.button,
            ..Notice::default()
        })
    }

    fn with_repair(&self, title: &str, text: &str, repair: Repair) -> Notice {
        Notice {
            title: title.into(),
            text: text.into(),
            button: self.word(repair).into(),
            ..Notice::default()
        }
    }

    /// Why the service did not start when somebody wanted it to.
    pub(super) fn not_started(&self) -> Option<&Failure> {
        let (repair, failure) = self.repairs.failed.as_ref()?;
        starts_service(*repair).then_some(failure)
    }

    /// `None`: it is there.
    pub(super) fn notice_without_service(&self) -> Option<Notice> {
        let notice = |title, text, repair| self.with_repair(title, text, repair);
        match &self.service {
            Service::Asked | Service::Starting if self.is_slow => Some(Notice {
                title: "Starting Ratonera...".into(),
                ..Notice::default()
            }),
            Service::Asked | Service::Starting => Some(Notice::default()),
            Service::Down(Error::NotRunning) => Some(match self.not_started() {
                None => notice(
                    "Ratonera is not running",
                    "Your mouse uses its own settings until it starts.",
                    Repair::StartService,
                ),
                Some(Failure { why, .. }) => {
                    let mut notice = notice("Ratonera could not start", "", Repair::StartService);
                    notice.details = why.clone();
                    if NOT_INSTALLED.iter().any(|words| why.contains(words)) {
                        // The second is what packaging/install.sh says too.
                        notice.text = "Log out and in again once. If that does not help, install \
                                       Ratonera again."
                            .into();
                    } else {
                        notice.has_logs = true;
                    }
                    if !self.repairs.is_waiting() {
                        notice.button = "Try again".into();
                    }
                    notice
                }
            }),
            Service::Down(Error::OtherVersion(theirs)) => {
                let what_to_do = if self.repairs.was_restarted {
                    "Close this window and open Ratonera again."
                } else {
                    "Restart Ratonera to finish the update."
                };
                let ours = env!("CARGO_PKG_VERSION");
                let mut notice = notice("Ratonera was updated", what_to_do, Repair::RestartService);
                notice.details = format!("Window: {ours}. Service: {theirs}.");
                if self.repairs.was_restarted {
                    notice.button.clear();
                }
                Some(notice)
            }
            Service::Down(why) => {
                let notice = notice(
                    "Ratonera does not respond",
                    "Your settings are kept.",
                    Repair::RestartService,
                );
                let details = match &self.repairs.failed {
                    Some((_, failure)) => failure.why.clone(),
                    None => why.to_string(),
                };
                Some(Notice {
                    details,
                    has_logs: true,
                    ..notice
                })
            }
            Service::Running => None,
        }
    }

    /// The mouse on the page has not said yet what it can do.
    fn unknown_mouse(&self) -> Option<(Found, Does)> {
        let mouse = self.mouse().filter(|_| self.place == Place::Mouse)?;
        if !is_unknown(mouse) {
            return None;
        }
        let mut known = troubles_of(mouse).into_iter().map(in_short).next();
        let command = known.as_mut().map_or(String::new(), |t| rule_for(mouse, t));
        Some(match known {
            Some(known) => self.show_trouble(known, command),
            None => {
                let mut state = Found {
                    found: self.state_of(mouse).into(),
                    ..Found::default()
                };
                // It is there and says why, so waiting would not help. Otherwise nothing in this
                // window does.
                if mouse.link != Link::Connected || is_silent(mouse) {
                    return Some((state, Does::Nothing));
                }
                let reconnect = Repair::Fix(Fix::Reconnect(mouse.key));
                state.button = self.word(reconnect).into();
                (state, Does::Repair(reconnect))
            }
        })
    }

    /// The button of the notice.
    pub fn act(&mut self) {
        if self.notice().is_none_or(|n| n.button.is_empty()) {
            return;
        }
        if !self.is_running() {
            self.start_service();
        } else if self.place == Place::Nothing {
            self.look_again();
        } else if let Some((_, Does::Repair(repair))) = self.unknown_mouse() {
            self.repair(repair);
        }
    }

    pub(super) fn start_service(&mut self) {
        match &self.service {
            Service::Asked | Service::Starting | Service::Running => {}
            Service::Down(Error::NotRunning) => self.repair(Repair::StartService),
            Service::Down(_) => self.repair(Repair::RestartService),
        }
    }
}
