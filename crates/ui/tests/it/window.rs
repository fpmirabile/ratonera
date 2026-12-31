//! The window itself, used as people do: with a pointer, or with the keyboard alone.
use crate::common::{Desk, FIRST, active_profile, in_our_hands, no_screen, with_mouse};
use crate::scenes::{ALL, BACK, Scene, new_profile};
use i_slint_backend_testing::{AccessibleRole, ElementHandle, ElementQuery, mock_elapsed_time};
use ratonera_ipc::fake::FakeHost;
use ratonera_ipc::{DescribedBy, Error, Fix, Host, Link, MouseState, TouchpadState};
use ratonera_model::{Action, BTN_LEFT, ButtonId, Capabilities, LightEffect, MouseProfile};
use ratonera_ui::demo;
use ratonera_ui::view::{Panel, Repair, Request};
use ratonera_ui::window::{
    Finds, Focus, Middle, NumberKind, Page, PanelKind, Question, Theme, Tip,
};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{Color, ComponentHandle, LogicalPosition, SharedString};
use std::time::Duration;

/// `min-width` and `min-height` of the window: what is left of a screen of 1920x1080 at 200 %.
pub const SMALLEST: [u16; 2] = [880, 460];
/// Small, but with room for everything on the first page.
pub const SMALL: [u16; 2] = [880, 600];

pub fn g502() -> MouseState {
    demo::known("g502-x-plus").unwrap()
}

/// The page of this mouse.
fn start(mouse: MouseState, size: [u16; 2]) -> Desk {
    Desk::at_mouse(with_mouse(mouse), size, 1.0)
}

/// Longer than between the clicks of a double click, of which the second one may not count.
pub fn rest() {
    mock_elapsed_time(Duration::from_millis(500));
}

/// What was used to get here.
pub struct Hand {
    pub app: Desk,
    pub clicks: usize,
}

impl Hand {
    /// On the page of this mouse.
    pub fn new(mouse: MouseState) -> Self {
        let app = start(mouse, SMALL);
        rest();
        Self { app, clicks: 0 }
    }

    pub fn in_scene(name: &str) -> Self {
        Self::in_scene_at(name, SMALL)
    }

    pub fn in_scene_at(name: &str, size: [u16; 2]) -> Self {
        let scene = ALL.iter().find(|s| s.name == name).unwrap();
        let app = scene.open(size, 1.0);
        rest();
        Self { app, clicks: 0 }
    }

    /// On the first page.
    pub fn at(host: FakeHost) -> Self {
        let app = Desk::new(host, SMALL, 1.0);
        rest();
        Self { app, clicks: 0 }
    }

    pub fn own(&self) -> MouseProfile {
        self.app.service.own(FIRST)
    }

    pub fn send(&self, event: WindowEvent) {
        // As `main` does.
        if let WindowEvent::KeyPressed { .. } = event {
            self.app.keep_keyboard();
        }
        self.app.window.window().dispatch_event(event);
        self.app.settle();
    }

    pub fn click_at(&mut self, x: f32, y: f32) {
        rest();
        self.click_again_at(x, y);
    }

    pub fn click_again_at(&mut self, x: f32, y: f32) {
        let position = LogicalPosition::new(x, y);
        let button = PointerEventButton::Left;
        self.send(WindowEvent::PointerMoved { position });
        self.send(WindowEvent::PointerPressed { position, button });
        self.send(WindowEvent::PointerReleased { position, button });
        self.clicks += 1;
    }

    /// On the control with this name.
    pub fn click(&mut self, name: &str) {
        let found = controls(&self.app);
        let found: Vec<_> = found.iter().filter(|c| c.name == name).collect();
        let [x, y, width, height] = found.first().unwrap_or_else(|| panic!("no '{name}'")).at;
        self.click_at(x + width / 2., y + height / 2.);
    }

    /// On the drawing of the mouse, where the button is.
    pub fn click_drawing(&mut self, name: &str) {
        let page = self.app.page();
        let button = page.get_buttons();
        let button = slint::Model::iter(&button).find(|b| b.name == name);
        let button = button.unwrap();
        let origin = drawing_origin(&self.app);
        self.click_at(origin[0] + button.anchor_x, origin[1] + button.anchor_y);
    }

    pub fn key(&self, text: impl Into<SharedString>) {
        let text = text.into();
        self.send(WindowEvent::KeyPressed { text: text.clone() });
        self.send(WindowEvent::KeyReleased { text });
    }

    pub fn with_control(&self, shift: bool, letter: &str) {
        let held = [Some(Key::Control), shift.then_some(Key::Shift)];
        for key in held.into_iter().flatten() {
            self.send(WindowEvent::KeyPressed { text: key.into() });
        }
        self.key(letter);
        for key in held.into_iter().flatten() {
            self.send(WindowEvent::KeyReleased { text: key.into() });
        }
    }

    /// Tab until the ring is around the control with this name.
    pub fn tab_to(&self, name: &str) {
        for _ in 0..120 {
            // It may be where the keyboard was already.
            if focused(&self.app).is_some_and(|c| c.name == name) {
                return;
            }
            self.key(Key::Tab);
            // A long list moves along.
            mock_elapsed_time(Duration::from_millis(300));
        }
        panic!("the keyboard does not reach '{name}'");
    }

    pub fn page(&self) -> Page<'_> {
        self.app.page()
    }

    /// Of the ruler: where it begins, the height of its line, and its width.
    pub fn ruler(&self) -> [f32; 3] {
        let mut ruler = ElementHandle::find_by_element_type_name(&self.app.window, "Ruler");
        let [x, y, width, _] = rect(&ruler.next().unwrap());
        [x, y + 20., width]
    }

    pub fn click_ruler(&mut self, place: f32) {
        let [x, y, width] = self.ruler();
        self.click_at(x + place * width, y);
    }

    /// What was copied.
    fn pasted(&mut self) -> SharedString {
        new_profile(&self.app);
        self.app.settle();
        self.click("Search apps");
        self.with_control(false, "v");
        self.page().get_search()
    }

    pub fn does(&self, button: &str) -> String {
        let buttons = self.app.view().buttons();
        let button = buttons.into_iter().find(|b| b.name == button);
        button.unwrap().does
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Control {
    pub name: String,
    /// x, y, width, height
    pub at: [f32; 4],
}

pub fn rect(e: &ElementHandle) -> [f32; 4] {
    let (at, size) = (e.absolute_position(), e.size());
    [at.x, at.y, size.width, size.height]
}

/// Everything in the window. Walking through it is what takes the time in these tests, so whoever
/// asks more than one thing about the same moment does it once.
pub struct Seen(Vec<ElementHandle>);

impl Seen {
    pub fn now(app: &Desk) -> Self {
        Self(ElementQuery::from_root(&app.window).find_all())
    }

    pub fn with_role(&self, role: AccessibleRole) -> impl Iterator<Item = &ElementHandle> {
        { self.0.iter() }.filter(move |e| e.accessible_role() == Some(role))
    }

    /// Of one of these types, or made from one.
    pub fn of_type(&self, names: &[&str]) -> impl Iterator<Item = &ElementHandle> {
        self.0.iter().filter(|e| {
            let is = |name: SharedString| names.contains(&name.as_str());
            e.type_name().is_some_and(is) || e.bases().is_some_and(|mut b| b.any(is))
        })
    }
}

pub fn with_role(app: &Desk, role: AccessibleRole) -> Vec<ElementHandle> {
    Seen::now(app).with_role(role).cloned().collect()
}

/// Everything that can be used now.
pub fn controls(app: &Desk) -> Vec<Control> {
    controls_in(&Seen::now(app))
}

fn controls_in(seen: &Seen) -> Vec<Control> {
    let roles = [
        AccessibleRole::Button,
        AccessibleRole::Tab,
        AccessibleRole::Switch,
        AccessibleRole::TextInput,
        AccessibleRole::Slider,
    ];
    let mut found: Vec<Control> = vec![];
    for e in roles.into_iter().flat_map(|r| seen.with_role(r)) {
        // The search finds an element once for every component that it is part of; only one of them
        // answers with a name.
        let Some(name) = e.accessible_label() else {
            continue;
        };
        let part = |id: &str| seen.0.iter().find(|e| e.id().is_some_and(|i| i == id));
        let handle = if e.type_name().is_some_and(|t| t == "Ruler") {
            // Its steps are controls of their own, so what the keyboard has of it is the handle.
            part("Ruler::handle")
        } else if e.id().is_some_and(|id| id == "Logs::lines") {
            // The text may be longer than what is in sight.
            part("Logs::in-sight")
        } else {
            None
        };
        let control = Control {
            name: name.into(),
            at: rect(handle.unwrap_or(e)),
        };
        assert!(!control.name.is_empty(), "without a name: {control:?}");
        if e.accessible_enabled() != Some(false) && !found.contains(&control) {
            found.push(control);
        }
    }
    found
}

pub fn drawing_origin(app: &Desk) -> [f32; 2] {
    let drawing = ElementHandle::find_by_element_id(&app.window, "MouseDrawing::area");
    let [x, y, ..] = rect(&{ drawing }.next().unwrap());
    [x, y]
}

/// The one ring there is. It surrounds what has the keyboard.
fn ring(app: &Desk) -> Option<[f32; 4]> {
    ring_in(&Seen::now(app))
}

fn ring_in(seen: &Seen) -> Option<[f32; 4]> {
    let mut rings = seen.of_type(&["Ring"]);
    let ring = rect(rings.next()?);
    assert!(rings.next().is_none(), "two rings");
    Some(ring)
}

fn surrounds(ring: [f32; 4], control: &Control) -> bool {
    let [x, y, width, height] = control.at;
    let [ring_x, ring_y, ring_width, ring_height] = ring;
    x >= ring_x - 0.5
        && y >= ring_y - 0.5
        && x + width <= ring_x + ring_width + 0.5
        && y + height <= ring_y + ring_height + 0.5
}

pub fn focused(app: &Desk) -> Option<Control> {
    focused_in(&Seen::now(app))
}

fn focused_in(seen: &Seen) -> Option<Control> {
    let ring = ring_in(seen)?;
    // One that is scrolled away can be there too, but not in the middle of the ring.
    let middle = |[x, y, width, height]: [f32; 4]| [x + width / 2., y + height / 2.];
    let off = |c: &Control| {
        let ([ax, ay], [bx, by]) = (middle(ring), middle(c.at));
        (ax - bx).hypot(ay - by)
    };
    let found = controls_in(seen).into_iter().filter(|c| surrounds(ring, c));
    let found = found.min_by(|a, b| off(a).total_cmp(&off(b)));
    Some(found.expect("a ring around nothing"))
}

fn mice() -> [MouseState; 3] {
    [
        demo::unknown("Mouse", 5),
        demo::unknown("Mouse", 11),
        // As many as a mouse on the generic path can have.
        demo::unknown(crate::scenes::LONG, 16),
    ]
}

/// One of so many parts of all scenes, from 1.
fn part(i: usize, of: usize) -> &'static [Scene] {
    &ALL[ALL.len() * (i - 1) / of..ALL.len() * i / of]
}

// In parts, because each window takes its time and they run side by side.
#[test]
fn the_keyboard_reaches_every_control_1() {
    the_keyboard_reaches_all_of(part(1, 9));
}

#[test]
fn the_keyboard_reaches_every_control_2() {
    the_keyboard_reaches_all_of(part(2, 9));
}

#[test]
fn the_keyboard_reaches_every_control_3() {
    the_keyboard_reaches_all_of(part(3, 9));
}

#[test]
fn the_keyboard_reaches_every_control_4() {
    the_keyboard_reaches_all_of(part(4, 9));
}

#[test]
fn the_keyboard_reaches_every_control_5() {
    the_keyboard_reaches_all_of(part(5, 9));
}

#[test]
fn the_keyboard_reaches_every_control_6() {
    the_keyboard_reaches_all_of(part(6, 9));
}

#[test]
fn the_keyboard_reaches_every_control_7() {
    the_keyboard_reaches_all_of(part(7, 9));
}

