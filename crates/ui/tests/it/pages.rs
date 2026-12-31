//! Lights, macros, the second actions, the pointer options and a low battery.
use crate::common::{Desk, FIRST, Talk, with_mouse};
use crate::scenes::{
    BACK, FORWARD, LIGHTS, LONG, MACROS, nobody_knows_where, one_light, set_macros, unknown_rate,
};
use crate::window::{
    Hand, SMALL, SMALLEST, controls, focused, g502, rect, rest, scrolled_away, with_role,
};
use i_slint_backend_testing::{AccessibleRole, ElementHandle, mock_elapsed_time};
use ratonera_ipc::{Error, Fix, Host as _, KeyToHold, Link};
use ratonera_model::ipc::{Battery, BatteryLevel, Topic, Unavailable};
use ratonera_model::{
    Action, DESKTOP, LightEffect, LightKind, Lighting, Macro, MacroMode, MacroStep, MouseProfile,
    ProfileId, Rgb, Settings,
};
use ratonera_ui::demo;
use ratonera_ui::view::{Field, News, Number, Panel, Repair, Request, Slide, Tab, View};
use ratonera_ui::window::{NumberKind, PanelKind, SlideKind};
use slint::LogicalPosition;
use slint::platform::{Key, PointerEventButton, WindowEvent};
use std::time::Duration;

const BLUE: Rgb = Rgb { r: 0, g: 0, b: 255 };

fn talk() -> Talk {
    Talk::at_mouse(with_mouse(g502()))
}

/// What the mouse has in "Desktop".
fn profile(talk: &Talk) -> MouseProfile {
    talk.service.own(FIRST)
}

/// Typed into a field, and Enter.
fn type_in(talk: &mut Talk, field: Field, text: &str) {
    talk.act(|v| {
        v.typing(field, text);
        v.go_on();
    });
}

/// The macro at this place, as the service has it.
fn a_macro(hand: &Hand, i: usize) -> Macro {
    hand.app.service.saved().macros.swap_remove(i)
}

/// What the mouse shows, a preview included.
fn shown(talk: &Talk) -> Option<Lighting> {
    talk.service.look().state.mice[0].lighting.clone()
}

/// Somewhere in the window.
fn says(app: &Desk, words: &str) -> bool {
    let has = |e: &ElementHandle| e.accessible_label().is_some_and(|l| l.contains(words));
    with_role(app, AccessibleRole::Text).iter().any(has)
}

fn effect(talk: &mut Talk, name: &str) {
    let i = talk.view.effects().iter().position(|e| e.name == name);
    talk.act(|v| v.choose_effect(i.unwrap()));
}

fn color(talk: &mut Talk, name: &str) {
    let i = talk.view.swatches().iter().position(|s| s.name == name);
    talk.act(|v| v.choose_color(i.unwrap()));
}

fn tries(talk: &Talk) -> usize {
    let asked = talk.service.asked.borrow();
    let is_try = |r: &&Request| matches!(r, Request::Try(Some(_)));
    asked.iter().filter(is_try).count()
}

/// From the page of the mouse; what the table asks for is counted from the first page in
/// `window::count_clicks_beside`.
#[test]
fn no_other_task_takes_more_clicks_than_needed() {
    let lighting = |hand: &Hand| hand.own().lighting.unwrap().effect;
    // A ready-made colour: 2.
    let mut hand = Hand::new(g502());
    hand.click("Lighting");
    hand.click("Blue");
    let blue = LightEffect::Static { color: BLUE };
    assert_eq!((lighting(&hand), hand.clicks), (blue, 2));
    hand.with_control(false, "z");
    assert_eq!(hand.own().lighting, None);

    // The macro of a button, from the button: 2.
    let mut hand = Hand::new(g502());
    set_macros(&hand.app);
    hand.click_drawing("Back");
    hand.click("Edit macro");
    assert_eq!(hand.app.view().tab(), Tab::Macros);
    assert_eq!(hand.page().get_macro_name(), "Reload and heal");
    assert_eq!(hand.clicks, 2);

    // One that is there already, on another button: 3.
    let mut hand = with_macros();
    hand.click("Build a wall");
    hand.click("Assign to button");
    hand.click_drawing("Forward");
    assert_eq!(
        (hand.does("Forward").as_str(), hand.clicks),
        ("Build a wall", 3)
    );

    // The second actions and the button for them: 2, and then as in the first.
    let mut hand = Hand::new(g502());
    hand.click("Second actions");
    hand.click_drawing("Back");
    assert_eq!(hand.own().buttons[&"back".into()], Action::GShift);
    hand.clicks = 0;
    hand.click_drawing("Forward");
    hand.click("Copy");
    assert_eq!((hand.does("Forward").as_str(), hand.clicks), ("Copy", 2));
    hand.click("Default");
    assert_eq!(
        hand.does("Forward"),
        "Forward",
        "the normal set is as it was"
    );
    // It is only what the page shows: the button still opens the other set.
    assert_eq!(hand.own().buttons[&"back".into()], Action::GShift);
    assert!(is_marked(&hand, "Default") && !is_marked(&hand, "Second actions"));

    // Another polling rate: 2.
    let mut hand = Hand::in_scene("not-everything");
    hand.click("Polling rate");
    hand.click("500 Hz");
    assert_eq!(hand.own().report_rate_hz, Some(500));
    assert_eq!(hand.clicks, 2);
}

/// Everything on the new pages without a pointer.
#[test]
fn the_new_pages_work_with_the_keyboard_alone() {
    let hand = Hand::new(g502());
    hand.with_control(false, "2");
    hand.tab_to("Blue");
    hand.key(Key::Return);
    let lighting = |hand: &Hand| hand.own().lighting.unwrap();
    assert_eq!(lighting(&hand).effect, LightEffect::Static { color: BLUE });
    hand.tab_to("Brightness");
    hand.key(Key::RightArrow);
    hand.key(Key::RightArrow);
    hand.key(Key::LeftArrow);
    assert_eq!(lighting(&hand).brightness, 65);
    hand.tab_to("Light 3, Blue");
    hand.key(Key::Return);
    hand.tab_to("Red");
    hand.key(Key::Return);
    let LightEffect::PerLed { colors } = lighting(&hand).effect else {
        panic!("{:?}", lighting(&hand));
    };
    assert_eq!((colors[1], colors[2]), (BLUE, Rgb { r: 255, g: 0, b: 0 }));

    // The panel takes the keyboard and gives it back.
    hand.tab_to("Custom color");
    hand.key(Key::Return);
    assert_eq!(focused(&hand.app).unwrap().name, "Color");
    hand.tab_to("Hex code of the color");
    hand.with_control(false, "a");
    for letter in "00ff00".chars() {
        hand.key(letter);
    }
    hand.key(Key::Return);
    assert_eq!(hand.page().get_color_code(), "#00FF00");
    hand.key(Key::Escape);
    let back = focused(&hand.app).unwrap().name;
    assert_eq!(back, "Custom color");

    // A macro from nothing to a button.
    hand.with_control(false, "3");
    hand.tab_to("Record macro");
    hand.key(Key::Return);
    assert_eq!(hand.page().get_panel(), PanelKind::Record);
    hand.app.key(30, true, 0);
    hand.app.key(30, false, 80);
    hand.app.key(1, true, 400);
    mock_elapsed_time(Duration::from_millis(1100));
    hand.app.settle();
    assert_eq!(a_macro(&hand, 0).name, "Recording 1");
    hand.tab_to("Name of the macro");
    hand.with_control(false, "a");
    for letter in "Jump".chars() {
        hand.key(letter);
    }
    hand.key(Key::Return);
    assert_eq!(a_macro(&hand, 0).name, "Jump");
    hand.tab_to("A");
    hand.key(" ");
    hand.tab_to("how long A is held");
    hand.key(Key::UpArrow);
    assert_eq!(a_macro(&hand, 0).steps[1], MacroStep::Delay { ms: 90 });
    hand.tab_to("Assign to button");
    hand.key(Key::Return);
    hand.tab_to("Back");
    hand.key(Key::Return);
    assert_eq!(hand.does("Back"), "Jump");
    // And to its keys again.
    hand.key(Key::Return);
    hand.tab_to("Edit macro");
    hand.key(Key::Return);
    assert_eq!(focused(&hand.app).unwrap().name, "Jump");
}

