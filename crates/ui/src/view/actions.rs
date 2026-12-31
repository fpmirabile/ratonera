//! What a button can do, in the words of someone who wants it done.
use super::keys::{self, ALT, CTRL, SHIFT};
use super::profile_name;
use ratonera_model::{Action, BTN_EXTRA, Lifetime, MOUSE_BUTTONS, Mouse, MouseButton, Settings};

/// In the order of the panel, which is that of `all`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Mouse,
    Editing,
    Sound,
    Windows,
    Speed,
    Macros,
}

impl Group {
    pub const ALL: [Group; 6] = [
        Group::Mouse,
        Group::Editing,
        Group::Sound,
        Group::Windows,
        Group::Speed,
        Group::Macros,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Group::Mouse => "Mouse",
            Group::Editing => "Copy and paste",
            Group::Sound => "Sound and media",
            Group::Windows => "Windows and tabs",
            Group::Speed => "DPI and profiles",
            Group::Macros => "Macros",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Ready {
    pub name: String,
    pub action: Action,
    pub group: Group,
    /// Other words people search for.
    also: &'static str,
}

impl Ready {
    /// Shown smaller, beside the name.
    pub fn hint(&self) -> String {
        hint(&self.action)
    }

    pub fn tip(&self) -> &'static str {
        tip(&self.action)
    }
}

fn hint(action: &Action) -> String {
    match action {
        Action::Key { key, modifiers } if !modifiers.is_empty() => {
            keys::combination(modifiers, *key)
        }
        Action::DpiShift => "Lower DPI while held".into(),
        Action::GShift => "While held".into(),
        _ => String::new(),
    }
}

/// For whoever stops at it, because the name does not say it.
pub fn tip(action: &Action) -> &'static str {
    match action {
        Action::Mouse {
            button: MouseButton::Middle,
        } => "Pastes selection, opens links in a new tab",
        _ => "",
    }
}

fn key(modifiers: &[u16], key: u16) -> Action {
    Action::Key {
        key,
        modifiers: modifiers.to_vec(),
    }
}

fn mouse(button: MouseButton) -> Action {
    Action::Mouse { button }
}

/// Everything there is, in the order in which it is shown.
fn all() -> Vec<Ready> {
    use Group::*;
    let r = |group, name: &str, action, also| Ready {
        name: name.into(),
        action,
        group,
        also,
    };
    vec![
        r(Mouse, "Left click", mouse(MouseButton::Left), ""),
        r(Mouse, "Right click", mouse(MouseButton::Right), "menu"),
        r(Mouse, "Middle click", mouse(MouseButton::Middle), "wheel"),
        r(
            Mouse,
            "Drag to scroll",
            Action::MoveToScroll,
            "autoscroll auto-scroll windows wheel drag",
        ),
        r(Mouse, "Back", mouse(MouseButton::Back), "browser mouse 4"),
        r(
            Mouse,
            "Forward",
            mouse(MouseButton::Forward),
            "browser mouse 5",
        ),
        r(Mouse, "Scroll up", mouse(MouseButton::ScrollUp), "wheel"),
        r(
            Mouse,
            "Scroll down",
            mouse(MouseButton::ScrollDown),
            "wheel",
        ),
        r(
            Mouse,
            "Scroll left",
            mouse(MouseButton::ScrollLeft),
            "wheel tilt",
        ),
        r(
            Mouse,
            "Scroll right",
            mouse(MouseButton::ScrollRight),
            "wheel tilt",
        ),
        r(Mouse, "Disabled", Action::Disabled, "off nothing none"),
        r(Editing, "Copy", key(&[CTRL], 46), "clipboard"),
        r(Editing, "Paste", key(&[CTRL], 47), "clipboard insert"),
        r(Editing, "Cut", key(&[CTRL], 45), "clipboard"),
        r(Editing, "Undo", key(&[CTRL], 44), "revert"),
        r(Editing, "Redo", key(&[CTRL, SHIFT], 44), "repeat"),
        r(Editing, "Select all", key(&[CTRL], 30), ""),
        r(Editing, "Save", key(&[CTRL], 31), "file"),
        r(Editing, "Find", key(&[CTRL], 33), "search"),
        r(Editing, "Enter", key(&[], 28), "return key"),
        r(Editing, "Escape", key(&[], keys::ESC), "esc key cancel"),
        r(Editing, "Delete", key(&[], 111), "del key remove"),
        r(
            Sound,
            "Play or pause",
            key(&[], 164),
            "music video media stop",
        ),
        r(Sound, "Next track", key(&[], 163), "music media song skip"),
        r(Sound, "Previous track", key(&[], 165), "music media song"),
        r(Sound, "Volume up", key(&[], 115), "louder sound media"),
        r(Sound, "Volume down", key(&[], 114), "quieter sound media"),
        r(Sound, "Mute sound", key(&[], 113), "volume silence media"),
        // F20 and not `KEY_MICMUTE`, which X11 cannot carry: its codes end at 255, which is 247
        // here. Desktops read F20 as this. Source: xkeyboard-config, `symbols/inet`, "evdev".
        r(
            Sound,
            "Mute microphone",
            key(&[], 190),
            "mic talk call silence",
        ),
        r(
            Windows,
            "Switch window",
            key(&[ALT], 15),
            "tab program task",
        ),
        r(Windows, "Next tab", key(&[CTRL], 109), "browser"),
        r(Windows, "Previous tab", key(&[CTRL], 104), "browser"),
        r(Windows, "Close tab", key(&[CTRL], 17), "browser"),
        r(Windows, "Zoom in", key(&[CTRL], 13), "bigger"),
        r(Windows, "Zoom out", key(&[CTRL], 12), "smaller"),
        r(
            Speed,
            "Precision mode",
            Action::DpiShift,
            "slow pointer speed sniper dpi aim shift",
        ),
        r(Speed, "DPI up", Action::DpiUp, "pointer speed faster"),
        r(Speed, "DPI down", Action::DpiDown, "pointer speed slower"),
        r(Speed, "Next DPI", Action::DpiCycle, "pointer speed step"),
        r(Speed, "Next profile", Action::NextProfile, "game switch"),
        r(
            Speed,
            "Second actions",
            Action::GShift,
            "g-shift gshift shift layer other",
        ),
    ]
}

