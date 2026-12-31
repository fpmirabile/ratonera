//! The ruler of the pointer speed under a hand, with the pointer and with the keyboard, and what
//! stands beside the things of the window.
use crate::common::active_profile;
use crate::common::{Desk, FIRST, Talk, with_mouse};
use crate::scenes::{ALL, BACK, played};
use crate::window::{Hand, SMALL, SMALLEST, Seen, focused, g502, rect, rest};
use i_slint_backend_testing::{AccessibleRole, ElementHandle, mock_elapsed_time};
use ratonera_ipc::MouseState;
use ratonera_model::DESKTOP;
use ratonera_ui::demo;
use ratonera_ui::view::View;
use ratonera_ui::window::{Middle, Page, PanelKind, Tick, Tip};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, Model};
use std::time::Duration;

const SIZES: [[u16; 2]; 3] = [SMALLEST, [1080, 620], [1280, 800]];
const CHANGED: &str = "Not changed: the page has changed meanwhile.";

/// With these steps of its own.
fn mouse(stages: &[u16], active: usize) -> MouseState {
    let mut mouse = g502();
    let own = mouse.own_dpi.as_mut().unwrap();
    (own.stages, own.active) = (stages.to_vec(), active);
    mouse.speed.dpi = Some(stages[active]);
    mouse
}

fn hand(mouse: MouseState, size: [u16; 2]) -> Hand {
    let app = Desk::at_mouse(with_mouse(mouse), size, 1.0);
    rest();
    Hand { app, clicks: 0 }
}

fn step(hand: &Hand, i: usize) -> Tick {
    hand.page().get_steps().row_data(i).unwrap()
}

fn steps(hand: &Hand) -> Vec<String> {
    let steps = hand.page().get_steps();
    steps.iter().map(|s| s.label.into()).collect()
}

fn speed(page: Page) -> String {
    page.get_speed().into()
}

impl Hand {
    fn on_ruler(&self, x: f32, below: f32) -> LogicalPosition {
        let [left, line, _] = self.ruler();
        LogicalPosition::new(left + x, line + below)
    }

    /// Presses here on the line, without letting go.
    fn takes(&self, place: f32) {
        let position = self.on_ruler(place * self.ruler()[2], 0.);
        let button = PointerEventButton::Left;
        self.send(WindowEvent::PointerMoved { position });
        self.send(WindowEvent::PointerPressed { position, button });
    }

    fn moves(&self, place: f32) {
        let position = self.on_ruler(place * self.ruler()[2], 0.);
        self.send(WindowEvent::PointerMoved { position });
    }

    fn lets_go(&self, place: f32) {
        let position = self.on_ruler(place * self.ruler()[2], 0.);
        let button = PointerEventButton::Left;
        self.send(WindowEvent::PointerReleased { position, button });
    }

    fn tip(&self) -> String {
        self.app.window.global::<Tip>().get_text().into()
    }
}

// With the pointer

/// Where the numbers have no room under their marks, they stand beside them.
#[test]
fn a_click_on_the_number_of_a_step_uses_it() {
    for stages in [[800, 1200, 1600, 2400, 3200], [800, 900, 1000, 1100, 1200]] {
        for size in SIZES {
            for (i, dpi) in stages.iter().enumerate() {
                let mut hand = hand(mouse(&stages, 0), size);
                let at = hand.on_ruler(step(&hand, i).x, 22.);
                hand.click_at(at.x, at.y);
                assert_eq!(speed(hand.page()), dpi.to_string(), "{size:?}");
                assert_eq!(steps(&hand), stages.map(|s| s.to_string()), "{size:?}");
            }
        }
    }
}

#[test]
fn a_step_can_be_dragged_by_its_number() {
    let hand = hand(g502(), SMALLEST);
    let width = hand.ruler()[2];
    let from = step(&hand, 4);
    assert!((from.x - from.place * width).abs() > 12., "it stands aside");
    let button = PointerEventButton::Left;
    let to = hand.app.view().speed_at(from.place + 100. / width);
    for (x, event) in [(0., 0), (50., 1), (100., 1), (100., 2)] {
        let position = hand.on_ruler(from.x + x, 22.);
        hand.send(match event {
            0 => WindowEvent::PointerPressed { position, button },
            1 => WindowEvent::PointerMoved { position },
            _ => WindowEvent::PointerReleased { position, button },
        });
    }
    assert_eq!(steps(&hand)[4], to);
    assert_eq!(speed(hand.page()), "1200");
}

