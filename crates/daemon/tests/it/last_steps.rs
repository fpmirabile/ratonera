//! The DPI step that a button chose last in each profile, and whose profiles the button for the next
//! one goes through.
use crate::common::*;
use crate::contract::Computer;
use crate::shell::{Service, until, when};
use ratonera_daemon::core::Core;
use ratonera_daemon::orders::{Order, Rest, Seen};
use ratonera_daemon::simulated::Simulated;
use ratonera_daemon::store::Store;
use ratonera_daemon::{Command, End, Notice, Status};
use ratonera_ipc::contract::World;
use ratonera_ipc::{Error, Host, MouseState, Session};
use ratonera_model::ipc::MouseKey;
use ratonera_model::{
    Action, BTN_EXTRA, ButtonId, DESKTOP, DpiSettings, LastStep, LastSteps, Path, ProfileId,
    Settings, device,
};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;

const G502: MouseKey = MouseKey(1);
const MODEL: &str = "g502-x-plus";
/// The button behind the wheel, whose own work is the next profile.
const NEXT: &str = "profile_cycle";

struct Desk {
    world: Computer,
    session: Box<dyn Session>,
}

impl Desk {
    /// With a G502 X PLUS and a mouse of any brand, of which nothing is changed.
    fn new() -> Self {
        Self::at(Computer::new())
    }

    fn at(world: Computer) -> Self {
        let session = Host::connect(&world, Box::new(|_| {}));
        World::pass(&world, 10 * S);
        Desk { world, session }
    }

    /// "Desktop" has steps in the settings, "Factorio" has the mouse's own.
    fn in_use() -> Self {
        let desk = Desk::new();
        desk.set(|s| {
            add(s, "factorio");
            s.change(MODEL, &DESKTOP).dpi = Some(steps(&[800, 1600, 3200]));
            s.change(MODEL, &"factorio".into()).dpi = None;
        });
        desk
    }

    /// The service ends, and another one starts.
    fn restarted(self) -> Self {
        self.with_another(true, |_| {})
    }

    /// It `ends` as it should, or is killed. `meanwhile` gets the folder of the files.
    fn with_another(self, ends: bool, meanwhile: impl FnOnce(&std::path::Path)) -> Self {
        drop(self.session);
        if ends {
            self.world.shared.stop();
            self.world.settle();
        }
        let (sims, dir) = {
            let mut desk = self.world.desk.lock().unwrap();
            let dir = std::mem::replace(&mut desk.dir, Dir::new());
            (std::mem::take(&mut desk.sims), dir)
        };
        meanwhile(&dir.0);
        Self::at(Computer::with(sims, dir))
    }

    fn set(&self, change: impl FnOnce(&mut Settings)) {
        let (revision, mut settings) = self.session.settings().unwrap();
        change(&mut settings);
        self.session.set_settings(revision, settings).unwrap();
        World::pass(&self.world, 5 * S);
    }

    fn press(&self, id: &str) {
        self.press_on(G502, id);
    }

    fn press_on(&self, mouse: MouseKey, id: &str) {
        self.world.button(mouse, &id.into(), true);
        self.world.button(mouse, &id.into(), false);
        World::pass(&self.world, S);
    }

    fn mouse(&self, key: MouseKey) -> MouseState {
        let mice = self.world.state().mice.into_iter();
        { mice }.find(|m| m.key == key).unwrap()
    }

    /// What the service says, and what the hand feels.
    fn dpi(&self) -> u16 {
        self.dpi_of(G502)
    }

    fn dpi_of(&self, key: MouseKey) -> u16 {
        let said = self.mouse(key).speed.dpi;
        assert_eq!(said, Some(logitech(&self.world.sim(key)).dpi()));
        said.unwrap()
    }

    fn profile(&self) -> String {
        self.world.state().profile.id.to_string()
    }

    fn shown(&self) -> Vec<String> {
        std::mem::take(&mut self.world.desk.lock().unwrap().shown)
    }

    fn file(&self) -> PathBuf {
        self.world.dir().join("state/dpi-steps.toml")
    }
}

fn steps(stages: &[u16]) -> DpiSettings {
    DpiSettings {
        stages: stages.into(),
        active: 0,
        shift: 400,
    }
}

/// A profile, of which no mouse has anything.
fn add(settings: &mut Settings, id: &str) {
    let mut new = settings.profiles[0].clone();
    (new.id, new.name) = (id.into(), id[..1].to_uppercase() + &id[1..]);
    settings.profiles.push(new);
}

/// What the person saw first: the mouse is not ours, and goes through profiles that are stored in it.
/// Each begins with its own step.
#[test]
fn a_mouse_of_which_nothing_is_changed_goes_through_its_own_profiles() {
    let desk = Desk::new();
    let begins = desk.dpi();
    desk.press("dpi_up");
    assert!(desk.dpi() > begins);
    let mouse = desk.world.sim(G502);
    assert_eq!(logitech(&mouse).profile(), 1);
    desk.press(NEXT);
    assert_eq!(logitech(&mouse).profile(), 2);
    assert_eq!(desk.dpi(), begins);
    assert_eq!(desk.profile(), DESKTOP.as_str());
    assert!(logitech(&mouse).is_on_its_own());
    // The window can say it, and of the other mouse there is nothing to say.
    assert!(desk.mouse(G502).own_profiles);
    let other = desk.world.state().mice.remove(1);
    assert!(!other.own_profiles);
    desk.set(|s| s.change(MODEL, &DESKTOP).report_rate_hz = Some(500));
    assert!(!desk.mouse(G502).own_profiles);
    desk.session.pause().unwrap();
    assert!(desk.mouse(G502).own_profiles);
}

