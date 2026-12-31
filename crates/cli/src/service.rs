//! `ratonera status`, `profile`, `pause`, `touchpad`, `save` and `load`: what the running service says,
//! and the few things to tell it. Everything else belongs to the window.
use ratonera_ipc::{
    DescribedBy, Error, Fix, Link, MouseState, RULES, Result, Session, SharedMouse, State,
    TouchpadSettings, TouchpadState, Trouble, Why,
};
use ratonera_model::ipc::{Battery, BatteryLevel, Topic};
use ratonera_model::{SharedProfile, printable};
use std::path::Path;

/// For whoever needs the mouse for himself.
pub const STOP_IT: &str = "Ratonera's service is running, and two at once cannot have the mouse. When it ends it puts the \
     mouse back as it was:\n  systemctl --user stop ratonerad\n\
     To give a mouse back for good, use the window of Ratonera.";

const RESTART: &str = "systemctl --user restart ratonerad";

/// What went wrong, and what to do.
pub fn advice(e: &Error) -> String {
    match e {
        Error::NotRunning => {
            format!("{e}. To start it, open its window, or run: systemctl --user start ratonerad")
        }
        Error::OtherVersion(version) => format!(
            "Ratonera was updated from {version} to {}. To finish, run: {RESTART}",
            env!("CARGO_PKG_VERSION")
        ),
        Error::Failed(_) => format!("{e} If this continues, run: {RESTART}"),
        _ => e.to_string(),
    }
}

/// It has taken over the buttons of one.
pub fn has_a_mouse(state: &State) -> bool {
    state
        .mice
        .iter()
        .any(|m| m.in_use.is_some() && !m.simulated)
}

pub fn status(service: &dyn Session, say: &mut dyn FnMut(&str)) -> Result<()> {
    // First: the service reads a file that was changed by hand only when it is asked for the settings,
    // and the state is that of what it has read.
    let settings = service.settings()?.1;
    let state = service.state()?;
    if state.mice.is_empty() {
        say("No mouse connected");
    }
    if state.paused {
        say("Ratonera is paused. To resume: ratonera resume");
    } else if state.mice.iter().any(|m| m.configured) {
        let id = &state.profile.id;
        let name = settings.profile(id).map_or(id.as_str(), |p| &p.name);
        say(&format!("Profile: {name}{}", because(&state.profile.why)));
    }
    for mouse in &state.mice {
        let simulated = if mouse.simulated { " (simulated)" } else { "" };
        say(&format!("{}{simulated}", mouse.mouse.name));
        say(&format!("  {}", how_it_is(mouse, state.paused)));
        if let Some(dpi) = mouse.speed.dpi {
            say(&format!("  DPI: {dpi}"));
        }
        if let Some(hz) = mouse.report_rate_hz {
            say(&format!("  Polling rate: {hz} Hz"));
        }
        if mouse.configured && !state.paused {
            let settings = service.settings()?.1;
            let own = settings.mouse_profile(&mouse.mouse.model(), &state.profile.id);
            if let Some(key) = own.hold_key {
                let name = state.key_to_hold.name(key);
                let problem = state.key_to_hold.problem(key);
                let why = problem.map_or(String::new(), |(why, _)| format!(". {why}"));
                say(&format!("  Key to hold for second actions: {name}{why}"));
            }
        }
        if let Some(battery) = &mouse.battery {
            say(&format!("  Battery: {}", charge(battery)));
        }
        if let DescribedBy::Person {
            file,
            replaces_ours,
        } = &mouse.described_by
        {
            let instead = match replaces_ours {
                true => " (replaces the built-in layout)",
                false => "",
            };
            say(&format!("  Custom layout: {file}{instead}"));
        }
        for what in &mouse.unavailable {
            let about = match what.about {
                Topic::Buttons => "Buttons",
                Topic::Speed => "Pointer speed",
                Topic::Lights => "Lighting",
            };
            say(&format!("  {about} not available: {}", what.why));
        }
        for trouble in &mouse.troubles {
            say(&format!("  {}", explain(trouble)));
        }
        if let Some(rule) = &mouse.rule {
            say(&format!(
                "  To allow it, once, for this model only:\n    echo '{rule}' | sudo tee -a {RULES}\n    \
                 sudo udevadm control --reload\n  Then unplug the mouse and plug it in again."
            ));
        }
    }
    for touchpad in &state.touchpads {
        let desktop = &touchpad.desktop;
        say(&name_of_touchpad(touchpad));
        say(&if touchpad.is_on {
            format!("  On. {desktop} keeps its settings")
        } else {
            "  Off. To turn it on: ratonera touchpad on".to_string()
        });
        if touchpad.not_taken {
            say("  It did not accept the last change");
        }
        if is_changed(touchpad) {
            say(
                "  Changed by Ratonera. To restore the original settings: ratonera touchpad restore",
            );
        }
    }
    if let Some(why) = &state.no_touchpads {
        say(why);
    }
    for trouble in &state.troubles {
        say(&explain(trouble));
    }
    if let Some(why) = &state.no_automatic_profiles {
        say(why);
    }
    match state.starts_with_system {
        Some(true) => say("Start when the computer turns on: on"),
        Some(false) => say("Start when the computer turns on: off"),
        None => {}
    }
    if let Some(by_hand) = &state.start_by_hand {
        say(&by_hand.why);
        for line in &by_hand.lines {
            say(&format!("  {}: {}", line.desktop, line.line));
        }
    }
    Ok(())
}