/// The handle covers a part of a step beside it, but not all.
#[test]
fn the_nearer_of_the_handle_and_a_step_has_the_click() {
    for size in SIZES {
        let mut hand = hand(mouse(&[800, 900], 0), size);
        let place = step(&hand, 1).place;
        let at = hand.on_ruler(place * hand.ruler()[2], 0.);
        hand.send(WindowEvent::PointerMoved { position: at });
        assert!(hand.tip().contains("to use"), "{size:?}");
        hand.click_at(at.x, at.y);
        assert_eq!(speed(hand.page()), "900", "{size:?}");
        assert_eq!(steps(&hand), ["800", "900"]);
    }
}

/// The hand has the step that it took, whatever the mouse uses when it lets go.
#[test]
fn a_button_of_the_mouse_does_not_change_what_the_hand_has() {
    let hand = hand(g502(), SMALL);
    hand.takes(step(&hand, 1).place);
    hand.moves(0.3);
    hand.app.press("dpi_up");
    assert_eq!(speed(hand.page()), "1600");
    let to = hand.app.view().speed_at(0.2);
    hand.moves(0.2);
    hand.lets_go(0.2);
    assert_eq!(speed(hand.page()), to);
    assert_eq!(steps(&hand)[1..], ["800", "1600", "2400", "3200"]);
}

/// The other profile, or another mouse, is not what the hand was changing.
#[test]
fn a_drag_ends_with_its_page() {
    let hand = Hand::at(with_mouse(g502()));
    played(&hand.app);
    let host = &hand.app.service.host;
    host.in_front("browser", "Browser");
    hand.app.settle();
    hand.page().invoke_show_settings();
    hand.page().invoke_open_card(0);
    hand.app.settle();
    rest();
    let before = hand.app.service.saved();
    for from in [step(&hand, 1).place, step(&hand, 3).place] {
        host.in_front("browser", "Browser");
        hand.app.settle();
        hand.takes(from);
        hand.moves(0.3);
        host.in_front("steam_app_427520", "Factorio");
        hand.app.settle();
        assert_eq!(active_profile(&hand.page()), "Factorio");
        hand.moves(0.2);
        hand.lets_go(0.2);
        assert_eq!(hand.app.service.saved(), before);
        assert_eq!(hand.page().get_said(), CHANGED);
    }
}

#[test]
fn a_click_on_the_handle_wants_nothing() {
    let hand = hand(g502(), SMALL);
    let place = hand.page().get_speed_place();
    hand.takes(place);
    hand.app.service.outside(|s| {
        s.change("g502-x-plus", &DESKTOP).dpi = mouse(&[500, 700], 0).own_dpi;
    });
    hand.app.settle();
    hand.lets_go(place);
    assert_ne!(hand.page().get_said(), CHANGED);
    assert_eq!(steps(&hand), ["500", "700"]);
}

fn host_in_front(hand: &Hand, key: &str, name: &str) {
    hand.app.service.host.in_front(key, name);
    hand.app.settle();
}

/// Another window changes them, so the same place in the row is another step.
#[test]
fn a_step_stays_in_the_hand_when_the_others_change() {
    for (others, kept) in [
        (
            [400, 800, 1200, 1600, 2400],
            Some(["400", "800", "1200", "1600"]),
        ),
        ([400, 800, 1200, 1600, 2000], None),
    ] {
        let hand = hand(g502(), SMALL);
        let to = hand.app.view().speed_at(0.9);
        hand.takes(step(&hand, 3).place);
        hand.moves(0.8);
        hand.app.service.outside(|s| {
            let own = s.change("g502-x-plus", &DESKTOP);
            let mut dpi = g502().own_dpi.unwrap();
            dpi.stages = others.to_vec();
            own.dpi = Some(dpi);
        });
        hand.app.settle();
        hand.moves(0.9);
        hand.lets_go(0.9);
        let now = steps(&hand);
        match kept {
            Some(kept) => {
                assert_eq!(now[..4], kept);
                assert_eq!(now[4], to);
            }
            None => {
                assert_eq!(now, others.map(|s| s.to_string()));
                assert_eq!(hand.page().get_said(), CHANGED);
            }
        }
    }
}

/// It is the same in every profile, so a game that comes to the front takes nothing away.
#[test]
fn the_speed_of_the_desktop_can_be_dragged_through_a_change_of_the_profile() {
    let hand = Hand::at(with_mouse(demo::unknown("Mouse", 5)));
    played(&hand.app);
    host_in_front(&hand, "browser", "Browser");
    hand.page().invoke_show_settings();
    hand.page().invoke_open_card(0);
    hand.app.settle();
    rest();
    hand.takes(0.5);
    hand.moves(0.6);
    host_in_front(&hand, "steam_app_427520", "Factorio");
    hand.moves(0.75);
    hand.lets_go(0.75);
    assert_eq!(speed(hand.page()), "+5");
}

