//! "Set up buttons", changing it later, sharing it, and taking it back.
use crate::common::{DOWNLOADS, Desk, FIRST, Service, Talk, with_mouse};
use crate::scenes::{NINE, added};
use crate::window::{Hand, SMALL, SMALLEST, controls, drawing_origin, focused, rest, with_role};
use i_slint_backend_testing::{AccessibleRole, mock_elapsed_time};
use ratonera_ipc::{DescribedBy, Error, Fix, Host, Link, MouseState, RULES, SharedMouse, Trouble};
use ratonera_model::{Action, BTN_LEFT, BTN_RIGHT, BTN_SIDE, Bus, ButtonId, DeviceSpec, MouseId};
use ratonera_ui::demo;
use ratonera_ui::view::{
    Describing, Field, Finds, News, Panel, Place, Question, Request, Thing, View,
};
use ratonera_ui::window::PanelKind;
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{LogicalPosition, Model, SharedString};
use std::time::Duration;

const SIXTH: u16 = 0x115;

fn mouse(buttons: u16) -> MouseState {
    demo::unknown("USB Gaming Mouse", buttons)
}

/// On its page, with the keyboard in the window.
fn unknown(buttons: u16) -> Talk {
    let mut talk = Talk::at_mouse(with_mouse(mouse(buttons)));
    talk.act(|v| v.set_keyboard(true));
    talk
}

fn press(talk: &mut Talk, code: u16) {
    for down in [true, false] {
        talk.service
            .host
            .button(FIRST, &ButtonId::Linux(code), down);
        talk.settle();
    }
}

/// "Set up buttons", and these were pressed.
fn adding(buttons: u16, codes: &[u16]) -> Talk {
    let mut talk = unknown(buttons);
    talk.act(View::describe);
    codes.iter().for_each(|code| press(&mut talk, *code));
    talk
}

fn panel(talk: &Talk) -> &Describing {
    talk.view.describing().expect("it is open")
}

fn names(talk: &Talk) -> Vec<String> {
    let buttons = talk.view.buttons().into_iter();
    buttons.map(|b| b.name).collect()
}

fn state(service: &Service) -> MouseState {
    service.look().state.mice.remove(0)
}

fn spec(service: &Service) -> DeviceSpec {
    state(service).mouse.spec.expect("it is described")
}

fn type_name(talk: &mut Talk, field: Field, text: &str) {
    talk.act(|v| {
        v.typing(field, text);
        v.typed();
    });
}

fn edit_buttons(talk: &mut Talk) {
    assert!(talk.view.can_edit_mouse());
    talk.act(View::describe);
}

/// It asks once.
fn remove_layout(talk: &mut Talk) {
    talk.act(|v| v.ask(Question::RemoveLayout, 0));
    assert_eq!(talk.view.asks(), Some((Question::RemoveLayout, 0)));
    talk.act(View::remove_layout);
}

#[test]
fn buttons_appear_as_they_are_pressed() {
    let mut talk = unknown(7);
    assert!(talk.view.can_add_mouse());
    talk.act(View::describe);
    assert!(!talk.view.can_add_mouse());
    assert_eq!(
        (names(&talk), panel(&talk).finds),
        (vec!["Left click".into()], Finds::Left)
    );
    // Nobody hears these before the left one, and they go on doing their work.
    press(&mut talk, BTN_SIDE);
    assert_eq!(names(&talk), ["Left click"]);
    press(&mut talk, BTN_LEFT);
    assert_eq!(panel(&talk).finds, Finds::Others);
    let host = talk.service.host.clone();
    host.button(FIRST, &ButtonId::Linux(BTN_SIDE), true);
    talk.settle();
    let held: Vec<bool> = talk.view.buttons().iter().map(|b| b.is_held).collect();
    assert_eq!(
        (names(&talk), held),
        (vec!["Left click".into(), "Back".into()], vec![false, true])
    );
    host.button(FIRST, &ButtonId::Linux(BTN_SIDE), false);
    talk.settle();
    assert!(!talk.view.buttons()[1].is_held);
    // Once more shows which one it is, and it is there once.
    for code in [SIXTH, BTN_SIDE] {
        press(&mut talk, code);
    }
    assert_eq!(names(&talk), ["Left click", "Back", "Button 6"]);
    assert_eq!(
        (panel(&talk).chosen, panel(&talk).label()),
        (Some(1), "Back")
    );

    talk.act(View::finish_describing);
    assert_eq!(talk.done(), "USB Gaming Mouse set up");
    assert!(matches!(
        state(&talk.service).described_by,
        DescribedBy::Person { .. }
    ));
    // Those that were not pressed are there as before.
    assert_eq!(talk.view.buttons().len(), 7);
    assert!(!talk.view.can_add_mouse() && !talk.view.is_saving());
}

/// Every step can be skipped: one click later the mouse is added.
#[test]
fn nothing_of_it_is_required() {
    let mut talk = adding(5, &[]);
    talk.act(View::finish_describing);
    let labels: Vec<_> = spec(&talk.service)
        .buttons
        .into_iter()
        .map(|b| b.label)
        .collect();
    assert_eq!(labels, ["Left click"]);
    assert_eq!(
        names(&talk),
        [
            "Left click",
            "Right click",
            "Wheel click",
            "Back",
            "Forward"
        ]
    );
}