/// There is nowhere to go, so nothing changes.
#[test]
fn the_only_profile_stays_and_so_does_its_step() {
    let desk = Desk::new();
    // Its own button, and one that got the same work.
    desk.set(|s| {
        let part = s.change(MODEL, &DESKTOP);
        part.buttons.insert("forward".into(), Action::NextProfile);
    });
    desk.press("dpi_up");
    let chosen = desk.dpi();
    desk.shown();
    for button in [NEXT, "forward", NEXT] {
        desk.press(button);
        assert_eq!(
            (desk.dpi(), desk.profile().as_str()),
            (chosen, DESKTOP.as_str())
        );
    }
    // A mouse of any brand.
    let other = desk.world.state().mice.remove(1);
    desk.set(|s| {
        let part = s.change(&other.mouse.model(), &DESKTOP);
        part.buttons
            .insert(ButtonId::Linux(BTN_EXTRA), Action::NextProfile);
    });
    assert_eq!(desk.mouse(other.key).in_use, Some(Path::Generic));
    desk.world.has_acted();
    for down in [true, false] {
        desk.world
            .button(other.key, &ButtonId::Linux(BTN_EXTRA), down);
    }
    assert!(!desk.world.has_acted());
    assert_eq!(
        (desk.dpi(), desk.profile().as_str()),
        (chosen, DESKTOP.as_str())
    );
    assert_eq!(desk.shown(), [""; 0]);
}

/// Nothing is set for the mouse in any of them.
#[test]
fn a_second_profile_is_enough_to_go_through_ours() {
    let desk = Desk::new();
    desk.set(|s| add(s, "factorio"));
    let mouse = desk.mouse(G502);
    assert!(mouse.configured && !mouse.own_profiles);
    assert_eq!(mouse.in_use, Some(Path::Native));
    for id in ["factorio", DESKTOP.as_str(), "factorio"] {
        desk.press(NEXT);
        assert_eq!(desk.profile(), id);
    }
    // A mouse without such a button is left alone.
    let other = desk.world.state().mice.remove(1);
    assert!(!other.configured && other.in_use.is_none());

    // Given back is given back, also after the next start.
    desk.session.give_back(G502).unwrap();
    World::pass(&desk.world, 10 * S);
    let is_free = |desk: &Desk| {
        let mouse = desk.mouse(G502);
        assert!(!mouse.configured && mouse.in_use.is_none() && mouse.own_profiles);
        assert!(logitech(&desk.world.sim(G502)).is_on_its_own());
    };
    is_free(&desk);
    let desk = desk.restarted();
    is_free(&desk);
    // Until something is set for it, and from then on as before.
    desk.set(|s| s.change(MODEL, &"factorio".into()).dpi = Some(steps(&[1000])));
    desk.set(|s| s.follow(MODEL, &"factorio".into()));
    assert!(desk.mouse(G502).configured);
    desk.press(NEXT);
    assert_eq!(desk.profile(), "factorio");
    // Without the second one the mouse has its own work again.
    desk.set(|s| s.remove_profile(&"factorio".into()));
    is_free(&desk);
}

#[test]
fn each_profile_keeps_its_step() {
    let desk = Desk::in_use();
    desk.press("dpi_up");
    assert_eq!(desk.dpi(), 1600);
    desk.press(NEXT);
    let begins = desk.dpi();
    desk.press("dpi_up");
    desk.press("dpi_up");
    let own = desk.dpi();
    assert!(own > begins && own != 1600);
    desk.shown();
    for _ in 0..10 {
        desk.press(NEXT);
        assert_eq!(
            (desk.profile().as_str(), desk.dpi()),
            (DESKTOP.as_str(), 1600)
        );
        // On the screen with its step.
        assert_eq!(desk.shown(), ["Desktop · 1600 DPI"]);
        desk.press(NEXT);
        assert_eq!((desk.profile().as_str(), desk.dpi()), ("factorio", own));
        assert_eq!(desk.shown(), [format!("Factorio · {own} DPI")]);
    }
    // The window chooses a profile, too, which is no news on the screen.
    desk.session.choose_profile(Some(&DESKTOP)).unwrap();
    World::pass(&desk.world, S);
    assert_eq!(desk.dpi(), 1600);
    assert_eq!(desk.shown(), [""; 0]);
}

