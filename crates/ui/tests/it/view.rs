//! What the clicks do, without a window.
use crate::common::{FIRST, Service, Talk, in_our_hands, no_mouse, with_mouse};
use ratonera_ipc::fake::FakeHost;
use ratonera_ipc::{ByHand, Error, Fix, Host, Line, Link, State, Trouble, Why};
use ratonera_model::device::DpiRange;
use ratonera_model::ipc::{MouseKey, Topic, Unavailable};
use ratonera_model::{Action, BTN_LEFT, ButtonId, DESKTOP, MacroStep, MouseProfile, Settings};
use ratonera_ui::demo;
use ratonera_ui::view::{
    Mode, News, Number, Panel, Place, Question, Repair, Request, Tab, Thing, View,
};

fn g502() -> Talk {
    Talk::at_mouse(with_mouse(demo::known("g502-x-plus").unwrap()))
}

fn unknown(buttons: u16) -> Talk {
    Talk::at_mouse(with_mouse(demo::unknown("Mouse", buttons)))
}

fn place(view: &View, id: &str) -> usize {
    let buttons = view.buttons();
    buttons.iter().position(|b| b.id == id.into()).unwrap()
}

/// As the service has it.
fn saved(talk: &Talk) -> Settings {
    talk.service.saved()
}

fn own(talk: &Talk) -> MouseProfile {
    talk.service.own(FIRST)
}

fn assigned(talk: &Talk, id: &str) -> Option<Action> {
    own(talk).buttons.get(&id.into()).cloned()
}

fn speed(talk: &Talk) -> String {
    talk.view.speed().unwrap().text
}

/// The action with this name, in the open panel.
fn choose(view: &mut View, name: &str) {
    let names: Vec<String> = view.choices().into_iter().map(|c| c.name).collect();
    let place = names.iter().position(|n| n == name);
    view.choose(place.unwrap_or_else(|| panic!("no {name} in {names:?}")));
}

fn assign(talk: &mut Talk, id: &str, action: &str) {
    let button = place(&talk.view, id);
    talk.act(|v| {
        v.open(button);
        choose(v, action);
    });
}

/// Whatever the panel offers can really be set, for every button of every mouse we know.
#[test]
fn everything_that_is_offered_works() {
    let known = ratonera_model::device::builtin();
    let known = known.iter().map(|d| demo::known(&d.id).unwrap());
    for mouse in known.chain([demo::unknown("Mouse", 5), demo::unknown("Mouse", 16)]) {
        let mut talk = Talk::at_mouse(with_mouse(mouse));
        for button in 0..talk.view.buttons().len() {
            if talk.view.fixed(button).is_some() {
                continue;
            }
            for find in ["", "e"] {
                talk.view.open(button);
                let normal = talk.view.buttons()[button].does.clone();
                talk.view.find(find);
                let choices = talk.view.choices();
                assert!(find.is_empty() == choices.iter().any(|c| c.is_heading));
                for choice in choices {
                    let is_no_action = choice.name == "Open app..." || choice.hint == "Default";
                    if choice.is_heading || choice.is_now || is_no_action {
                        continue;
                    }
                    talk.act(|v| {
                        v.open(button);
                        v.back_to_normal();
                        v.find(find);
                        choose(v, &choice.name);
                    });
                    let now = &talk.view.buttons()[button];
                    assert_eq!(now.does, choice.name, "{}: {}", now.name, talk.done());
                    assert!(now.changed, "{}: {}", now.name, now.does);
                    let said = talk.done();
                    assert!(said.starts_with(&format!("{} set to ", now.name)), "{said}");
                }
                talk.act(View::back_to_normal);
                assert_eq!(talk.view.buttons()[button].does, normal);
                assert!(!talk.view.buttons()[button].changed);
            }
        }
        assert_eq!(saved(&talk), *talk.view.settings());
    }
}

/// What it does by default is on top, and what it does now is marked; then what is likely for this button; then the rest under
/// headings, each action once.
#[test]
fn the_panel_is_in_order() {
    let mut talk = g502();
    for (id, now, first) in [
        ("middle", "Middle click", "Drag to scroll"),
        ("back", "Back", "Copy"),
        ("tilt_right", "Scroll right", "Volume up"),
    ] {
        talk.view.open(place(&talk.view, id));
        let choices = talk.view.choices();
        assert_eq!((&*choices[0].name, choices[0].is_now), (now, true));
        assert_eq!(choices[0].hint, "Default");
        assert_eq!(choices[1].name, first);
        let heading = choices.iter().position(|c| c.is_heading).unwrap();
        // With what it does now, and "Open app...".
        assert_eq!(heading, 1 + 5 + 1, "{id}");
        assert_eq!(choices[heading].name, "Mouse");
        let mut names: Vec<&str> = choices.iter().map(|c| &*c.name).collect();
        names.sort();
        names.dedup();
        // "Mouse" is a heading only.
        assert_eq!(names.len(), choices.len(), "{id}: {names:?}");
    }
    // With something else, the way back stays where it was.
    assign(&mut talk, "middle", "Copy");
    talk.view.open(place(&talk.view, "middle"));
    let choices = talk.view.choices();
    let line = |i: usize| (&*choices[i].name, &*choices[i].hint, choices[i].is_now);
    assert_eq!(line(0), ("Middle click", "Default", false));
    assert_eq!(line(1), ("Copy", "Ctrl + C", true));
    talk.act(|v| v.choose(0));
    assert_eq!(assigned(&talk, "middle"), None);
}

/// People are surprised by it, and the other way is beside it.
#[test]
fn the_middle_click_says_what_it_does() {
    for (mut talk, wheel) in [(g502(), "middle"), (unknown(5), "linux:274")] {
        talk.view.open(place(&talk.view, wheel));
        let choices = talk.view.choices();
        assert_eq!(choices[0].name, "Middle click");
        assert_eq!(choices[0].tip, "Pastes selection, opens links in a new tab");
        // Its button is not in the middle of anything.
        let button = &talk.view.buttons()[place(&talk.view, wheel)];
        assert_eq!(
            (&*button.name, &*button.does),
            ("Wheel click", "Wheel click")
        );
        assert_eq!(choices[1].name, "Drag to scroll");
        let twice = choices.iter().filter(|c| c.name == "Middle click");
        assert_eq!(twice.count(), 1);
        assign(&mut talk, wheel, "Drag to scroll");
        assert_eq!(assigned(&talk, wheel), Some(Action::MoveToScroll));
    }
}

#[test]
fn a_button_can_open_a_program() {
    let mut talk = g502();
    assign(&mut talk, "back", "Open app...");
    let back = place(&talk.view, "back");
    assert_eq!(*talk.view.panel(), Panel::Assign(back, Mode::OpenProgram));
    talk.view.find("fire");
    assert_eq!(talk.view.choices().len(), 1);
    talk.act(|v| v.choose(0));
    let program = "firefox".into();
    let args = vec![];
    assert_eq!(
        assigned(&talk, "back"),
        Some(Action::Launch { program, args })
    );
    assert_eq!(talk.view.buttons()[back].does, "Open firefox");
}

#[test]
fn undo_takes_back_everything_and_redo_brings_it_again() {
    let mut talk = g502();
    let first = saved(&talk);
    talk.act(|v| v.change_speed(true));
    assign(&mut talk, "back", "Copy");
    talk.act(View::back_to_normal);
    talk.act(|v| v.change_speed(false));
    let last = saved(&talk);
    let mut steps = 0;
    while talk.view.can_undo() {
        talk.act(View::undo);
        steps += 1;
    }
    assert_eq!((steps, saved(&talk)), (4, first));
    assert_eq!(talk.done(), "Undone");
    for _ in 0..steps + 1 {
        talk.act(View::redo);
    }
    assert_eq!(saved(&talk), last);
    assert!(talk.view.take_requests().is_empty());
}

#[test]
fn the_left_click_stays() {
    for mut talk in [g502(), unknown(5)] {
        let mouse = talk.view.mouse().unwrap().mouse.clone();
        assert!(mouse.is_left(&talk.view.buttons()[0].id));
        talk.act(|view| {
            view.open(0);
            assert!(view.fixed(0).is_some());
            view.choose(0);
            view.press_key();
            view.key(30, true, 0);
            view.record();
            view.key(30, true, 0);
            view.stop_recording(false);
            view.back_to_normal();
        });
        assert!(!talk.view.can_undo());
    }
}

/// The settings may name a button by its code; choosing replaces that entry.
#[test]
fn a_button_has_one_entry_whatever_it_is_called() {
    let mut talk = g502();
    talk.service.outside(|s| {
        let buttons = &mut s.change("g502-x-plus", &DESKTOP).buttons;
        buttons.insert("linux:275".into(), Action::Disabled);
    });
    talk.settle();
    let back = place(&talk.view, "back");
    assert_eq!(talk.view.buttons()[back].does, "Disabled");
    assign(&mut talk, "back", "Copy");
    assert_eq!(own(&talk).buttons.len(), 1);
    assert!(assigned(&talk, "back").is_some());
}

#[test]
fn choosing_the_normal_job_is_back_to_normal() {
    let mut talk = unknown(5);
    assign(&mut talk, "linux:275", "Copy");
    assert!(assigned(&talk, "linux:275").is_some());
    // The list has it as "Default", but it can still arrive as a code.
    talk.act(|v| {
        v.press_key();
        v.key(275, true, 0);
    });
    assert_eq!(assigned(&talk, "linux:275"), None);
    let said = talk.done();
    assert!(said == "Back reset to default", "{said}");
}

/// "Precision mode" needs steps, which the profile takes from the mouse. Its value can be changed right
/// there.
#[test]
fn precision_keeps_the_speed_of_the_mouse() {
    let mut talk = g502();
    let before = speed(&talk);
    let back = place(&talk.view, "back");
    talk.act(|v| {
        v.open(back);
        v.find("slow");
        v.choose(0);
    });
    assert_eq!(assigned(&talk, "back"), Some(Action::DpiShift));
    assert_eq!(speed(&talk), before);
    assert_eq!(talk.view.does(), Some(Action::DpiShift));
    talk.act(|v| v.nudge(ratonera_ui::view::Number::Precision, true));
    assert_eq!(own(&talk).dpi.unwrap().shift, 600);
    assert_eq!(speed(&talk), before);
}

#[test]
fn speed_goes_to_both_ends_and_says_so() {
    for mut talk in [g502(), unknown(5)] {
        for (faster, end, said) in [(true, 1., "Maximum"), (false, 0., "Minimum")] {
            // Not every single step of a mouse with 510 of them.
            talk.act(|v| v.set_speed(if faster { 0.99 } else { 0.01 }));
            for _ in 0..20 {
                talk.act(|v| v.change_speed(faster));
            }
            assert_eq!(talk.view.speed().unwrap().place, end);
            assert!(talk.view.said().contains(said));
        }
    }
    let mut mouse = demo::unknown("Mouse", 5);
    mouse.speed.desktop = None;
    assert!(Talk::at_mouse(with_mouse(mouse)).view.speed().is_none());
}

/// The speed under the hand is what it gets when the hand lets go.
#[test]
fn the_ruler_does_what_it_shows() {
    let mut talk = g502();
    for place in [0., 0.13, 0.5, 0.77, 1.] {
        let shown = talk.view.speed_at(place);
        talk.act(|v| v.set_speed(place));
        assert_eq!(speed(&talk), shown);
        let there = talk.view.speed().unwrap().place;
        assert!((there - place).abs() < 0.01, "{place}: {there}");
    }
    // The steps are where they are drawn.
    let steps = talk.view.speed().unwrap().steps;
    assert_eq!(steps.len(), 5);
    for (i, step) in steps.iter().enumerate() {
        assert_eq!(talk.view.step_at(step.place + 0.004, 0.02), Some(i));
    }
    let mut talk = unknown(5);
    assert_eq!(talk.view.speed_at(0.5), "0");
    talk.act(|v| v.set_speed(0.74));
    assert_eq!(speed(&talk), "+5");
}

#[test]
fn a_step_is_used_moved_added_and_removed() {
    let mut talk = g502();
    let stages = |talk: &Talk| own(talk).dpi.map(|d| (d.stages, d.active));
    talk.act(|v| v.use_dpi_step(3));
    assert_eq!(speed(&talk), "2400");
    assert!(!talk.view.can_add_dpi_step(), "five are all there can be");
    talk.act(|v| v.remove_dpi_step(4));
    talk.act(|v| v.remove_dpi_step(0));
    assert_eq!(stages(&talk), Some((vec![1200, 1600, 2400], 2)));
    assert_eq!(speed(&talk), "2400", "the speed stays");
    // Over another one, so it changes its place in the row and stays the one in use.
    let to = talk.view.speed().unwrap().steps[0].place - 0.05;
    talk.act(|v| v.move_dpi_step(2, to));
    let (steps, active) = stages(&talk).unwrap();
    assert_eq!((active, steps[1..].to_vec()), (0, vec![1200, 1600]));
    // One that is not in use does not change the speed.
    let before = speed(&talk);
    talk.act(|v| v.nudge_dpi_step(2, true));
    assert_eq!(stages(&talk).unwrap().0[2], 2000);
    assert_eq!(speed(&talk), before);
    talk.act(View::add_dpi_step);
    assert_eq!(stages(&talk).unwrap().0[3], 2400);
    assert_eq!(speed(&talk), before);
}

