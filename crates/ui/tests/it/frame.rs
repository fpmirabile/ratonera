//! What is the same on every page: the frame, the sidebar in its two forms, and the one place for
//! messages.
use crate::common::{Desk, FIRST, Talk, no_mouse, with_mouse};
use crate::scenes::{ALL, LONG, LONG_GAME};
use crate::window::{Hand, SMALL, SMALLEST, Seen, controls, focused, g502, pixel, rect, with_role};
use i_slint_backend_testing::{AccessibleRole, ElementHandle, mock_elapsed_time};
use ratonera_ipc::Fix;
use ratonera_model::{Action, DESKTOP, ProfileId, Settings};
use ratonera_sim::temp::folder;
use ratonera_ui::demo;
use ratonera_ui::sidebar;
use ratonera_ui::view::{Repair, Request, View};
use ratonera_ui::window::{Middle, PanelKind, Theme, Tip};
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, LogicalSize};
use std::time::Duration;

const FIRST_SIZE: [u16; 2] = [1080, 620];
const LARGE: [u16; 2] = [1280, 800];

fn is_near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1.
}

/// Wherever one goes, the title, what is in the middle, the main button and what is said stay where
/// they are. A page that is made by hand would differ here first.
fn has_one_frame(size: [u16; 2]) {
    let [width, height] = size.map(f32::from);
    let is_low = height < 560.;
    let (margin, header, bar) = if is_low {
        (16., 56., 72.)
    } else {
        (24., 84., 92.)
    };
    for scene in ALL {
        let name = scene.name;
        let app = scene.open(size, 1.0);
        let page = app.page();
        // It hides the title.
        page.set_said("".into());
        let title = ElementHandle::find_by_element_id(&app.window, "Header::title").next();
        let title = rect(&title.expect("every page has a title"));
        page.set_said("Something to know".into());
        // The small window has the sidebar over its page.
        page.set_sidebar_is_over(false);
        let seen = Seen::now(&app);
        let of = |kind: &str| -> Vec<[f32; 4]> { seen.of_type(&[kind]).map(rect).collect() };
        let same = |what: &str, is: f32, should: f32| {
            assert!(is_near(is, should), "{name}: {what} at {is}, not {should}");
        };
        let side = of("Sidebar")[0][2];
        assert!([76., 240.].contains(&side), "{name}: {side}");
        let wide = (width - side - 2. * margin).min(960.);
        let left = side + (width - side - wide) / 2.;
        let right = left + wide;

        let [x, y, w, h] = of("Header")[0];
        assert_eq!([x, y, w, h], [left, 0., wide, header], "{name}: the header");
        same("the title", title[0], left);
        same(
            "the title from above",
            title[1],
            if is_low { 6. } else { 18. },
        );
        let [x, y, _, h] = of("Toast")[0];
        same("the message", x, left);
        same(
            "the message from above",
            y + h / 2.,
            (header / 2.).max(6. + h / 2.),
        );

        // At the right the parts of the page end, or its one button.
        if let Some([x, _, w, _]) = of("Tab").into_iter().next_back() {
            same("the last part", x + w - 14., right);
        }
        if page.get_middle() == Middle::Profiles {
            let all = controls(&app);
            let new = all.iter().find(|c| c.name == "New profile").expect(name);
            same("the main button", new.at[0] + new.at[2], right);
            same("the main button from above", new.at[1] + 18., header / 2.);
        }
        // The touchpad has its own among its cards.
        let bars = of("SpeedBar").into_iter();
        let bars: Vec<_> = bars
            .filter(|_| page.get_middle() != Middle::Touchpad)
            .collect();
        let mut inner = right;
        for [x, y, w, h] in of("Panel") {
            same("the panel", x + w, right);
            let foot = if bars.is_empty() {
                margin
            } else {
                bar + margin + 14.
            };
            same("the panel below", y + h, height - foot);
            inner = x - 14.;
        }
        for [x, y, w, h] in bars {
            same("the speed", x, left);
            same("the speed at the right", x + w, right);
            same("the speed below", y + h, height - margin);
        }
        // One alone in its place takes all of it, over what is there.
        for [x, _, w, _] in of("Action") {
            assert!(
                x > left - 1. && x + w < right + 1.,
                "{name}: a button at {x}"
            );
        }
        // The cards begin and end where the title and the button do, and stand as high on all pages.
        for [x, y, w, h] in of("Cards") {
            same("the cards", x, left);
            same("the cards at the right", x + w, inner);
            let blocks: Vec<_> = { seen.of_type(&["Block", "Bar"]) }.map(rect).collect();
            let first = blocks.iter().map(|b| b[1]).fold(f32::MAX, f32::min);
            let [begins, ends] = [
                blocks.iter().map(|b| b[0]).fold(f32::MAX, f32::min),
                blocks.iter().map(|b| b[0] + b[2]).fold(0., f32::max),
            ];
            same("the first card", begins, left);
            same("the last card", ends, inner);
            let top = first - y;
            assert!(top >= -0.5 && top <= h * 0.4, "{name}: {top}");
        }
    }
}

