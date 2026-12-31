//! Names for Linux key codes, as printed on a US keyboard.
//! Source of the codes: `linux/input-event-codes.h`.
use ratonera_model::MOUSE_BUTTONS;

pub const ESC: u16 = 1;
pub const CTRL: u16 = 29;
pub const SHIFT: u16 = 42;
pub const ALT: u16 = 56;

/// In the order in which people write a combination.
const MODIFIERS: [(u16, &str); 8] = [
    (CTRL, "Ctrl"),
    (97, "Right Ctrl"),
    (125, "Meta"),
    (126, "Right Meta"),
    (ALT, "Alt"),
    (100, "AltGr"),
    (SHIFT, "Shift"),
    (54, "Right Shift"),
];

pub fn is_modifier(code: u16) -> bool {
    MODIFIERS.iter().any(|(c, _)| *c == code)
}

/// Goes through the window without a pointer: Esc, Tab, Enter, Space, the Enter of the keypad, and the
/// arrows, which change the DPI too.
pub fn moves_in_window(code: u16) -> bool {
    [ESC, 15, 28, 57, 96, 103, 105, 106, 108].contains(&code)
}

/// F1 to F12. No text field has a use for them.
pub fn is_f(code: u16) -> bool {
    matches!(code, 59..=68 | 87 | 88)
}

pub fn combination(modifiers: &[u16], key: u16) -> String {
    let mut parts: Vec<String> = MODIFIERS
        .iter()
        .filter(|(code, _)| modifiers.contains(code))
        .map(|(_, name)| (*name).to_owned())
        .collect();
    parts.push(name(key));
    parts.join(" + ")
}

pub fn name(code: u16) -> String {
    let row = |first: u16, keys: &str| {
        let at = usize::from(code.checked_sub(first)?);
        keys.chars().nth(at).map(String::from)
    };
    if let Some((_, name)) = MODIFIERS.iter().find(|(c, _)| *c == code) {
        return (*name).to_owned();
    }
    let letter = row(2, "1234567890-=")
        .or_else(|| row(16, "QWERTYUIOP[]"))
        .or_else(|| row(30, "ASDFGHJKL;'`"))
        .or_else(|| row(43, "\\ZXCVBNM,./"));
    if let Some(letter) = letter {
        return letter;
    }
    let named = match code {
        ESC => "Esc",
        14 => "Backspace",
        15 => "Tab",
        28 => "Enter",
        55 => "Keypad *",
        57 => "Space",
        58 => "Caps Lock",
        59..=68 => return format!("F{}", code - 58),
        69 => "Num Lock",
        70 => "Scroll Lock",
        71..=73 => return format!("Keypad {}", code - 64),
        74 => "Keypad -",
        75..=77 => return format!("Keypad {}", code - 71),
        78 => "Keypad +",
        79..=81 => return format!("Keypad {}", code - 78),
        82 => "Keypad 0",
        83 => "Keypad .",
        86 => "<",
        87 | 88 => return format!("F{}", code - 76),
        96 => "Keypad Enter",
        98 => "Keypad /",
        102 => "Home",
        103 => "Up",
        104 => "Page Up",
        105 => "Left",
        106 => "Right",
        107 => "End",
        108 => "Down",
        109 => "Page Down",
        110 => "Insert",
        111 => "Delete",
        113 => "Mute sound",
        114 => "Volume down",
        115 => "Volume up",
        119 => "Pause",
        127 => "Menu",
        163 => "Next track",
        164 => "Play or pause",
        165 => "Previous track",
        183..=194 => return format!("F{}", code - 170),
        code if MOUSE_BUTTONS.contains(&code) => return super::actions::button_name(code),
        _ => return format!("Key {code}"),
    };
    named.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The terminal takes its names from there.
    #[test]
    fn keys_to_hold_have_one_name() {
        for key in ratonera_model::HOLD_KEYS {
            assert_eq!(name(key.code), key.name);
            assert!(!is_modifier(key.code) && !moves_in_window(key.code));
        }
    }

    #[test]
    fn names() {
        for (code, expected) in [
            (2, "1"),
            (11, "0"),
            (16, "Q"),
            (30, "A"),
            (43, "\\"),
            (44, "Z"),
            (53, "/"),
            (59, "F1"),
            (68, "F10"),
            (88, "F12"),
            (71, "Keypad 7"),
            (77, "Keypad 6"),
            (79, "Keypad 1"),
            (183, "F13"),
            (240, "Key 240"),
        ] {
            assert_eq!(name(code), expected);
        }
        assert_eq!(combination(&[SHIFT, CTRL], 46), "Ctrl + Shift + C");
    }
}
