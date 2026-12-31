//! `ratonera restore`: handing every mouse back that we still owe something.
use crate::computer::Computer;
use ratonera_proto::hidpp::restores_owed;
use ratonera_proto::{Error, NativeMouse};
use std::time::Duration;

/// Repairs everything that we can have changed.
const LAST_RESORT: &str = "If a button does not work: switch the mouse off, wait 5 seconds and switch it on. \
     That always repairs it.";
/// How long it goes on with a mouse that sleeps, is unplugged or is still in use.
const PATIENCE: Duration = Duration::from_secs(60);
/// One try to open a mouse, and one to put it in order.
const TRY: Duration = Duration::from_secs(5);
const PAUSE: Duration = Duration::from_millis(500);

/// False if something is still owed. Opens nothing when nothing is.
pub fn restore(computer: &dyn Computer, say: &mut dyn FnMut(&str)) -> bool {
    match restores_owed(computer.state()) {
        Ok(0) => {
            say("Nothing to do: Ratonera has changed no mouse. No mouse was opened.");
            say(LAST_RESORT);
            return true;
        }
        Ok(_) => {}
        Err(e) => {
            say(&format!(
                "I cannot see whether a mouse is waiting to be put back: {e}. {LAST_RESORT}"
            ));
            return false;
        }
    }
    say("Ratonera has changed a mouse and not put it back yet. Doing it now.");
    match give_back(computer, say) {
        Ok(lost) if lost.is_empty() => {
            say("What I changed in the mouse is as it was. I read it back to be sure.");
        }
        Ok(lost) => say(&format!(
            "The buttons of the mouse are as they were. I read them back to be sure. \
             Not put back: {}. Switching the mouse off and on does that.",
            lost.join("; ")
        )),
        Err(why) => {
            say(&format!(
                "The mouse could not be put back yet: {why}. {LAST_RESORT} \
                 Then run: ratonera restore"
            ));
            return false;
        }
    }
    say(LAST_RESORT);
    true
}

