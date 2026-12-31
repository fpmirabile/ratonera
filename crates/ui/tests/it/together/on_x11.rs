//! A desktop on X11 that is not KDE: nobody but the X server tells which program is in front.
use super::*;
use crate::common::active_profile;
use ratonera_fakes::x11::{self, Computer as Display};
use std::os::unix::net::UnixListener;
use std::sync::Mutex;

const GAME: u32 = 0x40_0001;
const EDITOR: u32 = 0x60_0001;

struct OnX11 {
    display: Arc<Mutex<Display>>,
    mice: Plugged,
    folder: PathBuf,
    bus: PrivateBus,
    /// Whoever sleeps and locks is there on every desktop.
    _logind: Logind,
    _system: PrivateBus,
    service: Option<Running>,
}

impl OnX11 {
    /// `wayland`: a compositor has its socket there too.
    fn start(name: &str, wayland: bool) -> Self {
        let name = format!("ratonera-{name}-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&folder).unwrap();
        let listener = UnixListener::bind(folder.join("X0")).unwrap();
        if wayland {
            // It answers nobody.
            UnixListener::bind(folder.join("wayland")).unwrap();
        }
        let mut display = Display::default();
        display.window_manager();
        display.change(GAME, "WM_CLASS", b"factorio\0Factorio\0");
        display.change(EDITOR, "WM_CLASS", b"editor\0Editor\0");
        display.front(EDITOR);
        let display = Arc::new(Mutex::new(display));
        let served = display.clone();
        std::thread::spawn(move || x11::serve(&listener, &served));
        let (bus, system) = (PrivateBus::start(), PrivateBus::start());
        let logind = Logind::start(&system);
        let mice = Plugged::both(&folder);
        let plugged = Box::new(mice.clone());
        let service = run(plugged, &folder, [&bus, &system], String::new());
        OnX11 {
            display,
            mice,
            folder,
            bus,
            _logind: logind,
            _system: system,
            service: Some(service),
        }
    }

    /// Long enough to count.
    fn in_front(&self, window: u32) {
        self.display.lock().unwrap().front(window);
        std::thread::sleep(SETTLE + Duration::from_millis(30));
    }

    /// Until "Back" of the mouse that nobody knows does this.
    fn back_is(&self, key: u16) {
        let sim = &self.mice.0[1];
        eventually(&format!("{key}"), || {
            sim.desktop.take();
            for down in [true, false] {
                sim.button(&ButtonId::Linux(BTN_SIDE), down);
                std::thread::sleep(Duration::from_millis(10));
            }
            let events = sim.desktop.take().into_iter().flat_map(|(_, frame)| frame);
            let mut down = events.filter(|e| e.kind == EV_KEY && e.value == 1);
            down.next_back().is_some_and(|e| e.code == key)
        });
    }
}

impl Drop for OnX11 {
    fn drop(&mut self) {
        self.bus.end();
        if let Some(service) = self.service.take() {
            let _ = service.join();
        }
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

#[test]
fn the_profile_follows_the_program_in_front() {
    let computer = OnX11::start("x11", false);
    let window = Window(Program::start(computer.bus.address()));
    window.shows("both mice", |p| p.get_cards().row_count() == 2);
    computer.in_front(GAME);
    computer.in_front(EDITOR);
    let page = window.page();
    page.invoke_show_profiles();
    page.invoke_new_profile();
    let game = |p: &Page| p.get_programs().iter().position(|p| p.name == "Factorio");
    window.shows("the game", |p| game(p).is_some());
    page.invoke_add_program(game(&page).unwrap() as i32);
    window.shows("that profiles follow", |p| p.get_auto_switch());
    page.invoke_open_card(1);
    window.shows("the mouse", |p| p.get_title() == "Some mouse");
    window.give("Back", "Copy");
    window.did("Back set to Copy");

    computer.in_front(GAME);
    window.shows("the profile of the game", |p| {
        active_profile(p) == "Factorio"
    });
    window.give("Back", "Paste");
    window.did("Back set to Paste in Factorio");
    computer.back_is(V);
    computer.in_front(EDITOR);
    window.shows("the usual one", |p| active_profile(p) == "Desktop");
    computer.back_is(C);
    window.close();
}

/// There the X server knows only the windows of old programs, so it is not asked.
#[test]
fn beside_a_compositor_the_x_server_is_not_asked() {
    let computer = OnX11::start("wayland", true);
    let window = Window(Program::start(computer.bus.address()));
    window.shows("both mice", |p| p.get_cards().row_count() == 2);
    // It would have been asked before the mice came.
    std::thread::sleep(Duration::from_millis(100));
    assert!(computer.display.lock().unwrap().client.is_none());
    window.close();
}