// With the keyboard

fn stages(talk: &Talk) -> (Vec<u16>, u16) {
    let dpi = talk.service.own(FIRST).dpi.unwrap();
    let now = dpi.stages[dpi.active];
    (dpi.stages, now)
}

/// Whoever only wants another speed keeps the steps that are on the way there.
#[test]
fn the_arrow_keys_pass_the_steps_and_leave_them() {
    let mut talk = Talk::at_mouse(with_mouse(g502()));
    let own = vec![800, 1200, 1600, 2400, 3200];
    for (faster, steps, now) in [
        (true, own.clone(), 1600),
        (true, vec![800, 1600, 2000, 2400, 3200], 2000),
        (true, own.clone(), 2400),
        (true, own.clone(), 3200),
        (true, vec![800, 1600, 2400, 3200, 4000], 4000),
        (true, vec![800, 1600, 2400, 3200, 4800], 4800),
        (false, vec![800, 1600, 2400, 3200, 4000], 4000),
        (false, own.clone(), 3200),
        (false, own.clone(), 2400),
        (false, vec![800, 1600, 2000, 2400, 3200], 2000),
        (false, own.clone(), 1600),
        (false, own.clone(), 1200),
        (false, vec![800, 1000, 1600, 2400, 3200], 1000),
    ] {
        talk.act(|v| v.change_speed(faster));
        assert_eq!(stages(&talk), (steps, now));
        assert_eq!(talk.done(), format!("DPI set to {now}"));
    }
    // Another step, chosen by hand, goes along from then on.
    talk.act(|v| v.use_dpi_step(2));
    talk.act(|v| v.change_speed(true));
    assert_eq!(stages(&talk), (vec![800, 1000, 2000, 2400, 3200], 2000));
}

/// The mouse tells its speed a moment after the settings are saved. Until then it seems to be the
/// one from before.
#[test]
fn the_arrow_keys_do_not_mistake_an_old_speed_for_another_step() {
    let mut talk = Talk::at_mouse(with_mouse(g502()));
    for _ in 0..2 {
        talk.act(|v| v.change_speed(true));
    }
    assert_eq!(stages(&talk), (vec![800, 1600, 2000, 2400, 3200], 2000));
    let mut old = talk.service.look();
    old.state.mice[0].speed.dpi = Some(1600);
    talk.view.hear(ratonera_ui::view::News::Now(Ok(old)), 0);
    for _ in 0..4 {
        talk.act(|v| v.change_speed(true));
    }
    assert_eq!(stages(&talk), (vec![800, 1600, 2400, 3200, 4000], 4000));
}

/// A button of the mouse has gone to another step, and that one is in use now.
#[test]
fn the_arrow_keys_begin_again_where_the_mouse_is() {
    let mut talk = Talk::at_mouse(with_mouse(g502()));
    talk.act(|v| v.change_speed(true));
    for down in [true, false] {
        talk.service.host.button(FIRST, &"dpi_up".into(), down);
        talk.settle();
    }
    talk.act(|v| v.change_speed(false));
    assert_eq!(stages(&talk), (vec![800, 1200, 1600, 2000, 3200], 2000));
}

#[test]
fn a_step_passes_its_neighbours_and_the_keyboard_goes_along() {
    let hand = hand(g502(), SMALL);
    let here = |hand: &Hand| focused(&hand.app).unwrap().name;
    hand.tab_to("Step 1600 DPI");
    for (key, name) in [
        (Key::RightArrow, "Step 2000 DPI"),
        (Key::RightArrow, "Step 4000 DPI"),
        (Key::RightArrow, "Step 4800 DPI"),
        (Key::LeftArrow, "Step 4000 DPI"),
        (Key::LeftArrow, "Step 2000 DPI"),
        (Key::LeftArrow, "Step 1600 DPI"),
        (Key::LeftArrow, "Step 1000 DPI"),
    ] {
        hand.key(key);
        assert_eq!(here(&hand), name, "{}", hand.page().get_said());
        let tip = hand.app.window.global::<Tip>();
        let at = focused(&hand.app).unwrap().at;
        assert_eq!((tip.get_shown(), tip.get_x()), (true, at[0]), "{name}");
    }
    assert_eq!(steps(&hand), ["800", "1000", "1200", "2400", "3200"]);
    assert_eq!(speed(hand.page()), "1200", "it is not in use");

    // The last one goes, and the keyboard to the one before it.
    hand.tab_to("Step 3200 DPI");
    hand.key(Key::Delete);
    assert_eq!(here(&hand), "Step 2400 DPI");
    hand.key(Key::Delete);
    assert_eq!(steps(&hand), ["800", "1000", "1200"]);
}