#[test]
fn the_keyboard_reaches_every_control_8() {
    the_keyboard_reaches_all_of(part(8, 9));
}

#[test]
fn the_keyboard_reaches_every_control_9() {
    the_keyboard_reaches_all_of(part(9, 9));
}

fn the_keyboard_reaches_all_of(scenes: &[Scene]) {
    for scene in scenes {
        let place = scene.name;
        let app = scene.open(SMALL, 1.0);
        // Arrow keys move in a menu; see `a_profile_is_chosen_with_the_keyboard`.
        if app.page().get_profile_menu_is_open() {
            continue;
        }
        let hand = Hand { app, clicks: 0 };
        let mut left = controls(&hand.app);
        // Only the notice that says to close the window.
        if left.is_empty() {
            assert_eq!(place, "service-other-version-still");
            continue;
        }
        let scrolls = !scrolled_away(&hand.app).is_empty();
        let by_name = |seen: &Seen, left: &mut Vec<Control>| {
            let reached = focused_in(seen).expect("there is a ring");
            let place = left.iter().position(|c| c.name == reached.name);
            place.map(|i| left.swap_remove(i));
        };
        let mut first = None;
        // Until the round is complete.
        for _ in 0..120 {
            hand.key(Key::Tab);
            if scrolls {
                mock_elapsed_time(Duration::from_secs(1));
            }
            let seen = Seen::now(&hand.app);
            let ring = ring_in(&seen).unwrap_or_else(|| panic!("{place}: no ring"));
            if first == Some(ring) {
                break;
            }
            first.get_or_insert(ring);
            let count = left.len();
            left.retain(|c| !surrounds(ring, c));
            // What the keyboard reaches may have moved into sight.
            if scrolls && left.len() == count {
                by_name(&seen, &mut left);
            }
            // One stop, and the arrow keys go through the rest of it.
            let (names, macros) = (hand.page().get_names(), hand.page().get_macros());
            let keys = hand.page().get_keys();
            let is_name = |c: &Control| {
                { slint::Model::iter(&names).chain(slint::Model::iter(&macros)) }
                    .map(|n| n.name)
                    .chain(slint::Model::iter(&keys).map(|k| k.name))
                    .any(|name| name == c.name)
            };
            for key in [Key::UpArrow, Key::DownArrow] {
                let mut here = focused_in(&Seen::now(&hand.app)).filter(is_name);
                while let Some(name) = here.take() {
                    left.retain(|c| c.name != name.name);
                    hand.key(key);
                    mock_elapsed_time(Duration::from_secs(1));
                    here = focused(&hand.app).filter(|c| *c != name);
                }
            }
            // A page that has moved has its first ring elsewhere.
            if scrolls && left.is_empty() {
                break;
            }
        }
        // What has moved may have been where another one was, or have ended the round too early. Asking
        // for the name each time is sure, but takes seconds, so it is only for those.
        for _ in 0..120 {
            if !scrolls || left.is_empty() {
                break;
            }
            hand.key(Key::Tab);
            mock_elapsed_time(Duration::from_secs(1));
            by_name(&Seen::now(&hand.app), &mut left);
        }
        assert_eq!(left, [], "{place}: not reached");
    }
}

/// In the smallest window a page scrolls, and the keyboard brings along what it reaches.
#[test]
fn nothing_that_the_keyboard_reaches_is_out_of_sight() {
    brings_into_sight("pointer-options");
}

#[test]
fn no_button_that_the_keyboard_reaches_is_out_of_sight() {
    brings_into_sight("long-names-wrong");
}

fn brings_into_sight(scene: &str) {
    let scene = ALL.iter().find(|s| s.name == scene).unwrap();
    // The sidebar is folded in one of them.
    let name = |c: Control| c.name.replace("Hide sidebar", "Show sidebar");
    let names =
        |hand: &Hand| -> Vec<String> { controls(&hand.app).into_iter().map(name).collect() };
    let [smallest, large] = [SMALLEST, LARGE].map(|size| Hand {
        app: scene.open(size, 1.0),
        clicks: 0,
    });
    let mut left = names(&large);
    let seen = names(&smallest);
    assert!(left.iter().any(|name| !seen.contains(name)), "it all fits");
    for _ in 0..left.len() {
        smallest.key(Key::Tab);
        // It moves there softly.
        mock_elapsed_time(Duration::from_secs(1));
        let seen = Seen::now(&smallest.app);
        let (here, hidden) = (focused_in(&seen).unwrap(), scrolled_away_in(&seen));
        assert!(!hidden.contains(&here.at), "cut off: {here:?}");
        left.retain(|name| *name != here.name);
    }
    assert!(left.is_empty(), "not reached: {left:?}");
}

#[test]
fn a_long_list_follows_the_keyboard() {
    let hand = Hand::new(g502());
    hand.page().invoke_open(BACK);
    hand.app.settle();
    let list = ElementHandle::find_by_element_type_name(&hand.app.window, "Offers");
    let [_, top, _, height] = rect(&{ list }.next().unwrap());
    let choices = hand.app.view().choices();
    let choices: Vec<_> = choices.into_iter().filter(|c| !c.is_heading).collect();
    assert!(choices.len() > 40);
    // The first one is what it does now. The second has the keyboard already.
    hand.tab_to(&choices[1].name);
    for _ in &choices[2..] {
        hand.key(Key::Tab);
        mock_elapsed_time(Duration::from_secs(1));
        let [_, y, _, row] = ring(&hand.app).unwrap();
        assert!(y >= top - 0.5 && y + row <= top + height + 0.5);
    }
    let last = choices.last().unwrap();
    assert_eq!(focused(&hand.app).unwrap().name, last.name);
}

/// The table of `agents/window.md`.
#[test]
fn no_task_takes_more_clicks_than_allowed() {
    count_clicks_beside(g502(), None);
}

#[test]
fn no_task_takes_more_clicks_with_any_other_mouse() {
    count_clicks_beside(demo::unknown("Mouse", 5), None);
}

/// With this touchpad, too.
pub fn count_clicks_beside(mouse: MouseState, touchpad: Option<TouchpadState>) {
    let name = mouse.mouse.name.clone();
    // From the window as it opens, with the pointer alone.
    let begin = || {
        let host = with_mouse(mouse.clone());
        if let Some(touchpad) = &touchpad {
            host.plug_touchpad(touchpad.clone());
        }
        Hand::at(host)
    };
    // See battery, speed and whether it is there: 0.
    let hand = begin();
    let (page, texts) = (hand.page(), with_role(&hand.app, AccessibleRole::Text));
    let is_there = |text: &str| {
        texts
            .iter()
            .filter_map(|t| t.accessible_label())
            .any(|l| l.contains(text))
    };
    assert!(is_there(&name) && is_there(&page.get_status()));
    assert_eq!(is_there("47% battery"), mouse.battery.is_some());
    assert!(!page.get_status().is_empty() && !page.get_speed().is_empty());

    // Another speed: 1. The old one again: Ctrl+Z.
    let mut hand = begin();
    let before = hand.page().get_speed();
    hand.click_ruler(0.75);
    assert_ne!(hand.page().get_speed(), before);
    assert_eq!(hand.clicks, 1);
    hand.with_control(false, "z");
    assert_eq!(hand.page().get_speed(), before);

    // A likely action: 2. Back to the default: 2. On the drawing and on the label.
    for on_drawing in [true, false] {
        let mut hand = begin();
        let button = |hand: &mut Hand, label: &str| {
            if on_drawing {
                hand.click_drawing("Back");
            } else {
                hand.click(label);
            }
        };
        button(&mut hand, "Back");
        hand.click("Copy");
        assert_eq!((hand.does("Back").as_str(), hand.clicks), ("Copy", 2));
        hand.click("Close");
        hand.clicks = 0;
        button(&mut hand, "Back, Copy");
        // The first line, "Default".
        hand.click("Back");
        assert_eq!((hand.does("Back").as_str(), hand.clicks), ("Back", 2));
    }

    // The wheel as on Windows: 2.
    let mut hand = begin();
    hand.click("Wheel click");
    hand.click("Drag to scroll");
    assert_eq!(hand.does("Wheel click"), "Drag to scroll");
    assert_eq!(hand.clicks, 2);

    // Lights off: 2.
    if mouse.mouse.capabilities.lights.is_some() {
        let mut hand = begin();
        hand.click("Lighting");
        hand.click("Off");
        assert_eq!(hand.own().lighting.unwrap().effect, LightEffect::Off);
        assert_eq!(hand.clicks, 2);
    }

    // Save all settings to a file: 2. Use those of a file: 3. The person chooses it in between.
    let folder = ratonera_sim::temp::folder("ui-clicks");
    std::fs::create_dir_all(&folder).unwrap();
    let mut hand = begin();
    *hand.app.service.chosen.borrow_mut() = Ok(Some(folder.join("mine.toml")));
    hand.click("Settings");
    hand.click("Save settings to a file");
    assert!(hand.page().get_file_said().starts_with("Saved as"));
    assert_eq!(hand.clicks, 2);
    hand.click("Show DPI on screen");
    hand.key(Key::Escape);
    hand.clicks = 0;
    hand.click("Settings");
    hand.click("Load settings from a file");
    hand.click("Load settings");
    assert!(hand.app.service.saved().on_screen);
    assert_eq!(hand.clicks, 3);
    std::fs::remove_dir_all(folder).unwrap();

    // Record a macro on a button: 3.
    let mut hand = begin();
    hand.click_drawing("Forward");
    hand.click("Record macro");
    hand.app.key(30, true, 0);
    hand.app.key(30, false, 50);
    hand.click("Stop");
    assert_eq!(
        (hand.does("Forward").as_str(), hand.clicks),
        ("Recording 1", 3)
    );

    // The game that was just played gets a profile: 3.
    let mut hand = begin();
    hand.app.service.host.in_front("deep.exe", "Deep Rock");
    hand.app.settle();
    hand.click("Profile");
    hand.click("New profile");
    hand.click("Add Deep Rock");
    let names: Vec<String> = hand
        .app
        .view()
        .profiles()
        .into_iter()
        .map(|p| p.name)
        .collect();
    assert_eq!((&*names[1], hand.clicks), ("Deep Rock", 3));

    // Another profile, from the page of the mouse: 2. Back again: 2.
    hand.page().invoke_open_card(0);
    hand.app.settle();
    hand.clicks = 0;
    hand.click("Profile");
    hand.click("Desktop");
    assert_eq!(active_profile(&hand.page()), "Desktop");
    assert_eq!(
        (hand.page().get_middle(), hand.clicks),
        (Middle::Buttons, 2)
    );
    hand.click("Profile");
    hand.click("Deep Rock");
    assert_eq!(
        (active_profile(&hand.page()), hand.clicks),
        ("Deep Rock".into(), 4)
    );

    // A mouse as it was before: 2, because it is asked once.
    let mut hand = begin();
    hand.click_ruler(0.75);
    hand.clicks = 0;
    let speed = hand.page().get_speed();
    hand.click("Reset this mouse");
    assert_eq!(hand.page().get_speed(), speed);
    let short = name.replace("Logitech ", "");
    hand.click(&format!("Reset {short}"));
    assert_eq!(hand.app.done(), format!("{name} reset"));
    assert_eq!((hand.app.service.config(FIRST), hand.clicks), (None, 2));

    // A mouse that nobody knows gets its names and places: 2, and one press for each button.
    if mouse.described_by == DescribedBy::Nobody {
        let mut hand = begin();
        hand.click("Set up buttons");
        for code in [BTN_LEFT, BTN_LEFT + 1, BTN_LEFT + 2] {
            for down in [true, false] {
                let button = ButtonId::Linux(code);
                hand.app.service.host.button(FIRST, &button, down);
                hand.app.settle();
            }
        }
        hand.click("Done");
        let added = format!("{name} set up");
        assert_eq!((&*hand.app.done(), hand.clicks), (&*added, 2));
    }

    // What is wrong and has one repair: 1.
    let mut hand = begin();
    hand.app.stop_service();
    hand.click("Start");
    assert_eq!(
        (hand.page().get_middle(), hand.clicks),
        (Middle::Buttons, 1)
    );
    let host = &hand.app.service.host;
    host.edit(FIRST, |m| m.link = Link::NoPermission);
    hand.app.settle();
    hand.click("Allow");
    assert_eq!((hand.app.view().troubles(), hand.clicks), (vec![], 2));

    // The first start ever asks for nothing.
    let host = FakeHost::new();
    host.plug(mouse);
    let hand = Hand::at(host);
    assert_eq!(hand.page().get_middle(), Middle::Buttons);
    assert!(hand.app.view().troubles().is_empty());
}

