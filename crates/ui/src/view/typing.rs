//! What a person types in a field. It counts when they press Enter, or do anything else: `App` calls
//! `View::go_on` before every click, because most of them do not take the keyboard from the field.
use super::{Number, Place, View, shorter};
use ratonera_model::ipc::MouseKey;

/// What a field is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    /// Of the pointer, on the page of a mouse or a touchpad.
    Speed,
    /// Of a touchpad.
    ScrollSpeed,
    /// Of the one at this place.
    ProfileName(usize),
    MacroName,
    /// Of the mouse that is described, and of its chosen button.
    MouseName,
    ButtonName,
    /// For the file that is shared.
    Folder,
    /// Of the file with all settings.
    Path,
    Color,
    Number(Number),
}

/// What the text of a field belongs to: the page, the mouse, its macro or profile, and the part of
/// that.
pub(super) type Owner = (Place, Option<MouseKey>, Option<String>, Option<usize>);

pub(super) struct Typing {
    field: Field,
    of: Owner,
    text: String,
}

impl View {
    pub(super) fn owner(&self, field: Field) -> Owner {
        let of_macro = || self.shown_macro().map(|m| m.id.clone());
        let (id, part) = match field {
            Field::Color => (Some(self.profile_id().to_string()), self.lamp()),
            // The speed of the desktop is the same in all of them.
            Field::Speed => (
                self.has_dpi_ruler().then(|| self.profile_id().to_string()),
                None,
            ),
            Field::Number(Number::Precision) => (Some(self.profile_id().to_string()), None),
            Field::ProfileName(i) => {
                let profile = self.settings().profiles.get(i);
                (profile.map(|p| p.id.to_string()), Some(i))
            }
            Field::Number(Number::Wait | Number::Held) => (of_macro(), self.macros_page.step()),
            Field::MouseName | Field::Folder | Field::Path | Field::ScrollSpeed => (None, None),
            Field::ButtonName => (None, self.describing().and_then(|d| d.chosen)),
            Field::MacroName | Field::Number(_) => (of_macro(), None),
        };
        (self.place, self.shown, id, part)
    }

    /// The whole text of the field, after each letter.
    pub fn typing(&mut self, field: Field, text: &str) {
        self.is_chosen = true;
        let same = self.typing.take().filter(|t| t.field == field);
        self.typing = Some(Typing {
            field,
            of: same.map_or_else(|| self.owner(field), |t| t.of),
            text: text.into(),
        });
    }

    pub fn is_typing(&self) -> bool {
        self.typing.is_some()
    }

    /// The person does something else now. What they have typed counts first, and a question is
    /// answered with no.
    pub fn go_on(&mut self) {
        self.asked = None;
        self.is_chosen = true;
        self.typed();
    }

    /// The window closes: what is typed or in a hand counts as it is. A recording is not finished,
    /// so nothing of it does.
    pub fn finish(&mut self) {
        self.typed();
        if let Some(place) = self.in_hand.as_ref().and_then(|held| held.place) {
            self.let_go(place, true);
        }
        if let Some((slide, place)) = self.sliding {
            self.slide_to(slide, place);
        }
        self.stop_listening();
    }

    /// The text counts now.
    pub fn typed(&mut self) {
        let Some(Typing { field, of, text }) = self.typing.take() else {
            return;
        };
        if self.owner(field) != of {
            let why = "Not saved: the page has changed meanwhile.";
            return self.explain(why.into());
        }
        match field {
            Field::Speed => self.type_speed(&text),
            Field::ScrollSpeed => self.type_scroll_speed(&text),
            Field::ProfileName(i) => self.rename_profile(i, &text),
            Field::MacroName => self.rename_macro(&text),
            Field::MouseName => self.name_mouse(&text),
            Field::ButtonName => self.name_button(&text),
            Field::Folder => self.choose_folder(&text),
            Field::Path => self.type_path(&text),
            Field::Color => self.type_color(&text),
            Field::Number(which) => self.type_number(which, &text),
        }
    }