/// Whatever ends in between.
#[test]
fn it_outlasts_everything_that_ends() {
    let mut desk = Desk::in_use();
    desk.press(NEXT);
    desk.press("dpi_up");
    let own = desk.dpi();
    desk.press(NEXT);
    desk.press("dpi_up");
    let is_as_before = |desk: &Desk, after: &str| {
        for (id, dpi) in [("factorio".into(), own), (DESKTOP, 1600)] {
            desk.session.choose_profile(Some(&id)).unwrap();
            World::pass(&desk.world, S);
            assert_eq!(desk.dpi(), dpi, "{id} after {after}");
        }
        assert_eq!(desk.shown(), [""; 0], "after {after}");
    };
    desk.shown();
    is_as_before(&desk, "nothing");
    desk.world.switch(G502, false);
    desk.world.switch(G502, true);
    is_as_before(&desk, "switching off");
    for on in [true, false] {
        desk.world.shared.with(|core| core.rest(Rest::Sleep, on));
        World::pass(&desk.world, 10 * S);
    }
    is_as_before(&desk, "the sleep of the computer");
    desk.session.pause().unwrap();
    World::pass(&desk.world, 5 * S);
    desk.session.resume().unwrap();
    World::pass(&desk.world, 5 * S);
    is_as_before(&desk, "a pause");
    // Unless a button chose another one meanwhile, where the mouse goes through the same steps.
    desk.session
        .choose_profile(Some(&"factorio".into()))
        .unwrap();
    desk.session.pause().unwrap();
    World::pass(&desk.world, 5 * S);
    desk.press("dpi_up");
    desk.press("dpi_up");
    let later = desk.dpi();
    assert!(later > own);
    desk.session.resume().unwrap();
    World::pass(&desk.world, 5 * S);
    assert_eq!(desk.dpi(), later);
    desk.press("dpi_down");
    desk.shown();
    is_as_before(&desk, "a press meanwhile");
    // The receiver goes and comes back, at another place.
    let gone = desk.world.desk.lock().unwrap().sims.remove("a");
    desk.world.look();
    { desk.world.desk.lock().unwrap() }
        .sims
        .insert("c".into(), gone.unwrap());
    desk.world.look();
    World::pass(&desk.world, 10 * S);
    let key = |desk: &Desk| {
        let mice = desk.world.state().mice.into_iter();
        { mice }.find(|m| m.own_dpi.is_some()).unwrap().key
    };
    assert_ne!(key(&desk), G502);
    assert_eq!(desk.dpi_of(key(&desk)), 1600);
    // The service, or the whole computer.
    desk = desk.restarted();
    let mouse = key(&desk);
    assert_eq!(desk.dpi_of(mouse), 1600);
    desk.press_on(mouse, NEXT);
    assert_eq!(desk.shown(), [format!("Factorio · {own} DPI")]);
    assert_eq!(desk.dpi_of(mouse), own);
    // It is killed. What was chosen long before is on the disk all the same.
    World::pass(&desk.world, 60 * S);
    desk = desk.with_another(false, |_| {});
    let mouse = key(&desk);
    assert_eq!(desk.dpi_of(mouse), 1600);
    desk.press_on(mouse, NEXT);
    assert_eq!(desk.dpi_of(mouse), own);
}

/// What a person chooses there is a choice like a press, and the later one counts.
#[test]
fn other_settings() {
    let with = |stages: &[u16], active| DpiSettings {
        active,
        ..steps(stages)
    };
    for (settings, dpi) in [
        (with(&[800, 1600, 2400, 3200], 0), 1600),
        (with(&[800, 1700, 3200], 0), 800),
        (with(&[800, 1600, 3200], 2), 3200),
    ] {
        for is_running in [true, false] {
            let mut desk = Desk::in_use();
            desk.press("dpi_up");
            desk.press(NEXT);
            desk.press("dpi_up");
            let own = desk.dpi();
            let change = |s: &mut Settings| {
                s.change(MODEL, &DESKTOP).dpi = Some(settings.clone());
            };
            if is_running {
                desk.set(change);
            } else {
                // By hand, while nobody looks.
                let mut all = desk.session.settings().unwrap().1;
                change(&mut all);
                desk = desk.with_another(true, |dir| {
                    let text = toml::to_string_pretty(&all).unwrap();
                    fs::write(dir.join("config/settings.toml"), text).unwrap();
                });
            }
            desk.session.choose_profile(Some(&DESKTOP)).unwrap();
            World::pass(&desk.world, S);
            assert_eq!(desk.dpi(), dpi, "{settings:?}, {is_running}");
            desk.session
                .choose_profile(Some(&"factorio".into()))
                .unwrap();
            World::pass(&desk.world, S);
            assert_eq!(desk.dpi(), own, "nothing was changed there");
            // Back to the first ones: what was forgotten does not come back.
            desk.set(|s| s.change(MODEL, &DESKTOP).dpi = Some(steps(&[800, 1600, 3200])));
            desk.session.choose_profile(Some(&DESKTOP)).unwrap();
            World::pass(&desk.world, S);
            assert_eq!(desk.dpi(), if dpi == 1600 { 1600 } else { 800 });
        }
    }
    // The step of the settings, clicked in the window. The other profile keeps its own.
    let desk = Desk::in_use();
    desk.press(NEXT);
    desk.press("dpi_up");
    let own = desk.dpi();
    desk.press(NEXT);
    desk.press("dpi_up");
    // The mouse is not told of another name, and has to take its settings for the same all the same.
    desk.set(|s| s.profiles[0].name = "Home".into());
    desk.session.use_saved_dpi(G502).unwrap();
    World::pass(&desk.world, S);
    assert_eq!(desk.dpi(), 800);
    desk.press(NEXT);
    assert_eq!(desk.dpi(), own);
    // Whoever tries something else in a preview and leaves it has lost nothing.
    desk.press(NEXT);
    desk.press("dpi_up");
    let mut all = desk.session.settings().unwrap().1;
    all.change(MODEL, &DESKTOP).dpi = Some(steps(&[1000, 2000]));
    desk.session.preview(all).unwrap();
    World::pass(&desk.world, S);
    assert_eq!(desk.dpi(), 1000);
    desk.session.end_preview().unwrap();
    World::pass(&desk.world, S);
    assert_eq!(desk.dpi(), 1600);
    // Given back is given back.
    desk.session.give_back(G502).unwrap();
    World::pass(&desk.world, 10 * S);
    let desk = desk.restarted();
    desk.set(|s| s.change(MODEL, &DESKTOP).dpi = Some(steps(&[800, 1600, 3200])));
    assert_eq!(desk.dpi(), 800);
}