/// Its number would stand for every mouse behind one like it, so the service refuses.
#[test]
fn a_receiver_cannot_be_added() {
    let mut receiver = mouse(5);
    receiver.mouse.id = MouseId {
        bus: Bus::Usb,
        vendor: 0x046d,
        product: 0xc52b,
        child: None,
    };
    let mut talk = Talk::at_mouse(with_mouse(receiver.clone()));
    assert!(!talk.view.can_add_mouse());
    talk.act(View::describe);
    assert_eq!(talk.view.panel(), &Panel::Closed);
    // Linux shows which mouse is behind this one.
    receiver.mouse.id.child = Some(0x4099);
    assert!(Talk::at_mouse(with_mouse(receiver)).view.can_add_mouse());
}

#[test]
fn names_come_from_a_list_or_are_typed() {
    let mut talk = adding(8, &[BTN_LEFT, SIXTH]);
    let offered = |talk: &Talk| {
        let names = panel(talk).names().into_iter();
        names.map(|line| line.name).collect::<Vec<_>>()
    };
    let list = offered(&talk);
    assert_eq!(list[..3], ["Button 6", "Right click", "Wheel click"]);
    let sniper = list
        .iter()
        .position(|name| name == "Sniper button")
        .unwrap();
    talk.act(|v| v.choose_name(sniper));
    assert_eq!(names(&talk)[1], "Sniper button");
    let now = panel(&talk).names().into_iter().find(|line| line.is_now);
    assert_eq!(now.unwrap().name, "Sniper button");

    // While somebody types, the next button may come already.
    talk.view
        .typing(Field::ButtonName, "  Under the ring finger\t");
    press(&mut talk, SIXTH + 1);
    assert_eq!(names(&talk)[1..], ["Under the ring finger", "Button 7"]);
    assert!(!talk.view.is_typing());
    // Two buttons do not get the same name by a click, and an empty one is none.
    talk.view.typing(Field::ButtonName, "Sniper button");
    press(&mut talk, SIXTH + 2);
    assert!(!offered(&talk).contains(&"Sniper button".into()));
    type_name(&mut talk, Field::ButtonName, "   ");
    assert_eq!(names(&talk)[3], "Button 8");
    type_name(&mut talk, Field::MouseName, &"Long ".repeat(40));
    type_name(&mut talk, Field::MouseName, "");
    talk.act(View::finish_describing);
    let file = spec(&talk.service);
    assert_eq!(file.name.len(), 59);
    assert_eq!(file.buttons[1].label, "Under the ring finger");
    // The page says the name where there was only a number.
    let does = |talk: &Talk, name: &str| {
        let buttons = talk.view.buttons().into_iter();
        buttons
            .filter(|b| b.name == name)
            .map(|b| b.does)
            .collect::<Vec<_>>()
    };
    assert_eq!(does(&talk, "Sniper button"), ["Sniper button"]);
    assert_eq!(does(&talk, "Right click"), ["Right click"]);
}

/// Whichever way somebody leaves, the buttons are back at their work and nothing is written.
#[test]
fn whoever_leaves_in_the_middle_leaves_nothing_behind() {
    type Leave = fn(&mut Talk);
    let ways: [(&str, Leave); 6] = [
        ("Cancel", |t| t.act(View::close)),
        // While we look for buttons, one of them may have sent it.
        ("Esc", |t| {
            t.act(View::go_back);
            assert!(t.view.describing().is_some());
            t.view.hear(News::ListeningEnded, 0);
            t.act(View::go_back);
        }),
        ("Devices", |t| t.act(View::show_settings)),
        ("asleep and left", |t| {
            t.service.host.edit(FIRST, |m| m.link = Link::Away);
            t.settle();
            t.act(View::close);
        }),
        ("unplugged", |t| {
            t.service.host.unplug(FIRST);
            t.settle();
        }),
        ("the service ends", |t| {
            t.service.host.stop();
            t.settle();
        }),
    ];
    for (way, leave) in ways {
        let mut talk = adding(6, &[BTN_LEFT, SIXTH]);
        type_name(&mut talk, Field::MouseName, "ACME");
        let before = talk.service.saved();
        let other = talk.service.host.clone();
        leave(&mut talk);
        assert_eq!(talk.view.panel(), &Panel::Closed, "{way}");
        if way == "the service ends" {
            other.start();
        } else if way != "unplugged" {
            assert_eq!(
                state(&talk.service).described_by,
                DescribedBy::Nobody,
                "{way}"
            );
            // Nobody hears it any more.
            let place = talk.view.place();
            press(&mut talk, SIXTH);
            assert_eq!(
                (talk.view.place(), talk.view.panel()),
                (place, &Panel::Closed),
                "{way}"
            );
        }
        assert_eq!(talk.service.saved(), before, "{way}");
        assert!(!talk.view.can_undo(), "{way}");
        let asked = talk.service.asked.take();
        let is_written = |r: &Request| matches!(r, Request::Aside(_) | Request::Save { .. });
        assert!(!asked.iter().any(is_written), "{way}: {asked:?}");
        if ["Cancel", "Devices"].contains(&way) {
            assert_eq!(
                asked
                    .iter()
                    .filter(|r| **r == Request::Listen(FIRST, false))
                    .count(),
                1
            );
        }
    }
}