#[test]
fn a_typed_speed_becomes_the_nearest_one_that_the_mouse_has() {
    use ratonera_ui::view::Field;
    let mut talk = g502();
    let mut type_in = |text: &str| {
        talk.act(|v| {
            v.typing(Field::Speed, text);
            v.go_on();
        });
        (speed(&talk), talk.view.said().to_owned())
    };
    assert_eq!(type_in("1650").0, "1650");
    let (speed_now, said) = type_in("1213 dpi");
    assert_eq!(speed_now, "1200");
    assert_eq!(said, "1213 DPI is not available. The nearest is 1200.");
    assert_eq!(type_in("99999").0, "25600");
    let (speed_now, said) = type_in("fast");
    assert_eq!(speed_now, "25600");
    assert_eq!(said, "\"fast\" is not valid. Enter a number such as 1600.");

    let mut talk = unknown(5);
    talk.act(|v| {
        v.typing(Field::Speed, "+3");
        v.go_on();
    });
    assert_eq!(speed(&talk), "+3");
}

/// Without them nobody knows how far it goes.
#[test]
fn the_ruler_names_both_ends() {
    let mut mouse = demo::known("g502-x-plus").unwrap();
    for (min, max, last) in [
        (100, 25600, 25600),
        (250, 3000, 3000),
        (100, 26000, 26000),
        (800, 800, 800),
        // The mouse would refuse its own end, which is no whole number of steps away.
        (100, 1030, 1000),
    ] {
        let range = DpiRange { min, max, step: 50 };
        mouse.mouse.capabilities.dpi.as_mut().unwrap().values = vec![range];
        let talk = Talk::at_mouse(with_mouse(mouse.clone()));
        let ends = talk.view.speed().unwrap().ends;
        assert_eq!(ends[0].label, min.to_string());
        assert_eq!(ends[1].label, last.to_string());
        let values = &talk.view.mouse().unwrap().mouse.capabilities.dpi;
        let values = &values.as_ref().unwrap().values;
        assert_eq!(ratonera_ui::view::speed::nearest(values, 65535), Some(last));
        assert_eq!(ratonera_ui::view::speed::at(values, 1.), Some(last));
    }
}

#[test]
fn a_pressed_combination_is_not_heard_by_the_window() {
    let mut talk = g502();
    let view = &mut talk.view;
    let back = place(view, "back");
    view.open(back);
    view.press_key();
    assert!(!view.key(28, false, 0), "the Enter that started it");
    for (code, down) in [(29, true), (37, true), (37, false), (29, false)] {
        assert!(view.key(code, down, 0), "{code} {down}");
    }
    assert!(!view.key(37, true, 0), "the next one is for the window");
    assert_eq!(view.buttons()[back].does, "Ctrl + K");
}

#[test]
fn a_key_that_no_button_can_send_is_refused_in_words() {
    let mut talk = g502();
    let view = &mut talk.view;
    view.open(place(view, "back"));
    view.press_key();
    assert!(view.key(99, true, 0));
    assert!(view.said().contains("cannot be assigned"));
    assert!(!view.can_undo());
}

#[test]
fn recordings_are_macros_with_names_of_their_own() {
    let mut talk = g502();
    for (id, name) in [("back", "Recording 1"), ("forward", "Recording 2")] {
        let button = place(&talk.view, id);
        talk.act(|v| {
            v.open(button);
            v.record();
            v.key(30, true, 1000);
            v.key(30, false, 1100);
            v.stop_recording(false);
        });
        assert_eq!(talk.view.buttons()[button].does, name);
    }
    assert_eq!(
        saved(&talk).macros[0].steps,
        [
            MacroStep::KeyDown { key: 30 },
            MacroStep::Delay { ms: 100 },
            MacroStep::KeyUp { key: 30 },
        ]
    );
    // One undo takes back the button and its macro.
    talk.act(View::undo);
    assert_eq!(saved(&talk).macros.len(), 1);

    talk.act(|v| {
        v.record();
        v.stop_recording(false);
    });
    assert!(talk.view.said().contains("No keys recorded"));
}

/// Another window takes the keyboard in the middle: nothing stays held.
#[test]
fn losing_the_keyboard_ends_the_listening() {
    let mut talk = g502();
    let back = place(&talk.view, "back");
    talk.act(|view| {
        view.open(back);
        view.press_key();
        view.key(29, true, 0);
        view.set_keyboard(false);
        assert!(!view.key(30, true, 0));
        view.record();
        view.key(29, true, 0);
        view.set_keyboard(false);
    });
    let steps = &saved(&talk).macros[0].steps;
    assert_eq!(steps.last(), Some(&MacroStep::KeyUp { key: 29 }));
    assert_eq!(*talk.view.panel(), Panel::Assign(back, Default::default()));
}

/// Each state of the link has words, and a fix where there is something to do.
#[test]
fn every_state_of_the_link_has_its_words_and_its_fix() {
    for (link, status, fix) in [
        (Link::Connected, "Simulated", None),
        (Link::Away, "Disconnected", None),
        (
            Link::NoPermission,
            "No permission",
            Some(Fix::GivePermission),
        ),
        (
            Link::AsksFirst,
            "Not enabled",
            Some(Fix::UseWithKeys(FIRST)),
        ),
    ] {
        let mut talk = g502();
        talk.service.host.edit(FIRST, |m| m.link = link);
        talk.settle();
        assert_eq!(talk.view.status(), status);
        assert_eq!(talk.view.battery().is_some(), link == Link::Connected);
        assert_eq!(talk.view.troubles().len(), usize::from(fix.is_some()));
        let Some(fix) = fix else {
            continue;
        };
        talk.service.asked.take();
        talk.act(|v| v.fix(0));
        let asked = talk.service.asked.take();
        assert_eq!(asked, [Request::Repair(Repair::Fix(fix))]);
        assert_eq!(talk.view.status(), "Simulated");
        assert_eq!(talk.view.troubles(), []);
    }
}

#[test]
fn buttons_without_a_file_have_plain_names() {
    let Talk { view, .. } = unknown(7);
    let names: Vec<String> = view.buttons().into_iter().map(|b| b.name).collect();
    let expected = [
        "Left click",
        "Right click",
        "Wheel click",
        "Back",
        "Forward",
        "Button 6",
        "Button 7",
    ];
    assert_eq!(names, expected);
    assert!(view.buttons().iter().all(|b| b.does == b.name));
    assert_eq!(view.buttons()[0].id, ButtonId::Linux(BTN_LEFT));
}

// What the service answers

/// Clicks that are faster than the service: shown at once, sent one after the other, and nothing
/// is claimed before it is saved.
#[test]
fn a_late_service_gets_the_last_state() {
    let mut talk = g502();
    talk.service.is_late.set(true);
    for _ in 0..3 {
        talk.act(|v| v.change_speed(true));
    }
    assert_eq!(speed(&talk), "2400");
    assert_eq!(talk.view.said(), "", "not saved, so not said");
    talk.view.is_late();
    assert!(talk.view.said().starts_with("Waiting"));
    talk.act(View::undo);
    assert_eq!(speed(&talk), "2000");
    talk.service.asked.take();
    talk.service.is_late.set(false);
    talk.settle();
    assert_eq!(speed(&talk), "2000");
    assert_eq!(talk.done(), "Undone");
    assert!(!talk.view.is_waiting());
    let saves = talk.service.asked.take();
    let is_save = |r: &&Request| matches!(r, Request::Save { .. });
    assert_eq!(saves.iter().filter(is_save).count(), 2, "{saves:?}");
    let dpi = own(&talk).dpi.unwrap();
    assert_eq!(dpi.stages[dpi.active], 2000);
}

/// The first change is on its way and taken back meanwhile. News from outside in between must not
/// look like somebody else's change.
#[test]
fn news_during_a_change_do_not_disturb_it() {
    let mut talk = g502();
    talk.service.is_late.set(true);
    talk.act(|v| v.change_speed(true));
    talk.service.is_late.set(false);
    // Saved, but the answer comes after other news.
    let mut news = talk.service.answers();
    news.reverse();
    talk.view.undo();
    for n in news {
        talk.view.hear(n, 0);
    }
    talk.settle();
    assert_eq!(speed(&talk), "1200");
    assert_eq!(talk.done(), "Undone");
    assert_eq!(saved(&talk), Settings::default());
}

/// The window goes back to what the mouse has, and says why.
#[test]
fn a_refused_change_is_not_shown() {
    let mut talk = g502();
    let back = place(&talk.view, "back");
    talk.act(|v| v.change_speed(true));
    // The service has not changed anything, whatever was asked.
    let before = saved(&talk);
    talk.service.is_late.set(true);
    assign(&mut talk, "back", "Copy");
    assert_eq!(talk.view.buttons()[back].does, "Copy");
    let to = talk.service.take_last();
    talk.view.hear(
        News::Answer {
            to,
            result: Err(Error::Refused("The disk is full.".into())),
            now: Some(Ok(talk.service.look())),
        },
        0,
    );
    assert_eq!(talk.view.buttons()[back].does, "Back");
    assert_eq!(talk.view.said(), "Not changed: The disk is full.");
    assert_eq!(saved(&talk), before);
    // What was accepted before can still be taken back.
    assert!(talk.view.can_undo());
    talk.view.redo();
    assert_eq!(
        talk.view.buttons()[back].does,
        "Back",
        "no refused change to do again"
    );
}

/// Somebody else was faster. Theirs stays, and the person is told.
#[test]
fn a_change_from_outside_is_never_overwritten_unseen() {
    let mut talk = g502();
    let back = place(&talk.view, "back");
    let set = |s: &mut Settings| {
        let buttons = &mut s.change("g502-x-plus", &DESKTOP).buttons;
        buttons.insert("back".into(), Action::Disabled);
    };
    // At rest.
    talk.act(|v| v.change_speed(true));
    talk.service.outside(set);
    talk.settle();
    assert_eq!(talk.view.buttons()[back].does, "Disabled");
    assert!(talk.done().contains("outside"), "{}", talk.done());
    assert!(!talk.view.can_undo(), "that would undo what others did");

    // While a change is on its way.
    let mut talk = g502();
    talk.service.is_late.set(true);
    talk.act(|v| v.change_speed(true));
    talk.service.outside(set);
    talk.service.is_late.set(false);
    talk.settle();
    assert_eq!(talk.view.buttons()[back].does, "Disabled");
    assert_eq!(speed(&talk), "1200");
    assert!(talk.view.said().contains("outside"), "{}", talk.view.said());
    talk.act(|v| v.change_speed(true));
    assert_eq!(speed(&talk), "1600", "and it goes on from there");
}

/// The settings that are there when the window opens are no news, but the next ones are.
#[test]
fn the_first_settings_are_no_change_from_outside() {
    let mut talk = Talk::at_mouse(in_our_hands(demo::known("g502-x-plus").unwrap()));
    assert_eq!(talk.done(), "");
    talk.service
        .outside(|s| s.change("g502-x-plus", &DESKTOP).report_rate_hz = Some(1000));
    talk.settle();
    assert!(talk.done().contains("outside"), "{}", talk.done());
}

/// The answer is lost. Whether the change was made or not, the window ends with the truth.
#[test]
fn a_lost_answer_leaves_nothing_untrue() {
    for was_saved in [true, false] {
        let mut talk = g502();
        let failed = || Error::Failed("The service does not answer.".into());
        talk.service.is_late.set(true);
        talk.act(|v| v.change_speed(true));
        if was_saved {
            talk.service.is_late.set(false);
            talk.service.answers();
        } else {
            talk.service.take_last();
        }
        let lost = |to| News::Answer {
            to,
            result: Err(failed()),
            now: Some(Err(failed())),
        };
        let save = talk.service.asked.borrow().last().cloned();
        let save = save.filter(|r| matches!(r, Request::Save { .. }));
        talk.view.hear(lost(save.unwrap()), 0);
        let notice = talk.view.notice().unwrap();
        assert!(notice.details.contains("does not answer"), "{notice:?}");
        assert_eq!(notice.button, "Restart");
        // It answers again.
        talk.service.is_late.set(false);
        talk.view.hear(News::Now(Ok(talk.service.look())), 0);
        talk.settle();
        assert_eq!(talk.view.notice(), None);
        let expected = if was_saved { "1600" } else { "1200" };
        assert_eq!(speed(&talk), expected);
        let says_so = talk.view.said().contains("Not changed");
        assert_eq!(says_so, !was_saved, "{}", talk.done());
    }
}

/// Its button is hidden then, and the page shows nothing of what would happen.
#[test]
fn nothing_is_taken_back_while_the_service_does_not_answer() {
    for redo in [false, true] {
        let mut talk = g502();
        talk.act(|v| v.change_speed(true));
        if redo {
            talk.act(View::undo);
        }
        let before = (saved(&talk), talk.view.announced().to_string());
        let failed = Error::Failed("The service does not answer.".into());
        talk.view.hear(News::Now(Err(failed)), 0);
        talk.act(if redo { View::redo } else { View::undo });
        talk.view.hear(News::Now(Ok(talk.service.look())), 0);
        talk.settle();
        assert_eq!((saved(&talk), talk.done().to_string()), before);
        // The step is still there.
        talk.act(if redo { View::redo } else { View::undo });
        assert_ne!(saved(&talk), before.0);
    }
}

/// A question before it was not answered in time, but the change arrived.
#[test]
fn a_change_that_waited_behind_a_lost_answer_is_our_own() {
    for answers_before in [false, true] {
        let mut talk = g502();
        talk.service.is_late.set(true);
        talk.act(|v| v.change_speed(true));
        let failed = Error::Failed("The service does not answer.".into());
        talk.view.hear(News::Now(Err(failed)), 0);
        if answers_before {
            talk.view.hear(News::Now(Ok(talk.service.look())), 0);
        }
        talk.service.is_late.set(false);
        talk.settle();
        assert_eq!((speed(&talk).as_str(), talk.done()), ("1600", ""));
        assert!(talk.view.can_undo());
        let asked = talk.service.asked.take();
        let is_save = |r: &&Request| matches!(r, Request::Save { .. });
        assert_eq!(asked.iter().filter(is_save).count(), 1);
    }
}