/// Esc takes back what waits for a click, and nothing is changed.
#[test]
fn esc_ends_waiting_for_a_button() {
    let hand = Hand::new(g502());
    hand.tab_to("Second actions");
    hand.key(" ");
    assert!(hand.page().get_placing() && hand.page().get_second());
    hand.key(Key::Escape);
    assert!(!hand.page().get_placing() && !hand.page().get_second());
    assert_eq!(hand.app.service.saved(), Settings::default());
}

/// A screen reader gets the state, not only the name.
#[test]
fn a_screen_reader_hears_the_new_pages() {
    let hand = Hand::new(g502());
    hand.page().invoke_turn_to(LIGHTS);
    hand.page().invoke_choose_color(1);
    hand.app.settle();
    let sliders = with_role(&hand.app, AccessibleRole::Slider);
    let slider = { sliders.iter() }.find(|s| s.accessible_label() == Some("Brightness".into()));
    let slider = slider.unwrap();
    assert_eq!(slider.accessible_value().unwrap(), "60%");
    slider.invoke_accessible_increment_action();
    hand.app.settle();
    let sliders = with_role(&hand.app, AccessibleRole::Slider);
    let slider = { sliders.iter() }.find(|s| s.accessible_label() == Some("Brightness".into()));
    assert_eq!(slider.unwrap().accessible_value().unwrap(), "65%");
    let is_chosen = |name: &str| {
        let buttons = with_role(&hand.app, AccessibleRole::Button);
        let button = { buttons.iter() }.find(|b| b.accessible_label() == Some(name.into()));
        button.unwrap().accessible_item_selected()
    };
    assert_eq!(is_chosen("Red"), Some(true));
    assert_eq!(is_chosen("Blue"), Some(false));
    assert_eq!(is_chosen("Static"), Some(true));
    assert_eq!(is_chosen("All lights"), Some(true));

    set_macros(&hand.app);
    hand.page().invoke_turn_to(MACROS);
    hand.page().invoke_choose_key(1);
    hand.app.settle();
    let steps = with_role(&hand.app, AccessibleRole::Button);
    let step = { steps.iter() }.find(|b| b.accessible_label() == Some("2".into()));
    let said = step.unwrap().accessible_description().unwrap();
    assert_eq!(said, "after 500 ms, held 60 ms");
    let names: Vec<String> = controls(&hand.app).into_iter().map(|c| c.name).collect();
    for name in [
        "Less, wait before 2",
        "More, how long 2 is held",
        "Remove key 2",
    ] {
        assert!(names.iter().any(|n| n == name), "{name}: {names:?}");
    }
}

/// The page asks nothing of a mouse that cannot do it.
#[test]
fn lights_follow_what_the_mouse_can_do() {
    let mut none = g502();
    none.mouse.capabilities.lights = None;
    let mut view = demo::view(none.clone());
    assert!(!view.tabs().contains(&Tab::Lights));
    view.turn_to(Tab::Macros);
    assert_eq!(view.tabs(), [Tab::Buttons, Tab::Macros]);
    assert_eq!(view.tab(), Tab::Macros);

    none.unavailable.push(Unavailable {
        about: Topic::Lights,
        why: "Its lights are not known yet.".into(),
    });
    // A page on which nothing can be chosen helps nobody. The reason is in `ratonera status`.
    let view = demo::view(none);
    assert!(!view.tabs().contains(&Tab::Lights));
    assert!(view.effects().is_empty() && view.swatches().is_empty() && view.lamps().is_empty());

    let mut little = g502();
    let lights = little.mouse.capabilities.lights.as_mut().unwrap();
    lights
        .values
        .effects
        .retain(|kind| *kind == LightKind::Cycle);
    lights.values.idle_off_from_s = None;
    let mut view = demo::view(little);
    let names: Vec<String> = view.effects().into_iter().map(|e| e.name).collect();
    assert_eq!(names, ["Device default", "Color cycle"]);
    view.choose_effect(1);
    assert!(view.swatches().is_empty() && !view.can_choose_lamps());
    let lighting = view.own().lighting.unwrap();
    assert_eq!(lighting.idle_off_s, 0, "it cannot tell when it lies still");

    // The page goes when the lights do, and the person is not left on it.
    let mut talk = talk();
    talk.view.turn_to(Tab::Lights);
    let edit = |m: &mut ratonera_ipc::MouseState| m.mouse.capabilities.lights = None;
    talk.service.host.edit(FIRST, edit);
    talk.settle();
    assert_eq!(talk.view.tab(), Tab::Buttons);
}

#[test]
fn a_colour_keeps_the_effect_and_the_other_lights() {
    let mut talk = talk();
    talk.view.turn_to(Tab::Lights);
    assert!(talk.view.effects()[0].is_now, "nothing is set");
    effect(&mut talk, "Breathing");
    color(&mut talk, "Blue");
    let set = profile(&talk).lighting.unwrap();
    assert!(matches!(
        set.effect,
        LightEffect::Breathing { color: BLUE, .. }
    ));
    // Lights that are off come on.
    effect(&mut talk, "Off");
    color(&mut talk, "Blue");
    let set = profile(&talk).lighting.unwrap();
    assert_eq!(set.effect, LightEffect::Static { color: BLUE });
    assert_eq!((set.brightness, set.idle_off_s), (60, 300));

    talk.act(|v| v.choose_lamp(2));
    color(&mut talk, "Off");
    let LightEffect::PerLed { colors } = profile(&talk).lighting.unwrap().effect else {
        panic!("not each by itself");
    };
    let dark = Rgb { r: 0, g: 0, b: 0 };
    assert_eq!((colors.len(), colors[1], colors[2]), (8, BLUE, dark));
    assert!(talk.done().starts_with("Light 3 set to off"));
    // The same light again: all of them.
    talk.act(|v| v.choose_lamp(2));
    color(&mut talk, "Blue");
    let set = profile(&talk).lighting.unwrap();
    assert_eq!(set.effect, LightEffect::Static { color: BLUE });

    effect(&mut talk, "Device default");
    assert_eq!(profile(&talk).lighting, None);
    // Every effect that is offered is one that the service accepts.
    for i in 0..talk.view.effects().len() {
        talk.act(|v| v.choose_effect(i));
        assert!(talk.view.effects()[i].is_now, "{i}: {}", talk.done());
    }
}

#[test]
fn a_written_colour_is_taken_or_explained() {
    let mut talk = talk();
    type_in(&mut talk, Field::Color, "0000ff");
    assert_eq!(talk.view.color_code(), "#0000FF");
    type_in(&mut talk, Field::Color, "sky blue");
    assert!(
        talk.view.said().contains("Enter a code such as #"),
        "{}",
        talk.done()
    );
    assert_eq!(talk.view.color_code(), "#0000FF");
    type_in(&mut talk, Field::Color, "#123456");
    assert_eq!(talk.done(), "Lighting set to #123456");
}

/// The mouse shows what is under the hand; one step in the history when it lets go.
#[test]
fn dragging_shows_at_once_and_saves_at_the_end() {
    let mut talk = talk();
    color(&mut talk, "Blue");
    let before = profile(&talk);
    talk.act(|v| v.slide(Slide::Brightness, 0.8));
    assert_eq!(shown(&talk).unwrap().brightness, 80);
    assert_eq!(profile(&talk), before, "nothing is saved");
    // Ten times a second, however often the hand moves.
    for step in 0..50 {
        talk.act(|v| v.slide(Slide::Brightness, step as f32 / 100.));
    }
    assert_eq!(tries(&talk), 1);
    talk.act(View::try_again);
    assert_eq!((shown(&talk).unwrap().brightness, tries(&talk)), (49, 2));
    // Held still: it is repeated before the ten seconds of a preview are over, and not all the
    // time.
    for _ in 0..200 {
        talk.act(View::try_again);
        talk.service.host.pass(Duration::from_millis(100));
        talk.settle();
        assert_eq!(shown(&talk).unwrap().brightness, 49);
    }
    assert_eq!(tries(&talk), 6);
    talk.act(|v| v.slide_to(Slide::Brightness, 0.3));
    assert_eq!(profile(&talk).lighting.unwrap().brightness, 30);
    assert_eq!(shown(&talk).unwrap().brightness, 30);
    talk.act(View::undo);
    assert_eq!(profile(&talk), before, "one step back");
}