#[test]
fn precision_is_no_step() {
    let desk = Desk::in_use();
    desk.press("dpi_up");
    desk.world.button(G502, &"dpi_shift".into(), true);
    World::pass(&desk.world, S);
    assert_eq!(desk.dpi(), 400);
    let desk = desk.restarted();
    assert_eq!(desk.dpi(), 1600);
    assert!(!fs::read_to_string(desk.file()).unwrap().contains("400"));
}

#[test]
fn two_mice() {
    let mut spec = device::named(MODEL).unwrap();
    spec.id = "another".into();
    spec.matches.usb = vec!["046d:0bad".into()];
    spec.matches.receiver = vec!["046d:0bad".into()];
    let dir = Dir::new();
    let sims = [
        ("a", g502(telling(true), &dir)),
        ("b", Simulated::logitech(spec, telling(true), &dir.0)),
    ];
    let sims = sims.map(|(place, sim)| (place.to_owned(), sim)).into();
    let desk = Desk::at(Computer::with(sims, dir));
    let other = MouseKey(2);
    desk.set(|s| {
        add(s, "factorio");
        for model in [MODEL, "another"] {
            s.change(model, &DESKTOP).dpi = Some(steps(&[800, 1600, 3200]));
        }
    });
    desk.press("dpi_up");
    desk.press_on(other, "dpi_up");
    desk.press_on(other, "dpi_up");
    // The button of one chooses the profile for both. This one follows "Desktop", and has a step of
    // its own all the same.
    desk.press_on(other, NEXT);
    assert_eq!((desk.dpi(), desk.dpi_of(other)), (800, 800));
    desk.press_on(other, "dpi_up");
    let desk = desk.restarted();
    assert_eq!((desk.dpi(), desk.dpi_of(other)), (1600, 3200));
    desk.shown();
    desk.press(NEXT);
    assert_eq!((desk.dpi(), desk.dpi_of(other)), (800, 1600));
    // Of the mouse whose button it was.
    assert_eq!(desk.shown(), ["Factorio · 800 DPI"]);
}

#[test]
fn a_damaged_file_says_nothing() {
    for text in [
        "",
        "nonsense",
        "[g502-x-plus.default]\ndpi = -1\nstage = 1",
        "[g502-x-plus.default]\ndpi = 1234\nstage = 77\ninstead_of = 800",
    ] {
        let desk = Desk::in_use();
        desk.press("dpi_up");
        let desk = desk.with_another(true, |dir| {
            fs::write(dir.join("state/dpi-steps.toml"), text).unwrap();
        });
        assert_eq!(desk.dpi(), 800, "{text}");
        desk.press("dpi_up");
        let desk = desk.restarted();
        assert_eq!(desk.dpi(), 1600, "{text}");
    }
}

/// Seldom, and nothing wakes up for it.
#[test]
fn when_it_is_written() {
    let desk = Desk::in_use();
    let file = desk.file();
    let press = |id: &str| {
        desk.world.button(G502, &id.into(), true);
        desk.world.button(G502, &id.into(), false);
    };
    let look = || desk.world.shared.with(|core| core.tick());
    for _ in 0..20 {
        press("dpi_up");
        press("dpi_down");
    }
    press("dpi_up");
    assert!(!file.exists(), "somebody still chooses");
    assert_eq!(desk.world.shared.with(|core| core.next_deadline()), None);
    World::pass(&desk.world, 30 * S);
    // With whatever comes next.
    look();
    let number = || fs::metadata(&file).unwrap().ino();
    let first = number();
    let text = fs::read_to_string(&file).unwrap();
    assert!(text.contains("dpi = 1600"), "{text}");
    // The same in the end.
    press("dpi_up");
    press("dpi_down");
    World::pass(&desk.world, 30 * S);
    look();
    assert_eq!(number(), first);
    // The mouse sleeps, or the person goes away.
    press("dpi_up");
    desk.world.switch(G502, false);
    assert!(fs::read_to_string(&file).unwrap().contains("dpi = 3200"));
    desk.world.switch(G502, true);
    press("dpi_down");
    desk.world.shared.with(|core| core.lock(true));
    assert!(fs::read_to_string(&file).unwrap().contains("dpi = 1600"));
}

/// All of it, with threads and real time.
#[test]
fn after_a_restart_of_the_service() {
    let (mut service, sim) = Service::start(|_, _| {});
    let mut client = service.client();
    let known = |s: &ratonera_ipc::State| s.mice.iter().any(|m| m.own_dpi.is_some());
    when(&client, "the mouse", known);
    let (revision, mut settings) = client.settings().unwrap();
    add(&mut settings, "factorio");
    settings.change(MODEL, &DESKTOP).dpi = Some(steps(&[800, 1600, 3200]));
    client.set_settings(revision, settings).unwrap();
    let has = |dpi| {
        move |s: &ratonera_ipc::State| {
            let mouse = s.mice.first();
            mouse.is_some_and(|m| m.in_use.is_some() && m.speed.dpi == Some(dpi))
        }
    };
    when(&client, "in use", has(800));
    let press = |id: &str| [true, false].map(|down| sim.button(&id.into(), down));
    press("dpi_up");
    when(&client, "the next step", has(1600));
    press(NEXT);
    when(&client, "the other profile", has(800));
    press("dpi_up");
    press("dpi_up");
    when(&client, "its last step", has(3200));
    service.quit();
    service.run();
    client = service.client();
    when(&client, "as it was", has(1600));
    assert_eq!(logitech(&sim).dpi(), 1600);
    press(NEXT);
    when(&client, "as it was in the other", has(3200));
    until("the hand", || logitech(&sim).dpi() == 3200);
    service.quit();
}