/// A slip of the cable, a service that ends or an answer that never comes: whoever has typed twelve
/// names finds them again.
#[test]
fn what_is_not_saved_comes_back_with_the_mouse() {
    let is_still_there = |talk: &Talk, way: &str| {
        assert_eq!(panel(talk).name, "ACME", "{way}");
        assert_eq!(panel(talk).finds, Finds::Nothing, "{way}");
        assert_eq!(names(talk), ["Left click", "Sniper"], "{way}");
    };
    let typed = || {
        let mut talk = adding(6, &[BTN_LEFT, SIXTH]);
        type_name(&mut talk, Field::MouseName, "ACME");
        // Not finished with Enter.
        talk.view.typing(Field::ButtonName, "Sniper");
        talk
    };

    let mut talk = typed();
    talk.service.host.unplug(FIRST);
    talk.settle();
    assert_eq!(talk.view.panel(), &Panel::Closed);
    // Another one has nothing to do with it.
    talk.service.host.plug(mouse(5));
    talk.settle();
    talk.act(|v| v.open_card(0));
    assert_eq!(talk.view.panel(), &Panel::Closed);
    talk.act(View::show_settings);
    talk.service.host.plug(mouse(6));
    talk.settle();
    talk.act(|v| v.open_card(1));
    is_still_there(&talk, "unplugged");
    // The person gives it up: now it is gone.
    talk.act(View::close);
    talk.act(View::show_settings);
    talk.act(|v| v.open_card(1));
    assert_eq!(talk.view.panel(), &Panel::Closed);

    let mut talk = typed();
    talk.service.host.stop();
    talk.settle();
    assert_eq!(talk.view.panel(), &Panel::Closed);
    talk.service.host.start();
    talk.act(View::act);
    is_still_there(&talk, "the service ended");
    talk.act(View::finish_describing);
    assert_eq!(spec(&talk.service).buttons[1].label, "Sniper");
}

#[test]
fn done_without_an_answer_is_said_and_nothing_is_lost() {
    for error in [Error::NotRunning, Error::Failed("It hangs.".into())] {
        for is_saved in [false, true] {
            let mut talk = adding(6, &[BTN_LEFT, SIXTH]);
            type_name(&mut talk, Field::ButtonName, "Sniper");
            let to = done_without_an_answer(&mut talk);
            if is_saved && let Request::Aside(Thing::Description(_, Some(description))) = &to {
                let host = talk.service.host.connect(Box::new(|_| {}));
                host.add_mouse(FIRST, description.clone()).unwrap();
            }
            talk.service.is_late.set(false);
            let (result, now) = (Err(error.clone()), Some(Err(error.clone())));
            talk.view.hear(News::Answer { to, result, now }, 0);
            assert_eq!(
                talk.view.said(),
                "Your last change may not have been saved.",
                "{error:?}"
            );
            assert_eq!(talk.view.panel(), &Panel::Closed);
            let now = talk.service.look();
            talk.view.hear(News::Now(Ok(now)), 0);
            assert_eq!(talk.view.describing().is_none(), is_saved, "{error:?}");
            assert_eq!(names(&talk)[1], "Sniper");
        }
    }
}

/// Without a look at the drawing: in the toast, which is read out.
#[test]
fn every_press_is_answered() {
    let mut talk = adding(8, &[]);
    for (code, said) in [
        (BTN_LEFT, "Left click found"),
        (BTN_RIGHT, "Right click found"),
        (BTN_SIDE, "Back found"),
    ] {
        press(&mut talk, code);
        assert_eq!(talk.done(), said);
    }
    // It lights up on the drawing.
    press(&mut talk, BTN_RIGHT);
    assert_eq!(talk.done(), "Right click is already there");
    // Not about a name that it had before.
    talk.act(|v| v.choose_name(3));
    assert_eq!(talk.view.said(), "");
    press(&mut talk, BTN_SIDE);
    type_name(&mut talk, Field::ButtonName, "Thumb");
    assert_eq!(talk.view.said(), "");
    // Of a search that is over.
    press(&mut talk, BTN_SIDE);
    talk.act(View::close);
    assert_eq!(talk.view.said(), "");
}

/// Nobody tells the release after that.
#[test]
fn no_button_stays_lit_when_the_search_ends() {
    let mut talk = adding(6, &[BTN_LEFT]);
    let host = talk.service.host.clone();
    host.button(FIRST, &ButtonId::Linux(BTN_SIDE), true);
    talk.settle();
    assert!(talk.view.buttons()[1].is_held);
    host.connect(Box::new(|_| {})).pause().unwrap();
    talk.settle();
    host.button(FIRST, &ButtonId::Linux(BTN_SIDE), false);
    talk.settle();
    assert_eq!(panel(&talk).finds, Finds::Nothing);
    assert!(!talk.view.buttons()[1].is_held);
}

/// Somebody may have written the file by hand.
#[test]
fn spaces_around_a_name_keep_nothing_waiting() {
    let mut talk = adding(6, &[BTN_LEFT, SIXTH]);
    talk.act(View::finish_describing);
    talk.service.host.edit(FIRST, |m| {
        let spec = m.mouse.spec.as_mut().unwrap();
        spec.name = " Mine ".into();
        spec.buttons[1].label = "Thumb ".into();
        spec.buttons[1].hint = Some(" ".into());
    });
    talk.settle();
    edit_buttons(&mut talk);
    type_name(&mut talk, Field::MouseName, "New");
    talk.act(View::finish_describing);
    assert_eq!(talk.done(), "Buttons of New changed");
    // From now on only the service is believed.
    let other = talk.service.host.connect(Box::new(|_| {}));
    other.forget_mouse(FIRST).unwrap();
    talk.settle();
    assert!(talk.view.can_add_mouse());
}