/// The likely choices for a button, best first; there are more than are shown, because some do not
/// apply to every mouse.
fn likely(stock: &Action) -> &'static [&'static str] {
    match stock {
        Action::Mouse {
            button: MouseButton::Middle,
        } => &[
            "Drag to scroll",
            "Copy",
            "Paste",
            "Close tab",
            "Mute microphone",
            "Play or pause",
        ],
        Action::Mouse {
            button: MouseButton::ScrollLeft,
        } => &[
            "Volume down",
            "Previous tab",
            "Previous track",
            "Zoom out",
            "Undo",
        ],
        Action::Mouse {
            button: MouseButton::ScrollRight,
        } => &["Volume up", "Next tab", "Next track", "Zoom in", "Redo"],
        Action::DpiUp | Action::DpiDown | Action::DpiCycle | Action::NextProfile => &[
            "Volume up",
            "Volume down",
            "Play or pause",
            "Mute microphone",
            "Copy",
            "Paste",
        ],
        // Under the thumb or a finger: what one does all day.
        _ => &[
            "Copy",
            "Paste",
            "Undo",
            "Play or pause",
            "Precision mode",
            "Mute microphone",
            "Switch window",
        ],
    }
}

/// How many of them the panel begins with.
pub const LIKELY: usize = 5;

/// What a button is offered.
pub struct Offer<'a> {
    pub mouse: &'a Mouse,
    pub settings: &'a Settings,
    /// What the button does if nothing is chosen, which is no choice.
    pub without: &'a Action,
    /// As in `View::dpi`.
    pub has_dpi: bool,
    /// For the second actions, which cannot open themselves.
    pub is_second: bool,
}

impl Offer<'_> {
    /// Leaves out what would do nothing.
    fn can(&self, r: &Ready) -> bool {
        let is_possible = match &r.action {
            Action::Key { key, .. } => self.mouse.can_send(*key),
            Action::NextProfile => self.settings.profiles.len() > 1,
            Action::GShift => !self.is_second,
            action => !action.changes_dpi() || self.has_dpi,
        };
        is_possible && r.action != *self.without
    }

    /// With the person's own macros and profiles.
    pub fn all(&self) -> Vec<Ready> {
        let profiles = self.settings.profiles.iter();
        let profiles = profiles.filter(|_| self.settings.profiles.len() > 1);
        let profiles = profiles.map(|p| Ready {
            name: format!("Profile {}", p.name),
            action: Action::SelectProfile { id: p.id.clone() },
            group: Group::Speed,
            also: "game switch",
        });
        let macros = self.settings.macros.iter().map(|m| Ready {
            name: m.name.clone(),
            action: Action::Macro { id: m.id.clone() },
            group: Group::Macros,
            also: "macro recorded",
        });
        let all = all().into_iter().chain(profiles).chain(macros);
        all.filter(|r| self.can(r)).collect()
    }

    pub fn likely(&self, stock: &Action) -> Vec<Ready> {
        let all = self.all();
        let names = likely(stock).iter();
        let ready = names.filter_map(|name| all.iter().find(|r| r.name == *name));
        ready.cloned().collect()
    }

    /// Macros are found by their name, and all of them as "macro".
    pub fn search(&self, text: &str) -> Vec<Ready> {
        let text = text.trim().to_lowercase();
        let fits = |r: &Ready| r.name.to_lowercase().contains(&text) || r.also.contains(&text);
        let mut found: Vec<Ready> = self.all().into_iter().filter(fits).collect();
        // Stable: names that start with the text first, the rest as listed.
        found.sort_by_key(|r| !r.name.to_lowercase().starts_with(&text));
        found
    }
}