/// Steps that are not among the round values, and the one in use.
#[test]
fn a_key_moves_the_step_that_it_is_pressed_on() {
    let mut talk = Talk::at_mouse(with_mouse(mouse(&[1200, 1650, 3200], 1)));
    assert_eq!(talk.act(|v| v.nudge_dpi_step(0, true)), 0);
    assert_eq!(talk.act(|v| v.nudge_dpi_step(0, true)), 1);
    assert_eq!(stages(&talk), (vec![1650, 2000, 3200], 1650));
    assert_eq!(talk.done(), "DPI step 1600 set to 2000");

    let mut talk = Talk::at_mouse(with_mouse(mouse(&[800, 1200, 1600], 1)));
    assert_eq!(talk.act(|v| v.nudge_dpi_step(1, true)), 2);
    assert_eq!(stages(&talk), (vec![800, 1600, 2000], 2000));
    assert_eq!(talk.done(), "DPI set to 2000");
    // Dragged onto another one, only the one in use is another.
    let place = talk.view.speed().unwrap().steps[1].place;
    talk.act(|v| v.move_dpi_step(2, place));
    assert_eq!(stages(&talk), (vec![800, 1600, 2000], 1600));
    assert_eq!(talk.done(), "DPI set to 1600");

    let mut talk = Talk::at_mouse(with_mouse(mouse(&[100, 25600], 0)));
    assert_eq!(talk.act(|v| v.nudge_dpi_step(1, true)), 1);
    assert_eq!(talk.view.said(), "Maximum reached");
}

// What is said

#[test]
fn removing_the_step_in_use_says_the_speed() {
    let mut talk = Talk::at_mouse(with_mouse(g502()));
    talk.act(|v| v.remove_dpi_step(1));
    let said = "DPI step 1200 removed. DPI set to 1600";
    assert_eq!(talk.done(), said);
    talk.act(|v| v.remove_dpi_step(0));
    assert_eq!(talk.done(), "DPI step 800 removed");
}

/// No answer comes when there is nothing to change, so nothing can wait for one.
#[test]
fn a_typed_speed_that_is_there_already_is_answered_at_once() {
    use ratonera_ui::view::Field;
    let mut talk = Talk::at_mouse(with_mouse(g502()));
    let type_in = |talk: &mut Talk, text: &str| {
        talk.act(|v| {
            v.typing(Field::Speed, text);
            v.go_on();
        });
    };
    type_in(&mut talk, "1650");
    type_in(&mut talk, "1640");
    let said = "1640 DPI is not available. The nearest is 1650.";
    assert_eq!(talk.view.said(), said);
    talk.act(View::show_settings);
    talk.service
        .host
        .edit(FIRST, |m| m.battery.as_mut().unwrap().percent = Some(40));
    talk.settle();
    assert_eq!(talk.view.said(), "");
}

// What stands beside a thing

/// The same words for the pointer, the keyboard and a screen reader.
#[test]
fn a_step_says_what_can_be_done_with_it() {
    let hand = hand(g502(), SMALLEST);
    hand.tab_to("Step 1600 DPI");
    let said = hand.tip();
    for word in ["Click", "drag", "arrow keys", "Delete"] {
        assert!(said.contains(word), "{said}");
    }
    let steps = Seen::now(&hand.app);
    let steps = steps
        .with_role(AccessibleRole::Button)
        .filter(|b| { b.accessible_label() }.is_some_and(|l| l.starts_with("Step ")));
    let mut count = 0;
    for step in steps {
        assert_eq!(step.accessible_description().unwrap(), said.as_str());
        count += 1;
    }
    assert!(count >= 5);
    hand.moves(0.1);
    hand.moves(step(&hand, 4).place);
    assert_eq!(hand.tip(), said);
}