/// A button that does not respond, without a problem that anybody has found.
#[test]
fn a_mouse_can_be_reconnected() {
    let mut hand = Hand::new(g502());
    hand.app.service.asked.take();
    hand.click("Refresh");
    assert_eq!(hand.clicks, 1);
    let reconnect = Request::Repair(Repair::Fix(Fix::Reconnect(FIRST)));
    assert!(hand.app.service.asked.take().contains(&reconnect));
    assert_eq!(hand.page().get_said(), "");
}

/// The badge that the licence of Slint asks for is in the README; see `packaging/check-release.sh`.
#[test]
fn the_window_says_what_it_is_made_with() {
    let mut hand = Hand::at(with_mouse(g502()));
    hand.click("Settings");
    let texts = with_role(&hand.app, AccessibleRole::Text);
    let mut texts = texts.iter().filter_map(|t| t.accessible_label());
    assert!(texts.any(|t| t.contains("Made with Slint")));
}

/// The switches say what they are and what they are set to.
#[test]
fn starting_with_the_system_is_a_switch() {
    let mut hand = Hand::at(with_mouse(g502()));
    let is_on = |hand: &Hand| {
        let switches = with_role(&hand.app, AccessibleRole::Switch);
        let name = "Start when the computer turns on";
        let mut found =
            { switches.iter() }.filter(|s| s.accessible_label().is_some_and(|l| l == name));
        found.next().expect("it is there").accessible_checked()
    };
    hand.click("Settings");
    assert_eq!(is_on(&hand), Some(true));
    hand.click("Start when the computer turns on");
    assert_eq!(is_on(&hand), Some(false));
    let state = hand.app.service.look().state;
    assert_eq!((state.starts_with_system, hand.clicks), (Some(false), 2));
    hand.tab_to("Start when the computer turns on");
    hand.key(" ");
    assert_eq!(is_on(&hand), Some(true));
}

/// It lights up on the drawing while it is held, and does its work.
#[test]
fn a_press_on_the_mouse_shows_which_button_it_is() {
    let hand = Hand::at(in_our_hands(g502()));
    hand.page().invoke_open_card(0);
    hand.app.settle();
    let held = |hand: &Hand| -> Vec<String> {
        let buttons = hand.page().get_buttons();
        let held = slint::Model::iter(&buttons).filter(|b| b.held);
        held.map(|b| b.name.into()).collect()
    };
    let ink = hand.app.window.global::<Theme>().get_ink();
    let inked = |hand: &Hand| {
        let image = hand.app.window.window().take_snapshot().unwrap();
        let is = |p: &&slint::Rgba8Pixel| Color::from_rgb_u8(p.r, p.g, p.b) == ink;
        image.as_slice().iter().filter(is).count()
    };
    let before = inked(&hand);
    let host = &hand.app.service.host;
    host.button(FIRST, &"dpi_shift".into(), true);
    hand.app.settle();
    assert_eq!(held(&hand), ["Thumb button"]);
    assert!(inked(&hand) > before + 100);
    assert_eq!(hand.page().get_selected(), -1, "nothing is selected");
    host.button(FIRST, &"dpi_shift".into(), false);
    hand.app.settle();
    assert_eq!((held(&hand), inked(&hand)), (vec![], before));
    // Another window is in front.
    hand.app.set_keyboard(false);
    hand.app.settle();
    host.button(FIRST, &"back".into(), true);
    hand.app.settle();
    assert_eq!(held(&hand), [""; 0]);
    assert_eq!(host.presses().len(), 3, "each has done its work");
}

/// Half a second without an answer is said; a quick answer never flickers.
#[test]
fn a_slow_service_is_mentioned() {
    let hand = Hand::new(g502());
    let faster = |hand: &Hand| {
        hand.page().invoke_change_speed(true);
        hand.app.settle();
    };
    faster(&hand);
    mock_elapsed_time(Duration::from_secs(1));
    assert_eq!(hand.app.done(), "DPI set to 1600");
    hand.app.service.is_late.set(true);
    faster(&hand);
    assert_eq!(hand.page().get_speed(), "2000", "shown at once");
    mock_elapsed_time(Duration::from_millis(450));
    assert_eq!(hand.app.done(), "", "nobody claims it yet");
    mock_elapsed_time(Duration::from_millis(100));
    let said = hand.page().get_said();
    assert!(said.starts_with("Waiting for"), "{said}");
    hand.app.service.is_late.set(false);
    hand.app.settle();
    assert_eq!(hand.app.done(), "DPI set to 2000");
}

/// It asks first, in the same place, and Return twice is no.
#[test]
fn a_question_works_with_the_keyboard() {
    let hand = Hand::in_scene("in-a-game");
    let button = "Reset this mouse";
    hand.page().invoke_change_speed(true);
    hand.app.settle();
    let before = hand.page().get_speed();
    let here = |hand: &Hand| focused(&hand.app).unwrap().name;
    for no in [Key::Return, Key::Escape] {
        hand.tab_to(button);
        hand.key(Key::Return);
        assert_eq!(here(&hand), "Cancel");
        hand.key(no);
        assert_eq!(hand.page().get_question(), Question::Nothing);
        assert_eq!(
            (here(&hand), hand.page().get_speed()),
            (button.into(), before.clone())
        );
    }
    hand.key(Key::Return);
    // How far it goes is in sight.
    let texts = with_role(&hand.app, AccessibleRole::Text).into_iter();
    let mut texts = texts.filter_map(|e| e.accessible_label());
    assert!(texts.any(|text| text == "In all profiles"));
    hand.tab_to("Reset G502 X PLUS");
    hand.key(Key::Return);
    assert_ne!(hand.page().get_speed(), before);
}

/// One key opens them from anywhere, and the arrow keys go through them.
#[test]
fn a_profile_is_chosen_with_the_keyboard() {
    let hand = Hand::in_scene("in-a-game");
    let here = |hand: &Hand| focused(&hand.app).unwrap().name;
    for close in [Key::Escape, Key::Tab] {
        hand.with_control(false, "p");
        assert!(hand.page().get_profile_menu_is_open());
        // Past the active one, which cannot be chosen.
        assert_eq!(here(&hand), "Desktop");
        hand.key(Key::DownArrow);
        assert_eq!(here(&hand), "Manage profiles...");
        hand.key(Key::DownArrow);
        assert_eq!(here(&hand), "Desktop");
        hand.key(Key::UpArrow);
        assert_eq!(here(&hand), "Manage profiles...");
        hand.key(close);
        assert!(!hand.page().get_profile_menu_is_open());
        assert_eq!(here(&hand), "Profile", "on the button that opens it");
    }
    hand.key(Key::Return);
    assert_eq!(here(&hand), "Desktop");
    hand.key(Key::Return);
    assert_eq!(active_profile(&hand.page()), "Desktop");
    assert_eq!(here(&hand), "Profile");
    hand.key(Key::Return);
    assert_eq!(here(&hand), "Factorio");
    hand.key(Key::Return);
    assert_eq!(active_profile(&hand.page()), "Factorio");
    assert_eq!(here(&hand), "Profile");
    // The button is on their page too, and keeps the keyboard.
    hand.key(Key::Return);
    hand.key(Key::UpArrow);
    hand.key(Key::Return);
    assert_eq!(hand.page().get_middle(), Middle::Profiles);
    assert_eq!(here(&hand), "Profile");
}

/// Two clicks on the button are one that opens it and one that closes it; the second click of a
/// double click does neither, and chooses nothing.
#[test]
fn a_double_click_on_the_profile_only_opens_the_menu() {
    let mut hand = Hand::in_scene("in-a-game");
    let button = controls(&hand.app)
        .into_iter()
        .find(|c| c.name == "Profile");
    let [x, y, width, height] = button.unwrap().at;
    let at = [x + width / 2., y + height / 2.];
    hand.click_at(at[0], at[1]);
    hand.click_again_at(at[0], at[1]);
    assert!(hand.page().get_profile_menu_is_open());
    assert_eq!(active_profile(&hand.page()), "Factorio");
    // The active one is no button.
    let names: Vec<_> = controls(&hand.app).into_iter().map(|c| c.name).collect();
    assert!(!names.contains(&"Factorio".to_string()), "{names:?}");
    // A click beside it closes it, and does nothing else.
    let speed = hand.page().get_speed();
    hand.click_ruler(0.9);
    assert!(!hand.page().get_profile_menu_is_open());
    assert_eq!(hand.page().get_speed(), speed);
}

/// A game gets a profile, is used, and goes again.
#[test]
fn profiles_work_with_the_keyboard() {
    let hand = Hand::at(with_mouse(g502()));
    let profiles = |hand: &Hand| hand.app.service.saved().profiles.len();
    let here = |hand: &Hand| focused(&hand.app).unwrap().name;
    hand.tab_to("Profile");
    hand.key(Key::Return);
    assert_eq!(hand.page().get_middle(), Middle::Profiles);
    hand.tab_to("New profile");
    hand.key(Key::Return);
    assert_eq!(here(&hand), "Add Factorio");
    hand.tab_to("Search apps");
    for letter in ["h", "o", "l"] {
        hand.key(letter);
    }
    hand.key(Key::Return);
    assert_eq!(hand.app.service.saved().profiles[1].name, "Hollow Knight");
    assert_eq!(hand.page().get_panel(), PanelKind::Closed);
    hand.tab_to("Activate Hollow Knight");
    hand.key(Key::Return);
    assert_eq!(hand.app.view().profile_name(), "Hollow Knight");
    // That is no button any more.
    let add = "Add another app to Hollow Knight";
    assert_eq!(here(&hand), add);
    hand.key(Key::Return);
    assert_eq!(here(&hand), "Add Factorio");
    hand.key(Key::Escape);
    assert_eq!(here(&hand), add);
    // It is asked once, and Return twice is no.
    hand.tab_to("Remove Hollow Knight");
    hand.key(Key::Return);
    assert_eq!(here(&hand), "Cancel");
    hand.key(Key::Return);
    assert_eq!(
        (here(&hand), profiles(&hand)),
        ("Remove Hollow Knight".into(), 2)
    );
    hand.key(Key::Return);
    hand.tab_to("Remove Hollow Knight");
    hand.key(Key::Return);
    assert_eq!((here(&hand), profiles(&hand)), ("New profile".into(), 1));
    hand.with_control(false, "z");
    assert_eq!(profiles(&hand), 2);
}

/// By hand, from the question to Ctrl+Z.
#[test]
fn the_settings_of_a_file_are_used() {
    let mut hand = Hand::in_scene("settings-from-a-file");
    let before = hand.app.service.saved();
    hand.click("Load settings");
    let now = hand.app.service.saved();
    assert_eq!((now.profiles.len(), now.macros.len()), (4, 2));
    hand.click("Show DPI on screen");
    assert!(!hand.app.service.saved().on_screen);
    hand.with_control(false, "z");
    hand.with_control(false, "z");
    assert_eq!(hand.app.service.saved(), before);
}

