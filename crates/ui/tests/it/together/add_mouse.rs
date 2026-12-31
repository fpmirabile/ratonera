//! "Set up buttons", with the files that the service writes.
use super::*;
use ratonera_ipc::{DescribedBy, MouseState};
use ratonera_model::BTN_LEFT;
use ratonera_ui::window::{Finds, PanelKind};

impl Computer {
    fn unknown(&self) -> MouseState {
        let client = Client::connect(self.bus.address(), Box::new(|_| {})).unwrap();
        client.state().unwrap().mice.remove(1)
    }

    /// The hand clicks with the mouse that nobody knows. Returns what programs got.
    fn press(&self, button: u16) -> Vec<(u16, bool)> {
        let sim = &self.mice.0[1];
        sim.desktop.take();
        for down in [true, false] {
            sim.button(&ButtonId::Linux(button), down);
            if let Device::Generic(mouse) = &sim.device {
                mouse.catch_up();
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let events = sim.desktop.take().into_iter().flat_map(|(_, frame)| frame);
        { events.filter(|e| e.kind == EV_KEY) }
            .map(|e| (e.code, e.value == 1))
            .collect()
    }

    fn device_files(&self) -> Vec<String> {
        let files = std::fs::read_dir(self.folder.join("config/devices"));
        let files = files.into_iter().flatten().flatten();
        let mut names: Vec<_> = files
            .map(|f| f.file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
}

fn names(page: &Page) -> Vec<String> {
    let buttons = page.get_buttons();
    buttons.iter().map(|b| b.name.into()).collect()
}

fn click(button: u16) -> [(u16, bool); 2] {
    [(button, true), (button, false)]
}

/// Begins, and presses the left one until it is heard.
fn begins(computer: &Computer, window: &Window) {
    window.shows("looking", |p| p.get_finds() == Finds::Left);
    // The mouse hears it a moment later, and until then its buttons do their work.
    eventually("heard", || {
        let clicks = computer.press(BTN_LEFT);
        let downs = clicks.iter().filter(|(_, down)| *down);
        assert!(downs.eq(&[(BTN_LEFT, true)]), "{clicks:?}");
        window.hear();
        window.page().get_finds() == Finds::Others
    });
}

#[test]
fn a_mouse_is_added_changed_shared_and_taken_away() {
    let mut computer = Computer::start();
    let window = computer.window_of(1);
    window.app.set_keyboard(true);
    window.give("Back", "Copy");
    window.did("Back set to Copy");
    computer.sends(1, BTN_SIDE, &[CTRL, C]);

    window.shows("the offer", |p| p.get_can_add_mouse());
    window.page().invoke_add_mouse();
    begins(&computer, &window);
    for button in [BTN_SIDE, BTN_EXTRA] {
        assert_eq!(computer.press(button), [], "only the window hears it");
    }
    window.shows("both", |p| names(p) == ["Left click", "Back", "Forward"]);
    window
        .page()
        .invoke_typing_button_name("Thumb, front".into());
    window.page().invoke_typed();
    window.page().invoke_typing_mouse_name("ACME One".into());
    window.page().invoke_nudge_marker(2, 3, 0);
    let place = window.app.view().buttons()[2].at;
    assert_eq!(computer.device_files(), [""; 0]);
    window.page().invoke_done_describing();
    window.did("ACME One set up");
    window.shows("its name", |p| p.get_title() == "ACME One");
    assert_eq!(computer.device_files(), ["usb-1234-5678.toml"]);
    // At once: names, places, and what was set before. All buttons are back at their work.
    assert_eq!(window.app.view().buttons()[2].at, place);
    assert!(names(&window.page()).contains(&"Thumb, front".into()));
    computer.sends(1, BTN_SIDE, &[CTRL, C]);
    eventually("Forward does its work", || {
        computer.press(BTN_EXTRA) == click(BTN_EXTRA)
    });
    window.give("Thumb, front", "Paste");
    window.did("Thumb, front set to Paste");
    computer.sends(1, BTN_EXTRA, &[CTRL, V]);

    // Undo goes through all of it, although the settings call the buttons by other names then.
    assert!(window.page().get_can_edit_mouse());
    window.page().invoke_add_mouse();
    assert_eq!(window.page().get_finds(), Finds::Nothing);
    window.page().invoke_typing_mouse_name("ACME Two".into());
    window.page().invoke_done_describing();
    window.did("Buttons of ACME Two changed");
    window.shows("the new name", |p| p.get_title() == "ACME Two");
    window.page().invoke_undo();
    window.did("Undone");
    window.shows("the old name", |p| p.get_title() == "ACME One");
    computer.sends(1, BTN_EXTRA, &[CTRL, V]);

    // It lasts, and the file says no more than what the person typed.
    window.close();
    computer.stop_service();
    computer.start_service();
    let window = computer.window_of(1);
    assert_eq!(window.page().get_title(), "ACME One");
    window.page().invoke_add_mouse();
    window.page().invoke_share_mouse();
    window.shows("the file", |p| p.get_panel() == PanelKind::Share);
    let page = window.page();
    assert!(page.get_share_text().contains("name = \"ACME One\""));
    page.invoke_typing_folder(computer.folder.join("mine").display().to_string().into());
    page.invoke_save_shared();
    window.shows("saved", |p| p.get_share_saved() != "");
    let file = computer.folder.join("mine/acme-one.toml");
    assert_eq!(*page.get_share_saved(), *file.display().to_string());
    assert_eq!(
        std::fs::read_to_string(file).unwrap(),
        *page.get_share_text()
    );

    window.page().invoke_ask(Question::RemoveLayout, 0);
    assert_eq!(window.page().get_question(), Question::RemoveLayout);
    window.page().invoke_remove_layout();
    window.did("Custom layout of ACME One removed");
    window.shows("the offer again", |p| p.get_can_add_mouse());
    assert_eq!(window.page().get_title(), "Some mouse");
    assert_eq!(computer.unknown().described_by, DescribedBy::Nobody);
    computer.sends(1, BTN_SIDE, &[CTRL, C]);
    computer.sends(1, BTN_EXTRA, &[CTRL, V]);
    window.page().invoke_undo();
    window.shows("added again", |p| p.get_title() == "ACME One");
    window.close();
}

/// Closed, crashed or left: the mouse works as before, and there is no file.
#[test]
fn a_window_that_goes_in_the_middle_leaves_nothing_behind() {
    let computer = Computer::start();
    for closes in [true, false] {
        let window = computer.window_of(1);
        window.app.set_keyboard(true);
        window.page().invoke_add_mouse();
        begins(&computer, &window);
        assert_eq!(computer.press(BTN_SIDE), []);
        if closes {
            window.close();
        } else {
            window.page().invoke_close();
            window.shows("the page", |p| p.get_panel() == PanelKind::Closed);
        }
        eventually("back at its work", || {
            computer.press(BTN_SIDE) == click(BTN_SIDE)
        });
        assert_eq!(computer.device_files(), [""; 0]);
        let mouse = computer.unknown();
        assert_eq!(
            (mouse.described_by, mouse.configured),
            (DescribedBy::Nobody, false)
        );
    }
}
