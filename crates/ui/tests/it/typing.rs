//! What a person types in a field counts, however they go on. And it is never read as something
//! else than what is written there.
use crate::common::{Desk, with_mouse};
use crate::pages::with_macros;
use crate::scenes::LIGHTS;
use crate::window::{Hand, LARGE, g502, rect, rest, with_role};
use i_slint_backend_testing::{AccessibleRole, mock_elapsed_time};
use ratonera_model::{LightEffect, Macro, MacroMode, MacroStep, Rgb};
use ratonera_ui::view::{Number, Tab};
use ratonera_ui::window::SlideKind;
use slint::LogicalPosition;
use slint::platform::{Key, PointerEventButton, WindowEvent};
use std::time::Duration;

const NAME: &str = "Name of the macro";
const GREEN: Rgb = Rgb { r: 0, g: 255, b: 0 };

/// Instead of what is in this field, and nothing after it.
fn write(hand: &mut Hand, field: &str, text: &str) {
    hand.click(field);
    hand.with_control(false, "a");
    for letter in text.chars() {
        hand.key(letter);
    }
}

fn macros(hand: &Hand) -> Vec<Macro> {
    hand.app.service.saved().macros
}

fn names(hand: &Hand) -> Vec<String> {
    macros(hand).into_iter().map(|m| m.name).collect()
}

/// Of the first macro.
fn waits(hand: &Hand) -> Vec<u32> {
    let steps = macros(hand).remove(0).steps.into_iter();
    let wait = |s| match s {
        MacroStep::Delay { ms } => Some(ms),
        _ => None,
    };
    steps.filter_map(wait).collect()
}

fn effect(hand: &Hand) -> LightEffect {
    hand.own().lighting.unwrap().effect
}

#[test]
fn a_name_counts_when_something_else_is_clicked() {
    for next in [
        "Build a wall",
        "While held",
        "Lighting",
        "Record macro",
        "Assign to button",
        "DPI options",
    ] {
        let mut hand = with_macros();
        write(&mut hand, NAME, "Jump");
        hand.click(next);
        assert_eq!(names(&hand), ["Jump", "Build a wall"], "{next}");
    }
    // What was clicked is done too.
    let mut hand = with_macros();
    write(&mut hand, NAME, "Jump");
    hand.click("Build a wall");
    assert_eq!(hand.page().get_macro_name(), "Build a wall");
    write(&mut hand, NAME, "House");
    hand.click("Once");
    assert_eq!(names(&hand), ["Jump", "House"]);
    assert_eq!(macros(&hand)[1].mode, MacroMode::Once);
    // Each is a step of its own.
    hand.page().invoke_undo();
    hand.app.settle();
    assert_eq!(macros(&hand)[1].mode, MacroMode::WhileHeld);
    assert_eq!(names(&hand), ["Jump", "House"]);
}

/// None of these takes the keyboard from the field.
#[test]
fn a_name_counts_without_a_pointer_too() {
    let mut hand = with_macros();
    write(&mut hand, NAME, "Jump");
    hand.with_control(false, "2");
    assert_eq!(names(&hand)[0], "Jump");
    assert_eq!(hand.app.view().tab(), Tab::Lights);

    // A screen reader opens another page.
    let mut hand = with_macros();
    write(&mut hand, NAME, "Jump");
    let buttons = with_role(&hand.app, AccessibleRole::Tab);
    let mut other = { buttons.iter() }.filter(|b| b.accessible_label() == Some("Lighting".into()));
    other.next().unwrap().invoke_accessible_default_action();
    hand.app.settle();
    assert_eq!(names(&hand)[0], "Jump");
}

