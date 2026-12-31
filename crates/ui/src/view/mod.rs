//! What the window shows and what each click does. Knows nothing about the toolkit, so that both
//! can be tested and replaced alone.
pub mod actions;
mod buttons;
mod capture;
mod describe;
mod devices;
pub mod drawing;
pub mod keys;
pub mod labels;
pub mod lights;
mod macros;
mod memory;
mod news;
mod one_file;
mod pointer;
mod presses;
mod profiles;
mod question;
mod recorder;
mod service;
mod sets;
mod share;
mod sliders;
pub mod speed;
mod timeline;
mod toast;
mod touchpad;
mod trouble;
mod typing;

pub use buttons::{Button, Offered};
pub use describe::{Describing, Finds};
pub use devices::{Card, Charge};
pub use macros::Step;
pub use memory::Thing;
pub use news::{App, Failure, News, Repair, Request, Truth};
pub use one_file::{Came, OneFile, Way};
pub use pointer::Grip;
pub use profiles::{Profile, TILES};
pub use question::Question;
pub use service::Status;
pub use share::Sharing;
pub use speed::Speed;
pub use trouble::{Found, Notice};
pub use typing::Field;

use drawing::Drawing;
use memory::{Document, History};
use news::{FirstStart, Service, Wanted};
use ratonera_ipc::{MouseState, Program, State};
use ratonera_model::ipc::{MouseKey, TouchpadKey};
use ratonera_model::{
    BTN_LEFT, ButtonId, Macro, Mouse, MouseId, MouseProfile, ProfileId, Settings, SharedProfile,
};
use recorder::{Combination, Recording};
use sets::Placing;
pub use sliders::Slide;
use std::collections::BTreeMap;

/// Where the person is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Place {
    /// No device is there, or nobody has said yet which ones are.
    #[default]
    Nothing,
    Mouse,
    Touchpad,
    Profiles,
    /// Of Ratonera itself.
    Settings,
}

impl Place {
    /// Esc goes back from there to the device.
    fn is_of_ratonera(self) -> bool {
        matches!(self, Place::Profiles | Place::Settings)
    }
}

/// Of the page of a mouse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Buttons,
    Lights,
    Macros,
}

/// Numbers that are changed with "less" and "more", or typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Number {
    /// How often a macro plays.
    Times,
    /// Before the chosen key of the macro, in milliseconds.
    Wait,
    Held,
    /// Before a macro that repeats begins again.
    Pause,
    /// In DPI.
    Precision,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub enum Panel {
    #[default]
    Closed,
    /// For the button at this place in `View::buttons`.
    Assign(usize, Mode),
    /// For the keys of a macro.
    Macro(Keys, Mode),
    Pointer,
    Lights,
    /// Of the macro on the page.
    Timing,
    /// Programs that could have a profile: for a new one, or for the one with this id.
    AddProgram(Option<ProfileId>),
    /// What the person says about the mouse; gone with the panel.
    Describe(Describing),
    Share(Sharing),
    /// What the service has written down lately.
    Logs,
}

/// What becomes of keys that are pressed on the page "Macros".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keys {
    /// A new macro.
    New,
    /// The macro on the page gets them instead of its own.
    Again,
    /// One more for it.
    Add,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub enum Mode {
    #[default]
    Choose,
    /// Which program the button opens.
    OpenProgram,
    PressKey(Combination),
    Record(Recording),
}

/// One line of a list.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Line {
    pub name: String,
    pub hint: String,
    pub is_now: bool,
    pub is_removable: bool,
}

impl Line {
    fn new(name: &str, is_now: bool) -> Self {
        Self {
            name: name.into(),
            is_now,
            ..Self::default()
        }
    }
    fn hinted(name: &str, hint: &str) -> Self {
        Self {
            hint: hint.into(),
            ..Self::new(name, false)
        }
    }
}

/// The mouse on the page and what is made from it once, because that takes a while.
#[derive(Default)]
struct Drawn {
    mouse: Option<Mouse>,
    buttons: Vec<ButtonId>,
    drawing: Drawing,
    /// The same with a mark for every button, which "Set up buttons" moves.
    marked: Drawing,
}

impl Drawn {
    fn of(mouse: Mouse) -> Self {
        let drawing = Drawing::of_mouse(&mouse);
        Self {
            buttons: buttons_of(&mouse),
            marked: drawing.clone().with_marks(),
            drawing,
            mouse: Some(mouse),
        }
    }
}