/// Its numbers mean other mice in the next one.
#[test]
fn nothing_is_carried_over_to_another_service() {
    let host = no_mouse();
    let first = host.plug(demo::unknown("Mouse", 5));
    let mut talk = Talk::at_mouse(host);
    talk.service.asked.take();
    // It ends before the change has left the window.
    talk.view.change_speed(true);
    talk.service.host.stop();
    for news in talk.service.answers() {
        talk.view.hear(news, 0);
    }
    talk.service.host.start();
    talk.settle();
    assert_eq!(first, FIRST);
    let asked = talk.service.asked.take();
    let is_change = |r: &Request| matches!(r, Request::Aside(_) | Request::Save { .. });
    assert!(!asked.iter().any(is_change), "{asked:?}");
    assert_eq!(desktop_speeds(&talk), [0]);

    // Back so quickly that nobody has seen it gone.
    let mut talk = unknown(5);
    talk.act(|v| v.change_speed(true));
    assert!(talk.view.can_undo());
    talk.service.host.stop();
    talk.service.host.start();
    talk.settle();
    assert_eq!(talk.view.notice(), None);
    assert!(!talk.view.can_undo());
}

/// The speed of the desktop is in no document, and has the same rules.
#[test]
fn the_speed_of_the_desktop_can_be_changed_elsewhere_too() {
    let mut talk = unknown(5);
    talk.act(|v| v.change_speed(true));
    let person = talk.service.host.connect(Box::new(|_| {}));
    person.set_desktop_speed(FIRST, 5).unwrap();
    talk.settle();
    assert!(!talk.view.can_undo(), "that would undo what others did");
    talk.act(View::undo);
    assert_eq!(desktop_speeds(&talk), [5]);
}

#[test]
fn every_click_on_the_speed_of_the_desktop_counts() {
    let mut talk = unknown(5);
    talk.service.is_late.set(true);
    let shown: Vec<String> = [1, 2, 3]
        .map(|_| {
            talk.act(|v| v.change_speed(true));
            speed(&talk)
        })
        .into();
    talk.service.is_late.set(false);
    talk.settle();
    assert_eq!(desktop_speeds(&talk), [3], "{shown:?}");
    assert_eq!(speed(&talk), shown[2]);
    talk.act(View::undo);
    assert_eq!(speed(&talk), shown[1]);
}

/// A button of the mouse moves the speed too, and the window follows it.
#[test]
fn the_speed_shown_is_the_one_of_the_mouse() {
    let mut talk = g502();
    let mut now = talk.service.look();
    now.state.mice[0].speed.dpi = Some(2400);
    talk.view.hear(News::Now(Ok(now.clone())), 0);
    assert_eq!(speed(&talk), "2400");
    // The button for "Precision mode" is held.
    now.state.mice[0].speed.dpi = Some(400);
    talk.view.hear(News::Now(Ok(now.clone())), 0);
    assert_eq!(speed(&talk), "400");
    // An arrow key goes on from the mouse and not from what is saved.
    now.state.mice[0].speed.dpi = Some(1600);
    talk.view.hear(News::Now(Ok(now)), 0);
    talk.view.change_speed(false);
    let [Request::Save { settings, .. }] = &talk.view.take_requests()[..] else {
        panic!("nothing is sent");
    };
    let dpi = settings.mouse_profile("g502-x-plus", &DESKTOP).dpi.unwrap();
    assert_eq!(dpi.stages[dpi.active], 1200);
}

#[test]
fn a_click_that_only_moves_the_mouse_back_is_sent_too() {
    let mut talk = g502();
    talk.act(|v| v.use_dpi_step(2));
    assert_eq!(speed(&talk), "1600");
    let mut now = talk.service.look();
    now.state.mice[0].speed.dpi = Some(1200);
    talk.view.hear(News::Now(Ok(now)), 0);
    talk.service.asked.take();
    talk.act(|v| v.use_dpi_step(2));
    let asked = talk.service.asked.take();
    assert_eq!(asked, [Request::UseSavedDpi(FIRST)]);
    assert_eq!(speed(&talk), "1600");
}

/// Its DPI buttons have moved the other one too, and that is where the person wants it.
#[test]
fn a_click_that_moves_one_mouse_back_leaves_the_others() {
    let host = with_mouse(demo::known("g502-x-plus").unwrap());
    let second = host.plug(demo::known("g502-x-plus").unwrap());
    let mut talk = Talk::at_mouse(host);
    talk.act(|v| v.use_dpi_step(1));
    for mouse in [FIRST, second] {
        for down in [true, false] {
            talk.service.host.button(mouse, &"dpi_up".into(), down);
        }
    }
    talk.settle();
    let dpi = |talk: &Talk| {
        talk.view
            .mice()
            .iter()
            .map(|m| m.speed.dpi)
            .collect::<Vec<_>>()
    };
    assert_eq!(dpi(&talk), [Some(1600), Some(1600)]);
    let before = saved(&talk);
    talk.act(|v| v.use_dpi_step(1));
    assert_eq!(dpi(&talk), [Some(1200), Some(1600)]);
    assert_eq!(saved(&talk), before);
    assert!(
        talk.done().starts_with("DPI set to 1200"),
        "{}",
        talk.done()
    );
}

/// The same, but the service refuses it: that is not a success only because nothing differs.
#[test]
fn a_refused_change_without_a_difference_is_told_too() {
    let mut talk = g502();
    talk.act(|v| v.use_dpi_step(2));
    let mut now = talk.service.look();
    now.state.mice[0].speed.dpi = Some(1200);
    talk.view.hear(News::Now(Ok(now)), 0);
    talk.service.is_late.set(true);
    talk.act(|v| v.use_dpi_step(2));
    let to = talk.service.take_last();
    let result = Err(Error::Refused("The mouse says no.".into()));
    let now = Some(Ok(talk.service.look()));
    talk.view.hear(News::Answer { to, result, now }, 0);
    assert_eq!(talk.view.said(), "Not changed: The mouse says no.");
}

#[test]
fn a_mouse_that_is_away_can_be_set_and_gets_it_later() {
    let mut talk = g502();
    talk.service.host.edit(FIRST, |m| m.link = Link::Away);
    talk.settle();
    assert!(talk.done().ends_with(": Disconnected"), "{}", talk.done());
    assign(&mut talk, "back", "Copy");
    let said = talk.done();
    assert!(
        said.contains("Copy") && said.contains("once connected"),
        "{said}"
    );
    assert!(assigned(&talk, "back").is_some());
    talk.service.host.edit(FIRST, |m| m.link = Link::Connected);
    talk.settle();
    assert_eq!(talk.done(), "Logitech G502 X PLUS: Connected");
}

// First start and service

/// Installed means active: nobody has to say so first. A mouse is only looked at until something is
/// changed for it.
#[test]
fn the_first_opening_ever_turns_on_starting_with_the_system() {
    let host = FakeHost::new();
    host.plug(demo::known("g502-x-plus").unwrap());
    let mut talk = Talk::new(host.clone());
    assert_eq!(
        (talk.view.notice(), talk.view.place()),
        (None, Place::Mouse)
    );
    assert_eq!(talk.view.starts_with_system(), Some(true));
    assert_eq!(talk.service.look().state.starts_with_system, Some(true));
    let said = "Ratonera starts when the computer turns on. You can change that in Settings.";
    assert_eq!(talk.view.said(), said);
    assert!(!talk.view.can_undo(), "nobody has clicked anything");
    assert_eq!(talk.service.config(FIRST), None);

    // Switched off once, it stays off, also in the next window.
    talk.act(View::switch_start);
    assert_eq!(talk.view.starts_with_system(), Some(false));
    let again = Talk::new(host);
    assert_eq!(again.view.starts_with_system(), Some(false));
    assert_eq!(again.view.said(), "");
}

/// Nobody asked for the first try, so its end is not told. What the person asks for after it is.
#[test]
fn only_the_first_try_to_start_with_the_system_fails_in_silence() {
    let failed = || Error::Failed("The disk is full.".into());
    let first = Request::Aside(Thing::StartWithSystem(true));
    let answer = |talk: &mut Talk, to: &Request| {
        let to = to.clone();
        let now = Some(Ok(talk.service.look()));
        let result = Err(failed());
        talk.view.hear(News::Answer { to, result, now }, 0);
    };
    for is_lost in [false, true] {
        let mut talk = Talk {
            view: View::default(),
            service: Service::new(FakeHost::new()),
        };
        talk.view.hear(News::Now(Ok(talk.service.look())), 0);
        assert!(talk.view.take_requests().contains(&first));
        if is_lost {
            talk.view.hear(News::Now(Err(Error::NotRunning)), 0);
            let now = News::Now(Ok(talk.service.look()));
            talk.view.hear(now, 0);
        } else {
            answer(&mut talk, &first);
        }
        assert!(!talk.view.said().contains("disk"));
        assert!(!talk.view.take_requests().contains(&first), "only once");
        talk.view.switch_start();
        assert!(talk.view.take_requests().contains(&first));
        answer(&mut talk, &first);
        assert!(talk.view.said().contains("disk"), "{}", talk.view.said());
    }
}

/// The first change takes the mouse, and taking it back hands it back.
#[test]
fn a_mouse_is_only_looked_at_until_something_is_changed() {
    let mut talk = g502();
    assert_eq!(talk.service.look().state.mice[0].in_use, None);
    assign(&mut talk, "back", "Copy");
    assert!(talk.service.look().state.mice[0].in_use.is_some());
    talk.act(View::undo);
    assert_eq!(talk.service.config(FIRST), None);
    assert_eq!(talk.service.look().state.mice[0].in_use, None);
}

/// Its steps and its speed are its own, and its buttons are seen working there.
#[test]
fn what_an_untouched_mouse_does_shows_on_the_ruler() {
    let mut talk = g502();
    let now = |talk: &Talk| {
        let steps = talk.view.speed().unwrap().steps;
        steps.iter().position(|s| s.is_now)
    };
    assert_eq!((now(&talk), &*speed(&talk)), (Some(1), "1200"));
    press(&mut talk, "dpi_up");
    assert_eq!((now(&talk), &*speed(&talk)), (Some(2), "1600"));
    assert_eq!(talk.service.config(FIRST), None);
}

/// It takes a moment after it was plugged in.
#[test]
fn a_mouse_that_still_answers_has_nothing_to_change_yet() {
    let ready = demo::known("g502-x-plus").unwrap();
    let mut mouse = ready.clone();
    mouse.mouse.capabilities.buttons = None;
    let mut talk = Talk::at_mouse(with_mouse(mouse));
    let notice = talk.view.notice().unwrap();
    assert_eq!(notice.title, "Connecting...");
    assert_eq!(notice.button, "", "nothing to do but to wait");
    let back = place(&talk.view, "back");
    let why = talk.view.fixed(back).unwrap();
    assert_eq!(why, "Disconnected");
    talk.service.host.edit(FIRST, |m| m.mouse = ready.mouse);
    talk.settle();
    assert_eq!(talk.view.notice(), None);
    assert_eq!(talk.view.fixed(back), None);
}

/// After the service has started, the desktop tells it the speeds of the pointers a moment later.
#[test]
fn a_speed_that_becomes_known_is_no_change_from_outside() {
    let mut mouse = demo::unknown("Mouse", 5);
    let known = mouse.speed.desktop.take();
    assert!(known.is_some());
    let mut talk = Talk::at_mouse(with_mouse(mouse));
    talk.view.open(3);
    choose(&mut talk.view, "Copy");
    // It arrives while the change is on its way.
    talk.service.host.edit(FIRST, |m| m.speed.desktop = known);
    talk.settle();
    let said = talk.done().to_owned();
    assert!(said.contains(" set to "), "{said}");
    talk.service.host.edit(FIRST, |m| m.speed.desktop = None);
    talk.settle();
    assert!(talk.done() == said && talk.view.speed().is_none());
    talk.service.host.edit(FIRST, |m| m.speed.desktop = known);
    talk.settle();
    assert_eq!(talk.done(), said);
    talk.act(View::undo);
    assert_eq!(saved(&talk), Settings::default());
    assert_eq!(speed(&talk), "0");
}

/// A click must not change the speed of the desktop instead.
#[test]
fn a_mouse_that_has_not_told_its_dpi_yet_has_no_ruler() {
    let ready = demo::known("g502-x-plus").unwrap();
    let mut mouse = ready.clone();
    (mouse.own_dpi, mouse.speed.dpi) = (None, None);
    mouse.speed.desktop = Some(0);
    let mut talk = Talk::at_mouse(with_mouse(mouse));
    assert!(talk.view.speed().is_none());
    talk.act(|v| v.change_speed(true));
    let state = talk.service.look().state;
    assert_eq!(state.mice[0].speed.desktop, Some(0));
    talk.service.host.edit(FIRST, |m| {
        (m.own_dpi, m.speed.dpi) = (ready.own_dpi, ready.speed.dpi);
    });
    talk.settle();
    assert_eq!(speed(&talk), "1200");
}

#[test]
fn starting_with_the_system_is_a_switch_in_the_settings() {
    let mut talk = g502();
    let starts = |talk: &Talk| talk.service.look().state.starts_with_system;
    talk.act(View::switch_start);
    assert_eq!(starts(&talk), Some(false));
    talk.act(View::switch_start);
    assert_eq!(starts(&talk), Some(true));
    assert_eq!(talk.done(), "Ratonera starts when the computer turns on");
}