/// What is written small beside a name is read too, but is not part of the name.
#[test]
fn hints_are_read_after_the_name() {
    for (scene, name, hint) in [
        ("add-program", "Add Deep Rock Galactic", "Last used"),
        (
            "panel-wheel",
            "Middle click",
            "Default. Pastes selection, opens links in a new tab",
        ),
        // The words of a tooltip.
        ("settings", "Reset all mice", "Profiles and macros stay"),
        (
            "settings-reset-speed-of-all",
            "Reset all mice",
            "Also the pointer speed of all mice. Profiles and macros stay",
        ),
        ("in-a-game", "Profile", "Factorio"),
    ] {
        let rows = with_role(&Hand::in_scene(scene).app, AccessibleRole::Button);
        let named = |r: &&ElementHandle| r.accessible_label().is_some_and(|l| l == name);
        let mut hints = rows
            .iter()
            .filter(named)
            .filter_map(|r| r.accessible_description());
        assert!(hints.any(|h| h == hint), "{name}");
    }
    let hand = Hand::in_scene("in-a-game");
    hand.page().invoke_open_profiles();
    hand.app.settle();
    let rows = with_role(&hand.app, AccessibleRole::Button);
    let now = rows
        .iter()
        .filter(|r| r.accessible_item_selected() == Some(true));
    let now: Vec<_> = now.filter_map(|r| r.accessible_label()).collect();
    assert!(now.iter().any(|n| n == "Factorio"), "{now:?}");
    assert!(!now.iter().any(|n| n == "Desktop"), "{now:?}");
}

/// Few words on the page and the rest beside the pointer: after a moment, where there is room, and
/// gone with the pointer or the click.
#[test]
fn a_tooltip_says_what_a_thing_does() {
    let mut hand = Hand::new(g502());
    let tip = |hand: &Hand| {
        let tip = hand.app.window.global::<Tip>();
        tip.get_shown().then(|| tip.get_text().to_string())
    };
    let over = |hand: &Hand, name: &str| {
        let all = controls(&hand.app);
        let [x, y, width, height] = all.iter().find(|c| c.name == name).unwrap().at;
        let position = LogicalPosition::new(x + width / 2., y + height / 2.);
        hand.send(WindowEvent::PointerMoved { position });
    };
    over(&hand, "Refresh");
    assert_eq!(tip(&hand), None, "not at once");
    mock_elapsed_time(Duration::from_millis(600));
    assert_eq!(tip(&hand).unwrap(), "Refresh", "a button without words");
    let shown = ElementHandle::find_by_element_type_name(&hand.app.window, "TipBox").next();
    let [x, y, width, height] = rect(&shown.expect("it is drawn"));
    assert!(x >= 0. && y >= 0. && x + width <= 880. && y + height <= 600.);
    // Which button a label belongs to.
    let label = "Button behind the wheel, Next stored profile";
    over(&hand, label);
    assert_eq!(tip(&hand), None);
    mock_elapsed_time(Duration::from_millis(600));
    assert_eq!(tip(&hand).unwrap(), "Button behind the wheel");
    // Where the label says it already, there is nothing to add.
    over(&hand, "DPI down");
    mock_elapsed_time(Duration::from_millis(600));
    assert_eq!(tip(&hand), None);
    hand.click(label);
    mock_elapsed_time(Duration::from_secs(1));
    assert_eq!(tip(&hand), None, "whoever clicks knows");
    // With the keyboard, at once.
    hand.tab_to("Record macro");
    assert_eq!(tip(&hand).unwrap(), "Several keys, one after another");
    hand.key(Key::Return);
    assert_eq!(tip(&hand), None, "it is gone with its button");
}

/// Nothing says twice what it is.
#[test]
fn no_tooltip_repeats_its_name() {
    for scene in ALL {
        let app = scene.open(SMALL, 1.0);
        for e in Seen::now(&app).with_role(AccessibleRole::Button) {
            let (Some(name), Some(tip)) = (e.accessible_label(), e.accessible_description()) else {
                continue;
            };
            // A label begins with the name of its button, for those who do not see the line.
            assert!(name != tip, "{}: {name}", scene.name);
        }
    }
}

/// The button of a notice has it, and goes with the notice.
#[test]
fn the_keyboard_outlives_a_notice() {
    let hand = Hand::new(g502());
    hand.app.stop_service();
    hand.key(Key::Return);
    assert_eq!(hand.page().get_middle(), Middle::Buttons);
    hand.with_control(false, "p");
    assert_eq!(hand.page().get_middle(), Middle::Profiles);
    assert_eq!(focused(&hand.app).unwrap().name, "Profile");
}

/// Whatever was opened, clicked or taken away before: Esc goes back to the device, one step at a
/// time.
#[test]
fn the_keyboard_is_never_lost() {
    the_keyboard_works_after(part(1, 3));
}

#[test]
fn the_keyboard_is_never_lost_2() {
    the_keyboard_works_after(part(2, 3));
}

#[test]
fn the_keyboard_is_never_lost_3() {
    the_keyboard_works_after(part(3, 3));
}

fn the_keyboard_works_after(scenes: &[Scene]) {
    for scene in scenes {
        let app = scene.open(SMALL, 1.0);
        let hand = Hand { app, clicks: 0 };
        // There is nothing but its notice.
        if scene.name.starts_with("service-") {
            continue;
        }
        hand.key(Key::Escape);
        // Esc may come from a button of the mouse while those are looked for.
        if hand.page().get_finds() != Finds::Nothing {
            hand.tab_to("Cancel");
            hand.key(Key::Return);
        }
        for _ in 0..4 {
            hand.key(Key::Escape);
        }
        let page = hand.page();
        let end = (page.get_middle(), page.get_panel());
        assert_eq!(end.1, PanelKind::Closed, "{}", scene.name);
        assert!(!page.get_profile_menu_is_open(), "{}", scene.name);
        assert_eq!(page.get_question(), Question::Nothing, "{}", scene.name);
        let is_device = ![Middle::Settings, Middle::Profiles].contains(&end.0);
        assert!(is_device, "{}", scene.name);
    }
}

/// What had the keyboard is gone with its own click, or with the page. Then Esc and the shortcuts
/// have to work all the same.
#[test]
fn the_keyboard_outlives_what_had_it() {
    let gone = |scene: &str, name: &str| {
        let hand = Hand::in_scene(scene);
        hand.tab_to(name);
        hand.key(Key::Return);
        hand
    };
    // Where there is a place to go on from, it is there.
    for (scene, name, next) in [
        ("panel", "Forward", "Copy"),
        ("panel", "Close", "Forward, Copy"),
        ("panel-press-key", "Cancel", "Copy"),
        ("profile-add-app", "Close", "Add another app to Work"),
        ("add-program", "Close", "New profile"),
        (
            "settings-from-a-file",
            "Cancel",
            "Load settings from a file",
        ),
        (
            "settings-from-a-file",
            "Load settings",
            "Load settings from a file",
        ),
        ("pointer-options-little", "Close", "Polling rate"),
        ("pointer-options-add", "Add step", "2400"),
        ("lights-options", "Close", "Custom color"),
        ("profile-remove", "Remove Factorio", "New profile"),
        ("macros-delete", "Cancel", "Delete Build a wall"),
        ("macros-delete", "Delete Build a wall", "Reload and heal"),
        ("settings-reset-all", "Cancel", "Reset all mice"),
        ("settings-reset-all", "Reset all mice", "Settings"),
        (
            "settings-stopped",
            "Start Ratonera service",
            "Stop Ratonera service",
        ),
        (
            "settings",
            "Stop Ratonera service",
            "Start Ratonera service",
        ),
        (
            "settings-paused",
            "Resume Ratonera service",
            "Stop Ratonera service",
        ),
        ("logs", "Close", "View logs"),
        ("second-first", "Cancel", "Default"),
        ("second-first", "Hold Back, Back", "Change what to hold"),
        ("second-change", "Cancel", "Change what to hold"),
        ("second-key", "Remove F8", "Change what to hold"),
        ("second", "Remove Button behind the wheel", "Default"),
        ("profiles-chosen", "Activate Desktop", "New profile"),
    ] {
        let hand = gone(scene, name);
        assert_eq!(
            focused(&hand.app).map(|c| c.name).as_deref(),
            Some(next),
            "{scene}: {name}"
        );
    }
    for (scene, name) in [("program-not-started", "OK"), ("placing", "Cancel")] {
        let hand = gone(scene, name);
        hand.with_control(false, "p");
        assert_eq!(
            hand.page().get_middle(),
            Middle::Profiles,
            "{scene}: {name}"
        );
        assert_eq!(
            focused(&hand.app).unwrap().name,
            "Profile",
            "{scene}: {name}"
        );
    }
    // One that nothing has taken is not for whoever has the name later.
    let hand = Hand::in_scene("buttons");
    let focus = hand.app.window.global::<Focus>();
    focus.set_back("gone".into());
    hand.page().invoke_open(3);
    hand.app.settle();
    assert_eq!(focus.get_back(), "");

    let hand = Hand::new(g502());
    for (page, at) in [("2", 1), ("3", 2), ("1", 0)] {
        hand.with_control(false, page);
        assert_eq!(hand.page().get_tab(), at);
    }
}

/// From anywhere with the keyboard; the other way is the icon.
#[test]
fn one_key_quits() {
    let hand = Hand::new(g502());
    assert!(!hand.app.quits());
    hand.with_control(false, "q");
    assert!(hand.app.quits());
}

/// Nobody knows then which devices and profiles there are, so none is said to be missing. What is
/// left works, and with the pointer too.
#[test]
fn without_a_service_nothing_is_claimed() {
    let mut hand = Hand::new(g502());
    let names =
        |hand: &Hand| -> Vec<String> { controls(&hand.app).into_iter().map(|c| c.name).collect() };
    assert!(names(&hand).contains(&"Profile".into()));
    hand.app.stop_service();
    assert_eq!(names(&hand), ["Show sidebar", "Settings", "Start"]);
    let seen = Seen::now(&hand.app);
    let words = seen.with_role(AccessibleRole::Text);
    let words: Vec<_> = words.filter_map(|t| t.accessible_label()).collect();
    for word in ["No devices", "Devices", "Profile", "Desktop"] {
        assert!(!words.iter().any(|w| w == word), "{words:?}");
    }
    hand.click("Settings");
    let left = [
        "Show sidebar",
        "Settings",
        "Start Ratonera service",
        "View logs",
    ];
    assert_eq!(names(&hand), left);
    hand.with_control(false, "p");
    assert_eq!(names(&hand), left, "there are no profiles to show");
    hand.click("Start Ratonera service");
    assert!(names(&hand).contains(&"Stop Ratonera service".into()));
}

/// Nothing behind the sidebar that lies over the page can be used, and a click beside it only closes
/// it. So do Esc, and Tab at its end.
#[test]
fn a_click_beside_the_sidebar_closes_it() {
    let mut hand = Hand::new(g502());
    let speed = hand.page().get_speed();
    hand.click("Show sidebar");
    assert!(hand.page().get_sidebar_is_over());
    hand.click_ruler(0.9);
    assert!(!hand.page().get_sidebar_is_over());
    assert_eq!(hand.page().get_speed(), speed);
    hand.click_ruler(0.9);
    assert_ne!(hand.page().get_speed(), speed);
    let here = |hand: &Hand| focused(&hand.app).unwrap().name;
    for (at, key) in [
        ("Hide sidebar", Key::Escape),
        ("Settings", Key::Tab),
        ("Hide sidebar", Key::Backtab),
    ] {
        hand.tab_to("Show sidebar");
        hand.key(Key::Return);
        assert_eq!(here(&hand), "Hide sidebar");
        hand.tab_to(at);
        hand.key(key);
        assert!(!hand.page().get_sidebar_is_over());
        assert_eq!(here(&hand), "Show sidebar", "back where it was");
    }
    // It has done its work with a choice.
    hand.key(Key::Return);
    hand.click("Settings");
    assert!(!hand.page().get_sidebar_is_over());
    assert_eq!(hand.page().get_middle(), Middle::Settings);
}