/// What was found stays, and the person says when it goes on.
#[test]
fn the_search_can_end_and_begin_again() {
    let mut talk = adding(8, &[BTN_LEFT, SIXTH]);
    talk.view.hear(News::ListeningEnded, 0);
    assert_eq!(panel(&talk).finds, Finds::Nothing);
    talk.service.asked.take();
    talk.settle();
    assert_eq!(*talk.service.asked.borrow(), []);
    talk.act(View::find_more);
    assert_eq!(*talk.service.asked.borrow(), [Request::Find(FIRST)]);
    assert_eq!(panel(&talk).finds, Finds::Left);
    press(&mut talk, BTN_LEFT);
    press(&mut talk, SIXTH + 1);
    assert_eq!(names(&talk), ["Left click", "Button 6", "Button 7"]);

    // In another window the buttons do their work, and the search goes on here afterwards.
    talk.act(|v| v.set_keyboard(false));
    assert_eq!(
        talk.service.asked.borrow().last(),
        Some(&Request::Listen(FIRST, false))
    );
    assert_eq!(panel(&talk).finds, Finds::Left);
    press(&mut talk, SIXTH + 2);
    assert_eq!(names(&talk).len(), 3);
    talk.act(|v| v.set_keyboard(true));
    assert!(talk.service.asked.borrow().contains(&Request::Find(FIRST)));

    // Nobody can search now.
    let mut talk = unknown(6);
    let other = talk.service.host.connect(Box::new(|_| {}));
    other.find_buttons(FIRST).unwrap();
    talk.act(View::describe);
    assert_eq!(panel(&talk).finds, Finds::Nothing);
    assert_ne!(talk.view.said(), "");
}

#[test]
fn markers_go_where_the_hand_puts_them() {
    let mut talk = adding(8, &NINE[..8]);
    let at = |talk: &Talk, i: usize| talk.view.buttons()[i].at;
    // Each new one has a place of its own.
    let places: Vec<_> = (0..8).map(|i| at(&talk, i)).collect();
    for (i, a) in places.iter().enumerate() {
        for b in &places[..i] {
            assert!(
                (a[0] - b[0]).abs() + (a[1] - b[1]).abs() > 0.05,
                "{a:?} {b:?}"
            );
        }
    }
    // Not from its middle: it does not jump.
    let [x, y] = at(&talk, 5);
    talk.act(|v| v.take_marker(x + 0.02, y));
    assert_eq!((at(&talk, 5), panel(&talk).chosen), ([x, y], Some(5)));
    talk.act(|v| v.move_marker(0.52, 0.3));
    let near = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).abs() + (a[1] - b[1]).abs() < 0.002;
    assert!(near(at(&talk, 5), [0.5, 0.3]));
    // Never outside, and not after the hand has let go.
    talk.act(|v| v.move_marker(-3., 7.));
    assert_eq!(at(&talk, 5), [0., 1.]);
    talk.act(|v| v.move_marker(0.1, 0.4));
    talk.act(View::leave_marker);
    talk.act(|v| v.move_marker(0.9, 0.9));
    assert!(near(at(&talk, 5), [0.08, 0.4]));
    // Beside every marker there is nothing to take.
    talk.act(|v| v.take_marker(0.5, 0.95));
    talk.act(|v| v.move_marker(0.1, 0.1));
    assert!(near(at(&talk, 5), [0.08, 0.4]));
    talk.act(|v| v.nudge_marker(5, 2, -1));
    assert!(near(at(&talk, 5), [0.1, 0.39]));
    talk.act(View::finish_describing);
    assert!(near(spec(&talk.service).buttons[5].at, [0.1, 0.39]));
    assert!(near(at(&talk, 5), [0.1, 0.39]));
}

/// Twelve names are not typed twice because a disk was full.
#[test]
fn what_is_refused_is_said_and_stays() {
    let mut talk = adding(6, &[BTN_LEFT, SIXTH]);
    type_name(&mut talk, Field::ButtonName, "Sniper");
    let to = done_without_an_answer(&mut talk);
    assert!(talk.view.is_saving());
    talk.service.is_late.set(false);
    let result = Err(Error::Failed("The disk is full.".into()));
    let now = Some(Ok(talk.service.look()));
    talk.view.hear(News::Answer { to, result, now }, 0);
    assert_eq!(talk.view.said(), "The disk is full.");
    assert_eq!(names(&talk), ["Left click", "Sniper"]);
    assert_eq!(panel(&talk).finds, Finds::Nothing);
    assert!(!talk.view.is_saving());
    talk.act(View::finish_describing);
    assert_eq!(spec(&talk.service).buttons[1].label, "Sniper");
}

/// "Done", and what the service has to answer.
fn done_without_an_answer(talk: &mut Talk) -> Request {
    // Then there is no search to end after it.
    talk.view.hear(News::ListeningEnded, 0);
    talk.settle();
    talk.service.is_late.set(true);
    talk.act(View::finish_describing);
    let to = talk.service.take_last();
    assert!(matches!(to, Request::Aside(_)), "{to:?}");
    to
}

/// The service writes the file first and looks at the mouse a moment later.
#[test]
fn undo_works_although_the_mouse_changes_later() {
    let mut talk = adding(6, &[BTN_LEFT, SIXTH]);
    let before = talk.service.look();
    let to = done_without_an_answer(&mut talk);
    talk.view.hear(
        News::Answer {
            to,
            result: Ok(()),
            now: Some(Ok(before)),
        },
        0,
    );
    // The window may close now, and offers nothing twice.
    assert!(!talk.view.is_saving() && !talk.view.can_add_mouse());
    assert!(talk.view.can_undo());
}

