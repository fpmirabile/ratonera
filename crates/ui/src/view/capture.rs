//! Keys that are meant for a button or a macro and not for the window.
use super::recorder::{Combination, Recording};
use super::{Finds, Keys, Mode, Panel, View, keys};
use ratonera_model::{Action, ButtonEvent};

/// What is known of the keyboard while the window has it.
#[derive(Default)]
pub(super) struct Keyboard {
    /// The window has it.
    is_here: bool,
    /// It is in a field for text, which needs most keys for itself.
    is_in_field: bool,
    /// Keys that went down while listening; their release is not for the window either.
    swallowed: Vec<u16>,
    /// Ctrl and the like that went down while the key to hold is chosen, and whether that was all.
    modifiers: Vec<u16>,
    is_alone: bool,
}

impl Keyboard {
    pub(super) fn is_here(&self) -> bool {
        self.is_here
    }

    /// A recording may have had their release, or nobody.
    pub(super) fn forget_modifiers(&mut self) {
        self.modifiers.clear();
        self.is_alone = false;
    }

    /// This key went down while the one to hold is chosen. Returns whether it is meant for that: no
    /// field needs it, and it is no part of a shortcut.
    pub(super) fn is_choice(&mut self, code: u16) -> bool {
        // It may be the first one of Ctrl + Z.
        if keys::is_modifier(code) {
            if !self.modifiers.contains(&code) {
                self.is_alone = self.modifiers.is_empty() && !self.is_in_field;
                self.modifiers.push(code);
            }
            return false;
        }
        self.is_alone = false;
        let is_for_field = self.is_in_field && !keys::is_f(code);
        if keys::moves_in_window(code) || is_for_field || !self.modifiers.is_empty() {
            return false;
        }
        self.swallowed.push(code);
        true
    }
}

impl View {
    pub fn press_key(&mut self) {
        self.start_listening(Mode::PressKey(Combination::default()));
    }

    pub fn record(&mut self) {
        self.presses.try_again();
        self.start_listening(Mode::Record(Recording::default()));
    }

    fn start_listening(&mut self, mode: Mode) {
        let can_listen = match &self.panel {
            Panel::Assign(button, _) => self.fixed(*button).is_none(),
            Panel::Macro(keys, _) => *keys == Keys::New || self.shown_macro().is_some(),
            _ => false,
        };
        if !can_listen {
            return;
        }
        // The panel says what it waits for, and nothing else counts meanwhile.
        self.words.stop_explaining();
        self.hide_toast();
        if let Some(now) = self.mode_mut() {
            *now = mode;
        }
    }

    pub(super) fn mode(&self) -> Option<&Mode> {
        match &self.panel {
            Panel::Assign(_, mode) | Panel::Macro(_, mode) => Some(mode),
            _ => None,
        }
    }

    fn mode_mut(&mut self) -> Option<&mut Mode> {
        match &mut self.panel {
            Panel::Assign(_, mode) | Panel::Macro(_, mode) => Some(mode),
            _ => None,
        }
    }

    pub(super) fn is_recording(&self) -> bool {
        matches!(self.mode(), Some(Mode::Record(_)))
    }

    /// The next keys and buttons are meant for a button or a macro.
    pub(super) fn is_listening(&self) -> bool {
        matches!(self.mode(), Some(Mode::PressKey(_) | Mode::Record(_)))
    }

    /// The buttons of the mouse are recorded too. On one that is only looked at nobody can hold
    /// them back.
    pub fn records_buttons(&self) -> bool {
        self.presses.is_listening()
    }

    /// Back to the list without a change.
    pub fn stop_listening(&mut self) {
        if self.is_listening()
            && let Some(mode) = self.mode_mut()
        {
            *mode = Mode::Choose;
            self.hide_toast();
            // There is no list for these.
            if let Panel::Macro(Keys::New | Keys::Again, _) = self.panel {
                self.panel = Panel::Closed;
            }
        }
    }

    /// The position of the key on the keyboard, as a Linux code. Returns whether it was meant for
    /// the recording and not for the window.
    pub fn key(&mut self, code: u16, down: bool, now_ms: u64) -> bool {
        let ours = match self.mode() {
            Some(Mode::PressKey(c)) => down || c.holds(code),
            Some(Mode::Record(r)) => down || r.holds(code),
            _ if down && self.is_choosing_hold() => return self.choose_key(code),
            _ => return self.release(code, down),
        };
        if !ours {
            // The key that started the listening goes up.
            return false;
        }
        let swallowed = &mut self.keyboard.swallowed;
        if down && !swallowed.contains(&code) {
            swallowed.push(code);
        } else if !down {
            swallowed.retain(|c| *c != code);
        }
        self.capture(code, down, now_ms);
        true
    }

