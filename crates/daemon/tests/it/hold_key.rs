//! A key of the keyboard that opens the second actions, against a made-up desktop: with the whole
//! service, and what the core decides by itself.
use crate::common::*;
use crate::fake_portal::{Kind, Person, Portal};
use crate::shell::{Service, until, use_it, when};
use ratonera_daemon::core::Core;
use ratonera_daemon::orders::hold_key::{Ask, Said};
use ratonera_daemon::orders::{Order, Seen};
use ratonera_daemon::simulated::Simulated;
use ratonera_daemon::store::Store;
use ratonera_daemon::{Command, End, Notice};
use ratonera_fakes::PrivateBus;
use ratonera_fakes::desktop::Program;
use ratonera_input::InputEvent;
use ratonera_ipc::{Client, Fix, KeyToHold, Link, Session, State};
use ratonera_model::clock::FakeClock;
use ratonera_model::ipc::MouseKey;
use ratonera_model::*;
use std::collections::BTreeMap;
use std::sync::Arc;

const F8: u16 = 66;
const F9: u16 = 67;

/// The side button types A, and B as second action.
fn with_key(id: &str, hold_key: Option<u16>) -> Profile {
    Profile {
        shift_buttons: [(ButtonId::Linux(BTN_SIDE), key(B))].into(),
        hold_key,
        ..profile(id, &[(BTN_SIDE, key(A)), (BTN_EXTRA, Action::GShift)])
    }
}

/// "Desktop" and "Game".
fn keys(desktop: Option<u16>, game: Option<u16>) -> Config {
    config(vec![with_key("default", desktop), with_key("game", game)])
}

struct Test {
    service: Service,
    sim: Simulated,
    client: Client,
    portal: Option<Portal>,
}

impl std::ops::Deref for Test {
    type Target = Portal;
    fn deref(&self) -> &Portal {
        self.portal.as_ref().unwrap()
    }
}

impl Test {
    fn new(kind: Kind) -> Self {
        let mut portal = None;
        let (service, sim) = Service::start(|bus, _| portal = Some(Portal::start(bus, kind)));
        let client = service.client();
        Test {
            service,
            sim,
            client,
            portal,
        }
    }

    /// F8 in "Desktop" and nothing in "Game", and the desktop has said yes.
    fn ready() -> Self {
        let test = Self::new(Kind::Kde);
        use_it(&test.client, keys(Some(F8), None));
        test.is(&ready(F8, "F8"));
        test
    }

    fn set(&self, config: Config) {
        use_it(&self.client, config);
    }

    /// For a moment. The mouse is ours again afterwards.
    fn pauses(&self) {
        self.client.pause().unwrap();
        let is_used = |s: &State| s.mice[0].in_use.is_some();
        when(&self.client, "a pause", |s| !is_used(s));
        until("no session", || self.sessions().is_empty());
        self.client.resume().unwrap();
        when(&self.client, "the end of it", is_used);
    }

    /// They read the question first.
    fn refuses(&self, config: Config) {
        self.person(Person::Thinks);
        self.set(config);
        self.is(&KeyToHold::Asking);
        self.person(Person::Refuses);
    }

    fn is(&self, wanted: &KeyToHold) -> State {
        when(&self.client, &format!("{wanted:?}"), |s| {
            s.key_to_hold == *wanted
        })
    }

    /// What the side button types now.
    fn side(&self) -> u16 {
        let side = ButtonId::Linux(BTN_SIDE);
        self.sim.desktop.take();
        self.sim.button(&side, true);
        self.sim.button(&side, false);
        let mut typed = None;
        until("a key", || {
            let frames = self.sim.desktop.take().into_iter();
            let mut events = frames.flat_map(|(_, frame)| frame);
            let is_down = |e: &InputEvent| e.value == 1 && [A, B].contains(&e.code);
            typed = typed.or(events.find(is_down).map(|e| e.code));
            typed.is_some()
        });
        typed.unwrap()
    }

