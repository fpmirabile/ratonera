//! The buttons of the mouse on the page, and the panel in which one of them gets something to do.
use super::actions::{self, Group, Ready};
use super::drawing::Drawing;
use super::labels::{self, Spot};
use super::sets::Placing;
use super::{App, Mode, Panel, Request, View};
use ratonera_ipc::MouseState;
use ratonera_model::ipc::Topic;
use ratonera_model::{Action, ButtonId, Macro, Mouse};
use std::collections::BTreeMap;

pub struct Button {
    pub id: ButtonId,
    pub name: String,
    pub does: String,
    pub changed: bool,
    /// It stays as it is, so nothing about it looks as if it could be clicked.
    pub fixed: bool,
    /// Without a second action of its own, and those are on the page.
    pub is_same: bool,
    /// Down right now.
    pub is_held: bool,
    pub at: [f32; 2],
    /// Which button of the mouse it is, or why it stays as it is; empty if `does` says it.
    pub about: String,
}

/// One line of the panel.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Offered {
    pub name: String,
    pub hint: String,
    pub tip: &'static str,
    pub is_heading: bool,
    /// What the button does now.
    pub is_now: bool,
    does: Does,
}

#[derive(Debug, Clone, PartialEq, Default)]
enum Does {
    #[default]
    Nothing,
    Assign(Action),
    Normal,
    EditMacro,
    Programs,
}

impl Offered {
    pub fn named(name: String) -> Self {
        Self {
            name,
            ..Self::default()
        }
    }

    fn ready(r: Ready) -> Self {
        Self {
            hint: r.hint(),
            tip: r.tip(),
            name: r.name,
            does: Does::Assign(r.action),
            ..Self::default()
        }
    }

    fn other(name: &str, hint: &str, does: Does) -> Self {
        Self {
            name: name.into(),
            hint: hint.into(),
            does,
            ..Self::default()
        }
    }

    fn heading(name: &str) -> Self {
        Self {
            name: name.into(),
            is_heading: true,
            ..Self::default()
        }
    }
}

impl View {
    /// In the order of the device file, the left one first.
    pub fn buttons(&self) -> Vec<Button> {
        if let Some(described) = self.described_buttons() {
            return described;
        }
        let Some(MouseState { mouse, .. }) = self.mouse() else {
            return vec![];
        };
        let spec = mouse.spec.as_ref();
        let own = self.own();
        let mut unplaced = 0;
        let buttons = self.drawn.buttons.iter().map(|id| {
            let known = spec.and_then(|s| s.button(id));
            let does = set_in(&own.buttons, mouse, id).unwrap_or_else(|| stock(mouse, id));
            // While it is held it can do nothing else.
            let opens = self.is_second && does == Action::GShift;
            let second = set_in(&own.shift_buttons, mouse, id);
            let second = second.filter(|_| self.is_second && !opens);
            let fixed = self.fixed_because(mouse, id);
            let is_same = self.is_second && fixed.is_none() && second.is_none();
            let name = known.map_or_else(|| plain_name(id), |b| b.label.clone());
            let changed = second.is_some() || (!self.is_second && does != stock(mouse, id));
            let does = second.unwrap_or(does);
            let does = if opens {
                "Hold".into()
            } else if does == stock(mouse, id) && actions::is_named_by_button(&does) {
                name.clone()
            } else {
                self.called(&does)
            };
            Button {
                fixed: fixed.is_some(),
                about: match fixed {
                    Some(_) if opens => format!("{name} opens the second actions"),
                    Some(why) => why,
                    None if self.is_choosing_hold() => format!("Hold {name}"),
                    None if is_same && name == does => "Same as default".into(),
                    None if is_same => format!("{name}. Same as default"),
                    None if name == does => String::new(),
                    None => name.clone(),
                },
                name,
                changed,
                does,
                is_same,
                is_held: self.presses.held().contains(id),
                at: known.map_or_else(
                    || usual_place(id, &self.drawn.drawing, &mut unplaced),
                    |b| b.at,
                ),
                id: id.clone(),
            }
        });
        buttons.collect()
    }

