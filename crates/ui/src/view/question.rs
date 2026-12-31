//! What no click in the same place can bring back is asked once before it is done. Anything else that
//! the person does meanwhile means no.
use super::{Panel, Place, Tab, View};
use ratonera_model::DESKTOP;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Question {
    ResetProfile,
    RemoveProfile,
    DeleteMacro,
    ResetMouse,
    ResetTouchpad,
    RemoveLayout,
    ResetAllMice,
}

impl View {
    /// What it is about; `of` is the place of the profile. `None`: there is nothing to ask here.
    fn thing_of(&self, question: Question, of: usize) -> Option<String> {
        match question {
            Question::ResetProfile | Question::RemoveProfile => {
                let id = &self.settings().profiles.get(of)?.id;
                let can = match question {
                    Question::ResetProfile => !self.follows(id),
                    _ => *id != DESKTOP,
                };
                (self.place == Place::Profiles && can).then(|| id.to_string())
            }
            Question::DeleteMacro => {
                let is_here = self.place == Place::Mouse && self.tab == Tab::Macros;
                let shown = self.shown_macro().filter(|_| is_here);
                shown.map(|m| m.id.clone())
            }
            Question::ResetMouse => self.can_reset_mouse().then(|| self.model()),
            Question::RemoveLayout => self.has_layout().then(|| self.model()),
            Question::ResetTouchpad => self.can_reset_touchpad().then(|| self.title()),
            Question::ResetAllMice => {
                let is_here = self.place == Place::Settings && self.can_put_all_back();
                is_here.then(String::new)
            }
        }
    }

    pub fn ask(&mut self, question: Question, of: usize) {
        if question == Question::DeleteMacro && matches!(self.panel, Panel::Macro(..)) {
            self.close_panel();
        }
        self.asked = self.thing_of(question, of).map(|thing| (question, thing));
    }

    /// With the place of the profile, if it is about one. Not when it is about another thing by now.
    pub fn asks(&self) -> Option<(Question, usize)> {
        let (question, thing) = self.asked.as_ref()?;
        let mut profiles = self.settings().profiles.iter();
        let of = profiles.position(|p| p.id.as_str() == thing).unwrap_or(0);
        (self.thing_of(*question, of).as_ref() == Some(thing)).then_some((*question, of))
    }
}