fn how_it_is(mouse: &MouseState, is_paused: bool) -> &'static str {
    match (mouse.link, mouse.configured && !is_paused) {
        (Link::Away, _) => "Disconnected",
        (Link::NoPermission, _) => "No permission",
        (Link::AsksFirst, _) => "Not enabled",
        (Link::Connected, false) => "Connected, with its own settings",
        (Link::Connected, true) => "Connected, with your settings",
    }
}

fn because(why: &Why) -> String {
    match why {
        Why::Usual => String::new(),
        Why::Program(name) => format!(" (automatic, {name})"),
        Why::ByHand => " (chosen by you)".into(),
    }
}

fn charge(battery: &Battery) -> String {
    let much = match (battery.percent, battery.level) {
        (Some(percent), _) => format!("{percent}%"),
        (None, Some(level)) => match level {
            BatteryLevel::Critical => "almost empty",
            BatteryLevel::Low => "low",
            BatteryLevel::Good => "good",
            BatteryLevel::Full => "full",
        }
        .into(),
        (None, None) => "unknown".into(),
    };
    if battery.charging {
        format!("{much}, charging")
    } else {
        much
    }
}

fn explain(trouble: &Trouble) -> String {
    let advice = match trouble.fix {
        Some(Fix::GivePermission) => crate::permission(),
        _ => trouble.advice.clone(),
    };
    let found = trouble.found.trim_end_matches('.');
    match advice.as_str() {
        "" => found.into(),
        advice => format!("{found}. {advice}"),
    }
}

/// Each mouse that the person has added. Shows it, or saves it in this folder.
pub fn share(
    service: &dyn Session,
    folder: Option<&Path>,
    say: &mut dyn FnMut(&str),
) -> Result<()> {
    let mut files: Vec<SharedMouse> = vec![];
    for mouse in service.state()?.mice {
        if let DescribedBy::Person { .. } = mouse.described_by {
            let shared = service.share_mouse(mouse.key)?;
            // Two of one model have one file.
            if !files.contains(&shared) {
                files.push(shared);
            }
        }
    }
    let Some(last) = files.last() else {
        let why = "No connected mouse has a custom layout.";
        return Err(Error::Refused(why.into()));
    };
    for shared in &files {
        match folder {
            None => say(&format!("{}:\n\n{}", shared.file, shared.text)),
            Some(folder) => {
                let saved = shared.save(folder);
                let saved = saved
                    .map_err(|e| Error::Failed(format!("{} was not saved: {e}.", shared.file)))?;
                say(&format!("Saved: {}", saved.display()));
            }
        }
    }
    say(&last.how);
    Ok(())
}

