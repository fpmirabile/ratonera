//! "Quit" ends the service and the window, wherever it is clicked and whatever they are doing. A
//! service that ends in any other way takes no window along.
use super::*;
use ratonera_ipc::{CLOSING, Call, OnlyWindow, only_window};
use std::sync::mpsc::{Receiver, channel};

/// As the program opens it: the only one, which others can call.
struct Only {
    window: Window,
    only: OnlyWindow,
    called: Receiver<Call>,
}

impl Only {
    fn open(computer: &Computer) -> Self {
        let (tell, called) = channel();
        let call = move |call| drop(tell.send(call));
        let only = only_window(computer.bus.address(), None, Box::new(call)).unwrap();
        Only {
            window: Window(Program::start(computer.bus.address())),
            only: only.expect("no other window"),
            called,
        }
    }

    /// On the page of the G502.
    fn on_page(computer: &Computer) -> Self {
        let open = Self::open(computer);
        open.window.shows("the G502", |p| {
            p.get_title() == "Logitech G502 X PLUS" && has_speed(p, "1600")
        });
        open
    }

    fn is_told(&self) {
        let call = self.called.recv_timeout(Duration::from_secs(4));
        assert_eq!(call, Ok(Call::Quit));
    }

    fn end(self) {
        let is_over = self.called.try_iter().any(|call| call == Call::Quit);
        self.window.0.end(Some(self.only), is_over);
    }

    /// The window hears that the person has quit, and ends.
    fn follows(self) {
        self.is_told();
        self.window.0.end(Some(self.only), true);
    }
}

impl Computer {
    /// The service has the G502, with 1600 DPI.
    pub(super) fn in_use() -> Self {
        let computer = Computer::start();
        let window = computer.window();
        window.faster();
        window.did("DPI set to 1600");
        window.close();
        computer.has_taken_over();
        computer
    }

    fn with_icon() -> (Self, Panel) {
        let computer = Computer::in_use();
        let panel = Panel::start(&computer.bus);
        eventually("the icon", || panel.icons() == 1);
        (computer, panel)
    }

    /// Everything is as if Ratonera had never run, except for what it remembers.
    fn has_ended(&mut self) {
        assert_eq!(self.service.take().unwrap().join().unwrap(), Ok(()));
        assert!(self.g502().is_on_its_own());
    }

    /// Started again, the mouse has this speed without a click.
    fn comes_back_with(&mut self, dpi: u16) {
        self.start_service();
        let open = Only::open(self);
        open.window
            .shows("the speed", |p| has_speed(p, &dpi.to_string()));
        eventually("the mouse", || self.g502().dpi() == dpi);
        open.end();
    }
}

#[test]
fn in_the_window() {
    let mut computer = Computer::in_use();
    let open = Only::on_page(&computer);
    // The change is still on its way.
    open.window.faster();
    open.window.page().invoke_show_settings();
    open.window.page().invoke_quit();
    assert!(open.window.app.quits());
    open.end();
    computer.has_ended();
    computer.comes_back_with(2000);
}

#[test]
fn in_the_icon_while_the_window_is_open() {
    let (mut computer, panel) = Computer::with_icon();
    let open = Only::on_page(&computer);
    open.window.faster();
    open.window.did("DPI set to 2000");
    // Not let go yet.
    let page = open.window.page();
    page.invoke_hold(-1);
    page.invoke_drag(1.0);
    click(&panel, "Quit Ratonera");
    open.follows();
    computer.has_ended();
    computer.comes_back_with(25600);
}

#[test]
fn in_the_icon_without_a_window() {
    let (mut computer, panel) = Computer::with_icon();
    click(&panel, "Quit Ratonera");
    computer.has_ended();
}

/// It does nothing for a while, and then goes on.
#[test]
fn while_the_window_hangs() {
    let (mut computer, panel) = Computer::with_icon();
    let open = Only::on_page(&computer);
    let start = Instant::now();
    click(&panel, "Quit Ratonera");
    computer.has_ended();
    let took = start.elapsed();
    assert!(took >= CLOSING && took < 3 * CLOSING, "{took:?}");
    let start = Instant::now();
    open.follows();
    assert!(start.elapsed() < 2 * CLOSING);
}

#[test]
fn while_the_window_is_starting() {
    let (mut computer, panel) = Computer::with_icon();
    // Nothing has arrived yet.
    let open = Only::open(&computer);
    click(&panel, "Quit Ratonera");
    open.follows();
    computer.has_ended();
}

/// The person closes it again at once, before the service has the mice.
#[test]
fn while_the_service_is_starting() {
    let mut computer = Computer::start();
    let open = Only::open(&computer);
    open.window.page().invoke_quit();
    open.end();
    computer.has_ended();
}

#[test]
fn while_a_macro_is_recorded() {
    let (mut computer, panel) = Computer::with_icon();
    let open = Only::on_page(&computer);
    open.window.turn_to("Macros");
    let page = open.window.page();
    page.invoke_record_macro();
    open.window.app.key(A, true, 0);
    page.invoke_news();
    assert!(page.get_panel() != ratonera_ui::window::PanelKind::Closed);
    click(&panel, "Quit Ratonera");
    open.follows();
    computer.has_ended();
    // What was not finished is not kept.
    let folder = |name| computer.folder.join(name);
    let store = Store::new(&folder("config"), &folder("state"));
    assert_eq!(store.load().settings.macros, []);
}

#[test]
fn twice_in_a_row() {
    let (mut computer, panel) = Computer::with_icon();
    let open = Only::on_page(&computer);
    let quit = panel.menu().find("Quit Ratonera").unwrap().id;
    panel.click(quit);
    panel.click(quit);
    open.window.page().invoke_quit();
    open.is_told();
    open.end();
    computer.has_ended();
}

/// Only stopped, as `systemctl stop` or an update does, or gone with a crash: for a window both are
/// the same, because all it sees is that the name on the bus has no owner any more.
#[test]
fn a_service_that_goes_without_that_leaves_the_window_open() {
    let mut computer = Computer::in_use();
    let open = Only::on_page(&computer);
    computer.stop_service();
    open.window
        .shows("that it is gone", |p| p.get_notice_button() == "Start");
    assert_eq!(open.called.try_iter().count(), 0);
    assert!(!open.window.app.quits());
    computer.start_service();
    open.window
        .shows("the mouse again", |p| has_speed(p, "1600"));
    open.end();
    // Closing the window ends nothing else.
    assert!(!computer.service.as_ref().unwrap().is_finished());
}