#[test]
fn a_number_counts_when_something_else_is_clicked() {
    let mut hand = with_macros();
    hand.click("2");
    assert_eq!(waits(&hand), [80, 420, 60, 150, 220]);
    write(&mut hand, "wait before 2", "100");
    hand.click("More, how long 2 is held");
    assert_eq!(waits(&hand), [80, 100, 70, 150, 220]);
    // From the number that is there, not from the one before.
    write(&mut hand, "wait before 2", "200");
    hand.click("More, wait before 2");
    assert_eq!(waits(&hand), [80, 210, 70, 150, 220]);

    // Where all of it is in sight.
    let mut hand = Hand {
        app: Desk::at_mouse(with_mouse(g502()), LARGE, 1.0),
        clicks: 0,
    };
    hand.page().invoke_show_pointer_options();
    hand.app.settle();
    write(&mut hand, "Precision mode", "800");
    hand.click("1600");
    let dpi = hand.own().dpi.unwrap();
    assert_eq!((dpi.shift, dpi.stages[dpi.active]), (800, 1600));
}

#[test]
fn the_code_of_a_colour_counts_when_something_else_is_clicked() {
    let open = || {
        let hand = Hand::new(g502());
        hand.page().invoke_turn_to(LIGHTS);
        hand.page().invoke_choose_color(1);
        hand.page().invoke_show_light_options();
        hand.app.settle();
        hand
    };
    let green = LightEffect::Static { color: GREEN };
    let mut hand = open();
    write(&mut hand, "Hex code of the color", "00ff00");
    hand.click("Close");
    assert_eq!(effect(&hand), green);
    hand.click("10 min");
    assert_eq!(effect(&hand), green);
    let lighting = hand.own().lighting.unwrap();
    assert_eq!(lighting.idle_off_s, 600);

    // A slider acts on the press already.
    let mut hand = open();
    write(&mut hand, "Hex code of the color", "00ff00");
    let sliders = with_role(&hand.app, AccessibleRole::Slider);
    let slider = { sliders.iter() }.find(|s| s.accessible_label() == Some("Saturation".into()));
    let [x, y, width, height] = rect(slider.unwrap());
    let position = LogicalPosition::new(x + width / 2., y + height / 2.);
    let button = PointerEventButton::Left;
    rest();
    hand.send(WindowEvent::PointerMoved { position });
    hand.send(WindowEvent::PointerPressed { position, button });
    hand.send(WindowEvent::PointerReleased { position, button });
    // Half as strong, and still green.
    let LightEffect::Static { color } = effect(&hand) else {
        panic!("{:?}", effect(&hand));
    };
    assert!(color.g == 255 && color.r == color.b, "{color:?}");
    assert!((100..160).contains(&color.r), "{color:?}");
}

/// Esc takes back what is typed, and nothing else.
#[test]
fn esc_forgets_what_was_typed() {
    let mut hand = with_macros();
    hand.click("2");
    let before = hand.app.service.saved();
    write(&mut hand, "wait before 2", "9");
    hand.key(Key::Escape);
    hand.click("Lighting");
    assert_eq!(hand.app.service.saved(), before);
}

/// A time is what is written there, or it is explained.
#[test]
fn a_typed_time_is_read_with_its_unit() {
    let mut hand = with_macros();
    hand.click("2");
    for (text, ms) in [
        ("1.5 s", 1500),
        ("0,2s", 200),
        ("2 S", 2000),
        (" 90 ", 90),
        ("0", 0),
        // As the page writes long times. Nobody types a part of a millisecond.
        ("1.5", 1500),
        ("0,25", 250),
        // A thousand milliseconds or one second: the same.
        ("1,000", 1000),
        ("120 ms", 120),
    ] {
        write(&mut hand, "wait before 2", text);
        hand.key(Key::Return);
        let shown = hand.app.view().number(Number::Wait);
        assert_eq!(shown, Some(ms), "{text}");
        assert_eq!(waits(&hand).iter().sum::<u32>(), 510 + ms, "{text}");
    }
    for text in [
        "1.5 ms", "1,000 ms", "1.2.3", "250.", "-5", "3 min", "soon", ".",
    ] {
        let before = hand.app.service.saved();
        write(&mut hand, "wait before 2", text);
        hand.key(Key::Return);
        assert_eq!(hand.app.service.saved(), before, "{text}");
        let said = hand.page().get_said();
        assert!(said.contains("250 ms or 1.5 s"), "{text}: {said}");
        let fields = with_role(&hand.app, AccessibleRole::TextInput);
        let value = |name: &str| {
            let mut found = { fields.iter() }.filter(|f| f.accessible_label() == Some(name.into()));
            found.next().unwrap().accessible_value().unwrap()
        };
        assert_eq!(value("wait before 2"), "120 ms", "{text}: it does not stay");
    }
}

