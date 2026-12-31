//! The second actions: what each button does while one of them, or a key of the keyboard, is held. In
//! the settings it is called the shift layer, and what opens it is `Action::GShift` or `hold_key`.
use super::news::Repair;
use super::{Line, View, actions, keys, short};
use ratonera_ipc::{Fix, KeyToHold};
use ratonera_model::{Action, ButtonId, HoldKey, MouseProfile};
use std::collections::BTreeSet;

const ONLY_BUTTONS: &str = "Keys cannot be used on this desktop. Choose a mouse button.";
/// There is no room for more in the smallest window.
const MOST_OTHERS: usize = 6;

/// What is held, in words. Empty for what is not set.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Hold {
    pub key: String,
    /// One, unless somebody has written more into the settings file.
    pub button: String,
    /// Why the key does not work.
    pub problem: String,
    /// The button that asks the desktop again. Empty where that is no help.
    pub ask: String,
    /// Keys can be chosen here.
    pub takes_keys: bool,
    /// Keys that other profiles have. The desktop may keep them from this window, so they can be
    /// clicked.
    pub others: Vec<String>,
}

/// What waits for a click on a button.
#[derive(Debug, PartialEq, Default)]
pub(super) enum Placing {
    #[default]
    Nothing,
    /// The button opens the second actions from then on, and so does the next key or button that is
    /// pressed.
    Hold,
    /// The button plays the macro with this id.
    Macro(String),
}

impl View {
    /// The buttons that open them while they are held.
    fn openers(&self) -> Vec<(ButtonId, String)> {
        let Some(state) = self.mouse() else {
            return vec![];
        };
        let ids = self.drawn.buttons.iter().zip(self.buttons());
        let opens = |id| self.normal(&state.mouse, id) == Action::GShift;
        ids.filter(|(id, _)| opens(id))
            .map(|(id, b)| (id.clone(), b.name))
            .collect()
    }

    fn has_hold(&self) -> bool {
        self.own().hold_key.is_some() || !self.openers().is_empty()
    }

    pub fn second_hold(&self) -> Hold {
        let desktop = &self.state.key_to_hold;
        let own = self.own().hold_key;
        let names: Vec<String> = self.openers().into_iter().map(|(_, name)| name).collect();
        // What the desktop says is about the settings in force.
        let problem = own.filter(|_| !self.state.paused);
        let (problem, can_ask) = problem
            .and_then(|key| desktop.problem(key))
            .unwrap_or_default();
        let ask = can_ask.then(|| self.word(Repair::Fix(Fix::AskForKey)));
        Hold {
            key: own.map_or(String::new(), |key| desktop.name(key)),
            button: names.join(" or "),
            problem,
            ask: ask.unwrap_or_default().into(),
            takes_keys: *desktop != KeyToHold::NotHere,
            others: {
                let others = self.other_keys().into_iter();
                others.take(MOST_OTHERS).map(keys::name).collect()
            },
        }
    }

    fn other_keys(&self) -> BTreeSet<u16> {
        let parts = self.settings().mice.values().flat_map(|m| m.values());
        let own = self.own().hold_key;
        let all = parts.filter_map(|p: &MouseProfile| p.hold_key);
        all.filter(|key| Some(*key) != own && HoldKey::of(*key).is_some())
            .collect()
    }

    /// "Forward or F8", as in "while you hold Forward or F8". Empty if nothing opens them.
    fn held_for_second(&self) -> String {
        let Hold { key, button, .. } = self.second_hold();
        let names = [button, key].into_iter().filter(|name| !name.is_empty());
        names.collect::<Vec<_>>().join(" or ")
    }

    /// One button is held, so it takes another to do something else meanwhile.
    pub fn has_sets(&self) -> bool {
        self.buttons().iter().filter(|b| !b.fixed).count() > 1 || self.has_hold()
    }

    /// The second actions are on the page.
    pub fn is_second(&self) -> bool {
        self.is_second
    }

    /// Which of the two the page shows. It changes nothing in the mouse.
    pub fn sets(&self) -> Vec<Line> {
        let hint = match &*self.held_for_second() {
            "" => "Give each button a second action. Hold a key or a mouse button, and the others \
                   do something else."
                .into(),
            held => format!("What your buttons do while you hold {held}"),
        };
        vec![
            Line::new("Default", !self.is_second),
            Line {
                hint,
                ..Line::new("Second actions", self.is_second)
            },
        ]
    }

    /// When they are used, on their page. Empty while that is being chosen.
    pub fn when_second(&self) -> String {
        match &*self.held_for_second() {
            held if self.is_second && !self.is_choosing_hold() && !held.is_empty() => {
                format!("While you hold {held}")
            }
            _ => String::new(),
        }
    }