    /// The key goes on another way than the button, so it may come a moment later.
    fn types(&self, key: u16) {
        until(&format!("{key} from the side button"), || {
            self.side() == key
        });
    }
}

fn ready(key: u16, text: &str) -> KeyToHold {
    KeyToHold::Ready([(key, text.into())].into())
}

#[test]
fn the_key_opens_the_second_actions_for_as_long_as_it_is_held() {
    let mut test = Test::new(Kind::Kde);
    // Nobody is asked anything before there is a key. Only whether it is possible.
    test.set(keys(None, None));
    assert_eq!((test.requests(), test.sessions().len()), (0, 0));
    test.set(keys(Some(F8), None));
    test.is(&ready(F8, "F8"));
    assert_eq!(test.questions(), [["hold_F8"]]);
    test.types(A);
    for _ in 0..2 {
        assert!(test.key("F8", true));
        test.types(B);
        assert!(test.key("F8", false));
        test.types(A);
    }
    // The button that is held for them goes on working, and both together too.
    let hold = ButtonId::Linux(BTN_EXTRA);
    test.sim.button(&hold, true);
    test.types(B);
    test.key("F8", true);
    test.sim.button(&hold, false);
    test.types(B);
    test.key("F8", false);
    test.types(A);

    // Taken out of the settings, the desktop has its key again.
    test.set(keys(None, None));
    until("no session", || test.sessions().is_empty());
    test.is(&KeyToHold::Unknown);
    test.service.quit();
}

/// KDE and GNOME know the shortcut the next time, and nobody is asked twice.
#[test]
fn nobody_is_asked_again_after_a_restart_of_the_service() {
    for kind in [Kind::Kde, Kind::Gnome] {
        let bus = PrivateBus::start();
        let portal = Portal::start(&bus, kind);
        let shown = if kind == Kind::Kde { "F8" } else { "Press F8" };
        for _ in 0..2 {
            let us = Us::new(&bus);
            us.ask(&[F8], 0);
            us.hears(&Said::Is(ready(F8, shown)));
            assert_eq!(portal.questions().len(), 1);
        }
    }
}

#[test]
fn a_no_counts_until_the_person_wants_to_be_asked() {
    for kind in [Kind::Kde, Kind::Gnome] {
        let test = Test::new(kind);
        test.refuses(keys(Some(F8), None));
        test.is(&KeyToHold::Refused);
        until("no session", || test.sessions().is_empty());
        // Nothing of all this asks again.
        test.client.choose_profile(Some(&"game".into())).unwrap();
        test.client.choose_profile(None).unwrap();
        test.pauses();
        test.is(&KeyToHold::Refused);
        assert_eq!(test.questions().len(), 1);
        test.types(A);

        test.person(Person::Agrees);
        test.client.fix(Fix::AskForKey).unwrap();
        let shown = if kind == Kind::Kde { "F8" } else { "Press F8" };
        test.is(&ready(F8, shown));
        assert_eq!(test.questions()[1], ["hold_F8_1"]);
        test.key("F8", true);
        test.types(B);
    }
}

/// GNOME refuses all that was asked for together, and KDE gives the new one no key.
#[test]
fn a_no_to_one_key_leaves_the_other_alone() {
    for kind in [Kind::Kde, Kind::Gnome] {
        let test = Test::new(kind);
        test.set(keys(Some(F8), None));
        let f8 = if kind == Kind::Kde { "F8" } else { "Press F8" };
        test.is(&ready(F8, f8));
        test.refuses(keys(Some(F8), Some(F9)));
        let one = KeyToHold::Ready([(F8, f8.into()), (F9, "".into())].into());
        let state = test.is(&one);
        let problem = state.key_to_hold.problem(F9).unwrap();
        assert_eq!(problem, ("No key assigned".into(), true));
        test.key("F8", true);
        test.types(B);
        test.key("F8", false);

        // In its own profile. Only for that one the person is asked again.
        test.client.choose_profile(Some(&"game".into())).unwrap();
        test.person(Person::Agrees);
        test.client.fix(Fix::AskForKey).unwrap();
        let f9 = if kind == Kind::Kde { "F9" } else { "Press F9" };
        let both = KeyToHold::Ready([(F8, f8.into()), (F9, f9.into())].into());
        test.is(&both);
        assert_eq!(test.questions().last().unwrap(), &["hold_F9_1"]);
    }
}