    /// After news. What is typed is not for the thing that has taken the place of the other one, so
    /// the field shows its own text again and loses the keyboard.
    pub(super) fn leave_lost_field(&mut self) {
        let is_lost = |t: &Typing| self.owner(t.field) != t.of;
        if self.typing.as_ref().is_some_and(is_lost) {
            self.typed();
            self.has_lost_field = true;
        }
    }

    /// Once for each time.
    pub(crate) fn take_lost_field(&mut self) -> bool {
        std::mem::take(&mut self.has_lost_field)
    }

    pub fn forget_typed(&mut self) {
        self.typing = None;
    }

    pub(super) fn do_not_use(&mut self, text: &str, why: &str) {
        // Enough to know it again.
        let text = shorter(text.trim(), 14);
        self.explain(format!("\"{text}\" is not valid. {why}"));
    }

    /// What cannot be read changes nothing, and says so.
    pub fn type_number(&mut self, which: Number, text: &str) {
        self.words.stop_explaining();
        let Some(now) = self.number(which).filter(|_| !text.trim().is_empty()) else {
            return;
        };
        match read(which, text) {
            Some(n) if n == now => {}
            Some(n) => match which {
                Number::Precision => self.set_precision(u16::try_from(n).unwrap_or(u16::MAX)),
                _ => self.set_macro_number(which, n),
            },
            None => {
                let why = match which {
                    Number::Times => "Enter a whole number, such as 3.",
                    Number::Precision => "Enter a number such as 400.",
                    _ => "Enter a time such as 250 ms or 1.5 s.",
                };
                self.do_not_use(text, why);
            }
        }
    }
}

/// Times come out in milliseconds. Without a unit, a point or a comma says that they are seconds:
/// the page writes long ones as "1.2 s", and nobody types a part of a millisecond. "1,000" is a
/// thousand for some and one for others, and both mean the same time.
fn read(which: Number, text: &str) -> Option<u32> {
    let text = text.trim().to_lowercase();
    let end = text.find(|c: char| !matches!(c, '0'..='9' | '.' | ','));
    let (number, unit) = text.split_at(end.unwrap_or(text.len()));
    let of_time = !matches!(which, Number::Times | Number::Precision);
    let unit = match unit.trim() {
        "" if of_time && number.contains(['.', ',']) => "s",
        unit => unit,
    };
    // "250." is not finished, or a sentence ends there.
    if number.ends_with(['.', ',']) {
        return None;
    }
    match unit {
        "s" if of_time => {
            let seconds: f64 = number.replace(',', ".").parse().ok()?;
            // A cast stops at the largest number there is.
            Some((seconds * 1000.).round() as u32)
        }
        "ms" if of_time => number.parse().ok(),
        "dpi" if which == Number::Precision => number.parse().ok(),
        "" => number.parse().ok(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_is_what_is_written_or_nothing() {
        for (which, text, n) in [
            (Number::Wait, "250", Some(250)),
            (Number::Held, "250ms", Some(250)),
            (Number::Pause, "1.5 s", Some(1500)),
            (Number::Pause, ",5s", Some(500)),
            (Number::Wait, "99999999999 s", Some(u32::MAX)),
            (Number::Wait, "1.5", Some(1500)),
            (Number::Wait, "0,25", Some(250)),
            (Number::Wait, "1,000", Some(1000)),
            (Number::Wait, "1.000", Some(1000)),
            (Number::Wait, "250.", None),
            (Number::Wait, "1.5 ms", None),
            (Number::Wait, "1,000 ms", None),
            (Number::Wait, "1..5 s", None),
            (Number::Wait, "s", None),
            (Number::Wait, "-1", None),
            (Number::Wait, "ein", None),
            (Number::Wait, "٣", None),
            (Number::Times, "3", Some(3)),
            (Number::Times, "3 s", None),
            (Number::Times, "1.5", None),
            (Number::Precision, "800 DPI", Some(800)),
            (Number::Precision, "1,000 DPI", None),
        ] {
            assert_eq!(read(which, text), n, "{text}");
        }
    }
}