pub struct View {
    service: Service,
    /// Its last word.
    state: State,
    document: Document,
    history: History,
    /// What is in no document and not confirmed yet.
    wanted: Vec<Wanted>,
    touched: BTreeMap<TouchpadKey, touchpad::Touched>,
    /// For `Request::GiveBack`, once the settings are saved.
    gives_back: Vec<Option<MouseKey>>,
    /// On its way back to the saved DPI; the service has not answered yet.
    goes_back: Option<MouseKey>,
    /// What was in the panel when it closed, until the service has it: it may be refused, and the
    /// mouse or the service may go in the middle. See `View::describe_again`.
    described: Option<(MouseId, Describing)>,
    /// The window of the desktop for that is open, or the file that was typed is on its way.
    is_choosing: bool,
    first_start: FirstStart,

    place: Place,
    /// Where Esc goes from the settings and the profiles.
    before: Place,
    /// The person has done something on this page, so no other device takes its place.
    is_chosen: bool,
    tab: Tab,
    /// The mouse on the page, or the one that was there last.
    shown: Option<MouseKey>,
    last_shown: Option<MouseId>,
    /// Its page was open when it went, and nobody has gone anywhere since.
    missed: Option<MouseId>,
    /// For how many seconds each mouse has not answered yet.
    silent: BTreeMap<MouseKey, u8>,
    drawn: Drawn,
    chosen_touchpad: Option<TouchpadKey>,

    panel: Panel,
    /// The menu with the profiles lies over the page.
    has_profile_menu: bool,
    /// See `Question`, and which profile or macro it is about.
    asked: Option<(Question, String)>,
    /// In the settings.
    one_file: OneFile,
    /// In the list of the panel.
    find: String,
    /// The buttons show what they do while the one for that is held.
    is_second: bool,
    placing: Placing,
    lights_page: lights::LightsPage,
    /// The slider in the hand, and where.
    sliding: Option<(Slide, f32)>,
    typing: Option<typing::Typing>,
    /// The thing that was typed about went away, and its field may still have the keyboard.
    has_lost_field: bool,
    /// On the ruler of the speed.
    in_hand: Option<pointer::Held>,
    walk: Option<pointer::Walk>,
    macros_page: macros::MacrosPage,
    programs: Vec<Program>,
    apps: Vec<App>,
    words: toast::Words,

    requests: Vec<Request>,
    repairs: trouble::Repairs,
    /// The person wants the service to end, once it has every change.
    stops: bool,
    /// The same for the file of the mouse, which has what was said about it last.
    shares: bool,
    /// The newest lines of it, or why there are none. `None`: they are being read.
    logs: Option<Result<String, String>>,
    /// "Refresh" was clicked, and the devices that were there. What is new is still to be said.
    looked: Option<Vec<devices::There>>,
    is_slow: bool,
    keyboard: capture::Keyboard,
    presses: presses::Presses,
}

impl Default for View {
    fn default() -> Self {
        Self {
            service: Service::Asked,
            state: State::default(),
            document: Document::default(),
            history: History::default(),
            wanted: vec![],
            touched: BTreeMap::new(),
            gives_back: vec![],
            goes_back: None,
            described: None,
            is_choosing: false,
            first_start: FirstStart::Undecided,
            place: Place::Nothing,
            before: Place::Nothing,
            is_chosen: false,
            tab: Tab::Buttons,
            shown: None,
            last_shown: None,
            missed: None,
            silent: BTreeMap::new(),
            drawn: Drawn::default(),
            chosen_touchpad: None,
            panel: Panel::Closed,
            has_profile_menu: false,
            asked: None,
            one_file: OneFile::default(),
            find: String::new(),
            is_second: false,
            placing: Placing::Nothing,
            lights_page: lights::LightsPage::default(),
            sliding: None,
            typing: None,
            has_lost_field: false,
            in_hand: None,
            walk: None,
            macros_page: macros::MacrosPage::default(),
            programs: vec![],
            apps: vec![],
            words: toast::Words::default(),
            requests: vec![Request::Look],
            repairs: trouble::Repairs::default(),
            stops: false,
            shares: false,
            logs: None,
            looked: None,
            is_slow: false,
            keyboard: capture::Keyboard::default(),
            presses: presses::Presses::default(),
        }
    }
}

/// A name inside a sentence. People and games have longer ones than any line has room for, and the
/// rest of the sentence is what they do not know yet.
fn short(name: &str) -> String {
    shorter(name, 24)
}

