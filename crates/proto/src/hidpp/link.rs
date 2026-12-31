//! One request at a time to one mouse, and everything the mouse says by itself in between.
//! Nothing here blocks except `call` and `settle`; `poll` keeps the timers.
use super::guard::Guard;
use super::lights::RELEASE;
use super::message::{self, Incoming, PING_ID, Params, QUESTION_IDS};
use super::{DIRECT, Transport, feature as f};
use crate::{Error, Result};
use ratonera_model::clock::{Clock, Time};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;
use std::time::Duration;

/// How late an answer may be before the mouse counts as lost.
pub const LOST_AFTER: Duration = Duration::from_secs(2);
/// Without an answer, ask whether the mouse is there at all. Its answer to the ping comes after
/// the answer we wait for, so a ping answered first means that the other one will never come. The
/// slowest answer of the real mouse took 13 ms (P4), and a lost one must not hold up a hand-back
/// for which a computer about to sleep gives us a second.
const PING_AFTER: Duration = Duration::from_millis(200);
/// The mouse may take half a second to take its lights back, and answers other questions meanwhile
/// (agents/lights.md, 5.4).
pub(super) const PING_AFTER_LIGHTS: Duration = Duration::from_millis(700);
const PING_EVERY: Duration = Duration::from_millis(300);
/// The first request after waking up can fail (Solaar `rgb_power.py:930-942`).
const UNREACHABLE_RETRY: Duration = Duration::from_millis(100);
const UNREACHABLE_TRIES: u8 = 3;
/// Same as Solaar (`settings_templates.py:3900-3925`).
const BUSY_WAITS: [Duration; 3] = [
    Duration::from_millis(30),
    Duration::from_millis(60),
    Duration::from_millis(90),
];
/// After an answer got lost, or the link came up while something was asked: what disturbs the radio
/// is seldom over at once, and such a message seldom comes alone.
const DISTURBED: Duration = Duration::from_millis(100);
/// The answer to a question we gave up may still come for so long. More than twice as long as a
/// silent mouse is waited for.
const FORGOTTEN: Duration = Duration::from_secs(5);
/// Lost answers to one question before we give up.
const LOSSES: u8 = 3;

/// HID++ 2.0 error code. Source: Solaar `hidpp20_constants.py:281-290`.
pub const BUSY: u8 = 8;

/// A function of a feature with its parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Call {
    pub feature: u16,
    pub function: u8,
    pub params: Params,
}