    /// Where the lines of the labels go, in the same order. The left click has none: there is
    /// nothing to say about it.
    pub fn spots(&self) -> Vec<Spot> {
        let Some(MouseState { mouse, .. }) = self.mouse() else {
            return vec![];
        };
        let is_describing = self.describing().is_some();
        let has_labels = self.label_column() > 0.;
        let spot = |b: Button| Spot {
            at: b.at,
            obstacle: self.drawing().obstacle(&b.id.to_string(), b.at),
            has_label: has_labels && (is_describing || !mouse.is_left(&b.id)),
        };
        self.buttons().into_iter().map(spot).collect()
    }

    /// The least width for the labels on each side. Beside a panel the drawing alone says which
    /// button it is about.
    pub fn label_column(&self) -> f32 {
        match self.panel {
            Panel::Closed => labels::COLUMN,
            Panel::Describe(_) => {
                let buttons = self.buttons();
                labels::column_of(buttons.iter().map(|b| &*b.does))
            }
            _ => 0.,
        }
    }

    /// How many labels one side takes. Beside the panel in which they are named there is no room for
    /// two columns.
    pub fn labels_beside(&self) -> usize {
        match self.panel {
            Panel::Describe(_) => labels::COLUMN_OF,
            _ => labels::SIDE,
        }
    }

    /// The one that a click here opens, in the coordinates of the drawing. Without a shape of its
    /// own, a button is its round mark.
    pub fn button_at(&self, x: f32, y: f32) -> Option<usize> {
        let buttons = self.buttons();
        let found = match self.drawing().button_at(x, y) {
            Some(id) => {
                let id: ButtonId = id.into();
                buttons.iter().position(|b| b.id == id)
            }
            None => {
                let (width, height) = (self.drawing().width, self.drawing().height);
                let distance = |b: &Button| (b.at[0] * width - x).hypot(b.at[1] * height - y);
                { buttons.iter().enumerate() }
                    .filter(|(_, b)| !self.drawing().buttons.contains_key(&b.id.to_string()))
                    .map(|(i, b)| (i, distance(b)))
                    .filter(|(_, d)| *d <= width / 15.)
                    .min_by(|(_, a), (_, b)| a.total_cmp(b))
                    .map(|(i, _)| i)
            }
        };
        found.filter(|i| !buttons[*i].fixed)
    }

    /// Why this button stays as it is, if it does.
    pub fn fixed(&self, button: usize) -> Option<String> {
        self.fixed_because(&self.mouse()?.mouse, self.drawn.buttons.get(button)?)
    }

    fn fixed_because(&self, mouse: &Mouse, id: &ButtonId) -> Option<String> {
        if mouse.is_left(id) {
            return Some("Left click cannot be changed".into());
        }
        let Some(can) = mouse.capabilities.buttons.as_ref() else {
            return Some("Disconnected".into());
        };
        if self.is_second && self.normal(mouse, id) == Action::GShift {
            return Some("Opens the second actions".into());
        }
        if can.remappable.contains(id) {
            return None;
        }
        let reasons = self.reasons(Topic::Buttons);
        Some(if reasons.is_empty() {
            "Not available on this mouse".into()
        } else {
            reasons
        })
    }

    /// In the normal set. Never `Action::Default`.
    pub(super) fn normal(&self, mouse: &Mouse, id: &ButtonId) -> Action {
        set_in(&self.own().buttons, mouse, id).unwrap_or_else(|| stock(mouse, id))
    }

    /// In the set on the page. Never `Action::Default`.
    pub(super) fn action(&self, mouse: &Mouse, id: &ButtonId) -> Action {
        let second = set_in(&self.own().shift_buttons, mouse, id).filter(|_| self.is_second);
        second.unwrap_or_else(|| self.normal(mouse, id))
    }

    /// What a button does. The mouse has profiles of its own, which are not ours.
    fn called(&self, action: &Action) -> String {
        match self.mouse().is_some_and(|m| m.own_profiles) && *action == Action::NextProfile {
            true => "Next stored profile".into(),
            false => actions::describe(action, self.settings()),
        }
    }

    /// What the button whose panel is open does.
    pub fn does(&self) -> Option<Action> {
        let Panel::Assign(button, _) = self.panel else {
            return None;
        };
        Some(self.action(&self.mouse()?.mouse, self.drawn.buttons.get(button)?))
    }