/// The name that a person gives to something of theirs. No list has room for more.
fn own_name(typed: &str) -> String {
    typed.trim().chars().take(60).collect()
}

fn shorter(name: &str, longest: usize) -> String {
    match name.char_indices().nth(longest) {
        Some(_) => {
            let start: String = name.chars().take(longest - 3).collect();
            format!("{}...", start.trim_end())
        }
        None => name.into(),
    }
}

impl View {
    // Where the person is

    pub fn place(&self) -> Place {
        self.place
    }

    pub fn tab(&self) -> Tab {
        self.tab
    }

    /// In the order of the page.
    pub fn tabs(&self) -> Vec<Tab> {
        // Nobody leaves what they have not finished by mistake.
        if self.describing().is_some() {
            return vec![Tab::Buttons];
        }
        let lights = self.has_lights_page().then_some(Tab::Lights);
        let tabs = [Some(Tab::Buttons), lights, Some(Tab::Macros)];
        tabs.into_iter().flatten().collect()
    }

    /// The mouse at this place in the state.
    pub fn show_mouse(&mut self, i: usize) {
        if let Some(key) = self.state.mice.get(i).map(|m| m.key) {
            self.leave_for(key == self.shown.unwrap_or(key) && self.place == Place::Mouse);
            self.go_to_mouse(key);
        }
    }

    /// The person goes somewhere else. What they have begun to say about a mouse waits for them.
    fn leave_for(&mut self, is_here: bool) {
        if !is_here {
            self.hide_toast();
            self.keep_describing();
        }
        (self.is_chosen, self.missed) = (true, None);
    }

    fn go_to_mouse(&mut self, key: MouseKey) {
        if (self.place, self.shown) != (Place::Mouse, Some(key)) {
            self.go_to(Place::Mouse);
            self.go_to_tab(Tab::Buttons);
        }
        self.show(Some(key));
        self.describe_again();
    }

    pub fn show_touchpad(&mut self, i: usize) {
        if let Some(key) = self.state.touchpads.get(i).map(|t| t.key) {
            self.leave_for(false);
            self.go_to_touchpad(key);
            self.look_at_desktop();
        }
    }

    fn go_to_touchpad(&mut self, key: TouchpadKey) {
        if self.chosen_touchpad != Some(key) {
            self.close_panel();
        }
        self.chosen_touchpad = Some(key);
        self.go_to(Place::Touchpad);
    }

    pub fn show_settings(&mut self) {
        self.show_of_ratonera(Place::Settings);
    }

    fn show_of_ratonera(&mut self, place: Place) {
        if self.place != place {
            self.leave_for(false);
            if !self.place.is_of_ratonera() {
                self.before = self.place;
            }
            self.go_to(place);
        }
    }

    fn go_to(&mut self, place: Place) {
        self.has_profile_menu = false;
        if self.place != place {
            self.place = place;
            self.one_file = OneFile::default();
            self.close_panel();
            self.leave_modes();
        }
    }

    /// Where there is something to see: the first mouse, or a touchpad when there is none.
    fn go_to_a_device(&mut self) {
        if let Some(key) = self.state.mice.first().map(|m| m.key) {
            self.go_to_mouse(key);
        } else if let Some(key) = self.state.touchpads.first().map(|t| t.key) {
            self.go_to_touchpad(key);
        } else {
            self.go_to(Place::Nothing);
        }
    }

    pub fn turn_to(&mut self, tab: Tab) {
        if self.place == Place::Mouse && self.tabs().contains(&tab) {
            self.go_to_tab(tab);
        }
    }

    fn go_to_tab(&mut self, tab: Tab) {
        self.has_profile_menu = false;
        if self.tab != tab {
            self.tab = tab;
            self.close_panel();
            self.leave_modes();
        }
    }

    /// What only makes sense where it was begun.
    fn leave_modes(&mut self) {
        (self.is_second, self.placing) = (false, Placing::Nothing);
        self.lights_page.leave_lamp();
        self.macros_page.leave_step();
        self.walk = None;
    }

    /// Another mouse, or news about the same one.
    fn show(&mut self, mouse: Option<MouseKey>) {
        if self.shown != mouse {
            self.leave_modes();
            self.shown = mouse;
            self.has_profile_menu = false;
            if self.place == Place::Mouse {
                self.close_panel();
            }
        }
        if !self.tabs().contains(&self.tab) {
            self.go_to_tab(Tab::Buttons);
        }
        let Some(state) = self.mouse() else {
            return;
        };
        let mouse = state.mouse.clone();
        self.last_shown = Some(mouse.id);
        if self.drawn.mouse.as_ref() == Some(&mouse) {
            return;
        }
        if let Panel::Assign(..) = self.panel {
            self.close_panel();
        }
        self.drawn = Drawn::of(mouse);
    }

