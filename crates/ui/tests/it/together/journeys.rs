//! What a person does in the first days, from one end to the other.
use super::*;
use crate::common::active_profile;
use ratonera_input::{EV_REL, REL_HWHEEL, REL_WHEEL, REL_WHEEL_HI_RES, REL_X, REL_Y};
use ratonera_ipc::{Call, State};
use ratonera_model::{BTN_LEFT, BTN_MIDDLE};
use std::sync::mpsc::channel;

const Z: u16 = 44;
const SCROLL: &str = "Drag to scroll";

/// Long enough for the service to be done with it.
fn a_moment(sim: &Simulated) {
    // Nobody reads a mouse that is left alone, and programs get what it does all the same.
    if let Device::Generic(mouse) = &sim.device {
        mouse.catch_up();
    }
    std::thread::sleep(Duration::from_millis(30));
}

impl Computer {
    fn state(&self) -> State {
        let client = Client::connect(self.bus.address(), Box::new(|_| {})).unwrap();
        client.state().unwrap()
    }

    fn is_free(&self, mouse: usize) -> bool {
        match &self.mice.0[mouse].device {
            Device::Logitech { mouse, node, .. } => mouse.is_on_its_own() && !node.is_grabbed(),
            Device::Generic(mouse) => !mouse.is_grabbed(),
        }
    }

    /// What programs get while the hand does this: keys, buttons, wheel and movement.
    fn after(&self, mouse: usize, what: impl FnOnce(&Simulated)) -> Vec<(u16, i32)> {
        let sim = &self.mice.0[mouse];
        sim.desktop.take();
        what(sim);
        a_moment(sim);
        let frames = sim.desktop.take().into_iter();
        let events = frames.flat_map(|(_, frame)| frame);
        { events.filter(|e| [EV_KEY, EV_REL].contains(&e.kind)) }
            .map(|e| (e.code, e.value))
            .collect()
    }

    fn click(&self, mouse: usize, button: u16) -> Vec<(u16, i32)> {
        self.after(mouse, |sim| {
            for down in [true, false] {
                sim.button(&ButtonId::Linux(button), down);
                a_moment(sim);
            }
        })
    }

    fn file(&self) -> PathBuf {
        self.folder.join("config/settings.toml")
    }
}

/// From its card.
fn to_mouse(window: &Window, mouse: i32) {
    window.page().invoke_show_settings();
    window.page().invoke_open_card(mouse);
    window.shows("its speed", |p| p.get_has_speed());
}

/// Nothing has to be done first, and nothing is done to a mouse until the person changes something.
#[test]
fn the_first_opening_ever() {
    let mut computer = Computer::start();
    let starts = computer.folder.join("autostart/ratonerad.desktop");
    assert!(!starts.exists(), "nobody has opened the window yet");
    let window = Window(Program::start(computer.bus.address()));
    window.says("Ratonera starts when the computer turns on.");
    assert!(starts.exists());
    assert_eq!(window.page().get_cards().row_count(), 2);

    // Its own DPI buttons are seen working, on the ruler and in the state.
    window.page().invoke_open_card(0);
    window.shows("its speed", |p| has_speed(p, "1200"));
    window.app.set_keyboard(true);
    let marked = |p: &Page| p.get_steps().iter().position(|step| step.now);
    assert_eq!(marked(&window.page()), Some(1));
    for (button, speed, step) in [
        ("dpi_up", 1600, 2),
        ("dpi_up", 2400, 3),
        ("dpi_down", 1600, 2),
    ] {
        for down in [true, false] {
            computer.button(button, down);
        }
        window.shows(button, |p| {
            has_speed(p, &speed.to_string()) && marked(p) == Some(step)
        });
        assert_eq!(computer.state().mice[0].speed.dpi, Some(speed));
    }
    // So is any button that Linux gets, and it does its work.
    let is_held = |p: &Page| p.get_buttons().iter().any(|b| b.held && b.name == "Back");
    assert_eq!(computer.button("back", true), [(BTN_SIDE, true)]);
    window.shows("the button is held", is_held);
    assert_eq!(computer.button("back", false), [(BTN_SIDE, false)]);
    window.shows("it is released", |p| !is_held(p));
    assert_eq!(computer.state().mice[0].in_use, None);
    assert_eq!(computer.g502().writes(), []);
    assert!(!computer.file().exists());

    // Switched off once it stays off, whoever opens the window next.
    window.page().invoke_switch_start();
    window.did("Ratonera no longer starts when the computer turns on");
    assert!(!starts.exists());
    window.close();
    computer.stop_service();
    computer.start_service();
    let window = computer.window();
    assert_eq!(
        (window.page().get_said(), starts.exists()),
        ("".into(), false)
    );
    assert!(!window.page().get_starts());
    window.close();
    assert_eq!(computer.g502().writes(), []);
}