#[test]
fn another_key_is_another_question() {
    let test = Test::ready();
    test.set(keys(Some(F9), None));
    test.is(&ready(F9, "F9"));
    assert_eq!(test.questions(), [["hold_F8"], ["hold_F9"]]);
    assert!(!test.key("F8", true), "the desktop has forgotten it");
    test.key("F9", true);
    test.types(B);
}

#[test]
fn the_person_chooses_another_one_in_the_desktop() {
    let test = Test::new(Kind::Kde);
    test.person(Person::Chooses("F9"));
    test.set(keys(Some(F8), None));
    let state = test.is(&ready(F8, "F9"));
    assert_eq!(state.key_to_hold.name(F8), "F9");
    test.key("F9", true);
    test.types(B);
    test.key("F9", false);
    test.assign("Pause");
    test.is(&ready(F8, "Pause"));
    // None at all: that is no refusal, and asking again helps.
    test.assign("");
    test.is(&ready(F8, ""));
    test.person(Person::Agrees);
    test.client.fix(Fix::AskForKey).unwrap();
    test.is(&ready(F8, "F8"));
    assert_eq!(test.questions().len(), 2);
}

/// The window of the desktop is in front then, so the profile can change under it.
#[test]
fn a_question_stays_open_while_the_profile_changes() {
    let test = Test::new(Kind::Kde);
    test.person(Person::Thinks);
    test.client
        .choose_profile(Some(&"game".into()))
        .unwrap_err();
    test.set(keys(None, Some(F8)));
    assert_eq!(test.questions().len(), 0, "not needed now");
    test.client.choose_profile(Some(&"game".into())).unwrap();
    test.is(&KeyToHold::Asking);
    test.client.choose_profile(None).unwrap();
    when(&test.client, "the usual one", |s| s.profile.id == DESKTOP);
    assert!(test.is_asking());
    test.person(Person::Agrees);
    // It is not needed now.
    until("no session", || test.sessions().is_empty());
    test.client.choose_profile(Some(&"game".into())).unwrap();
    test.is(&ready(F8, "F8"));
    assert_eq!(test.questions().len(), 1);

    // Taken back in our window, the question goes away.
    test.person(Person::Thinks);
    test.set(keys(None, Some(F9)));
    test.is(&KeyToHold::Asking);
    test.set(keys(None, None));
    until("no question", || !test.is_asking());
    test.is(&KeyToHold::Unknown);

    // And with a pause.
    test.set(keys(None, Some(F8)));
    test.is(&KeyToHold::Asking);
    test.client.pause().unwrap();
    until("no question", || !test.is_asking());
}

/// Its release is told to nobody, because the desktop is not asked any more.
#[test]
fn let_go_in_a_profile_without_a_key() {
    let test = Test::ready();
    test.key("F8", true);
    test.types(B);
    test.client.choose_profile(Some(&"game".into())).unwrap();
    until("no session", || test.sessions().is_empty());
    assert!(!test.key("F8", false));
    test.client.choose_profile(None).unwrap();
    test.is(&ready(F8, "F8"));
    test.types(A);
}

#[test]
fn only_while_the_profile_in_use_has_one() {
    let test = Test::new(Kind::Kde);
    test.set(keys(Some(F8), Some(F9)));
    let both = KeyToHold::Ready([(F8, "F8".into()), (F9, "F9".into())].into());
    test.is(&both);
    assert_eq!(test.questions(), [["hold_F8", "hold_F9"]], "one question");
    // Each profile has its own, and a key that is held stays held.
    test.key("F9", true);
    test.types(A);
    test.client.choose_profile(Some(&"game".into())).unwrap();
    test.types(B);
    test.key("F9", false);
    test.key("F8", true);
    test.types(A);

    test.pauses();
    test.is(&both);
    // It was held before the pause, and nobody knows whether it still is.
    test.types(A);
    test.client.choose_profile(None).unwrap();
    test.types(A);
    assert_eq!(test.questions().len(), 1);
}