    fn capture(&mut self, code: u16, down: bool, now_ms: u64) {
        if !self.can_send(code) {
            self.tell(format!("{} cannot be assigned", keys::name(code)));
            return;
        }
        match self.mode_mut() {
            Some(Mode::PressKey(combination)) => {
                let done = combination.key(code, down);
                let is_macro = matches!(self.panel, Panel::Macro(..));
                match done {
                    Some(Action::Key { key, modifiers }) if is_macro => {
                        self.stop_listening();
                        self.add_key(key, &modifiers);
                    }
                    Some(action) => self.assign(Some(action), None),
                    None => {}
                }
            }
            Some(Mode::Record(recording)) => {
                let goes_on = recording.key(code, down, now_ms);
                if !goes_on {
                    self.stop_recording(false);
                }
            }
            _ => {}
        }
    }

    pub(super) fn can_send(&self, code: u16) -> bool {
        self.mouse().is_some_and(|m| m.mouse.can_send(code))
    }

    /// A button of the real mouse, which belongs to the recording, or is looked for.
    pub(super) fn heard(&mut self, event: &ButtonEvent, now_ms: u64) {
        if self.describing().is_some() {
            return self.heard_while_describing(event.clone());
        }
        if self.is_choosing_hold() {
            if event.down {
                self.choose_button(&event.button);
            }
            return;
        }
        let Some(mouse) = self.mouse().filter(|_| self.is_recording()) else {
            return;
        };
        let code = match mouse.mouse.stock(&event.button) {
            Action::Mouse { button } => button.code(),
            Action::Key { key, .. } => Some(key),
            _ => None,
        };
        if let Some(code) = code {
            self.capture(code, event.down, now_ms);
        }
    }

    fn release(&mut self, code: u16, down: bool) -> bool {
        let keyboard = &mut self.keyboard;
        let ours = keyboard.swallowed.contains(&code);
        if !down {
            let was_modifier = keyboard.modifiers.contains(&code);
            keyboard.modifiers.retain(|c| *c != code);
            keyboard.swallowed.retain(|c| *c != code);
            // Alone it was no part of a shortcut.
            let is_alone = was_modifier && std::mem::take(&mut keyboard.is_alone);
            if is_alone && self.is_choosing_hold() {
                self.not_for_holding(code);
            }
        }
        ours
    }

    pub fn set_in_field(&mut self, is: bool) {
        self.keyboard.is_in_field = is;
    }

    /// Whether the window has the keyboard. Without it, releases will not arrive.
    pub fn set_keyboard(&mut self, has: bool) {
        self.keyboard.is_here = has;
        if has {
            self.ask_for_programs();
            return self.look_at_desktop();
        }
        self.keyboard.swallowed.clear();
        self.keyboard.forget_modifiers();
        // It begins with the left button again.
        if let Some(describing) = self.describing_mut()
            && describing.finds == Finds::Others
        {
            describing.finds = Finds::Left;
        }
        match self.mode() {
            Some(Mode::Record(recording)) if !recording.is_empty() => {
                self.stop_recording(false);
                self.tell("Recording stopped: the window lost focus");
            }
            Some(Mode::PressKey(_) | Mode::Record(_)) => {
                self.stop_listening();
                self.tell("Stopped: the window lost focus");
            }
            _ => {}
        }
    }

    pub fn records_esc(&self) -> bool {
        matches!(self.mode(), Some(Mode::Record(r)) if r.holds(keys::ESC))
    }

    /// `with_esc`: by holding it, so it is not part of what was recorded.
    pub fn stop_recording(&mut self, with_esc: bool) {
        let Some(Mode::Record(recording)) = self.mode_mut() else {
            return;
        };
        let mut recording = std::mem::take(recording);
        if with_esc {
            recording.forget_held(keys::ESC);
        }
        let steps = recording.finish();
        if steps.is_empty() {
            self.stop_listening();
            self.tell("No keys recorded");
            return;
        }
        if let Panel::Macro(keys, _) = self.panel {
            return self.recorded(keys, steps);
        }
        let new = self.new_macro(steps);
        self.assign(Some(Action::Macro { id: new.id.clone() }), Some(new));
    }
}