/// A DPI that is stored in the mouse cannot be part of a profile.
pub fn has_dpi(mouse: &Mouse) -> bool {
    let dpi = mouse.capabilities.dpi.as_ref();
    dpi.is_some_and(|s| s.lifetime == Lifetime::Temporary)
}

/// In the form of the list. A mouse without a device file has the codes of its buttons as keys.
pub fn as_listed(action: Action) -> Action {
    use MouseButton::*;
    let Action::Key { key, modifiers } = &action else {
        return action;
    };
    let buttons = [Left, Right, Middle, Back, Forward];
    let button = buttons.into_iter().find(|b| b.code() == Some(*key));
    match button.filter(|_| modifiers.is_empty()) {
        Some(button) => Action::Mouse { button },
        None => action,
    }
}

/// What a button does now, in the same words as the choices, and what is said under them.
pub fn describe(action: &Action, settings: &Settings) -> String {
    if let Some(ready) = all().into_iter().find(|r| r.action == *action) {
        return ready.name;
    }
    match action {
        Action::Key { key, modifiers } if modifiers.is_empty() && MOUSE_BUTTONS.contains(key) => {
            button_name(*key)
        }
        Action::Key { key, modifiers } => keys::combination(modifiers, *key),
        Action::Macro { id } => {
            let found = settings.macros.iter().find(|m| m.id == *id);
            found.map_or("Macro".into(), |m| m.name.clone())
        }
        Action::SelectProfile { id } => format!("Profile {}", profile_name(settings, id)),
        Action::Launch { program, .. } => {
            let name = program.rsplit('/').next().unwrap_or(program);
            format!("Open {name}")
        }
        // The rest is in the list; `Default` is resolved before.
        _ => "Disabled".into(),
    }
}

/// Of what a button does now. The name of it says the rest.
pub fn about(action: &Action) -> String {
    match action {
        Action::Macro { .. } => "Macro".into(),
        action => hint(action),
    }
}

/// The name of its button says it better: only the number of a button, and the wheel, which nobody
/// calls the middle.
pub fn is_named_by_button(action: &Action) -> bool {
    let after = |key: &u16| *key > BTN_EXTRA && MOUSE_BUTTONS.contains(key);
    match action {
        Action::Key { key, modifiers } => modifiers.is_empty() && after(key),
        action => *action == mouse(MouseButton::Middle),
    }
}

/// For a mouse without a device file: the number that is on most boxes, "6-button mouse".
pub fn button_name(code: u16) -> String {
    match code {
        0x110 => "Left click".into(),
        0x111 => "Right click".into(),
        0x112 => "Wheel click".into(),
        0x113 => "Back".into(),
        0x114 => "Forward".into(),
        _ => match code.checked_sub(*MOUSE_BUTTONS.start()) {
            Some(after) => format!("Button {}", after + 1),
            // Only if somebody has written it by hand.
            None => "Another button".into(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_likely_action_exists_and_names_are_unique() {
        let all = all();
        for (i, r) in all.iter().enumerate() {
            assert!(all[..i].iter().all(|o| o.name != r.name), "{}", r.name);
            assert!(all[..i].iter().all(|o| o.action != r.action), "{}", r.name);
        }
        for stock in [
            mouse(MouseButton::Middle),
            mouse(MouseButton::ScrollLeft),
            mouse(MouseButton::ScrollRight),
            Action::DpiUp,
            Action::Disabled,
        ] {
            for name in likely(&stock) {
                assert!(all.iter().any(|r| r.name == *name), "{name}");
            }
        }
    }
}