/// Nobody but the mouse says that it has a button for the next profile.
#[test]
fn a_mouse_that_is_known_only_once_it_answers() {
    let dir = Dir::new();
    let clock = ratonera_model::clock::FakeClock::default();
    let store = Store::new(&dir.0.join("config"), &dir.0.join("state"));
    let mut core = Core::new(std::sync::Arc::new(clock), store);
    let whole = g502(telling(true), &dir).seen("1");
    let mut bare = whole.clone();
    bare.mouse.spec = None;
    core.seen(vec![bare]);
    let (revision, mut settings) = core.settings();
    add(&mut settings, "factorio");
    core.set_settings(revision, settings).unwrap();
    assert!(!core.state().mice[0].configured);
    core.take_orders();
    core.noticed(G502, 1, Notice::Reached(Box::new(whole.mouse)));
    assert!(core.state().mice[0].configured);
    let is_told = |o: &Order| matches!(o, Order::Send(G502, Command::Config(Some(_))));
    assert!(core.take_orders().iter().any(is_told));
}

/// What cannot be noted is said, and the mouse is free all the same.
#[test]
fn a_mouse_that_is_given_back_without_a_note() {
    for all in [false, true] {
        let desk = Desk::new();
        desk.set(|s| add(s, "factorio"));
        assert!(desk.mouse(G502).configured);
        fs::create_dir_all(desk.world.dir().join("state")).unwrap();
        fs::write(desk.world.dir().join("state/given-back"), "no folder").unwrap();
        let done = match all {
            true => desk.session.give_back_all(),
            false => desk.session.give_back(G502),
        };
        assert!(matches!(done, Err(Error::Failed(_))), "{done:?}");
        World::pass(&desk.world, 10 * S);
        assert!(!desk.mouse(G502).configured);
    }
}

/// A core without a mouse that acts, and the first mouse of it.
fn core_with(dir: &Dir, seen: Vec<Seen>) -> Core {
    let clock = ratonera_model::clock::FakeClock::default();
    let store = Store::new(&dir.0.join("config"), &dir.0.join("state"));
    let mut core = Core::new(std::sync::Arc::new(clock), store);
    core.seen(seen);
    let (revision, mut settings) = core.settings();
    add(&mut settings, "factorio");
    core.set_settings(revision, settings).unwrap();
    core
}

/// A file from a stranger names a mouse like a file of the person.
#[test]
fn the_name_of_a_mouse_is_no_path() {
    let desk = Desk::new();
    desk.set(|s| add(s, "factorio"));
    let (config, state) = (
        desk.world.dir().join("config"),
        desk.world.dir().join("state"),
    );
    fs::create_dir_all(state.join("given-back")).unwrap();
    let mine = desk.world.dir().join("mine.txt");
    fs::write(&mine, "precious").unwrap();
    let whole = mine.display().to_string();
    for name in [whole.as_str(), "../../mine.txt", "", "..", "Mouse", "a/b"] {
        let (revision, before) = desk.session.settings().unwrap();
        let mut other = before.clone();
        other.change(name, &DESKTOP).report_rate_hz = Some(500);
        let mut all = desk.session.all_settings().unwrap();
        all.settings = other.clone();
        for refused in [
            desk.session.set_settings(revision, other.clone()).err(),
            desk.session.preview(other.clone()).err(),
            desk.session.bring_in(all).err(),
        ] {
            let Some(Error::Refused(why)) = refused else {
                panic!("{name:?}: {refused:?}");
            };
            assert!(why.contains("name of a mouse"), "{why}");
        }
        // By hand it is a mistake that concerns nothing else, and stays until it is reset.
        other.change(MODEL, &DESKTOP).report_rate_hz = Some(500);
        let text = toml::to_string_pretty(&other).unwrap();
        fs::write(config.join("settings.toml"), text).unwrap();
        let now = desk.session.settings().unwrap().1;
        assert_eq!(now.mice.keys().collect::<Vec<_>>(), [MODEL], "{name:?}");
        assert_eq!(desk.world.state().troubles.len(), 1, "{name:?}");
        desk.set(|s| s.profiles[1].name = "Another".into());
        assert_eq!(desk.world.state().troubles.len(), 1, "{name:?}");
        desk.session.give_back_all().unwrap();
        World::pass(&desk.world, 10 * S);
        assert_eq!(desk.world.state().troubles, [], "{name:?}");
        assert!(!desk.mouse(G502).configured);
        desk.set(|s| s.remove_profile(&"factorio".into()));
        desk.set(|s| add(s, "factorio"));
        assert_eq!(fs::read_to_string(&mine).unwrap(), "precious", "{name:?}");
        assert!(state.join("given-back").is_dir());
    }
}