/// All settings into one file. One that is there stays.
pub fn save(service: &dyn Session, file: &Path, say: &mut dyn FnMut(&str)) -> Result<()> {
    let all = service.all_settings()?;
    ratonera_ipc::save_settings(service, file, false).map_err(Error::Refused)?;
    say(&format!(
        "Saved: {}",
        printable(&file.display().to_string())
    ));
    say(&all.inside());
    Ok(())
}

/// Says what is in such a file. `yes`: and uses it.
pub fn load(
    service: &dyn Session,
    file: &Path,
    yes: bool,
    say: &mut dyn FnMut(&str),
) -> Result<()> {
    let all = ratonera_ipc::read_settings(service, file).map_err(Error::Refused)?;
    say(&format!("In this file: {}", all.inside()));
    all.warning().iter().for_each(|warning| say(warning));
    if yes {
        let kept = service.bring_in(all)?;
        say("Settings loaded from the file. To undo:");
        say(&to_bring(kept.as_ref()));
    } else {
        say("Nothing has changed. To load these settings:");
        say(&to_bring(file));
    }
    Ok(())
}

/// The command, as somebody can copy it. A stranger may have given the file its name.
fn to_bring(file: &Path) -> String {
    match file.to_str().filter(|name| printable(name) == **name) {
        Some(name) => {
            let quoted = name.replace('\'', r"'\''");
            format!("  ratonera load '{quoted}' --yes")
        }
        None => "  ratonera load <file> --yes   (its name cannot be shown here)".into(),
    }
}

/// They are the same for all mice.
pub fn profiles(service: &dyn Session, say: &mut dyn FnMut(&str)) -> Result<()> {
    let active = service.state()?.profile;
    for profile in service.settings()?.1.profiles {
        let (mark, why) = match profile.id == active.id {
            true => ("*", because(&active.why)),
            false => (" ", String::new()),
        };
        say(&format!("{mark} {}{why}", profile.name));
    }
    Ok(())
}

/// For all mice. `None`: the program in front decides again.
pub fn choose(service: &dyn Session, name: Option<&str>, say: &mut dyn FnMut(&str)) -> Result<()> {
    let Some(name) = name else {
        service.choose_profile(None)?;
        say("Switch profiles automatically: on");
        return Ok(());
    };
    let profiles = service.settings()?.1.profiles;
    let same = |p: &&SharedProfile| p.name.to_lowercase() == name.to_lowercase();
    let Some(found) = profiles.iter().find(same) else {
        return Err(Error::Refused(format!(
            "There is no profile called \"{name}\". See: ratonera profile"
        )));
    };
    service.choose_profile(Some(&found.id))?;
    say(&format!("Profile: {}", found.name));
    Ok(())
}

pub fn pause(service: &dyn Session, on: bool, say: &mut dyn FnMut(&str)) -> Result<()> {
    if on {
        service.pause()?;
        say("Ratonera is paused until the next login. To resume: ratonera resume");
    } else {
        service.resume()?;
        say("Resumed");
    }
    Ok(())
}

fn name_of_touchpad(touchpad: &TouchpadState) -> String {
    match touchpad.name.as_str() {
        "" => "Touchpad".into(),
        name => format!("Touchpad ({name})"),
    }
}

fn is_changed(touchpad: &TouchpadState) -> bool {
    touchpad.before != TouchpadSettings::default()
}