#[test]
fn the_desktop_goes_away_while_the_key_is_held() {
    let mut test = Test::ready();
    test.key("F8", true);
    test.types(B);
    let starts = test.portal.take().unwrap().crashes();
    // Said, with a click that helps.
    test.is(&KeyToHold::Silent);
    test.types(A);
    test.portal = Some(starts(&test.service.bus));
    test.is(&ready(F8, "F8"));
    test.key("F8", true);
    test.types(B);
    // This time it only ends the session, and we ask for another one.
    test.closes();
    test.types(A);
    test.is(&ready(F8, "F8"));
    test.key("F8", true);
    test.types(B);
    assert_eq!(test.questions().len(), 1);
}

#[test]
fn a_mouse_is_unplugged_while_the_key_is_held() {
    let test = Test::ready();
    let second = Simulated::any_brand();
    test.service.plugs.plug("2", &second);
    when(&test.client, "the second", |s| s.mice.len() == 2);
    test.key("F8", true);
    test.types(B);
    test.service.plugs.unplug("1");
    when(&test.client, "one mouse", |s| s.mice.len() == 1);
    // The other mouse has nothing to do with the key.
    until("no session", || test.sessions().is_empty());
    test.service.plugs.plug("3", &test.sim);
    test.is(&ready(F8, "F8"));
    let used = |s: &State| s.mice.get(1).is_some_and(|m| m.in_use.is_some());
    when(&test.client, "it is back", used);
    test.types(A);
    test.key("F8", true);
    test.types(B);
    assert_eq!(test.questions().len(), 1);
}

#[test]
fn a_desktop_that_cannot_do_it() {
    // Known before anybody has chosen a key, so that the window offers none.
    let test = Test::new(Kind::NoShortcuts);
    test.is(&KeyToHold::NotHere);
    test.set(keys(Some(F8), None));
    test.is(&KeyToHold::NotHere);
    let hold = ButtonId::Linux(BTN_EXTRA);
    test.sim.button(&hold, true);
    test.types(B);

    // No portal at all, and one that comes later.
    let (service, _sim) = Service::start(|_, _| {});
    let client = service.client();
    let not_here = |s: &State| s.key_to_hold == KeyToHold::NotHere;
    when(&client, "no portal", not_here);
    use_it(&client, keys(Some(F8), None));
    when(&client, "still none", not_here);
    let _portal = Portal::start(&service.bus, Kind::Kde);
    when(&client, "the key", |s| s.key_to_hold == ready(F8, "F8"));
}

#[test]
fn hyprland_and_older_portals() {
    let test = Test::new(Kind::Hyprland);
    test.set(keys(Some(F8), None));
    let name = "io.github.ratonera:hold_F8";
    let state = test.is(&KeyToHold::ByHand([(F8, name.into())].into()));
    let (why, helps) = state.key_to_hold.problem(F8).unwrap();
    assert!(why.contains(name) && !helps);
    test.key("F8", true);
    test.types(B);
    // They have done it.
    let state = test.is(&KeyToHold::ByHand([].into()));
    assert_eq!(state.key_to_hold.problem(F8), None);
    test.pauses();
    test.is(&KeyToHold::ByHand([].into()));

    let test = Test::new(Kind::Old);
    test.set(keys(Some(F8), None));
    test.is(&ready(F8, "F8"));

    let test = Test::new(Kind::NoDesktopFile);
    test.set(keys(Some(F8), None));
    test.is(&KeyToHold::Silent);
    test.types(A);
}

/// Only the task that talks to the desktop.
struct Us {
    program: Program,
    ask: tokio::sync::mpsc::UnboundedSender<Ask>,
    said: Arc<std::sync::Mutex<Vec<Said>>>,
}