/// Returns the settings that could not be put back; power brings them back. `Err`: why something is
/// still owed. It stays on record.
fn give_back(computer: &dyn Computer, say: &mut dyn FnMut(&str)) -> Result<Vec<String>, String> {
    let clock = computer.clock();
    let end = clock.now() + PATIENCE;
    let mut lost = vec![];
    let mut told = String::new();
    let owed = || restores_owed(computer.state()).map_err(|e| e.to_string());
    loop {
        let mut why = "the mouse is not connected".to_owned();
        let mut help = "Plug the receiver or the cable of the mouse in.";
        for mouse in computer.mice() {
            let before = owed()?;
            let Some(opened) = computer.open(&mouse, clock.now() + TRY) else {
                continue;
            };
            match opened.and_then(|mut m| m.hand_back(clock.now() + TRY)) {
                Ok(not_back) if owed()? < before => lost.extend(not_back),
                Ok(_) => {}
                Err(e) => {
                    help = match e {
                        Error::Offline => "Move the mouse, to wake it up. Is it switched on?",
                        Error::Invalid(_) => "Switch the mouse off, wait 5 seconds, switch it on.",
                        _ => "I will go on trying for a moment.",
                    };
                    why = e.to_string();
                }
            }
        }
        if owed()? == 0 {
            return Ok(lost);
        }
        if clock.now() >= end {
            return Err(why);
        }
        if told != why {
            say(&format!("Not yet: {why}. {help}"));
            told = why;
        }
        computer.pause(PAUSE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratonera_daemon::linux::Connected;
    use ratonera_input::fake::FakeDesktop;
    use ratonera_model::clock::{Clock, FakeClock, Time};
    use ratonera_model::{DeviceSpec, device};
    use ratonera_proto::Desired;
    use ratonera_proto::hidpp::HidppMouse;
    use ratonera_sim::hidpp::{Action, Fault, Setup, SimMouse};
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    /// With a simulated mouse, on which time does not have to pass.
    struct Simulated {
        clock: FakeClock,
        mouse: SimMouse,
        spec: DeviceSpec,
        state: PathBuf,
        is_connected: bool,
    }

    impl Simulated {
        fn new() -> Self {
            let spec = device::named("g502-x-plus").unwrap();
            let clock = FakeClock::default();
            let desktop = FakeDesktop::default();
            Simulated {
                mouse: SimMouse::new(&spec, Setup::default(), clock.clone(), desktop),
                clock,
                spec,
                state: ratonera_sim::temp::folder("restore"),
                is_connected: true,
            }
        }

        /// Whoever used the mouse has crashed.
        fn left_behind() -> Self {
            let computer = Simulated::new();
            let mouse = &computer.mice()[0];
            let mut mouse = computer.open(mouse, Time::MAX).unwrap().unwrap();
            let desired = Desired {
                handled: ["back".into()].into(),
                dpi: Some(3200),
                report_rate_hz: Some(500),
                ..Desired::default()
            };
            mouse.take_over(desired).unwrap();
            assert!(!computer.is_as_found());
            computer
        }

        fn is_as_found(&self) -> bool {
            assert_eq!(self.mouse.violations(), [""; 0]);
            self.mouse.table() == self.mouse.stock_table()
                && self.mouse.is_on_its_own()
                && !self.mouse.is_spied_on()
                && (self.mouse.dpi(), self.mouse.report_rate_hz()) == (1200, 1000)
        }

        fn restore(&self) -> (bool, String) {
            let mut said = vec![];
            let done = restore(self, &mut |text| said.push(text.to_owned()));
            (done, said.join("\n"))
        }
    }

    impl Drop for Simulated {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.state);
        }
    }

    impl Computer for Simulated {
        fn clock(&self) -> Arc<dyn Clock> {
            Arc::new(self.clock.clone())
        }

        fn pause(&self, time: Duration) {
            self.clock.advance(time);
        }

        fn state(&self) -> &Path {
            &self.state
        }

        fn mice(&self) -> Vec<Connected> {
            let mouse = Connected {
                id: self.mouse.id(),
                name: self.spec.name.clone(),
                spec: Some(self.spec.clone()),
                place: "/devices/simulated/mouse".into(),
                hidpp: Some(("/simulated/hidraw0".into(), self.mouse.device())),
                input: None,
                is_receiver: false,
            };
            { self.is_connected.then_some(mouse) }.into_iter().collect()
        }

        fn open(
            &self,
            mouse: &Connected,
            deadline: Time,
        ) -> Option<ratonera_proto::Result<HidppMouse>> {
            Some(HidppMouse::open(
                Box::new(self.mouse.connect()),
                self.clock(),
                mouse.id,
                self.mouse.device(),
                mouse.spec.clone(),
                self.state.clone(),
                deadline,
            ))
        }
    }

    #[test]
    fn nothing_is_opened_when_nothing_is_owed() {
        let computer = Simulated::new();
        let (done, said) = computer.restore();
        assert!(done && said.starts_with("Nothing to do"), "{said}");
        assert_eq!(computer.mouse.requests(), 0);
    }

    /// Then "nothing to do" could be wrong. A folder that is a link to itself stops root too.
    #[test]
    fn a_folder_that_cannot_be_read() {
        let mut computer = Simulated::left_behind();
        let folder = computer.state.join("loop");
        std::os::unix::fs::symlink(&folder, &folder).unwrap();
        let state = std::mem::replace(&mut computer.state, folder);
        let (done, said) = computer.restore();
        computer.state = state;
        assert!(!done && !said.contains("Nothing to do"), "{said}");
        assert!(said.contains("wait 5 seconds"), "{said}");
    }

    #[test]
    fn what_a_crash_has_left_is_put_back() {
        let computer = Simulated::left_behind();
        let (done, said) = computer.restore();
        assert!(done && said.contains("I read it back to be sure"), "{said}");
        assert!(!said.contains("Not yet"), "{said}");
        assert!(computer.is_as_found());
        assert_eq!(restores_owed(&computer.state).unwrap(), 0);
    }

    /// The file says that something is owed, and not what. Then only power helps.
    #[test]
    fn a_damaged_record() {
        let computer = Simulated::left_behind();
        for file in std::fs::read_dir(&computer.state).unwrap() {
            std::fs::write(file.unwrap().path(), "{").unwrap();
        }
        let (done, said) = computer.restore();
        assert!(!done && said.contains("wait 5 seconds"), "{said}");
        assert_eq!(restores_owed(&computer.state).unwrap(), 1);
        computer.mouse.act(Action::SwitchOff);
        computer.mouse.act(Action::SwitchOn);
        assert!(computer.restore().0);
        assert!(computer.is_as_found());
        assert_eq!(restores_owed(&computer.state).unwrap(), 0);
    }

    #[test]
    fn a_mouse_that_sleeps_until_it_is_moved() {
        let computer = Simulated::left_behind();
        computer.mouse.act(Action::Sleep);
        let later = computer.clock.now() + Duration::from_secs(30);
        computer.mouse.script(later, Action::Wake);
        let (done, said) = computer.restore();
        assert!(done, "{said}");
        assert_eq!(said.matches("Move the mouse").count(), 1, "{said}");
        assert!(computer.is_as_found());
    }

    #[test]
    fn a_mouse_that_stays_away_is_still_owed() {
        for is_connected in [true, false] {
            let mut computer = Simulated::left_behind();
            computer.is_connected = is_connected;
            computer.mouse.act(Action::Sleep);
            let start = computer.clock.now();
            let (done, said) = computer.restore();
            let took = computer.clock.now() - start;
            assert!(!done && took < PATIENCE + 3 * TRY, "{took:?} {said}");
            let help = if is_connected { "Move" } else { "Plug" };
            assert!(said.contains(&format!(". {help} the ")), "{said}");
            assert!(said.ends_with("Then run: ratonera restore"), "{said}");
            assert_eq!(restores_owed(&computer.state).unwrap(), 1);
            // Later, all of it.
            computer.is_connected = true;
            computer.mouse.act(Action::Wake);
            assert!(computer.restore().0);
            assert!(computer.is_as_found());
        }
    }

    /// The buttons must not wait for it, so it is only said.
    #[test]
    fn a_setting_that_is_not_put_back() {
        let computer = Simulated::left_behind();
        computer.mouse.fault(0x8060, 2, 0, 100, Fault::Ignored);
        computer
            .mouse
            .fault(0x8060, 1, 0, 100, Fault::Answers(vec![2]));
        let (done, said) = computer.restore();
        assert!(done && said.contains("Not put back: "), "{said}");
        assert_eq!(computer.mouse.table(), computer.mouse.stock_table());
        assert_eq!(restores_owed(&computer.state).unwrap(), 0);
    }
}