/// Also one that is not there now, and of which nothing was ever set.
#[test]
fn a_reset_of_all_mice_is_for_all_mice() {
    for is_own in [false, true] {
        let dir = Dir::new();
        let mut spec = device::named(MODEL).unwrap();
        if is_own {
            let folder = dir.0.join("config/devices");
            fs::create_dir_all(&folder).unwrap();
            spec.id = "my-g502".into();
            fs::write(folder.join("my-g502.toml"), spec.text()).unwrap();
        }
        let sim = Simulated::logitech(spec, telling(true), &dir.0);
        let sims = [("a".to_owned(), sim)].into();
        let desk = Desk::at(Computer::with(sims, dir));
        desk.world.look();
        World::pass(&desk.world, 10 * S);
        desk.set(|s| add(s, "factorio"));
        assert!(desk.mouse(G502).in_use.is_some());
        let gone = desk.world.desk.lock().unwrap().sims.remove("a").unwrap();
        desk.world.look();
        desk.session.give_back_all().unwrap();
        { desk.world.desk.lock().unwrap() }
            .sims
            .insert("a".into(), gone);
        desk.world.look();
        World::pass(&desk.world, 10 * S);
        let mouse = desk.mouse(MouseKey(2));
        assert_eq!(mouse.mouse.model() == "my-g502", is_own);
        assert!(!mouse.configured && mouse.in_use.is_none());
    }
}

/// Two of one model have one place in the file. Each keeps its own step while it is there, and only
/// what was pressed changes what is known for the next time.
#[test]
fn twins() {
    let dir = Dir::new();
    let sims = [
        ("a", g502(telling(true), &dir)),
        ("b", g502(telling(true), &dir)),
    ];
    let sims = sims.map(|(place, sim)| (place.to_owned(), sim)).into();
    let desk = Desk::at(Computer::with(sims, dir));
    let other = MouseKey(2);
    desk.set(|s| {
        add(s, "factorio");
        s.change(MODEL, &DESKTOP).dpi = Some(steps(&[800, 1600, 3200]));
        s.change(MODEL, &"factorio".into()).dpi = Some(steps(&[1000, 2000, 3000]));
    });
    desk.press("dpi_up");
    desk.press(NEXT);
    desk.press_on(other, "dpi_up");
    desk.press(NEXT);
    assert_eq!((desk.dpi(), desk.dpi_of(other)), (1600, 800));
    let desk = desk.restarted();
    assert_eq!((desk.dpi(), desk.dpi_of(other)), (1600, 1600));
    desk.press(NEXT);
    assert_eq!((desk.dpi(), desk.dpi_of(other)), (2000, 2000));

    // Pressed on the first one last. That the other one comes back is no press.
    desk.press(NEXT);
    desk.press_on(other, "dpi_up");
    desk.press("dpi_down");
    let gone = desk.world.desk.lock().unwrap().sims.remove("b");
    desk.world.look();
    { desk.world.desk.lock().unwrap() }
        .sims
        .insert("b".into(), gone.unwrap());
    desk.world.look();
    World::pass(&desk.world, 10 * S);
    assert_eq!(desk.dpi(), 800);
    assert_eq!(desk.dpi_of(MouseKey(3)), 800);
    // It sleeps, and says all that it knows once more when it wakes up.
    desk.press_on(MouseKey(3), "dpi_up");
    desk.world.switch(G502, false);
    desk.world.switch(G502, true);
    let desk = desk.restarted();
    assert_eq!((desk.dpi(), desk.dpi_of(other)), (1600, 1600));
}

/// The program in front changes, and with it the profile, while Ratonera is paused.
#[test]
fn a_press_during_a_pause_is_one_in_the_profile_of_then() {
    let desk = Desk::new();
    desk.set(|s| {
        add(s, "factorio");
        s.profiles[1].apps = vec!["game".into()];
    });
    let in_front = |app: &str| {
        desk.world.in_front(app, app);
        World::pass(&desk.world, 2 * S);
    };
    desk.press("dpi_up");
    desk.press("dpi_up");
    let desktop = desk.dpi();
    in_front("game");
    desk.press("dpi_up");
    in_front("other");
    assert_eq!(
        (desk.profile().as_str(), desk.dpi()),
        (DESKTOP.as_str(), desktop)
    );
    desk.session.pause().unwrap();
    World::pass(&desk.world, 5 * S);
    in_front("game");
    desk.press("dpi_down");
    let game = desk.dpi();
    desk.session.resume().unwrap();
    World::pass(&desk.world, 5 * S);
    assert_eq!((desk.profile().as_str(), desk.dpi()), ("factorio", game));
    in_front("other");
    assert_eq!(
        (desk.profile().as_str(), desk.dpi()),
        (DESKTOP.as_str(), desktop)
    );
    assert_ne!(desktop, game);
}

/// The person clicks the step of the settings while the mouse is away.
#[test]
fn the_step_of_the_settings_for_a_mouse_that_sleeps() {
    for since_the_start in [false, true] {
        let mut desk = Desk::in_use();
        desk.press("dpi_up");
        desk.press(NEXT);
        desk.press("dpi_up");
        let own = desk.dpi();
        desk.press(NEXT);
        assert_eq!(desk.dpi(), 1600);
        desk.world.switch(G502, false);
        if since_the_start {
            desk = desk.restarted();
        }
        desk.session.use_saved_dpi(G502).unwrap();
        World::pass(&desk.world, 5 * S);
        desk.world.switch(G502, true);
        World::pass(&desk.world, 10 * S);
        assert_eq!(desk.dpi(), 800, "{since_the_start}");
        desk.press(NEXT);
        assert_eq!(desk.dpi(), own, "{since_the_start}");
    }
}