#[test]
fn hold_and_move_to_scroll() {
    let computer = Computer::start();
    let wheel = ButtonId::Linux(BTN_MIDDLE);
    let click = [(BTN_MIDDLE, 1), (BTN_MIDDLE, 0)];
    for mouse in 0..2 {
        let window = computer.window_of(mouse as i32);
        assert_eq!(computer.click(mouse, BTN_MIDDLE), click);
        window.give("Wheel click", SCROLL);
        window.did(&format!("Wheel click set to {SCROLL}"));
        eventually("in use", || !computer.is_free(mouse));
        if mouse == 0 {
            computer.has_taken_over();
        }
        // Without movement it is what it was. The first one after taking over is still its own.
        for _ in 0..2 {
            assert_eq!(computer.click(mouse, BTN_MIDDLE), click);
        }

        let hold = || computer.after(mouse, |sim| sim.button(&wheel, true));
        let moves = |x, y| computer.after(mouse, |sim| sim.moves(x, y));
        assert_eq!(hold(), []);
        let down = moves(0, 80);
        let sum = |axis| -> i32 { down.iter().filter(|e| e.0 == axis).map(|e| e.1).sum() };
        assert_eq!(
            (sum(REL_WHEEL), sum(REL_WHEEL_HI_RES)),
            (-2, -240),
            "{down:?}"
        );
        assert!(
            down.iter().all(|e| e.0 != REL_X && e.0 != REL_Y),
            "{down:?}"
        );
        assert!(moves(80, 0).contains(&(REL_HWHEEL, 2)));
        // The left click is never held back.
        let left = [(BTN_LEFT, 1), (BTN_LEFT, 0)];
        assert_eq!(computer.click(mouse, BTN_LEFT), left);
        let up = computer.after(mouse, |sim| sim.button(&wheel, false));
        assert_eq!(up, [], "a click at the end of scrolling");
        assert_eq!(moves(5, 7), [(REL_X, 5), (REL_Y, 7)]);

        // A pause in the middle of it: the pointer has to move.
        hold();
        moves(0, 80);
        computer.pause(true);
        window.shows("paused", is_paused);
        eventually("free", || computer.is_free(mouse));
        assert_eq!(moves(5, 7), [(REL_X, 5), (REL_Y, 7)]);
        computer.after(mouse, |sim| sim.button(&wheel, false));
        window.page().invoke_fix(0);
        window.shows("resumed", |p| !is_paused(p));
        window.close();
    }
    assert_eq!(computer.g502().violations(), Vec::<String>::new());
}