/// After the installation nothing runs yet, and opening the window is all that a person does.
#[test]
fn opening_the_window_starts_the_service_once() {
    let host = with_mouse(demo::known("g502-x-plus").unwrap());
    host.stop();
    let mut talk = Talk::at_mouse(host);
    assert_eq!((talk.view.notice(), speed(&talk)), (None, "1200".into()));
    assert!(!talk.done().contains("service"), "{}", talk.done());
    // Somebody ends it while the window is open, and may want that.
    talk.service.host.stop();
    talk.settle();
    assert_eq!(talk.view.notice().unwrap().button, "Start");
}

#[test]
fn a_service_that_cannot_be_started_at_the_beginning_is_explained() {
    let host = FakeHost::new();
    host.stop();
    let mut talk = Talk {
        view: View::default(),
        service: Service::new(host),
    };
    let why = Error::Failed("no such file".into());
    *talk.service.broken.borrow_mut() = Some(why);
    talk.settle();
    let notice = talk.view.notice().unwrap();
    assert_eq!(notice.title, "Ratonera could not start");
    assert_eq!(notice.button, "Try again");
    let start = Request::Repair(Repair::StartService);
    let asked = talk.service.asked.take();
    assert_eq!(asked.iter().filter(|r| **r == start).count(), 1);
}

/// dbus-broker uses the name `ServiceUnknown` for whatever keeps a service from starting, so only its
/// words tell whether there is one. Both texts are from version 37.
#[test]
fn a_service_that_is_there_and_fails_is_not_called_missing() {
    let notice = |why: &str| {
        let host = FakeHost::new();
        host.stop();
        let mut talk = Talk {
            view: View::default(),
            service: Service::new(host),
        };
        let why = format!("org.freedesktop.DBus.Error.ServiceUnknown: {why}");
        *talk.service.broken.borrow_mut() = Some(Error::Failed(why));
        talk.settle();
        talk.view.notice().unwrap()
    };
    let fails = notice("Could not activate remote peer 'io.github.ratonera': unit failed");
    assert_eq!(fails.text, "");
    assert!(fails.has_logs);
    assert!(fails.details.contains("unit failed"), "{fails:?}");
    let missing = notice("The name is not activatable");
    assert!(
        missing.text.contains("install Ratonera again"),
        "{missing:?}"
    );
    assert!(missing.text.contains("Log out"), "{missing:?}");
    assert!(!missing.has_logs, "it has none");
}

/// The one card for the service: a word, what it means, and one button.
#[test]
fn the_service_has_one_button_in_the_settings() {
    let mut talk = g502();
    let status = |talk: &Talk| {
        let status = talk.view.status_of_service();
        (status.word, status.button, status.is_fault)
    };
    talk.act(View::show_settings);
    assert_eq!(status(&talk), ("Running", "Stop", false));
    // Before it has answered for the first time there is nothing to click.
    let mut starting = View::default();
    starting.show_settings();
    assert_eq!(starting.status_of_service().button, "");
    starting.act_on_service();
    let stop = Request::Repair(Repair::StopService);
    assert!(!starting.take_requests().contains(&stop));

    // Paused in a terminal.
    let terminal = talk.service.host.connect(Box::new(|_| {}));
    terminal.pause().unwrap();
    talk.settle();
    assert_eq!(status(&talk), ("Paused", "Resume", false));
    talk.act(View::act_on_service);
    assert_eq!(status(&talk), ("Running", "Stop", false));

    // A change that is not saved yet comes first, and nothing else happens until it has ended.
    talk.service.is_late.set(true);
    talk.act(View::switch_on_screen);
    talk.act(View::act_on_service);
    assert_eq!(status(&talk), ("Running", "One moment...", false));
    talk.act(View::act_on_service);
    assert!(!talk.service.asked.borrow().contains(&stop));
    talk.service.is_late.set(false);
    talk.settle();
    assert_eq!(status(&talk), ("Stopped", "Start", false));
    let asked = talk.service.asked.take();
    assert_eq!(asked.iter().filter(|r| **r == stop).count(), 1);
    assert!(talk.service.host.is_stopped());
    assert_eq!(talk.done(), "Ratonera is stopped");

    // It stays like this whatever else is clicked.
    talk.act(View::go_back);
    talk.act(View::look_again);
    talk.act(View::show_profiles);
    talk.act(View::show_settings);
    assert!(talk.service.host.is_stopped());

    // It does not start: the reason, and another try.
    let why = Error::Failed("no such file".into());
    *talk.service.broken.borrow_mut() = Some(why);
    talk.act(View::act_on_service);
    let now = talk.view.status_of_service();
    assert!(now.is_fault && now.why.contains("no such file"), "{now:?}");
    assert_eq!((now.word, now.button), ("Not working", "Restart"));
    *talk.service.broken.borrow_mut() = None;
    talk.act(View::act_on_service);
    assert_eq!(status(&talk), ("Running", "Stop", false));
}

/// It hangs, and does not end either.
#[test]
fn a_service_that_does_not_end_is_not_called_stopped() {
    let mut talk = g502();
    talk.act(View::show_settings);
    talk.service.is_late.set(true);
    talk.act(View::act_on_service);
    let failed = || Error::Failed("The service does not end.".into());
    talk.view.hear(
        News::Answer {
            to: Request::Repair(Repair::StopService),
            result: Err(failed()),
            now: Some(Err(Error::Failed("The service does not answer.".into()))),
        },
        0,
    );
    let status = talk.view.status_of_service();
    assert_eq!((status.word, status.button), ("Not working", "Restart"));
    assert!(status.is_fault && !status.why.is_empty(), "{status:?}");
}

#[test]
fn a_service_that_stops_is_started_with_one_click() {
    let mut talk = g502();
    talk.act(|v| v.change_speed(true));
    talk.service.host.stop();
    talk.settle();
    let notice = talk.view.notice().unwrap();
    assert_eq!(notice.button, "Start");
    assert!(!talk.view.can_undo());
    assert_eq!(talk.view.said(), "", "nothing old beside it");

    // It cannot: the reason, and another try.
    let why = Error::Failed("no such file".into());
    *talk.service.broken.borrow_mut() = Some(why);
    talk.act(View::act);
    let notice = talk.view.notice().unwrap();
    assert_eq!(notice.title, "Ratonera could not start");
    assert!(notice.details.starts_with("no such file"), "{notice:?}");
    assert!(notice.has_logs);
    assert_eq!(notice.button, "Try again");
    *talk.service.broken.borrow_mut() = None;
    talk.act(View::act);
    assert_eq!(talk.view.notice(), None);
    assert_eq!(speed(&talk), "1600", "the settings are still there");
}

/// What the window has without the service works without it, and the rest is not shown as if there
/// was nothing.
#[test]
fn the_settings_open_without_a_service() {
    let mut talk = g502();
    talk.service.host.stop();
    talk.settle();
    assert!(!talk.view.is_running());
    talk.act(View::show_settings);
    assert_eq!(
        (talk.view.place(), talk.view.notice()),
        (Place::Settings, None)
    );
    // What is wrong and its button are on the page itself, and nowhere twice.
    assert_eq!(talk.view.troubles(), []);
    let status = talk.view.status_of_service();
    assert_eq!((status.word, status.button), ("Stopped", "Start"));
    talk.act(View::go_back);
    assert_eq!(talk.view.notice().unwrap().button, "Start");

    talk.act(View::show_settings);
    talk.act(View::act_on_service);
    assert!(talk.view.is_running() && talk.view.troubles().is_empty());
    assert_eq!(
        (talk.view.place(), talk.view.notice()),
        (Place::Settings, None)
    );

    // It ends while they are open.
    talk.service.host.stop();
    talk.settle();
    assert_eq!(talk.view.status_of_service().word, "Stopped");
}

/// Nobody knows whether it still reached the disk.
#[test]
fn a_change_on_its_way_when_the_service_dies_is_not_lost_silently() {
    let mut talk = g502();
    talk.service.is_late.set(true);
    talk.act(|v| v.change_speed(true));
    talk.service.host.stop();
    talk.service.is_late.set(false);
    talk.settle();
    assert!(talk.view.notice().is_some());
    let said = talk.view.said();
    assert_eq!(said, "Your last change may not have been saved.");
}

/// Two clicks are one start, and the button says that something happens.
#[test]
fn a_repair_is_asked_for_once() {
    let mut talk = g502();
    talk.service.host.stop();
    talk.settle();
    talk.service.asked.take();
    talk.service.is_late.set(true);
    talk.act(View::act);
    assert_eq!(talk.view.notice().unwrap().button, "One moment...");
    talk.act(View::act);
    talk.service.is_late.set(false);
    talk.settle();
    let start = Request::Repair(Repair::StartService);
    let asked = talk.service.asked.take();
    assert_eq!(asked.iter().filter(|r| **r == start).count(), 1);
}

#[test]
fn another_version_is_replaced_with_one_click() {
    let mut talk = g502();
    let other = || News::Now(Err(Error::OtherVersion("0.0.9".into())));
    talk.view.hear(other(), 0);
    let notice = talk.view.notice().unwrap();
    assert_eq!(notice.title, "Ratonera was updated");
    assert!(notice.details.contains("0.0.9"));
    assert_eq!(notice.button, "Restart");
    // Nothing old is shown as if it were true now, and no switch that cannot work.
    assert_eq!(talk.view.status(), "");
    assert_eq!(talk.view.battery(), None);
    assert_eq!(talk.view.starts_with_system(), None);
    talk.act(View::act);
    assert_eq!(talk.view.notice(), None);
    // It did not help: then it is the window that is old.
    talk.view.hear(other(), 0);
    let notice = talk.view.notice().unwrap();
    assert!(notice.text.contains("Close this window"), "{}", notice.text);
}

#[test]
fn a_password_that_is_not_given_is_explained_where_there_is_room() {
    let mut talk = g502();
    talk.service
        .host
        .edit(FIRST, |m| m.link = Link::NoPermission);
    talk.settle();
    let why = "This does the same in a terminal:";
    talk.service.refuse_permission(why, "sudo something");
    talk.act(|v| v.fix(0));
    let trouble = talk.view.troubles().swap_remove(0);
    assert_eq!((&*trouble.advice, &*trouble.button), (why, "Allow"));
    assert_eq!(trouble.command, "sudo something");
    *talk.service.permission.borrow_mut() = Ok(());
    talk.act(|v| v.fix(0));
    assert_eq!(talk.view.troubles(), []);
    assert_eq!(talk.done(), "Permission granted");
}

/// On the first page too, and gone as soon as the reason is.
#[test]
fn another_program_that_changes_the_mouse_is_seen_without_asking() {
    let mut talk = g502();
    assert_eq!(talk.view.troubles(), []);
    talk.service.host.edit(FIRST, |m| {
        m.troubles.push(Trouble {
            found: "Solaar is also running".into(),
            advice: "Both apps change the same settings and may undo each other.".into(),
            fix: None,
        });
    });
    talk.settle();
    // From elsewhere only that there is something.
    talk.act(View::show_settings);
    assert_eq!(talk.view.cards()[0].about, "Needs attention");
    talk.act(|v| v.open_card(0));
    let [found] = &talk.view.troubles()[..] else {
        panic!("one thing");
    };
    assert_eq!(
        (&*found.found, &*found.button),
        ("Solaar is also running", "")
    );
    assert!(found.is_fault);
    talk.service.host.edit(FIRST, |m| m.troubles.clear());
    talk.settle();
    assert_eq!(talk.view.troubles(), []);
}

/// What helps against a dead button is in reach without a problem that we know of.
#[test]
fn refresh_also_connects_the_mouse_on_the_page_again() {
    let mut talk = g502();
    let asked = |talk: &Talk| -> Vec<Request> {
        let asked = talk.service.asked.take();
        let is_repair = |r: &Request| matches!(r, Request::Repair(_));
        asked.into_iter().filter(is_repair).collect()
    };
    asked(&talk);
    let fix = |fix| Request::Repair(Repair::Fix(fix));
    talk.act(View::look_again);
    assert_eq!(
        asked(&talk),
        [fix(Fix::LookAgain), fix(Fix::Reconnect(FIRST))]
    );
    // Nothing is new, so nothing covers the title.
    assert_eq!((talk.view.said(), talk.done()), ("", "Nothing new"));
    // One that works and is not in sight is left alone.
    talk.act(View::show_settings);
    talk.act(View::look_again);
    assert_eq!(asked(&talk), [fix(Fix::LookAgain)]);
}

#[test]
fn a_button_that_cannot_be_changed_says_why() {
    let mut mouse = demo::known("g502-x-plus").unwrap();
    let buttons = mouse.mouse.capabilities.buttons.as_mut().unwrap();
    buttons.remappable.retain(|b| *b != "dpi_up".into());
    let why = "another app has them.".into();
    let about = Topic::Buttons;
    mouse.unavailable = vec![Unavailable { about, why }];
    let talk = Talk::at_mouse(with_mouse(mouse));
    let dpi_up = place(&talk.view, "dpi_up");
    let why = talk.view.fixed(dpi_up).unwrap();
    assert_eq!(why, "Another app has them.");
    assert_eq!(talk.view.fixed(place(&talk.view, "back")), None);
}