/// Back where it began there is nothing to save, and the mouse must not keep what was tried.
#[test]
fn a_drag_that_changes_nothing_leaves_nothing() {
    let mut talk = talk();
    color(&mut talk, "Blue");
    for stop in [
        (|v: &mut View| v.slide_to(Slide::Brightness, 0.6)) as fn(&mut View),
        View::stop_sliding,
        |v| v.turn_to(Tab::Macros),
    ] {
        talk.view.turn_to(Tab::Lights);
        talk.act(|v| v.slide(Slide::Brightness, 0.9));
        assert_eq!(shown(&talk).unwrap().brightness, 90);
        talk.act(stop);
        assert_eq!(shown(&talk).unwrap().brightness, 60);
        assert_eq!(profile(&talk).lighting.unwrap().brightness, 60);
        assert!(!talk.view.is_trying());
    }
}

/// By a button of the mouse, for example: the other profile keeps its own lights.
#[test]
fn the_profile_changes_during_a_drag() {
    let mut talk = talk();
    talk.act(View::show_profiles);
    talk.act(View::new_profile);
    talk.act(|v| v.add_program(0));
    talk.act(|v| v.open_card(0));
    color(&mut talk, "Blue");
    talk.act(|v| v.slide(Slide::Brightness, 0.9));
    talk.act(|v| v.slide(Slide::Brightness, 0.8));
    let person = talk.service.host.connect(Box::new(|_| {}));
    let other = talk.service.saved().profiles[1].id.clone();
    person.choose_profile(Some(&other)).unwrap();
    talk.settle();
    assert_eq!(talk.view.profile_name(), "Factorio");
    // It follows "Desktop", so what was tried is over and what is saved is there.
    assert_eq!(talk.view.lighting().unwrap().brightness, 60);
    talk.act(View::try_again);
    assert_eq!(shown(&talk).unwrap().brightness, 60);
    talk.act(|v| v.slide_to(Slide::Brightness, 0.8));
    let saved = talk.service.saved();
    let light = |profile: &ProfileId| saved.mouse_profile("g502-x-plus", profile).lighting;
    assert_eq!(light(&DESKTOP).unwrap().brightness, 60);
    assert_eq!(
        light(&other).unwrap().brightness,
        80,
        "the hand has let go there"
    );
}

/// While the service is slow there is one question at a time, and the last colour wins.
#[test]
fn late_lost_and_refused_previews() {
    let mut talk = talk();
    color(&mut talk, "Blue");
    talk.service.is_late.set(true);
    talk.act(|v| v.slide(Slide::Brightness, 0.8));
    for step in 1..30 {
        talk.act(|v| v.slide(Slide::Brightness, step as f32 / 100.));
        talk.act(View::try_again);
    }
    talk.act(|v| v.slide_to(Slide::Brightness, 0.4));
    talk.service.is_late.set(false);
    talk.settle();
    assert_eq!((tries(&talk), shown(&talk).unwrap().brightness), (1, 40));

    // Refused: it is said, and not asked again ten times a second.
    talk.service.is_late.set(true);
    talk.act(|v| v.slide(Slide::Brightness, 0.8));
    let to = talk.service.take_last();
    let result = Err(Error::Refused("The mouse is busy.".into()));
    talk.service.is_late.set(false);
    talk.view.hear(
        News::Answer {
            to,
            result,
            now: None,
        },
        0,
    );
    talk.settle();
    assert_eq!(talk.view.said(), "The mouse is busy.");
    let before = tries(&talk);
    for _ in 0..20 {
        talk.act(View::try_again);
    }
    assert_eq!(tries(&talk), before);

    // The change itself is refused: the mouse goes back, and the page too.
    talk.act(|v| v.slide(Slide::Brightness, 0.7));
    talk.act(View::try_again);
    assert_eq!(shown(&talk).unwrap().brightness, 70);
    talk.service.is_late.set(true);
    talk.act(|v| v.slide_to(Slide::Brightness, 0.7));
    let to = talk.service.take_last();
    assert!(matches!(to, Request::Save { .. }), "{to:?}");
    talk.service.is_late.set(false);
    let result = Err(Error::Refused("The disk is full.".into()));
    let now = Some(Ok(talk.service.look()));
    talk.view.hear(News::Answer { to, result, now }, 0);
    talk.settle();
    assert_eq!(talk.view.said(), "Not changed: The disk is full.");
    assert_eq!(talk.view.lighting().unwrap().brightness, 40);
    assert_eq!(shown(&talk).unwrap().brightness, 40);

    // The service goes away under the hand.
    talk.act(|v| v.slide(Slide::Brightness, 0.9));
    talk.view.hear(News::Now(Err(Error::NotRunning)), 0);
    assert!(!talk.view.is_trying());
}

/// With the pointer, on the real slider.
#[test]
fn the_slider_is_dragged() {
    let hand = Hand::new(g502());
    hand.page().invoke_turn_to(LIGHTS);
    hand.page().invoke_choose_color(1);
    hand.app.settle();
    rest();
    let sliders = with_role(&hand.app, AccessibleRole::Slider);
    let [x, y, width, height] = rect(
        { sliders.iter() }
            .find(|s| s.accessible_label() == Some("Brightness".into()))
            .unwrap(),
    );
    let button = PointerEventButton::Left;
    let at = |part: f32| LogicalPosition::new(x + 12. + part * (width - 24.), y + height / 2.);
    let shown = |hand: &Hand| {
        let mice = hand.app.service.look().state.mice;
        mice[0].lighting.clone().unwrap().brightness
    };
    hand.send(WindowEvent::PointerMoved { position: at(0.2) });
    hand.send(WindowEvent::PointerPressed {
        position: at(0.2),
        button,
    });
    assert_eq!(shown(&hand), 20);
    hand.send(WindowEvent::PointerMoved { position: at(0.9) });
    assert_eq!(shown(&hand), 20, "not faster than the service takes them");
    mock_elapsed_time(Duration::from_millis(110));
    hand.app.settle();
    assert_eq!(shown(&hand), 90);
    let saved = |hand: &Hand| hand.own().lighting.unwrap().brightness;
    assert_eq!(saved(&hand), 60);
    hand.send(WindowEvent::PointerReleased {
        position: at(0.9),
        button,
    });
    assert_eq!(saved(&hand), 90);
    let asked = hand.app.service.asked.borrow().len();
    mock_elapsed_time(Duration::from_secs(20));
    hand.app.settle();
    assert_eq!(
        hand.app.service.asked.borrow().len(),
        asked,
        "nothing goes on"
    );
}

/// The slider goes with its panel, so nobody is told that the hand has let go.
#[test]
fn esc_ends_a_drag_in_the_light_options() {
    for slider in ["Color", "Saturation"] {
        let hand = Hand::new(g502());
        hand.page().invoke_turn_to(LIGHTS);
        hand.page().invoke_choose_color(1);
        hand.page().invoke_show_light_options();
        hand.app.settle();
        rest();
        let sliders = with_role(&hand.app, AccessibleRole::Slider);
        let is_it = |s: &&_| ElementHandle::accessible_label(s) == Some(slider.into());
        let [x, y, width, height] = rect({ sliders.iter() }.find(is_it).unwrap());
        let button = PointerEventButton::Left;
        let at = |part: f32| LogicalPosition::new(x + part * width, y + height / 2.);
        let before = hand.own();
        hand.send(WindowEvent::PointerMoved { position: at(0.3) });
        hand.send(WindowEvent::PointerPressed {
            position: at(0.3),
            button,
        });
        // The panel can be scrolled, so it waits a moment for that.
        rest();
        hand.send(WindowEvent::PointerMoved { position: at(0.6) });
        assert!(hand.app.view().is_trying());
        hand.key(Key::Escape);
        hand.send(WindowEvent::PointerReleased {
            position: at(0.6),
            button,
        });
        assert_eq!(hand.app.view().panel(), &Panel::Closed);
        assert!(!hand.app.view().is_trying(), "{slider}");
        let shown = hand.app.service.look().state.mice.remove(0).lighting;
        assert_eq!((shown, hand.own()), (before.lighting.clone(), before));
        // Until what was said before is gone.
        for _ in 0..20 {
            mock_elapsed_time(Duration::from_secs(1));
        }
        assert_eq!(slint::platform::duration_until_next_timer_update(), None);
    }
}

/// On the drawing itself, and not only on the numbers below it.
#[test]
fn a_light_is_chosen_on_the_drawing() {
    let mut hand = Hand::new(g502());
    hand.click("Lighting");
    let view = hand.app.view();
    let lamps = view.lamps();
    let drawing = view.drawing();
    for (i, lamp) in lamps.iter().enumerate() {
        let [x, y] = lamp.at.unwrap();
        let found = view.lamp_at(x * drawing.width, y * drawing.height);
        assert_eq!(found, Some(i));
    }
    assert_eq!(view.lamp_at(5., 5.), None);
    drop(view);
    hand.page().invoke_choose_lamp(4);
    assert_eq!(hand.page().get_lamp(), 4);
    hand.click("All lights");
    assert_eq!(hand.page().get_lamp(), -1);
    let one = Desk::at_mouse(one_light(), SMALL, 1.0);
    one.page().invoke_turn_to(LIGHTS);
    one.page().invoke_choose_lamp(0);
    assert_eq!(one.page().get_lamp(), -1, "one is all there is");
}