    /// Opens its panel, or gives it what waits for a button.
    pub fn open(&mut self, button: usize) {
        if let Some(describing) = self.describing_mut() {
            describing.chosen = Some(button);
            return;
        }
        if button >= self.drawn.buttons.len() || self.fixed(button).is_some() {
            return;
        }
        if self.is_choosing_hold() {
            return self.hold_for_second(button);
        }
        self.open_panel(Panel::Assign(button, Mode::Choose));
        if let Placing::Macro(id) = std::mem::take(&mut self.placing) {
            self.assign(Some(Action::Macro { id }), None);
            self.close_panel();
        }
    }

    // The panel

    /// What it does by default and what it does now, then what is likely for this button, then
    /// everything in groups; or what the search found.
    pub fn choices(&self) -> Vec<Offered> {
        let (Panel::Assign(button, mode), Some(state)) = (&self.panel, self.mouse()) else {
            return vec![];
        };
        if *mode == Mode::OpenProgram {
            return self.apps_to_open();
        }
        let mouse = &state.mouse;
        let id = &self.drawn.buttons[*button];
        let (stock, now) = (stock(mouse, id), self.action(mouse, id));
        // What it does without a choice.
        let without = match self.is_second {
            true => self.normal(mouse, id),
            false => stock.clone(),
        };
        let offer = actions::Offer {
            mouse,
            without: &without,
            has_dpi: self.dpi().is_some(),
            is_second: self.is_second,
            settings: self.settings(),
        };
        if !self.find.trim().is_empty() {
            let found = offer.search(&self.find).into_iter().map(|r| Offered {
                is_now: r.action == now,
                ..Offered::ready(r)
            });
            return found.collect();
        }
        let line = |action: &Action, hint: &str, does| Offered {
            tip: actions::tip(action),
            is_now: *action == now,
            ..Offered::other(&self.called(action), hint, does)
        };
        let hint = match self.is_second {
            true => "Same as default",
            false => "Default",
        };
        // One would wonder why only the DPI changes, or nothing.
        let waits = without == Action::NextProfile && self.settings().profiles.len() < 2;
        let hint = match (waits, state.own_profiles) {
            (false, _) => hint.into(),
            (true, true) => format!(
                "{hint}. Goes through the profiles stored in the mouse, and through Ratonera's once \
                 there is a second one."
            ),
            (true, false) => format!("{hint}. Switches profiles once there is a second one."),
        };
        let mut lines = vec![line(&without, &hint, Does::Normal)];
        if now != without {
            lines.push(line(&now, &actions::about(&now), Does::Nothing));
        }
        if matches!(now, Action::Macro { .. }) {
            lines.push(Offered::other("Edit macro", "", Does::EditMacro));
        }
        let is_other = |r: &Ready| r.action != now;
        let likely = offer.likely(&stock).into_iter().filter(is_other);
        let likely: Vec<Ready> = likely.take(actions::LIKELY).collect();
        let rest = offer.all().into_iter().filter(is_other);
        let rest: Vec<Ready> = rest.filter(|r| !likely.contains(r)).collect();
        lines.extend(likely.into_iter().map(Offered::ready));
        lines.push(Offered::other("Open app...", "", Does::Programs));
        for group in Group::ALL {
            let mut of_group = rest.iter().filter(|r| r.group == group).peekable();
            if of_group.peek().is_some() {
                lines.push(Offered::heading(group.name()));
                lines.extend(of_group.cloned().map(Offered::ready));
            }
        }
        lines
    }

    fn apps_to_open(&self) -> Vec<Offered> {
        let text = self.find.trim().to_lowercase();
        let found = |a: &&App| a.name.to_lowercase().contains(&text);
        let line = |a: &App| Offered {
            name: a.name.clone(),
            does: Does::Assign(Action::Launch {
                program: a.program.clone(),
                args: a.args.clone(),
            }),
            ..Offered::default()
        };
        self.apps.iter().filter(found).map(line).collect()
    }

    pub fn choose(&mut self, choice: usize) {
        if let Panel::Macro(super::Keys::Add, _) = self.panel {
            if let Some((_, key)) = self.keys_to_add().get(choice) {
                self.add_key(*key, &[]);
            }
            return;
        }
        match self.choices().into_iter().nth(choice).map(|c| c.does) {
            Some(Does::Assign(action)) => self.assign(Some(action), None),
            Some(Does::Normal) => self.back_to_normal(),
            Some(Does::EditMacro) => self.go_to_macro(),
            Some(Does::Programs) => {
                if let Panel::Assign(button, _) = self.panel {
                    self.open_panel(Panel::Assign(button, Mode::OpenProgram));
                    self.requests.push(Request::Apps);
                }
            }
            Some(Does::Nothing) | None => {}
        }
    }