#[test]
fn every_page_has_one_frame_in_the_smallest_window() {
    has_one_frame(SMALLEST);
}

#[test]
fn every_page_has_one_frame_in_a_small_window() {
    has_one_frame(SMALL);
}

#[test]
fn every_page_has_one_frame_at_its_first_size() {
    has_one_frame(FIRST_SIZE);
}

#[test]
fn every_page_has_one_frame_in_a_large_window() {
    has_one_frame(LARGE);
}

fn side(app: &Desk) -> f32 {
    let mut sides = ElementHandle::find_by_element_type_name(&app.window, "Sidebar");
    sides.next().unwrap().size().width
}

fn resize(app: &Desk, [width, height]: [u16; 2]) {
    let window = app.window.window();
    let size = LogicalSize::new(width.into(), height.into());
    window.set_size(size);
    window.dispatch_event(WindowEvent::Resized { size });
    app.settle();
}

/// By its button and with Ctrl+B. Everything that both forms have stays where it is.
#[test]
fn the_sidebar_folds_by_hand() {
    let mut hand = Hand::in_scene_at("buttons", FIRST_SIZE);
    let places = |hand: &Hand| -> Vec<(String, [f32; 2])> {
        let all = controls(&hand.app).into_iter();
        let beside = all.filter(|c| c.at[0] < 60. && !c.name.ends_with("sidebar"));
        beside.map(|c| (c.name, [c.at[0], c.at[1]])).collect()
    };
    let before = places(&hand);
    assert_eq!((side(&hand.app), before.len()), (240., 4));
    hand.click("Hide sidebar");
    assert_eq!(side(&hand.app), 76.);
    assert_eq!(places(&hand), before);
    // What has no words any more says them beside the pointer, and to a screen reader.
    let card = ElementHandle::find_by_accessible_label(&hand.app.window, "G502 X PLUS").next();
    let about = card.unwrap().accessible_description().unwrap();
    assert!(about.contains("battery") || about.contains('%'), "{about}");
    mock_elapsed_time(Duration::from_millis(500));
    hand.click("Show sidebar");
    assert_eq!(side(&hand.app), 240.);
    hand.with_control(false, "b");
    assert_eq!(side(&hand.app), 76.);
    assert_eq!(focused(&hand.app).unwrap().name, "Show sidebar");
    // The profiles open beside their button then.
    let hand = Hand::in_scene_at("folded-profile-menu", FIRST_SIZE);
    let menu = ElementHandle::find_by_accessible_label(&hand.app.window, "Switch profile").next();
    let [x, y, _, height] = rect(&menu.unwrap());
    assert!(x >= 76. && y + height <= f32::from(FIRST_SIZE[1]), "{x}");
}