/// What a screen reader says by itself, because it changes without the person going there.
#[test]
fn news_are_announced() {
    let hand = Hand::new(g502());
    let announced = |hand: &Hand| -> Vec<String> {
        let texts = ElementHandle::find_by_element_type_name(&hand.app.window, "Text");
        let live = texts.filter(|e| {
            let live = e.accessible_live_region();
            live.is_some_and(|l| l != i_slint_backend_testing::AccessibleLiveness::Off)
        });
        let words = live.filter_map(|e| e.accessible_label());
        words.map(|w| w.to_string()).collect()
    };
    hand.page().invoke_change_speed(true);
    hand.app.settle();
    assert!(announced(&hand).contains(&"DPI set to 1600".into()));
    hand.page().invoke_open(BACK);
    hand.page().invoke_press_key();
    assert!(announced(&hand).contains(&"Press a key".into()));
    let first = Hand::in_scene("second-first");
    let asks = "Hold to use second actions. Press a key or a mouse button now, or click a button on \
                the drawing.";
    assert!(announced(&first).contains(&asks.into()));
    hand.app.stop_service();
    let title = "Ratonera is not running".to_string();
    assert!(announced(&hand).contains(&title), "{:?}", announced(&hand));
}

#[test]
fn everything_works_without_a_pointer() {
    let hand = Hand::at(with_mouse(g502()));
    let speed = |hand: &Hand| hand.page().get_speed().to_string();
    hand.tab_to("G502 X PLUS");
    hand.key(Key::Return);
    assert_eq!(hand.page().get_middle(), Middle::Buttons);
    // The field: arrows, or a number.
    hand.tab_to("DPI");
    hand.key(Key::UpArrow);
    assert_eq!(speed(&hand), "1600");
    hand.with_control(false, "a");
    for letter in ["1", "7", "5", "0"] {
        hand.key(letter);
    }
    hand.key(Key::Return);
    assert_eq!(speed(&hand), "1750");
    hand.tab_to("Step 800 DPI");
    hand.key(Key::Return);
    assert_eq!(speed(&hand), "800");
    hand.with_control(false, "z");
    assert_eq!(speed(&hand), "1750");
    hand.with_control(true, "Z");
    assert_eq!(speed(&hand), "800");

    // The panel opens on its best choice; Esc goes back to where it was opened.
    hand.tab_to("Back");
    hand.key(Key::Return);
    assert_eq!(focused(&hand.app).unwrap().name, "Copy");
    hand.key(" ");
    assert_eq!(hand.does("Back"), "Copy");
    hand.key(Key::Escape);
    assert_eq!(hand.page().get_panel(), PanelKind::Closed);
    assert_eq!(focused(&hand.app).unwrap().name, "Back, Copy");
    hand.key(Key::Delete);
    assert_eq!(hand.does("Back"), "Back");

    // Search: type, Enter takes the first one.
    hand.tab_to("Forward");
    hand.key(Key::Return);
    hand.tab_to("Search actions");
    for letter in ["z", "o", "o", "m"] {
        hand.key(letter);
    }
    hand.key(Key::Return);
    assert_eq!(hand.does("Forward"), "Zoom in");
    hand.key(Key::Escape);

    // One key, and several.
    hand.tab_to("Back");
    hand.key(Key::Return);
    hand.tab_to("Assign key");
    hand.key(Key::Return);
    assert!(hand.app.key(63, true, 0) && hand.app.key(63, false, 10));
    hand.app.settle();
    assert_eq!(hand.does("Back"), "F5");
    hand.tab_to("Record macro");
    hand.key(Key::Return);
    hand.app.key(30, true, 0);
    hand.app.key(30, false, 80);
    // A short Esc belongs to the recording, a long one ends it.
    hand.app.key(1, true, 200);
    hand.app.key(1, false, 250);
    hand.app.key(1, true, 400);
    mock_elapsed_time(Duration::from_millis(900));
    assert_eq!(hand.page().get_panel(), PanelKind::Record);
    mock_elapsed_time(Duration::from_millis(200));
    assert_eq!(hand.page().get_panel(), PanelKind::Choose);
    hand.app.settle();
    let steps = &hand.app.service.saved().macros[0].steps;
    assert_eq!(steps.len(), 7, "A, Esc and three delays: {steps:?}");
}

/// The ring helps people who use the keyboard and would only disturb the others.
#[test]
fn the_ring_shows_only_for_the_keyboard() {
    let mut hand = Hand::new(g502());
    hand.click("Back");
    assert!(focused(&hand.app).is_none());
    hand.key(Key::Tab);
    assert!(focused(&hand.app).is_some());
    hand.click("Paste");
    assert!(focused(&hand.app).is_none());
}

/// What a list does not show now, because it is longer than its place.
pub fn scrolled_away(app: &Desk) -> Vec<[f32; 4]> {
    scrolled_away_in(&Seen::now(app))
}

fn scrolled_away_in(seen: &Seen) -> Vec<[f32; 4]> {
    let lists = seen.of_type(&["Choices", "Flickable", "Scroll"]);
    let hidden = lists.flat_map(|list| {
        let [_, top, _, height] = rect(list);
        let inside = list.query_descendants().find_all();
        let inside: Vec<_> = inside.iter().map(rect).collect();
        { inside.into_iter() }
            .filter(move |at| at[1] < top - 0.5 || at[1] + at[3] > top + height + 0.5)
    });
    hidden.collect()
}

/// Nothing leaves the window and no two texts touch.
pub fn texts_have_room(app: &Desk, size: [u16; 2], place: &str) {
    let [width, height] = size.map(f32::from);
    let outside = |[x, y, w, h]: [f32; 4]| x < 0. || y < 0. || x + w > width || y + h > height;
    let seen = Seen::now(app);
    let hidden = scrolled_away_in(&seen);
    // A menu covers what is behind it, and so do the sidebar over the page and a tooltip.
    let over = match app.page().get_sidebar_is_over() {
        true => seen
            .of_type(&["Sidebar"])
            .max_by(|a, b| rect(a)[2].total_cmp(&rect(b)[2])),
        false => seen.of_type(&["ProfileMenu"]).next(),
    };
    let texts: Vec<ElementHandle> = match over {
        Some(menu) => menu.query_descendants().match_type_name("Text").find_all(),
        None => seen.of_type(&["Text"]).cloned().collect(),
    };
    let covered = seen.of_type(&["TipBox"]).next().map(rect);
    let toast = seen.of_type(&["Toast"]).next();
    let toast = toast.filter(|_| !app.page().get_said().is_empty());
    let said: Vec<_> = toast.map_or(vec![], |t| {
        let own = t.query_descendants().match_type_name("Text").find_all();
        own.iter().map(rect).collect()
    });
    let is_covered = |[x, y, w, h]: [f32; 4]| {
        let over = |[a, b, c, d]: [f32; 4]| x < a + c && a < x + w && y < b + d && b < y + h;
        covered.is_some_and(over)
            || toast.is_some_and(|t| over(rect(t))) && !said.contains(&[x, y, w, h])
    };
    // Many are part of something that says the same for them, and have no words of their own.
    let words = |e: &ElementHandle| e.accessible_label().unwrap_or("(part of a control)".into());
    let mut texts: Vec<Control> = { texts.iter() }
        .map(|e| Control {
            name: words(e).into(),
            at: rect(e),
        })
        .filter(|t| !t.name.is_empty() && t.at[2] > 0. && t.at[3] > 0.)
        .filter(|t| !hidden.contains(&t.at) && !is_covered(t.at))
        .collect();
    // Some are found once for each component that they are part of.
    let mut once: Vec<Control> = vec![];
    texts.retain(|t| {
        !once.contains(t) && {
            once.push(t.clone());
            true
        }
    });
    for (i, a) in texts.iter().enumerate() {
        assert!(!outside(a.at), "{place}: outside: {a:?}");
        for b in &texts[..i] {
            let ([ax, ay, aw, ah], [bx, by, bw, bh]) = (a.at, b.at);
            let across = ax + aw <= bx + 0.5 || bx + bw <= ax + 0.5;
            let apart = across || ay + ah <= by + 1. || by + bh <= ay + 1.;
            assert!(apart, "{place}: {a:?} touches {b:?}");
        }
    }
    for control in controls_in(&seen) {
        let is_seen = !hidden.contains(&control.at);
        assert!(
            !(is_seen && outside(control.at)),
            "{place}: outside: {control:?}"
        );
    }
}

pub const LARGE: [u16; 2] = [1280, 800];

pub fn scenes_have_room(size: [u16; 2], scenes: &[Scene]) {
    for scene in scenes {
        let app = scene.open(size, 1.0);
        texts_have_room(&app, size, scene.name);
        a_toast_is_beside_everything(&app, scene.name);
    }
}

/// What was done is said for some seconds, and nobody has to wait for that to go on.
fn a_toast_is_beside_everything(app: &Desk, scene: &str) {
    let page = app.page();
    if page.get_profile_menu_is_open() {
        return;
    }
    let long = "Wheel tilt left set to Play or pause as second action";
    for said in ["DPI set to 1600", long] {
        page.set_said(said.into());
        let seen = Seen::now(app);
        let toast = rect(seen.of_type(&["Toast"]).next().unwrap());
        let hidden = scrolled_away_in(&seen);
        for control in controls_in(&seen) {
            let ([x, y, w, h], [a, b, c, d]) = (toast, control.at);
            let is_apart = x + w <= a || a + c <= x || y + h <= b || b + d <= y;
            assert!(
                is_apart || hidden.contains(&control.at),
                "{scene}: '{said}' at {toast:?} lies on {control:?}"
            );
        }
    }
}

#[test]
fn texts_have_room_in_the_smallest_window() {
    scenes_have_room(SMALLEST, part(1, 3));
}

#[test]
fn texts_have_room_in_the_smallest_window_2() {
    scenes_have_room(SMALLEST, part(2, 3));
}

#[test]
fn texts_have_room_in_the_smallest_window_3() {
    scenes_have_room(SMALLEST, part(3, 3));
}

#[test]
fn texts_have_room_in_a_small_window() {
    scenes_have_room(SMALL, part(1, 3));
}

#[test]
fn texts_have_room_in_a_small_window_2() {
    scenes_have_room(SMALL, part(2, 3));
}

#[test]
fn texts_have_room_in_a_small_window_3() {
    scenes_have_room(SMALL, part(3, 3));
}

#[test]
fn texts_have_room_in_a_large_window() {
    scenes_have_room(LARGE, part(1, 3));
}

#[test]
fn texts_have_room_in_a_large_window_2() {
    scenes_have_room(LARGE, part(2, 3));
}

#[test]
fn texts_have_room_in_a_large_window_3() {
    scenes_have_room(LARGE, part(3, 3));
}

/// Letters are not exactly one and a half times as wide.
#[test]
fn texts_have_room_at_150_percent() {
    for scene in ALL {
        texts_have_room(&scene.open(SMALLEST, 1.5), SMALLEST, scene.name);
    }
}

/// Of any number, also with the panel open.
#[test]
fn many_buttons_have_room() {
    for mouse in mice() {
        for size in [SMALLEST, SMALL, LARGE] {
            let app = start(mouse.clone(), size);
            texts_have_room(&app, size, "page");
            app.page().invoke_open(4);
            app.settle();
            app.choose("Copy");
            texts_have_room(&app, size, "panel");
        }
    }
}