/// The game is added once and is for both. A mouse that has nothing of its own there does what it
/// does on the desktop, until something is changed for it.
#[test]
fn a_game_with_two_mice() {
    let computer = Computer::start();
    let window = computer.window_of(1);
    window.give("Back", "Undo");
    window.did("Back set to Undo");
    to_mouse(&window, 0);
    window.give("Back", "Copy");
    window.did("Back set to Copy");
    computer.in_front("Deep Rock");
    computer.in_front("io.github.ratonera");
    window.add_program("Deep Rock");
    assert!(!window.is_on_its_own());
    window.give("Back", "Paste");
    window.did("Back set to Paste in Deep Rock");
    assert!(window.is_on_its_own());

    let both = |first: u16, second: u16| {
        computer.sends(0, BTN_SIDE, &[CTRL, first]);
        computer.sends(1, BTN_SIDE, &[CTRL, second]);
    };
    both(V, Z);
    to_mouse(&window, 1);
    assert!(!window.is_on_its_own());
    assert_eq!(window.does("Back"), "Undo");

    // What it does on the desktop changes, and it follows.
    computer.in_front("Mail");
    window.shows("the usual one", |p| active_profile(p) == "Desktop");
    both(C, Z);
    window.give("Back", "Select all");
    window.did("Back set to Select all");
    both(C, A);
    computer.in_front("Deep Rock");
    window.shows("the game", |p| active_profile(p) == "Deep Rock");
    both(V, A);

    // With something of its own there it does not follow any more, and the profile can be reset:
    // for all of them, and Ctrl+Z brings back what each had.
    window.give("Back", "Paste");
    window.did("Back set to Paste in Deep Rock");
    both(V, V);
    computer.in_front("Mail");
    both(C, A);
    computer.in_front("Deep Rock");
    window.shows("the game", |p| active_profile(p) == "Deep Rock");
    both(V, V);
    window.reset_profile("Deep Rock");
    window.did("Deep Rock uses the settings of Desktop");
    both(C, A);
    window.page().invoke_undo();
    window.did("Undone");
    both(V, V);
    window.close();
}

/// It lasts over a restart of the service, and what is changed meanwhile counts afterwards.
#[test]
fn a_pause_with_the_service_restarted_in_between() {
    let mut computer = Computer::start();
    let window = computer.window_of(1);
    window.give("Back", "Undo");
    window.did("Back set to Undo");
    to_mouse(&window, 0);
    window.give("Back", "Copy");
    window.did("Back set to Copy");
    window.faster();
    window.did("DPI set to 1600");
    computer.sends(0, BTN_SIDE, &[CTRL, C]);
    computer.sends(1, BTN_SIDE, &[CTRL, Z]);

    let are_free = |computer: &Computer| {
        eventually("both work by themselves", || {
            (0..2).all(|mouse| computer.is_free(mouse))
        });
        for mouse in 0..2 {
            let own = [(BTN_SIDE, 1), (BTN_SIDE, 0)];
            assert_eq!(computer.click(mouse, BTN_SIDE), own);
        }
        assert_eq!(computer.g502().dpi(), 1200);
    };
    computer.pause(true);
    window.shows("paused", is_paused);
    are_free(&computer);
    window.give("Back", "Paste");
    window.did("Back set to Paste");
    are_free(&computer);

    computer.stop_service();
    window.shows("stopped", |p| p.get_notice_button() == "Start");
    computer.start_service();
    window.open_again(0);
    window.shows("still paused", is_paused);
    are_free(&computer);
    let trouble = window.page().get_troubles().row_data(0).unwrap();
    assert_eq!(
        (&*trouble.found, &*trouble.button),
        ("Ratonera is paused", "Resume")
    );
    window.page().invoke_fix(0);
    window.shows("resumed", |p| !is_paused(p));
    computer.has_taken_over();
    computer.sends(0, BTN_SIDE, &[CTRL, V]);
    computer.sends(1, BTN_SIDE, &[CTRL, Z]);
    eventually("faster", || computer.g502().dpi() == 1600);
    window.close();
}

/// What the README tells whoever wants to uninstall it.
#[test]
fn everything_is_put_back_and_taken_back() {
    let own = Pointer {
        speed: 0.25,
        ..Pointer::default()
    };
    let computer = Computer::with(own.clone());
    let window = computer.window_of(1);
    window.give("Back", "Undo");
    window.did("Back set to Undo");
    window.faster();
    window.did("Pointer speed set to +");
    to_mouse(&window, 0);
    window.give("Back", "Copy");
    window.did("Back set to Copy");
    let is_set_up = || {
        computer.sends(0, BTN_SIDE, &[CTRL, C]);
        computer.sends(1, BTN_SIDE, &[CTRL, Z]);
        eventually("the speed", || computer.kwin.pointer(NODES[1]).speed == 0.4);
    };
    is_set_up();
    for _ in 0..2 {
        window.shows("something to put back", |p| p.get_can_put_all_back());
        window.page().invoke_put_all_back();
        window.did("All mice reset");
        eventually("as they were", || {
            computer.is_free(0) && computer.is_free(1) && computer.kwin.pointer(NODES[1]) == own
        });
        window.shows("nothing to put back", |p| !p.get_can_put_all_back());
        window.page().invoke_undo();
        window.did("Undone");
        is_set_up();
    }
    window.close();
}