#[test]
fn adding_can_be_taken_back_and_done_again() {
    let mut talk = adding(6, &[BTN_LEFT, SIXTH]);
    type_name(&mut talk, Field::MouseName, "ACME");
    talk.act(View::finish_describing);
    let added = spec(&talk.service);
    // Not of what is not in sight, whichever way somebody asks.
    edit_buttons(&mut talk);
    assert!(!talk.view.can_undo());
    talk.act(View::undo);
    assert_eq!(spec(&talk.service), added);
    talk.act(View::close);
    talk.act(View::undo);
    assert_eq!(talk.done(), "Undone");
    assert_eq!(state(&talk.service).described_by, DescribedBy::Nobody);
    assert!(talk.view.can_add_mouse());
    talk.act(View::describe);
    talk.act(View::redo);
    assert_eq!(state(&talk.service).described_by, DescribedBy::Nobody);
    talk.act(View::close);
    talk.act(View::redo);
    assert_eq!(talk.done(), "Redone");
    assert_eq!(spec(&talk.service), added);
}

#[test]
fn it_can_be_changed_and_removed_and_the_settings_stay() {
    let mut talk = adding(8, &[BTN_LEFT, SIXTH]);
    type_name(&mut talk, Field::ButtonName, "Sniper");
    talk.act(View::finish_describing);
    let copy = |talk: &mut Talk| {
        let button = names(talk)
            .iter()
            .position(|name| name == "Sniper")
            .unwrap();
        talk.act(|v| {
            v.open(button);
            let copy = v.choices().iter().position(|c| c.name == "Copy").unwrap();
            v.choose(copy);
            v.close();
        });
    };
    copy(&mut talk);
    let does = |talk: &Talk| {
        let model = state(&talk.service).mouse;
        let own = talk.service.own(FIRST);
        let mut found = own.buttons.iter();
        let found =
            found.find(|(id, _)| model.canonical(&ButtonId::Linux(SIXTH)) == model.canonical(id));
        found.map(|(_, action)| action.clone())
    };
    assert!(matches!(does(&talk), Some(Action::Key { .. })));

    edit_buttons(&mut talk);
    assert_eq!(
        (panel(&talk).finds, panel(&talk).is_new),
        (Finds::Nothing, false)
    );
    assert_eq!(names(&talk), ["Left click", "Sniper"]);
    // A new one, which is told by another name now.
    talk.act(View::find_more);
    for code in [BTN_LEFT, SIXTH, SIXTH + 1] {
        press(&mut talk, code);
    }
    assert_eq!(names(&talk), ["Left click", "Sniper", "Button 7"]);
    talk.act(|v| v.open(1));
    type_name(&mut talk, Field::ButtonName, "Thumb");
    talk.act(View::finish_describing);
    // And not "changed elsewhere", although the settings have other names now.
    assert_eq!(talk.done(), "Buttons of USB Gaming Mouse changed");
    assert_eq!(spec(&talk.service).buttons.len(), 3);
    assert!(matches!(does(&talk), Some(Action::Key { .. })));
    // Nothing is different.
    let before = talk.service.look();
    edit_buttons(&mut talk);
    talk.act(View::finish_describing);
    assert_eq!(talk.service.look().state, before.state);

    assert!(!talk.view.replaces_ours());
    remove_layout(&mut talk);
    assert_eq!(talk.done(), "Custom layout of USB Gaming Mouse removed");
    assert_eq!(state(&talk.service).described_by, DescribedBy::Nobody);
    assert!(matches!(does(&talk), Some(Action::Key { .. })));
    talk.act(View::undo);
    assert_eq!(spec(&talk.service).buttons[1].label, "Thumb");
    assert!(matches!(does(&talk), Some(Action::Key { .. })));
}

/// Ratonera knows it meanwhile, so the button that opened the panel is gone.
#[test]
fn the_keyboard_goes_on_when_the_mouse_becomes_a_known_one() {
    let hand = Hand::new(mouse(7));
    hand.tab_to("Set up buttons");
    hand.key(Key::Return);
    let known = demo::known("g502-x-plus").unwrap();
    hand.app.service.host.edit(FIRST, |m| {
        *m = MouseState {
            key: m.key,
            ..known
        }
    });
    hand.app.settle();
    hand.tab_to("Cancel");
    hand.key(Key::Return);
    assert_eq!(hand.page().get_panel(), PanelKind::Closed);
    assert_eq!(focused(&hand.app).unwrap().name, "Default");
}

/// The names of the person are used although Ratonera has some for this mouse.
#[test]
fn ours_come_back() {
    let mut talk = adding(6, &[BTN_LEFT]);
    talk.act(View::finish_describing);
    talk.service.host.edit(FIRST, |m| {
        if let DescribedBy::Person { replaces_ours, .. } = &mut m.described_by {
            *replaces_ours = true;
        }
    });
    talk.settle();
    assert!(talk.view.replaces_ours());
    remove_layout(&mut talk);
    assert_eq!(talk.done(), "USB Gaming Mouse reset to the built-in layout");
    // The service would refuse it.
    assert!(!talk.view.can_undo());
}

