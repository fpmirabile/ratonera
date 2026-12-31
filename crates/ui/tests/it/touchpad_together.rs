//! The page of the touchpad and the service that people get, together, on every desktop that lets us
//! change touchpads. Only the desktop, the mouse and the hand are made up. That nothing switches a
//! touchpad off is checked by the made-up desktops themselves, at the end of every test.
use crate::bus::Program;
use crate::together::{Running, Window, eventually, quit, run};
use ratonera_daemon::Twins;
use ratonera_daemon::orders::Seen;
use ratonera_daemon::orders::touchpad::{Found, Model};
use ratonera_daemon::shell::{Mice, Reached};
use ratonera_daemon::simulated::Simulated;
use ratonera_fakes::PrivateBus;
use ratonera_fakes::desktop::{KWin, Kind, Logind, Systemd, Touchpad};
use ratonera_fakes::gnome::Gnome;
use ratonera_model::wake::Wakeup;
use ratonera_ui::window::{Middle, Page, Question, SlideKind};
use slint::Model as _;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

fn can_restore(page: &Page) -> bool {
    page.get_can_reset_touchpad()
}

/// It asks once, in its place.
fn restore(page: &Page) {
    page.invoke_ask(Question::ResetTouchpad, 0);
    assert_eq!(page.get_question(), Question::ResetTouchpad);
    page.invoke_reset_touchpad();
}

/// Its input node.
const PAD: &str = "event9";

/// What Linux has: a touchpad, if there is one, and a G502 X PLUS, if it is plugged in.
#[derive(Clone)]
struct Plugged {
    mouse: Simulated,
    has_mouse: Arc<AtomicBool>,
    touchpads: Vec<Found>,
}

impl Mice for Plugged {
    fn look(&mut self) -> Vec<Seen> {
        let is_there = self.has_mouse.load(Ordering::Relaxed);
        { is_there.then(|| self.mouse.seen("event5")) }
            .into_iter()
            .collect()
    }

    fn touchpads(&self) -> Vec<Found> {
        self.touchpads.clone()
    }

    fn reach(&self, _: &str, _: bool, wakeup: Arc<Wakeup>, _: Twins) -> Option<Reached> {
        Some(self.mouse.live(wakeup, Duration::from_millis(3)))
    }
}

enum Desk {
    Kde(KWin),
    Gnome(Gnome),
}

/// What the desktop has for the touchpad.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Has {
    speed: f64,
    natural_scroll: bool,
    /// Only KDE has one.
    scroll_speed: Option<f64>,
    tap_to_click: bool,
    ignore_while_typing: bool,
    two_finger_right_click: bool,
    is_on: bool,
}

struct Laptop {
    plugged: Plugged,
    desk: Desk,
    /// Its name for people.
    desktop: &'static str,
    systemd: Systemd,
    _logind: Logind,
    bus: PrivateBus,
    system: PrivateBus,
    folder: PathBuf,
    service: Option<Running>,
}

const DESKTOPS: [&str; 4] = ["KDE", "GNOME", "Cinnamon", "MATE"];

impl Laptop {
    /// The person has chosen a speed that is between two of our steps.
    fn start(desktop: &'static str, has_mouse: bool) -> Self {
        let own = Touchpad::default();
        let model = Model {
            vendor: own.vendor as u16,
            product: own.product as u16,
            name: own.name,
        };
        let event = PAD.into();
        Self::with(desktop, has_mouse, vec![Found { event, model }])
    }