/// One history for all of them, because the settings are one document.
#[test]
fn each_of_two_mice_has_its_own_settings_and_one_undo() {
    let host = no_mouse();
    host.plug(demo::known("g502-x-plus").unwrap());
    let second = host.plug(demo::unknown("Mouse", 5));
    let mut talk = Talk::new(host);
    let names: Vec<String> = talk.view.cards().into_iter().map(|c| c.name).collect();
    assert_eq!(names, ["G502 X PLUS", "Mouse"]);
    talk.act(|v| v.open_card(0));
    assert_eq!(talk.view.title(), "Logitech G502 X PLUS");
    talk.act(|v| v.change_speed(true));
    assign(&mut talk, "back", "Copy");
    talk.act(|v| v.open_card(1));
    assert_eq!(
        (talk.view.title(), talk.view.buttons().len()),
        ("Mouse".into(), 5)
    );
    assert!(talk.view.buttons().iter().all(|b| !b.changed));
    assign(&mut talk, "linux:275", "Paste");
    // It is unplugged. Its page goes with it, and the other mouse is there.
    talk.service.host.unplug(second);
    talk.settle();
    assert_eq!(talk.view.title(), "Logitech G502 X PLUS");
    assert_eq!(talk.done(), "Mouse: Disconnected");
    assert_eq!(saved(&talk).mice.len(), 2);
    talk.act(View::undo);
    assert_eq!(saved(&talk).mice.len(), 1);
    talk.act(View::undo);
    talk.act(|v| v.open_card(0));
    assert_eq!(talk.done(), "Undone");
    assert_eq!(speed(&talk), "1600");
    talk.act(View::undo);
    assert_eq!(saved(&talk), Settings::default());
}

/// Written by hand: `linux:5` is no button of any mouse.
#[test]
fn a_button_that_no_mouse_has_is_named_too() {
    let mut talk = g502();
    talk.act(|v| {
        v.turn_to(Tab::Macros);
        v.record_macro(false);
        v.key(30, true, 0);
        v.key(30, false, 50);
        v.stop_recording(false);
    });
    let id = saved(&talk).macros[0].id.clone();
    talk.service.outside(|s| {
        let buttons = &mut s.change("usb-aaaa-0001", &DESKTOP).buttons;
        buttons.insert(ButtonId::Linux(5), Action::Macro { id });
    });
    talk.settle();
    assert_eq!(
        talk.view.plays_it(),
        "Assigned to Another button of another mouse"
    );
}

/// The next one comes before the service has refused the first.
#[test]
fn no_time_is_too_long_to_type() {
    for (step, longest) in [(0, u32::MAX), (1, u32::MAX - 100)] {
        let mut talk = g502();
        talk.act(|v| {
            v.turn_to(Tab::Macros);
            v.record_macro(false);
            for (key, down, at) in [
                (30, true, 0),
                (30, false, 50),
                (31, true, 100),
                (31, false, 150),
            ] {
                v.key(key, down, at);
            }
            v.stop_recording(false);
        });
        let before = saved(&talk);
        talk.act(|v| {
            v.choose_step(step);
            v.type_number(Number::Held, "4294967290");
            v.type_number(Number::Held, "4000000000");
            assert_eq!(v.number(Number::Held), Some(4_000_000_000));
            v.type_number(Number::Held, "4294967290");
            v.nudge(Number::Held, true);
            assert_eq!(v.number(Number::Held), Some(longest));
        });
        assert_eq!(saved(&talk), before);
        let said = talk.view.said();
        assert!(said.starts_with("Not changed:"), "{said}");
    }
}

/// Neither the chosen key of a macro nor one that waits for its button.
#[test]
fn what_was_begun_ends_with_its_page() {
    let mut talk = g502();
    talk.act(|v| {
        v.turn_to(Tab::Macros);
        v.record_macro(false);
        v.key(30, true, 0);
        v.key(30, false, 50);
        v.stop_recording(false);
        v.choose_step(0);
    });
    assert!(talk.view.chosen_step().is_some());
    talk.act(|v| v.turn_to(Tab::Buttons));
    talk.act(|v| v.turn_to(Tab::Macros));
    assert_eq!(talk.view.chosen_step(), None);

    talk.act(View::put_on_button);
    assert!(talk.view.is_placing());
    talk.service.host.stop();
    talk.settle();
    assert!(!talk.view.is_placing());
}

#[test]
fn two_of_the_same_model_have_a_number() {
    let host = no_mouse();
    host.plug(demo::unknown("Mouse", 5));
    host.plug(demo::unknown("Mouse", 5));
    let mut talk = Talk::new(host);
    let names: Vec<String> = talk.view.cards().into_iter().map(|c| c.name).collect();
    assert_eq!(names, ["Mouse (1)", "Mouse (2)"]);
    talk.act(|v| v.open_card(1));
    assert_eq!(talk.view.title(), "Mouse (2)");
}

fn put_back(view: &mut View) {
    // It asks once.
    view.ask(Question::ResetMouse, 0);
    assert_eq!(view.asks(), Some((Question::ResetMouse, 0)));
    view.reset_mouse();
}

/// Of every mouse that is connected, as the service has them.
fn desktop_speeds(talk: &Talk) -> Vec<i8> {
    let mice = talk.service.look().state.mice;
    mice.iter().map(|m| m.speed.desktop.unwrap()).collect()
}

/// As on GNOME: one for all mice, so it changes and goes back with either of two models.
#[test]
fn one_speed_for_all_mice() {
    let host = no_mouse();
    host.plug(demo::unknown("Mouse", 5));
    host.plug(demo::unknown("Another mouse", 3));
    host.plug(demo::known("g502-x-plus").unwrap());
    let second = MouseKey(2);
    for mouse in [FIRST, second] {
        host.edit(mouse, |m| m.speed.is_for_all = true);
    }
    let own = desktop_speeds_of(&host);
    let mut talk = Talk::at_mouse(host);
    assert!(talk.view.is_speed_for_all() && !talk.view.resets_speed_of_all());
    talk.act(|v| v.change_speed(true));
    let faster = desktop_speeds_of(&talk.service.host);
    assert!(faster[0] != own[0] && faster[0] == faster[1], "{faster:?}");
    assert_eq!(faster[2], own[2], "it has a DPI");
    talk.act(|v| v.open_card(1));
    assert!(talk.view.resets_speed_of_all());
    talk.act(put_back);
    assert_eq!(desktop_speeds_of(&talk.service.host), own);
    talk.act(View::undo);
    assert_eq!(desktop_speeds_of(&talk.service.host), faster);
    // The DPI is that of one mouse.
    talk.act(|v| v.open_card(2));
    assert!(!talk.view.is_speed_for_all());
    // The others may be gone when all is to be as it was.
    talk.service.host.unplug(FIRST);
    talk.service.host.unplug(second);
    talk.settle();
    assert!(talk.view.can_put_all_back() && talk.view.puts_speed_of_all_back());
    talk.act(View::put_all_back);
    assert!(!talk.view.can_put_all_back());
}

fn desktop_speeds_of(host: &FakeHost) -> Vec<Option<i8>> {
    let mice = host.connect(Box::new(|_| {})).state().unwrap().mice;
    mice.iter().map(|m| m.speed.desktop).collect()
}

/// They share their settings, and putting one back puts the speed of both back.
#[test]
fn undo_brings_back_the_speed_of_both_of_the_same_model() {
    let host = no_mouse();
    host.plug(demo::unknown("Mouse", 5));
    host.plug(demo::unknown("Mouse", 5));
    let mut talk = Talk::at_mouse(host);
    for _ in 0..3 {
        talk.act(|v| v.change_speed(true));
    }
    talk.act(|v| v.open_card(1));
    talk.act(|v| v.change_speed(false));
    talk.act(put_back);
    assert_eq!(desktop_speeds(&talk), [0, 0]);
    talk.act(View::undo);
    assert_eq!(desktop_speeds(&talk), [3, -1]);
    assert_eq!(talk.done(), "Undone");
    talk.act(View::redo);
    assert_eq!(desktop_speeds(&talk), [0, 0]);
}

/// Unplugs it and plugs it in again as the desktop has it then. The service gives it a new number.
fn replug(talk: &mut Talk) {
    let mouse = talk.service.look().state.mice.remove(0);
    talk.service.host.unplug(mouse.key);
    talk.settle();
    talk.service.host.plug(mouse);
    talk.settle();
}

#[test]
fn undo_knows_a_mouse_that_was_plugged_in_again() {
    let mut talk = unknown(5);
    talk.act(|v| v.change_speed(true));
    talk.act(|v| v.change_speed(true));
    replug(&mut talk);
    for left in [1, 0] {
        talk.act(View::undo);
        assert_eq!(desktop_speeds(&talk), [left]);
        assert!(talk.done().starts_with("Undone"), "{}", talk.done());
    }
    assert!(!talk.view.can_undo());

    let mut talk = unknown(5);
    assign(&mut talk, "linux:275", "Copy");
    talk.act(|v| v.change_speed(true));
    let before = saved(&talk);
    talk.act(put_back);
    replug(&mut talk);
    talk.act(View::undo);
    assert_eq!((desktop_speeds(&talk), saved(&talk)), (vec![1], before));
}

/// Then nobody knows whose speed it was, so it is not offered.
#[test]
fn undo_does_not_guess_between_two_that_were_plugged_in_again() {
    let host = no_mouse();
    let mice = [1, 2].map(|_| host.plug(demo::unknown("Mouse", 5)));
    let mut talk = Talk::at_mouse(host);
    talk.act(|v| v.change_speed(true));
    let changed = talk.service.look().state.mice.remove(0);
    for mouse in mice {
        talk.service.host.unplug(mouse);
        talk.settle();
    }
    talk.service.host.plug(changed);
    talk.settle();
    assert!(!talk.view.can_undo());
}

/// What one wants to know at a glance is beside every page.
#[test]
fn a_card_has_name_battery_and_whatever_is_not_as_usual() {
    let host = no_mouse();
    host.plug(demo::known("g502-x-plus").unwrap());
    host.plug_touchpad(ratonera_ipc::fake::kde_touchpad());
    host.edit(FIRST, |m| m.simulated = false);
    let mut talk = Talk::new(host);
    let cards = talk.view.cards();
    let [mouse, touchpad] = &cards[..] else {
        panic!("two cards");
    };
    assert_eq!((&*mouse.name, &*mouse.about), ("G502 X PLUS", "Logitech"));
    assert_eq!(mouse.battery.as_ref().unwrap().text, "47% battery");
    assert!(mouse.is_now && !touchpad.is_now);
    assert_eq!(
        (&*touchpad.name, &*touchpad.about),
        ("Touchpad", "Built-in")
    );
    talk.service.host.edit(FIRST, |m| m.link = Link::Away);
    talk.settle();
    let mouse = &talk.view.cards()[0];
    assert_eq!(mouse.about, "Disconnected");
    assert_eq!(mouse.battery, None, "an old reading is not a new one");
}

// Pressing a button of the real mouse

fn press(talk: &mut Talk, button: &str) {
    for down in [true, false] {
        talk.service.host.button(FIRST, &button.into(), down);
        talk.settle();
    }
}

/// It does its work, in the window as anywhere else, and lights up while it is held.
#[test]
fn a_button_that_is_pressed_lights_up_and_does_its_work() {
    let mut talk = Talk::at_mouse(in_our_hands(demo::known("g502-x-plus").unwrap()));
    talk.act(|v| v.set_keyboard(true));
    let held = |talk: &Talk| -> Vec<String> {
        let held = talk.view.buttons().into_iter().filter(|b| b.is_held);
        held.map(|b| b.id.to_string()).collect()
    };
    talk.service.host.button(FIRST, &"back".into(), true);
    talk.settle();
    assert_eq!(held(&talk), ["back"]);
    assert_eq!(*talk.view.panel(), Panel::Closed, "nothing is selected");
    talk.service.host.button(FIRST, &"back".into(), false);
    talk.settle();
    assert_eq!(held(&talk), [""; 0]);
    assert_eq!(talk.service.host.presses().len(), 2);

    // Not when the window is behind another one, or shows another page.
    for leave in [|v: &mut View| v.set_keyboard(false), View::show_settings] {
        talk.act(|v| v.set_keyboard(true));
        talk.act(|v| v.open_card(0));
        talk.act(leave);
        let asked = talk.service.asked.take();
        assert_eq!(asked.last(), Some(&Request::Watch(None)));
    }
}

/// Another window listens already: this one records only keys, and does not ask in a loop.
#[test]
fn two_windows_do_not_fight_for_the_buttons() {
    let mut talk = Talk::at_mouse(in_our_hands(demo::known("g502-x-plus").unwrap()));
    let other = talk.service.host.connect(Box::new(|_| {}));
    other.listen(FIRST).unwrap();
    talk.act(|v| v.open(3));
    talk.act(View::record);
    assert!(!talk.view.records_buttons());
    talk.act(|v| v.key(30, true, 0));
    let asked = talk.service.asked.take();
    let listen = Request::Listen(FIRST, true);
    assert_eq!(asked.iter().filter(|r| **r == listen).count(), 1);
}

#[test]
fn a_recording_hears_the_buttons_of_the_mouse_too() {
    // Nobody can hold back the buttons of one that is only looked at.
    let mut talk = g502();
    let back = place(&talk.view, "back");
    talk.act(|v| {
        v.open(back);
        v.record();
    });
    assert!(!talk.view.records_buttons());

    let mut talk = Talk::at_mouse(in_our_hands(demo::known("g502-x-plus").unwrap()));
    talk.act(|v| {
        v.open(back);
        v.record();
    });
    assert!(talk.view.records_buttons());
    press(&mut talk, "forward");
    // It has no key: it is not recorded and does not end the recording either.
    press(&mut talk, "dpi_up");
    talk.act(|v| v.stop_recording(false));
    let steps = &saved(&talk).macros[0].steps;
    assert_eq!(
        steps[..],
        [
            MacroStep::KeyDown { key: 276 },
            MacroStep::KeyUp { key: 276 }
        ]
    );
}

// Profiles

fn profiles(talk: &Talk) -> Vec<String> {
    talk.view.profiles().into_iter().map(|p| p.name).collect()
}