/// Also of a mouse that has no button for the next profile, and with any number of profiles.
#[test]
fn a_reset_forgets_the_steps() {
    for (has_next, profiles, all) in [
        (false, 2, false),
        (false, 2, true),
        (false, 1, false),
        (true, 2, false),
        (true, 1, true),
    ] {
        let mut spec = device::named(MODEL).unwrap();
        spec.id = "another".into();
        spec.buttons.retain(|b| has_next || b.id != NEXT.into());
        let dir = Dir::new();
        let sims = [(
            "a".to_owned(),
            Simulated::logitech(spec, telling(true), &dir.0),
        )];
        let desk = Desk::at(Computer::with(sims.into(), dir));
        let begins = desk.dpi();
        let change = |s: &mut Settings| s.change("another", &DESKTOP).report_rate_hz = Some(500);
        desk.set(|s| {
            if profiles > 1 {
                add(s, "factorio");
            }
            change(s);
        });
        desk.press("dpi_up");
        assert_ne!(desk.dpi(), begins);
        match all {
            true => desk.session.give_back_all().unwrap(),
            false => desk.session.give_back(G502).unwrap(),
        };
        World::pass(&desk.world, 10 * S);
        assert_eq!(desk.dpi(), begins);
        desk.set(change);
        assert_eq!(desk.dpi(), begins, "{has_next}, {profiles}, {all}");
        let desk = desk.restarted();
        assert_eq!(desk.dpi(), begins, "{has_next}, {profiles}, {all}");
    }
}

/// Its device file gets another id, while the service runs or not.
#[test]
fn given_back_under_another_name() {
    for is_running in [true, false] {
        let dir = Dir::new();
        let seen = g502(telling(true), &dir).seen("1");
        let mut core = core_with(&dir, vec![seen.clone()]);
        core.give_back(G502).unwrap();
        assert!(!core.state().mice[0].configured);
        let mut new = seen;
        new.mouse.spec.as_mut().unwrap().id = "my-g502".into();
        if is_running {
            core.seen(vec![new.clone()]);
            assert!(!core.state().mice[0].configured);
        }
        let store = Store::new(&dir.0.join("config"), &dir.0.join("state"));
        let clock = ratonera_model::clock::FakeClock::default();
        let mut core = Core::new(std::sync::Arc::new(clock), store);
        core.seen(vec![new]);
        assert!(!core.state().mice[0].configured, "{is_running}");
    }
}

/// Nobody knows yet that it has a button for the next profile.
#[test]
fn given_back_before_it_answers() {
    let dir = Dir::new();
    let whole = g502(telling(true), &dir).seen("1");
    let mut bare = whole.clone();
    bare.mouse.spec = None;
    let mut core = core_with(&dir, vec![bare]);
    core.give_back(G502).unwrap();
    core.noticed(G502, 1, Notice::Reached(Box::new(whole.mouse)));
    assert!(!core.state().mice[0].configured);
}

/// Pressed and let go, from the usual step of the mouse or from others: nothing was chosen with it.
#[test]
fn precision_during_a_pause_gives_back_the_step_from_before() {
    for ups in [0, 1, 2] {
        let desk = Desk::in_use();
        desk.press(NEXT);
        for _ in 0..3 {
            desk.press("dpi_up");
        }
        let last = desk.dpi();
        desk.session.pause().unwrap();
        World::pass(&desk.world, 5 * S);
        assert!(desk.dpi() < last);
        for _ in 0..ups {
            desk.press("dpi_up");
        }
        let chosen = if ups == 0 { last } else { desk.dpi() };
        for _ in 0..2 {
            let before = desk.dpi();
            desk.world.button(G502, &"dpi_shift".into(), true);
            World::pass(&desk.world, S);
            assert!(desk.dpi() < before);
            desk.world.button(G502, &"dpi_shift".into(), false);
            World::pass(&desk.world, S);
            assert_eq!(desk.dpi(), before);
        }
        desk.session.resume().unwrap();
        World::pass(&desk.world, 5 * S);
        assert_eq!(desk.dpi(), chosen, "{ups}");
    }
}

/// Every command would have its loop ask it whether it is awake.
#[test]
fn a_mouse_that_sleeps_during_a_pause_hears_of_the_profile_when_it_is_back() {
    let dir = Dir::new();
    let mut core = core_with(&dir, vec![g502(telling(true), &dir).seen("1")]);
    core.pause(true);
    let choose = |core: &mut Core, id: ProfileId| {
        core.choose_profile(Some(&id)).unwrap();
        core.take_orders()
    };
    let told = |id| [Order::Send(G502, Command::Profile(id))];
    core.take_orders();
    assert_eq!(
        choose(&mut core, "factorio".into()),
        told("factorio".into())
    );
    core.noticed(G502, 1, Notice::Offline);
    for id in [DESKTOP, "factorio".into(), DESKTOP] {
        assert_eq!(choose(&mut core, id), []);
    }
    core.noticed(G502, 1, Notice::Online);
    assert_eq!(core.take_orders(), told(DESKTOP));
    // Without a pause it is ours, and hears it at once.
    core.pause(false);
    core.noticed(G502, 1, Notice::Offline);
    core.take_orders();
    assert_eq!(
        choose(&mut core, "factorio".into()),
        told("factorio".into())
    );
}