#[test]
fn any_colour_and_when_it_goes_dark() {
    let mut talk = talk();
    color(&mut talk, "White");
    talk.act(View::show_light_options);
    assert_eq!(*talk.view.panel(), Panel::Lights);
    // From white the first touch of the strip gives the full colour.
    talk.act(|v| v.slide_to(Slide::Hue, 2. / 3.));
    assert_eq!(talk.view.color_code(), "#0000FF");
    talk.act(|v| v.slide_to(Slide::Strength, 0.));
    assert_eq!(talk.view.color_code(), "#FFFFFF");
    let hue = talk.view.slider(Slide::Hue).unwrap().0;
    assert!(
        (hue - 2. / 3.).abs() < 0.01,
        "it stays where the hand left it"
    );
    let names: Vec<_> = talk.view.dark_after().into_iter().map(|l| l.name).collect();
    assert_eq!(names, ["1 min", "5 min", "10 min", "30 min", "Never"]);
    talk.act(|v| v.choose_dark_after(4));
    assert_eq!(profile(&talk).lighting.unwrap().idle_off_s, 0);
    effect(&mut talk, "Wave");
    talk.act(|v| v.nudge_slider(Slide::Pace, true));
    let wave = |period_ms, reverse| LightEffect::Wave { period_ms, reverse };
    let now = |talk: &Talk| profile(talk).lighting.unwrap().effect;
    assert_eq!(now(&talk), wave(4000, false), "further right is faster");
    talk.act(View::reverse);
    assert_eq!(talk.done(), "Wave direction reversed");
    assert_eq!(now(&talk), wave(4000, true));
    talk.act(|v| v.nudge_slider(Slide::Pace, true));
    assert_eq!(now(&talk), wave(3000, true));
    talk.act(View::reverse);
    assert_eq!(now(&talk), wave(3000, false));
}

/// Nothing that would change nothing, or something else than what was chosen.
#[test]
fn each_effect_shows_what_belongs_to_it() {
    let mut talk = talk();
    talk.view.turn_to(Tab::Lights);
    // Colours, lights to choose, brightness, speed, direction.
    let table = [
        ("Device default", [true, true, false, false, false]),
        ("Off", [true, true, false, false, false]),
        ("Static", [true, true, true, false, false]),
        ("Breathing", [true, true, true, true, false]),
        ("Color cycle", [false, false, true, true, false]),
        ("Wave", [false, false, true, true, true]),
        ("Logitech animation", [false, false, true, false, false]),
        ("Per light", [true, true, true, false, false]),
    ];
    let names: Vec<String> = talk.view.effects().into_iter().map(|e| e.name).collect();
    assert_eq!(names, table.map(|t| t.0));
    for (name, has) in table {
        effect(&mut talk, name);
        let v = &talk.view;
        let line = { v.effects().into_iter() }.find(|e| e.is_now).unwrap();
        assert_eq!(line.name, name);
        let slider = |s| v.slider(s).is_some();
        let shown = [
            !v.swatches().is_empty(),
            v.can_choose_lamps(),
            slider(Slide::Brightness),
            slider(Slide::Pace),
            v.can_reverse(),
        ];
        assert_eq!(shown, has, "{name}");
        // Those of the panel go with the colours.
        let any_color = [slider(Slide::Hue), slider(Slide::Strength)];
        assert_eq!(any_color, [has[0]; 2], "{name}");
        // And nothing gets in by another way.
        let before = profile(&talk);
        talk.act(|v| v.choose_lamp(2));
        assert_eq!(talk.view.lamp().is_some(), has[1]);
        talk.act(|v| v.choose_lamp(2));
        if !has[0] {
            talk.act(|v| v.choose_color(1));
            type_in(&mut talk, Field::Color, "#ff0000");
        }
        if !has[4] {
            talk.act(View::reverse);
        }
        assert_eq!(profile(&talk), before, "{name}");
    }
}

// Macros

pub fn with_macros() -> Hand {
    let hand = Hand::new(g502());
    set_macros(&hand.app);
    hand.page().invoke_turn_to(MACROS);
    hand.app.settle();
    hand
}

/// Before the first one is made, and in the same place with them.
#[test]
fn some_games_forbid_macros() {
    let risk =
        "Some online games punish the use of macros, even with a ban. Use them at your own risk.";
    let mut hand = Hand::new(g502());
    hand.click("Macros");
    assert!(says(&hand.app, risk));
    assert!(says(&with_macros().app, risk));
}

#[test]
fn macros_say_which_buttons_play_them() {
    let hand = with_macros();
    let hints = |hand: &Hand| -> Vec<String> {
        hand.app
            .view()
            .macros()
            .into_iter()
            .map(|m| m.hint)
            .collect()
    };
    assert_eq!(hints(&hand), ["Back", "No button yet"]);
    assert_eq!(hand.app.view().plays_it(), "Assigned to Back");
    hand.app.service.outside(|s| {
        let play = Action::Macro {
            id: "reload".into(),
        };
        let second = &mut s.change("g502-x-plus", &DESKTOP).shift_buttons;
        second.insert("forward".into(), play);
    });
    hand.app.settle();
    assert_eq!(hints(&hand), ["Back and 1 more", "No button yet"]);
    let said = hand.app.view().plays_it();
    assert_eq!(said, "Assigned to Back, Forward (second action)");
    // Nothing is left that would play what is gone, and Ctrl+Z brings all of it back.
    let before = hand.app.service.saved();
    hand.page().invoke_delete_macro();
    hand.app.settle();
    assert_eq!(hand.app.service.saved().macros.len(), 1);
    assert!(hand.own().buttons.is_empty() && hand.own().shift_buttons.is_empty());
    let said = hand.app.done();
    assert!(
        said.ends_with("Back, Forward (second action) reset to default."),
        "{said}"
    );
    hand.page().invoke_undo();
    hand.app.settle();
    assert_eq!(hand.app.service.saved(), before);
}

#[test]
fn a_macro_is_changed_without_a_manual() {
    let hand = with_macros();
    let steps = |hand: &Hand| a_macro(hand, 0).steps;
    hand.page().invoke_choose_key(1);
    hand.page()
        .invoke_typing_number(NumberKind::Wait, "100 ms".into());
    hand.page().invoke_typed();
    hand.app.settle();
    assert_eq!(steps(&hand)[3], MacroStep::Delay { ms: 100 });
    // No number, no change.
    hand.page()
        .invoke_typing_number(NumberKind::Wait, "soon".into());
    hand.page().invoke_typed();
    hand.app.settle();
    assert_eq!(steps(&hand)[3], MacroStep::Delay { ms: 100 });
    // Another key after the chosen one, by its name.
    hand.page().invoke_add_key();
    hand.page().invoke_find("meta".into());
    hand.page().invoke_choose(0);
    hand.app.settle();
    let names = |hand: &Hand| -> Vec<String> {
        hand.app
            .view()
            .steps()
            .into_iter()
            .map(|s| s.name)
            .collect()
    };
    assert_eq!(names(&hand), ["R", "2", "Meta", "F"]);
    assert_eq!(hand.app.view().chosen_step().unwrap(), "Meta");
    // By pressing it, with the keys held around it.
    hand.page().invoke_press_key();
    hand.app.key(29, true, 0);
    hand.app.key(46, true, 0);
    hand.app.settle();
    assert_eq!(names(&hand), ["R", "2", "Meta", "Ctrl", "C", "F"]);
    assert_eq!(
        hand.page().get_panel(),
        PanelKind::AddKey,
        "for the next one"
    );
    hand.page().invoke_remove_key();
    hand.app.settle();
    assert_eq!(names(&hand), ["R", "2", "Meta", "Ctrl", "F"]);
    hand.page().invoke_typing_macro_name("   ".into());
    hand.page().invoke_typed();
    hand.page()
        .invoke_typing_macro_name(LONG.repeat(5).as_str().into());
    hand.page().invoke_typed();
    hand.app.settle();
    assert_eq!(a_macro(&hand, 0).name.chars().count(), 60);

    // Too long is refused in words, and the page shows what the mouse has.
    let before = hand.app.service.saved();
    hand.page().invoke_slide_to(SlideKind::Duration, 1.);
    hand.app.settle();
    let last = hand.app.service.saved();
    assert_ne!(last, before);
    let (kind, minutes) = (NumberKind::Wait, "100 s");
    hand.page().invoke_typing_number(kind, minutes.into());
    hand.page().invoke_typed();
    hand.app.settle();
    let said = hand.page().get_said();
    assert!(said.starts_with("Not changed:"), "{said}");
    assert_eq!(*hand.app.view().settings(), last);
}