/// The list as the page shows it.
fn names(lines: Vec<ratonera_ui::view::Line>) -> Vec<String> {
    lines.into_iter().map(|l| l.name).collect()
}

fn play(talk: &mut Talk, key: &str, name: &str) {
    talk.service.host.in_front(key, name);
    talk.settle();
}

/// A profile for the program at this place of the list, whose panel stays open.
fn add(talk: &mut Talk, program: usize) {
    talk.act(View::show_profiles);
    talk.act(View::new_profile);
    talk.act(|v| v.add_program(program));
}

fn remove_profile(talk: &mut Talk, i: usize) {
    talk.act(View::show_profiles);
    talk.act(|v| v.remove_profile(i));
}

/// The profile in use has nothing of its own.
fn follows(talk: &Talk) -> bool {
    let profiles = talk.view.profiles();
    profiles.iter().find(|p| p.is_now).unwrap().follows
}

fn apps(talk: &Talk, i: usize) -> Vec<String> {
    talk.view.profiles().remove(i).apps
}

fn back(talk: &mut Talk) -> String {
    talk.act(|v| v.open_card(0));
    let back = place(&talk.view, "back");
    talk.view.buttons()[back].does.clone()
}

#[test]
fn the_game_just_played_is_first_and_gets_its_own_profile() {
    let mut talk = g502();
    assign(&mut talk, "back", "Copy");
    play(&mut talk, "deep.exe", "Deep Rock");
    talk.act(View::show_profiles);
    talk.act(View::new_profile);
    let programs = talk.view.programs();
    assert_eq!(
        (&*programs[0].name, &*programs[0].hint),
        ("Deep Rock", "Last used")
    );
    assert_eq!(names(programs), ["Deep Rock", "Factorio", "Hollow Knight"]);
    talk.act(|v| v.add_program(0));
    assert_eq!(profiles(&talk), ["Desktop", "Deep Rock"]);
    assert_eq!(talk.view.profile_name(), "Deep Rock");
    assert!(talk.view.profiles()[1].is_now);
    talk.act(View::close);
    talk.act(View::new_profile);
    assert_eq!(names(talk.view.programs()), ["Factorio", "Hollow Knight"]);

    // The same as in "Desktop" until something is changed for this mouse here.
    assert_eq!(back(&mut talk), "Copy");
    assert!(follows(&talk));
    assign(&mut talk, "forward", "Undo");
    assert_eq!(talk.done(), "Forward set to Undo in Deep Rock");
    assert!(!follows(&talk));
    play(&mut talk, "browser", "Browser");
    assert_eq!(talk.view.profile_name(), "Desktop");
    assert!(follows(&talk), "it is that one");
    assert_eq!(assigned(&talk, "forward"), None);
    assign(&mut talk, "back", "Paste");
    play(&mut talk, "deep.exe", "Deep Rock");
    assert_eq!(back(&mut talk), "Copy", "it has a copy of its own now");

    // And back to following, with one click that can be taken back.
    talk.act(|v| v.reset_profile(1));
    assert_eq!((back(&mut talk), follows(&talk)), ("Paste".into(), true));
    talk.act(View::undo);
    assert_eq!((back(&mut talk), follows(&talk)), ("Copy".into(), false));
}

/// A profile is for all of them, and each keeps what is its own.
#[test]
fn a_change_in_a_game_is_for_one_mouse() {
    let host = no_mouse();
    host.plug(demo::known("g502-x-plus").unwrap());
    let second = host.plug(demo::unknown("Mouse", 5));
    let mut talk = Talk::new(host);
    play(&mut talk, "deep.exe", "Deep Rock");
    add(&mut talk, 0);
    talk.act(|v| v.open_card(1));
    assign(&mut talk, "linux:275", "Undo");
    talk.act(|v| v.open_card(0));
    assert_eq!(talk.view.profile_name(), "Deep Rock");
    assert!(!follows(&talk), "the other one has something of its own");
    assert_eq!(talk.service.config(FIRST), None);
    assert!(talk.service.config(second).is_some());
}

#[test]
fn a_profile_chosen_by_hand_lasts_until_a_program_with_another_one() {
    let mut talk = g502();
    talk.act(View::show_profiles);
    talk.act(View::new_profile);
    talk.act(|v| v.find("holl"));
    assert_eq!(names(talk.view.programs()), ["Hollow Knight"]);
    talk.act(|v| v.add_program(0));
    assert_eq!(talk.view.profile_name(), "Desktop", "it is not in front");
    talk.act(|v| v.activate_profile(1));
    assert_eq!(talk.view.profile_name(), "Hollow Knight");
    assert_eq!(talk.done(), "Hollow Knight activated");
    assert_eq!(talk.view.is_automatic(), Some(true), "the switch stays");
    play(&mut talk, "browser", "Browser");
    assert_eq!(talk.view.profile_name(), "Hollow Knight");
    // The program with that profile takes over, and when it has gone, so has the choice.
    let app = talk.service.saved().profiles[1].apps[0].clone();
    play(&mut talk, &app, "Hollow Knight");
    play(&mut talk, "browser", "Browser");
    assert_eq!(talk.view.profile_name(), "Desktop");
    assert_eq!(talk.view.is_automatic(), Some(true));

    // Without its profile the game is offered again.
    remove_profile(&mut talk, 1);
    assert_eq!(profiles(&talk), ["Desktop"]);
    talk.act(View::new_profile);
    assert!(names(talk.view.programs()).contains(&"Hollow Knight".into()));
    remove_profile(&mut talk, 0);
    assert_eq!(profiles(&talk), ["Desktop"], "the usual one stays");
    talk.act(View::undo);
    assert_eq!(profiles(&talk), ["Desktop", "Hollow Knight"]);
}

/// A game with a launcher, or two games that are played alike.
#[test]
fn a_profile_can_have_several_programs_and_another_name() {
    use ratonera_ui::view::Field;
    let mut talk = g502();
    add(&mut talk, 0);
    assert_eq!(apps(&talk, 1), ["Factorio"]);
    talk.act(|v| v.add_app(1));
    talk.act(|v| v.add_program(0));
    assert_eq!(talk.done(), "Hollow Knight added to Factorio");
    assert_eq!(apps(&talk, 1), ["Factorio", "Hollow Knight"]);
    talk.act(|v| {
        v.typing(Field::ProfileName(1), "Games");
        v.go_on();
    });
    play(&mut talk, "steam_app_367520", "Hollow Knight");
    assert_eq!(talk.view.profile_name(), "Games");
    talk.act(|v| v.remove_app(1, 1));
    assert_eq!(talk.view.profile_name(), "Desktop");
    assert_eq!(apps(&talk, 1), ["Factorio"]);
}

/// The toast stays a sentence, however long a name is.
#[test]
fn long_names_are_short_in_sentences() {
    let mut talk = g502();
    let name = "Donaudampfschifffahrtsgesellschaft: Das Spiel";
    play(&mut talk, "long", name);
    add(&mut talk, 0);
    assert_eq!(talk.view.profile_name(), name);
    assert_eq!(talk.done(), "Profile Donaudampfschifffahrt... added");
}

/// A button that goes to a profile would otherwise point at nothing, and the service refuses that.
#[test]
fn removing_a_profile_removes_the_buttons_that_go_there() {
    let mut talk = g502();
    add(&mut talk, 0);
    talk.act(|v| v.open_card(0));
    assign(&mut talk, "back", "Profile Factorio");
    assert!(assigned(&talk, "back").is_some());
    remove_profile(&mut talk, 1);
    assert_eq!(profiles(&talk), ["Desktop"]);
    assert_eq!(assigned(&talk, "back"), None);
}

/// Both parts of the removal come back together, and each step before it on its own.
#[test]
fn removing_the_profile_that_was_chosen_by_hand_is_one_step() {
    let mut talk = g502();
    add(&mut talk, 1);
    talk.act(View::show_settings);
    talk.act(View::switch_start);
    talk.act(|v| v.activate_profile(1));
    let in_use = |talk: &Talk| {
        let profile = talk.service.look().state.profile;
        (profile.id, profile.why == Why::ByHand)
    };
    let (chosen, usual) = (in_use(&talk), (DESKTOP, false));
    assert!(chosen.1);
    remove_profile(&mut talk, 1);
    assert_eq!(in_use(&talk), usual);
    talk.act(View::undo);
    assert_eq!(
        (in_use(&talk), saved(&talk).profiles.len()),
        (chosen.clone(), 2)
    );
    // Choosing it was no change of the settings.
    let starts = |talk: &Talk| talk.service.look().state.starts_with_system;
    let before = starts(&talk);
    talk.act(View::undo);
    assert_eq!((in_use(&talk), saved(&talk).profiles.len()), (chosen, 2));
    assert_ne!(starts(&talk), before);
}

#[test]
fn a_search_without_a_result_says_what_to_do() {
    let mut talk = g502();
    add(&mut talk, 0);
    talk.act(View::close);
    talk.act(View::new_profile);
    talk.view.find("factorio");
    assert_eq!(talk.view.no_programs(), "Factorio has a profile already");
    talk.view.find("no such game");
    let words = talk.view.no_programs();
    assert!(words.contains("Start the app once"), "{words}");
}

#[test]
fn a_desktop_that_does_not_tell_the_program_in_front_says_so() {
    let mut talk = g502();
    let why = "This desktop does not say which app is in front.";
    let host = talk.service.host.clone();
    host.edit_general(|s| s.no_automatic_profiles = Some(why.into()));
    talk.settle();
    assert_eq!(talk.view.is_automatic(), None, "nothing to change to yet");
    add(&mut talk, 0);
    assert_eq!(talk.view.only_by_hand(), why);
    assert_eq!(talk.view.is_automatic(), Some(false));
    talk.act(View::switch_automatic);
    assert_eq!(talk.view.is_automatic(), Some(false), "it cannot");
    talk.act(|v| v.activate_profile(1));
    assert_eq!(talk.view.profile_name(), "Factorio");
    talk.act(|v| v.activate_profile(0));
    assert_eq!(talk.view.profile_name(), "Desktop");
}

/// The person can also switch it off.
#[test]
fn changing_with_the_game_can_be_switched_off() {
    let mut talk = g502();
    assert_eq!(talk.view.is_automatic(), None, "there is only one");
    add(&mut talk, 0);
    talk.act(View::switch_automatic);
    assert_eq!(talk.view.is_automatic(), Some(false));
    play(&mut talk, "steam_app_427520", "Factorio");
    assert_eq!(talk.view.profile_name(), "Desktop");
    talk.act(View::undo);
    assert_eq!(talk.view.profile_name(), "Factorio");
}

#[test]
fn a_mouse_that_nobody_could_ask_shows_only_what_to_do() {
    let mut mouse = demo::unknown("Keys and mouse", 5);
    mouse.mouse.capabilities.buttons = None;
    mouse.link = Link::AsksFirst;
    let mut talk = Talk::new(with_mouse(mouse));
    let notice = talk.view.notice().unwrap();
    assert_eq!(notice.title, "Use this mouse with Ratonera?");
    assert_eq!(
        notice.text,
        "It also has keys. What you type is never stored."
    );
    assert_eq!(notice.button, "Enable");
    // The page says it, so nothing above it does.
    assert_eq!(talk.view.troubles(), []);
    talk.act(View::act);
    assert_eq!(talk.view.status(), "Connecting...");
}

#[test]
fn without_a_mouse_there_is_one_button() {
    let mut talk = Talk::new(no_mouse());
    assert_eq!(talk.view.cards(), []);
    let notice = talk.view.notice().unwrap();
    assert_eq!(notice.button, "Refresh");
    // One plain word for a state, and no advice beside it.
    assert_eq!((&*notice.title, &*notice.text), ("No mouse connected", ""));
    assert_eq!(profiles(&talk), ["Desktop"], "they are there all the same");
    talk.act(View::look_again);
    assert_eq!((talk.view.said(), talk.done()), ("", "Nothing new"));
    talk.service.host.plug(demo::unknown("Mouse", 5));
    talk.settle();
    assert_eq!(talk.view.place(), Place::Mouse);
    assert_eq!(talk.view.cards().len(), 1);
}

/// Which one is in use is no change of the settings: Ctrl+Z leaves it alone, and nothing is told.
#[test]
fn choosing_a_profile_is_no_change() {
    let mut talk = g502();
    add(&mut talk, 0);
    let before = saved(&talk);
    talk.act(|v| v.activate_profile(1));
    assert_eq!(talk.done(), "Factorio activated");
    assert_eq!(saved(&talk), before);
    talk.act(View::undo);
    assert_eq!(profiles(&talk), ["Desktop"], "the change before it");
    assert!(!talk.view.can_undo());
    talk.act(View::redo);
    assert_eq!(profiles(&talk), ["Desktop", "Factorio"]);
}

/// Choosing the active one again would only turn off that they switch by themselves.
#[test]
fn the_active_profile_cannot_be_chosen_again() {
    let mut talk = g502();
    add(&mut talk, 0);
    let words = talk.done().to_string();
    talk.service.asked.take();
    talk.act(View::open_profiles);
    talk.act(|v| v.activate_profile(0));
    assert_eq!(talk.view.is_automatic(), Some(true));
    assert_eq!(
        (talk.done(), talk.view.has_profile_menu()),
        (&*words, false)
    );
    let sent = talk.service.asked.take();
    assert!(
        !{ sent.iter() }.any(|r| matches!(r, Request::Aside(_))),
        "{sent:?}"
    );
    // And with one there is nothing to choose, so the button leads to their page.
    remove_profile(&mut talk, 1);
    talk.act(|v| v.open_card(0));
    talk.act(View::open_profiles);
    assert!(!talk.view.has_profile_menu());
    assert_eq!(talk.view.place(), Place::Profiles);
    talk.act(View::go_back);
    assert_eq!(talk.view.place(), Place::Mouse);
}