impl Us {
    fn new(bus: &PrivateBus) -> Self {
        let program = Program::start(bus);
        let (ask, asked) = tokio::sync::mpsc::unbounded_channel();
        let said = Arc::<std::sync::Mutex<Vec<Said>>>::default();
        let to = said.clone();
        let tell = move |what| to.lock().unwrap().push(what);
        let address = bus.socket().to_owned();
        let connect = move || {
            let address = address.clone();
            async move {
                let builder = zbus::connection::Builder::address(address.as_str()).ok()?;
                // It is asked again soon after it has failed.
                let builder = builder.method_timeout(std::time::Duration::from_millis(20));
                builder.build().await.ok()
            }
        };
        let run = ratonera_daemon::desktop::hold_key::run;
        program.spawn(run(program.bus.clone(), connect, asked, tell));
        Us { program, ask, said }
    }

    fn ask(&self, keys: &[u16], round: u32) {
        let keys = keys.iter().map(|key| (*key, round)).collect();
        self.ask.send(Ask::Keys(keys)).unwrap();
    }

    fn hears(&self, what: &Said) {
        let has = || self.said.lock().unwrap().contains(what);
        until(&format!("{what:?}"), has);
        self.said.lock().unwrap().clear();
    }
}

/// The portal answers as GNOME does after a no, but nobody was asked.
#[test]
fn a_desktop_that_fails_is_no_refusal() {
    let bus = PrivateBus::start();
    let portal = Portal::start(&bus, Kind::Gnome);
    portal.person(Person::Fails);
    let us = Us::new(&bus);
    us.ask(&[F8], 0);
    us.hears(&Said::Is(KeyToHold::Silent));
    portal.person(Person::Agrees);
    us.hears(&Said::Is(ready(F8, "Press F8")));
}

/// The number of attempts is only for one failure after the other.
#[test]
fn a_session_that_ends_now_and_then() {
    let bus = PrivateBus::start();
    let portal = Portal::start(&bus, Kind::Kde);
    let us = Us::new(&bus);
    us.ask(&[F8], 0);
    for _ in 0..8 {
        us.hears(&Said::Is(ready(F8, "F8")));
        portal.closes();
    }
}

/// Another program that knows our session and the name of our shortcut.
#[test]
fn only_the_desktop_is_believed() {
    let bus = PrivateBus::start();
    let portal = Portal::start(&bus, Kind::Kde);
    let us = Us::new(&bus);
    us.ask(&[F8], 0);
    us.hears(&Said::Is(ready(F8, "F8")));
    let liar = Program::start(&bus);
    let (session, who) = portal.session();
    let about = || std::collections::HashMap::<&str, zbus::zvariant::Value<'_>>::new();
    let of = "org.freedesktop.portal.GlobalShortcuts";
    let body = (&session, "hold_F8", 7u64, about());
    let path = "/org/freedesktop/portal/desktop";
    let who = Some(&*who);
    let lie = liar.bus.emit_signal(who, path, of, "Activated", &body);
    liar.wait(lie).unwrap();
    let of = "org.freedesktop.portal.Session";
    let body = (about(),);
    let lie = (liar.bus).emit_signal(who, &session, of, "Closed", &body);
    liar.wait(lie).unwrap();
    portal.key("F8", true);
    until("the key", || !us.said.lock().unwrap().is_empty());
    portal.key("F8", false);
    until("its end", || {
        us.said.lock().unwrap().contains(&Said::Key(F8, false))
    });
    let said = [Said::Key(F8, true), Said::Key(F8, false)];
    assert_eq!(*us.said.lock().unwrap(), said);
    let _ = &us.program;
}

/// The keys, and how often each was asked for anew.
type Asked = BTreeMap<u16, u32>;

/// Without any desktop: the core of the service.
struct Decides {
    clock: Arc<FakeClock>,
    core: Core,
    dir: Dir,
}

impl Decides {
    fn on(dir: Dir) -> Self {
        let store = Store::new(&dir.0.join("config"), &dir.0.join("state"));
        let clock = Arc::new(FakeClock::default());
        let core = Core::new(clock.clone(), store);
        let mut us = Decides { clock, core, dir };
        us.core.seen(vec![seen("1", "x")]);
        us
    }