/// The next window is as this one was left. It is no setting, so Ctrl+Z has nothing to do with it.
#[test]
fn the_choice_is_there_the_next_time() {
    let folder = folder("ui-sidebar");
    let open = || {
        let hand = Hand::in_scene_at("buttons-untouched", FIRST_SIZE);
        sidebar::remember(&hand.app, folder.clone());
        hand.app.settle();
        hand
    };
    let mut hand = open();
    assert_eq!(side(&hand.app), 240., "the first time");
    let before = hand.app.service.saved();
    hand.click("Hide sidebar");
    assert!(!hand.app.view().can_undo());
    assert_eq!(hand.app.service.saved(), before);
    let mut hand = open();
    assert_eq!(side(&hand.app), 76.);
    hand.click("Show sidebar");
    assert_eq!(side(&open().app), 240.);
    std::fs::remove_dir_all(folder).unwrap();
}

/// It is folded there without being asked, and what the person chose counts again with more room.
#[test]
fn a_small_window_does_not_change_the_choice() {
    let folder = folder("ui-sidebar-small");
    let mut hand = Hand::in_scene_at("buttons", FIRST_SIZE);
    sidebar::remember(&hand.app, folder.clone());
    resize(&hand.app, SMALL);
    assert_eq!(side(&hand.app), 76.);
    hand.click("Show sidebar");
    assert!(hand.page().get_sidebar_is_over());
    hand.key(Key::Escape);
    assert!(!folder.exists(), "it was only for a moment");
    resize(&hand.app, FIRST_SIZE);
    assert_eq!(side(&hand.app), 240.);
    mock_elapsed_time(Duration::from_millis(500));
    hand.click("Hide sidebar");
    resize(&hand.app, SMALL);
    resize(&hand.app, FIRST_SIZE);
    assert_eq!(side(&hand.app), 76.);
    std::fs::remove_dir_all(folder).unwrap();
}

/// Nothing new needs no words, and what is new has them once, with its name.
#[test]
fn refresh_says_only_what_is_new() {
    let mut talk = Talk::new(no_mouse());
    talk.act(View::look_again);
    assert_eq!((talk.view.said(), talk.done()), ("", "Nothing new"));
    // The service finds it while it looks.
    talk.service.is_late.set(true);
    talk.act(View::look_again);
    assert!(talk.view.is_looking());
    talk.service.host.plug(demo::unknown("ACME One", 5));
    talk.service.is_late.set(false);
    talk.settle();
    assert!(!talk.view.is_looking());
    assert_eq!(talk.view.said(), "ACME One connected");
    // The one on the page would be connected again.
    talk.act(View::show_settings);
    talk.service.is_late.set(true);
    talk.act(View::look_again);
    talk.service.host.unplug(FIRST);
    talk.service.is_late.set(false);
    talk.settle();
    assert_eq!(talk.view.said(), "ACME One disconnected");
}

/// The service answers before it has looked, and says when it has.
#[test]
fn refresh_waits_until_the_service_has_looked() {
    let mut talk = Talk::new(no_mouse());
    talk.service.host.edit_general(|s| s.is_looking = true);
    talk.act(View::look_again);
    assert!(talk.view.is_looking());
    assert_eq!((talk.view.said(), talk.done()), ("", ""));
    talk.service.host.edit_general(|s| s.is_looking = false);
    talk.service.host.plug(demo::unknown("ACME One", 5));
    talk.settle();
    assert_eq!(talk.view.said(), "ACME One connected");
}

/// Right after it was found a mouse has not said yet what it can do, and it is new all the same.
#[test]
fn refresh_names_a_mouse_that_has_said_nothing_yet() {
    let mut talk = Talk::new(no_mouse());
    talk.service.is_late.set(true);
    talk.act(View::look_again);
    let whole = demo::unknown("ACME One", 5);
    let mut young = whole.clone();
    young.mouse.capabilities = Default::default();
    let key = talk.service.host.plug(young);
    talk.service.is_late.set(false);
    talk.settle();
    assert_eq!(talk.view.said(), "ACME One connected");
    talk.service
        .host
        .edit(key, |m| m.mouse = whole.mouse.clone());
    talk.settle();
    assert_eq!(talk.view.said(), "ACME One connected", "said once");
    // One that begins anew is not gone.
    talk.act(View::show_settings);
    talk.act(View::look_again);
    talk.service.is_late.set(true);
    talk.act(View::look_again);
    talk.service
        .host
        .edit(key, |m| m.mouse.capabilities = Default::default());
    talk.service.is_late.set(false);
    talk.settle();
    assert_eq!((talk.view.said(), talk.done()), ("", "Nothing new"));
}