    /// In the order of `sets`. Without anything that opens the second one, the next key or button will.
    pub fn choose_set(&mut self, i: usize) {
        let is_second = i == 1;
        if is_second == self.is_second {
            return;
        }
        let has_opener = self.has_hold();
        // A macro that waits for its button goes along.
        let has_macro = matches!(self.placing, Placing::Macro(_));
        if has_macro && is_second && !has_opener {
            self.tell("Choose what to hold for second actions first");
            return;
        }
        self.close_panel();
        self.is_second = is_second;
        if !has_macro {
            self.placing = Placing::Nothing;
            if is_second && !has_opener {
                self.choose_hold();
            }
        }
        self.hide_toast();
    }

    /// The next key or button that is pressed opens the second actions, or one that is clicked.
    pub fn is_choosing_hold(&self) -> bool {
        self.placing == Placing::Hold
    }

    /// Another key or button is to open them.
    pub fn choose_hold(&mut self) {
        if self.is_second {
            self.close_panel();
            self.placing = Placing::Hold;
            self.presses.try_again();
            self.keyboard.forget_modifiers();
        }
    }

    /// While `is_choosing_hold`: a key went down. Returns whether it was meant for that.
    pub(super) fn choose_key(&mut self, code: u16) -> bool {
        if !self.keyboard.is_choice(code) {
            return false;
        }
        if HoldKey::of(code).is_some() {
            self.hold_key(code);
        } else {
            self.not_for_holding(code);
        }
        true
    }

    pub(super) fn not_for_holding(&mut self, code: u16) {
        if self.state.key_to_hold == KeyToHold::NotHere {
            return self.tell(ONLY_BUTTONS);
        }
        let name = keys::name(code);
        self.tell(format!(
            "{name} cannot be used for this. Press another key, such as F8."
        ));
    }

    /// This key opens them from now on, and no other one. A button that does goes on.
    fn hold_key(&mut self, code: u16) {
        if self.state.key_to_hold == KeyToHold::NotHere {
            return self.tell(ONLY_BUTTONS);
        }
        self.placing = Placing::Nothing;
        let name = keys::name(code);
        self.change_mouse(format!("{name} opens the second actions"), |own| {
            own.hold_key = Some(code);
        });
    }

    /// One of `Hold::others`.
    pub fn hold_other(&mut self, i: usize) {
        if let Some(code) = self.other_keys().into_iter().nth(i) {
            self.hold_key(code);
        }
    }

    pub fn forget_hold_key(&mut self) {
        let said = "The key no longer opens the second actions";
        self.change_mouse(said.into(), |own| own.hold_key = None);
    }

    /// The button does its own work again.
    pub fn forget_hold_button(&mut self) {
        let Some(mouse) = self.mouse().map(|m| m.mouse.clone()) else {
            return;
        };
        let old: Vec<ButtonId> = self.openers().into_iter().map(|(id, _)| id).collect();
        let said = "The button no longer opens the second actions";
        self.change_mouse(said.into(), |own| {
            own.buttons
                .retain(|b, _| !old.contains(&mouse.canonical(b)));
        });
    }

    pub fn ask_for_key(&mut self) {
        self.repair(Repair::Fix(Fix::AskForKey));
    }

    /// While `is_choosing_hold`: a button of the real mouse went down.
    pub(super) fn choose_button(&mut self, id: &ButtonId) {
        let Some(button) = self.drawn.buttons.iter().position(|b| b == id) else {
            return;
        };
        if self.openers().iter().any(|(opener, _)| opener == id) {
            self.placing = Placing::Nothing;
        } else if self.fixed(button).is_none() {
            self.hold_for_second(button);
        }
    }

    /// This button opens them from now on, and no other one. A key that does goes on.
    pub(super) fn hold_for_second(&mut self, button: usize) {
        self.placing = Placing::Nothing;
        let Some(mouse) = self.mouse().map(|m| m.mouse.clone()) else {
            return;
        };
        let new = self.drawn.buttons[button].clone();
        let name = self.buttons().swap_remove(button).name;
        let old: Vec<ButtonId> = self.openers().into_iter().map(|(id, _)| id).collect();
        self.change_mouse(format!("{name} opens the second actions"), |own| {
            let set = &mut own.buttons;
            set.retain(|b, _| !old.contains(&mouse.canonical(b)) && mouse.canonical(b) != new);
            set.insert(new, Action::GShift);
        });
    }

    /// While something else waits for a click on a button: what.
    pub(super) fn about_placing(&self) -> Option<String> {
        let Placing::Macro(id) = &self.placing else {
            return None;
        };
        let name = actions::describe(&Action::Macro { id: id.clone() }, self.settings());
        Some(format!("Click a button for {}", short(&name)))
    }

    pub fn is_placing(&self) -> bool {
        self.placing != Placing::Nothing
    }

    pub fn stop_placing(&mut self) {
        self.placing = Placing::Nothing;
        self.leave_lost_set();
    }

    /// Nothing opens the second actions any more: another profile is in use, or the button that did
    /// got something else to do.
    pub(super) fn leave_lost_set(&mut self) {
        self.is_second &= self.is_choosing_hold() || self.has_hold();
    }
}