/// The menu goes when there is nothing left to choose from, whoever has done it.
#[test]
fn the_menu_of_profiles_does_not_outlive_them() {
    let mut talk = g502();
    add(&mut talk, 0);
    talk.act(|v| v.open_card(0));
    talk.act(View::open_profiles);
    assert!(talk.view.has_profile_menu());
    talk.service.outside(|s| s.profiles.truncate(1));
    talk.settle();
    talk.settle();
    assert!(!talk.view.has_profile_menu());
    // Nor the service.
    add(&mut talk, 0);
    talk.act(View::open_profiles);
    talk.service.host.stop();
    talk.settle();
    assert!(!talk.view.has_profile_menu());
    talk.act(View::open_profiles);
    assert!(!talk.view.has_profile_menu());
}

/// What each of them is for, in its line.
#[test]
fn a_profile_says_when_it_is_used() {
    let mut talk = g502();
    add(&mut talk, 0);
    let first = &talk.view.profiles()[0];
    assert!(first.is_first && first.apps.is_empty());
    assert_eq!(apps(&talk, 1), ["Factorio"]);
    talk.act(|v| v.add_app(1));
    talk.act(|v| v.add_program(0));
    assert_eq!(apps(&talk, 1), ["Factorio", "Hollow Knight"]);
    talk.act(|v| v.remove_app(1, 0));
    talk.act(|v| v.remove_app(1, 0));
    assert_eq!(apps(&talk, 1), [""; 0]);
}

/// A click anywhere else means no, and so does Esc.
#[test]
fn what_cannot_be_brought_back_is_asked_once() {
    let mut talk = g502();
    add(&mut talk, 0);
    let ask = |v: &mut View| {
        v.go_on();
        v.ask(Question::RemoveProfile, 1);
    };
    talk.act(ask);
    assert_eq!(talk.view.asks(), Some((Question::RemoveProfile, 1)));
    talk.act(View::go_back);
    assert_eq!(talk.view.asks(), None);
    assert_eq!(talk.view.place(), Place::Profiles, "Esc is one step");
    talk.act(ask);
    talk.act(View::go_on);
    assert_eq!(talk.view.asks(), None);
    talk.act(|v| v.ask(Question::RemoveProfile, 0));
    assert_eq!(talk.view.asks(), None, "the usual one stays");
    // One that has nothing of its own has nothing to reset.
    talk.act(|v| v.ask(Question::ResetProfile, 1));
    assert_eq!(talk.view.asks(), None);
    // Nor is it asked where the thing is not in sight, or is gone.
    for question in [Question::DeleteMacro, Question::ResetAllMice] {
        talk.act(|v| v.ask(question, 0));
        assert_eq!(talk.view.asks(), None);
    }
    talk.act(ask);
    talk.service.outside(|s| s.profiles.truncate(1));
    talk.settle();
    assert_eq!(talk.view.asks(), None);
    assert_eq!(profiles(&talk), ["Desktop"]);
}

/// Added, chosen, taken back and done again before the service has answered once.
#[test]
fn a_profile_is_chosen_only_after_it_is_saved() {
    let mut talk = g502();
    talk.act(View::show_profiles);
    talk.act(View::new_profile);
    talk.service.is_late.set(true);
    talk.act(View::switch_start);
    talk.act(|v| v.add_program(0));
    talk.act(|v| v.activate_profile(1));
    talk.service.is_late.set(false);
    talk.settle();
    assert_eq!(talk.view.profile_name(), "Factorio", "{}", talk.done());
    for _ in 0..2 {
        talk.view.undo();
    }
    talk.settle();
    assert_eq!(talk.view.profile_name(), "Desktop");
    assert_eq!(saved(&talk), Settings::default());
    assert_eq!(talk.view.starts_with_system(), Some(true));
}

#[test]
fn undo_takes_back_starting_with_the_system() {
    let mut talk = g502();
    let starts = |talk: &Talk| talk.service.look().state.starts_with_system;
    talk.act(|v| v.change_speed(true));
    talk.act(View::switch_start);
    assert_eq!(starts(&talk), Some(false));
    talk.act(View::undo);
    assert_eq!((starts(&talk), &*speed(&talk)), (Some(true), "1600"));
    talk.act(View::redo);
    assert_eq!(starts(&talk), Some(false));
}

/// Then the service only knows what the mouse does by itself, which is not what is set here.
#[test]
fn the_speed_of_a_mouse_that_is_not_in_our_hands_is_not_shown() {
    let mut talk = g502();
    talk.act(|v| v.change_speed(true));
    let mut now = talk.service.look();
    for link in [Link::Away, Link::Connected] {
        let mouse = &mut now.state.mice[0];
        (mouse.link, mouse.in_use, mouse.speed.dpi) = (link, None, Some(1200));
        talk.view.hear(News::Now(Ok(now.clone())), 0);
        assert_eq!(speed(&talk), "1600", "{link:?}");
    }
    talk.view.change_speed(true);
    assert_eq!(speed(&talk), "2000");
}

#[test]
fn waiting_for_the_password_is_not_waiting_for_the_service() {
    let mut talk = g502();
    talk.service
        .host
        .edit(FIRST, |m| m.link = Link::NoPermission);
    talk.settle();
    talk.service.is_late.set(true);
    talk.act(|v| v.fix(0));
    talk.view.is_late();
    assert_eq!(talk.view.said(), "Waiting for your password...");
}

/// While the next key counts, nothing else is asked of the person: the panel says it, and nothing
/// lies beside it.
#[test]
fn listening_says_what_it_waits_for() {
    let mut talk = g502();
    assert_eq!(talk.view.said(), "", "nothing to say yet");
    let back = place(&talk.view, "back");
    talk.view.open(back);
    talk.view.press_key();
    let listens = |talk: &Talk| match talk.view.panel() {
        Panel::Assign(_, Mode::PressKey(_)) => "a key",
        Panel::Assign(_, Mode::Record(_)) => "a macro",
        _ => "",
    };
    assert_eq!((listens(&talk), talk.done()), ("a key", ""));
    talk.view.key(99, true, 0);
    assert!(talk.view.said().contains("cannot be assigned"));
    talk.view.stop_listening();
    talk.view.record();
    assert_eq!((listens(&talk), talk.done()), ("a macro", ""));
    talk.view.stop_listening();
    assert_eq!((listens(&talk), talk.done()), ("", ""));
}

/// However it ends: nobody may believe that their keys are still recorded.
#[test]
fn every_way_out_of_a_recording_ends_it() {
    let ways: [fn(&mut View); 5] = [
        View::close,
        View::go_back,
        |v| v.turn_to(Tab::Macros),
        |v| v.turn_to(Tab::Lights),
        |v| v.open(place(v, "middle")),
    ];
    let listens = |talk: &Talk| match talk.view.panel() {
        Panel::Assign(_, mode) | Panel::Macro(_, mode) => {
            matches!(mode, Mode::PressKey(_) | Mode::Record(_))
        }
        _ => false,
    };
    for (i, end) in ways.iter().enumerate() {
        for listen in [View::press_key, View::record] {
            let mut talk = g502();
            talk.act(|v| v.open(place(v, "back")));
            talk.act(listen);
            assert!(listens(&talk));
            talk.act(end);
            assert!(!listens(&talk), "{i}");
            assert_eq!(talk.view.said(), "", "{i}");
        }
    }
    for end in ways[..2].iter().chain([&ways[3]]) {
        let mut talk = g502();
        talk.act(|v| v.turn_to(Tab::Macros));
        talk.act(|v| v.record_macro(false));
        assert!(listens(&talk));
        talk.act(end);
        assert_eq!((talk.done(), talk.view.panel()), ("", &Panel::Closed));
    }
}

/// There is no switch, but the line that does the same.
fn by_hand(state: &mut State) {
    state.starts_with_system = None;
    state.start_by_hand = Some(ByHand {
        why: "This desktop does not tell when it starts.".into(),
        lines: vec![Line {
            desktop: "Sway".into(),
            line: "exec ratonerad".into(),
        }],
    });
}

/// The switch was there until this moment.
#[test]
fn a_refused_switch_is_never_shown_as_done() {
    let mut talk = g502();
    let host = talk.service.host.clone();
    talk.act(|v| {
        host.edit_general(by_hand);
        v.switch_start();
    });
    let why = "This desktop does not tell when it starts.";
    assert_eq!(talk.view.said(), why);
    assert_eq!(talk.view.starts_with_system(), None);
    assert!(!talk.view.can_undo(), "nothing has changed");
    // What helps instead is in the same place.
    assert_eq!(talk.view.start_by_hand().unwrap().lines.len(), 1);
}

#[test]
fn the_first_opening_asks_for_nothing_that_this_desktop_refuses() {
    let host = FakeHost::new();
    host.plug(demo::unknown("Mouse", 5));
    host.edit_general(by_hand);
    let talk = Talk::new(host);
    assert_eq!((talk.view.starts_with_system(), talk.done()), (None, ""));
    let asked = talk.service.asked.take();
    let is_aside = |r: &Request| matches!(r, Request::Aside(..));
    assert!(!asked.iter().any(is_aside), "{asked:?}");
    assert!(talk.view.start_by_hand().is_some());
}

#[test]
fn a_warning_that_nothing_can_solve_can_be_closed() {
    let mut talk = g502();
    talk.service.host.edit_general(|s| {
        s.troubles.push(Trouble {
            found: "game could not be started: there is no such app.".into(),
            advice: "".into(),
            fix: Some(Fix::Close),
        });
    });
    talk.settle();
    assert_eq!(talk.view.troubles()[0].button, "OK");
    talk.act(|v| v.fix(0));
    assert_eq!(talk.view.troubles(), []);
    assert_eq!(talk.service.look().state.troubles, []);
}

/// Without a click it is started only while the window opens.
#[test]
fn a_service_that_the_person_stops_stays_stopped() {
    let mut talk = g502();
    talk.service.asked.take();
    talk.service.host.stop();
    talk.settle();
    let start = Request::Repair(Repair::StartService);
    assert!(!talk.service.asked.take().contains(&start));
    assert_eq!(talk.view.notice().unwrap().button, "Start");
}

/// Meta or Alt+Tab, for example, can bring another window to the front.
#[test]
fn a_key_that_the_desktop_takes_is_explained() {
    let mut talk = g502();
    let back = place(&talk.view, "back");
    let lost = "Stopped: the window lost focus";
    talk.act(|v| {
        v.open(back);
        v.press_key();
        v.key(29, true, 0);
        v.set_keyboard(false);
    });
    assert_eq!(talk.view.said(), lost);
    talk.act(|v| {
        v.record();
        v.set_keyboard(false);
    });
    assert_eq!(talk.view.said(), lost);
    talk.act(|v| {
        v.record();
        v.key(30, true, 0);
        v.set_keyboard(false);
    });
    let said = "Recording stopped: the window lost focus";
    assert_eq!(talk.view.said(), said);
}

#[test]
fn an_old_window_offers_nothing_that_cannot_help() {
    let mut talk = g502();
    let other = || News::Now(Err(Error::OtherVersion("0.0.9".into())));
    talk.view.hear(other(), 0);
    talk.act(View::act);
    talk.view.hear(other(), 0);
    let notice = talk.view.notice().unwrap();
    assert!(notice.text.contains("Close this window"), "{}", notice.text);
    assert_eq!(notice.button, "");
    talk.service.asked.take();
    talk.act(View::act);
    assert_eq!(talk.service.asked.take(), []);
}

/// The window has only started the service when it opened, which is no restart.
#[test]
fn a_service_that_was_started_can_still_be_restarted() {
    let host = with_mouse(demo::known("g502-x-plus").unwrap());
    host.stop();
    let mut talk = Talk::new(host);
    let other = News::Now(Err(Error::OtherVersion("0.0.9".into())));
    talk.view.hear(other, 0);
    let notice = talk.view.notice().unwrap();
    assert!(notice.text.starts_with("Restart Ratonera"), "{notice:?}");
    assert_eq!(notice.button, "Restart");
}

#[test]
fn a_fixed_button_gives_only_reasons_about_buttons() {
    let mut mouse = demo::known("g502-x-plus").unwrap();
    let buttons = mouse.mouse.capabilities.buttons.as_mut().unwrap();
    buttons.remappable.retain(|b| *b != "dpi_up".into());
    // Whatever the words are.
    let reason = |about, why: &str| Unavailable {
        about,
        why: why.into(),
    };
    let speed = "its DPI buttons are the only way";
    mouse.unavailable = vec![reason(Topic::Speed, speed)];
    let mut talk = Talk::at_mouse(with_mouse(mouse));
    let dpi_up = place(&talk.view, "dpi_up");
    let why = talk.view.fixed(dpi_up).unwrap();
    assert!(why.contains("Not available on this mouse"), "{why}");
    let why = "this mouse cannot be changed temporarily";
    let about_buttons = reason(Topic::Buttons, why);
    talk.service
        .host
        .edit(FIRST, |m| m.unavailable.push(about_buttons));
    talk.settle();
    let whole = "This mouse cannot be changed temporarily.";
    assert_eq!(talk.view.fixed(dpi_up).unwrap(), whole);
}