#[test]
fn a_macro_repeats_as_it_is_told() {
    let mut talk = talk();
    talk.view.turn_to(Tab::Macros);
    talk.act(|v| v.record_macro(false));
    for (down, now) in [(true, 0), (false, 70)] {
        talk.view.key(30, down, now);
    }
    talk.act(|v| v.stop_recording(false));
    let set = |talk: &Talk| talk.service.saved().macros.remove(0);
    assert!(talk.view.number(Number::Pause).is_none());
    for (i, mode) in [
        (1, MacroMode::WhileHeld),
        (2, MacroMode::Toggle),
        (3, MacroMode::Times(3)),
    ] {
        talk.act(|v| v.choose_mode(i));
        assert_eq!(set(&talk).mode, mode);
        assert!(talk.view.modes()[i].is_now);
    }
    talk.act(|v| v.nudge(Number::Times, true));
    assert_eq!(set(&talk).mode, MacroMode::Times(4));
    type_in(&mut talk, Field::Number(Number::Times), "99999");
    assert_eq!(set(&talk).mode, MacroMode::Times(1000));
    talk.act(|v| v.nudge(Number::Pause, true));
    assert_eq!(set(&talk).steps.last(), Some(&MacroStep::Delay { ms: 10 }));
    talk.act(View::stop_macros);
    assert_eq!(talk.service.host.macro_stops(), 1);
    // Its only key stays: an empty macro would do nothing.
    talk.act(|v| v.choose_step(0));
    talk.act(View::remove_step);
    assert!(talk.view.said().contains("at least one key"));
    assert_eq!(talk.view.steps().len(), 1);
}

#[test]
fn recording_again_keeps_the_macro_and_its_buttons() {
    let hand = with_macros();
    hand.page().invoke_record_again();
    hand.app.key(57, true, 0);
    hand.app.key(57, false, 60);
    hand.page().invoke_stop();
    hand.app.settle();
    let config = hand.app.service.saved();
    assert_eq!((config.macros.len(), config.macros[0].steps.len()), (2, 3));
    assert_eq!(hand.app.view().plays_it(), "Assigned to Back");
    assert_eq!(hand.page().get_panel(), PanelKind::Closed);
    // Without a key nothing changes, also when the window loses the keyboard.
    hand.page().invoke_record_again();
    hand.app.set_keyboard(false);
    hand.app.settle();
    assert_eq!(hand.app.service.saved(), config);
    assert_eq!(hand.page().get_panel(), PanelKind::Closed);
    assert!(hand.page().get_said().starts_with("Stopped: "));
    hand.page().invoke_record_macro();
    hand.page().invoke_stop();
    hand.app.settle();
    assert_eq!(hand.app.service.saved(), config);
}

// The second actions

#[test]
fn the_second_set_has_its_own_buttons() {
    let mut talk = talk();
    let button = |talk: &Talk, id: &str| {
        let buttons = talk.view.buttons();
        buttons.iter().position(|b| b.id == id.into()).unwrap()
    };
    let (back, forward) = (button(&talk, "back"), button(&talk, "forward"));
    // The left button cannot open it, and the next click still counts.
    talk.act(|v| v.choose_set(1));
    let left = button(&talk, "left");
    talk.act(|v| v.open(left));
    assert!(talk.view.is_placing());
    talk.act(|v| v.open(back));
    assert_eq!(profile(&talk).buttons[&"back".into()], Action::GShift);
    assert!(talk.view.is_second() && !talk.view.is_placing());
    let about = |talk: &Talk| talk.view.sets()[1].hint.clone();
    assert_eq!(about(&talk), "What your buttons do while you hold Back");
    let state = &talk.view.buttons()[back];
    assert!(state.fixed && state.does == "Hold");
    let forward_now = |talk: &Talk| {
        let button = &talk.view.buttons()[forward];
        (button.does.clone(), button.is_same)
    };
    // In fainter letters.
    assert_eq!(forward_now(&talk), ("Forward".into(), true));

    let choose = |talk: &mut Talk, what: &str| {
        talk.act(|v| v.open(forward));
        talk.act(|v| v.find(what));
        let choices = talk.view.choices();
        let i = choices.iter().position(|c| c.name.to_lowercase() == what);
        talk.act(|v| v.choose(i.unwrap_or(usize::MAX)));
        i.is_some()
    };
    assert!(
        !choose(&mut talk, "second actions"),
        "it cannot open itself"
    );
    assert!(!choose(&mut talk, "forward"), "that is what it does anyway");
    assert!(choose(&mut talk, "copy"));
    let set = profile(&talk);
    assert!(!set.buttons.contains_key(&"forward".into()));
    assert!(set.shift_buttons.contains_key(&"forward".into()));
    talk.act(View::back_to_normal);
    assert!(profile(&talk).shift_buttons.is_empty());

    // With another normal job, its first one is a choice like any other.
    talk.act(|v| v.choose_set(0));
    assert!(choose(&mut talk, "paste"));
    talk.act(|v| v.choose_set(1));
    assert!(choose(&mut talk, "forward"));
    let set = profile(&talk);
    assert_eq!(set.shift_buttons[&"forward".into()], Action::Default);
    assert_eq!(forward_now(&talk), ("Forward".into(), false));
    talk.act(View::undo);
    assert_eq!(forward_now(&talk), ("Paste".into(), true));
}

/// The first click on the second actions asks for the button to hold, and "Change" asks again.
#[test]
fn the_button_to_hold_is_chosen_and_changed() {
    let mut talk = talk();
    let button = |talk: &Talk, id: &str| {
        let buttons = talk.view.buttons();
        buttons.iter().position(|b| b.id == id.into()).unwrap()
    };
    let (back, forward) = (button(&talk, "back"), button(&talk, "forward"));
    let before = profile(&talk);
    talk.act(|v| v.choose_set(1));
    assert!(talk.view.is_choosing_hold() && talk.view.is_second());
    assert_eq!(talk.view.when_second(), "");
    assert_eq!(talk.view.buttons()[back].about, "Hold Back");
    // "Cancel" leaves everything as it was, and so does Esc.
    talk.act(View::stop_placing);
    assert!(!talk.view.is_choosing_hold() && !talk.view.is_second());
    talk.act(|v| v.choose_set(1));
    talk.act(View::go_back);
    assert!(!talk.view.is_second());
    assert_eq!(profile(&talk), before);

    talk.act(|v| v.choose_set(1));
    talk.act(|v| v.open(back));
    assert_eq!(talk.view.when_second(), "While you hold Back");
    assert_eq!(talk.view.buttons()[forward].about, "Same as default");
    assert_eq!(*talk.view.panel(), Panel::Closed, "nothing else to choose");
    // Nothing is lost by looking for another one and giving up.
    talk.act(View::choose_hold);
    assert!(talk.view.is_choosing_hold());
    talk.act(View::go_back);
    assert_eq!(talk.view.when_second(), "While you hold Back");

    // The one before does its own work again.
    talk.act(View::choose_hold);
    talk.act(|v| v.open(forward));
    assert_eq!(talk.view.when_second(), "While you hold Forward");
    let buttons = profile(&talk).buttons;
    assert_eq!(buttons.get(&"forward".into()), Some(&Action::GShift));
    assert_eq!(buttons.get(&"back".into()), None);
    talk.act(View::undo);
    assert_eq!(talk.view.when_second(), "While you hold Back");

    // Without that button there are none, and the page shows the others again.
    talk.act(|v| v.choose_set(0));
    talk.act(|v| v.open(back));
    talk.act(View::back_to_normal);
    assert_eq!(profile(&talk), before);
    talk.act(|v| v.choose_set(1));
    assert!(talk.view.is_choosing_hold());
}

const F8: u16 = 66;
const F9: u16 = 67;

fn tap(talk: &mut Talk, code: u16) -> bool {
    let ours = talk.act(|v| v.key(code, true, 0));
    assert_eq!(talk.act(|v| v.key(code, false, 0)), ours, "both or none");
    ours
}

