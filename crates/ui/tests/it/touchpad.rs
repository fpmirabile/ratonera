//! The touchpad beside the mouse, and alone. `agents/touchpads.md` has the reasons.
use crate::bus::Program;
use crate::common::{Desk, FIRST, Talk, no_mouse, with_mouse};
use crate::scenes::{ALL, PAD, gnome, laptop, three_touchpads, with_touchpad};
use crate::window::{
    Hand, LARGE, SMALL, SMALLEST, controls, count_clicks_beside, focused, g502, rect, rest,
    with_role,
};
use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use proptest::prelude::*;
use ratonera_fakes::PrivateBus;
use ratonera_ipc::fake::{FakeHost, gnome_touchpads, kde_touchpad};
use ratonera_ipc::{
    Error, Fix, Host as _, Link, TouchpadSettings, TouchpadState, WhichTouchpad, serve,
};
use ratonera_model::ipc::TouchpadKey;
use ratonera_ui::view::Slide;
use ratonera_ui::view::{Failure, News, Panel, Place, Repair, Request, View};
use ratonera_ui::window::Middle;
use slint::LogicalPosition;
use slint::platform::{Key, PointerEventButton, WindowEvent};
use std::sync::Arc;

fn only(touchpad: TouchpadState) -> FakeHost {
    with_touchpad(no_mouse(), touchpad)
}

fn show_touchpad(view: &mut View) {
    view.show_touchpad(0);
}

/// Turns the switch with this name around.
fn switch(view: &mut View, name: &str) {
    let place = view.switches().iter().position(|l| l.name == name);
    view.switch(place.expect(name));
}

fn tapping(view: &mut View) {
    switch(view, "Tap to click");
}

/// On the page of the touchpad.
fn talk(host: FakeHost) -> Talk {
    let mut talk = Talk::new(host);
    talk.act(show_touchpad);
    talk.service.asked.take();
    talk
}

fn has(host: &FakeHost, touchpad: TouchpadKey) -> TouchpadSettings {
    host.in_desktop(touchpad).unwrap().now
}

fn speed(speed: i8) -> TouchpadSettings {
    TouchpadSettings {
        speed: Some(speed),
        ..TouchpadSettings::default()
    }
}

// The main rule

#[derive(Debug, Clone)]
enum Do {
    Click(u8),
    Fix(usize),
    Ruler(f32),
    Choose(usize),
    /// Not we but the person, in the desktop or with the key.
    SwitchInDesktop(usize, bool),
    ChangeInDesktop(usize, i8, bool),
    Take(usize, bool),
    Mouse(bool),
    RestartService,
}

const CLICKS: [fn(&mut View); 19] = [
    show_touchpad,
    View::show_settings,
    |v| v.open_card(0),
    View::undo,
    View::redo,
    View::act,
    |v| v.switch(0),
    |v| v.switch(1),
    |v| v.switch(2),
    |v| v.switch(3),
    View::switch_mac_style,
    View::reset_touchpad,
    View::open_touchpad_settings,
    View::put_all_back,
    |v| v.change_speed(true),
    |v| v.change_speed(false),
    |v| v.nudge_slider(Slide::ScrollSpeed, true),
    |v| v.nudge_slider(Slide::ScrollSpeed, false),
    |v| v.set_keyboard(true),
];

