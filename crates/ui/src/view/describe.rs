//! "Set up buttons", for a mouse that nobody has described: its buttons appear on the drawing as
//! they are pressed, and get names and places. Nothing of it is saved before "Done", so whoever
//! leaves in the middle leaves nothing behind. The steps are in the root documentation of `ratonera_ipc`, "Adding a mouse".
use super::drawing::Drawing;
use super::{Button, Line, Panel, Place, Tab, Thing, View, buttons, short};
use ratonera_ipc::{DescribedBy, Link, MouseState};
use ratonera_model::device::{self, ButtonSpec};
use ratonera_model::ipc::MouseKey;
use ratonera_model::{BTN_LEFT, ButtonEvent, ButtonId, DescribedButton, Description, Mouse, Path};

/// What the panel has so far.
#[derive(Debug, Clone, PartialEq)]
pub struct Describing {
    /// Nobody has described it before.
    pub is_new: bool,
    pub name: String,
    /// Each with its Linux code, the left one first.
    buttons: Vec<DescribedButton>,
    /// The one that gets the next name.
    pub chosen: Option<usize>,
    pub finds: Finds,
    /// Under the hand: the button, and how far from its middle the hand has it.
    held: Option<(usize, [f32; 2])>,
}

/// Which button of the mouse we wait for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Finds {
    Nothing,
    /// Until it has been pressed no other one is told.
    Left,
    Others,
}

/// Names that mice of many brands have use for, the likeliest first.
const NAMES: [&str; 16] = [
    "Left click",
    "Right click",
    "Wheel click",
    "Back",
    "Forward",
    "Wheel tilt left",
    "Wheel tilt right",
    "DPI button",
    "DPI up",
    "DPI down",
    "Button behind the wheel",
    "Thumb button",
    "Sniper button",
    "Ring finger button",
    "Little finger button",
    "Profile button",
];
/// Mice with a block of numbers under the thumb have this many.
const THUMB_KEYS: usize = 12;
const LONGEST_NAME: usize = 60;
/// Between two markers that nobody has placed yet, as a part of the drawing.
const APART: f32 = 0.05;
/// One press of an arrow key.
const NUDGE: f32 = 0.01;

impl Describing {
    fn description(&self) -> Description {
        Description {
            name: self.name.clone(),
            buttons: self.buttons.clone(),
        }
    }

    /// What decides where things are in the panel. Names and places do not.
    pub fn arrangement(&self) -> (Option<usize>, usize, Finds) {
        (self.chosen, self.buttons.len(), self.finds)
    }

    /// Of the chosen one.
    pub fn label(&self) -> &str {
        let chosen = self.chosen.and_then(|i| self.buttons.get(i));
        chosen.map_or("", |b| &b.label)
    }

    /// For the chosen one: those that no other button has.
    pub fn names(&self) -> Vec<Line> {
        let Some(button) = self.chosen.and_then(|i| self.buttons.get(i)) else {
            return vec![];
        };
        let usual = buttons::plain_name(&button.button);
        let numbered = (1..=THUMB_KEYS).map(|n| format!("Thumb {n}"));
        let names = NAMES.map(String::from).into_iter().chain(numbered);
        let others = names.filter(|name| *name != usual);
        let is_taken =
            |name: &String| *name != button.label && self.buttons.iter().any(|b| b.label == *name);
        let names = std::iter::once(usual.clone()).chain(others);
        let names = names.filter(|name| !is_taken(name));
        names
            .map(|name| Line::new(&name, name == button.label))
            .collect()
    }

    fn set_name(&mut self, name: &str) {
        let name = cut(name);
        if let Some(button) = self.chosen.and_then(|i| self.buttons.get_mut(i))
            && !name.is_empty()
        {
            button.label = name;
        }
    }

    /// Returns whether it is new.
    fn found(&mut self, code: u16, drawing: &Drawing) -> bool {
        let button = ButtonId::Linux(code);
        let known = self.buttons.iter().position(|b| b.button == button);
        self.chosen = Some(known.unwrap_or(self.buttons.len()));
        if known.is_none() {
            self.buttons.push(DescribedButton {
                label: buttons::plain_name(&button),
                hint: None,
                at: self.free_place(&button, drawing),
                button,
            });
        }
        known.is_none()
    }