/// Not empty.
fn touchpads(service: &dyn Session) -> Result<Vec<TouchpadState>> {
    let state = service.state()?;
    if state.touchpads.is_empty() {
        let why = state.no_touchpads;
        let why = why.unwrap_or_else(|| "No touchpad connected.".into());
        return Err(Error::Refused(why));
    }
    Ok(state.touchpads)
}

/// For a person with only a keyboard. All of them, because nobody can point at one. KDE does not
/// tell when the touchpad key is pressed, so what the state says is no reason to leave one out.
pub fn touchpad_on(service: &dyn Session, say: &mut dyn FnMut(&str)) -> Result<()> {
    for touchpad in touchpads(service)? {
        service.fix(Fix::TouchpadOn(touchpad.key))?;
        say(&format!(
            "{}: {} was asked to turn it on. To check: ratonera status",
            name_of_touchpad(&touchpad),
            touchpad.desktop
        ));
    }
    Ok(())
}

/// "Restore original settings", for all of them. The service shows a change at once and hears later
/// whether the desktop has taken it, so nothing here can say that it is done.
pub fn restore_touchpad(service: &dyn Session, say: &mut dyn FnMut(&str)) -> Result<()> {
    for touchpad in touchpads(service)? {
        let name = name_of_touchpad(&touchpad);
        if is_changed(&touchpad) {
            service.set_touchpad(touchpad.key, touchpad.before)?;
            say(&format!(
                "{name}: {} was asked to restore the original settings. To check: ratonera status",
                touchpad.desktop
            ));
        } else {
            say(&format!("{name}: nothing to restore"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratonera_ipc::Host;
    use ratonera_ipc::fake::{self, FakeHost};
    use ratonera_ipc::{ByHand, KeyToHold, Line};
    use ratonera_model::{Action, BTN_LEFT, ButtonId, DESKTOP, DescribedButton, Description};

    fn said(
        act: impl Fn(&dyn Session, &mut dyn FnMut(&str)) -> Result<()>,
        on: &dyn Session,
    ) -> String {
        let mut text = String::new();
        act(on, &mut |line| text += &format!("{line}\n")).unwrap();
        text
    }

    /// "Desktop" and "Game". The back button of the first of two mice is switched off.
    fn with_profiles() -> (FakeHost, Box<dyn Session>) {
        let host = FakeHost::with_two_mice();
        let service = host.connect(Box::new(|_| {}));
        let model = service.state().unwrap().mice[0].mouse.model();
        let (revision, mut settings) = service.settings().unwrap();
        settings.profiles.push(SharedProfile {
            id: "game-1".into(),
            name: "Game".into(),
            apps: vec!["factorio".into()],
        });
        let desktop = settings.change(&model, &DESKTOP);
        let back = ButtonId::Named("back".into());
        desktop.buttons.insert(back, Action::Disabled);
        service.set_settings(revision, settings).unwrap();
        (host, service)
    }

    #[test]
    fn what_the_status_says() {
        let (host, service) = with_profiles();
        host.in_front("factorio", "Factorio");
        host.pass(ratonera_ipc::PREVIEW);
        let text = said(status, &*service);
        assert!(
            text.contains("Logitech G502 X PLUS (simulated)\n"),
            "{text}"
        );
        assert!(
            text.contains("Profile: Game (automatic, Factorio)\n"),
            "{text}"
        );
        assert!(
            text.contains("Connected, with its own settings\n"),
            "{text}"
        );
        let model = service.state().unwrap().mice[0].mouse.model();
        let (revision, mut settings) = service.settings().unwrap();
        settings.change(&model, &DESKTOP).hold_key = Some(66);
        service.set_settings(revision, settings).unwrap();
        host.edit_general(|s| s.key_to_hold = KeyToHold::Refused);
        let text = said(status, &*service);
        let line = "  Key to hold for second actions: F8. Not allowed\n";
        assert!(text.contains(line), "{text}");
        said(|s, say| pause(s, true, say), &*service);
        let paused = said(status, &*service);
        assert!(paused.starts_with("Ratonera is paused"), "{paused}");
        assert!(!paused.contains("Profile:"));
        assert!(paused.contains("ratonera resume\n"), "{paused}");
        said(|s, say| pause(s, false, say), &*service);
        assert!(!said(status, &*service).contains("paused"));
        let key = service.state().unwrap().mice[0].key;
        host.edit(key, |mouse| {
            mouse.link = Link::NoPermission;
            mouse.troubles = vec![Trouble {
                found: "Ratonera needs permission to use this mouse".into(),
                advice: "It asks for your password.".into(),
                fix: Some(Fix::GivePermission),
            }];
        });
        // Here nobody can ask for a password.
        let text = said(status, &*service);
        assert!(
            text.contains("use this mouse. To allow it, once: open a terminal"),
            "{text}"
        );
    }

    #[test]
    fn a_mouse_that_was_added() {
        let (host, service) = with_profiles();
        let none = share(&*service, None, &mut |_| {}).unwrap_err();
        assert!(advice(&none).starts_with("No connected mouse has"));
        let mouse = service.state().unwrap().mice.remove(1);
        let left = DescribedButton {
            button: ButtonId::Linux(BTN_LEFT),
            label: "Left".into(),
            hint: None,
            at: [0.5, 0.5],
        };
        let description = Description {
            name: "ACME One".into(),
            buttons: vec![left],
        };
        service.add_mouse(mouse.key, description).unwrap();
        let text = said(status, &*service);
        assert!(text.contains("ACME One (simulated)\n"), "{text}");
        assert!(text.contains("  Custom layout: /"), "{text}");
        assert!(!text.contains("built-in"), "{text}");
        let text = said(|s, say| share(s, None, say), &*service);
        assert!(text.starts_with("acme-one.toml:\n\nschema = 1\n"), "{text}");
        assert!(text.contains("Nothing is sent by itself."), "{text}");

        let folder = ratonera_sim::temp::folder("share");
        let to = |s: &dyn Session, say: &mut dyn FnMut(&str)| share(s, Some(&folder), say);
        let text = said(to, &*service);
        let file = folder.join("acme-one.toml");
        assert!(
            text.contains(&format!("Saved: {}\n", file.display())),
            "{text}"
        );
        assert!(ratonera_daemon::own_files::read(&file).is_ok());
        std::fs::remove_dir_all(&folder).unwrap();

        // One that Linux takes for a keyboard, after the person has agreed.
        let rule = ratonera_model::device::rule("1234:5679");
        host.edit(mouse.key, |mouse| {
            mouse.link = Link::NoPermission;
            mouse.rule = Some(rule.clone());
        });
        let text = said(status, &*service);
        let line = format!("echo '{rule}' | sudo tee -a {RULES}\n");
        assert!(text.contains(&line), "{text}");
    }

    #[test]
    fn all_settings_in_one_file() {
        let (_host, service) = with_profiles();
        let mine = service.all_settings().unwrap();
        let folder = ratonera_sim::temp::folder("one-file");
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("mine.toml");
        let saves = |s: &dyn Session, say: &mut dyn FnMut(&str)| save(s, &file, say);
        let text = said(saves, &*service);
        let wanted = format!(
            "Saved: {}\n2 profiles (Desktop, Game), no macros and settings for 1 mouse.\n",
            file.display()
        );
        assert_eq!(text, wanted);
        assert!(advice(&saves(&*service, &mut |_| {}).unwrap_err()).contains("already"));

        let (revision, _) = service.settings().unwrap();
        service.set_settings(revision, Default::default()).unwrap();
        let brings = |yes| {
            let file = &file;
            move |s: &dyn Session, say: &mut dyn FnMut(&str)| load(s, file, yes, say)
        };
        let text = said(brings(false), &*service);
        assert!(text.contains("In this file: 2 profiles") && text.contains("Nothing has changed"));
        assert_ne!(service.all_settings().unwrap(), mine);
        let text = said(brings(true), &*service);
        assert!(text.ends_with("/before.toml' --yes\n"), "{text}");
        assert_eq!(service.all_settings().unwrap(), mine);

        // A stranger's.
        let mut theirs = mine.clone();
        let program = "/bin/sh".into();
        let args = vec!["-c".into(), "something".into()];
        let part = theirs.settings.change("usb-dead-beef", &DESKTOP);
        let action = Action::Launch { program, args };
        part.buttons.insert("back".into(), action);
        std::fs::write(&file, theirs.text(None)).unwrap();
        let text = said(brings(false), &*service);
        assert!(
            text.contains("starts an app (/bin/sh -c something)."),
            "{text}"
        );
        std::fs::write(&file, "nonsense").unwrap();
        let why = advice(&brings(true)(&*service, &mut |_| {}).unwrap_err());
        assert_eq!(why, "This is not a file with settings of Ratonera.");
        std::fs::remove_dir_all(&folder).unwrap();
    }

    /// The person copies the line from here into a shell.
    #[test]
    fn a_file_whose_name_is_a_command() {
        let (_host, service) = with_profiles();
        let folder = ratonera_sim::temp::folder("one-file-name");
        std::fs::create_dir_all(&folder).unwrap();
        let text = service.settings_text().unwrap();
        let file = folder.join("mouse';touch PWNED;'.toml");
        std::fs::write(&file, &text).unwrap();
        let look = said(|s, say| load(s, &file, false, say), &*service);
        let line = look.lines().last().unwrap().trim();
        let shell = std::process::Command::new("sh")
            .args([
                "-c",
                &format!("ratonera() {{ printf '%s\\n' \"$@\"; }}; {line}"),
            ])
            .current_dir(&folder)
            .output()
            .unwrap();
        let wanted = format!("load\n{}\n--yes\n", file.display());
        assert_eq!(String::from_utf8(shell.stdout).unwrap(), wanted, "{line}");
        assert!(!folder.join("PWNED").exists());

        // What a terminal obeys is not shown to it, and a line without it would name another file.
        let file = folder.join("a\u{1b}[2J\nb.toml");
        std::fs::write(&file, &text).unwrap();
        let look = said(|s, say| load(s, &file, false, say), &*service);
        assert!(!look.contains(['\u{1b}', '\'']), "{look:?}");
        assert!(look.contains("--yes"), "{look:?}");
        std::fs::remove_file(&file).unwrap();
        let gone = load(&*service, &file, false, &mut |_| {}).unwrap_err();
        assert!(!advice(&gone).contains('\u{1b}'), "{gone:?}");
        std::fs::remove_dir_all(&folder).unwrap();
    }

    /// The first settings of somebody who writes them by hand, or brings the file along.
    #[test]
    fn the_status_notices_a_new_file() {
        let (other, with) = with_profiles();
        let settings = with.settings().unwrap().1;
        drop(other);
        let host = FakeHost::with_two_mice();
        let service = host.connect(Box::new(|_| {}));
        assert!(!said(status, &*service).contains("with your settings"));
        host.edit_file(settings);
        let text = said(status, &*service);
        assert!(text.contains("with your settings"), "{text}");
        assert!(text.contains("Profile: Desktop\n"), "{text}");
    }

    /// Sway and i3 have no switch for it, so people come here for their line.
    #[test]
    fn how_to_start_it_by_hand() {
        let (host, service) = with_profiles();
        let without = said(status, &*service);
        assert!(without.contains("Start when the computer turns on: off"));
        host.edit_general(|state| {
            state.starts_with_system = None;
            let line = |desktop: &str, line: &str| Line {
                desktop: desktop.into(),
                line: line.into(),
            };
            state.start_by_hand = Some(ByHand {
                why: "One line does it.".into(),
                lines: vec![
                    line("Sway", "exec one"),
                    line("Hyprland", "exec-once = one"),
                ],
            });
        });
        let text = said(status, &*service);
        let wanted = "One line does it.\n  Sway: exec one\n  Hyprland: exec-once = one\n";
        assert!(text.ends_with(wanted), "{text}");
    }

    #[test]
    fn a_profile_by_its_name() {
        let (_host, service) = with_profiles();
        let usual = "* Desktop\n  Game\n";
        assert_eq!(said(profiles, &*service), usual);
        let game = |s: &dyn Session, say: &mut dyn FnMut(&str)| choose(s, Some("game"), say);
        assert_eq!(said(game, &*service), "Profile: Game\n");
        let chosen = "  Desktop\n* Game (chosen by you)\n";
        assert_eq!(said(profiles, &*service), chosen);
        said(|s, say| choose(s, None, say), &*service);
        assert_eq!(said(profiles, &*service), usual);
        let none = choose(&*service, Some("nonsense"), &mut |_| {}).unwrap_err();
        assert!(advice(&none).starts_with("There is no profile called"));
    }

    #[test]
    fn touchpads_from_the_keyboard() {
        let host = FakeHost::with_two_mice();
        let service = host.connect(Box::new(|_| {}));
        assert!(!said(status, &*service).contains("Touchpad"));
        for command in [touchpad_on, restore_touchpad] {
            let none = command(&*service, &mut |_| {}).unwrap_err();
            assert_eq!(advice(&none), "No touchpad connected.");
        }
        host.edit_general(|state| state.no_touchpads = Some("Not on this desktop.".into()));
        let none = touchpad_on(&*service, &mut |_| {}).unwrap_err();
        assert_eq!(advice(&none), "Not on this desktop.");
        assert!(said(status, &*service).contains("\nNot on this desktop.\n"));

        host.edit_general(|state| state.no_touchpads = None);
        let key = host.plug_touchpad(fake::kde_touchpad());
        let own = host.in_desktop(key).unwrap();
        let text = said(status, &*service);
        assert!(text.contains("  On. KDE keeps its settings\n"), "{text}");
        assert!(!text.contains("touchpad restore"), "{text}");
        let text = said(restore_touchpad, &*service);
        assert!(text.ends_with("nothing to restore\n"), "{text}");

        let wanted = TouchpadSettings {
            speed: Some(7),
            tap_to_click: Some(false),
            ..TouchpadSettings::default()
        };
        service.set_touchpad(key, wanted).unwrap();
        assert!(said(status, &*service).contains("ratonera touchpad restore\n"));
        // The service has only passed it on, and the desktop may not take it.
        host.takes_changes(key, false);
        let text = said(restore_touchpad, &*service);
        assert!(text.contains(": KDE was asked to restore the original settings."));
        assert!(text.ends_with("To check: ratonera status\n"), "{text}");
        let text = said(status, &*service);
        assert!(text.contains("  It did not accept the last change\n"));
        assert!(text.contains("ratonera touchpad restore\n"), "{text}");
        host.takes_changes(key, true);
        said(restore_touchpad, &*service);
        assert!(!said(status, &*service).contains("touchpad restore"));
        assert_eq!(host.in_desktop(key).unwrap(), own);

        // With its key. On KDE the service has not heard of it.
        host.change_in_desktop(key, |t| t.is_on = false);
        said(touchpad_on, &*service);
        assert!(host.in_desktop(key).unwrap().is_on);
        host.change_in_desktop(key, |t| t.is_on = false);
        service.look_at_desktop().unwrap();
        assert!(said(status, &*service).contains("ratonera touchpad on\n"));
    }

    #[test]
    fn what_to_do_after_an_update() {
        let text = advice(&Error::OtherVersion("0.0.1".into()));
        assert!(
            text.contains("from 0.0.1") && text.ends_with(RESTART),
            "{text}"
        );
    }
}