/// Whoever goes on with a click looks elsewhere at that moment, and the click has a sentence too.
#[test]
fn what_cannot_be_read_is_explained_whatever_comes_next() {
    let why = "\"3 min\" is not valid. Enter a time such as 250 ms or 1.5 s.";
    let said = |hand: &Hand| hand.page().get_said().to_string();
    let wait = |seconds| (0..seconds).for_each(|_| mock_elapsed_time(Duration::from_secs(1)));
    let mut hand = with_macros();
    hand.click("2");
    write(&mut hand, "wait before 2", "3 min");
    hand.click("While held");
    assert_eq!(waits(&hand), [80, 420, 60, 150, 220]);
    assert_eq!(macros(&hand)[0].mode, MacroMode::WhileHeld);
    assert_eq!(said(&hand), why);
    // Clicks in quick succession do not take it away.
    hand.click("Once");
    wait(4);
    hand.click("While held");
    assert_eq!(said(&hand), why);
    // A little later it is gone by itself.
    wait(10);
    assert_eq!(said(&hand), "");
    hand.click("Once");
    assert_eq!(hand.app.done(), "Reload and heal: plays once");

    // Another one is there as long as the first.
    write(&mut hand, "wait before 2", "soon");
    hand.click("Lighting");
    wait(4);
    hand.click("Macros");
    hand.click("2");
    write(&mut hand, "wait before 2", "3 min");
    hand.click("While held");
    wait(4);
    hand.click("Once");
    assert_eq!(said(&hand), why);
    // Written as it says, there is nothing left to explain.
    write(&mut hand, "wait before 2", "1.5");
    hand.click("While held");
    assert_eq!(hand.app.done(), "Reload and heal: plays while held");
    assert_eq!(waits(&hand), [80, 1500, 60, 150, 220]);

    // A colour, with a drag: it begins with the press, and the release is one thing more.
    let mut hand = Hand::new(g502());
    hand.page().invoke_turn_to(LIGHTS);
    hand.page().invoke_choose_color(1);
    hand.page().invoke_show_light_options();
    hand.app.settle();
    write(&mut hand, "Hex code of the color", "sky blue");
    hand.page().invoke_slide(SlideKind::Brightness, 0.8);
    hand.page().invoke_slide_to(SlideKind::Brightness, 0.8);
    hand.app.settle();
    let said = said(&hand);
    assert!(said.starts_with("\"sky blue\" is not valid."), "{said}");
    assert!(said.contains("Enter a code such as #"), "{said}");
}

/// Another window, or the terminal, changes something while a person types.
#[test]
fn what_happens_elsewhere_does_not_disturb_the_typing() {
    let mut hand = with_macros();
    write(&mut hand, NAME, "Jump");
    let host = &hand.app.service;
    host.outside(|s| s.macros[0].name = "Other".into());
    hand.app.settle();
    hand.key("s");
    hand.key(Key::Return);
    assert_eq!(names(&hand), ["Jumps", "Build a wall"]);

    // The macro is gone: its name goes to no other one, and that is said.
    write(&mut hand, NAME, "Hop");
    let host = &hand.app.service;
    host.outside(|s| {
        s.macros.remove(0);
        s.mice.clear();
    });
    hand.app.settle();
    hand.click("Build a wall");
    assert_eq!(names(&hand), ["Build a wall"]);
    let said = hand.page().get_said();
    assert!(said.starts_with("Not saved: "), "{said}");
}