/// The next key counts, and nothing of it reaches the window.
#[test]
fn a_key_to_hold_is_pressed_and_changed() {
    let mut talk = talk();
    let before = profile(&talk);
    talk.act(|v| v.choose_set(1));
    assert!(tap(&mut talk, F8));
    assert!(!talk.view.is_choosing_hold() && talk.view.is_second());
    assert_eq!(profile(&talk).hold_key, Some(F8));
    assert_eq!(talk.view.when_second(), "While you hold F8");
    assert!(!tap(&mut talk, F9), "only while it is asked for");

    // The button does not replace the key.
    let buttons = talk.view.buttons();
    let back = buttons.iter().position(|b| b.id == "back".into()).unwrap();
    talk.act(View::choose_hold);
    talk.act(|v| v.open(back));
    assert_eq!(talk.view.when_second(), "While you hold Back or F8");
    talk.act(View::choose_hold);
    assert!(tap(&mut talk, F9));
    let hold = talk.view.second_hold();
    assert_eq!((&*hold.key, &*hold.button), ("F9", "Back"));

    // Each goes alone, and without both there are no second actions.
    talk.act(View::forget_hold_key);
    assert_eq!(talk.view.when_second(), "While you hold Back");
    talk.act(View::undo);
    talk.act(View::forget_hold_button);
    assert_eq!(talk.view.when_second(), "While you hold F9");
    talk.act(View::forget_hold_key);
    assert!(!talk.view.is_second());
    assert_eq!(profile(&talk), before);
}

#[test]
fn a_key_for_typing_is_not_held() {
    let mut talk = talk();
    talk.act(|v| v.choose_set(1));
    // A, Caps Lock, and Shift alone.
    for (code, name) in [(30, "A"), (58, "Caps Lock"), (42, "Shift")] {
        tap(&mut talk, code);
        let said = format!("{name} cannot be used for this. Press another key, such as F8.");
        assert_eq!(talk.view.said(), said);
        assert!(talk.view.is_choosing_hold());
        for _ in 0..20 {
            talk.act(View::second_passed);
        }
    }
    // The shortcuts of the window go on: Tab, Shift + Tab, Ctrl + Z, Ctrl + Shift + Z.
    assert!(!tap(&mut talk, 15));
    for (modifiers, key) in [(&[42][..], 15), (&[29], 44), (&[29, 42], 44)] {
        for code in modifiers {
            assert!(!talk.act(|v| v.key(*code, true, 0)));
        }
        assert!(!tap(&mut talk, key));
        for code in modifiers {
            assert!(!talk.act(|v| v.key(*code, false, 0)));
        }
    }
    assert_eq!(talk.view.said(), "");
    assert_eq!(profile(&talk).hold_key, None);
    // One that goes up after the window has lost the keyboard is not heard, and not remembered.
    talk.act(|v| v.key(29, true, 0));
    talk.act(|v| v.set_keyboard(false));
    talk.act(|v| v.set_keyboard(true));
    assert!(tap(&mut talk, F8));
    assert_eq!(profile(&talk).hold_key, Some(F8));
}

/// It was down before the window asked, so nobody has pressed it for this.
#[test]
fn a_letter_of_before_that_goes_up_is_not_chosen() {
    let mut talk = talk();
    talk.act(|v| v.key(30, true, 0));
    talk.act(|v| v.choose_set(1));
    talk.act(|v| v.key(42, true, 0));
    talk.act(|v| v.key(30, false, 0));
    assert_eq!(talk.view.said(), "");
    talk.act(|v| v.key(42, false, 0));
    assert!(talk.view.said().contains("Shift cannot be used"));
}

/// Shift went down here, and its release belongs to a recording that began meanwhile.
#[test]
fn a_shift_of_before_does_not_count() {
    let mut talk = talk();
    talk.act(|v| v.choose_set(1));
    talk.act(|v| v.key(42, true, 0));
    talk.act(View::stop_placing);
    talk.act(|v| v.open(BACK as usize));
    talk.act(View::record);
    assert!(talk.act(|v| v.key(30, true, 0)), "it records");
    talk.act(|v| v.key(42, true, 0));
    talk.act(|v| v.key(42, false, 0));
    talk.act(|v| v.key(30, false, 0));
    talk.act(View::close);
    talk.act(|v| v.choose_set(1));
    assert!(tap(&mut talk, F8));
    assert_eq!(profile(&talk).hold_key, Some(F8));
}

/// What a field and the DPI need goes to them. F8 is of no use there.
#[test]
fn a_field_keeps_its_keys_while_a_key_is_chosen() {
    let mut hand = Hand::in_scene("second-first");
    let up = 103;
    assert!(!hand.app.key(up, true, 0), "it changes the DPI");
    hand.app.key(up, false, 0);
    hand.click("DPI");
    // 1, Backspace, Home.
    for code in [2, 14, 102] {
        assert!(!hand.app.key(code, true, 0), "{code}");
        assert!(!hand.app.key(code, false, 0), "{code}");
    }
    // Shift for a capital letter.
    hand.app.key(42, true, 0);
    hand.app.key(42, false, 0);
    assert_eq!(hand.page().get_said(), "");
    assert!(hand.page().get_choosing_hold());
    assert!(hand.app.key(F8, true, 0));
    hand.app.settle();
    assert_eq!(hand.own().hold_key, Some(F8));

    let hand = Hand::in_scene("second-first");
    assert!(hand.app.key(2, true, 0), "no field has the keyboard");
    assert!(hand.page().get_said().contains("1 cannot be used"));
}

/// As many as there may ever be, in the smallest window.
#[test]
fn keys_of_other_mice_are_all_in_sight() {
    for size in [SMALLEST, SMALL] {
        let hand = Hand::in_scene_at("second-other-key", size);
        let found = controls(&hand.app);
        let keys = found.iter().filter(|c| c.name.starts_with("Hold F"));
        let mut seen: Vec<[f32; 4]> = vec![];
        for [x, y, width, height] in keys.map(|c| c.at) {
            let [right, bottom] = [f32::from(size[0]), f32::from(size[1])];
            assert!(x >= 0. && y >= 0. && x + width <= right && y + height <= bottom);
            let apart = |o: &[f32; 4]| {
                x >= o[0] + o[2] || o[0] >= x + width || y >= o[1] + o[3] || o[1] >= y + height
            };
            assert!(seen.iter().all(apart), "{seen:?} {x} {y}");
            seen.push([x, y, width, height]);
        }
        assert_eq!(seen.len(), 6);
    }
}

/// The button is taken for that press, so that "Back" goes nowhere.
#[test]
fn a_button_to_hold_is_pressed_on_the_mouse() {
    let mut talk = talk();
    talk.act(|v| v.set_keyboard(true));
    let press = |talk: &mut Talk, id: &str| {
        for down in [true, false] {
            talk.service.host.button(FIRST, &id.into(), down);
            talk.settle();
        }
    };
    talk.act(|v| v.choose_set(1));
    press(&mut talk, "left");
    assert!(talk.view.is_choosing_hold(), "it has to click");
    press(&mut talk, "back");
    assert_eq!(talk.view.when_second(), "While you hold Back");
    // The same one again changes nothing.
    let before = profile(&talk);
    talk.act(View::choose_hold);
    press(&mut talk, "back");
    assert!(!talk.view.is_choosing_hold());
    assert_eq!(profile(&talk), before);
}

/// The desktop may keep a key that is in use from the window, so it can be clicked.
#[test]
fn a_key_of_another_mouse_can_be_clicked() {
    let mut talk = talk();
    talk.service
        .outside(|s| s.change("another", &DESKTOP).hold_key = Some(F9));
    talk.settle();
    talk.act(|v| v.choose_set(1));
    assert_eq!(talk.view.second_hold().others, ["F9"]);
    talk.act(|v| v.hold_other(0));
    assert_eq!(profile(&talk).hold_key, Some(F9));
    assert_eq!(talk.view.second_hold().others, [""; 0]);
}