    /// The desktop has said so, and what it is asked then.
    fn is(&mut self, what: KeyToHold) -> Vec<Asked> {
        self.core.key_said(Said::Is(what));
        self.asks()
    }

    fn set(&mut self, config: Config) {
        let revision = self.core.state().revision;
        let settings = document("usb-1234-5678", config);
        self.core.set_settings(revision, settings).unwrap();
    }

    /// What the desktop was asked, as far as it is about keys.
    fn asks(&mut self) -> Vec<Asked> {
        let orders = self.core.take_orders().into_iter();
        let ask = |order| match order {
            Order::HoldKey(Ask::Keys(keys)) => Some(keys),
            _ => None,
        };
        orders.filter_map(ask).collect()
    }

    fn moves(&mut self) -> Vec<(MouseKey, u16, bool)> {
        let orders = self.core.take_orders().into_iter();
        let moved = |order| match order {
            Order::Send(mouse, Command::HoldKey(key, down)) => Some((mouse, key, down)),
            _ => None,
        };
        orders.filter_map(moved).collect()
    }
}

fn seen(place: &str, node: &str) -> Seen {
    Seen {
        nodes: vec![node.into()],
        ..Simulated::any_brand().seen(place)
    }
}

#[test]
fn a_no_is_remembered_by_the_next_service() {
    let mut us = Decides::on(Dir::new());
    us.set(keys(Some(F8), None));
    assert_eq!(us.asks(), [[(F8, 0)].into()]);
    assert_eq!(us.is(KeyToHold::Refused), [[].into()]);
    let mut us = Decides::on(us.dir);
    assert_eq!(us.core.state().key_to_hold, KeyToHold::Refused);
    assert_eq!(us.asks(), []);
    // Another key, and the first one again, are new questions.
    us.set(keys(Some(F9), None));
    assert_eq!(us.asks(), [[(F9, 0)].into()]);
    us.set(keys(Some(F8), None));
    assert_eq!(us.asks(), [[(F8, 1)].into()]);
    us.core.key_said(Said::Is(KeyToHold::Silent));
    us.core.fix(Fix::AskForKey).unwrap();
    assert_eq!(us.asks(), [[(F8, 1)].into()], "nobody has said no");
}

/// GNOME refuses all of them together.
#[test]
fn a_no_to_a_new_key_is_none_to_the_old_one() {
    let mut us = Decides::on(Dir::new());
    us.set(keys(Some(F8), None));
    us.is(ready(F8, "Press F8"));
    // Also by the next service, which has not needed it yet.
    let mut us = Decides::on(us.dir);
    us.core.take_orders();
    us.set(keys(Some(F8), Some(F9)));
    assert_eq!(us.asks(), [[(F8, 0), (F9, 0)].into()]);
    assert_eq!(us.is(KeyToHold::Refused), [[(F8, 0)].into()]);
    us.is(ready(F8, "Press F8"));
    us.set(keys(Some(F8), None));
    assert_eq!(us.asks(), []);
    us.set(keys(Some(F8), Some(F9)));
    assert_eq!(us.asks(), [[(F8, 0), (F9, 1)].into()]);
}

/// Nobody can use its buttons, so its key stays with the other programs.
#[test]
fn a_mouse_that_may_not_be_used_needs_no_key() {
    let mut us = Decides::on(Dir::new());
    us.set(keys(Some(F8), None));
    us.is(ready(F8, "F8"));
    us.core.seen(vec![]);
    assert_eq!(us.asks(), [[].into()]);
    for link in [Link::NoPermission, Link::AsksFirst] {
        us.core.seen(vec![Seen {
            link,
            ..seen("1", "x")
        }]);
        assert_eq!(us.asks(), [], "{link:?}");
    }
    us.core.seen(vec![seen("1", "x")]);
    assert_eq!(us.asks(), [[(F8, 0)].into()]);
    us.is(ready(F8, "F8"));

    // One that cannot be opened for a moment has its key again afterwards.
    let ended = Notice::Ended(End::Failed("it is in use".into()));
    us.core.noticed(MouseKey(2), 1, ended);
    assert_eq!(us.asks(), [[].into()]);
    us.clock.advance(std::time::Duration::from_secs(1));
    us.core.tick();
    assert_eq!(us.asks(), [[(F8, 0)].into()]);
}