    /// Where the drawing has it, or else the first place in the palm without a marker.
    fn free_place(&self, button: &ButtonId, drawing: &Drawing) -> [f32; 2] {
        let is_free = |at: &[f32; 2]| {
            let near = |i: usize, b: &DescribedButton| (b.at[i] - at[i]).abs() < APART;
            !self.buttons.iter().any(|b| near(0, b) && near(1, b))
        };
        let mut unplaced = 0;
        // Each time it is the next one, or the same again where there is a usual place.
        let mut places =
            (0..=self.buttons.len()).map(|_| buttons::usual_place(button, drawing, &mut unplaced));
        let first = places.next().expect("one at least");
        if is_free(&first) {
            return first;
        }
        places.find(is_free).unwrap_or(first)
    }

    fn move_to(&mut self, button: usize, at: [f32; 2]) {
        if let Some(button) = self.buttons.get_mut(button) {
            // As many digits as anybody would write into the file.
            button.at = at.map(|v| (v.clamp(0., 1.) * 1000.).round() / 1000.);
        }
    }
}

/// As the service takes it.
fn cut(name: &str) -> String {
    let name = name.replace(char::is_control, " ");
    let name: String = name.trim().chars().take(LONGEST_NAME).collect();
    name.trim_end().into()
}

/// By code, whatever the file calls it. `None`: Linux never gets this one.
fn code_of(mouse: &Mouse, id: &ButtonId) -> Option<u16> {
    match id {
        ButtonId::Linux(code) => Some(*code),
        ButtonId::Named(_) => mouse.spec.as_ref()?.button(id)?.code(),
    }
}

/// Without the spaces that somebody may have written around a name: the service leaves them out too,
/// and `View::hear_descriptions` compares both.
fn button_of(spec: &ButtonSpec) -> Option<DescribedButton> {
    let hint = spec.hint.as_ref().map(|hint| hint.trim().to_owned());
    Some(DescribedButton {
        button: ButtonId::Linux(spec.code()?),
        label: spec.label.trim().into(),
        hint: hint.filter(|hint| !hint.is_empty()),
        at: spec.at,
    })
}

/// What the person has said about it. `None`: nothing.
pub(super) fn description_of(mouse: &MouseState) -> Option<Description> {
    let DescribedBy::Person { .. } = mouse.described_by else {
        return None;
    };
    let spec = mouse.mouse.spec.as_ref()?;
    Some(Description {
        name: spec.name.trim().into(),
        buttons: spec.buttons.iter().filter_map(button_of).collect(),
    })
}

/// Its buttons are those that Linux gets, and nobody needs to know more about it. The number of a
/// receiver says nothing about the mouse, so the service takes no description of one.
fn is_plain(mouse: &MouseState) -> bool {
    let buttons = mouse.mouse.capabilities.buttons.as_ref();
    mouse.link == Link::Connected
        && buttons.is_some_and(|b| b.path == Path::Generic)
        && !device::is_receiver(&mouse.mouse.id)
}

impl View {
    /// For a mouse that nobody has described. It works without this.
    pub fn can_add_mouse(&self) -> bool {
        self.describing().is_none()
            && self.mouse().is_some_and(|m| {
                is_plain(m)
                    && m.described_by == DescribedBy::Nobody
                    && self.shown_description(m.key).is_none()
            })
    }

    /// Again, for one that the person has described.
    pub fn can_edit_mouse(&self) -> bool {
        let is_known = |m: &MouseState| is_plain(m) && self.shown_description(m.key).is_some();
        self.is_running() && self.describing().is_none() && self.mouse().is_some_and(is_known)
    }

    /// There is something to share, or to take back.
    pub fn has_layout(&self) -> bool {
        let is_by_person = |m: &MouseState| matches!(m.described_by, DescribedBy::Person { .. });
        self.is_running() && self.place == Place::Mouse && self.mouse().is_some_and(is_by_person)
    }

    /// We have one too, which is there again without it.
    pub fn replaces_ours(&self) -> bool {
        let described_by = self.mouse().map(|m| &m.described_by);
        let is_ours = |by: &DescribedBy| matches!(by, DescribedBy::Person { replaces_ours, .. } if *replaces_ours);
        described_by.is_some_and(is_ours)
    }

    pub fn describing(&self) -> Option<&Describing> {
        match &self.panel {
            Panel::Describe(describing) => Some(describing),
            _ => None,
        }
    }

    pub(super) fn describing_mut(&mut self) -> Option<&mut Describing> {
        match &mut self.panel {
            Panel::Describe(describing) => Some(describing),
            _ => None,
        }
    }