/// The button for it is still held when the pause ends.
#[test]
fn precision_is_no_step_during_a_pause_either() {
    let desk = Desk::in_use();
    desk.press(NEXT);
    desk.press("dpi_up");
    desk.press("dpi_up");
    let own = desk.dpi();
    let pause = || {
        desk.session.pause().unwrap();
        World::pass(&desk.world, 5 * S);
    };
    let resume = || {
        desk.session.resume().unwrap();
        World::pass(&desk.world, 5 * S);
    };
    let hold = |down| {
        desk.world.button(G502, &"dpi_shift".into(), down);
        World::pass(&desk.world, S);
    };
    pause();
    // The mouse went back to its usual step. This is a choice.
    desk.press("dpi_up");
    desk.press("dpi_up");
    assert_eq!(desk.dpi(), own);
    hold(true);
    let slow = desk.dpi();
    assert!(slow < own);
    resume();
    hold(false);
    assert_eq!(desk.dpi(), own);
    // The slowest step is one like the others, for who goes there with the other buttons.
    pause();
    while desk.dpi() > slow {
        desk.press("dpi_down");
    }
    resume();
    assert_eq!(desk.dpi(), slow);
}

/// What is known for the next loop of a mouse, and for the next service if this one is killed.
#[test]
fn a_step_that_is_gone_does_not_come_back() {
    let dir = Dir::new();
    let clock = ratonera_model::clock::FakeClock::default();
    let store = Store::new(&dir.0.join("config"), &dir.0.join("state"));
    let mut core = Core::new(std::sync::Arc::new(clock.clone()), store);
    let seen = || vec![Simulated::any_brand().seen("1")];
    core.seen(seen());
    let (revision, mut settings) = core.settings();
    add(&mut settings, "factorio");
    let part = settings.change("usb-1234-5678", &DESKTOP);
    { &mut part.buttons }.insert(ButtonId::Linux(BTN_EXTRA), Action::Disabled);
    core.set_settings(revision, settings).unwrap();
    // Of the last loop that was started.
    let begun = |core: &mut Core| {
        let orders = core.take_orders().into_iter().rev();
        let start = |o| match o {
            Order::Start {
                key, run, steps, ..
            } => Some((key, run, steps)),
            _ => None,
        };
        { orders }.find_map(start).unwrap()
    };
    let says = |core: &mut Core, (key, run, _): &(MouseKey, u32, LastSteps), steps: &LastSteps| {
        let status = Status {
            steps: steps.clone(),
            ..Status::default()
        };
        core.noticed(*key, *run, Notice::Now(status));
    };
    let step = |dpi| LastStep {
        stage: 1,
        dpi,
        instead_of: None,
    };
    let both: LastSteps = [(DESKTOP, step(1600)), ("factorio".into(), step(800))].into();
    let mut one = both.clone();
    one.remove(&DESKTOP);
    let noted = |core: &mut Core| {
        clock.advance(10 * S);
        core.tick();
        let text = fs::read_to_string(dir.0.join("state/dpi-steps.toml")).unwrap();
        let has = ["dpi = 1600", "dpi = 800"].map(|step| text.contains(step));
        has.map(usize::from).iter().sum::<usize>()
    };

    // The mouse has it no more.
    let first = begun(&mut core);
    assert_eq!(first.2, LastSteps::new());
    says(&mut core, &first, &both);
    assert_eq!(noted(&mut core), 2);
    says(&mut core, &first, &one);
    assert_eq!(noted(&mut core), 1);
    core.seen(vec![]);
    core.seen(seen());
    let second = begun(&mut core);
    assert_eq!(second.2, one);

    // The person wants the one of the settings, while the mouse has no loop.
    says(&mut core, &second, &both);
    assert_eq!(noted(&mut core), 2);
    let failed = Notice::Ended(End::Failed("the disk is full".into()));
    core.noticed(second.0, second.1, failed);
    core.use_saved_dpi(second.0).unwrap();
    let third = begun(&mut core);
    assert_eq!(third.2, one);
    assert_eq!(noted(&mut core), 1);

    // The mouse is given back.
    says(&mut core, &third, &both);
    assert_eq!(noted(&mut core), 2);
    core.give_back(third.0).unwrap();
    assert_eq!(noted(&mut core), 0);
}

/// Each of two mice of one model says all that it knows, whichever of it is new.
#[test]
fn a_twin_changes_only_what_was_pressed_on_it() {
    let seen = |place: &str| Simulated::any_brand().seen(place);
    let mut core = core_with(&Dir::new(), vec![seen("1"), seen("2")]);
    let mut says = |key, steps: &[(ProfileId, u16)]| {
        let step = |(id, dpi): &(ProfileId, u16)| {
            let step = LastStep {
                stage: 0,
                dpi: *dpi,
                instead_of: None,
            };
            (id.clone(), step)
        };
        let status = Status {
            steps: steps.iter().map(step).collect(),
            ..Status::default()
        };
        core.noticed(MouseKey(key), 1, Notice::Now(status));
    };
    says(1, &[(DESKTOP, 1600)]);
    says(2, &[(DESKTOP, 800)]);
    says(1, &[(DESKTOP, 1600), ("factorio".into(), 1000)]);
    core.take_orders();
    core.seen(vec![]);
    core.seen(vec![seen("3")]);
    let orders = core.take_orders();
    let steps = orders.iter().find_map(|o| match o {
        Order::Start { steps, .. } => Some(steps.values().map(|last| last.dpi)),
        _ => None,
    });
    assert_eq!(steps.unwrap().collect::<Vec<_>>(), [800, 1000]);
}