#[test]
fn it_is_offered_only_where_it_works() {
    let known = Talk::at_mouse(with_mouse(demo::known("g502-x-plus").unwrap()));
    let has_layout = |talk: &Talk| (talk.view.can_edit_mouse(), talk.view.has_layout());
    assert!(!known.view.can_add_mouse());
    assert_eq!(has_layout(&known), (false, false));
    let mut talk = unknown(5);
    assert!(talk.view.can_add_mouse());
    assert_eq!(has_layout(&talk), (false, false));
    talk.service.host.edit(FIRST, |m| m.link = Link::Away);
    talk.settle();
    assert!(!talk.view.can_add_mouse());
}

#[test]
fn sharing_shows_everything_and_saves_it_where_the_person_says() {
    let folder = std::env::temp_dir().join(format!("ratonera-ui-share-{}", std::process::id()));
    let mut talk = adding(6, &[BTN_LEFT, SIXTH]);
    type_name(&mut talk, Field::MouseName, "ACME One");
    talk.act(View::finish_describing);
    // Whatever is open beside the page.
    talk.act(|v| v.open(1));
    edit_buttons(&mut talk);
    talk.act(View::share_mouse);
    let sharing = talk.view.sharing().expect("it is shown");
    assert_eq!((&*sharing.folder, &sharing.saved), (DOWNLOADS, &None));
    let SharedMouse { file, text, how } = sharing.shared.clone();
    assert_eq!(
        (&*file, DeviceSpec::parse(&text).unwrap().name),
        ("acme-one.toml", "ACME One".into())
    );
    assert!(how.contains("Nothing is sent"), "{how}");
    assert!(!how.contains("http"), "there is no address yet");

    let saved = |talk: &Talk| talk.view.sharing().unwrap().saved.clone();
    type_name(&mut talk, Field::Folder, "Documents");
    talk.act(View::save_shared);
    assert!(
        saved(&talk)
            .unwrap()
            .unwrap_err()
            .starts_with("A folder has to begin")
    );
    type_name(&mut talk, Field::Folder, "/proc/ratonera");
    assert_eq!(saved(&talk), None);
    talk.act(View::save_shared);
    assert!(
        saved(&talk)
            .unwrap()
            .unwrap_err()
            .starts_with("Not saved in /proc/ratonera: ")
    );
    type_name(&mut talk, Field::Folder, &format!(" {} ", folder.display()));
    for name in ["acme-one.toml", "acme-one-2.toml"] {
        talk.act(View::save_shared);
        let file = folder.join(name);
        assert_eq!(saved(&talk), Some(Ok(file.display().to_string())));
        assert_eq!(std::fs::read_to_string(file).unwrap(), text);
    }
    std::fs::remove_dir_all(folder).unwrap();
    talk.act(View::go_back);
    assert_eq!(
        (talk.view.panel(), talk.view.place()),
        (&Panel::Closed, Place::Mouse)
    );
}

/// Only the person can let in what Linux takes for a keyboard, so there is a line to copy.
#[test]
fn a_whole_keyboard_gets_its_line() {
    let mut talk = unknown(5);
    let rule = ratonera_model::device::rule("1234:5678");
    talk.service.host.edit(FIRST, |m| {
        m.link = Link::NoPermission;
        m.mouse.capabilities.buttons = None;
        m.rule = Some(rule.clone());
        m.troubles = vec![Trouble {
            found: "It says that it is a keyboard.".into(),
            advice: String::new(),
            fix: None,
        }];
    });
    talk.settle();
    let line = format!("echo '{rule}' | sudo tee -a {RULES} && sudo udevadm control --reload");
    let notice = talk.view.notice().unwrap();
    assert_eq!(
        (notice.command, notice.button),
        (line.clone(), String::new())
    );
    // A question first, which has a button.
    talk.service.host.edit(FIRST, |m| {
        m.link = Link::AsksFirst;
        m.rule = None;
        m.troubles[0].fix = Some(Fix::UseWithKeys(FIRST));
    });
    talk.settle();
    let asks = talk.view.notice().unwrap();
    assert_eq!((&*asks.command, &*asks.button), ("", "Enable"));
}

// In the window

fn anchor(hand: &Hand, name: &str) -> [f32; 2] {
    let origin = drawing_origin(&hand.app);
    let buttons = hand.page().get_buttons();
    let button = buttons.iter().find(|b| b.name == name).unwrap();
    [origin[0] + button.anchor_x, origin[1] + button.anchor_y]
}

fn press_on(desk: &Desk, codes: &[u16]) {
    for code in codes {
        for down in [true, false] {
            desk.service
                .host
                .button(FIRST, &ButtonId::Linux(*code), down);
            desk.settle();
        }
    }
}