/// It connects the mouse on the page again, but not while that one is needed for something.
#[test]
fn refresh_leaves_what_was_begun_alone() {
    for scene in [
        "adding-found",
        "macros-recording",
        "panel-recording",
        "second-first",
    ] {
        let mut hand = Hand::in_scene_at(scene, FIRST_SIZE);
        let begun = |hand: &Hand| {
            let view = hand.app.view();
            let panel = (view.panel().clone(), view.is_choosing_hold());
            (panel, view.records_buttons(), view.buttons().len())
        };
        let before = begun(&hand);
        hand.app.service.asked.take();
        hand.click("Refresh");
        assert_eq!(begun(&hand), before, "{scene}");
        let again = Request::Repair(Repair::Fix(Fix::Reconnect(FIRST)));
        let asked = hand.app.service.asked.take();
        assert!(!asked.contains(&again), "{scene}");
        let look = Request::Repair(Repair::Fix(Fix::LookAgain));
        assert!(asked.contains(&look), "{scene}");
    }
}

/// Also when the page was full before: whoever adds one goes on with it.
#[test]
fn a_new_profile_is_in_sight_and_has_the_keyboard() {
    for size in [FIRST_SIZE, SMALLEST] {
        let mut hand = Hand::in_scene_at("profiles", size);
        hand.click("New profile");
        hand.click("Add Hollow Knight");
        mock_elapsed_time(Duration::from_secs(1));
        let next = "Add another app to Hollow Knight";
        let all = controls(&hand.app);
        for name in ["Activate Hollow Knight", next] {
            let [_, y, _, height] = all.iter().find(|c| c.name == name).unwrap().at;
            let room = f32::from(size[1]);
            assert!(y > 56. && y + height < room, "{size:?} {name}: {y}");
        }
        // It shows where it is as soon as a key is used.
        hand.key(Key::Shift);
        assert_eq!(focused(&hand.app).unwrap().name, next);
    }
}

/// What is typed is about one profile. When that one goes, nothing of it stays in the field of the
/// one that takes its place, and the next letters go nowhere.
#[test]
fn a_name_is_not_typed_into_another_profile() {
    for (field, gone) in [(1, 1), (2, 1), (2, 2)] {
        let mut hand = Hand::in_scene_at("profiles", FIRST_SIZE);
        let names = |hand: &Hand| -> Vec<String> {
            let all = hand.app.view().profiles().into_iter();
            all.map(|p| p.name).collect()
        };
        let fields = |hand: &Hand| -> Vec<String> {
            let all = with_role(&hand.app, AccessibleRole::TextInput).into_iter();
            all.filter_map(|e| Some(e.accessible_value()?.into()))
                .collect()
        };
        let all = controls(&hand.app).into_iter();
        let mut all = all.filter(|c| c.name == "Name of the profile");
        let [x, y, _, height] = all.nth(field).unwrap().at;
        hand.click_at(x + 12., y + height / 2.);
        hand.key('Z');
        hand.app.service.outside(|s| {
            let id = s.profiles[gone].id.clone();
            s.remove_profile(&id);
        });
        hand.app.settle();
        let left = names(&hand);
        assert_eq!(left.len(), 2);
        assert_eq!(fields(&hand), left, "{field} {gone}");
        assert!(!hand.page().get_is_typing());
        assert!(hand.page().get_said().starts_with("Not saved"));
        hand.key('Z');
        hand.key(Key::Return);
        assert_eq!((names(&hand), fields(&hand)), (left.clone(), left));
    }
}