#[test]
fn what_the_desktop_says_about_the_key() {
    let mut talk = Talk::at_mouse(crate::scenes::with_f8());
    let mut says = |state: KeyToHold| {
        talk.service.host.edit_general(|s| s.key_to_hold = state);
        talk.settle();
        talk.view.second_hold()
    };
    assert_eq!(says(KeyToHold::Refused).problem, "Not allowed");
    assert_eq!(says(KeyToHold::Refused).ask, "Ask again");
    let another = [(F8, "Ctrl+F9".into())].into();
    let hold = says(KeyToHold::Ready(another));
    assert_eq!(
        (&*hold.key, &*hold.problem, &*hold.ask),
        ("Ctrl+F9", "", "")
    );
    let hold = says(KeyToHold::NotHere);
    assert_eq!((hold.takes_keys, &*hold.ask), (false, ""));
    talk.act(|v| v.choose_set(1));
    talk.act(View::choose_hold);
    // Also for one that could not be held anywhere: no other key would do. A, and Shift alone.
    for code in [F9, 30, 42] {
        for _ in 0..20 {
            talk.act(View::second_passed);
        }
        tap(&mut talk, code);
        let said = "Keys cannot be used on this desktop. Choose a mouse button.";
        assert_eq!(talk.view.said(), said);
    }
    assert_eq!(profile(&talk).hold_key, Some(F8));

    talk.act(View::go_back);
    talk.service
        .host
        .edit_general(|s| s.key_to_hold = KeyToHold::Refused);
    talk.settle();
    talk.act(View::ask_for_key);
    let asked = Request::Repair(Repair::Fix(Fix::AskForKey));
    assert!(talk.service.asked.borrow().contains(&asked));
}

// The pointer

#[test]
fn speed_steps_are_added_used_and_removed() {
    let mut talk = talk();
    talk.view.show_pointer_options();
    let steps = |talk: &Talk| profile(talk).dpi.unwrap().stages;
    talk.act(|v| v.use_dpi_step(4));
    assert_eq!(profile(&talk).dpi.unwrap().active, 4);
    assert!(!talk.view.can_add_dpi_step(), "five are all there can be");
    talk.act(|v| v.remove_dpi_step(4));
    let dpi = profile(&talk).dpi.unwrap();
    assert_eq!((dpi.stages.len(), dpi.active), (4, 3));
    talk.act(View::add_dpi_step);
    let dpi = profile(&talk).dpi.unwrap();
    assert!(dpi.stages[4] > 2400 && dpi.active == 3, "{dpi:?}");
    for _ in 0..9 {
        talk.act(|v| v.remove_dpi_step(0));
    }
    assert_eq!(steps(&talk).len(), 1, "one is always left");
    talk.act(|v| v.nudge(Number::Precision, false));
    assert!(profile(&talk).dpi.unwrap().shift < 400);
    type_in(&mut talk, Field::Number(Number::Precision), "733");
    assert_eq!(
        profile(&talk).dpi.unwrap().shift,
        750,
        "the nearest there is"
    );
    type_in(&mut talk, Field::Number(Number::Precision), "4000000000");
    assert_eq!(profile(&talk).dpi.unwrap().shift, 25600);
}

/// The list gets the keyboard, because the button moves away, or goes with the fifth one.
#[test]
fn steps_are_added_without_a_pointer() {
    let hand = Hand::in_scene("pointer-options-add");
    for count in [4, 5] {
        hand.tab_to("Add step");
        hand.key(Key::Return);
        assert_eq!(hand.own().dpi.unwrap().stages.len(), count);
        assert!(focused(&hand.app).unwrap().name.parse::<u16>().is_ok());
    }
    assert!(!hand.page().get_can_add_step());
    hand.key(Key::Escape);
    assert_eq!(hand.page().get_panel(), PanelKind::Closed);
}

/// The explanation stays for a while, but not in front of what is more important.
#[test]
fn an_explanation_hides_no_failure() {
    let mut talk = self::talk();
    talk.act(|v| v.turn_to(Tab::Lights));
    type_in(&mut talk, Field::Color, "sky blue");
    assert!(talk.view.said().contains("Enter a code such as #"));
    talk.service.is_late.set(true);
    talk.act(|v| v.choose_color(1));
    let to = talk.service.take_last();
    assert!(matches!(to, Request::Save { .. }), "{to:?}");
    talk.service.is_late.set(false);
    assert!(talk.view.said().contains("Enter a code such as #"));
    let result = Err(Error::Refused("The disk is full.".into()));
    let now = Some(Ok(talk.service.look()));
    talk.view.hear(News::Answer { to, result, now }, 0);
    talk.settle();
    assert_eq!(talk.view.said(), "Not changed: The disk is full.");

    type_in(&mut talk, Field::Color, "sky blue");
    talk.act(|v| v.record_macro(false));
    assert_eq!(talk.view.said(), "", "nor while keys are recorded");
}

#[test]
fn a_report_rate_nobody_knows_is_not_made_up() {
    let mut talk = Talk::at_mouse(unknown_rate());
    talk.view.show_pointer_options();
    assert!(talk.view.rates().iter().all(|r| !r.is_now));
    assert!(!talk.view.sets_rate());
    talk.act(|v| v.choose_rate(3));
    assert_eq!(profile(&talk).report_rate_hz, Some(1000));
    assert!(talk.view.rates()[3].is_now);
    talk.act(View::own_rate);
    assert_eq!(profile(&talk).report_rate_hz, None);
    assert!(talk.view.rates().iter().all(|r| !r.is_now));
    // A G502 X PLUS tells it.
    let talk = self::talk();
    let now = talk.view.rates().into_iter().find(|r| r.is_now);
    assert_eq!(now.unwrap().name, "1000 Hz");
    // Neither steps nor rates: no button for it.
    assert!(!demo::view(demo::unknown("Mouse", 5)).has_pointer_options());
}

#[test]
fn a_low_battery_is_said_once() {
    let mut talk = talk();
    let set = |talk: &mut Talk, percent, charging| {
        talk.service.host.edit(FIRST, |m| {
            m.battery = Some(Battery {
                percent: Some(percent),
                level: (percent < 20).then_some(BatteryLevel::Low),
                charging,
            });
        });
        talk.settle();
    };
    let is_low = |talk: &Talk| talk.view.battery().unwrap().is_low;
    assert!(!is_low(&talk));
    set(&mut talk, 12, false);
    let battery = talk.view.battery().unwrap();
    assert_eq!(
        (battery.text.as_str(), battery.is_low),
        ("12% battery", true)
    );
    assert!(talk.done().contains("Battery low"), "{}", talk.done());
    talk.act(|v| v.change_speed(true));
    set(&mut talk, 11, false);
    assert!(talk.done().starts_with("DPI set to"), "not again");
    set(&mut talk, 11, true);
    assert!(!is_low(&talk), "it is being charged");
    assert!(talk.view.battery().unwrap().text.contains("charging"));
    talk.service.host.edit(FIRST, |m| m.link = Link::Away);
    talk.settle();
    assert_eq!(talk.view.battery(), None);
    assert_eq!(talk.view.status(), "Disconnected");
}

/// Undo, and the page is where it was.
#[test]
fn opening_a_panel_twice_or_another_page_loses_nothing() {
    let hand = with_macros();
    hand.page().invoke_put_on_button();
    hand.page().invoke_turn_to(LIGHTS);
    hand.page().invoke_turn_to(0);
    hand.page().invoke_open(BACK);
    hand.app.settle();
    assert_eq!(
        hand.page().get_panel(),
        PanelKind::Choose,
        "nothing waits any more"
    );
    hand.page().invoke_nudge_slider(SlideKind::Brightness, true);
    hand.app.settle();
    assert_eq!(hand.own().lighting, None, "nothing to be brighter");
}

// Seen by somebody who had not built it

fn colors(hand: &Hand) -> Vec<Rgb> {
    match hand.own().lighting.unwrap().effect {
        LightEffect::PerLed { colors } => colors,
        other => panic!("{other:?}"),
    }
}

/// Whoever asks for more colour does not get a dark mouse.
#[test]
fn each_light_begins_with_a_colour() {
    let white = [Rgb {
        r: 255,
        g: 255,
        b: 255,
    }; 8];
    let mut hand = Hand::new(g502());
    hand.click("Lighting");
    hand.click("Per light");
    assert_eq!(colors(&hand), white);
    let mut hand = Hand::new(g502());
    hand.click("Lighting");
    hand.click("Off");
    hand.click("Per light");
    assert_eq!(colors(&hand), white);
    // The last one there was.
    let mut hand = Hand::new(g502());
    for name in ["Lighting", "Blue", "Off", "Per light"] {
        hand.click(name);
    }
    assert_eq!(colors(&hand), [BLUE; 8]);
}