    fn with(desktop: &'static str, has_mouse: bool, touchpads: Vec<Found>) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("ratonera-laptop-{}-{n}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        let (bus, system) = (PrivateBus::start(), PrivateBus::start());
        let desk = match desktop {
            "KDE" => {
                let kwin = KWin::start(&bus, Kind::Works);
                let speed = 0.25;
                let own = Touchpad::default();
                kwin.plug_touchpad(PAD, Touchpad { speed, ..own });
                Desk::Kde(kwin)
            }
            _ => {
                let (gnome, speed) = match desktop {
                    "GNOME" => (Gnome::start(&bus), ("speed", "0.25")),
                    "MATE" => (Gnome::mate(&bus), ("motion-acceleration", "6.625")),
                    _ => (Gnome::cinnamon(&bus), ("speed", "0.25")),
                };
                gnome.write(speed.0, speed.1);
                // Off on MATE as it is delivered, and on elsewhere.
                gnome.write("tap-to-click", "true");
                gnome.write("disable-while-typing", "true");
                Desk::Gnome(gnome)
            }
        };
        let mut laptop = Laptop {
            plugged: Plugged {
                mouse: Simulated::g502_x_plus(&folder.join("state")),
                has_mouse: Arc::new(has_mouse.into()),
                touchpads,
            },
            desk,
            desktop,
            systemd: Systemd::start(&bus),
            _logind: Logind::start(&system),
            bus,
            system,
            folder,
            service: None,
        };
        laptop.start_service();
        laptop
    }

    /// `PATH`, with nothing in it but what a test has put there.
    fn path(&self) -> PathBuf {
        match &self.desk {
            Desk::Kde(_) => self.folder.join("bin"),
            Desk::Gnome(gnome) => gnome.path().into(),
        }
    }

    fn start_service(&mut self) {
        let path = self.path().display().to_string();
        let mice = Box::new(self.plugged.clone());
        self.service = Some(run(mice, &self.folder, [&self.bus, &self.system], path));
    }

    fn stop_service(&mut self) {
        quit(&self.bus, self.service.take().unwrap());
    }

    /// On the page of the touchpad.
    fn window(&self) -> Window {
        let window = Window(Program::start(self.bus.address()));
        let mice = usize::from(self.plugged.has_mouse.load(Ordering::Relaxed));
        window.shows("its card", |p| p.get_cards().row_count() == mice + 1);
        window.page().invoke_open_card(mice as i32);
        window.shows("its page", |p| p.get_middle() == Middle::Touchpad);
        window
    }

    fn has(&self) -> Has {
        match &self.desk {
            Desk::Kde(kwin) => {
                let now = kwin.touchpad(PAD, |_| {});
                Has {
                    speed: now.speed,
                    natural_scroll: now.natural_scroll,
                    scroll_speed: Some(now.scroll_factor),
                    tap_to_click: now.tap_to_click,
                    ignore_while_typing: now.ignore_while_typing == Some(true),
                    two_finger_right_click: now.two_finger_right_click == Some(true),
                    is_on: now.is_on,
                }
            }
            Desk::Gnome(gnome) if self.desktop == "MATE" => {
                let number: f64 = gnome.read("motion-acceleration").parse().unwrap();
                Has {
                    // Of ours, which has three places at most.
                    speed: (((number - 1.0) / 4.5 - 1.0) * 1000.0).round() / 1000.0,
                    natural_scroll: gnome.read("natural-scroll") == "true",
                    scroll_speed: None,
                    tap_to_click: gnome.read("tap-to-click") == "true",
                    ignore_while_typing: gnome.read("disable-while-typing") == "true",
                    two_finger_right_click: gnome.read("two-finger-click") == "3",
                    is_on: gnome.are_touchpads_on(),
                }
            }
            Desk::Gnome(gnome) => Has {
                speed: gnome.read("speed").parse().unwrap(),
                natural_scroll: gnome.read("natural-scroll") == "true",
                scroll_speed: None,
                tap_to_click: gnome.read("tap-to-click") == "true",
                ignore_while_typing: gnome.read("disable-while-typing") == "true",
                two_finger_right_click: gnome.read("click-method") == "'fingers'",
                is_on: gnome.read("send-events") != "'disabled'",
            },
        }
    }

    fn gets(&self, wanted: Has) {
        let end = |has: Has| format!("{} has {has:?}, not {wanted:?}", self.desktop);
        eventually(&end(self.has()), || self.has() == wanted);
    }

    /// The service has looked at what came of its last change. Whoever changes the same setting
    /// before that meets it in the middle, and then it makes its own change once more.
    fn is_read_back(&self) {
        match &self.desk {
            Desk::Kde(_) => std::thread::sleep(Duration::from_millis(30)),
            Desk::Gnome(gnome) => eventually("the look afterwards", || {
                let calls = gnome.calls();
                let last = calls.iter().rposition(|call| call.starts_with("set"));
                // One more may follow, because dconf tells of our own change too.
                last.is_some_and(|i| calls[i + 1..].iter().any(|c| c == "list-recursively"))
            }),
        }
    }