/// It does not say that it has a key, so the first press does.
#[test]
fn a_key_that_was_assigned_by_hand() {
    let by_hand = |keys: &[(u16, &str)]| {
        let keys = keys.iter().map(|(key, name)| (*key, (*name).into()));
        KeyToHold::ByHand(keys.collect())
    };
    let mut us = Decides::on(Dir::new());
    us.set(keys(Some(F8), Some(F9)));
    us.is(by_hand(&[(F8, "a"), (F9, "b")]));
    assert!(us.core.state().key_to_hold.problem(F8).is_some());
    us.core.key_said(Said::Key(F8, true));
    assert_eq!(us.core.state().key_to_hold, by_hand(&[(F9, "b")]));
    // Known the next time too.
    let mut us = Decides::on(us.dir);
    us.is(by_hand(&[(F8, "a"), (F9, "b")]));
    assert_eq!(us.core.state().key_to_hold, by_hand(&[(F9, "b")]));
}

#[test]
fn every_mouse_hears_of_the_key_and_no_other_key_is_passed_on() {
    let mut us = Decides::on(Dir::new());
    us.core.seen(vec![seen("1", "x"), seen("2", "y")]);
    us.set(keys(Some(F8), None));
    us.core.take_orders();
    us.core.key_said(Said::Is(ready(F8, "F8")));
    us.core.key_said(Said::Key(F8, true));
    let [one, two] = [MouseKey(1), MouseKey(2)];
    assert_eq!(us.moves(), [(one, F8, true), (two, F8, true)]);
    us.core.key_said(Said::Key(F9, true));
    assert_eq!(us.moves(), []);
    // Whatever the desktop says about the keys anew, none is down.
    us.core.key_said(Said::Is(ready(F8, "F9")));
    assert_eq!(us.moves(), [(one, F8, false), (two, F8, false)]);
    us.core.key_said(Said::Key(F8, true));
    us.core.take_orders();
    us.core.pause(true);
    // By then the mice are given back, and one that was on its way comes too late.
    assert_eq!(us.asks(), [[].into()]);
    us.core.key_said(Said::Key(F8, true));
    assert_eq!(us.moves(), []);
}

/// Somebody has written it into the file by hand, for a mouse that is not here.
#[test]
fn a_key_that_nobody_may_ask_for() {
    let mut us = Decides::on(Dir::new());
    let mut settings = document("usb-1234-5678", keys(Some(F8), None));
    settings.change("usb-0001-0001", &DESKTOP).hold_key = Some(A);
    let revision = us.core.state().revision;
    us.core.set_settings(revision, settings).unwrap();
    assert_eq!(us.asks(), [[(F8, 0)].into()]);
}

/// With both ways to drive a mouse, and the same after the screen was locked.
#[test]
fn a_mouse_of_any_brand_hears_it_too() {
    let dir = Dir::new();
    for sim in [Simulated::any_brand(), g502(telling(true), &dir)] {
        let mut desk = Desk::start(sim, Some(keys(Some(F8), None)));
        let types = |desk: &mut Desk| {
            desk.received();
            desk.click(BTN_SIDE);
            let is_down = |e: &InputEvent| e.value == 1 && [A, B].contains(&e.code);
            let events = desk.received().into_iter().map(|(_, e)| e);
            events.filter(is_down).map(|e| e.code).collect::<Vec<_>>()
        };
        assert_eq!(types(&mut desk), [A]);
        desk.send(Command::HoldKey(F8, true));
        assert_eq!(types(&mut desk), [B]);
        desk.send(Command::Lock(true));
        desk.send(Command::Lock(false));
        assert_eq!(types(&mut desk), [A]);
        desk.stop();
    }
}