    /// Esc: one step back.
    pub fn go_back(&mut self) {
        if self.asks().is_some() {
            self.asked = None;
            return;
        }
        self.go_on();
        if std::mem::take(&mut self.has_profile_menu) {
        } else if self.is_finding() {
            // A button of the mouse may have sent it, and everything would be gone.
            let why = "This button types Esc and cannot be changed. Click Cancel to leave.";
            self.tell(why);
        } else if self.panel != Panel::Closed {
            self.close();
        } else if self.is_placing() {
            self.stop_placing();
        } else if self.place.is_of_ratonera() {
            self.go_back_to_device();
        }
    }

    fn go_back_to_device(&mut self) {
        let has_touchpad = |t: &ratonera_ipc::TouchpadState| Some(t.key) == self.chosen_touchpad;
        match (self.before, self.shown) {
            (Place::Mouse, Some(mouse)) => self.go_to_mouse(mouse),
            (Place::Touchpad, _) if self.state.touchpads.iter().any(has_touchpad) => {
                self.go_to(Place::Touchpad);
            }
            _ => self.go_to_a_device(),
        }
    }

    pub fn panel(&self) -> &Panel {
        &self.panel
    }

    /// Something is begun that would be lost elsewhere.
    fn is_busy(&self) -> bool {
        self.panel != Panel::Closed || self.is_placing()
    }

    pub fn close(&mut self) {
        if self.describing().is_some() {
            // Of the buttons that were found.
            self.hide_toast();
        }
        self.close_panel();
    }

    /// Whatever only makes sense in it ends too: keys that it waits for, and a slider in the hand.
    fn close_panel(&mut self) {
        self.stop_listening();
        self.stop_sliding();
        self.panel = Panel::Closed;
    }

    pub fn find(&mut self, text: &str) {
        self.find = text.into();
    }

    pub fn search(&self) -> &str {
        &self.find
    }

    // The mouse on the page

    /// As the service describes it.
    pub fn mouse(&self) -> Option<&MouseState> {
        self.state.mice.iter().find(|m| Some(m.key) == self.shown)
    }

    pub fn mice(&self) -> &[MouseState] {
        &self.state.mice
    }

    pub fn title(&self) -> String {
        match self.place {
            Place::Settings => "Settings".into(),
            // As at the side, where there are none without the service.
            Place::Profiles if self.is_running() => "Profiles".into(),
            // Beside the page there are no devices either.
            _ if matches!(self.service, Service::Down(_)) => String::new(),
            Place::Nothing | Place::Profiles => String::new(),
            Place::Touchpad => self.touchpad_title(),
            Place::Mouse => {
                let place = { self.state.mice.iter() }.position(|m| Some(m.key) == self.shown);
                place.map_or(String::new(), |i| self.mouse_name(i))
            }
        }
    }

    /// Two of the same model get a number.
    fn mouse_name(&self, i: usize) -> String {
        let mice = &self.state.mice;
        let name = &mice[i].mouse.name;
        let same = |m: &&MouseState| m.mouse.name == *name;
        if mice.iter().filter(same).count() < 2 {
            return name.clone();
        }
        format!("{name} ({})", mice[..=i].iter().filter(same).count())
    }

    /// With a change that is on its way.
    pub fn settings(&self) -> &Settings {
        &self.document.shown
    }

    /// How the settings call this mouse.
    fn model(&self) -> String {
        self.mouse().map_or(String::new(), |m| m.mouse.model())
    }

    /// What the mouse on the page has in the profile in use.
    pub fn own(&self) -> MouseProfile {
        self.settings()
            .mouse_profile(&self.model(), &self.profile_id())
    }

    /// Changes that, and nothing if it is so already.
    fn change_mouse(&mut self, said: String, edit: impl FnOnce(&mut MouseProfile)) -> bool {
        self.change_mouse_with(None, said, edit)
    }