/// The keys for other pages work from the sidebar that lies over this one, and it does not stay in
/// front of where they lead.
#[test]
fn a_key_for_another_page_closes_the_sidebar_over_this_one() {
    for (scene, key) in [("profiles", "p"), ("buttons", "2"), ("buttons", "3")] {
        let mut hand = Hand::in_scene(scene);
        hand.click("Show sidebar");
        assert!(hand.page().get_sidebar_is_over());
        hand.with_control(false, key);
        assert!(!hand.page().get_sidebar_is_over(), "{key}");
        assert_eq!(hand.page().get_profile_menu_is_open(), key == "p");
        assert_eq!(
            hand.page().get_middle(),
            match key {
                "p" => Middle::Profiles,
                "2" => Middle::Lights,
                _ => Middle::Macros,
            }
        );
    }
}

/// All about a profile is where it stands: an app is added with 2 clicks and removed with 1, and the
/// profile goes with 2, because it is asked once.
#[test]
fn a_profile_is_changed_where_it_stands() {
    let mut hand = Hand::in_scene_at("profiles", FIRST_SIZE);
    let apps = |hand: &Hand, i: usize| hand.app.view().profiles().remove(i).apps;
    assert_eq!(apps(&hand, 2), ["Blender", "Kate"]);
    hand.clicks = 0;
    hand.click("Add another app to Work");
    assert_eq!(hand.page().get_panel(), PanelKind::AddProgram);
    hand.click("Add Hollow Knight");
    assert_eq!(apps(&hand, 2), ["Blender", "Kate", "Hollow Knight"]);
    assert_eq!(
        (hand.page().get_panel(), hand.clicks),
        (PanelKind::Closed, 2)
    );
    mock_elapsed_time(Duration::from_millis(500));
    hand.clicks = 0;
    hand.click("Remove app Kate from Work");
    assert_eq!((apps(&hand, 2).len(), hand.clicks), (2, 1));

    // Its name: a click on it, and the words.
    let names = |hand: &Hand| -> Vec<String> {
        let all = hand.app.view().profiles().into_iter();
        all.map(|p| p.name).collect()
    };
    let all = controls(&hand.app);
    let field = { all.iter() }
        .filter(|c| c.name == "Name of the profile")
        .nth(2);
    let [x, y, _, height] = field.unwrap().at;
    hand.click_at(x + 12., y + height / 2.);
    hand.with_control(false, "a");
    for letter in "Drawing".chars() {
        hand.key(letter);
    }
    hand.key(Key::Return);
    assert_eq!(names(&hand), ["Desktop", "Factorio", "Drawing"]);

    hand.clicks = 0;
    hand.click("Remove Drawing");
    assert_eq!(names(&hand).len(), 3);
    mock_elapsed_time(Duration::from_millis(500));
    hand.click("Remove Drawing");
    assert_eq!((names(&hand).len(), hand.clicks), (2, 2));
    // The one for everything else has neither.
    let all: Vec<String> = controls(&hand.app).into_iter().map(|c| c.name).collect();
    assert!(
        !all.iter()
            .any(|n| n == "Remove Desktop" || n.ends_with("to Desktop"))
    );
}

/// The list of macros is one for all profiles, and a button for one belongs to a profile.
#[test]
fn a_macro_says_when_another_profile_plays_it() {
    let hand = Hand::in_scene("macros-of-another-profile");
    let view = hand.app.view();
    assert_eq!(view.button_title(), "Button in Desktop");
    assert_eq!(view.played_by(), "None here. In Factorio: Back");
    assert_eq!(view.macros()[0].hint, "Back in Factorio");
    assert_eq!(view.also_played_by(), "Used by Back in Factorio");
    drop(view);
    // Here too, and by two there.
    hand.app.service.outside(|s| {
        let plays = |s: &Settings, of: &ProfileId| {
            let own = s.mouse_profile("g502-x-plus", of);
            own.buttons
                .values()
                .find(|a| matches!(a, Action::Macro { .. }))
                .cloned()
        };
        let game = s.profiles[1].id.clone();
        let action = plays(s, &game).unwrap();
        s.change("g502-x-plus", &game)
            .buttons
            .insert("forward".into(), action.clone());
        s.change("g502-x-plus", &DESKTOP)
            .buttons
            .insert("middle".into(), action);
    });
    hand.app.settle();
    let view = hand.app.view();
    assert_eq!(view.played_by(), "Wheel click");
    assert_eq!(
        view.also_played_by(),
        "Also used by Back in Factorio, Forward in Factorio"
    );
    drop(view);
    // With one profile there is nothing to tell apart.
    let hand = Hand::in_scene("macros");
    let view = hand.app.view();
    assert_eq!(
        (&*view.button_title(), &*view.played_by()),
        ("Button", "None")
    );
    assert_eq!(view.also_played_by(), "");
}