/// A label ends in dots when its words do not fit. For no mouse that we know they may.
#[test]
fn no_label_is_cut() {
    no_screen();
    slint::slint! {
        #[edition = "1.19"]
        export component Measure inherits Window {
            in property <string> text;
            in property <length> size;
            in property <int> weight;
            out property <length> natural: words.preferred-width;
            words := Text {
                text: root.text;
                font-family: "Noto Sans";
                font-size: root.size;
                font-weight: root.weight;
            }
        }
    }
    let measure = Measure::new().unwrap();
    let known = ratonera_model::device::builtin();
    let known = known.iter().map(|d| demo::known(&d.id).unwrap());
    for mouse in known.chain([demo::unknown("Mouse", 16)]) {
        let app = start(mouse, SMALL);
        // With the panel only the drawing is there, except while buttons are named.
        for panel in [false, true] {
            if panel {
                app.page().invoke_show_pointer_options();
                app.settle();
                if app.page().get_panel() == PanelKind::Closed {
                    app.page().invoke_open(BACK);
                    app.settle();
                }
            }
            let stage = app.page().get_stage();
            if panel {
                let buttons = app.page().get_buttons();
                assert!(slint::Model::iter(&buttons).all(|b| !b.has_label));
                continue;
            }
            for b in app.view().buttons() {
                for (text, size, weight) in [(&b.does, 14., 700), (&b.name, 14., 700)] {
                    measure.set_text(text.into());
                    measure.set_size(size);
                    measure.set_weight(weight);
                    let natural = measure.get_natural();
                    let column = stage.column;
                    assert!(
                        natural > 0. && natural + 16. <= column,
                        "'{text}' needs {natural} and 16 around it; there is {column}: \
                         shorten this label in devices/, or move a part of it to 'where'"
                    );
                }
            }
        }
    }
}

/// What the person has to know takes one line above the page, and all of the mouse stays in sight.
#[test]
fn a_warning_leaves_room_for_the_mouse() {
    for name in ["paused", "another-program", "touchpad-off-beside-a-mouse"] {
        let scene = ALL.iter().find(|s| s.name == name).unwrap();
        let app = scene.open(SMALLEST, 1.0);
        assert!(slint::Model::row_count(&app.page().get_troubles()) == 1);
        let seen = Seen::now(&app);
        let hidden = scrolled_away_in(&seen);
        let whole = seen
            .of_type(&["Outline", "Label"])
            .all(|e| !hidden.contains(&rect(e)));
        assert!(whole, "{name}");
    }
}

/// Two names that begin alike must not look the same, such as those of the two sides of the wheel.
#[test]
fn names_can_be_told_apart_while_they_are_given() {
    let scene = ALL.iter().find(|s| s.name == "added-change").unwrap();
    let app = scene.open(SMALLEST, 1.0);
    let buttons = app.page().get_buttons();
    let names: Vec<_> = slint::Model::iter(&buttons).map(|b| b.short).collect();
    assert!(names.contains(&"Wheel tilt left".into()), "{names:?}");
    assert!(names.contains(&"Wheel tilt right".into()), "{names:?}");
}

/// More than two lines would lie on too much of the page.
#[test]
fn what_is_said_is_not_cut() {
    no_screen();
    slint::slint! {
        #[edition = "1.19"]
        export component Lines inherits Window {
            in property <string> text;
            in property <length> room;
            out property <length> needs: words.preferred-height;
            VerticalLayout {
                width: root.room;
                alignment: start;
                words := Text {
                    text: root.text;
                    font-family: "Noto Sans";
                    font-size: 14px;
                    wrap: word-wrap;
                }
            }
        }
    }
    let lines = Lines::new().unwrap();
    let mut cut = vec![];
    let mut check = |name: &str, app: &Desk| {
        let said = app.page().get_said();
        if said.is_empty() {
            return;
        }
        let seen = Seen::now(app);
        let is_it = |e: &&ElementHandle| e.accessible_label().is_some_and(|l| l == said);
        let Some(text) = seen.of_type(&["Text"]).find(is_it) else {
            panic!("{name}: '{said}' is not shown");
        };
        let [_, _, width, _] = rect(text);
        lines.set_text(said.clone());
        lines.set_room(width);
        let needs = lines.get_needs();
        if needs > 42. {
            cut.push(format!("{name}: '{said}' needs {needs} in {width}"));
        }
    };
    for scene in ALL {
        check(scene.name, &scene.open(SMALLEST, 1.0));
    }
    let open = |name: &str| {
        let scene = ALL.iter().find(|s| s.name == name).unwrap();
        scene.open(SMALLEST, 1.0)
    };
    let long = "WWWW mmmm ".repeat(9);
    let app = open("macros-repeat");
    for number in [NumberKind::Pause, NumberKind::Times] {
        app.page()
            .invoke_typing_number(number, long.as_str().into());
        app.page().invoke_typed();
        app.settle();
        check("a number", &app);
    }
    let app = open("lights-each");
    app.page().invoke_typing_color(long.as_str().into());
    app.page().invoke_typed();
    app.settle();
    check("a colour", &app);
    assert!(cut.is_empty(), "{cut:#?}");
}

/// Each round mark opens its own button, and so does each shape.
#[test]
fn every_button_opens_from_the_drawing() {
    opens_from_the_drawing(g502());
}

#[test]
fn every_button_opens_from_the_plain_drawing() {
    opens_from_the_drawing(demo::unknown("Mouse", 16));
}

fn opens_from_the_drawing(mouse: MouseState) {
    let mut hand = Hand::new(mouse);
    let buttons = hand.app.view().buttons();
    for (i, button) in buttons.iter().enumerate() {
        hand.click_drawing(&button.name);
        let panel = hand.app.view().panel().clone();
        if button.fixed {
            assert_eq!(panel, Panel::Closed, "{}", button.name);
            continue;
        }
        let is_open = matches!(panel, Panel::Assign(b, _) if b == i);
        assert!(is_open, "{}", button.name);
        hand.click("Close");
    }
}

#[test]
fn a_choice_reaches_the_service_at_once() {
    let mut hand = Hand::new(g502());
    hand.click_drawing("Back");
    hand.click("Copy");
    let copy = Action::Key {
        key: 46,
        modifiers: vec![29],
    };
    assert_eq!(hand.own().buttons.get(&"back".into()), Some(&copy));
}

