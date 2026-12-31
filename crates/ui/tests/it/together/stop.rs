//! "Stop" in the settings ends the service and leaves the window open. It comes back when the person
//! wants it, and not before.
use super::*;

fn status(window: &Window) -> (String, String) {
    let service = window.page().get_service();
    (service.word.into(), service.button.into())
}

impl Window {
    /// In the settings, with a click on the one button for the service.
    fn stops(&self) {
        self.page().invoke_show_settings();
        assert_eq!(status(self), ("Running".into(), "Stop".into()));
        self.page().invoke_act_on_service();
    }

    fn is_stopped(&self) {
        self.shows("Stopped", |p| p.get_service().word == "Stopped");
        assert_eq!(status(self).1, "Start");
        assert!(!self.app.quits());
    }
}

impl Computer {
    fn is_left_alone(&mut self) {
        assert_eq!(self.service.take().unwrap().join().unwrap(), Ok(()));
        assert!(self.g502().is_on_its_own());
    }

    fn has_service(&self) -> bool {
        let client = Client::connect(self.bus.address(), Box::new(|_| {})).unwrap();
        client.state().is_ok()
    }
}

#[test]
fn the_window_stays_and_the_mice_are_given_back() {
    let mut computer = Computer::start();
    let window = computer.window();
    window.faster();
    window.did("DPI set to 1600");
    // This one is still on its way, and somebody types another.
    window.faster();
    window.page().invoke_typing_speed("2400".into());
    window.stops();
    window.is_stopped();
    computer.is_left_alone();

    // The other pages say so, with the same button.
    window.page().invoke_back();
    assert_eq!(window.page().get_notice_button(), "Start");
    window.page().invoke_look_again();
    window.page().invoke_show_profiles();
    window.hear();
    assert_eq!(window.page().get_notice_button(), "Start");
    assert!(!computer.has_service());

    // Started again, everything is as it was left.
    computer.start_service();
    window.shows("the service", |p| p.get_service().word == "Running");
    eventually("the speed", || computer.g502().dpi() == 2400);

    window.stops();
    window.is_stopped();
    computer.is_left_alone();
    // Closing the window starts nothing either.
    window.close();
    assert!(!computer.has_service());
}

#[test]
fn twice_and_while_a_terminal_does_the_same() {
    let mut computer = Computer::in_use();
    let window = computer.window();
    window.stops();
    // No other click counts until it is done.
    assert_eq!(status(&window).1, "One moment...");
    window.page().invoke_act_on_service();
    computer.stop_service();
    window.is_stopped();
    window.hear();
    assert_eq!(status(&window).0, "Stopped");
    assert!(computer.g502().is_on_its_own() && !computer.has_service());
    window.close();
}