/// With the pointer. It is the marker that moves and not the page: there is nothing to scroll while
/// buttons are described, not even with as many as there can be in the smallest window.
#[test]
fn a_marker_can_be_dragged() {
    for (size, buttons) in [(SMALL, 7), (SMALLEST, 16)] {
        let desk = Desk::at_mouse(with_mouse(mouse(buttons)), size, 1.0);
        rest();
        let hand = Hand {
            app: desk,
            clicks: 0,
        };
        hand.page().invoke_add_mouse();
        hand.app.settle();
        let codes: Vec<u16> = (BTN_LEFT..BTN_LEFT + buttons).collect();
        press_on(&hand.app, &codes);
        assert!(f32::from(size[1]) > hand.page().get_least_height() + 90.);
        // The page has changed.
        rest();
        let at = |hand: &Hand| hand.app.view().buttons()[1].at;
        let from = at(&hand);
        let [x, y] = anchor(&hand, "Right click");
        let position = |by: f32| LogicalPosition::new(x + by, y + 2. * by);
        let button = PointerEventButton::Left;
        hand.send(WindowEvent::PointerMoved {
            position: position(0.),
        });
        hand.send(WindowEvent::PointerPressed {
            position: position(0.),
            button,
        });
        for step in 1..=8 {
            hand.send(WindowEvent::PointerMoved {
                position: position(step as f32 * 5.),
            });
        }
        let now = anchor(&hand, "Right click");
        assert!(
            (now[0] - x - 40.).abs() < 2. && (now[1] - y - 80.).abs() < 2.,
            "{now:?} {x} {y}"
        );
        hand.send(WindowEvent::PointerReleased {
            position: position(40.),
            button,
        });
        hand.send(WindowEvent::PointerMoved {
            position: position(0.),
        });
        let to = at(&hand);
        assert!(to[0] > from[0] && to[1] > from[1], "{from:?} {to:?}");
        assert_eq!(anchor(&hand, "Right click"), now, "the hand has let go");
        assert_eq!(hand.page().get_selected(), 1);
    }
}

/// Mice with many buttons gain most from names.
#[test]
fn the_offer_is_in_sight_with_any_number_of_buttons() {
    for buttons in 5..=16 {
        let desk = Desk::at_mouse(with_mouse(mouse(buttons)), SMALLEST, 1.0);
        rest();
        let mut hand = Hand {
            app: desk,
            clicks: 0,
        };
        let there = controls(&hand.app);
        let there = there.iter().find(|c| c.name == "Set up buttons");
        let [x, y, width, height] = there.unwrap_or_else(|| panic!("none with {buttons}")).at;
        let [right, bottom] = SMALLEST.map(f32::from);
        assert!(x >= 0. && y >= 0. && x + width <= right && y + height <= bottom);
        // On its last line, which is cut first.
        hand.click_at(x + width / 2., y + height - 1.);
        assert_eq!(hand.page().get_panel(), PanelKind::Describe, "{buttons}");
    }
}

/// The pointer lies still while the left button is pressed as asked, where "Set up buttons" was.
#[test]
fn the_press_that_is_asked_for_changes_nothing() {
    for size in [SMALLEST, SMALL, [1080, 620], [1280, 800]] {
        let desk = Desk::at_mouse(with_mouse(mouse(9)), size, 1.0);
        rest();
        let mut hand = Hand {
            app: desk,
            clicks: 0,
        };
        let there = controls(&hand.app);
        let there = there.iter().find(|c| c.name == "Set up buttons").unwrap();
        let [x, y, width, height] = there.at;
        hand.click("Set up buttons");
        let before = hand.app.view().describing().cloned();
        for part in [0.05, 0.5, 0.95] {
            hand.click_at(x + part * width, y + height / 2.);
            assert_eq!(hand.app.view().describing().cloned(), before, "{size:?}");
        }
    }
}

/// Many cheap mice have thumb buttons that are the keys of a number pad. Linux passes them on, so
/// they arrive as if somebody typed.
#[test]
fn a_button_that_types_writes_into_no_name() {
    let mut hand = Hand::new(mouse(9));
    hand.click("Set up buttons");
    let is_untouched = |hand: &Hand, names: &[&str]| {
        assert_eq!(hand.page().get_panel(), PanelKind::Describe);
        assert_eq!(hand.page().get_mouse_name(), "USB Gaming Mouse");
        let found = hand.app.view().buttons().into_iter().map(|b| b.name);
        assert_eq!(found.collect::<Vec<_>>(), names);
    };
    let keeps = "This button types a key and cannot be changed";
    let types = |hand: &Hand, names: &[&str]| {
        for key in ["1".into(), SharedString::from(Key::Return)] {
            hand.key(key);
            assert_eq!(hand.page().get_said(), keeps);
            is_untouched(hand, names);
        }
        hand.key(Key::Escape);
        let said = hand.page().get_said();
        assert!(
            said.contains("cannot be changed") && said.contains("Click Cancel"),
            "{said}"
        );
        is_untouched(hand, names);
    };
    types(&hand, &["Left click"]);
    press_on(&hand.app, &[BTN_LEFT, BTN_RIGHT]);
    types(&hand, &["Left click", "Right click"]);
    // Whoever has typed a name goes on with Enter, or just presses the next button.
    for (ends, names) in [
        (true, vec!["Left click", "Right clicka"]),
        (false, vec!["Left click", "Right clickab", "Button 6"]),
    ] {
        hand.click("Name of the button");
        hand.key(if ends { "a" } else { "b" });
        if ends {
            hand.key(Key::Return);
        } else {
            press_on(&hand.app, &[SIXTH]);
        }
        types(&hand, &names);
    }
    // Shift alone is on the way to something else.
    press_on(&hand.app, &[BTN_RIGHT]);
    let before = hand.page().get_said();
    hand.key(Key::Shift);
    assert_eq!(hand.page().get_said(), before);
    // Esc in a field takes back what is typed there, and nothing more.
    hand.click("Name of the mouse");
    hand.key("x");
    hand.key(Key::Escape);
    hand.key(Key::Escape);
    is_untouched(&hand, &["Left click", "Right clickab", "Button 6"]);
    // The other kind that no window hears of.
    let hint = "Buttons that do not appear cannot be changed.";
    let texts = with_role(&hand.app, AccessibleRole::Text);
    assert!(
        texts
            .iter()
            .any(|t| t.accessible_label().is_some_and(|l| l == hint))
    );
    // Later there is nothing to mix it up with.
    hand.app.tell(News::ListeningEnded);
    hand.key(Key::Escape);
    assert_eq!(hand.page().get_panel(), PanelKind::Closed);

    // The search begins again with the keyboard where it was at first.
    hand.click("Set up buttons");
    hand.click("Name of the mouse");
    hand.app.tell(News::ListeningEnded);
    hand.click("Find buttons");
    types(&hand, &["Left click"]);
}