/// WCAG 2.2: 4.5 for text, 3 for the outline of a control and for the ring.
///
/// Left out on purpose: the white knob of a switch that is on, and the white of a slider, on the
/// accent in the dark (2.4). Neither says anything alone: the filled accent shows that the switch is
/// on, and the end of the line where the slider is, and both have 3 against the page.
#[test]
fn contrast() {
    fn luminance(c: Color) -> f32 {
        let part = |v: u8| {
            let v = f32::from(v) / 255.;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * part(c.red()) + 0.7152 * part(c.green()) + 0.0722 * part(c.blue())
    }
    fn between(a: Color, b: Color) -> f32 {
        let (a, b) = (luminance(a) + 0.05, luminance(b) + 0.05);
        a.max(b) / a.min(b)
    }
    let app = start(g502(), SMALL);
    let t = app.window.global::<Theme>();
    for dark in [true, false] {
        t.set_dark(dark);
        let column = [t.get_side(), t.get_here(), t.get_near()];
        let cards = [t.get_card(), t.get_up(), t.get_higher()];
        let mut pairs = vec![
            (
                "on-accent on accent",
                t.get_on_accent(),
                t.get_accent(),
                4.5,
            ),
            (
                "on-changed on changed",
                t.get_on_changed(),
                t.get_changed(),
                4.5,
            ),
            // A toast, a tooltip, and a button that is held.
            ("ground on ink", t.get_ground(), t.get_ink(), 4.5),
            ("ink in a menu", t.get_ink(), t.get_float_near(), 4.5),
            ("side-dim in a menu", t.get_side_dim(), t.get_float(), 4.5),
            (
                "side-dim in a menu under the pointer",
                t.get_side_dim(),
                t.get_float_near(),
                4.5,
            ),
            ("a changed line", t.get_changed_line(), t.get_hole(), 3.),
            ("the mouse", t.get_line(), t.get_hole(), 3.),
        ];
        for ground in [t.get_ground()].into_iter().chain(cards) {
            pairs.push(("ink", t.get_ink(), ground, 4.5));
            pairs.push(("dim", t.get_dim(), ground, 4.5));
        }
        for ground in [t.get_ground(), t.get_card(), t.get_side()] {
            pairs.push(("accent", t.get_accent(), ground, 3.));
            pairs.push(("fault", t.get_fault(), ground, 4.5));
        }
        for ground in column {
            pairs.push(("ink", t.get_ink(), ground, 4.5));
            pairs.push(("side-dim", t.get_side_dim(), ground, 4.5));
        }
        for tile in slint::Model::iter(&t.get_tiles()) {
            pairs.push(("a letter", Color::from_rgb_u8(255, 255, 255), tile, 4.5));
        }
        for (what, a, b, least) in pairs {
            let found = between(a, b);
            assert!(
                found >= least,
                "dark: {dark}, {what} {a} on {b}: {found:.2}"
            );
        }
    }
}

type Image = slint::SharedPixelBuffer<slint::Rgba8Pixel>;

pub fn pixel(image: &Image, x: f32, y: f32) -> Color {
    let p = image.as_slice()[y as usize * image.width() as usize + x as usize];
    Color::from_rgb_u8(p.r, p.g, p.b)
}

/// The details of a drawing also show on its buttons.
#[test]
fn the_wheel_has_its_ridges() {
    let app = start(g502(), [1280, 800]);
    let image = app.window.window().take_snapshot().unwrap();
    let key = app.window.global::<Theme>().get_key();
    let stage = app.page().get_stage();
    let [left, top] = drawing_origin(&app);
    // Beside the dot and its line, over the whole height of the tread in the SVG.
    let x = left + stage.x + 304. / 600. * stage.width;
    let at = |y: f32| top + stage.y + y / 900. * stage.height;
    let rows = at(92.) as u32..at(236.) as u32;
    let plain: Vec<bool> = rows.map(|y| pixel(&image, x, y as f32) == key).collect();
    let ridges = plain.windows(2).filter(|w| w[0] && !w[1]).count();
    assert_eq!(ridges, 9);
}

/// Yellow says "you have changed this" and nothing else. The sign beside the name has it too.
#[test]
fn nothing_is_yellow_until_something_is_changed() {
    for mouse in [g502(), demo::unknown("Mouse", 5)] {
        let app = start(mouse, SMALL);
        let changed = app.window.global::<Theme>().get_changed();
        let page = controls(&app).into_iter().find(|c| c.name == "Refresh");
        let [x, _, width, _] = page.unwrap().at;
        let column = (x + width) as usize + 16;
        let yellow = |app: &Desk| {
            let image = app.window.window().take_snapshot().unwrap();
            let is = |p: &slint::Rgba8Pixel| Color::from_rgb_u8(p.r, p.g, p.b) == changed;
            let rows = image.as_slice().chunks(image.width() as usize);
            rows.flat_map(|row| &row[column..])
                .filter(|p| is(p))
                .count()
        };
        assert_eq!(yellow(&app), 0);
        app.page().invoke_open(3);
        app.settle();
        assert_eq!(yellow(&app), 0, "chosen is green");
        app.choose("Copy");
        app.page().invoke_close();
        app.settle();
        assert!(yellow(&app) > 100);
    }
}

/// No sentence says that the buttons can be clicked, so they have to look like it, and what cannot
/// be clicked must not.
#[test]
fn the_labels_look_like_what_they_are() {
    let mut fixed = g502();
    let buttons = fixed.mouse.capabilities.buttons.as_mut().unwrap();
    buttons.remappable.retain(|b| *b != "dpi_up".into());
    for mouse in [g502(), demo::unknown("Mouse", 16), fixed] {
        let app = start(mouse, SMALL);
        let image = app.window.window().take_snapshot().unwrap();
        let up = app.window.global::<Theme>().get_up();
        let edge = |[x, y, _, height]: [f32; 4]| pixel(&image, x + 3., y + height / 2.) == up;
        let seen = Seen::now(&app);
        let labels = seen.of_type(&["Label"]).filter(|l| l.size().width > 0.);
        let labels: Vec<_> = labels.map(rect).collect();
        let can_change = |b: &ratonera_ui::view::Button| !b.fixed;
        let count = app
            .view()
            .buttons()
            .iter()
            .filter(|b| can_change(b))
            .count();
        assert_eq!(labels.len(), count);
        assert!(labels.into_iter().all(edge));
        for fixed in seen.of_type(&["Fixed"]).filter(|l| l.size().width > 0.) {
            assert!(!edge(rect(fixed)), "{:?}", fixed.accessible_label());
        }
    }
}

/// The value is what people look for, so it is the largest thing in its strip.
#[test]
fn the_speed_is_easy_to_see() {
    let app = start(g502(), SMALL);
    let speed = ElementHandle::find_by_element_type_name(&app.window, "SpeedBar").next();
    let inside = speed.unwrap().query_descendants().find_all();
    let is_field = |e: &&ElementHandle| {
        e.accessible_role() == Some(AccessibleRole::TextInput) && e.accessible_label().is_some()
    };
    let field = inside.iter().find(is_field).unwrap();
    assert_eq!(field.accessible_value().unwrap(), "1200");
    let is_text = |e: &&ElementHandle| e.type_name().is_some_and(|t| t == "Text");
    let others = inside.iter().filter(is_text).map(|t| t.size().height);
    let highest = others.fold(0., f32::max);
    // The letters are as high as the field that they are in.
    let value = field.size().height;
    assert!(value > 1.5 * highest, "{value} {highest}");
}

/// However short it is, it shows where it begins and ends, and its numbers do not touch.
#[test]
fn labels_on_the_ruler_do_not_touch() {
    let sixteen = {
        let mut mouse = g502();
        mouse.own_dpi.as_mut().unwrap().stages = vec![100, 150, 200, 25550, 25600];
        mouse
    };
    for (mouse, ends) in [
        (g502(), ["100", "25600"]),
        (sixteen, ["100", "25600"]),
        (demo::unknown("Mouse", 5), ["Slow", "Fast"]),
    ] {
        for width in [880, 960, 1080, 1280] {
            for panel in [false, true] {
                let app = start(mouse.clone(), [width, 600]);
                if panel {
                    app.page().invoke_open(BACK);
                    app.settle();
                }
                let ruler = ElementHandle::find_by_element_type_name(&app.window, "Ruler").next();
                let room = ruler.unwrap().size().width;
                let (scale, steps) = (app.page().get_scale(), app.page().get_steps());
                let marks = slint::Model::iter(&scale).chain(slint::Model::iter(&steps));
                // One that has no room has no words, only its mark.
                let mut marks: Vec<_> = marks.filter(|m| !m.label.is_empty()).collect();
                marks.sort_by(|a, b| a.x.total_cmp(&b.x));
                let half = |i: usize| marks[i].label.len() as f32 * 8. / 2.;
                for i in 1..marks.len() {
                    let apart = marks[i].x - marks[i - 1].x;
                    assert!(apart >= half(i) + half(i - 1), "{width}: {marks:?}");
                }
                assert!(
                    marks.iter().all(|m| m.x > -14. && m.x < room + 14.),
                    "{marks:?}"
                );
                let shown = [&marks[0], marks.last().unwrap()].map(|m| m.label.as_str());
                assert_eq!(shown, ends);
            }
        }
    }
}

/// Whoever sees them for the first time sees what to press: it stands out from its card.
#[test]
fn what_adds_and_removes_a_program_looks_like_a_button() {
    let hand = Hand::in_scene("profiles");
    let image = hand.app.window.window().take_snapshot().unwrap();
    let up = hand.app.window.global::<Theme>().get_up();
    let all = controls(&hand.app);
    // One of its apps, and the way to be without it.
    let [x, y, _, height] = all
        .iter()
        .find(|c| c.name == "Remove app Kate from Work")
        .unwrap()
        .at;
    assert_eq!(pixel(&image, x - 12., y + height / 2.), up);
    // The quiet ones show it under the pointer.
    for name in ["Add another app to Work", "Remove Work"] {
        let [x, y, width, height] = all.iter().find(|c| c.name == name).unwrap().at;
        let (position, at) = (
            LogicalPosition::new(x + width / 2., y + height / 2.),
            (x + 6., y + height / 2.),
        );
        assert_ne!(pixel(&image, at.0, at.1), up, "{name}");
        hand.send(WindowEvent::PointerMoved { position });
        let image = hand.app.window.window().take_snapshot().unwrap();
        let higher = hand.app.window.global::<Theme>().get_higher();
        assert_eq!(pixel(&image, at.0, at.1), higher, "{name}");
    }
    // In a list, the whole line is the button, and shows it under the pointer.
    let hand = Hand::in_scene("add-program");
    let all = controls(&hand.app);
    let [x, y, width, height] = all.iter().find(|c| c.name == "Add Factorio").unwrap().at;
    assert!(width > 250., "{width}");
    let position = LogicalPosition::new(x + width / 2., y + height / 2.);
    hand.send(WindowEvent::PointerMoved { position });
    let image = hand.app.window.window().take_snapshot().unwrap();
    assert_eq!(pixel(&image, x + 6., position.y), up);
}

/// Green says what is on or chosen. Of the buttons it is only the one that a page waits for.
#[test]
fn few_buttons_are_green() {
    let mut green = vec![];
    for scene in ALL {
        let app = scene.open(SMALL, 1.0);
        let accent = app.window.global::<Theme>().get_accent();
        let image = app.window.window().take_snapshot().unwrap();
        let seen = Seen::now(&app);
        let hidden = scrolled_away_in(&seen);
        let mut here: Vec<_> = { seen.of_type(&["Action"]) }
            .filter(|e| !hidden.contains(&rect(e)) && rect(e)[2] > 0.)
            .filter(|e| {
                let [x, y, _, height] = rect(e);
                pixel(&image, x + 6., y + height / 2.) == accent
            })
            .filter_map(|e| e.accessible_label())
            .collect();
        here.dedup();
        assert!(here.len() <= 1, "{}: {here:?}", scene.name);
        green.extend(here);
    }
    green.sort();
    green.dedup();
    let expected = [
        "Allow",
        "Delete Build a wall",
        "Delete Reload and heal",
        "Done",
        "Enable",
        "Load settings",
        "Reconnect",
        "Record macro",
        "Refresh",
        "Remove Factorio",
        "Remove this layout",
        "Reset Factorio for all mice",
        "Reset G502 X PLUS",
        "Reset USB Gaming Mouse",
        "Reset all mice",
        "Restart",
        "Restart Ratonera service",
        "Restore original settings",
        "Resume",
        "Resume Ratonera service",
        "Save",
        "Save file",
        "Start",
        "Start Ratonera service",
        "Stop",
        "Try again",
        "Turn on",
    ];
    assert_eq!(green, expected);
}

/// Going far takes one click, which Ctrl+Z takes back.
#[test]
fn the_ruler_can_be_clicked() {
    for mouse in [g502(), demo::unknown("Mouse", 5)] {
        let mut hand = Hand::new(mouse);
        let before = hand.page().get_speed();
        for place in [0.85, 0.05, 1., 0.] {
            hand.click_ruler(place);
            let shown = hand.page().get_speed_place();
            assert!((shown - place).abs() < 0.03, "{place} {shown}");
            hand.with_control(false, "z");
            assert_eq!(hand.page().get_speed(), before);
        }
    }
}

/// The value goes along with the hand, and the mouse gets it when the hand lets go: the pointer
/// would run away from the handle otherwise.
#[test]
fn the_speed_can_be_dragged() {
    let hand = Hand::new(g502());
    let asked = |hand: &Hand| {
        let asked = hand.app.service.asked.take();
        { asked.iter() }
            .filter(|r| matches!(r, Request::Save { .. }))
            .count()
    };
    let bubble = |hand: &Hand| {
        let seen = Seen::now(&hand.app);
        let fields = seen.with_role(AccessibleRole::TextInput);
        let mut speed = fields.filter(|e| e.accessible_label().is_some_and(|l| l == "DPI"));
        speed
            .next()
            .unwrap()
            .accessible_value()
            .unwrap()
            .to_string()
    };
    let [left, middle, width] = hand.ruler();
    let at = |place: f32| LogicalPosition::new(left + place * width, middle);
    let start = hand.page().get_speed_place();
    let button = PointerEventButton::Left;
    asked(&hand);
    hand.send(WindowEvent::PointerMoved {
        position: at(start),
    });
    hand.send(WindowEvent::PointerPressed {
        position: at(start),
        button,
    });
    for place in [0.5, 0.6, 0.7] {
        hand.send(WindowEvent::PointerMoved {
            position: at(place),
        });
        let shown = hand.app.view().speed_at(place);
        assert_eq!(bubble(&hand), shown, "under the hand");
        assert_eq!(hand.page().get_speed(), "1200");
    }
    assert_eq!(asked(&hand), 0);
    hand.send(WindowEvent::PointerReleased {
        position: at(0.7),
        button,
    });
    assert_eq!(asked(&hand), 1);
    assert_eq!(hand.page().get_speed(), hand.app.view().speed_at(0.7));
}

/// The steps are on the ruler: a click uses one, dragging changes it.
#[test]
fn the_steps_are_on_the_ruler() {
    let mut hand = Hand::new(g502());
    let step = |hand: &Hand, i: usize| slint::Model::row_data(&hand.page().get_steps(), i).unwrap();
    let place = step(&hand, 3).place;
    hand.click_ruler(place);
    assert_eq!((hand.page().get_speed().as_str(), hand.clicks), ("2400", 1));
    let [left, middle, width] = hand.ruler();
    let at = |place: f32| LogicalPosition::new(left + place * width, middle);
    let button = PointerEventButton::Left;
    let place = step(&hand, 0).place;
    hand.send(WindowEvent::PointerPressed {
        position: at(place),
        button,
    });
    for part in [0.5, 1.] {
        let position = at(place * (1. - part) + 0.1 * part);
        hand.send(WindowEvent::PointerMoved { position });
    }
    hand.send(WindowEvent::PointerReleased {
        position: at(0.1),
        button,
    });
    let stages = hand.own().dpi.unwrap();
    assert_eq!(stages.stages[1..], [1200, 1600, 2400, 3200]);
    assert!(stages.stages[0] < 250, "{:?}", stages.stages);
    assert_eq!(hand.page().get_speed(), "2400", "another one was moved");
}

/// Typed, and the toast says what the mouse cannot do.
#[test]
fn a_speed_can_be_typed() {
    let mut hand = Hand::new(g502());
    let type_in = |hand: &mut Hand, text: &str| {
        hand.click("DPI");
        hand.with_control(false, "a");
        for letter in text.chars() {
            hand.key(SharedString::from(letter));
        }
    };
    type_in(&mut hand, "1212");
    hand.key(Key::Return);
    assert_eq!(hand.page().get_speed(), "1200");
    let said = "1212 DPI is not available. The nearest is 1200.";
    assert_eq!(hand.page().get_said(), said);
    // Whatever is done next takes it over too.
    type_in(&mut hand, "3000");
    hand.click("Wheel click");
    assert_eq!(hand.page().get_speed(), "3000");
    assert_eq!(hand.page().get_panel(), PanelKind::Choose);
}

/// The last way out is a command, and nobody has to type it.
#[test]
fn a_command_can_be_copied() {
    let mut hand = Hand::in_scene("no-permission-by-hand");
    let command = "sudo /usr/lib/ratonera/give-permission";
    let fields = with_role(&hand.app, AccessibleRole::TextInput);
    let has = |e: &ElementHandle| e.accessible_value().is_some_and(|v| v == command);
    assert!(fields.iter().any(has), "in sight");
    hand.click("Copy");
    assert_eq!(hand.pasted(), command);
}

/// Where there is no switch, the lines that do the same: whole, and one click to copy each.
#[test]
fn what_the_desktop_needs_can_be_copied() {
    for (desktop, line) in [
        ("Sway", "exec ratonerad"),
        ("i3", "exec --no-startup-id ratonerad"),
        ("Hyprland with hyprland.conf", "exec-once = ratonerad"),
    ] {
        let mut hand = Hand::in_scene("settings-start-by-hand");
        let names = controls(&hand.app).into_iter().map(|c| c.name);
        assert!(!{ names }.any(|n| n == "Start when the computer turns on"));
        let fields = with_role(&hand.app, AccessibleRole::TextInput);
        let has = |e: &ElementHandle| e.accessible_value().is_some_and(|v| v == line);
        assert!(fields.iter().any(has), "{line} is in sight");
        hand.click(&format!("Copy the line for {desktop}"));
        assert_eq!(hand.pasted(), line);
    }
}

/// What to do stands at the end of it.
#[test]
fn a_long_warning_can_be_read_whole() {
    let heights = |advice: &str| {
        let host = with_mouse(g502());
        host.edit(FIRST, |m| {
            m.troubles.push(ratonera_ipc::Trouble {
                found: "Something is wrong.".into(),
                advice: advice.into(),
                fix: Some(Fix::LookAgain),
            });
        });
        let app = Desk::new(host, SMALL, 1.0);
        texts_have_room(&app, SMALL, "a warning");
        let strip = ElementHandle::find_by_element_type_name(&app.window, "Bars").next();
        let texts = strip.unwrap().query_descendants();
        let texts = texts.match_accessible_role(AccessibleRole::Text).find_all();
        let is_it = |e: &&ElementHandle| e.accessible_label().is_some_and(|l| l == advice);
        rect(texts.iter().find(is_it).expect("the advice"))[3]
    };
    let one_line = heights("Close it.");
    // About 180 letters fit into a line.
    let three_lines = heights(&"Many words that say what to do. ".repeat(14));
    assert!(three_lines >= 2.9 * one_line, "{three_lines} {one_line}");
}

/// "Assign key" and "Record macro" show that they have heard something.
#[test]
fn the_box_shows_what_was_pressed_so_far() {
    let hand = Hand::new(g502());
    let shown = |hand: &Hand| -> Vec<String> {
        hand.app.settle();
        let place = ElementHandle::find_by_element_type_name(&hand.app.window, "Listening").next();
        let texts = place.expect("it listens").query_descendants();
        let texts = texts.match_accessible_role(AccessibleRole::Text).find_all();
        let words = texts.iter().filter_map(|e| e.accessible_label());
        words.map(|w| w.to_string()).collect()
    };
    let has = |hand: &Hand, text: &str| shown(hand).iter().any(|t| t == text);
    hand.page().invoke_open(BACK);
    hand.page().invoke_press_key();
    assert!(has(&hand, "Waiting..."), "{:?}", shown(&hand));
    hand.app.key(29, true, 0);
    assert!(has(&hand, "Ctrl + ..."), "{:?}", shown(&hand));
    assert!(!has(&hand, "Waiting..."));
    hand.page().invoke_cancel();
    hand.page().invoke_record();
    assert!(has(&hand, "Waiting..."), "{:?}", shown(&hand));
    hand.app.key(46, true, 0);
    assert!(has(&hand, "C"), "{:?}", shown(&hand));
}

/// The desktop finds the name and the icon of a window through the id of its program.
#[test]
fn the_desktop_knows_whose_window_it_is() {
    let id = ratonera_ui::APP_ID;
    let packaging = concat!(env!("CARGO_MANIFEST_DIR"), "/../../packaging");
    let file = format!("{packaging}/applications/{id}.desktop");
    let entry = std::fs::read_to_string(file).unwrap();
    let has = |line: String| assert!(entry.lines().any(|l| l == line), "{line}");
    has(format!("Icon={id}"));
    has(format!("StartupWMClass={id}"));
    has(format!("Exec=/usr/bin/{}", env!("CARGO_PKG_NAME")));
    assert!(std::path::Path::new(&format!("{packaging}/icons/{id}.svg")).is_file());
}

/// A desktop asks for it, and the window of the other tests does not.
mod sizes {
    use slint::platform::software_renderer::SoftwareRenderer;
    use slint::platform::{Platform, PlatformError, Renderer, WindowAdapter, WindowProperties};
    use slint::{ComponentHandle, LogicalSize, PhysicalSize, Window};
    use std::cell::Cell;
    use std::rc::{Rc, Weak};

    /// The least one, and the one it opens with.
    type Sizes = Cell<Option<[LogicalSize; 2]>>;

    struct Adapter {
        window: Window,
        renderer: SoftwareRenderer,
        sizes: Rc<Sizes>,
    }

    impl WindowAdapter for Adapter {
        fn window(&self) -> &Window {
            &self.window
        }
        fn size(&self) -> PhysicalSize {
            PhysicalSize::new(1080, 720)
        }
        fn renderer(&self) -> &dyn Renderer {
            &self.renderer
        }
        fn update_window_properties(&self, properties: WindowProperties<'_>) {
            let sizes = properties.layout_constraints();
            self.sizes
                .set(sizes.min.map(|least| [least, sizes.preferred]));
        }
    }

    struct Desktop(Rc<Sizes>);

    impl Platform for Desktop {
        fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
            Ok(Rc::new_cyclic(|adapter: &Weak<Adapter>| Adapter {
                window: Window::new(adapter.clone()),
                renderer: SoftwareRenderer::default(),
                sizes: self.0.clone(),
            }))
        }
    }

    #[test]
    fn the_window_fits_on_a_small_screen() {
        // A thread has one platform for good, and with one test at a time they share theirs.
        let sizes = std::thread::spawn(|| {
            let sizes = Rc::default();
            slint::platform::set_platform(Box::new(Desktop(Rc::clone(&sizes)))).unwrap();
            let (_news, arrives) = std::sync::mpsc::channel();
            let app = ratonera_ui::App::new(arrives, |_| {}).unwrap();
            app.window.show().unwrap();
            sizes.get()
        });
        let [width, height] = super::SMALLEST.map(f32::from);
        let [least, first] = sizes.join().unwrap().unwrap();
        assert_eq!(least, LogicalSize::new(width, height));
        // Full HD at 150 % is 1280 x 720, and the bar of the desktop and the title take some.
        assert!(
            first.width <= 1280. && first.height <= 720. - 90.,
            "{first:?}"
        );
    }
}