/// It says what it does, and one that was removed by mistake is back with Ctrl+Z.
#[test]
fn a_key_of_a_macro_is_removed_and_comes_back() {
    let mut hand = Hand::in_scene_at("macros-key", FIRST_SIZE);
    let keys = |hand: &Hand| -> Vec<String> {
        let all = hand.app.view().steps().into_iter();
        all.map(|s| s.name).collect()
    };
    assert_eq!(keys(&hand), ["R", "2", "F"]);
    let seen = Seen::now(&hand.app);
    let texts = seen.with_role(AccessibleRole::Text);
    let texts: Vec<_> = texts.filter_map(|e| e.accessible_label()).collect();
    assert!(texts.iter().any(|t| t == "2"), "which one: {texts:?}");
    hand.click("Remove key 2");
    assert_eq!(keys(&hand), ["R", "F"]);
    hand.with_control(false, "z");
    assert_eq!(keys(&hand), ["R", "2", "F"]);
}

/// In the smallest window too the keys are in sight, and nothing scrolls that fits.
#[test]
fn the_page_of_a_macro_fits() {
    for scene in ["macros", "macros-key", "macros-timing"] {
        for size in [SMALLEST, SMALL, FIRST_SIZE] {
            let hand = Hand::in_scene_at(scene, size);
            let seen = Seen::now(&hand.app);
            let marks = seen.of_type(&["ScrollMark"]).count();
            let scrolls = scene == "macros-key" && size == SMALLEST;
            let sizes: Vec<_> = seen.of_type(&["Editor", "Keys"]).map(rect).collect();
            assert_eq!(marks, usize::from(scrolls), "{scene} {size:?} {sizes:?}");
            let [_, _, _, keys] = seen.of_type(&["Keys"]).map(rect).next().unwrap();
            let least = if scene == "macros-key" { 60. } else { 44. };
            assert!(keys >= least, "{scene} {size:?}: {keys}");
            let editor = seen.of_type(&["Editor"]).map(rect).next().unwrap();
            if scrolls {
                continue;
            }
            let all = controls(&hand.app);
            let assign = all
                .iter()
                .find(|c| c.name == "Assign to button")
                .unwrap()
                .at;
            let ends = [assign[0] + assign[2], editor[0] + editor[2]];
            assert!(ends[0] < ends[1] + 1., "{scene} {size:?}: {ends:?}");
            let ends = [assign[1] + assign[3], editor[1] + editor[3]];
            assert!(ends[0] < ends[1] + 1., "{scene} {size:?}: {ends:?}");
        }
    }
}

/// While a new one is recorded there is nothing beside it that belongs to another one.
#[test]
fn a_new_macro_is_recorded_beside_no_other() {
    let hand = Hand::in_scene_at("macros-recording", FIRST_SIZE);
    let all: Vec<String> = controls(&hand.app).into_iter().map(|c| c.name).collect();
    for name in [
        "Add key",
        "Record again",
        "Record macro",
        "Assign to button",
    ] {
        assert!(!all.iter().any(|n| n == name), "{name}");
    }
    assert!(all.iter().any(|n| n == "Stop"));
}