/// The names are one stop between the field and "Done", however many there are.
#[test]
fn the_list_of_names_is_one_stop() {
    let hand = Hand::new(mouse(9));
    hand.page().invoke_add_mouse();
    hand.app.settle();
    press_on(&hand.app, &NINE[..6]);
    let name = |hand: &Hand| focused(&hand.app).unwrap().name;
    let next = |hand: &Hand, key: Key| {
        hand.key(key);
        mock_elapsed_time(Duration::from_millis(300));
        name(hand)
    };
    hand.tab_to("Name of the button");
    // The name that it has.
    assert_eq!(next(&hand, Key::Tab), "Button 6");
    assert_eq!(next(&hand, Key::UpArrow), "Button 6");
    assert_eq!(next(&hand, Key::DownArrow), "Wheel tilt left");
    assert_eq!(next(&hand, Key::DownArrow), "Wheel tilt right");
    assert_eq!(next(&hand, Key::Tab), "Done");
    assert_eq!(next(&hand, Key::Backtab), "Wheel tilt right");
    hand.key(Key::Return);
    assert_eq!(hand.page().get_button_name(), "Wheel tilt right");
    for _ in 0..40 {
        next(&hand, Key::DownArrow);
    }
    assert_eq!(name(&hand), "Thumb 12");
}

#[test]
fn it_works_without_a_pointer() {
    let hand = Hand::new(mouse(7));
    hand.tab_to("Set up buttons");
    hand.key(Key::Return);
    assert_eq!(hand.page().get_panel(), PanelKind::Describe);
    // The name of the mouse is the next stop. It does not have the keyboard: see
    // `a_button_that_types_writes_into_no_name`.
    assert!(focused(&hand.app).is_none());
    hand.key(Key::Tab);
    assert_eq!(focused(&hand.app).unwrap().name, "Name of the mouse");
    press_on(&hand.app, &[BTN_LEFT, BTN_RIGHT, SIXTH]);
    hand.tab_to("Name of the button");
    hand.with_control(false, "a");
    for letter in ["S", "i", "d", "e"] {
        hand.key(letter);
    }
    hand.key(Key::Return);
    hand.tab_to("Side");
    let before = hand.app.view().buttons()[2].at;
    for key in [Key::LeftArrow, Key::LeftArrow, Key::UpArrow] {
        hand.key(key);
    }
    let now = hand.app.view().buttons()[2].at;
    assert!(
        now[0] < before[0] && now[1] < before[1],
        "{before:?} {now:?}"
    );
    assert_eq!(focused(&hand.app).unwrap().name, "Side");
    hand.key(Key::Delete);
    assert_eq!(hand.page().get_panel(), PanelKind::Describe);
    hand.tab_to("Done");
    hand.key(Key::Return);
    assert_eq!(hand.app.done(), "USB Gaming Mouse set up");
    assert_eq!(spec(&hand.app.service).buttons[2].label, "Side");
    assert_eq!(focused(&hand.app).unwrap().name, "Edit buttons");

    // Neither takes back what was done before: it is not in sight.
    let added = spec(&hand.app.service);
    hand.key(Key::Return);
    assert_eq!(focused(&hand.app).unwrap().name, "Name of the mouse");
    hand.tab_to("Side");
    hand.key(Key::LeftArrow);
    let moved = hand.app.view().buttons()[2].at;
    for shift in [false, true] {
        hand.with_control(shift, "z");
        assert_eq!(hand.page().get_panel(), PanelKind::Describe);
        assert_eq!(hand.app.view().buttons()[2].at, moved);
        assert_eq!(spec(&hand.app.service), added);
    }

    // Esc gives up, and is where it began.
    let hand = Hand::new(mouse(7));
    hand.tab_to("Set up buttons");
    hand.key(Key::Return);
    // Nothing else is open meanwhile.
    hand.with_control(false, "p");
    hand.with_control(false, "2");
    assert_eq!(
        (
            hand.page().get_profile_menu_is_open(),
            hand.page().get_panel()
        ),
        (false, PanelKind::Describe)
    );
    // Not while it could be a button of the mouse.
    hand.app.tell(News::ListeningEnded);
    hand.key(Key::Escape);
    assert_eq!(hand.page().get_panel(), PanelKind::Closed);
    assert_eq!(focused(&hand.app).unwrap().name, "Set up buttons");
}

/// The last change is saved when the window closes at once, and a half-finished one is gone.
#[test]
fn closing_the_window_at_once() {
    let desk = Desk::at_mouse(with_mouse(mouse(9)), SMALL, 1.0);
    added(&desk);
    desk.page().invoke_add_mouse();
    desk.page().invoke_typing_mouse_name("Half".into());
    desk.finish(Duration::ZERO);
    assert_eq!(spec(&desk.service).name, "ACME Nine");
}