/// What cannot be changed is seen, and read, before the click.
#[test]
fn a_fixed_button_looks_and_reads_like_one() {
    let mut mouse = g502();
    let buttons = mouse.mouse.capabilities.buttons.as_mut().unwrap();
    buttons.remappable.retain(|b| *b != "dpi_up".into());
    let mut hand = Hand::new(mouse);
    let names = controls(&hand.app).into_iter().map(|c| c.name);
    assert!(!{ names }.any(|n| n.contains("DPI up")), "it is no button");
    let texts = with_role(&hand.app, AccessibleRole::Text);
    let dpi_up = |e: &&ElementHandle| {
        e.accessible_label()
            .is_some_and(|l| l == "DPI up, cannot be changed")
    };
    let about = texts.iter().find(dpi_up).unwrap().accessible_description();
    let why = "Not available on this mouse";
    assert!(about.unwrap().contains(why));
    // Nor on the drawing.
    let buttons = hand.app.view().buttons();
    let dpi_up = buttons.iter().position(|b| b.name == "DPI up").unwrap();
    hand.click_drawing("DPI up");
    assert_eq!(hand.page().get_panel(), PanelKind::Closed);
    let row = slint::Model::row_data(&hand.page().get_buttons(), dpi_up).unwrap();
    let stage = hand.page().get_stage();
    let [x, y] = [row.anchor_x - stage.x, row.anchor_y - stage.y];
    let scale = hand.page().get_view_width() / stage.width;
    assert_eq!(hand.page().invoke_button_at(x * scale, y * scale), -1);
}

/// Many people click twice on everything. The second click does nothing when the first one has
/// brought something else there.
#[test]
fn a_double_click_does_no_more_than_a_click() {
    a_double_click_does_no_more_in(["profiles", "profile", "macros"]);
}

#[test]
fn a_double_click_does_no_more_than_a_click_3() {
    a_double_click_does_no_more_in(["profile-menu", "settings", "second"]);
}

#[test]
fn a_double_click_answers_no_question() {
    a_double_click_does_no_more_in(["mouse-reset", "settings-reset-all", "macros-delete"]);
    a_double_click_does_no_more_in(["second-first", "settings-stopped", "profile-remove"]);
}

#[test]
fn a_double_click_does_no_more_than_a_click_2() {
    a_double_click_does_no_more_in(["panel", "sidebar-over", "pointer-options-add"]);
}

fn a_double_click_does_no_more_in(scenes: [&str; 3]) {
    for name in scenes {
        let found = controls(&Hand::in_scene(name).app);
        let mut has_moved = false;
        // The rest of the actions are like the first ones.
        for control in found.iter().take(20) {
            let [x, y, width, height] = control.at;
            let mut hand = Hand::in_scene(name);
            let looks = |hand: &Hand| {
                let page = hand.page();
                let place = (
                    page.get_middle(),
                    page.get_panel(),
                    (page.get_sidebar_is_folded(), page.get_sidebar_is_over()),
                    page.get_profile_menu_is_open(),
                    page.get_question(),
                    page.get_selected(),
                    page.get_choosing_hold(),
                    page.get_service().button,
                );
                (place, page.get_speed(), hand.app.view().settings().clone())
            };
            hand.click_at(x + width / 2., y + height / 2.);
            if hand.page().get_has_moved() {
                let once = looks(&hand);
                hand.click_again_at(x + width / 2., y + height / 2.);
                assert_eq!(looks(&hand), once, "{name}: {}", control.name);
                has_moved = true;
            }
        }
        assert!(has_moved, "{name}");
    }
}

/// The list begins with the program that was in front last, and that can change at any moment.
#[test]
fn a_click_means_the_program_that_was_there() {
    let new = |hand: &Hand| {
        let host = &hand.app.service.host;
        host.in_front("steam_app_548430", "Deep Rock");
        new_profile(&hand.app);
        hand.app.settle();
    };
    let place = |hand: &Hand| {
        let all = controls(&hand.app);
        let [x, y, width, height] = all.iter().find(|c| c.name == "Add Factorio").unwrap().at;
        LogicalPosition::new(x + width / 2., y + height / 2.)
    };
    let profiles = |hand: &Hand| hand.app.service.saved().profiles.len();
    let button = PointerEventButton::Left;

    // Just before the press.
    let mut hand = Hand::at(with_mouse(g502()));
    new_profile(&hand.app);
    hand.app.settle();
    rest();
    let position = place(&hand);
    new(&hand);
    hand.click_again_at(position.x, position.y);
    assert_eq!(profiles(&hand), 1);
    // The person sees it now.
    hand.click("Add Deep Rock");
    assert_eq!(profiles(&hand), 2);

    // Between the press and the release, and long before it.
    for wait in [0, 1000] {
        let hand = Hand::at(with_mouse(g502()));
        new_profile(&hand.app);
        hand.app.settle();
        rest();
        let position = place(&hand);
        hand.send(WindowEvent::PointerMoved { position });
        hand.send(WindowEvent::PointerPressed { position, button });
        new(&hand);
        mock_elapsed_time(Duration::from_millis(wait));
        hand.send(WindowEvent::PointerReleased { position, button });
        assert_eq!(profiles(&hand), 1, "{wait}");
    }
}

/// A cursor that blinks where no field is any more would wake the program twice a second.
#[test]
fn no_cursor_blinks_after_its_field_is_gone() {
    let ends: [fn(&Desk); 3] = [
        |desk| desk.service.host.unplug(FIRST),
        |desk| {
            *desk.service.broken.borrow_mut() = Some(Error::NotRunning);
            desk.service.host.stop();
        },
        |desk| {
            desk.service.host.edit(FIRST, |m| {
                m.mouse.capabilities = Capabilities::default();
                m.link = Link::NoPermission;
            });
        },
    ];
    let blinks = || slint::platform::duration_until_next_timer_update().is_some();
    for (i, end) in ends.into_iter().enumerate() {
        let mut hand = Hand::new(g502());
        hand.click("DPI");
        mock_elapsed_time(Duration::from_secs(20));
        assert!(blinks(), "the field has the keyboard");
        end(&hand.app);
        hand.app.settle();
        assert!(with_role(&hand.app, AccessibleRole::TextInput).is_empty());
        // What is said for a moment counts too.
        (0..20).for_each(|_| mock_elapsed_time(Duration::from_secs(1)));
        assert!(!blinks(), "{i}");
    }
}