/// Whether a button of this name is marked as the one in use.
fn is_marked(hand: &Hand, name: &str) -> bool {
    let buttons = with_role(&hand.app, AccessibleRole::Button);
    let button = { buttons.iter() }.find(|b| b.accessible_label() == Some(name.into()));
    button.unwrap().accessible_item_selected() == Some(true)
}

/// Nobody knows which colours the mouse has chosen for itself.
#[test]
fn the_mouses_own_lights_are_not_called_dark() {
    let mut hand = Hand::new(g502());
    hand.click("Lighting");
    hand.click("Light 3");
    assert!(is_marked(&hand, "Device default"));
    assert!(!is_marked(&hand, "Light off"));
    hand.click("Red");
    let said = hand.app.done();
    assert_eq!(said, "Light 3 set to red, the others are off");
    // Only the first time: then they are what the person has seen.
    hand.click("Light 4, Off");
    assert!(is_marked(&hand, "Light off"));
    hand.click("Blue");
    assert_eq!(hand.app.done(), "Light 4 set to blue");
    // By the slider too.
    let mut talk = talk();
    talk.act(|v| v.choose_lamp(0));
    talk.act(|v| v.slide_to(Slide::Hue, 0.5));
    assert!(talk.done().ends_with(", the others are off"));
}

/// "Wait before" is the same for every key, and a key that is held long stays held long.
#[test]
fn the_same_pauses_leave_the_keys_alone() {
    let mut hand = with_macros();
    hand.click("Timing");
    hand.click("Even timing");
    let steps = hand.app.view().steps();
    let held: Vec<bool> = [80, 60, 220]
        .iter()
        .zip(&steps)
        .map(|(ms, s)| s.hint.ends_with(&format!("held {ms} ms")))
        .collect();
    assert_eq!(held, [true; 3], "{steps:?}");
    let steps = a_macro(&hand, 0).steps;
    let waits = [1, 2].map(|i| steps[4 * i - 1].clone());
    assert_eq!(
        waits,
        [MacroStep::Delay { ms: 290 }, MacroStep::Delay { ms: 290 }]
    );
    let said = hand.app.done();
    assert_eq!(said, "Reload and heal: 290 ms before each key");
}

/// The most common task is to give one of them something to do.
#[test]
fn the_thumb_buttons_are_in_sight_in_a_low_window() {
    for size in [SMALLEST, [900, 500], SMALL] {
        let desk = Desk::at_mouse(with_mouse(g502()), size, 1.0);
        let hidden = scrolled_away(&desk);
        for name in ["Forward", "Back"] {
            let found = controls(&desk).into_iter().find(|c| c.name == name);
            let is_seen = found.is_some_and(|c| !hidden.contains(&c.at));
            assert!(is_seen, "{size:?}: {name}");
        }
    }
}

/// It may wait for a button of either set.
#[test]
fn a_macro_goes_along_to_the_second_set() {
    let mut hand = with_macros();
    let play = Action::Macro { id: "build".into() };
    hand.click("Build a wall");
    hand.click("Assign to button");
    // Nothing opens the second actions yet, and the macro is not forgotten for that.
    hand.click("Second actions");
    assert!(hand.page().get_placing() && !hand.page().get_second());
    let said = hand.page().get_said();
    assert!(said.contains("Choose what to hold"), "{said}");
    hand.click("Cancel");
    hand.click("Second actions");
    hand.click_drawing("Thumb button");
    hand.click("Macros");
    hand.click("Build a wall");
    hand.click("Assign to button");
    hand.click("Second actions");
    assert!(hand.page().get_placing() && hand.page().get_second());
    hand.click_drawing("Forward");
    let profile = hand.own();
    assert_eq!(profile.shift_buttons[&"forward".into()], play);
    assert!(!profile.buttons.contains_key(&"forward".into()));
}

#[test]
fn a_new_macro_is_in_sight_in_a_long_list() {
    let hand = Hand::new(g502());
    hand.app.service.outside(|s| {
        for n in 0..14 {
            s.macros.push(Macro {
                id: format!("old-{n}"),
                name: format!("Old {n}"),
                mode: MacroMode::Once,
                steps: vec![MacroStep::KeyDown { key: 30 }, MacroStep::KeyUp { key: 30 }],
            });
        }
    });
    hand.app.settle();
    hand.page().invoke_turn_to(MACROS);
    hand.app.settle();
    let is_seen = |hand: &Hand, name: &str| {
        let hidden = scrolled_away(&hand.app);
        let found = controls(&hand.app).into_iter().find(|c| c.name == name);
        found.is_some_and(|c| !hidden.contains(&c.at))
    };
    assert!(is_seen(&hand, "Old 0") && !is_seen(&hand, "Old 13"));
    hand.page().invoke_record_macro();
    hand.app.key(30, true, 0);
    hand.app.key(30, false, 80);
    hand.page().invoke_stop();
    hand.app.settle();
    assert!(is_seen(&hand, "Recording 1"));
    // And up again.
    hand.page().invoke_delete_macro();
    hand.app.settle();
    assert!(is_seen(&hand, "Old 0"));
}

fn texts(hand: &Hand) -> Vec<String> {
    let texts = with_role(&hand.app, AccessibleRole::Text);
    let texts = texts.iter().filter_map(|t| t.accessible_label());
    texts.map(String::from).collect()
}

/// For people who do not tell red from green, before the click.
#[test]
fn a_colour_says_its_name() {
    let mut hand = Hand::new(g502());
    hand.click("Lighting");
    rest();
    let heading = |hand: &Hand| {
        let mut found = texts(hand).into_iter().filter(|t| t.starts_with("Color"));
        found.next().unwrap()
    };
    assert_eq!(heading(&hand), "Color");
    let point = |hand: &Hand, name: &str| {
        let found = controls(&hand.app).into_iter().find(|c| c.name == name);
        let [x, y, width, height] = found.unwrap().at;
        let position = LogicalPosition::new(x + width / 2., y + height / 2.);
        hand.send(WindowEvent::PointerMoved { position });
    };
    point(&hand, "Red");
    assert_eq!(heading(&hand), "Color: red");
    point(&hand, "Green");
    assert_eq!(heading(&hand), "Color: green");
    point(&hand, "Off");
    assert_eq!(heading(&hand), "Color");
    hand.tab_to("Light blue");
    assert_eq!(heading(&hand), "Color: light blue");
    hand.click("Purple");
    point(&hand, "Off");
    assert_eq!(heading(&hand), "Color: purple", "the one in use");
    hand.click("Light 2, Purple");
    assert_eq!(heading(&hand), "Color of light 2: purple");
}

/// The tooltip names what the list of a button calls them.
#[test]
fn the_steps_name_the_actions_that_use_them() {
    let hand = Hand::in_scene("pointer-options-add");
    let buttons = with_role(&hand.app, AccessibleRole::Button);
    let add = { buttons.iter() }.find(|b| b.accessible_label() == Some("Add step".into()));
    let about = add.unwrap().accessible_description().unwrap();
    hand.page().invoke_open(BACK);
    hand.app.settle();
    let choices = hand.app.view().choices();
    for name in ["DPI up", "DPI down", "Next DPI"] {
        assert!(choices.iter().any(|c| c.name == name), "{name}");
        assert!(about.contains(name), "{about}");
    }
}

#[test]
fn lights_that_are_not_drawn_have_their_colour_at_the_number() {
    let mut talk = Talk::at_mouse(nobody_knows_where());
    assert_eq!(talk.view.glow(), None, "nobody knows the colour");
    color(&mut talk, "Blue");
    assert_eq!(talk.view.glow(), Some(BLUE));
    talk.act(|v| v.choose_lamp(1));
    color(&mut talk, "Red");
    assert_eq!(talk.view.glow(), None, "they differ");
    effect(&mut talk, "Off");
    assert_eq!(talk.view.glow(), None, "they are dark");
}

/// A key that plays a macro may be any button: also the one that has done nothing so far.
#[test]
fn a_macro_is_put_on_a_button_of_the_drawing() {
    let mut hand = with_macros();
    hand.click("Build a wall");
    hand.click("Assign to button");
    assert_eq!(hand.app.view().tab(), Tab::Buttons);
    let found = hand.app.view().troubles();
    assert_eq!(found[0].found, "Click a button for Build a wall");
    assert_eq!(found[0].button, "Cancel");
    hand.page().invoke_open(FORWARD);
    hand.app.settle();
    let build = Action::Macro { id: "build".into() };
    assert_eq!(hand.own().buttons[&"forward".into()], build);
    assert_eq!(
        hand.page().get_panel(),
        PanelKind::Closed,
        "done with one click"
    );
}