    /// In the desktop, or with a key of the laptop. All but KDE tell that something has changed.
    fn person(&self, speed: f64, is_on: bool) {
        match &self.desk {
            Desk::Kde(kwin) => drop(kwin.touchpad(PAD, |t| (t.speed, t.is_on) = (speed, is_on))),
            Desk::Gnome(gnome) => {
                let (schema, key, number, switch) = match self.desktop {
                    "GNOME" => ("gnome", "speed", speed, "send-events"),
                    "MATE" => {
                        let number = (speed + 1.0) * 4.5 + 1.0;
                        ("mate", "motion-acceleration", number, "touchpad-enabled")
                    }
                    _ => ("cinnamon", "speed", speed, "send-events"),
                };
                gnome.write(key, &format!("{number:?}"));
                gnome.switch_touchpads(is_on);
                for key in [key, switch] {
                    gnome.tells(&format!("/org/{schema}/desktop/peripherals/touchpad/{key}"));
                }
            }
        }
    }

    fn takes_changes(&self, takes: bool) {
        match &self.desk {
            Desk::Kde(kwin) => drop(kwin.touchpad(PAD, |t| t.takes_changes = takes)),
            Desk::Gnome(gnome) => gnome.takes_changes(takes),
        }
    }

    fn notes(&self) -> PathBuf {
        self.folder.join("state/touchpads.toml")
    }
}

