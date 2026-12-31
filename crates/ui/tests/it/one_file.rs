//! All settings in one file, and the switch beside it in "Settings".
use crate::common::*;
use ratonera_ipc::fake::{FakeHost, any_brand, g502_x_plus};
use ratonera_ipc::{Error, FILE_NAME, Host};
use ratonera_model::*;
use ratonera_ui::view::{Field, News, OneFile, Panel, Request};
use std::fs;
use std::path::PathBuf;

/// Gone with the value.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        let folder = ratonera_sim::temp::folder("ui-one-file");
        fs::create_dir_all(&folder).unwrap();
        Folder(folder)
    }

    /// The person will choose this file.
    fn chosen(&self, talk: &Talk, all: &AllSettings) -> PathBuf {
        let file = self.0.join("chosen.toml");
        fs::write(&file, all.text(None)).unwrap();
        *talk.service.chosen.borrow_mut() = Ok(Some(file.clone()));
        file
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn two_mice() -> FakeHost {
    let host = with_mouse(g502_x_plus());
    host.plug(any_brand());
    host
}

/// In "Settings", after a change that can be taken back.
fn in_settings() -> Talk {
    let mut talk = Talk::new(two_mice());
    talk.act(|v| v.show_settings());
    talk.act(|v| v.switch_on_screen());
    talk
}

fn all(talk: &Talk) -> AllSettings {
    let other = talk.service.host.connect(Box::new(|_| {}));
    other.all_settings().unwrap()
}

/// A profile, and what the back button of the second mouse does, by the name of the person's file.
fn theirs() -> AllSettings {
    let description = Description {
        name: "My mouse".into(),
        buttons: [(BTN_LEFT, "Left"), (0x113, "Back")]
            .map(|(code, label)| DescribedButton {
                button: ButtonId::Linux(code),
                label: label.into(),
                hint: None,
                at: [0.5, 0.5],
            })
            .into(),
    };
    let file = description.file(&any_brand().mouse).unwrap();
    let mut settings = Settings::default();
    settings.profiles.push(SharedProfile {
        id: "work".into(),
        name: "Work".into(),
        apps: vec![],
    });
    let part = settings.change(&file.id, &DESKTOP);
    part.buttons.insert(
        "back".into(),
        Action::Launch {
            program: "kitty".into(),
            args: vec![],
        },
    );
    AllSettings {
        settings,
        own_files: vec![file],
    }
}

fn file(talk: &Talk) -> OneFile {
    talk.view.one_file().expect("in Settings").clone()
}

#[test]
fn a_file_is_used_and_one_undo_takes_it_back() {
    let mut talk = in_settings();
    let folder = Folder::new();
    folder.chosen(&talk, &theirs());
    let before = all(&talk);
    talk.act(|v| v.bring_from_file());
    let (inside, warning) = file(&talk).question().unwrap();
    assert!(
        inside.contains(" with 2 profiles (Desktop, Work), no macros,"),
        "{inside}"
    );
    assert!(warning.contains("starts an app (kitty)"), "{warning}");
    assert_eq!(all(&talk), before, "nothing before the person says so");

    talk.act(|v| v.use_file());
    assert_eq!(all(&talk), theirs());
    assert_eq!(talk.view.settings(), &theirs().settings);
    assert_eq!(talk.view.mice()[1].mouse.name, "My mouse");
    assert_eq!(talk.done(), "Settings loaded from file");
    assert_eq!(file(&talk).question(), None);
    let said = file(&talk).said.unwrap().unwrap();
    assert!(
        said.starts_with("Your previous settings are in /home/me/"),
        "{said}"
    );

    talk.act(|v| v.undo());
    assert_eq!(all(&talk), before);
    assert_eq!(talk.done(), "Undone");
    talk.act(|v| v.redo());
    assert_eq!(all(&talk), theirs());
    talk.act(|v| v.undo());
    // What was changed before that can still be taken back.
    talk.act(|v| v.undo());
    assert!(all(&talk).settings.on_screen);
    assert!(!talk.view.can_undo());
}

/// Its settings are the same, so only the files of the mice are still to be sent.
#[test]
fn the_window_stays_open_until_the_files_are_sent() {
    let mut talk = in_settings();
    let folder = Folder::new();
    let settings = talk.view.settings().clone();
    folder.chosen(
        &talk,
        &AllSettings {
            settings,
            ..theirs()
        },
    );
    talk.act(|v| v.bring_from_file());
    talk.act(|v| {
        v.use_file();
        assert!(v.is_saving());
    });
    assert!(!talk.view.is_saving());
    assert_eq!(all(&talk).own_files, theirs().own_files);
}

/// `theirs` in a terminal, while the question is open.
fn another_brings(talk: &Talk, theirs: &AllSettings) {
    let other = talk.service.host.connect(Box::new(|_| {}));
    other.bring_in(theirs.clone()).unwrap();
}

#[test]
fn undo_brings_back_what_was_there_when_it_was_replaced() {
    for undone_at_once in [false, true] {
        let mut talk = in_settings();
        let folder = Folder::new();
        folder.chosen(&talk, &theirs());
        talk.act(|v| v.bring_from_file());
        let mut between = theirs();
        between.settings.profiles[1].name = "Between".into();
        between.own_files[0].name = "Between".into();
        another_brings(&talk, &between);
        talk.settle();
        assert!(file(&talk).question().is_some());

        talk.service.is_late.set(undone_at_once);
        talk.act(|v| v.use_file());
        if !undone_at_once {
            assert_eq!(all(&talk), theirs());
        }
        talk.act(|v| v.undo());
        talk.service.is_late.set(false);
        talk.settle();
        assert_eq!(all(&talk), between, "at once: {undone_at_once}");
        talk.act(|v| v.redo());
        assert_eq!(all(&talk), theirs());
        talk.act(|v| v.undo());
        assert_eq!(all(&talk), between);
    }
}

/// The answers of the service come after all that.
#[test]
fn a_person_faster_than_the_service() {
    let mut talk = in_settings();
    let folder = Folder::new();
    folder.chosen(&talk, &theirs());
    let before = all(&talk);
    talk.act(|v| v.bring_from_file());
    talk.service.is_late.set(true);
    talk.act(|v| v.switch_on_screen());
    talk.act(|v| v.use_file());
    assert!(talk.view.is_saving(), "the window may not close now");
    talk.act(|v| v.undo());
    talk.act(|v| v.undo());
    talk.act(|v| v.undo());
    talk.service.is_late.set(false);
    talk.settle();
    let first = AllSettings {
        settings: Settings::default(),
        ..before.clone()
    };
    assert_eq!(all(&talk), first);
    assert!(!talk.view.is_saving() && !talk.view.can_undo());
    talk.act(|v| v.redo());
    assert_eq!(all(&talk), before);
    talk.act(|v| v.redo());
    talk.act(|v| v.redo());
    assert_eq!(all(&talk), theirs());
}

#[test]
fn what_does_not_fit_a_mouse_is_left_out() {
    let mut talk = in_settings();
    let folder = Folder::new();
    let mut theirs = theirs();
    let model = g502_x_plus().mouse.model();
    theirs.settings.change(&model, &DESKTOP).report_rate_hz = Some(7);
    folder.chosen(&talk, &theirs);
    let before = all(&talk);
    talk.act(|v| v.bring_from_file());
    talk.act(|v| v.use_file());
    assert_eq!(talk.done(), "Settings loaded from file");
    let mut fits = theirs.clone();
    fits.settings.mice.remove(&model);
    assert_eq!(all(&talk), fits);
    talk.act(|v| v.undo());
    assert_eq!(all(&talk), before);
    talk.act(|v| v.redo());
    assert_eq!(all(&talk), fits);
}

#[test]
fn if_the_service_cannot_do_it_nothing_is_claimed() {
    let mut talk = in_settings();
    let folder = Folder::new();
    folder.chosen(&talk, &theirs());
    let before = all(&talk);
    talk.act(|v| v.bring_from_file());
    talk.service.is_late.set(true);
    talk.act(|v| v.use_file());
    let to = talk.service.take_last();
    assert!(matches!(to, Request::BringIn(_)), "{to:?}");
    talk.service.is_late.set(false);
    let answer = News::Answer {
        to,
        result: Err(Error::Failed("The disk is full.".into())),
        now: Some(Ok(talk.service.look())),
    };
    talk.view.hear(answer, 0);
    talk.settle();
    assert_eq!(talk.view.said(), "Not changed: The disk is full.");
    assert_eq!(talk.view.settings(), &before.settings);
    // The change from before.
    talk.act(|v| v.undo());
    assert!(all(&talk).settings.on_screen);
}

#[test]
fn a_file_that_cannot_be_used_or_is_not_wanted() {
    let mut talk = in_settings();
    let folder = Folder::new();
    let before = all(&talk);
    let path = folder.chosen(&talk, &theirs());
    talk.act(|v| v.bring_from_file());
    talk.act(|v| v.leave_file());
    assert_eq!(file(&talk), OneFile::default());
    talk.act(|v| v.use_file());
    assert_eq!(all(&talk), before);
    // Another page is a no as well.
    talk.act(|v| v.bring_from_file());
    talk.act(|v| v.open_card(0));
    talk.act(|v| v.show_settings());
    talk.act(|v| v.use_file());
    assert_eq!(all(&talk), before);

    fs::write(&path, "nonsense").unwrap();
    talk.act(|v| v.bring_from_file());
    let why = "This is not a file with settings of Ratonera.".to_owned();
    assert_eq!(file(&talk).said, Some(Err(why)));
    assert_eq!(file(&talk).question(), None);

    *talk.service.chosen.borrow_mut() = Ok(None);
    talk.act(|v| v.bring_from_file());
    assert_eq!(file(&talk), OneFile::default());

    // Those that are there already.
    folder.chosen(&talk, &before);
    talk.act(|v| v.bring_from_file());
    talk.act(|v| v.use_file());
    assert_eq!(talk.view.said(), "Your settings are already the same");
    assert_eq!(all(&talk), before);
}

/// The window of the desktop is another one, and this one goes on meanwhile.
#[test]
fn the_person_does_something_else_while_they_choose() {
    let mut talk = in_settings();
    let folder = Folder::new();
    let path = folder.chosen(&talk, &theirs());
    talk.service.is_late.set(true);
    talk.act(|v| v.bring_from_file());
    talk.act(|v| v.save_to_file());
    assert!(talk.view.said().contains("already open"));
    talk.act(|v| v.close());
    talk.service.is_late.set(false);
    talk.settle();
    // They have chosen one, so it is about this now.
    assert!(file(&talk).question().is_some());
    assert_eq!(talk.service.asked.borrow().len(), 3, "one window");

    talk.service.is_late.set(true);
    talk.act(|v| v.save_to_file());
    talk.act(|v| v.close());
    talk.service.is_late.set(false);
    talk.settle();
    assert_eq!(talk.view.panel(), &Panel::Closed);
    let saved = format!("Saved as {}", path.display());
    assert_eq!(file(&talk).said, Some(Ok(saved)));
    assert_eq!(
        AllSettings::parse(&fs::read_to_string(&path).unwrap(), None).unwrap(),
        all(&talk)
    );
}

/// Then the question would take the place of what they do, so they hear of it.
#[test]
fn another_panel_is_open_when_the_file_comes() {
    let folder = Folder::new();
    for has_dialog in [true, false] {
        let mut talk = in_settings();
        folder.chosen(&talk, &theirs());
        if !has_dialog {
            *talk.service.chosen.borrow_mut() = Err(Error::Failed("There is none.".into()));
        }
        let before = all(&talk);
        talk.service.is_late.set(true);
        talk.act(|v| v.bring_from_file());
        talk.act(|v| v.close());
        talk.act(|v| v.open_card(0));
        talk.act(|v| v.show_pointer_options());
        let panel = talk.view.panel().clone();
        talk.service.is_late.set(false);
        talk.settle();
        assert_eq!(talk.view.panel(), &panel);
        let said = talk.view.said();
        assert!(said.contains("in Settings"), "{has_dialog}: {said:?}");
        assert_eq!(all(&talk), before);
    }
}

#[test]
fn a_desktop_without_a_window_to_choose_a_file() {
    let mut talk = in_settings();
    let folder = Folder::new();
    let none = Error::Failed("There is none.".into());
    *talk.service.chosen.borrow_mut() = Err(none);
    talk.act(|v| v.save_to_file());
    let begins = format!("{DOWNLOADS}/{FILE_NAME}");
    assert_eq!(file(&talk).typed.unwrap().1, begins);
    let path = folder.0.join("mine.toml");
    let saves = |talk: &mut Talk, path: &str| {
        talk.act(|v| v.typing(Field::Path, path));
        talk.act(|v| v.go_on());
        talk.act(|v| v.use_path());
    };
    saves(&mut talk, "mine.toml");
    let why = file(&talk).said.unwrap().unwrap_err();
    assert_eq!(why, "The path has to begin with / or ~.");
    assert!(file(&talk).typed.is_some(), "it can be corrected");
    let place = path.display().to_string();
    saves(&mut talk, &place);
    assert_eq!(file(&talk).said, Some(Ok(format!("Saved as {place}"))));
    assert_eq!(
        AllSettings::parse(&fs::read_to_string(&path).unwrap(), None).unwrap(),
        all(&talk)
    );
    // Many people click twice, before the answer or after it.
    talk.act(|v| v.use_path());
    assert_eq!(file(&talk).said, Some(Ok(format!("Saved as {place}"))));
    fs::remove_file(&path).unwrap();
    talk.act(|v| v.save_to_file());
    talk.act(|v| v.typing(Field::Path, &place));
    talk.act(|v| v.go_on());
    talk.service.is_late.set(true);
    talk.act(|v| v.use_path());
    talk.act(|v| v.use_path());
    talk.service.is_late.set(false);
    talk.settle();
    assert_eq!(file(&talk).said, Some(Ok(format!("Saved as {place}"))));
    // Nobody has asked whether it may be replaced.
    talk.act(|v| v.save_to_file());
    saves(&mut talk, &place);
    let why = file(&talk).said.unwrap().unwrap_err();
    assert!(why.contains("a file with this name already"), "{why}");

    fs::write(&path, theirs().text(None)).unwrap();
    talk.act(|v| v.bring_from_file());
    saves(&mut talk, &place);
    talk.act(|v| v.use_file());
    assert_eq!(all(&talk), theirs());
}

#[test]
fn what_is_shown_on_the_screen_is_switched() {
    let mut talk = in_settings();
    assert!(!talk.service.saved().on_screen);
    talk.act(|v| v.switch_on_screen());
    assert!(talk.service.saved().on_screen);
    talk.act(|v| v.undo());
    assert!(!talk.service.saved().on_screen);
    let said = "Undone";
    assert_eq!(talk.done(), said);
}