/// The other button on the icon, with the window open beside it.
#[test]
fn the_speeds_in_the_menu_of_the_icon() {
    let computer = Computer::start();
    let panel = Panel::start(&computer.bus);
    let window = computer.window();
    eventually("the icon", || panel.icons() == 1);
    // The first change takes the mouse over, wherever it is made.
    click(&panel, "2400");
    window.shows("the new speed", |p| has_speed(p, "2400"));
    eventually("faster", || computer.g502().dpi() == 2400);
    eventually("the menu", || panel.menu().find("DPI: 2400").is_some());
    click(&panel, "Fast");
    eventually("KWin", || computer.kwin.pointer(NODES[1]).speed == 1.0);
    to_mouse(&window, 1);
    window.shows("its new speed", |p| has_speed(p, "+10"));

    computer.pause(true);
    window.shows("paused", is_paused);
    eventually("free", || computer.is_free(0));
    assert_eq!(computer.g502().dpi(), 1200);
    computer.pause(false);
    window.shows("resumed", |p| !is_paused(p));
    eventually("faster", || computer.g502().dpi() == 2400);
    window.close();
}

/// A click on the icon while the window is open. The program itself is started by the service and
/// has no screen here: it finds the first window, hands over the token and ends.
#[test]
fn a_second_start_calls_the_first_window() {
    let program = env!("CARGO_BIN_EXE_ratonera-ui");
    let computer = Computer::start();
    let panel = Panel::start(&computer.bus);
    let home = computer.folder.display().to_string();
    let start = |token: &str| {
        Command::new(program)
            .env_clear()
            .env("DBUS_SESSION_BUS_ADDRESS", computer.bus.socket())
            .envs([("HOME", &home), ("XDG_RUNTIME_DIR", &home)])
            .env("XDG_ACTIVATION_TOKEN", token)
            .stderr(Stdio::null())
            .status()
            .unwrap()
    };
    let (show, shown) = channel();
    let show = move |call| show.send(call).unwrap();
    let first = ratonera_ipc::only_window(computer.bus.address(), None, Box::new(show));
    let first = first.unwrap().expect("there is no other");
    let is_called = || shown.recv_timeout(Duration::from_secs(4)).unwrap();
    let by = |token: &str| Call::Show(Some(token.into()));
    assert!(start("from the menu of programs").success());
    assert_eq!(is_called(), by("from the menu of programs"));

    // As it is installed, except that it must not find the bus of the person who runs the tests.
    let programs = computer.programs();
    std::fs::create_dir_all(&programs).unwrap();
    let installed = programs.join("ratonera-ui");
    let script = format!(
        "#!/bin/sh\nexec /usr/bin/env -i HOME={home} XDG_RUNTIME_DIR={home} \
         DBUS_SESSION_BUS_ADDRESS={} XDG_ACTIVATION_TOKEN=\"$XDG_ACTIVATION_TOKEN\" {program}\n",
        computer.bus.socket()
    );
    ratonera_sim::temp::program(&installed, &script);
    eventually("the icon", || panel.icons() == 1);
    panel.activate(Some("from the icon"));
    assert_eq!(is_called(), by("from the icon"));
    panel.gives("from its menu");
    click(&panel, "Open Ratonera");
    assert_eq!(is_called(), by("from its menu"));

    // Once it has closed, the next start is the first. Without a screen that is all it can do.
    drop(first);
    assert!(!start("").success());
    assert!(shown.try_recv().is_err());
}