impl Drop for Laptop {
    fn drop(&mut self) {
        self.bus.end();
        if let Some(service) = self.service.take() {
            let _ = service.join();
        }
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

/// Everything on the page, from the hand to the desktop, and back in two ways.
fn every_setting_and_back(has_mouse: bool) {
    for desktop in DESKTOPS {
        let laptop = Laptop::start(desktop, has_mouse);
        let window = laptop.window();
        let page = window.page();
        let own = laptop.has();
        let is_kde = desktop == "KDE";

        // Only what this desktop offers, by its own name.
        assert_eq!(page.get_speed(), "+3", "the nearest");
        assert_eq!(page.get_touchpad_desktop(), desktop);
        assert_eq!(page.get_scroll_speed().place >= 0., is_kde);
        assert!(!window.app.view().can_undo() && !can_restore(&page));

        page.invoke_change_speed(true);
        window.did("Pointer speed set to +");
        window.switch("Natural scrolling");
        window.did("Natural scrolling ");
        window.switch("Tap to click");
        window.did("Tap to click off");
        window.switch("Disable while typing");
        window.did("Disable while typing off");
        if is_kde {
            page.invoke_nudge_slider(SlideKind::ScrollSpeed, true);
            window.did("Scroll speed set to");
        }
        let changed = Has {
            speed: 0.4,
            natural_scroll: !own.natural_scroll,
            scroll_speed: is_kde.then_some(1.5),
            tap_to_click: false,
            ignore_while_typing: false,
            two_finger_right_click: own.two_finger_right_click,
            is_on: true,
        };
        laptop.gets(changed);

        // Step by step. The first one is exactly as it was.
        for _ in 0..if is_kde { 5 } else { 4 } {
            page.invoke_undo();
        }
        window.did("Undone");
        laptop.gets(own);
        window.shows("nothing to put back", |p| !can_restore(p));
        assert!(!window.app.view().can_undo());
        for _ in 0..if is_kde { 5 } else { 4 } {
            page.invoke_redo();
        }
        window.did("Redone");
        laptop.gets(changed);

        // And at once.
        window.shows("something to put back", can_restore);
        restore(&window.page());
        window.did("Original touchpad settings restored");
        laptop.gets(own);
        eventually("nothing is owed", || !laptop.notes().exists());
        window.close();
    }
}

/// One click turns on what is missing, and one takes all of it back.
#[test]
fn like_on_a_mac() {
    for desktop in DESKTOPS {
        let laptop = Laptop::start(desktop, true);
        match &laptop.desk {
            Desk::Kde(kwin) => drop(kwin.touchpad(PAD, |t| {
                (t.tap_to_click, t.ignore_while_typing) = (false, Some(false));
            })),
            Desk::Gnome(gnome) => {
                gnome.write("natural-scroll", "false");
                // As GNOME has it before anybody chooses: whatever it thinks best.
                if desktop != "MATE" {
                    gnome.write("click-method", "'default'");
                }
                gnome.write("tap-to-click", "false");
                gnome.write("disable-while-typing", "false");
            }
        }
        let window = laptop.window();
        let page = window.page();
        window.app.set_keyboard(false);
        window.app.set_keyboard(true);
        window.shows("all of it off", |p| {
            p.get_switches().iter().all(|switch| !switch.now)
        });
        assert_eq!(page.get_switches().row_count(), 4);
        let own = laptop.has();
        let is_so = Has {
            natural_scroll: true,
            tap_to_click: true,
            ignore_while_typing: true,
            two_finger_right_click: true,
            ..own
        };
        for _ in 0..2 {
            assert!(page.get_has_mac_style() && !page.get_mac_style());
            page.invoke_switch_mac_style();
            window.did("Mac-style touchpad on");
            laptop.gets(is_so);
            assert!(page.get_mac_style());
            page.invoke_undo();
            window.did("Undone");
            laptop.gets(own);
            assert!(!window.app.view().can_undo());
        }
        // Exactly as it was, and not only another way of being off.
        if let Desk::Gnome(gnome) = &laptop.desk
            && desktop != "MATE"
        {
            assert_eq!(gnome.read("click-method"), "'default'");
        }
        eventually("nothing is owed", || !laptop.notes().exists());
        window.close();
    }
}

#[test]
fn every_setting_and_back_beside_a_mouse() {
    every_setting_and_back(true);
}

#[test]
fn every_setting_and_back_without_a_mouse() {
    every_setting_and_back(false);
}

/// The person has chosen a button for three fingers in MATE's page, and with it there is no switch for
/// two any more. What the window remembers of it does not spoil the rest.
#[test]
fn like_on_a_mac_with_one_switch_less() {
    let laptop = Laptop::start("MATE", true);
    let Desk::Gnome(mate) = &laptop.desk else {
        unreachable!()
    };
    let window = laptop.window();
    let page = window.page();
    window.app.set_keyboard(false);
    window.app.set_keyboard(true);
    let own = laptop.has();
    page.invoke_switch_mac_style();
    let is_so = Has {
        natural_scroll: true,
        tap_to_click: true,
        ignore_while_typing: true,
        two_finger_right_click: true,
        ..own
    };
    laptop.gets(is_so);
    let choose = |button: &str| {
        mate.write("three-finger-click", button);
        mate.tells("/org/mate/desktop/peripherals/touchpad/three-finger-click");
        let rows = if button == "0" { 4 } else { 3 };
        window.shows("its switches", |p| p.get_switches().row_count() == rows);
    };
    choose("2");
    assert!(page.get_mac_style());
    let others = Has {
        two_finger_right_click: true,
        ..own
    };
    page.invoke_switch_mac_style();
    window.did("Mac-style touchpad off");
    laptop.gets(others);
    page.invoke_undo();
    window.did("Undone");
    laptop.gets(is_so);
    page.invoke_reset_touchpad();
    window.did("Original touchpad settings restored");
    laptop.gets(others);
    // It is there again, and so is what it was.
    choose("0");
    page.invoke_reset_touchpad();
    window.did("Original touchpad settings restored");
    laptop.gets(own);
    eventually("nothing is owed", || !laptop.notes().exists());
    window.close();
}

/// Five clicks before the desktop has answered the first.
#[test]
fn quick_clicks() {
    for desktop in DESKTOPS {
        let laptop = Laptop::start(desktop, true);
        let window = laptop.window();
        let own = laptop.has();
        for step in 4..=8 {
            window.page().invoke_change_speed(true);
            assert_eq!(window.page().get_speed(), format!("+{step}"));
        }
        window.did("Pointer speed set to +");
        laptop.gets(Has { speed: 0.8, ..own });
        assert_eq!(window.page().get_speed(), "+8");
        window.close();
    }
}

#[test]
fn a_touchpad_that_was_switched_off_with_its_key() {
    for (desktop, has_mouse) in [("KDE", true), ("KDE", false), ("GNOME", true)] {
        let laptop = Laptop::start(desktop, has_mouse);
        let window = laptop.window();
        laptop.person(-0.5, false);
        if desktop == "KDE" {
            // The window gets the keyboard.
            window.app.set_keyboard(false);
            window.app.set_keyboard(true);
        }
        window.shows("that it is off", |p| {
            { p.get_troubles().row_data(0) }.is_some_and(|t| t.found == "This touchpad is off")
        });
        window.page().invoke_fix(0);
        window.did("Touchpad on");
        let after = laptop.has();
        assert!(after.is_on);
        assert_eq!(after.speed, -0.5, "nothing else");
        window.shows("nothing wrong", |p| p.get_troubles().row_count() == 0);
        assert!(!window.app.view().can_undo(), "that would switch it off");
        window.close();
    }
}

/// What the person does in the desktop is theirs: it is shown, and nothing of ours undoes it.
#[test]
fn changed_in_the_desktop_while_the_window_is_open() {
    for desktop in DESKTOPS {
        let laptop = Laptop::start(desktop, true);
        let window = laptop.window();
        window.page().invoke_change_speed(true);
        window.did("Pointer speed set to +");
        laptop.gets(Has {
            speed: 0.4,
            ..laptop.has()
        });
        laptop.is_read_back();
        laptop.person(-0.7, true);
        if desktop == "KDE" {
            window.app.set_keyboard(false);
            window.app.set_keyboard(true);
        }
        window.shows("the new speed", |p| p.get_speed() == "-7");
        window.shows("nothing to put back", |p| !can_restore(p));
        assert!(!window.app.view().can_undo());
        eventually("nothing is owed", || !laptop.notes().exists());
        window.close();
    }
}

/// The settings outlive the service, and so does what they were before.
#[test]
fn the_service_ends_and_comes_back() {
    for desktop in ["KDE", "GNOME"] {
        let mut laptop = Laptop::start(desktop, true);
        let window = laptop.window();
        let own = laptop.has();
        window.page().invoke_change_speed(true);
        window.switch("Tap to click");
        window.did("Tap to click off");
        let changed = Has {
            speed: 0.4,
            tap_to_click: false,
            ..own
        };
        laptop.gets(changed);
        laptop.stop_service();
        window.shows("stopped", |p| p.get_middle() == Middle::Notice);
        assert_eq!(laptop.has(), changed);
        laptop.start_service();
        window.open_again(1);
        window.shows("what was before", can_restore);
        assert_eq!(window.page().get_speed(), "+4");
        restore(&window.page());
        window.did("Original touchpad settings restored");
        laptop.gets(own);
        window.close();
    }
}

/// The service has said yes, and hears only afterwards that the desktop did nothing.
#[test]
fn a_desktop_that_does_not_take_it() {
    for desktop in ["KDE", "GNOME"] {
        let laptop = Laptop::start(desktop, true);
        let window = laptop.window();
        let own = laptop.has();
        laptop.takes_changes(false);
        window.page().invoke_change_speed(true);
        window.says("Touchpad did not accept the change");
        assert_eq!(window.page().get_speed(), "+3");
        assert!(!window.app.view().can_undo());
        assert_eq!(laptop.has(), own);
        laptop.takes_changes(true);
        window.page().invoke_change_speed(true);
        window.did("Pointer speed set to +");
        laptop.gets(Has { speed: 0.4, ..own });
        window.close();
    }
}

/// Another person uses the computer for a while: KWin has no devices then.
#[test]
fn kwin_without_the_touchpad_for_a_while() {
    let laptop = Laptop::start("KDE", true);
    let window = laptop.window();
    let Desk::Kde(kwin) = &laptop.desk else {
        unreachable!()
    };
    kwin.has_touchpad(PAD, false);
    window.page().invoke_change_speed(true);
    window.says("Touchpad did not accept the change");
    assert_eq!(window.page().get_speed(), "+3");
    assert_eq!(window.page().get_middle(), Middle::Touchpad);
    kwin.has_touchpad(PAD, true);
    window.page().invoke_change_speed(true);
    window.did("Pointer speed set to +");
    laptop.gets(Has {
        speed: 0.4,
        ..laptop.has()
    });
    window.close();
}

#[test]
fn the_page_of_the_desktop_opens() {
    for (desktop, program, page) in [
        ("KDE", "systemsettings", &["kcm_touchpad"][..]),
        ("GNOME", "gnome-control-center", &["mouse"]),
        ("Cinnamon", "cinnamon-settings", &["mouse"]),
        ("MATE", "mate-mouse-properties", &[]),
    ] {
        let laptop = Laptop::start(desktop, false);
        let window = laptop.window();
        window.page().invoke_open_touchpad_settings();
        window.says(&format!("{program} could not be started"));
        // Something that can be started. Only the made-up systemd hears of it.
        let bin = laptop.path();
        std::fs::create_dir_all(&bin).unwrap();
        std::os::unix::fs::symlink("/bin/sh", bin.join(program)).unwrap();
        window.page().invoke_open_touchpad_settings();
        window.shows("nothing more", |p| p.get_said().is_empty());
        let file = bin.join(program).display().to_string();
        let started = || laptop.systemd.asked.lock().unwrap().started.clone();
        let told = page.iter().map(|word| word.to_string());
        assert_eq!(
            started(),
            [[file].into_iter().chain(told).collect::<Vec<_>>()]
        );
        window.close();
    }
}

/// The mouse comes while the person is with the touchpad, and each keeps its own.
#[test]
fn the_mouse_and_the_touchpad_do_not_mix() {
    let laptop = Laptop::start("KDE", false);
    let window = laptop.window();
    let page = window.page();
    page.invoke_change_speed(true);
    window.did("Pointer speed set to +");
    let changed = Has {
        speed: 0.4,
        ..laptop.has()
    };
    laptop.gets(changed);
    // Nothing of the mouse is on disk for that.
    assert!(!laptop.folder.join("config/settings.toml").exists());

    page.invoke_show_settings();
    assert_eq!(page.get_cards().row_count(), 1);
    laptop.plugged.has_mouse.store(true, Ordering::Relaxed);
    page.invoke_look_again();
    window.shows("the mouse beside it", |p| p.get_cards().row_count() == 2);
    page.invoke_open_card(0);
    window.shows("its speed", |p| p.get_speed() == "1200");
    page.invoke_change_speed(true);
    window.did("DPI set to 1600");
    assert_eq!(laptop.has(), changed);

    // It is the mouse alone that is put back.
    window.reset_mouse();
    window.did("PLUS reset");
    page.invoke_show_settings();
    page.invoke_open_card(1);
    assert_eq!(page.get_speed(), "+4");
    restore(&window.page());
    window.did("Original touchpad settings restored");
    laptop.gets(Has {
        speed: 0.25,
        ..changed
    });
    window.close();
}

/// KDE has one that Linux does not have for us: nobody asks, and the window has nothing of it.
#[test]
fn without_a_touchpad_there_is_nothing_of_one() {
    for has_mouse in [true, false] {
        let laptop = Laptop::with("KDE", has_mouse, vec![]);
        let window = Window(Program::start(laptop.bus.address()));
        let mice = usize::from(has_mouse);
        let first = [Middle::Notice, Middle::Buttons][mice];
        window.shows("the first page", |p| {
            p.get_middle() == first && p.get_has_start() && p.get_cards().row_count() == mice
        });
        window.app.set_keyboard(true);
        window.page().invoke_open_card(mice as i32);
        assert_eq!(window.page().get_middle(), first);
        window.close();
        let Desk::Kde(kwin) = &laptop.desk else {
            unreachable!()
        };
        assert_eq!(kwin.seat.lock().unwrap().looks, 0);
        assert_eq!(kwin.writes(), [""; 0]);
        assert!(!laptop.notes().exists());
    }
}