impl Call {
    pub fn new(feature: u16, function: u8, start: &[u8]) -> Self {
        let mut params = [0; 16];
        params[..start.len()].copy_from_slice(start);
        Call {
            feature,
            function,
            params,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Want {
    Call(Call),
    /// Sent at once or not at all, and never again by itself: for a request that is right only
    /// now. Ends with `Timeout` if the feature is not known (`Link::knows`).
    Once(Call),
    /// Only finds out where the feature is, so that its events are recognised.
    Find(u16),
    /// Lost when silent for this long.
    Ping(Duration),
}

#[derive(Debug)]
pub enum Message {
    Reply(Result<Params>),
    /// `feature` is `None` when we never asked for it.
    Event {
        feature: Option<u16>,
        function: u8,
        params: Params,
    },
    /// Another program called this function, and the mouse answered it.
    Foreign {
        feature: u16,
        function: u8,
    },
    /// The link came up, or the mouse asks to be configured again. It is possibly another mouse, or
    /// this one with new firmware, so whatever was asked is dropped and no `Reply` follows: who
    /// this is has to be found out first.
    Restarted,
    /// Out of reach. Whatever was asked is dropped, no `Reply` follows.
    Lost {
        /// The receiver says so. Otherwise it only failed to answer.
        told: bool,
    },
    /// Someone used the `Waker`. What was asked is still on its way.
    Woken,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Ping,
    Locate(u16),
    /// What cannot be checked with `Confirm` has to be said twice: where 0x0001 is, which the
    /// others are checked with, and that a feature is missing. The first answer could be a
    /// leftover that belongs to another question.
    LocateAgain(u16, u8),
    /// Does the mouse agree about what lives at this index? A wrong index would send a harmless
    /// request to a harmful feature, and the answer to `Locate` does not repeat the question.
    Confirm {
        feature: u16,
        index: u8,
        set: u8,
    },
    /// Is the feature still where it was? Asks 0x0000, which is at index 0 in every mouse.
    Recheck(u16, u8),
    Call(Call, u8),
}

/// What `run_timers` leaves to wait for.
enum Due {
    /// Nothing is on its way.
    Nothing,
    /// The mouse has not answered for too long.
    Lost,
    At(Time),
}

/// Which answers can still come. An answer repeats the index and the function byte of its question,
/// and that byte has one of `QUESTION_IDS` in it, but it does not repeat the parameters. So one that
/// we gave up can be taken for the answer to a newer question to the same function with the same id.
#[derive(Default)]
struct Asked {
    /// By index and function byte.
    questions: BTreeMap<(u8, u8), Open>,
    /// What the mouse said about itself before this may be wrong now.
    changed: Time,
}

/// The same question, asked once or more and not answered yet.
#[derive(Default, Clone, Copy)]
struct Open {
    params: Params,
    count: u32,
    first: Time,
    last: Time,
}

impl Asked {
    /// The id for the next question: the one not used for longest with this function, and one that
    /// still misses an answer only if they all do. With a time if an old answer to it could be a
    /// wrong one until then.
    fn next(&self, index: u8, c: &Call, now: Time) -> (Option<Time>, u8) {
        let ids = QUESTION_IDS.map(|id| {
            let call = message::call_byte(c.function, id);
            let old = self.questions.get(&(index, call));
            let old = old.copied().unwrap_or_default();
            let until = old.last + FORGOTTEN;
            let is_wrong = old.params != c.params || old.first <= self.changed;
            let wait = old.count > 0 && now < until && is_wrong;
            (wait.then_some(until), old.count > 0, old.last, id)
        });
        let (wait, .., id) = ids.into_iter().min().expect("there are some");
        (wait, id)
    }

    fn sent(&mut self, index: u8, call: u8, params: Params, now: Time) {
        let open = self.questions.entry((index, call)).or_default();
        if open.count == 0 || now >= open.last + FORGOTTEN {
            (open.count, open.first) = (0, now);
        }
        open.params = params;
        open.count += 1;
        open.last = now;
    }

    /// False if it is not ours.
    fn answered(&mut self, index: u8, call: u8) -> bool {
        if let Some(open) = self.questions.get_mut(&(index, call)) {
            open.count = open.count.saturating_sub(1);
        }
        let software = call & 0x0F;
        software == PING_ID || QUESTION_IDS.contains(&software)
    }
}

struct Flight {
    want: Want,
    stage: Stage,
    /// Of the question on its way, not of the pings.
    software: u8,
    /// `None` once it is on its way.
    send_at: Option<Time>,
    next_ping: Time,
    lost_at: Time,
    marks: Vec<u8>,
    /// Why the last report did not get through.
    unsent: Option<std::io::Error>,
    lost: u8,
    busy: u8,
    unreachable: u8,
    restarts: u8,
}

pub struct Link {
    pub guard: Guard,
    /// `call` waits no longer than this, whatever else it would still try.
    pub give_up_at: Time,
    /// That was why the last `call` failed: the request itself was sent, and nothing says that it or
    /// its answer got lost.
    pub is_only_late: bool,
    clock: Arc<dyn Clock>,
    /// `None`: the mouse does not have it. Forgotten on every disconnect, because after a firmware
    /// update or in another mouse the indexes differ.
    features: BTreeMap<u16, Option<u8>>,
    /// The mouse was silent for long enough to be another one now, and the message about it may be
    /// lost. The index of these is checked before it is used again: a wrong one could be a harmful
    /// feature.
    doubted: BTreeSet<u16>,
    /// Which feature an event comes from. Kept while `features` is looked up again, so that a
    /// release is not missed; only events are read with it, nothing is sent.
    sources: BTreeMap<u8, u16>,
    flight: Option<Flight>,
    done: Option<Result<Params>>,
    /// Arrived during `call`.
    backlog: VecDeque<Message>,
    mark: u8,
    asked: Asked,
    quiet_until: Time,
    last_heard: Time,
    /// When the mouse last answered us.
    last_answer: Time,
}

impl Link {
    pub fn new(transport: Box<dyn Transport>, device: u8, clock: Arc<dyn Clock>) -> Self {
        Link {
            guard: Guard::new(transport, device),
            give_up_at: Time::MAX,
            is_only_late: false,
            last_heard: clock.now(),
            last_answer: clock.now(),
            clock,
            features: BTreeMap::new(),
            doubted: BTreeSet::new(),
            sources: BTreeMap::new(),
            flight: None,
            done: None,
            backlog: VecDeque::new(),
            mark: 0,
            asked: Asked::default(),
            quiet_until: Time::ZERO,
        }
    }

    /// When the mouse last said anything.
    pub fn last_heard(&self) -> Time {
        self.last_heard
    }

    /// `start` before this moment only waits.
    pub fn quiet_until(&self) -> Time {
        self.quiet_until
    }

    /// The mouse went away: nothing we knew about its features is certain.
    pub fn forget(&mut self) {
        self.asked.changed = self.clock.now();
        self.features.clear();
        self.doubted.clear();
        self.flight = None;
        self.done = None;
    }

    /// Nobody needs the answer to what is on its way any more. No `Reply` follows.
    pub fn abandon(&mut self) {
        self.flight = None;
        self.done = None;
    }

    fn doubt(&mut self) {
        self.features.retain(|_, index| index.is_some());
        self.doubted = self.features.keys().copied().collect();
    }

    fn is_stale(&self) -> bool {
        self.clock.now() >= self.last_answer + LOST_AFTER
    }

    /// A request to this feature would be sent without asking anything before.
    pub fn knows(&self, feature: u16) -> bool {
        let found = matches!(self.features.get(&feature), Some(Some(_)));
        found && !self.doubted.contains(&feature) && !self.is_stale()
    }

    /// Exactly one `Reply`, `Restarted`, `Lost` or error follows from `poll`. An error here means
    /// that nothing was sent.
    pub fn start(&mut self, want: Want) -> Result<()> {
        assert!(self.flight.is_none() && self.done.is_none());
        if let Want::Call(c) | Want::Once(c) = want {
            self.guard.check(c.feature, c.function, &c.params)?;
        }
        let now = self.clock.now();
        self.flight = Some(Flight {
            want,
            stage: Stage::Ping,
            software: PING_ID,
            send_at: None,
            next_ping: now,
            lost_at: now,
            marks: vec![],
            unsent: None,
            lost: 0,
            busy: 0,
            unreachable: 0,
            restarts: 0,
        });
        if self.is_stale() {
            self.doubt();
        }
        self.next_stage();
        Ok(())
    }

    /// Asks and waits for the answer. What the mouse says meanwhile is kept for `next`.
    /// `Offline` also when the mouse only announced itself again: what it said tells which. Until
    /// that is read, nothing more is sent, because it may be another mouse.
    pub fn call(&mut self, feature: u16, function: u8, start: &[u8]) -> Result<Params> {
        let left = |m: &Message| matches!(m, Message::Restarted | Message::Lost { .. });
        if self.backlog.iter().any(left) {
            return Err(Error::Offline);
        }
        self.is_only_late = false;
        if self.clock.now() >= self.give_up_at {
            return Err(Error::Timeout);
        }
        self.start(Want::Call(Call::new(feature, function, start)))?;
        self.finish().unwrap_or(Err(Error::Offline))
    }

    /// So that the events of this feature are recognised.
    pub fn find(&mut self, feature: u16) -> Result<()> {
        self.start(Want::Find(feature))?;
        self.finish().unwrap_or(Err(Error::Offline)).map(drop)
    }

    /// Waits until nothing is on its way. The answer is kept for `next` too, in its turn.
    pub fn settle(&mut self) {
        if let Some(result) = self.finish() {
            self.backlog.push_back(Message::Reply(result));
        }
    }

    /// Keeps what has arrived for `next`, without waiting. Only while nothing is on its way.
    pub fn look(&mut self) -> Result<()> {
        while let Some(report) = self.guard.recv(Time::ZERO)? {
            let message = self.receive(&report)?;
            self.backlog.extend(message);
        }
        Ok(())
    }

    /// `next` has something to say at once, which can change what should be asked.
    pub fn has_news(&self) -> bool {
        !self.backlog.is_empty()
    }

    /// Waits for what was started. `None` when nothing was, or when the mouse went away or
    /// restarted.
    fn finish(&mut self) -> Option<Result<Params>> {
        while self.flight.is_some() || self.done.is_some() {
            // `Lost` ends this wait long before.
            let deadline = self.clock.now() + 5 * LOST_AFTER;
            match self.poll(deadline.min(self.give_up_at)) {
                Err(e) => return Some(Err(e)),
                Ok(Some(Message::Reply(r))) => return Some(r),
                Ok(Some(other)) => self.backlog.push_back(other),
                Ok(None) if self.clock.now() >= self.give_up_at => {
                    self.is_only_late = self.flight.as_ref().is_some_and(|f| {
                        matches!(f.stage, Stage::Call(..)) && f.send_at.is_none() && f.lost == 0
                    });
                    self.abandon();
                    return Some(Err(Error::Timeout));
                }
                Ok(None) => {}
            }
        }
        None
    }

    /// The next message, also those that arrived during `call`. `None` at `deadline`.
    pub fn next(&mut self, deadline: Time) -> Result<Option<Message>> {
        match self.backlog.pop_front() {
            Some(m) => Ok(Some(m)),
            None => self.poll(deadline),
        }
    }

    fn poll(&mut self, deadline: Time) -> Result<Option<Message>> {
        let result = self.wait(deadline);
        if result.is_err() {
            // Nobody will answer, and the next `start` begins from nothing.
            self.flight = None;
            self.done = None;
        }
        result
    }

    fn wait(&mut self, deadline: Time) -> Result<Option<Message>> {
        loop {
            if let Some(result) = self.done.take() {
                return Ok(Some(Message::Reply(result)));
            }
            // What has arrived comes before what is sent: it may be that this is another mouse.
            if self.is_about_to_ask()
                && let Some(report) = self.guard.recv(Time::ZERO)?
            {
                match self.receive(&report)? {
                    Some(message) => return Ok(Some(message)),
                    None => continue,
                }
            }
            let wake = match self.run_timers()? {
                Due::Nothing => deadline,
                Due::At(at) => deadline.min(at),
                Due::Lost => {
                    self.forget();
                    return Ok(Some(Message::Lost { told: false }));
                }
            };
            match self.guard.recv(wake)? {
                Some(report) => {
                    if let Some(message) = self.receive(&report)? {
                        return Ok(Some(message));
                    }
                }
                None if self.guard.woken() || self.clock.now() < wake => {
                    return Ok(Some(Message::Woken));
                }
                None if self.clock.now() >= deadline => return Ok(None),
                None => {}
            }
        }
    }

    /// Not for `Want::Once`: whoever starts one calls `look` before.
    fn is_about_to_ask(&self) -> bool {
        self.flight.as_ref().is_some_and(|flight| {
            let is_due = flight.send_at.is_some_and(|at| at <= self.clock.now());
            is_due && !matches!(flight.want, Want::Once(_))
        })
    }

    fn run_timers(&mut self) -> Result<Due> {
        let now = self.clock.now();
        let Some(flight) = &mut self.flight else {
            return Ok(Due::Nothing);
        };
        if let Some(at) = flight.send_at {
            if now < at {
                return Ok(Due::At(at));
            }
            let request = match flight.stage {
                Stage::Ping => None,
                Stage::Locate(id) | Stage::LocateAgain(id, _) | Stage::Recheck(id, _) => {
                    Some((0, Call::new(f::ROOT, 0, &id.to_be_bytes())))
                }
                Stage::Confirm { index, set, .. } => {
                    Some((set, Call::new(f::FEATURE_SET, 1, &[index])))
                }
                Stage::Call(call, index) => Some((index, call)),
            };
            let next = request.map(|(index, c)| (index, c, self.asked.next(index, &c, now)));
            // What we write is read back, and may be right only now (`Want::Once`).
            if let Some((_, c, (Some(free), _))) = &next
                && !self.guard.changes(c)
            {
                return Ok(Due::At(*free));
            }
            flight.send_at = None;
            let patience = match flight.want {
                Want::Ping(patience) => patience,
                _ => LOST_AFTER,
            };
            flight.lost_at = now + patience;
            flight.next_ping = now;
            if let Some((index, c, (_, software))) = next {
                let is_slow = c.feature == f::RGB && c.function == 5 && c.params[..3] == RELEASE;
                flight.next_ping = now
                    + if is_slow {
                        PING_AFTER_LIGHTS
                    } else {
                        PING_AFTER
                    };
                flight.software = software;
                let call = message::call_byte(c.function, software);
                self.asked.sent(index, call, c.params, now);
                if self.guard.changes(&c) {
                    self.asked.changed = now;
                }
                self.send(index, software, c)?;
            }
        }
        let flight = self.flight.as_mut().expect("checked above");
        if now >= flight.lost_at {
            // It may be there. It is our side that does not work.
            return flight
                .unsent
                .take()
                .map_or(Ok(Due::Lost), |e| Err(e.into()));
        }
        if now >= flight.next_ping {
            self.mark = self.mark.wrapping_add(1);
            flight.marks.push(self.mark);
            flight.next_ping = now + PING_EVERY;
            let ping = Call::new(f::ROOT, 1, &[0, 0, self.mark]);
            self.send(0, PING_ID, ping)?;
        }
        let flight = self.flight.as_ref().expect("checked above");
        Ok(Due::At(flight.next_ping.min(flight.lost_at)))
    }

    /// A report that did not get through is like one that the radio lost: a ping finds out soon
    /// whether it was only this one, and then the question is asked again.
    fn send(&mut self, index: u8, software: u8, c: Call) -> Result<()> {
        let sent = self
            .guard
            .send(c.feature, index, c.function, software, &c.params);
        let Some(flight) = &mut self.flight else {
            return sent;
        };
        flight.unsent = match sent {
            Ok(()) => None,
            Err(Error::Io(e)) => {
                flight.next_ping = self.clock.now() + UNREACHABLE_RETRY;
                Some(e)
            }
            Err(e) => return Err(e),
        };
        Ok(())
    }

    fn receive(&mut self, report: &[u8]) -> Result<Option<Message>> {
        let Some(incoming) = message::parse(report, self.guard.device()) else {
            return Ok(None);
        };
        self.last_heard = self.clock.now();
        match incoming {
            Incoming::Unpaired => return Err(Error::Gone),
            Incoming::Link { up: true } => return Ok(Some(self.restarted())),
            Incoming::Link { up: false } => {
                self.forget();
                return Ok(Some(Message::Lost { told: true }));
            }
            Incoming::Event {
                index,
                function,
                params,
            } => {
                let feature = self.sources.get(&index).copied();
                // Solaar `notifications.py:321-333`: "configure me again".
                if (feature, function, params[1]) == (Some(f::WIRELESS), 0, 1) {
                    return Ok(Some(self.restarted()));
                }
                return Ok(Some(Message::Event {
                    feature,
                    function,
                    params,
                }));
            }
            Incoming::Reply {
                index,
                function,
                software,
                params,
            } => {
                let call = message::call_byte(function, software);
                if self.asked.answered(index, call) {
                    return Ok(self.answered(index, call, params));
                }
                let feature = self.sources.get(&index);
                return Ok(feature.map(|feature| Message::Foreign {
                    feature: *feature,
                    function,
                }));
            }
            Incoming::Error { index, call, code } => {
                self.asked.answered(index, call);
                self.refused(index, call, code);
            }
            Incoming::OldError { index, call, code } => {
                self.asked.answered(index, call);
                if self.expects(index, call) || self.expects_pong(index, call) {
                    return Ok(self.old_error(code));
                }
            }
        }
        Ok(None)
    }

    fn restarted(&mut self) -> Message {
        if self.flight.is_some() {
            self.quiet_until = self.clock.now() + DISTURBED;
        }
        self.forget();
        Message::Restarted
    }

    /// Is this the question we are waiting for an answer to?
    fn expects(&self, index: u8, call: u8) -> bool {
        let Some(flight) = &self.flight else {
            return false;
        };
        let (at, function) = match flight.stage {
            Stage::Ping => return false,
            Stage::Locate(_) | Stage::LocateAgain(..) | Stage::Recheck(..) => (0, 0),
            Stage::Confirm { set, .. } => (set, 1),
            Stage::Call(c, index) => (index, c.function),
        };
        let asked = message::call_byte(function, flight.software);
        flight.send_at.is_none() && (index, call) == (at, asked)
    }

    fn expects_pong(&self, index: u8, call: u8) -> bool {
        (index, call) == (0, message::call_byte(1, PING_ID))
            && self.flight.as_ref().is_some_and(|f| !f.marks.is_empty())
    }

    fn answered(&mut self, index: u8, call: u8, params: Params) -> Option<Message> {
        let stage = self.flight.as_ref()?.stage;
        if self.expects_pong(index, call) {
            let flight = self.flight.as_ref()?;
            if !flight.marks.contains(&params[2]) {
                return None;
            }
            self.last_answer = self.clock.now();
            if stage == Stage::Ping {
                self.complete(Ok(params));
            } else {
                // It is there, and the answer we waited for got lost.
                self.answer_lost();
            }
            return None;
        }
        if !self.expects(index, call) {
            return None;
        }
        self.last_answer = self.clock.now();
        match stage {
            Stage::Ping => {}
            Stage::Call(..) => self.complete(Ok(params)),
            Stage::Recheck(id, index) if params[0] == index => {
                self.doubted.remove(&id);
                self.next_stage();
            }
            Stage::Recheck(..) => return Some(self.restarted()),
            Stage::Locate(id) if id == f::FEATURE_SET || params[0] == 0 => {
                self.enter(Stage::LocateAgain(id, params[0]));
            }
            Stage::LocateAgain(id, 0) if params[0] == 0 => {
                self.features.insert(id, None);
                self.next_stage();
            }
            Stage::LocateAgain(feature, index) if params[0] == index => {
                self.enter(Stage::Confirm {
                    feature,
                    index,
                    set: index,
                });
            }
            Stage::LocateAgain(..) => self.restart(),
            Stage::Locate(feature) => match self.features.get(&f::FEATURE_SET) {
                Some(Some(set)) => self.enter(Stage::Confirm {
                    feature,
                    index: params[0],
                    set: *set,
                }),
                _ => self.restart(),
            },
            Stage::Confirm { feature, index, .. } => {
                if params[..2] == feature.to_be_bytes() {
                    self.features.insert(feature, Some(index));
                    self.doubted.remove(&feature);
                    self.sources.insert(index, feature);
                    self.next_stage();
                } else {
                    self.restart();
                }
            }
        }
        None
    }

    /// All our calls set an absolute value or read, so repeating one does no harm. The exception
    /// is `Want::Once`, which `next_stage` ends.
    fn answer_lost(&mut self) {
        self.quiet_until = self.clock.now() + DISTURBED;
        self.doubt();
        let Some(flight) = &mut self.flight else {
            return;
        };
        flight.lost += 1;
        if flight.lost >= LOSSES {
            return self.complete(Err(Error::Timeout));
        }
        self.next_stage();
    }

    fn refused(&mut self, index: u8, call: u8, code: u8) {
        const BAD_INDEX: u8 = 6;
        if !self.expects(index, call) {
            return;
        }
        let flight = self.flight.as_mut().expect("checked by expects");
        let again = !matches!(flight.want, Want::Once(_));
        if code == BUSY && again && usize::from(flight.busy) < BUSY_WAITS.len() {
            let wait = BUSY_WAITS[usize::from(flight.busy)];
            flight.busy += 1;
            flight.send_at = Some(self.clock.now() + wait);
            flight.marks.clear();
        } else if code == BAD_INDEX {
            self.restart();
        } else {
            let request = self.describe();
            self.complete(Err(Error::Device { request, code }));
        }
    }

    /// Codes: Solaar `base.py:841-854` and `hidpp10_constants.py`.
    fn old_error(&mut self, code: u8) -> Option<Message> {
        let flight = self.flight.as_mut()?;
        match code {
            // Connection failed, unknown device, resource error: out of reach.
            4 | 8 | 9 => {
                flight.unreachable += 1;
                if flight.unreachable >= UNREACHABLE_TRIES {
                    self.forget();
                    return Some(Message::Lost { told: false });
                }
                flight.next_ping = self.clock.now() + UNREACHABLE_RETRY;
            }
            1 if flight.stage == Stage::Ping => {
                self.complete(Err(Error::Unsupported("HID++ 2.0".into())));
            }
            _ => {
                let request = self.describe();
                self.complete(Err(Error::Device { request, code }));
            }
        }
        None
    }

    fn describe(&self) -> String {
        match self.flight.as_ref().map(|f| f.want) {
            Some(Want::Call(c) | Want::Once(c)) => {
                format!("feature {:#06x} function {}", c.feature, c.function)
            }
            Some(Want::Find(id)) => format!("feature {id:#06x}"),
            _ => "ping".into(),
        }
    }

    fn complete(&mut self, result: Result<Params>) {
        self.flight = None;
        self.done = Some(result);
    }

    fn enter(&mut self, stage: Stage) {
        let now = self.clock.now();
        if let Some(flight) = &mut self.flight {
            flight.stage = stage;
            flight.send_at = Some(now.max(self.quiet_until));
            flight.marks.clear();
        }
    }

    /// What we believe about the indexes is wrong.
    fn restart(&mut self) {
        self.features.clear();
        let Some(flight) = &mut self.flight else {
            return;
        };
        flight.restarts += 1;
        if flight.restarts > 2 {
            let what = "the mouse contradicts itself about its features".into();
            self.complete(Err(Error::Invalid(what)));
        } else {
            self.next_stage();
        }
    }

    fn next_stage(&mut self) {
        let Some(want) = self.flight.as_ref().map(|f| f.want) else {
            return;
        };
        let feature = match want {
            Want::Ping(_) => return self.enter(Stage::Ping),
            Want::Find(id) => id,
            Want::Call(c) => c.feature,
            // Everything that makes us ask again also makes us doubt where the feature is.
            Want::Once(c) if !self.knows(c.feature) => {
                return self.complete(Err(Error::Timeout));
            }
            Want::Once(c) => c.feature,
        };
        if !self.features.contains_key(&feature) && self.doubted.contains(&f::FEATURE_SET) {
            // The new index would be checked with one that is in doubt.
            self.features.clear();
        }
        if feature != f::ROOT {
            match self.features.get(&f::FEATURE_SET) {
                None => return self.enter(Stage::Locate(f::FEATURE_SET)),
                // Without it no index can be checked, so nothing else is asked.
                Some(None) => {
                    let what = format!("feature {:#06x}", f::FEATURE_SET);
                    return self.complete(Err(Error::Unsupported(what)));
                }
                Some(Some(_)) => {}
            }
        }
        let index = match feature {
            f::ROOT => Some(0),
            id => match self.features.get(&id) {
                None => return self.enter(Stage::Locate(id)),
                Some(index) => *index,
            },
        };
        match (index, want) {
            (None, _) => {
                let what = format!("feature {feature:#06x}");
                self.complete(Err(Error::Unsupported(what)));
            }
            (Some(index), _) if self.doubted.contains(&feature) => {
                self.enter(Stage::Recheck(feature, index));
            }
            (Some(index), Want::Call(c) | Want::Once(c)) => self.enter(Stage::Call(c, index)),
            (Some(_), _) => self.complete(Ok([0; 16])),
        }
    }
}

/// The mice a receiver knows: slot and WPID. Only for a kernel that does not know the receiver and
/// so does not show its mice in sysfs. Reads one register and works while the mice are asleep.
/// Source: Solaar `receiver.py:245-295`.
pub fn paired(transport: Box<dyn Transport>, clock: &dyn Clock) -> Result<Vec<(u8, u16)>> {
    let mut guard = Guard::new(transport, DIRECT);
    let mut read = |first: u8| -> Result<Option<Vec<u8>>> {
        const READ: u8 = 0x83;
        const PAIRING: u8 = 0xB5;
        for _ in 0..2 {
            guard.read_register(READ, PAIRING, first)?;
            let deadline = clock.now() + Duration::from_secs(1);
            while let Some(report) = guard.recv(deadline)? {
                match report.get(1..5) {
                    Some([DIRECT, READ, PAIRING, echo]) if *echo == first => {
                        return Ok(Some(report[4..].to_vec()));
                    }
                    Some([DIRECT, 0x8F, READ, PAIRING]) => return Ok(None),
                    _ => {}
                }
            }
        }
        Err(Error::Timeout)
    };
    let mut found = vec![];
    for slot in 1..=6 {
        if let Some(info) = read(0x20 + slot - 1)?
            && let Some(wpid) = info.get(3..5)
        {
            found.push((slot, u16::from_be_bytes([wpid[0], wpid[1]])));
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratonera_model::clock::FakeClock;

    struct Nothing;
    impl Transport for Nothing {
        fn send(&mut self, _: &[u8]) -> Result<()> {
            panic!("sent something")
        }
        fn recv(&mut self, _: Time) -> Result<Option<Vec<u8>>> {
            Ok(None)
        }
    }

    /// Whoever goes on after an error must not reach a mouse that nobody has recognised yet.
    #[test]
    fn nothing_is_sent_before_an_announcement_is_read() {
        for message in [Message::Restarted, Message::Lost { told: true }] {
            let clock = Arc::new(FakeClock::default());
            let mut link = Link::new(Box::new(Nothing), 1, clock);
            link.backlog.push_back(message);
            assert!(matches!(link.call(f::ROOT, 0, &[]), Err(Error::Offline)));
        }
    }
}