    /// Begins, with what the mouse has already.
    pub fn describe(&mut self) {
        let Some(mouse) = self.mouse().filter(|m| is_plain(m)) else {
            return;
        };
        if mouse.described_by == DescribedBy::Ratonera {
            return;
        }
        // Also what is still on its way.
        let known = self.shown_description(mouse.key);
        let mut describing = Describing {
            is_new: known.is_none(),
            name: cut(&mouse.mouse.name),
            buttons: vec![],
            chosen: None,
            finds: match known {
                None => Finds::Left,
                Some(_) => Finds::Nothing,
            },
            held: None,
        };
        let id = mouse.mouse.id;
        match known {
            Some(known) => describing.buttons = known.buttons,
            // Every mouse has it, so it needs no pressing to be there.
            None => {
                describing.found(BTN_LEFT, &self.drawn.drawing);
                describing.chosen = None;
            }
        }
        self.described.take_if(|(of, _)| *of == id);
        self.go_to_tab(Tab::Buttons);
        self.leave_modes();
        self.hide_toast();
        self.open_panel(Panel::Describe(describing));
    }

    /// Once more, for buttons that are not there yet.
    pub fn find_more(&mut self) {
        if let Some(describing) = self.describing_mut() {
            describing.finds = Finds::Left;
        }
    }

    pub(super) fn is_finding(&self) -> bool {
        self.describing().is_some_and(|d| d.finds != Finds::Nothing)
    }

    /// Whether the buttons of the mouse are held back for it now: only while the person is here.
    pub(super) fn finds_buttons(&self) -> bool {
        self.is_finding() && self.keyboard.is_here() && self.place == Place::Mouse
    }

    /// A press on the mouse while we look for its buttons.
    pub(super) fn heard_while_describing(&mut self, event: ButtonEvent) {
        // For the button before this one.
        self.typed();
        let code = self.mouse().and_then(|m| code_of(&m.mouse, &event.button));
        let drawing = self.drawn.drawing.clone();
        let (Some(code), Some(describing)) = (code, self.describing_mut()) else {
            return;
        };
        if event.down {
            let is_new = describing.found(code, &drawing);
            describing.held = None;
            describing.finds = Finds::Others;
            let name = short(describing.label());
            // The left one is there from the beginning.
            match is_new || code == BTN_LEFT {
                true => self.announce(format!("{name} found")),
                // It is chosen now.
                false => self.announce(format!("{name} is already there")),
            }
        }
        self.pressed(event);
    }

    /// A key that no field was waiting for. Nobody can tell the keyboard from a button of the mouse
    /// that sends a key, and such a button is never held back.
    pub fn heard_key(&mut self) {
        self.tell("This button types a key and cannot be changed");
    }

    /// Nobody holds its buttons back any more. What was found stays.
    pub(super) fn finds_no_more(&mut self) {
        if let Some(describing) = self.describing_mut() {
            describing.finds = Finds::Nothing;
        }
    }

    /// For the page: they do nothing yet but have a name.
    pub(super) fn described_buttons(&self) -> Option<Vec<Button>> {
        let describing = self.describing()?;
        let mouse = &self.mouse()?.mouse;
        let held: Vec<_> = self
            .presses
            .held()
            .iter()
            .map(|id| code_of(mouse, id))
            .collect();
        let button = |b: &DescribedButton| Button {
            id: b.button.clone(),
            name: b.label.clone(),
            does: b.label.clone(),
            changed: false,
            fixed: false,
            is_same: false,
            is_held: held.contains(&code_of(mouse, &b.button)),
            at: b.at,
            about: String::new(),
        };
        Some(describing.buttons.iter().map(button).collect())
    }

    pub fn choose_name(&mut self, i: usize) {
        if let Some(describing) = self.describing_mut()
            && let Some(line) = describing.names().get(i)
        {
            describing.set_name(&line.name);
            self.hide_toast();
        }
    }

    pub(super) fn name_button(&mut self, name: &str) {
        if let Some(describing) = self.describing_mut() {
            describing.set_name(name);
            // It has the old one.
            self.hide_toast();
        }
    }

    pub(super) fn name_mouse(&mut self, name: &str) {
        let name = cut(name);
        if let Some(describing) = self.describing_mut()
            && !name.is_empty()
        {
            describing.name = name;
        }
    }

    // The markers, all in parts of the drawing