    /// The same with a macro that one of its buttons plays from now on.
    fn change_mouse_with(
        &mut self,
        new: Option<Macro>,
        said: String,
        edit: impl FnOnce(&mut MouseProfile),
    ) -> bool {
        let Some(mouse) = self.mouse() else {
            return false;
        };
        let (model, is_here) = (
            mouse.mouse.model(),
            mouse.link == ratonera_ipc::Link::Connected,
        );
        let profile = self.profile_id();
        let mut next = self.own();
        edit(&mut next);
        // It would get a copy of its own for nothing.
        if next == self.own() {
            return false;
        }
        let mut said = self.in_profile(said);
        if !is_here {
            said += ". Applies once connected.";
        }
        self.change_settings(said, |s| {
            s.macros.extend(new);
            *s.change(&model, &profile) = next;
        })
    }

    /// Says where a change was made when it does not count everywhere.
    fn in_profile(&self, said: String) -> String {
        match self.profile() {
            Some(p) if p.id != ratonera_model::DESKTOP => {
                format!("{said} in {}", short(&p.name))
            }
            _ => said,
        }
    }

    pub fn drawing(&self) -> &Drawing {
        match self.describing() {
            Some(_) => &self.drawn.marked,
            None => &self.drawn.drawing,
        }
    }

    // Numbers

    /// `None`: there is no such number now.
    pub fn number(&self, which: Number) -> Option<u32> {
        match which {
            Number::Precision => self.precision().map(u32::from),
            _ => self.macro_number(which),
        }
    }

    pub fn nudge(&mut self, which: Number, more: bool) {
        match which {
            Number::Precision => self.nudge_precision(more),
            _ => self.nudge_macro_number(which, more),
        }
    }

    /// Something of the page went to the panel's list.
    fn open_panel(&mut self, panel: Panel) {
        self.close_panel();
        self.has_profile_menu = false;
        self.find.clear();
        self.panel = panel;
        self.ask_for_programs();
    }

    pub fn has_profile_menu(&self) -> bool {
        self.has_profile_menu
    }

    pub fn close_menu(&mut self) {
        self.has_profile_menu = false;
    }

    /// Something was changed for the mouse on the page.
    pub fn can_reset_mouse(&self) -> bool {
        let has_own = |m: &MouseState| {
            self.settings().mice.contains_key(&m.mouse.model()) || m.speed.desktop_before.is_some()
        };
        self.service == Service::Running
            && self.place == Place::Mouse
            && self.describing().is_none()
            && self.mouse().is_some_and(has_own)
    }

    /// And with it the speed that all mice have together.
    pub fn resets_speed_of_all(&self) -> bool {
        let is_so = |m: &MouseState| m.speed.is_for_all && m.speed.desktop_before.is_some();
        self.can_reset_mouse() && self.mouse().is_some_and(is_so)
    }

    /// Of the device on the page, inside a sentence.
    pub fn short_name(&self) -> String {
        let title = self.title();
        short(devices::split_brand(&title).map_or(&*title, |(_, name)| name))
    }

    /// Out of every profile, and the speed that the desktop had for it. Others of the same model go
    /// back with it: the service knows both only by the model.
    pub fn reset_mouse(&mut self) {
        let Some(mouse) = self.mouse().filter(|_| self.can_reset_mouse()) else {
            return;
        };
        let (key, model) = (mouse.key, mouse.mouse.model());
        let mut next = self.settings().clone();
        next.mice.remove(&model);
        let mut things = vec![Thing::Settings(next)];
        let same = self.state.mice.iter().filter(|m| m.mouse.model() == model);
        // If the first change is on its way, the last word of the service is from before it.
        let before = |m: &MouseState| m.speed.desktop_before.or(m.speed.desktop);
        things.extend(same.filter_map(|m| Some(Thing::Speed(m.key, before(m)?))));
        self.close_panel();
        let said = format!("{} reset", short(&self.title()));
        self.change(said, things);
        self.gives_back.push(Some(key));
    }
}

/// In the order of the device file, the left one first.
fn buttons_of(mouse: &Mouse) -> Vec<ButtonId> {
    let spec = mouse.spec.iter().flat_map(|s| &s.buttons);
    let can = mouse.capabilities.buttons.iter();
    let left = mouse.canonical(&ButtonId::Linux(BTN_LEFT));
    let mut buttons = vec![];
    for id in [left]
        .into_iter()
        .chain(spec.map(|b| b.id.clone()))
        .chain(can.flat_map(|b| b.remappable.clone()))
    {
        if !buttons.contains(&id) {
            buttons.push(id);
        }
    }
    buttons
}

fn profile_name<'a>(settings: &'a Settings, id: &'a ProfileId) -> &'a str {
    settings
        .profile(id)
        .map_or(id.as_str(), |p: &SharedProfile| &p.name)
}