/// Each has the step that was in use there last, and the bar shows it with the profile.
#[test]
fn the_dpi_bar_goes_along_with_the_profile() {
    let hand = Hand::in_scene("in-a-game-dpi");
    let shown = |hand: &Hand| {
        let page = hand.page();
        let steps = page.get_steps();
        let now = slint::Model::iter(&steps).find(|s| s.now);
        (page.get_speed().to_string(), now.unwrap().label.to_string())
    };
    let both = |dpi: &str| (dpi.to_string(), dpi.to_string());
    assert_eq!(shown(&hand), both("2400"));
    for (profile, dpi) in [(0, "1600"), (1, "2400"), (0, "1600")] {
        hand.page().invoke_activate_profile(profile);
        hand.app.settle();
        assert_eq!(shown(&hand), both(dpi));
    }
    // It is no change of the settings.
    assert_eq!(hand.app.service.config(FIRST), None);
}

/// It goes through the profiles of the mouse, which looks as if only the DPI changed.
#[test]
fn the_button_for_profiles_says_whose_they_are() {
    let mut talk = Talk::at_mouse(with_mouse(g502()));
    let at = |talk: &Talk| {
        let buttons = talk.view.buttons();
        buttons.iter().position(|b| b.id == "profile_cycle".into())
    };
    let button = at(&talk).unwrap();
    assert_eq!(talk.view.buttons()[button].does, "Next stored profile");
    talk.act(|v| v.open(button));
    let first = talk.view.choices().remove(0);
    assert_eq!(first.name, "Next stored profile");
    assert!(
        first.hint.contains("once there is a second one"),
        "{}",
        first.hint
    );
    // With a second one it does.
    talk.act(View::close);
    talk.act(View::show_profiles);
    talk.act(View::new_profile);
    talk.act(|v| v.add_program(0));
    talk.act(|v| v.open_card(0));
    assert_eq!(talk.view.buttons()[button].does, "Next profile");
    talk.act(|v| v.open(button));
    assert_eq!(talk.view.choices()[0].hint, "Default");
}

/// A menu can have the colour of the card that it lies on, and then only its edge parts the two.
#[test]
fn what_lies_over_the_page_has_an_edge() {
    for scene in ["profile-menu", "sidebar-over"] {
        for dark in [true, false] {
            let hand = Hand::in_scene_at(scene, SMALL);
            let theme = hand.app.window.global::<Theme>();
            theme.set_dark(dark);
            let floating = ElementHandle::find_by_element_type_name(&hand.app.window, "Floating");
            let [x, y, width, height] = rect(&{ floating }.next().unwrap());
            let image = hand.app.window.window().take_snapshot().unwrap();
            let edge = pixel(&image, x + width - 1., y + height / 2.);
            assert_eq!(edge, theme.get_line(), "{scene} {dark}");
        }
    }
}

/// What is cut ends in "...", and the pointer shows all of it.
#[test]
fn a_long_name_can_be_read_whole() {
    for (scene, control, whole) in [
        ("profiles-many", "Name of the profile", LONG_GAME),
        ("profile-menu-many", LONG_GAME, LONG_GAME),
        ("macros-long", LONG_GAME, LONG_GAME),
        ("macros-long", "Name of the macro", LONG_GAME),
        ("profiles-many", "Remove app", LONG_GAME),
        ("long-names", LONG, LONG),
    ] {
        let hand = Hand::in_scene_at(scene, FIRST_SIZE);
        let tip = hand.app.window.global::<Tip>();
        let all = controls(&hand.app).into_iter();
        let all: Vec<_> = all.filter(|c| c.name.contains(control)).collect();
        let says = |at: [f32; 4]| {
            // The cross of an app is at the end of its name.
            let x = at[0] + if at[2] < 40. { -40. } else { 80. };
            let position = LogicalPosition::new(x, at[1] + at[3] / 2.);
            hand.send(WindowEvent::PointerMoved { position });
            mock_elapsed_time(Duration::from_millis(600));
            tip.get_shown() && tip.get_text().contains(whole)
        };
        assert!(all.iter().any(|c| says(c.at)), "{scene} {control}");
    }
}