    /// The marker at this place follows the hand from now on.
    pub fn take_marker(&mut self, x: f32, y: f32) {
        let (width, height) = (self.drawing().width, self.drawing().height);
        let button = self.button_at(x * width, y * height);
        if let Some(describing) = self.describing_mut() {
            describing.held = button.map(|i| {
                let at = describing.buttons[i].at;
                (i, [at[0] - x, at[1] - y])
            });
            describing.chosen = button.or(describing.chosen);
        }
    }

    pub fn move_marker(&mut self, x: f32, y: f32) {
        if let Some(describing) = self.describing_mut()
            && let Some((button, [dx, dy])) = describing.held
        {
            describing.move_to(button, [x + dx, y + dy]);
        }
    }

    pub fn leave_marker(&mut self) {
        if let Some(describing) = self.describing_mut() {
            describing.held = None;
        }
    }

    /// With the keyboard: so many steps to the right and down.
    pub fn nudge_marker(&mut self, button: usize, right: i32, down: i32) {
        if let Some(describing) = self.describing_mut()
            && let Some(at) = describing.buttons.get(button).map(|b| b.at)
        {
            let [right, down] = [right, down].map(|n| n as f32 * NUDGE);
            describing.move_to(button, [at[0] + right, at[1] + down]);
            describing.chosen = Some(button);
        }
    }

    // The end of it

    pub fn finish_describing(&mut self) {
        let (Some(describing), Some(key)) = (self.describing().cloned(), self.shown) else {
            return;
        };
        let id = self.mouse().map(|m| m.mouse.id);
        self.close_panel();
        let name = short(&describing.name);
        let said = match describing.is_new {
            true => format!("{name} set up"),
            false => format!("Buttons of {name} changed"),
        };
        let thing = Thing::Description(key, Some(describing.description()));
        if self.change(said, vec![thing]) {
            self.described = id.map(|id| (id, describing));
        }
    }

    /// The panel is about to close, and the person has not asked for it.
    pub(super) fn keep_describing(&mut self) {
        if self.describing().is_some() {
            self.typed();
        }
        if let (Some(id), Some(describing)) = (self.last_shown, self.describing()) {
            self.described = Some((id, describing.clone()));
        }
    }

    /// Nobody has to type all of it again because the service did not take it, or because it or the
    /// mouse was gone for a moment.
    pub(super) fn describe_again(&mut self) {
        let is_free = self.place == Place::Mouse && self.panel == Panel::Closed;
        let id = self.described.as_ref().map(|(id, _)| *id);
        let mouse = self.mouse().filter(|m| is_free && Some(m.mouse.id) == id);
        let mouse = mouse.filter(|m| is_plain(m) && !self.is_sending_description(m.key));
        let Some(now) = mouse.map(description_of) else {
            return;
        };
        let described = self.described.take().map(|(_, describing)| describing);
        // The answer may have been lost and not the change.
        if let Some(describing) = described.filter(|d| now != Some(d.description())) {
            self.go_to_tab(Tab::Buttons);
            self.panel = Panel::Describe(Describing {
                is_new: now.is_none(),
                finds: Finds::Nothing,
                held: None,
                ..describing
            });
        }
    }

    fn is_sending_description(&self, key: MouseKey) -> bool {
        let like = Thing::Description(key, None);
        self.wanted.iter().any(|w| w.thing.is_same(&like))
    }

    /// "Done" was refused or not answered, and nobody has it.
    pub(super) fn has_unsaved_description(&self) -> bool {
        let is_sending = self
            .shown
            .is_some_and(|key| self.is_sending_description(key));
        self.described.is_some() && !is_sending
    }

    pub fn remove_layout(&mut self) {
        let Some(mouse) = self.mouse() else {
            return;
        };
        let (key, name) = (mouse.key, short(&mouse.mouse.name));
        let is_ours = self.replaces_ours();
        let gone = Thing::Description(key, None);
        self.close_panel();
        let said = match is_ours {
            true => format!("{name} reset to the built-in layout"),
            false => format!("Custom layout of {name} removed"),
        };
        if self.change(said, vec![gone.clone()]) && is_ours {
            // There is a description again, so the service takes no other.
            self.history.forget(&gone);
        }
    }

    /// With one that is on its way.
    fn shown_description(&self, key: MouseKey) -> Option<Description> {
        match self.shown_now(&Thing::Description(key, None)) {
            Some(Thing::Description(_, description)) => description,
            _ => None,
        }
    }
}