/// Also for a mouse whose speed belongs to the desktop, and when the service has not heard of the
/// change before it yet.
#[test]
fn putting_a_mouse_back_restores_everything_and_says_so() {
    for in_a_hurry in [false, true] {
        for mouse in [g502, || unknown(5)] {
            let mut talk = mouse();
            assert!(!talk.view.can_reset_mouse());
            let speed = |talk: &Talk| talk.service.look().state.mice[0].speed;
            let first = speed(&talk);
            let first = (first.dpi, first.desktop);
            let now = |talk: &Talk| (speed(talk).dpi, speed(talk).desktop);
            let back = if talk.view.buttons().len() == 5 {
                "linux:275"
            } else {
                "back"
            };
            // Not where nothing is known of a change yet: a menu shows what the service has said.
            assign(&mut talk, back, "Copy");
            if in_a_hurry {
                talk.act(|v| {
                    v.change_speed(true);
                    put_back(v);
                });
            } else {
                talk.act(|v| v.change_speed(true));
                assert_ne!(now(&talk), first);
                talk.act(put_back);
            }
            assert_eq!(talk.done(), format!("{} reset", talk.view.title()));
            assert_eq!((now(&talk), talk.service.config(FIRST)), (first, None));
            talk.act(View::undo);
            assert_eq!(talk.done(), "Undone");
            assert_ne!(now(&talk), first);
            assert!(assigned(&talk, back).is_some());
        }
    }
}

/// A change is seen where it was made, so nothing is told, whichever it is and also when it is taken
/// back. A screen reader hears it, as soon as it is so.
#[test]
fn a_change_says_nothing() {
    let mut talk = g502();
    talk.act(|v| v.change_speed(true));
    assert_eq!(talk.done(), "DPI set to 1600");
    talk.act(View::undo);
    assert_eq!(talk.done(), "Undone");
    talk.act(View::redo);
    assert_eq!(talk.done(), "Redone");
    talk.act(View::switch_start);
    assert_eq!(
        talk.done(),
        "Ratonera no longer starts when the computer turns on"
    );
    // The next change is on its way: nobody claims it yet, and the old words would be wrong.
    talk.service.is_late.set(true);
    talk.act(|v| v.change_speed(true));
    assert_eq!(talk.done(), "");
    talk.service.is_late.set(false);
    talk.settle();
    assert_eq!(talk.done(), "DPI set to 2000");
    // Nothing is left to take back, and that is no error.
    for _ in 0..9 {
        talk.act(View::undo);
        assert_eq!(talk.view.said(), "");
    }
    assert!(!talk.view.can_undo());
}

/// What has to be told is there for a few seconds, and then nothing wakes up for it.
#[test]
fn what_is_said_goes_by_itself() {
    let mut talk = g502();
    talk.act(|v| {
        v.typing(ratonera_ui::view::Field::Speed, "1212");
        v.go_on();
    });
    let said = talk.view.said().to_string();
    assert!(!said.is_empty());
    let mut seconds = 0;
    while !talk.view.said().is_empty() {
        assert_eq!(talk.view.said(), said);
        assert!(talk.view.is_counting());
        talk.act(View::second_passed);
        seconds += 1;
    }
    assert!((4..12).contains(&seconds), "{seconds}");
    assert!(!talk.view.is_counting(), "nothing wakes up for it");
}

/// The service has not answered yet, and what is taken back must not be given back afterwards.
#[test]
fn undo_is_faster_than_putting_a_mouse_back() {
    let mut talk = unknown(5);
    assign(&mut talk, "linux:275", "Copy");
    for _ in 0..3 {
        talk.act(|v| v.change_speed(true));
    }
    let before = saved(&talk);
    talk.service.is_late.set(true);
    talk.act(put_back);
    talk.act(View::undo);
    talk.service.is_late.set(false);
    talk.settle();
    assert_eq!((saved(&talk), desktop_speeds(&talk)), (before, vec![3]));
    assert_eq!(talk.done(), "Undone");
}

/// Out of every profile, also for those that are not connected. Profiles stay.
#[test]
fn putting_every_mouse_back_can_be_taken_back() {
    let host = no_mouse();
    host.plug(demo::known("g502-x-plus").unwrap());
    let second = host.plug(demo::unknown("Mouse", 5));
    let mut talk = Talk::new(host);
    assert!(!talk.view.can_put_all_back());
    add(&mut talk, 0);
    talk.act(|v| v.open_card(0));
    assign(&mut talk, "back", "Copy");
    talk.act(|v| v.open_card(1));
    assign(&mut talk, "linux:275", "Copy");
    talk.act(|v| v.change_speed(true));
    talk.service.host.unplug(second);
    talk.settle();
    let before = saved(&talk);
    talk.act(View::put_all_back);
    assert_eq!(talk.done(), "All mice reset");
    let after = saved(&talk);
    assert_eq!((after.mice.len(), after.profiles.len()), (0, 2));
    let asked = talk.service.asked.take();
    assert_eq!(asked.last(), Some(&Request::GiveBack(None)));
    talk.act(View::undo);
    assert_eq!(saved(&talk), before);
}

#[test]
fn a_pause_is_seen_on_every_page_and_ends_with_one_click() {
    let mut talk = g502();
    assign(&mut talk, "back", "Copy");
    let before = saved(&talk);
    // As `ratonera pause` in a terminal.
    let terminal = talk.service.host.connect(Box::new(|_| {}));
    terminal.pause().unwrap();
    talk.settle();
    let status = |talk: &Talk| {
        let status = talk.view.status_of_service();
        (status.word, status.button)
    };
    assert_eq!(status(&talk), ("Paused", "Resume"));
    talk.act(View::show_settings);
    assert_eq!(talk.view.troubles(), [], "the page itself says it");
    for go in [View::show_profiles, |v: &mut View| v.open_card(0)] {
        talk.act(go);
        let found = &talk.view.troubles()[0];
        assert_eq!(
            (&*found.found, &*found.button),
            ("Ratonera is paused", "Resume")
        );
        assert!(!found.is_fault, "the person wanted it");
    }
    // What is changed meanwhile is kept.
    assign(&mut talk, "forward", "Paste");
    talk.act(|v| v.fix(0));
    assert_eq!(status(&talk), ("Running", "Stop"));
    assert_eq!(talk.view.troubles(), []);
    assert_ne!(saved(&talk), before);
    assert!(assigned(&talk, "forward").is_some());
}

/// Esc goes one step back, and never leaves the window.
#[test]
fn going_back_is_one_step_at_a_time() {
    let mut talk = g502();
    talk.act(|v| v.choose_set(1));
    assert!(talk.view.is_placing());
    talk.act(View::go_back);
    assert!(!talk.view.is_placing() && !talk.view.is_second());
    // The menu goes first, then the panel.
    talk.act(View::show_profiles);
    talk.act(View::new_profile);
    talk.act(|v| v.add_program(0));
    talk.act(|v| v.open_card(0));
    talk.view.open(3);
    talk.view.open_profiles();
    for left in [
        (true, Place::Mouse),
        (false, Place::Mouse),
        (false, Place::Mouse),
    ] {
        talk.act(View::go_back);
        let has_panel = *talk.view.panel() != Panel::Closed;
        assert!(!talk.view.has_profile_menu());
        assert_eq!((has_panel, talk.view.place()), left);
    }
    // From the settings back to where one was.
    talk.act(View::show_settings);
    talk.act(View::go_back);
    assert_eq!(talk.view.place(), Place::Mouse);
}

/// A mouse that has never answered: nothing can be changed, so nothing is promised, and it says
/// what helps.
#[test]
fn a_mouse_that_is_off_from_the_beginning() {
    let open = |scene: &str| {
        let scene = crate::scenes::ALL.iter().find(|s| s.name == scene);
        scene.unwrap().open([900, 600], 1.0)
    };
    for (scene, status) in [
        ("asleep-first", "Disconnected"),
        ("no-answer-yet", "Connecting..."),
    ] {
        let desk = open(scene);
        assert_eq!(desk.page().get_status(), status);
        // One plain word, and no button that would not help.
        let notice = desk.view().notice().unwrap();
        assert_eq!(
            (&*notice.title, &*notice.text, &*notice.button),
            (status, "", "")
        );
        // It does not stay like that for ever.
        for _ in 0..15 {
            i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_secs(1));
        }
        assert_eq!(desk.page().get_status(), "Disconnected");
        assert_eq!(desk.page().get_notice_title(), "Disconnected");
    }
    // It has answered, and waiting would not help.
    let desk = open("buttons-silenced");
    assert_eq!(desk.page().get_status(), "Disconnected");
    let silenced = desk.view().notice().unwrap();
    assert_eq!(silenced.button, "Reconnect");
    desk.page().invoke_act();
    desk.settle();
    let asked = desk.service.asked.borrow();
    let reconnect = Request::Repair(Repair::Fix(Fix::Reconnect(FIRST)));
    assert!(asked.contains(&reconnect), "{asked:?}");
}

/// The switch is still off, and whoever uses it then hears that it does not work.
#[test]
fn starting_with_the_system_is_never_claimed_when_it_failed() {
    let host = FakeHost::new();
    host.plug(demo::known("g502-x-plus").unwrap());
    let mut talk = Talk {
        view: View::default(),
        service: Service::new(host),
    };
    let refuse = |talk: &mut Talk| {
        for request in talk.view.take_requests() {
            let result = match request {
                Request::Aside(_) => Err(Error::Failed("The system says no.".into())),
                _ => Ok(()),
            };
            let news = match request {
                Request::Look => News::Now(Ok(talk.service.look())),
                to => News::Answer {
                    to,
                    result,
                    now: Some(Ok(talk.service.look())),
                },
            };
            talk.view.hear(news, 0);
        }
    };
    for _ in 0..3 {
        refuse(&mut talk);
    }
    assert!(talk.service.look().state.is_new);
    assert_eq!(talk.view.starts_with_system(), Some(false));
    assert_eq!(talk.view.said(), "", "nobody has asked");
    talk.view.switch_start();
    refuse(&mut talk);
    assert_eq!(talk.view.starts_with_system(), Some(false));
    assert_eq!(talk.view.said(), "The system says no.");
}

/// A pause leaves what the desktop does: a touchpad, and the speed of a mouse without DPI.
#[test]
fn a_paused_window_does_not_say_that_everything_waits() {
    let host = with_mouse(demo::unknown("Mouse", 5));
    host.plug_touchpad(ratonera_ipc::fake::kde_touchpad());
    let mut talk = Talk::new(host);
    let terminal = talk.service.host.connect(Box::new(|_| {}));
    terminal.pause().unwrap();
    talk.settle();
    talk.act(|v| v.open_card(1));
    assert_eq!(talk.view.troubles(), []);
    talk.act(View::show_settings);
    talk.act(|v| v.open_card(0));
    let advice = &talk.view.troubles()[0].advice;
    assert_eq!(advice, "", "nothing is promised");
    talk.act(|v| v.set_speed(0.9));
    let now = talk.service.look().state.mice[0].speed.desktop;
    assert_eq!(now, Some(8), "at once");
}

/// Said before there is a second one, and nowhere is it promised that one starts.
#[test]
fn profiles_that_cannot_start_promise_nothing() {
    let mut talk = g502();
    let why = "This desktop does not say which app is in front.";
    talk.service
        .host
        .edit_general(|s| s.no_automatic_profiles = Some(why.into()));
    talk.settle();
    assert_eq!(talk.view.only_by_hand(), why);
    talk.act(View::show_profiles);
    talk.act(View::new_profile);
    talk.view.find("doom");
    let words = talk.view.no_programs();
    assert!(!words.contains("Start the app once"), "{words}");
    talk.view.find("");
    talk.act(|v| v.add_program(0));
    assert_eq!(talk.done(), "Profile Factorio added");
    talk.act(|v| v.add_app(1));
    talk.act(|v| v.add_program(0));
    assert_eq!(talk.done(), "Hollow Knight added to Factorio");
    talk.act(|v| v.remove_app(1, 1));
    let said = "Hollow Knight removed from Factorio";
    assert_eq!(talk.done(), said);
}

/// One that was chosen by hand would stay, whatever comes to the front.
#[test]
fn changing_by_itself_ends_the_choice_by_hand() {
    let mut talk = g502();
    add(&mut talk, 0);
    talk.act(View::switch_automatic);
    assert_eq!(talk.view.is_automatic(), Some(false));
    talk.act(|v| v.activate_profile(1));
    talk.act(View::switch_automatic);
    assert_eq!(talk.done(), "Profiles switch automatically");
    assert_eq!(talk.view.profile_name(), "Desktop");
    assert!(talk.view.profiles()[0].is_now);
    play(&mut talk, "steam_app_427520", "Factorio");
    assert_eq!(talk.view.profile_name(), "Factorio");
    play(&mut talk, "browser", "Browser");
    assert_eq!(talk.view.profile_name(), "Desktop");
    // Both are one step.
    talk.act(View::undo);
    assert_eq!(talk.view.is_automatic(), Some(false));
    assert_eq!(talk.view.profile_name(), "Factorio");
}

/// Two requests about one thing can carry the same value, so the value does not tell which of them
/// an answer is for.
#[test]
fn a_late_answer_is_not_taken_for_the_one_to_undo() {
    let back_and_forth: [[fn(&mut View); 2]; 2] = [
        [View::switch_start, View::switch_start],
        [|v| v.change_speed(true), |v| v.change_speed(false)],
    ];
    for steps in back_and_forth {
        let mut talk = Talk::at_mouse(with_mouse(demo::unknown("Mouse", 5)));
        let now = |talk: &Talk| {
            let state = talk.service.look().state;
            (state.starts_with_system, state.mice[0].speed.desktop)
        };
        let before = now(&talk);
        talk.service.is_late.set(true);
        for step in steps {
            talk.act(step);
        }
        talk.act(View::undo);
        talk.service.is_late.set(false);
        talk.settle();
        assert_ne!(now(&talk), before);
        assert!(talk.view.can_undo(), "the first step is forgotten");
        talk.act(View::undo);
        assert_eq!(now(&talk), before);
        assert!(!talk.view.can_undo());
    }
}