fn anything() -> impl Strategy<Value = Do> {
    prop_oneof![
        12 => (0..CLICKS.len() as u8).prop_map(Do::Click),
        3 => (0..5_usize).prop_map(Do::Fix),
        1 => (0_f32..1.).prop_map(Do::Ruler),
        1 => (0..3_usize).prop_map(Do::Choose),
        1 => (0..3_usize, any::<bool>()).prop_map(|(t, on)| Do::SwitchInDesktop(t, on)),
        1 => (0..3_usize, -10..=10_i8, any::<bool>())
            .prop_map(|(t, speed, taps)| Do::ChangeInDesktop(t, speed, taps)),
        1 => (0..3_usize, any::<bool>()).prop_map(|(t, takes)| Do::Take(t, takes)),
        1 => any::<bool>().prop_map(Do::Mouse),
        1 => Just(Do::RestartService),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// Whatever is clicked, and whatever happens elsewhere meanwhile: only the person switches a
    /// touchpad off, and the page shows what the desktop has.
    #[test]
    fn nothing_switches_a_touchpad_off(
        which in 0..3_usize,
        steps in proptest::collection::vec(anything(), 1..60),
    ) {
        let host = [laptop, gnome, three_touchpads][which]();
        let keys: Vec<TouchpadKey> = (1..=3).map(TouchpadKey).collect();
        let keys: Vec<_> = keys.into_iter().filter(|k| host.in_desktop(*k).is_some()).collect();
        let mut is_on = vec![true; keys.len()];
        let with_mouse = host.in_desktop(keys[0]).unwrap().off_with_mouse;
        let mut mouse = Some(FIRST);
        let mut talk = talk(host.clone());
        for step in steps {
            match step.clone() {
                Do::Click(i) => talk.act(|v| { v.go_on(); CLICKS[usize::from(i)](v) }),
                Do::Fix(i) => talk.act(|v| v.fix(i)),
                Do::Ruler(place) => talk.act(|v| v.set_speed(place)),
                Do::Choose(i) => talk.act(|v| v.show_touchpad(i)),
                Do::SwitchInDesktop(i, on) if i < keys.len() => {
                    host.change_in_desktop(keys[i], |t| t.is_on = on);
                    is_on[i] = on;
                }
                Do::ChangeInDesktop(i, speed, taps) if i < keys.len() => {
                    host.change_in_desktop(keys[i], |t| {
                        t.now.speed = Some(speed);
                        t.now.tap_to_click = Some(taps);
                    });
                }
                Do::Take(i, takes) if i < keys.len() => host.takes_changes(keys[i], takes),
                Do::Mouse(true) if mouse.is_none() => mouse = Some(host.plug(g502())),
                Do::Mouse(false) => {
                    if let Some(gone) = mouse.take() {
                        host.unplug(gone);
                    }
                }
                Do::RestartService => {
                    host.stop();
                    talk.settle();
                    talk.act(View::act);
                }
                _ => {}
            }
            talk.settle();
            for (i, key) in keys.iter().enumerate() {
                let now = host.in_desktop(*key).unwrap();
                // Switching one on is the only thing that we may do.
                prop_assert!(now.is_on || !is_on[i], "{step:?} switched it off");
                is_on[i] = now.is_on;
                prop_assert_eq!(now.off_with_mouse, with_mouse);
            }
            talk.act(|v| v.set_keyboard(true));
            if let Some(shown) = talk.view.touchpad().map(|t| t.key) {
                prop_assert_eq!(talk.view.touchpad_settings(), has(&host, shown), "{:?}", step);
            }
        }
    }
}

/// The same with a pointer: everything that can be clicked on every page with a touchpad.
#[test]
fn no_control_switches_a_touchpad_off() {
    for scene in ALL.iter().filter(|s| s.name.starts_with("touchpad")) {
        let on = |app: &Desk| {
            let touchpads = (1..=3).filter_map(|k| app.service.host.in_desktop(TouchpadKey(k)));
            touchpads.map(|t| t.is_on).collect::<Vec<_>>()
        };
        let app = scene.open(LARGE, 1.0);
        let mut hand = Hand { app, clicks: 0 };
        let before = on(&hand.app);
        let place = hand.app.view().opened_card().unwrap() as i32;
        let names: Vec<String> = controls(&hand.app).into_iter().map(|c| c.name).collect();
        for name in names {
            hand.page().invoke_open_card(place);
            hand.app.settle();
            // Some go away with the click on another one.
            if controls(&hand.app).iter().any(|c| c.name == name) {
                hand.click(&name);
            }
            let now = on(&hand.app);
            let is_kept = now.iter().zip(&before).all(|(now, was)| *now || !was);
            assert!(is_kept, "{}: {name}", scene.name);
        }
    }
}

// Clicks

/// From the window as it opens: beside a mouse, the click on the touchpad is one of them.
fn count(host: fn() -> FakeHost) {
    let begin = || Hand::at(host());
    let now = |hand: &Hand| has(&hand.app.service.host, PAD);
    let own = now(&begin());

    // As on a Mac: 2, and the same switch gives back what was there.
    let mut hand = begin();
    hand.click("Touchpad");
    assert_eq!(hand.page().get_middle(), Middle::Touchpad);
    hand.click("Mac-style touchpad");
    let on = now(&hand);
    let all = [
        on.natural_scroll,
        on.tap_to_click,
        on.two_finger_right_click,
        on.ignore_while_typing,
    ];
    assert_eq!((all, hand.clicks), ([Some(true); 4], 2));
    hand.with_control(false, "z");
    assert_eq!(now(&hand), own);
    hand.click("Mac-style touchpad");
    hand.click("Mac-style touchpad");
    assert_eq!(now(&hand), own);

    // Another speed: 2.
    let mut hand = begin();
    hand.click("Touchpad");
    hand.click_ruler(0.75);
    assert_eq!((now(&hand).speed, hand.clicks), (Some(5), 2));

    // One of the switches: 2.
    let mut hand = begin();
    hand.click("Touchpad");
    hand.click("Natural scrolling");
    let around = own.natural_scroll.map(|n| !n);
    assert_eq!((now(&hand).natural_scroll, hand.clicks), (around, 2));
    let said = hand.app.done();
    assert_eq!(said == "Natural scrolling on", around == Some(true));

    // As it was: 3, with everything that was changed.
    hand.click("Tap to click");
    assert_eq!(now(&hand).tap_to_click, Some(false));
    // It asks once, in its place.
    hand.click("Restore original settings");
    hand.click("Restore original settings");
    assert_eq!(now(&hand), own);
    assert!(!hand.page().get_can_reset_touchpad());
    hand.with_control(false, "z");
    assert_eq!(now(&hand).tap_to_click, Some(false));

    // Switched off with its key: 1, from wherever the window opens.
    let mut hand = begin();
    let host = hand.app.service.host.clone();
    host.change_in_desktop(PAD, |t| t.is_on = false);
    hand.app.set_keyboard(true);
    hand.app.settle();
    hand.click("Turn on");
    let is_on = host.in_desktop(PAD).unwrap().is_on;
    assert_eq!((is_on, hand.clicks), (true, 1));
    assert_eq!(hand.app.done(), "Touchpad on");
    assert_eq!(now(&hand), own, "and nothing else");
}

#[test]
fn no_task_takes_more_clicks_than_allowed_beside_a_mouse() {
    count(laptop);
    count(gnome);
}

#[test]
fn no_task_takes_more_clicks_than_allowed_without_a_mouse() {
    count(|| only(kde_touchpad()));
    count(|| only(gnome_touchpads()));
}

/// What people could do before takes as many clicks as before.
#[test]
fn the_tasks_of_the_mouse_take_no_click_more() {
    count_clicks_beside(g502(), Some(kde_touchpad()));
}

/// It turns on what is offered here, says what that was, and is no button when there is nothing
/// more.
#[test]
fn like_on_a_mac_turns_on_what_is_missing() {
    let mut talk = talk(laptop());
    assert_eq!(talk.view.is_mac_style(), Some(false));
    talk.act(View::switch_mac_style);
    let said = "Mac-style touchpad on";
    assert_eq!((talk.done(), talk.view.is_mac_style()), (said, Some(true)));
    talk.act(tapping);
    assert_eq!(talk.view.is_mac_style(), Some(false));
    talk.act(View::undo);
    talk.act(View::undo);
    assert_eq!(has(&talk.service.host, PAD), kde_touchpad().now);

    // Not everywhere can two fingers be the right click.
    let mut own = kde_touchpad();
    own.now.two_finger_right_click = None;
    let host = only(own);
    let mut talk = self::talk(host.clone());
    talk.act(View::switch_mac_style);
    assert_eq!(talk.done(), "Mac-style touchpad on");
    assert_eq!(has(&host, PAD).two_finger_right_click, None);
    assert_eq!(talk.view.is_mac_style(), Some(true));

    let mut own = kde_touchpad();
    own.now = speed(0);
    assert_eq!(self::talk(only(own)).view.is_mac_style(), None);
}

/// Natural scrolling, tap to click, two-finger right click, disable while typing.
fn four(now: TouchpadSettings) -> [bool; 4] {
    [
        now.natural_scroll,
        now.tap_to_click,
        now.two_finger_right_click,
        now.ignore_while_typing,
    ]
    .map(Option::unwrap)
}

/// What can happen between turning it on and turning it off.
#[derive(Debug, Clone, Copy)]
enum Turn {
    /// The person clicks this switch here.
    Hand(&'static str),
    /// Or changes tap to click in the settings of the desktop, and comes back.
    Desktop(bool),
    /// The same with something that is none of the four.
    PointerSpeed,
    Mac,
    Undo,
    Reopen,
    Restart,
    Replug,
}

/// Off again, each of the four is as it was or as the person has set it since. What nobody has
/// written down is left alone, except for the two that are unlike other touchpads.
#[test]
fn like_on_a_mac_gives_back_what_was_there() {
    use Turn::*;
    const TAP: &str = "Tap to click";
    const NATURAL: &str = "Natural scrolling";
    // Tap to click before, the person's own; what happens; what is there in the end.
    let table: &[(bool, &[Turn], [bool; 4])] = &[
        (true, &[Mac, Mac], [false, true, false, true]),
        (false, &[Mac, Mac], [false, false, false, true]),
        // Nobody knows what it was, so tapping stays.
        (true, &[Mac, Reopen, Mac], [false, true, false, true]),
        (
            true,
            &[Hand(TAP), Hand(TAP), Mac, Reopen, Mac],
            [false, true, false, true],
        ),
        (
            false,
            &[Hand(TAP), Mac, Reopen, Mac],
            [false, true, false, true],
        ),
        (
            false,
            &[Hand(TAP), Mac, Restart, Mac],
            [false, true, false, true],
        ),
        (
            false,
            &[Hand(TAP), Mac, Replug, Mac],
            [false, true, false, true],
        ),
        // The person's own natural scrolling is no part of it.
        (true, &[Hand(NATURAL), Mac, Mac], [true, true, false, true]),
        // Changed here or in the desktop meanwhile: the last word counts.
        (
            false,
            &[Mac, Hand(TAP), Hand(TAP), Mac],
            [false, true, false, true],
        ),
        (
            false,
            &[Mac, Desktop(false), Desktop(true), Mac],
            [false, true, false, true],
        ),
        (
            true,
            &[Mac, Desktop(false), Hand(TAP), Mac],
            [false, true, false, true],
        ),
        (
            false,
            &[Mac, PointerSpeed, Mac],
            [false, false, false, true],
        ),
        // Taken back, it is as if nobody had clicked.
        (
            true,
            &[Mac, Hand(TAP), Undo, Mac],
            [false, true, false, true],
        ),
        (
            false,
            &[Mac, Hand(TAP), Undo, Mac],
            [false, false, false, true],
        ),
        (false, &[Mac, Mac, Undo, Mac], [false, false, false, true]),
        // It was turned off, and what was there before it that time is long over.
        (
            false,
            &[Mac, Undo, Desktop(true), Mac, Mac],
            [false, true, false, true],
        ),
        (
            false,
            &[Mac, Mac, Desktop(true), Mac, Mac],
            [false, true, false, true],
        ),
    ];
    for (tap, turns, wanted) in table {
        let mut own = kde_touchpad();
        own.now.tap_to_click = Some(*tap);
        let host = only(own);
        let mut talk = talk(host.clone());
        let mut key = PAD;
        for turn in *turns {
            match *turn {
                Hand(name) => talk.act(|v| switch(v, name)),
                Desktop(tap) => {
                    host.change_in_desktop(key, |t| t.now.tap_to_click = Some(tap));
                    talk.act(|v| v.set_keyboard(true));
                }
                PointerSpeed => {
                    host.change_in_desktop(key, |t| t.now.speed = Some(4));
                    talk.act(|v| v.set_keyboard(true));
                }
                Mac => talk.act(View::switch_mac_style),
                Undo => talk.act(View::undo),
                Reopen => talk = self::talk(host.clone()),
                Restart => {
                    host.stop();
                    talk.settle();
                    host.start();
                    talk = self::talk(host.clone());
                }
                Replug => {
                    let same = host.in_desktop(key).unwrap();
                    host.unplug_touchpad(key);
                    talk.settle();
                    key = host.plug_touchpad(same);
                    talk.act(show_touchpad);
                }
            }
        }
        let now = four(has(&host, key));
        assert_eq!(now, *wanted, "tapping {tap}, {turns:?}");
    }

    // Of two, each has its own.
    let host = only(kde_touchpad());
    let second = host.plug_touchpad(TouchpadState {
        which: WhichTouchpad::External,
        now: TouchpadSettings {
            tap_to_click: Some(false),
            ..kde_touchpad().now
        },
        ..kde_touchpad()
    });
    let mut talk = talk(host.clone());
    for i in [0, 1, 0, 1] {
        talk.act(|v| v.show_touchpad(i));
        talk.act(View::switch_mac_style);
    }
    assert_eq!(four(has(&host, PAD)), [false, true, false, true]);
    assert_eq!(four(has(&host, second)), [false, false, false, true]);
}

// Where the window is

/// Nothing jumps under the hand while devices come and go, unless it is the one on the page.
#[test]
fn the_page_stays_until_its_own_device_goes() {
    let host = only(kde_touchpad());
    let mut talk = Talk::new(host.clone());
    assert_eq!(talk.view.notice(), None);
    assert_eq!(talk.view.place(), Place::Touchpad, "there is no mouse");
    assert_eq!(talk.view.cards().len(), 1);
    // Once the person has chosen it.
    talk.act(show_touchpad);
    let mouse = host.plug(g502());
    talk.settle();
    assert_eq!(talk.view.place(), Place::Touchpad);
    host.unplug(mouse);
    talk.settle();
    assert_eq!(talk.view.place(), Place::Touchpad);

    // One built in comes later, and is first in the list.
    let mut external = kde_touchpad();
    external.which = WhichTouchpad::External;
    let other = only(external);
    let mut second = self::talk(other.clone());
    let built_in = other.plug_touchpad(kde_touchpad());
    second.settle();
    assert_eq!(second.view.touchpad().unwrap().key, PAD);
    second.act(|v| v.change_speed(true));
    let speeds = [PAD, built_in].map(|k| has(&other, k).speed);
    assert_eq!(speeds, [Some(1), Some(0)]);

    // With the mouse, the touchpad may go.
    host.plug(g502());
    talk.settle();
    talk.act(|v| v.open_card(0));
    host.unplug_touchpad(PAD);
    talk.settle();
    assert_eq!(talk.view.place(), Place::Mouse);
    host.plug_touchpad(kde_touchpad());
    talk.settle();
    assert_eq!(talk.view.place(), Place::Mouse);

    // Its own page goes with it.
    let host = laptop();
    let mut talk = self::talk(host.clone());
    host.unplug_touchpad(PAD);
    talk.settle();
    assert_eq!(talk.view.place(), Place::Mouse, "the next that is there");
    assert_eq!(talk.done(), "Touchpad: Disconnected");
}

#[test]
fn a_new_service_begins_with_the_mouse() {
    let mut talk = talk(laptop());
    talk.act(|v| v.change_speed(true));
    talk.service.host.stop();
    talk.settle();
    assert_eq!(talk.view.notice().unwrap().button, "Start");
    talk.act(View::act);
    assert_eq!((talk.view.notice(), talk.view.cards().len()), (None, 2));
    assert!(!talk.view.can_undo(), "that was with another service");
    talk.act(show_touchpad);
    talk.act(|v| v.change_speed(true));
    assert_eq!(has(&talk.service.host, PAD).speed, Some(2));
}

/// Nothing of the mouse is on the page of the touchpad, and Ctrl+Z goes back in the order in which
/// things were done, wherever that was.
#[test]
fn one_undo_for_the_mouse_and_the_touchpad() {
    let mut talk = Talk::at_mouse(laptop());
    talk.act(|v| v.change_speed(true));
    let dpi = talk.view.speed().unwrap().text;
    talk.act(show_touchpad);
    assert_eq!(talk.view.speed().unwrap().text, "0");
    assert_eq!(
        (talk.view.battery(), talk.view.status()),
        (None, "Built-in".into())
    );
    assert_eq!(talk.view.said(), "");
    assert!(!talk.view.can_reset_mouse(), "it is of no mouse");
    talk.act(|v| v.change_speed(false));
    talk.act(|v| v.open_card(0));
    assert_eq!(talk.view.speed().unwrap().text, dpi);
    talk.act(View::undo);
    assert_eq!(has(&talk.service.host, PAD).speed, Some(0));
    // It is not the speed on this page.
    let said = "Undone";
    assert_eq!(talk.done(), said);
    assert_eq!(talk.view.speed().unwrap().text, dpi);
    talk.act(View::undo);
    assert_ne!(talk.view.speed().unwrap().text, dpi);
}

#[test]
fn a_touchpad_that_is_gone_has_nothing_to_take_back() {
    let mut talk = Talk::at_mouse(laptop());
    talk.act(|v| v.change_speed(true));
    let dpi = talk.view.speed().unwrap().text;
    talk.act(show_touchpad);
    talk.act(|v| v.change_speed(true));
    talk.act(tapping);
    talk.service.host.unplug_touchpad(PAD);
    talk.settle();
    talk.act(|v| v.open_card(0));
    talk.act(View::undo);
    assert_eq!(talk.done(), "Undone");
    assert_ne!(talk.view.speed().unwrap().text, dpi);
    assert!(!talk.view.can_undo());
}

/// Nor anything of Ratonera's own work, which these settings do not need.
#[test]
fn the_page_has_nothing_that_belongs_to_the_mouse() {
    let mut mouse = g502();
    mouse.link = Link::NoPermission;
    let hand = Hand::at(with_touchpad(with_mouse(mouse), kde_touchpad()));
    hand.page().invoke_open_card(1);
    hand.app.settle();
    let names: Vec<String> = controls(&hand.app).into_iter().map(|c| c.name).collect();
    let expected = [
        // Beside every page.
        "Show sidebar",
        "Refresh",
        "G502 X PLUS",
        "Touchpad",
        "Profile",
        "Settings",
        "More in KDE settings",
        "Mac-style touchpad",
        "Natural scrolling",
        "Tap to click",
        "Two-finger right click",
        "Disable while typing",
        // Its field and its slider.
        "Pointer speed",
        "Scroll speed",
        "Pointer speed",
        "Scroll speed",
    ];
    assert_eq!(names, expected);
    assert_eq!(hand.page().get_status(), "Built-in");
    assert!(hand.page().get_battery().text.is_empty());
    assert_eq!(hand.app.view().troubles(), []);
}

/// Nobody looks at the buttons of the mouse there.
#[test]
fn the_mouse_is_not_watched_beside_the_touchpad() {
    let mut talk = Talk::new(laptop());
    talk.act(|v| v.set_keyboard(true));
    let watches = |talk: &Talk| {
        let asked = talk.service.asked.take();
        asked.into_iter().rev().find_map(|r| match r {
            Request::Watch(mouse) => Some(mouse),
            _ => None,
        })
    };
    assert_eq!(watches(&talk), Some(Some(FIRST)), "it opens on the mouse");
    talk.act(show_touchpad);
    assert_eq!(watches(&talk), Some(None));
    talk.act(|v| v.open_card(0));
    assert_eq!(watches(&talk), Some(Some(FIRST)));
}

// The desktop

#[test]
fn what_was_changed_in_the_desktop_is_seen_when_the_person_comes_back() {
    let mut talk = talk(laptop());
    talk.act(|v| v.change_speed(true));
    assert!(talk.view.can_undo() && talk.view.can_reset_touchpad());
    let host = talk.service.host.clone();
    host.change_in_desktop(PAD, |t| t.now.speed = Some(7));
    talk.settle();
    assert_eq!(
        talk.view.touchpad_settings().speed,
        Some(1),
        "nobody has told"
    );
    talk.act(|v| v.set_keyboard(true));
    assert_eq!(talk.view.touchpad_settings().speed, Some(7));
    assert!(!talk.view.can_undo(), "that would undo what the person did");
    assert!(!talk.view.can_reset_touchpad(), "it is theirs");
    assert_eq!(talk.view.said(), "");

    // Found while something else is changed: both stay, and ours is said.
    host.change_in_desktop(PAD, |t| t.now.natural_scroll = Some(true));
    talk.act(tapping);
    let now = talk.view.touchpad_settings();
    assert_eq!(
        (now.natural_scroll, now.tap_to_click),
        (Some(true), Some(false))
    );
    assert_eq!(talk.done(), "Tap to click off");
    talk.act(View::reset_touchpad);
    let now = has(&host, PAD);
    assert_eq!(
        (now.natural_scroll, now.tap_to_click),
        (Some(true), Some(true))
    );
}

/// The settings of the desktop change while a slider is in the hand: it stays there, the rest is
/// shown at once, and the slider counts when it is let go.
#[test]
fn news_from_the_desktop_leave_the_hand_alone() {
    let mut hand = Hand::at(laptop());
    hand.click("Touchpad");
    let [x, y, width, height] = {
        let sliders = with_role(&hand.app, AccessibleRole::Slider);
        let is_it = |s: &&ElementHandle| s.accessible_label() == Some("Scroll speed".into());
        rect(sliders.iter().find(is_it).unwrap())
    };
    let button = PointerEventButton::Left;
    let at = |part: f32| LogicalPosition::new(x + 12. + part * (width - 24.), y + height / 2.);
    let host = hand.app.service.host.clone();
    rest();
    hand.send(WindowEvent::PointerMoved { position: at(0.5) });
    hand.send(WindowEvent::PointerPressed {
        position: at(0.5),
        button,
    });
    hand.send(WindowEvent::PointerMoved { position: at(1.) });
    let shown = |hand: &Hand| hand.page().get_scroll_speed().words;
    let fast = shown(&hand);
    assert_eq!(fast, "20×");
    host.change_in_desktop(PAD, |t| {
        t.now.natural_scroll = Some(true);
        t.now.scroll_speed = Some(2);
    });
    hand.app.set_keyboard(false);
    hand.app.set_keyboard(true);
    hand.app.settle();
    assert_eq!(shown(&hand), fast);
    let natural = |hand: &Hand| {
        let switches = hand.page().get_switches();
        slint::Model::iter(&switches).any(|s| s.name == "Natural scrolling" && s.now)
    };
    assert!(natural(&hand));
    hand.send(WindowEvent::PointerReleased {
        position: at(1.),
        button,
    });
    assert_eq!(shown(&hand), fast);
    assert_eq!(has(&host, PAD).scroll_speed, Some(14));
}

/// Each time that the window gets the keyboard, because the touchpad is beside every page, and when
/// its own page appears.
#[test]
fn the_desktop_is_asked_when_the_person_comes_back() {
    let looks = |talk: &Talk| {
        let asked = talk.service.asked.take();
        let is_look = |r: &&Request| **r == Request::LookAtDesktop;
        asked.iter().filter(is_look).count()
    };
    let come = |talk: &mut Talk| {
        talk.act(|v| v.set_keyboard(false));
        talk.act(|v| v.set_keyboard(true));
    };
    let mut talk = Talk::at_mouse(laptop());
    looks(&talk);
    come(&mut talk);
    assert_eq!(looks(&talk), 1);
    talk.act(|v| v.change_speed(true));
    assert_eq!(looks(&talk), 0);
    talk.act(show_touchpad);
    assert_eq!(looks(&talk), 1);
    talk.act(|v| v.change_speed(true));
    assert_eq!(looks(&talk), 0);
    come(&mut talk);
    assert_eq!(looks(&talk), 1);
    talk.act(View::show_settings);
    come(&mut talk);
    assert_eq!(looks(&talk), 1);

    // Without a touchpad none is ever changed or switched on, whatever is clicked.
    let mut talk = Talk::new(with_mouse(g502()));
    for click in CLICKS {
        talk.act(click);
    }
    let about = |r: &Request| {
        matches!(
            r,
            Request::SetTouchpad(..)
                | Request::Repair(Repair::Fix(Fix::TouchpadOn(_) | Fix::TouchpadSettings))
        )
    };
    assert!(!talk.service.asked.take().iter().any(about));
}

const OFF: &str = "This touchpad is off";

/// KDE does not tell when the key for the touchpad was pressed. Whoever then comes back here sees
/// it, and has the button on the page of a mouse too.
#[test]
fn a_touchpad_that_was_switched_off_meanwhile_is_found() {
    let mut talk = Talk::new(laptop());
    let host = talk.service.host.clone();
    host.change_in_desktop(PAD, |t| t.is_on = false);
    talk.act(|v| v.open_card(0));
    talk.act(|v| v.set_keyboard(true));
    let beside: Vec<_> = { talk.view.troubles().into_iter() }
        .map(|t| t.found)
        .collect();
    assert_eq!(beside, ["The touchpad is off"]);
    assert_eq!(talk.view.cards()[1].about, "Off");
    talk.act(show_touchpad);
    let troubles = talk.view.troubles();
    let [found] = &troubles[..] else {
        panic!("{troubles:?}");
    };
    assert_eq!((&*found.found, &*found.button), (OFF, "Turn on"));
    talk.act(|v| v.fix(0));
    assert!(host.in_desktop(PAD).unwrap().is_on);
    assert_eq!(talk.done(), "Touchpad on");
    assert_eq!(talk.view.troubles(), []);
}

/// With several, each says it for itself.
#[test]
fn of_several_touchpads_it_is_said_which_one_is_off() {
    let host = three_touchpads();
    for key in [1, 3] {
        host.change_in_desktop(TouchpadKey(key), |t| t.is_on = false);
    }
    let mut talk = Talk::new(host.clone());
    talk.act(|v| v.set_keyboard(true));
    let about: Vec<String> = talk.view.cards().into_iter().map(|c| c.about).collect();
    assert_eq!(about, ["Simulated", "Off", "External", "Off"]);
    talk.act(|v| v.open_card(3));
    talk.act(|v| v.fix(0));
    let is_on = [1, 2, 3].map(|k| host.in_desktop(TouchpadKey(k)).unwrap().is_on);
    assert_eq!(is_on, [false, true, true]);
}

/// A change that did not happen is said everywhere, and then with what it was about.
#[test]
fn what_the_touchpad_refuses_is_said_on_another_page_too() {
    let refuse = |talk: &mut Talk| {
        let refused = News::Answer {
            to: talk.service.take_last(),
            result: Err(Error::Refused("It cannot.".into())),
            now: Some(Ok(talk.service.look())),
        };
        talk.view.hear(refused, 0);
        talk.view.said().to_owned()
    };
    let mut talk = self::talk(laptop());
    talk.service.is_late.set(true);
    talk.act(|v| v.change_speed(true));
    talk.view.open_card(0);
    assert_eq!(refuse(&mut talk), "Touchpad not changed: It cannot.");
    let mut talk = self::talk(laptop());
    talk.service.host.takes_changes(PAD, false);
    talk.service.is_late.set(true);
    talk.act(tapping);
    talk.act(|v| v.open_card(0));
    talk.service.is_late.set(false);
    talk.settle();
    assert_eq!(talk.view.said(), "Touchpad did not accept the change");
}

/// The dialog for the password has no end of its own, and the touchpad needs no permission.
#[test]
fn the_touchpad_does_not_wait_for_the_password_of_the_mouse() {
    let mut mouse = g502();
    mouse.link = Link::NoPermission;
    let host = with_touchpad(with_mouse(mouse), kde_touchpad());
    host.change_in_desktop(PAD, |t| t.is_on = false);
    let mut talk = Talk::new(host.clone());
    let password = Request::Repair(Repair::Fix(Fix::GivePermission));
    assert_eq!(talk.view.troubles()[0].button, "Allow");
    talk.service.is_late.set(true);
    talk.act(|v| v.fix(0));
    assert_eq!(talk.service.take_last(), password);
    talk.service.is_late.set(false);
    talk.view.is_late();

    talk.act(show_touchpad);
    talk.act(|v| v.fix(0));
    assert!(host.in_desktop(PAD).unwrap().is_on);
    assert_eq!(talk.view.announced(), "Touchpad on");
    talk.act(View::open_touchpad_settings);
    assert_eq!(host.touchpad_settings_opened(), 1);
    assert_eq!(talk.view.said(), "Waiting for your password...");

    // It is still not asked for twice.
    talk.service.asked.take();
    talk.act(|v| v.open_card(0));
    assert_eq!(talk.view.troubles()[0].button, "One moment...");
    talk.act(|v| v.fix(0));
    assert!(!talk.service.asked.take().contains(&password));

    // It fails while the person is elsewhere, and the reason is there when they come back.
    talk.act(show_touchpad);
    let failure = Failure {
        why: "That did not work.".into(),
        command: "by hand".into(),
    };
    let now = Ok(talk.service.look());
    talk.view.hear(News::Permission(Err(failure), now), 0);
    assert!(talk.view.troubles().is_empty() && *talk.view.panel() == Panel::Closed);
    // A repair of the touchpad does not take the reason away.
    talk.act(View::open_touchpad_settings);
    assert_eq!(host.touchpad_settings_opened(), 2);
    talk.act(|v| v.open_card(0));
    let found = &talk.view.troubles()[0];
    assert!(found.advice.contains("That did not work."), "{found:?}");
    assert_eq!(found.command, "by hand");
}

/// Many people click twice on everything. The second click must not find another button in the same
/// place. On a switch it is as everywhere: that one again.
#[test]
fn a_double_click_does_no_more_than_a_click() {
    for size in [SMALLEST, SMALL, LARGE] {
        for with_mouse in [false, true] {
            let begin = || {
                let mut own = kde_touchpad();
                own.is_on = false;
                let host = if with_mouse { laptop() } else { no_mouse() };
                if with_mouse {
                    host.unplug_touchpad(PAD);
                }
                let app = Desk::new(with_touchpad(host, own), size, 1.0);
                app.page().invoke_open_card(i32::from(with_mouse));
                app.settle();
                Hand { app, clicks: 0 }
            };
            for name in ["Turn on", "Mac-style touchpad"] {
                let found = controls(&begin().app).into_iter().find(|c| c.name == name);
                let [x, y, width, height] = found.expect(name).at;
                let after = |clicks: usize| {
                    let mut hand = begin();
                    hand.click_at(x + width / 2., y + height / 2.);
                    if clicks == 2 {
                        hand.click_again_at(x + width / 2., y + height / 2.);
                    }
                    let page = hand.page().get_middle();
                    (
                        page,
                        hand.app.view().touchpad_settings(),
                        hand.app.view().troubles().len(),
                    )
                };
                let once = match name {
                    "Turn on" => after(1),
                    _ => (Middle::Touchpad, kde_touchpad().now, 1),
                };
                assert_eq!(after(2), once, "{name} {size:?} {with_mouse}");
            }
        }
    }
}

/// The list of programs is asked for only while somebody looks at it.
#[test]
fn programs_are_asked_for_only_where_they_are_shown() {
    let programs = |talk: &Talk| {
        let asked = talk.service.asked.take();
        asked.iter().filter(|r| **r == Request::Programs).count()
    };
    let mut talk = Talk::at_mouse(laptop());
    talk.act(show_touchpad);
    talk.act(|v| v.change_speed(true));
    talk.service.host.in_front("game", "Game");
    talk.settle();
    talk.act(View::show_settings);
    assert_eq!(programs(&talk), 0);
    talk.act(View::show_profiles);
    assert_eq!(programs(&talk), 1);
    assert_eq!(talk.view.programs()[0].name, "Game");
    // Another one was started meanwhile.
    talk.service.host.in_front("other", "Other");
    talk.settle();
    assert_eq!(talk.view.programs()[0].name, "Other");
}

#[test]
fn what_the_touchpad_does_not_take_is_said_and_goes_back() {
    const NOT_TAKEN: &str = "Touchpad did not accept the change";
    let mut talk = talk(laptop());
    let host = talk.service.host.clone();
    talk.act(|v| v.change_speed(true));
    host.takes_changes(PAD, false);
    for _ in 0..2 {
        talk.act(tapping);
        assert_eq!(talk.view.said(), NOT_TAKEN);
        assert_eq!(talk.view.touchpad_settings().tap_to_click, Some(true));
    }
    talk.act(View::redo);
    assert_eq!(talk.view.touchpad_settings().tap_to_click, Some(true));
    // What it took before can still be taken back.
    host.takes_changes(PAD, true);
    talk.act(View::undo);
    assert_eq!(has(&host, PAD), kde_touchpad().now);
    assert_eq!(talk.view.announced(), "Undone");

    // Switching it on, more than once.
    host.takes_changes(PAD, false);
    host.change_in_desktop(PAD, |t| t.is_on = false);
    talk.act(|v| v.set_keyboard(true));
    for _ in 0..2 {
        talk.act(|v| v.fix(0));
        assert_eq!(talk.view.said(), NOT_TAKEN);
        assert_eq!(talk.view.troubles().len(), 1);
    }
    host.takes_changes(PAD, true);
    talk.act(|v| v.fix(0));
    assert_eq!(talk.done(), "Touchpad on");
    assert_eq!(talk.view.troubles(), []);
}

/// The service shows a change at once, and finds out later that it had no effect.
#[test]
fn a_change_that_is_not_taken_later_goes_back_too() {
    let mut talk = talk(laptop());
    talk.act(|v| v.change_speed(true));
    talk.act(tapping);
    assert_eq!(talk.done(), "Tap to click off");
    let mut truth = talk.service.look();
    let shown = &mut truth.state.touchpads[0];
    shown.now.tap_to_click = Some(true);
    shown.before.tap_to_click = None;
    shown.not_taken = true;
    talk.view.hear(News::Now(Ok(truth.clone())), 0);
    assert_eq!(talk.view.said(), "Touchpad did not accept the change");
    assert_eq!(talk.view.touchpad_settings().tap_to_click, Some(true));
    assert!(talk.view.can_undo(), "the speed");
    // It is said once.
    talk.view.undo();
    talk.view.hear(News::Now(Ok(truth)), 0);
    assert_ne!(talk.view.said(), "");
    assert_eq!(talk.view.touchpad_settings().speed, Some(0), "still wanted");
}

/// "Turn on" is accepted, and only later it is known that it did nothing.
#[test]
fn a_touchpad_that_stays_off_is_not_called_on() {
    let host = laptop();
    host.change_in_desktop(PAD, |t| t.is_on = false);
    let mut talk = talk(host);
    let before = talk.service.look();
    talk.act(|v| v.fix(0));
    // The answer was early.
    let mut truth = before;
    truth.state.touchpads[0].is_on = false;
    talk.view.hear(News::Now(Ok(truth.clone())), 0);
    truth.state.touchpads[0].not_taken = true;
    talk.view.hear(News::Now(Ok(truth)), 0);
    assert_eq!(talk.view.said(), "Touchpad did not accept the change");
    assert_eq!(talk.view.troubles().len(), 1);
}

/// What the service said before it got the change is not taken for its answer.
#[test]
fn news_during_a_change_do_not_disturb_it() {
    let mut talk = talk(laptop());
    let before = talk.service.look();
    talk.service.is_late.set(true);
    talk.act(|v| v.change_speed(true));
    talk.view.hear(News::Now(Ok(before)), 0);
    assert_eq!(talk.view.touchpad_settings().speed, Some(1));
    // It has the first click, and the second one waits.
    talk.act(|v| v.change_speed(true));
    let mut first = talk.service.look();
    first.state.touchpads[0].now.speed = Some(1);
    talk.view.hear(News::Now(Ok(first)), 0);
    assert_eq!(talk.view.touchpad_settings().speed, Some(2));
    talk.service.is_late.set(false);
    talk.settle();
    assert_eq!(has(&talk.service.host, PAD).speed, Some(2));
    assert!(talk.view.can_undo());
}

/// Clicks that are faster than the service are shown at once and travel together.
#[test]
fn a_late_service_gets_the_last_state() {
    let mut talk = talk(laptop());
    talk.service.is_late.set(true);
    for _ in 0..3 {
        talk.act(|v| v.change_speed(true));
    }
    talk.act(tapping);
    assert_eq!(talk.view.touchpad_settings().speed, Some(3));
    assert!(talk.view.can_reset_touchpad(), "already");
    assert_eq!(talk.view.said(), "", "not done, so not said");
    assert!(talk.view.is_saving(), "so the window does not close yet");
    talk.view.is_late();
    assert!(talk.view.said().starts_with("Waiting"));
    talk.service.is_late.set(false);
    talk.settle();
    assert_eq!(talk.done(), "Tap to click off");
    let rest = TouchpadSettings {
        tap_to_click: Some(false),
        ..speed(3)
    };
    let expected = [speed(1), rest].map(|wanted| Request::SetTouchpad(PAD, wanted));
    assert_eq!(talk.service.asked.take(), expected);
    assert!(!talk.view.is_saving());

    // Put back while the first change is on its way.
    let mut talk = self::talk(laptop());
    talk.service.is_late.set(true);
    talk.act(|v| v.change_speed(true));
    talk.act(View::reset_touchpad);
    talk.service.is_late.set(false);
    talk.settle();
    assert_eq!(has(&talk.service.host, PAD), kde_touchpad().now);
}

#[test]
fn a_refused_or_lost_change_leaves_nothing_untrue() {
    let mut talk = talk(laptop());
    talk.service.is_late.set(true);
    talk.act(|v| v.change_speed(true));
    let to = talk.service.take_last();
    let refused = News::Answer {
        to,
        result: Err(Error::Refused("KDE does not answer.".into())),
        now: Some(Ok(talk.service.look())),
    };
    talk.view.hear(refused, 0);
    assert_eq!(talk.view.said(), "Not changed: KDE does not answer.");
    assert_eq!(talk.view.touchpad_settings(), kde_touchpad().now);
    assert!(!talk.view.can_undo());

    for was_done in [true, false] {
        let mut talk = self::talk(laptop());
        talk.service.is_late.set(true);
        talk.act(|v| v.change_speed(true));
        if was_done {
            talk.service.is_late.set(false);
            talk.service.answers();
        }
        let failed = || Error::Failed("It does not answer.".into());
        let lost = News::Answer {
            to: Request::SetTouchpad(PAD, speed(1)),
            result: Err(failed()),
            now: Some(Err(failed())),
        };
        talk.view.hear(lost, 0);
        assert!(talk.view.notice().is_some());
        // It answers again. What was asked never arrives.
        if !was_done {
            talk.service.take_last();
        }
        talk.service.is_late.set(false);
        let now = talk.service.look();
        talk.view.hear(News::Now(Ok(now)), 0);
        talk.settle();
        assert_eq!(talk.view.place(), Place::Touchpad);
        let is = has(&talk.service.host, PAD).speed;
        assert_eq!(is, Some(i8::from(was_done)));
        assert_eq!(talk.view.touchpad_settings().speed, is);
        assert_eq!(talk.view.can_undo(), was_done);
        assert_eq!(talk.view.said().starts_with("Not changed"), !was_done);
    }
}

#[test]
fn a_change_on_its_way_when_the_service_dies_is_not_lost_silently() {
    let mut talk = talk(laptop());
    talk.service.is_late.set(true);
    talk.act(|v| v.change_speed(true));
    talk.view.hear(News::Now(Err(Error::NotRunning)), 0);
    assert_eq!(
        talk.view.said(),
        "Your last change may not have been saved."
    );
}

/// The settings page of the desktop opens, or it is said why it does not.
#[test]
fn the_rest_is_one_click_away() {
    let mut hand = Hand::at(gnome());
    hand.click("Touchpad");
    hand.click("More in GNOME settings");
    assert_eq!(hand.app.service.host.touchpad_settings_opened(), 1);
    // The other window speaks for itself.
    assert_eq!(hand.page().get_said(), "");
    hand.app.service.is_late.set(true);
    hand.click("More in GNOME settings");
    let failed = News::Answer {
        to: Request::Repair(Repair::Fix(Fix::TouchpadSettings)),
        result: Err(Error::Refused("There is no such app.".into())),
        now: None,
    };
    hand.app.tell(failed);
    assert_eq!(hand.page().get_said(), "There is no such app.");
}

#[test]
fn the_words_fit_the_desktop_and_the_touchpad() {
    let words = |host: FakeHost, i: usize| {
        let mut talk = talk(host);
        talk.act(|v| v.show_touchpad(i));
        let v = &talk.view;
        let mut words = vec![v.touchpad_desktop().to_owned(), v.about_off_with_mouse()];
        words.extend(v.switches().into_iter().map(|l| l.hint));
        words.extend(v.troubles().into_iter().map(|t| t.advice));
        words.join("\n")
    };
    let kde = words(laptop(), 0);
    assert!(
        kde.starts_with("KDE\n") && kde.contains("The laptop's keyboard only"),
        "{kde}"
    );
    let external = words(three_touchpads(), 1);
    assert!(external.contains("Its own keyboard only"), "{external}");
    for desktop in ["GNOME", "Cinnamon", "MATE"] {
        let mut all = gnome_touchpads();
        all.desktop = desktop.into();
        (all.off_with_mouse, all.is_on) = (true, false);
        let words = words(with_touchpad(with_mouse(g502()), all), 0);
        assert!(words.contains("The keyboard built together with it only"));
        assert!(words.contains(&format!("{desktop} turns the touchpad off while a mouse")));
        assert!(
            !words.contains("KDE") && !words.contains("laptop"),
            "{words}"
        );
    }
}

/// A line whose setting is not offered is not there.
#[test]
fn only_what_is_offered_is_there() {
    let names = |settings: TouchpadSettings| -> Vec<String> {
        let mut touchpad = kde_touchpad();
        touchpad.now = settings;
        let app = Desk::new(only(touchpad), SMALL, 1.0);
        app.page().invoke_open_card(0);
        app.settle();
        controls(&app).into_iter().map(|c| c.name).collect()
    };
    let all = kde_touchpad().now;
    let with = names(all);
    for (without, gone) in [
        (
            TouchpadSettings { speed: None, ..all },
            &["Pointer speed", "Pointer speed"][..],
        ),
        (
            TouchpadSettings {
                natural_scroll: None,
                ..all
            },
            &["Natural scrolling"],
        ),
        (
            TouchpadSettings {
                scroll_speed: None,
                ..all
            },
            &["Scroll speed", "Scroll speed"],
        ),
        (
            TouchpadSettings {
                tap_to_click: None,
                ..all
            },
            &["Tap to click"],
        ),
        (
            TouchpadSettings {
                ignore_while_typing: None,
                ..all
            },
            &["Disable while typing"],
        ),
    ] {
        let expected: Vec<_> = with
            .iter()
            .filter(|n| !gone.contains(&n.as_str()))
            .collect();
        let found = names(without);
        assert_eq!(found.iter().collect::<Vec<_>>(), expected);
        assert_eq!(found.len() + gone.len(), with.len());
    }
}

#[test]
fn both_ends_of_the_speeds_are_said() {
    let mut talk = talk(laptop());
    for faster in [true, false] {
        for _ in 0..25 {
            talk.act(|v| v.nudge_slider(Slide::ScrollSpeed, faster));
            talk.act(|v| v.change_speed(faster));
        }
        let end = if faster { "Maximum" } else { "Minimum" };
        assert_eq!(talk.view.said(), format!("{end} reached"));
        let now = has(&talk.service.host, PAD);
        let ends = if faster { (10, 14) } else { (-10, 0) };
        assert_eq!((now.speed, now.scroll_speed), (Some(ends.0), Some(ends.1)));
    }
    assert_eq!(talk.view.slider(Slide::ScrollSpeed).unwrap().1, "0.1×");
}

#[test]
fn several_touchpads_have_settings_of_their_own() {
    let mut hand = Hand::at(three_touchpads());
    let host = hand.app.service.host.clone();
    let speeds = || [1, 2, 3].map(|k| has(&host, TouchpadKey(k)).speed.unwrap());
    hand.click("Touchpad");
    assert_eq!(hand.page().get_title(), "Built-in touchpad");
    hand.click_ruler(1.);
    hand.click("SINO WEALTH USB Composite Device Touchpad");
    let title = hand.page().get_title();
    assert_eq!(title, "SINO WEALTH USB Composite Device Touchpad");
    hand.click_ruler(0.);
    assert_eq!(speeds(), [10, 0, -10]);
    hand.with_control(false, "z");
    hand.with_control(false, "z");
    assert_eq!(speeds(), [0, 0, 0]);
}

/// `ratonera status` says it. In the window nothing is wrong.
#[test]
fn a_desktop_without_these_settings_is_no_fault() {
    let host = with_mouse(g502());
    host.edit_general(|s| s.no_touchpads = Some("Not on this desktop.".into()));
    let mut talk = Talk::new(host.clone());
    assert_eq!(talk.view.troubles(), []);
    talk.act(|v| v.open_card(0));
    assert_eq!(talk.view.troubles(), []);
}

/// The mouse alone is put back, and so are all of them: the touchpad has its own way back.
#[test]
fn putting_mice_back_leaves_the_touchpad_alone() {
    for all in [false, true] {
        let mut talk = talk(laptop());
        talk.act(|v| v.change_speed(true));
        talk.act(|v| v.open_card(0));
        talk.act(|v| v.change_speed(true));
        if all {
            talk.act(View::put_all_back);
        } else {
            assert!(talk.view.can_reset_mouse());
            talk.act(View::reset_mouse);
        }
        let said = talk.done();
        assert!(said.ends_with(" reset"), "{said}");
        assert_eq!(talk.service.config(FIRST), None);
        assert_eq!(has(&talk.service.host, PAD).speed, Some(1));
    }
}

/// The button to look for a mouse is above the touchpad.
#[test]
fn without_a_mouse_one_button_looks_for_one() {
    let host = only(kde_touchpad());
    host.change_in_desktop(PAD, |t| t.is_on = false);
    let mut hand = Hand::at(host);
    hand.app.service.asked.take();
    hand.click("Refresh");
    let look = Request::Repair(Repair::Fix(Fix::LookAgain));
    assert!(hand.app.service.asked.take().contains(&look));
    let is_on = hand.app.service.host.in_desktop(PAD).unwrap().is_on;
    assert!(!is_on, "another button does that");
}

#[test]
fn the_touchpad_is_switched_on_with_the_keyboard_alone() {
    let hand = Hand::at(laptop());
    let host = hand.app.service.host.clone();
    host.change_in_desktop(PAD, |t| t.is_on = false);
    hand.tab_to("Touchpad");
    hand.key(Key::Return);
    assert_eq!(hand.page().get_middle(), Middle::Touchpad);
    hand.tab_to("Turn on");
    hand.key(Key::Return);
    assert!(host.in_desktop(PAD).unwrap().is_on);
    // The button is gone, and the keys still work.
    hand.tab_to("Tap to click");
    hand.key(" ");
    assert_eq!(has(&host, PAD).tap_to_click, Some(false));
    hand.with_control(false, "z");
    assert_eq!(has(&host, PAD).tap_to_click, Some(true));
    hand.with_control(true, "Z");
    assert_eq!(has(&host, PAD).tap_to_click, Some(false));
    // There are no tabs here, and Esc leaves nothing.
    hand.with_control(false, "1");
    hand.key(Key::Escape);
    assert_eq!(hand.page().get_middle(), Middle::Touchpad);
    hand.with_control(false, "p");
    assert_eq!(hand.page().get_middle(), Middle::Profiles);
    assert_eq!(focused(&hand.app).unwrap().name, "Profile");
}

/// Some buttons go away with their own click.
#[test]
fn the_keyboard_outlives_what_had_it_here_too() {
    for (scene, name) in [
        ("touchpad-off", "Turn on"),
        ("touchpad", "Mac-style touchpad"),
    ] {
        let hand = Hand::in_scene(scene);
        hand.tab_to(name);
        hand.key(Key::Return);
        hand.key(Key::Escape);
        assert_eq!(hand.page().get_middle(), Middle::Touchpad, "{name}");
        hand.with_control(false, "p");
        assert_eq!(hand.page().get_middle(), Middle::Profiles, "{name}");
        assert_eq!(focused(&hand.app).unwrap().name, "Profile", "{name}");
    }
}

/// Each line by its name, with what it does now.
#[test]
fn a_screen_reader_hears_what_each_line_does_now() {
    let hand = Hand::in_scene("touchpad");
    let switches = with_role(&hand.app, AccessibleRole::Switch);
    let expected = hand.app.view().switches();
    assert_eq!(expected.len(), 4);
    for line in expected {
        let named = |e: &&i_slint_backend_testing::ElementHandle| {
            e.accessible_label().is_some_and(|l| l == line.name)
        };
        let found = switches.iter().find(named).unwrap();
        assert_eq!(
            found.accessible_checked(),
            Some(line.is_now),
            "{}",
            line.name
        );
        assert_eq!(found.accessible_description().unwrap(), line.hint);
    }
}

// Together

/// Through the thread that talks to the service, and a bus.
#[test]
fn a_touchpad_is_changed_over_a_bus() {
    let bus = PrivateBus::start();
    let host = laptop();
    let _service = serve(Arc::new(host.clone()), bus.address()).unwrap();
    let program = Program::start(bus.address());
    program.until_there();
    program.page().invoke_open_card(1);
    program.page().invoke_switch(1);
    program.until("it is done", |p| {
        p.get_announced().contains("Tap to click off")
    });
    assert_eq!(has(&host, PAD).tap_to_click, Some(false));
    // Closed at once after a click.
    program.page().invoke_change_speed(true);
    program.close();
    assert_eq!(has(&host, PAD).speed, Some(1));
}