    pub fn back_to_normal(&mut self) {
        self.assign(None, None);
    }

    /// In the set on the page. `None`: what it does without us. `recorded` is the macro that the
    /// action plays, if it is a new one.
    pub(super) fn assign(&mut self, action: Option<Action>, recorded: Option<Macro>) {
        let Panel::Assign(button, _) = self.panel else {
            return;
        };
        self.stop_listening();
        if self.fixed(button).is_some() {
            return;
        }
        let Some(state) = self.mouse() else {
            return;
        };
        let (mouse, own_dpi) = (state.mouse.clone(), state.own_dpi.clone());
        let id = self.drawn.buttons[button].clone();
        let name = self.buttons().swap_remove(button).name;
        let (stock, is_second) = (stock(&mouse, &id), self.is_second);
        let without = match is_second {
            true => self.normal(&mouse, &id),
            false => stock.clone(),
        };
        let action = action.map(actions::as_listed).filter(|a| *a != without);
        let set = if is_second { " as second action" } else { "" };
        let said = match (&action, &recorded) {
            (None, _) => format!("{name} reset to default{set}"),
            (Some(_), Some(new)) => format!("{name} set to {}{set}", new.name),
            (Some(action), None) => {
                let what = super::short(&actions::describe(action, self.settings()));
                format!("{name} set to {what}{set}")
            }
        };
        let edit = |profile: &mut ratonera_model::MouseProfile| {
            let set = match is_second {
                true => &mut profile.shift_buttons,
                false => &mut profile.buttons,
            };
            set.retain(|b, _| mouse.canonical(b) != id);
            let Some(action) = action else {
                return;
            };
            // As a second action the normal job is something to choose too.
            let action = if action == stock {
                Action::Default
            } else {
                action
            };
            // Buttons that change the DPI need steps to change between.
            let needs_steps = action.changes_dpi();
            set.insert(id, action);
            if needs_steps && profile.dpi.is_none() {
                profile.dpi = own_dpi;
            }
        };
        self.change_mouse_with(recorded, said, edit);
        // What it does now is on top of the list.
        self.panel = Panel::Assign(button, Mode::Choose);
        self.find.clear();
    }

    /// While it is held or not. It has done its work already.
    pub(super) fn pressed(&mut self, event: ratonera_model::ButtonEvent) {
        if event.down && self.is_choosing_hold() {
            self.choose_button(&event.button);
        }
        self.presses.hear(event);
    }
}

fn stock(mouse: &Mouse, id: &ButtonId) -> Action {
    actions::as_listed(mouse.stock(id))
}

/// What a set says about a button, if that is something else than its normal job.
fn set_in(set: &BTreeMap<ButtonId, Action>, mouse: &Mouse, id: &ButtonId) -> Option<Action> {
    let mut found = set.iter().filter(|(name, _)| mouse.canonical(name) == *id);
    let (_, action) = found.next()?;
    Some(match action {
        Action::Default => stock(mouse, id),
        action => actions::as_listed(action.clone()),
    })
}

pub(super) fn plain_name(id: &ButtonId) -> String {
    match id {
        ButtonId::Linux(code) => actions::button_name(*code),
        ButtonId::Named(name) => name.clone(),
    }
}

/// Where our drawing has it. Nobody knows where the others are, so they stand in the palm, which
/// claims nothing, in rows whose middle hangs lower: the way to each one is free.
pub(super) fn usual_place(id: &ButtonId, drawing: &Drawing, unplaced: &mut usize) -> [f32; 2] {
    drawing.place(&id.to_string()).unwrap_or_else(|| {
        let (column, row) = (*unplaced % 4, (*unplaced / 4) as f32);
        *unplaced += 1;
        let lower = if matches!(column, 1 | 2) { 0.04 } else { 0. };
        [0.35 + 0.1 * column as f32, 0.62 + 0.08 * row + lower]
    })
}
