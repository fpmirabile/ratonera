//! All that a person has set, in one file: to take it to another computer, or to begin again. It
//! has the settings and the person's own device files. What belongs to this computer is not in
//! it: folders of the person, serial numbers, what the desktop had before, what was agreed to.
use crate::{Action, DeviceSpec, Problems, SETTINGS_VERSION, Settings, printable};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Of the file, not of the settings in it.
const VERSION: u32 = 1;
/// In the place of the person's own folder, whose name is often their own. See `with_mark`.
const HOME: &str = "$HOME";
/// Of names or commands in one sentence.
const NAMED: usize = 3;

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AllSettings {
    pub settings: Settings,
    pub own_files: Vec<DeviceSpec>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct InFile {
    ratonera: u32,
    settings: Settings,
    #[serde(default)]
    own_files: Vec<DeviceSpec>,
}

impl AllSettings {
    /// Of the file. All that the bus carries fits: only macros can be so long, and they take twice as
    /// much here as there. Not more, because reading takes up to two hundred times the memory.
    pub const MAX_BYTES: usize = 5 * 512 * 1024;

    /// The file. `home` is the person's folder, which is not named in it.
    pub fn text(&self, home: Option<&Path>) -> String {
        let mut settings = self.settings.clone();
        let home = home.and_then(folder);
        for word in commands(&mut settings).flatten() {
            *word = with_mark(word, home);
        }
        let file = InFile {
            ratonera: VERSION,
            settings,
            own_files: self.own_files.clone(),
        };
        let text = toml::to_string(&file).expect("settings are valid TOML");
        format!(
            "# All settings of Ratonera. To use them: \"Load...\" in its Settings, or\n\
             # ratonera load <this file>\n{text}"
        )
    }

    /// Or why it cannot be used, in one sentence. Whoever made the file may be a stranger.
    pub fn parse(text: &str, home: Option<&Path>) -> Result<Self, String> {
        let not_ours = || "This is not a file with settings of Ratonera.".to_owned();
        let wrong = |what: &str| format!("There is a mistake in this file: {what}.");
        if text.len() > Self::MAX_BYTES {
            return Err("This file is far too large.".into());
        }
        let table: toml::Table = text.parse().map_err(|_| not_ours())?;
        let version = table.get("ratonera").and_then(toml::Value::as_integer);
        let version = version.ok_or_else(not_ours)?;
        let settings = table.get("settings").and_then(|s| s.get("version"));
        let settings = settings.and_then(toml::Value::as_integer).unwrap_or(0);
        if version > i64::from(VERSION) || settings > i64::from(SETTINGS_VERSION) {
            return Err("This file is from a newer Ratonera. Install that one here first.".into());
        }
        let file: Result<InFile, _> = table.try_into();
        let file = file.map_err(|e| wrong(&short(e.message().trim_end_matches('.'))))?;
        let mut all = AllSettings {
            settings: file.settings,
            own_files: file.own_files,
        };
        let home = home.and_then(folder);
        for word in commands(&mut all.settings).flatten() {
            *word = without_mark(word, home);
        }
        all.check()
            .map_err(|Problems(all)| wrong(&short(&all[0])))?;
        Ok(all)
    }

    /// What a mouse cannot do is not in here: it is found out when the mouse is there.
    pub fn check(&self) -> Result<(), Problems> {
        self.settings.check()?;
        for (i, file) in self.own_files.iter().enumerate() {
            let problem = |what: &str| Problems(vec![format!("{}: {what}", file.name)]);
            file.check()?;
            if file.text().len() > DeviceSpec::MAX_BYTES {
                return Err(problem("its description is far too big"));
            }
            if file.has_anothers_id() {
                return Err(problem("its id belongs to another mouse"));
            }
            let mut others = self.own_files[..i].iter();
            if others.any(|o| o.id == file.id || o.matches.overlaps(&file.matches)) {
                return Err(problem("the mouse is described twice"));
            }
        }
        Ok(())
    }

    /// What somebody who takes these has afterwards.
    pub fn inside(&self) -> String {
        let Settings {
            profiles, macros, ..
        } = &self.settings;
        let names = profiles.iter().map(|p| p.name.as_str());
        let models = self.settings.mice.keys();
        let set = models.filter(|model| self.settings.config_of(model).is_some());
        let mut parts = vec![
            format!("{} ({})", count(profiles.len(), "profile"), some(names)),
            count(macros.len(), "macro"),
            format!("settings for {}", count_mice(set.count())),
        ];
        if !self.own_files.is_empty() {
            let names = self.own_files.iter().map(|f| f.name.as_str());
            let added = count_mice(self.own_files.len());
            parts.push(format!("{added} that you describe ({})", some(names)));
        }
        let last = parts.pop().unwrap_or_default();
        format!("{} and {last}.", parts.join(", "))
    }

    /// What it can do without being asked again. For a person who may have it from a stranger.
    pub fn warning(&self) -> Option<String> {
        let mut settings = self.settings.clone();
        let programs: Vec<_> = { commands(&mut settings) }
            .map(|words| {
                words
                    .map(|word| word.as_str())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect();
        let macros = self.settings.macros.len();
        let mut what = vec![];
        if !programs.is_empty() {
            let buttons = match programs.len() {
                1 => "a button that starts an app".into(),
                n => format!("{n} buttons that start apps"),
            };
            what.push(format!(
                "{buttons} ({})",
                some(programs.iter().map(|p| p.as_str()))
            ));
        }
        match macros {
            0 => {}
            1 => what.push("a macro, which types and clicks for you".into()),
            n => what.push(format!("{n} macros, which type and click for you")),
        }
        let what = (!what.is_empty()).then(|| what.join(" and "))?;
        Some(format!(
            "It has {what}. Take it only from somebody you trust."
        ))
    }
}

/// What the buttons start, each as the program and its arguments.
fn commands(settings: &mut Settings) -> impl Iterator<Item = impl Iterator<Item = &mut String>> {
    let parts = settings
        .mice
        .values_mut()
        .flat_map(|mouse| mouse.values_mut());
    let layers = parts.flat_map(|part| [&mut part.buttons, &mut part.shift_buttons]);
    layers
        .flat_map(|layer| layer.values_mut())
        .filter_map(|action| match action {
            Action::Launch { program, args } => Some(std::iter::once(program).chain(args)),
            // None left out with `_`: a new one could start something too.
            Action::Default
            | Action::Disabled
            | Action::Mouse { .. }
            | Action::Key { .. }
            | Action::Macro { .. }
            | Action::GShift
            | Action::DpiUp
            | Action::DpiDown
            | Action::DpiCycle
            | Action::DpiShift
            | Action::NextProfile
            | Action::SelectProfile { .. }
            | Action::MoveToScroll => None,
        })
}

/// `None` for one that is no person's own.
fn folder(home: &Path) -> Option<&str> {
    let home = home.to_str()?.trim_end_matches('/');
    (!home.is_empty()).then_some(home)
}

/// How a word is in the file: with `HOME` for the folder, and one `$` more where the person wrote the
/// same themselves. So there is only one way back.
fn with_mark(word: &str, home: Option<&str>) -> String {
    let mut out = String::new();
    let mut rest = word;
    while let Some(c) = rest.chars().next() {
        let before = &word[..word.len() - rest.len()];
        let after = home.and_then(|home| rest.strip_prefix(home));
        if let Some(after) = after.filter(|after| begins_here(before) && ends_here(after)) {
            out.push_str(HOME);
            rest = after;
            continue;
        }
        if rest.strip_prefix(HOME).is_some_and(ends_here) {
            out.push('$');
        }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// What `with_mark` has made of it, for the folder of this computer.
fn without_mark(word: &str, home: Option<&str>) -> String {
    let mut out = String::new();
    let mut rest = word;
    while let Some(at) = rest.find(HOME) {
        let (before, after) = (&rest[..at], &rest[at + HOME.len()..]);
        let own = before.strip_suffix('$').filter(|_| ends_here(after));
        out.push_str(own.unwrap_or(before));
        let is_folder = own.is_none() && ends_here(after);
        out.push_str(home.filter(|_| is_folder).unwrap_or(HOME));
        rest = after;
    }
    out + rest
}

/// A path that starts here is not the rest of another one, as in `/mnt/home/me`. It can follow an
/// option (`-I/home/me`) and the beginning of an address (`file:///home/me`).
fn begins_here(before: &str) -> bool {
    let is_part = |c: char| c.is_alphanumeric() || "-_./~$})".contains(c);
    let start = before.trim_end_matches(is_part);
    let part = &before[start.len()..];
    part.is_empty()
        || part.starts_with('-') && !part.contains(['/', '$', '}', ')'])
        || part == "//" && start.ends_with(':')
}

/// Not another name that only begins like this one.
fn ends_here(after: &str) -> bool {
    !after.starts_with(|c: char| c.is_alphanumeric() || "-_.".contains(c))
}

fn count(n: usize, what: &str) -> String {
    match n {
        0 => format!("no {what}s"),
        1 => format!("1 {what}"),
        n => format!("{n} {what}s"),
    }
}

fn count_mice(n: usize) -> String {
    match n {
        0 => "no mouse".into(),
        1 => "1 mouse".into(),
        n => format!("{n} mice"),
    }
}

fn some<'a>(names: impl Iterator<Item = &'a str>) -> String {
    let names: Vec<_> = names.map(short).collect();
    let more = names.len().saturating_sub(NAMED);
    let first = names[..names.len() - more].join(", ");
    match more {
        0 => first,
        n => format!("{first} and {n} more"),
    }
}

/// As it can be shown, whoever wrote it.
fn short(text: &str) -> String {
    const MOST: usize = 60;
    let text = printable(text);
    match text.char_indices().nth(MOST) {
        Some((end, _)) => format!("{}...", &text[..end]),
        None => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ButtonId, DESKTOP, Macro, MacroMode, MacroStep, SharedProfile};

    const HOME_HERE: &str = "/home/me";

    fn launch(program: &str, args: &[&str]) -> Action {
        Action::Launch {
            program: program.into(),
            args: args.iter().map(|a| a.to_string()).collect(),
        }
    }

    fn own_file() -> DeviceSpec {
        let text = include_str!("../../../devices/g502-x-plus.toml");
        let mut file = DeviceSpec::parse(text).unwrap();
        file.id = "acme-one".into();
        file.name = "ACME One".into();
        file.matches.usb = vec!["1234:5678".into()];
        file.matches.receiver.clear();
        file
    }

    fn all() -> AllSettings {
        let mut settings = Settings::default();
        settings.profiles.push(SharedProfile {
            id: "game".into(),
            name: "Game".into(),
            apps: vec!["game".into()],
        });
        settings.macros.push(Macro {
            id: "m".into(),
            name: "Greeting".into(),
            mode: MacroMode::Once,
            steps: vec![MacroStep::KeyDown { key: 30 }],
        });
        let part = settings.change("acme-one", &DESKTOP);
        let args = ["--log=/home/me/log", "/home/melissa/x", "/home/me"];
        let action = launch("/home/me/bin/game", &args);
        part.buttons.insert(ButtonId::Named("back".into()), action);
        part.buttons
            .insert(ButtonId::Named("dpi_up".into()), launch("kitty", &[]));
        AllSettings {
            settings,
            own_files: vec![own_file()],
        }
    }

    #[test]
    fn it_reads_what_it_writes() {
        let mut odd = all();
        let args = [
            "-c",
            "cd $HOME; echo $HOMEBREW_PREFIX $$HOME ${HOME}$HOME$HOME/x \\$HOME",
            "/mnt/home/me/x",
        ];
        let part = odd.settings.change("acme-one", &DESKTOP);
        part.buttons.insert("back".into(), launch("sh", &args));
        for all in [all(), odd, AllSettings::default()] {
            for home in [None, Some(HOME_HERE), Some("/home/me/"), Some("/")] {
                let home = home.map(Path::new);
                assert_eq!(AllSettings::parse(&all.text(home), home).unwrap(), all);
            }
        }
    }

    #[test]
    fn the_folder_of_the_person_is_not_named() {
        let text = all().text(Some(HOME_HERE.as_ref()));
        assert!(
            !text.contains("/home/me/") && !text.contains("/home/me\""),
            "{text}"
        );
        assert!(text.contains("/home/melissa/x"), "{text}");
        let there = AllSettings::parse(&text, Some("/home/you".as_ref())).unwrap();
        let part = &there.settings.mice["acme-one"][&DESKTOP];
        let args = ["--log=/home/you/log", "/home/melissa/x", "/home/you"];
        let action = launch("/home/you/bin/game", &args);
        assert_eq!(part.buttons[&ButtonId::Named("back".into())], action);
    }

    /// Of a mark in the file nobody can say any more what the person wrote, so each text has one way
    /// there and back.
    #[test]
    fn a_folder_is_only_replaced_where_it_is_one() {
        let [me, you] = [Some("/home/me"), Some("/home/you")];
        for (word, there) in [
            ("/home/me", "/home/you"),
            ("-I/home/me/x", "-I/home/you/x"),
            ("PATH=/bin:/home/me/bin", "PATH=/bin:/home/you/bin"),
            (
                "cat '/home/me/x' /home/me/y",
                "cat '/home/you/x' /home/you/y",
            ),
            ("file:///home/me/x", "file:///home/you/x"),
            ("/home/me.old", "/home/me.old"),
            ("/mnt/home/me/x", "/mnt/home/me/x"),
            ("/a disk/home/me/x", "/a disk/home/me/x"),
            ("$HOME/x", "$HOME/x"),
            ("$$HOME", "$$HOME"),
            ("$/home/me", "$/home/me"),
            ("$HOMES", "$HOMES"),
            ("${ROOT}/home/me", "${ROOT}/home/me"),
        ] {
            let text = with_mark(word, me);
            assert_eq!(without_mark(&text, me), word, "{text}");
            assert_eq!(without_mark(&text, you), there, "{text}");
            let text = with_mark(word, None);
            assert_eq!(without_mark(&text, you), word, "{text}");
        }
        let parts = ["$", "HOME", "/home/me", "/", "x", " ", "-"];
        let mut words = vec![String::new()];
        for _ in 0..5 {
            let longer = |word: &String| parts.map(|part| word.clone() + part);
            words = words.iter().flat_map(longer).collect();
            for word in &words {
                let text = with_mark(word, me);
                assert_eq!(&without_mark(&text, me), word, "{text}");
            }
        }
    }

    /// The service reads no larger one, and the mouse would have none.
    #[test]
    fn a_device_file_that_nobody_would_read() {
        let mut all = all();
        let ids = (0..8000).map(|n| format!("4321:{n:04x}"));
        all.own_files[0].matches.usb.extend(ids);
        let text = all.text(None);
        assert!(text.len() < AllSettings::MAX_BYTES);
        let why = AllSettings::parse(&text, None).unwrap_err();
        assert!(why.contains("ACME One") && why.contains("too big"), "{why}");
        let Problems(why) = all.check().unwrap_err();
        assert!(why[0].contains("too big"), "{why:?}");
    }

    #[test]
    fn a_file_that_cannot_be_used_says_why() {
        let good = all().text(None);
        let why = |text: &str| AllSettings::parse(text, None).unwrap_err();
        for not_ours in [
            "",
            "nonsense",
            "a = 1",
            "\u{0}\u{1}",
            &good[..good.len() / 2],
        ] {
            let why = why(not_ours);
            assert!(
                why.contains("not a file with") || why.contains("mistake"),
                "{why}"
            );
        }
        for (old, new, says) in [
            ("ratonera = 1", "ratonera = 2", "newer Ratonera"),
            ("version = 2", "version = 3", "newer Ratonera"),
            ("version = 2", "version = 1", "version must be 2"),
            (
                "auto_switch = true",
                "auto_switch = true\nx = 1",
                "unknown field",
            ),
            ("id = \"default\"", "id = \"other\"", "does not exist"),
            ("name = \"ACME One\"", "name = \"\"", "name needs"),
            ("id = \"acme-one\"", "id = \"../../x\"", "id may contain"),
            ("id = \"acme-one\"", "id = \"g502-x-plus\"", "another mouse"),
        ] {
            assert!(good.contains(old), "{old}\n{good}");
            let why = why(&good.replacen(old, new, 1));
            assert!(why.contains(says), "{why}");
            assert!(why.len() < 200 && !why.contains('\n'), "{why}");
        }
        let mut twice = all();
        twice.own_files.push(own_file());
        assert!(why(&twice.text(None)).contains("described twice"));
    }

    #[test]
    fn what_is_said_before_it_is_used() {
        let mut all = all();
        assert_eq!(
            all.inside(),
            "2 profiles (Desktop, Game), 1 macro, settings for 1 mouse and 1 mouse that you \
             describe (ACME One)."
        );
        let warning = all.warning().unwrap();
        assert!(
            warning.starts_with("It has 2 buttons that start apps (/home/me/bin/game --log="),
            "{warning}"
        );
        assert!(
            warning.contains(", kitty) and a macro, which types"),
            "{warning}"
        );
        // From somebody who would rather not be read.
        all.settings.profiles[1].name = format!("\u{202e}\n{}", "x".repeat(500));
        assert!(!all.inside().contains(['\u{202e}', '\n']) && all.inside().len() < 300);
        for n in 0..5 {
            let mut more = all.settings.profiles[1].clone();
            more.id = n.to_string().into();
            all.settings.profiles.push(more);
        }
        assert!(all.inside().contains("... and 4 more)"), "{}", all.inside());
        let nothing = AllSettings::default();
        assert_eq!(
            nothing.inside(),
            "1 profile (Desktop), no macros and settings for no mouse."
        );
        assert_eq!(nothing.warning(), None);
    }
}