/// Whoever reads one chooses between what is beside it.
#[test]
fn no_tooltip_covers_what_is_beside_it() {
    let is_over = |[x, y, w, h]: [f32; 4], [a, b, c, d]: [f32; 4]| {
        x < a + c - 0.5 && a < x + w - 0.5 && y < b + d - 0.5 && b < y + h - 0.5
    };
    let check = |hand: &Hand, about: &str| {
        let seen = Seen::now(&hand.app);
        let Some(tip) = seen.of_type(&["TipBox"]).next().map(rect) else {
            return false;
        };
        let [width, height] = [SMALLEST[0], SMALLEST[1]].map(f32::from);
        let [x, y, w, h] = tip;
        assert!(
            x >= 0. && y >= 0. && x + w <= width && y + h <= height,
            "{about}: {tip:?}"
        );
        // Beside the narrow sidebar it lies on the page, and on none of the other pictures.
        if hand.page().get_middle() == Middle::Buttons
            && hand.app.window.global::<Tip>().get_x() < 60.
        {
            assert!(x > 60., "{about}: {tip:?}");
            return true;
        }
        let [left, line, _] = hand.ruler();
        for tick in hand.page().get_steps().iter() {
            let number = [left + tick.x - 14., line + 15., 28., 14.];
            assert!(!is_over(tip, number), "{about} covers {}", tick.label);
        }
        let panel = seen.of_type(&["Panel"]).next().map(rect);
        let labels = seen.of_type(&["Label", "Fixed"]).filter(|l| {
            let size = l.size();
            size.width > 0. && size.height > 0.
        });
        // What is in the panel has it there, and so has the button right above it.
        let of = hand.app.window.global::<Tip>();
        let panel = panel.filter(|[x, y, _, h]| of.get_x() < *x || of.get_y() > y + h);
        for other in labels.map(rect).chain(panel) {
            assert!(!is_over(tip, other), "{about}: {tip:?} covers {other:?}");
        }
        true
    };
    // The labels are close to the edge when the panel is open.
    for panel in [false, true] {
        let hand = hand(g502(), SMALLEST);
        if panel {
            hand.page().invoke_open(BACK);
            hand.page().invoke_close();
            hand.page().invoke_show_pointer_options();
            hand.app.settle();
            assert_eq!(hand.page().get_panel(), PanelKind::Pointer);
        }
        hand.tab_to("DPI");
        let mut count = 0;
        for _ in 0..60 {
            hand.key(Key::Tab);
            let Some(here) = focused(&hand.app).map(|c| c.name) else {
                continue;
            };
            if !["DPI options", "Default", "Second actions"].contains(&&*here) {
                count += usize::from(check(&hand, &here));
            }
            if here == "DPI" {
                break;
            }
        }
        // The steps, and the buttons whose name is not what they do.
        assert!(count > 8, "{count}");
        for i in 0..5 {
            hand.moves(0.1);
            hand.moves(step(&hand, i).place);
            mock_elapsed_time(Duration::from_millis(600));
            // The one in use is under the handle, which has none.
            let has_tip = check(&hand, "under the pointer");
            assert_eq!(has_tip, !step(&hand, i).now, "step {i}");
        }
    }
}

/// What a button does now cannot be clicked, so it has no tooltip that says the rest.
#[test]
fn no_hint_in_the_panel_is_cut() {
    crate::common::no_screen();
    slint::slint! {
        #[edition = "1.19"]
        export component Lines inherits Window {
            in property <string> text;
            in property <length> room;
            out property <length> needs: words.preferred-height;
            out property <length> natural: words.preferred-width;
            words := Text {
                width: root.room;
                text: root.text;
                font-family: "Noto Sans";
                font-size: 12px;
                wrap: word-wrap;
            }
        }
    }
    let lines = Lines::new().unwrap();
    let mut seen_hints = 0;
    for scene in ALL.iter().filter(|s| s.name.contains("panel")) {
        let app = scene.open(SMALLEST, 1.0);
        for offer in ElementHandle::find_by_element_type_name(&app.window, "Offer") {
            let hint = offer.accessible_description().unwrap_or_default();
            // After it comes what the tooltip says.
            let hint: slint::SharedString = hint.split(". ").next().unwrap_or_default().into();
            if hint.is_empty() {
                continue;
            }
            let texts = offer.query_descendants().match_type_name("Text").find_all();
            // The next one below what is in sight, in a list that scrolls.
            let Some(text) = texts.last() else {
                continue;
            };
            seen_hints += 1;
            let [_, y, width, height] = rect(text);
            lines.set_text(hint.clone());
            lines.set_room(width);
            assert!(
                lines.get_needs() <= height + 0.5 && lines.get_natural() > 0.,
                "{}: '{hint}' needs {} and has {height}",
                scene.name,
                lines.get_needs()
            );
            // One line that is too long ends in dots.
            let is_whole = lines.get_natural() <= width + 0.5 || height > 20.;
            assert!(is_whole, "{}: '{hint}' in {width}", scene.name);
            let [_, top, _, all] = rect(&offer);
            assert!(y >= top && y + height <= top + all, "{hint}");
        }
    }
    assert!(seen_hints > 15, "{seen_hints}");
}
