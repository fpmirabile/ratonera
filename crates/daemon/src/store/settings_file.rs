//! The settings in their file and their backups: what is right in it, what is wrong and whom that
//! concerns, and what is in force instead.
//!
//! No settings are ever thrown away. A file with a mistake in it is copied before that is replaced,
//! and whatever was in force is among the last few backups. A mistake in the part of one mouse
//! concerns only that one, and stays in the file until something is changed for that mouse.
use super::files::{Files, date, read};
use ratonera_ipc::{Error, Fix, Trouble, settings_text};
use ratonera_model::{
    AllSettings, Macro, Mouse, MousePart, SETTINGS_VERSION, Settings, SharedProfile, device,
    not_a_model, printable,
};
use serde::Serialize;
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const BACKUPS: usize = 5;

pub struct SettingsFile {
    pub path: PathBuf,
    /// The folder.
    pub backups: PathBuf,
    pub files: Files,
}

/// The settings, and how they are on disk.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Saved {
    /// In force.
    pub settings: Settings,
    /// Why these are not what the file says.
    pub trouble: Option<Trouble>,
    /// The same for the parts of single mice, by `Mouse::model`.
    pub mice: BTreeMap<String, Unusable>,
    /// The file as we last read or wrote it. `None`: there was none.
    seen: Option<Vec<u8>>,
    /// Not one of its parts can be used.
    is_broken: bool,
    /// Written by a newer Ratonera.
    is_newer: bool,
}

impl Saved {
    pub fn has_file(&self) -> bool {
        self.seen.is_some()
    }
}

/// A part of the file that cannot be used now. `Saved::settings` has the last good one in its place,
/// if there is one.
#[derive(Debug, Clone, PartialEq)]
pub struct Unusable {
    pub trouble: Trouble,
    /// What the file says.
    written: Written,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
enum Written {
    /// Right in itself, but not for this mouse, which may have had more before and have it again.
    Part(MousePart),
    Unreadable(toml::Value),
}

/// `Settings` as they go into the file: with what it said for mice whose part cannot be used.
#[derive(Serialize)]
struct InFile<'a> {
    version: u32,
    auto_switch: bool,
    /// Only if it is switched off, as in `Settings`.
    #[serde(skip_serializing_if = "Option::is_none")]
    on_screen: Option<bool>,
    profiles: &'a [SharedProfile],
    macros: &'a [Macro],
    mice: BTreeMap<&'a str, Written>,
}

impl SettingsFile {
    pub fn load(&self) -> Saved {
        let text = match read(&self.path) {
            Ok(text) => text,
            Err(e) if e.kind() == ErrorKind::NotFound => return Saved::default(),
            Err(e) => return self.last_good(vec![], format!("The settings cannot be read: {e}.")),
        };
        let read = match parse(&text) {
            Ok(read) => read,
            Err(Wrong::Newer) => {
                let trouble = Trouble {
                    found: "These settings are from a newer Ratonera".into(),
                    advice: format!(
                        "Update Ratonera, or move {} away to start again.",
                        self.path.display()
                    ),
                    fix: Some(Fix::LookAgain),
                };
                return Saved {
                    trouble: Some(trouble),
                    seen: Some(text),
                    is_newer: true,
                    ..Saved::default()
                };
            }
            Err(Wrong::Mistake(what)) => {
                let why = format!("There is a mistake in the settings file: {what}.");
                return self.last_good(text, why);
            }
        };
        if read.wrong.is_empty() {
            // Also one that was written by hand. It counts without a backup as well.
            let _ = self.back_up(&text);
        }
        let mut saved = Saved {
            settings: read.settings,
            seen: Some(text),
            ..Saved::default()
        };
        for (model, what, written) in read.wrong {
            let part = self.good_part(&model, |_| true);
            let why = format!(
                "There is a mistake in the settings file, in the part for {} only: {what}.",
                printable(&model)
            );
            let written = Written::Unreadable(written);
            self.replace_part(&mut saved, &model, part, why, written);
        }
        saved
    }

    /// Whenever a mouse has said what it can do. Something in its part that it does not have is a
    /// mistake like any other, except for lights: `Config::lights_left_out`. `all` are the mice that
    /// are there.
    pub fn check<'a>(
        &self,
        saved: &mut Saved,
        mouse: &Mouse,
        all: impl IntoIterator<Item = &'a Mouse>,
    ) {
        // Nobody could ask it, or it keeps its buttons to itself for a while, as after another
        // program has silenced them. That says nothing about the file.
        if mouse.capabilities.buttons.is_none() {
            return;
        }
        let model = mouse.model();
        // It may have had less the last time.
        if saved.mice.contains_key(&model) {
            let mut fresh = self.load();
            put_part(
                &mut saved.settings,
                &model,
                fresh.settings.mice.remove(&model),
            );
            saved.mice.remove(&model);
            saved.mice.extend(fresh.mice.remove_entry(&model));
        }
        let Err(problems) = saved.settings.check_mouse(mouse) else {
            return;
        };
        // Another one of this model can use them. This one works by itself, and its loop says why
        // (`Notice::DoesNotFit`).
        let mut twins = all.into_iter().filter(|other| other.model() == model);
        if twins.any(|twin| saved.settings.check_mouse(twin).is_ok()) {
            return;
        }
        let settings = saved.settings.clone();
        let part = self.good_part(&model, |part| {
            let mut settings = settings.clone();
            put_part(&mut settings, &model, Some(part.clone()));
            settings.check_mouse(mouse).is_ok()
        });
        let (why, written) = match saved.mice.remove(&model) {
            // Not even the last good ones fit. What is wrong with the file is still the same.
            Some(before) => (before.trouble.found, before.written),
            None => {
                let what = problems.0.join("; ");
                let why = format!("The settings file does not fit the mouse {model}: {what}.");
                let part = saved.settings.mice.get(&model);
                (why, Written::Part(part.cloned().unwrap_or_default()))
            }
        };
        self.replace_part(saved, &model, part, why, written);
    }

    /// What this mouse had last that could be read and that `is_good`.
    fn good_part(&self, model: &str, is_good: impl Fn(&MousePart) -> bool) -> Option<MousePart> {
        let backups = self.backups().into_iter().rev();
        let parts = backups.filter_map(|(_, path)| {
            let read = parse(&read(&path).ok()?).ok()?;
            read.settings.mice.get(model).cloned()
        });
        { parts }.find(is_good)
    }

    fn replace_part(
        &self,
        saved: &mut Saved,
        model: &str,
        part: Option<MousePart>,
        why: String,
        written: Written,
    ) {
        let trouble = self.not_the_file(why, part.is_some());
        put_part(&mut saved.settings, model, part);
        let unusable = Unusable { trouble, written };
        saved.mice.insert(model.into(), unusable);
    }

    fn last_good(&self, text: Vec<u8>, why: String) -> Saved {
        let backups = self.backups().into_iter().rev();
        let good = { backups }.find_map(|(_, path)| parse(&read(&path).ok()?).ok());
        Saved {
            trouble: Some(self.not_the_file(why, good.is_some())),
            settings: good.map(|read| read.settings).unwrap_or_default(),
            seen: Some(text),
            is_broken: true,
            ..Saved::default()
        }
    }

    fn not_the_file(&self, why: String, has_good: bool) -> Trouble {
        let now = match has_good {
            true => "The last working settings are in use",
            false => "Your mouse uses its own settings",
        };
        Trouble {
            found: why,
            advice: format!(
                "{now}. A change made here replaces {}, and a copy of it is kept.",
                self.path.display()
            ),
            fix: Some(Fix::LookAgain),
        }
    }

    /// Somebody else has changed, made or removed the file.
    pub fn is_changed(&self, saved: &Saved) -> bool {
        match read(&self.path) {
            Ok(text) => saved.seen.as_ref() != Some(&text),
            Err(e) if e.kind() == ErrorKind::NotFound => saved.seen.is_some(),
            // Nothing new about a file that could not be read before.
            Err(_) => !saved.is_broken,
        }
    }

    /// If it fails, nothing has changed. What the file says for a mouse whose part cannot be used
    /// stays in it, and so does the trouble, unless something is changed for that mouse.
    pub fn save(&self, saved: &mut Saved, settings: Settings) -> Result<(), Error> {
        self.save_without(saved, settings, |_| false)
    }

    /// The same, for mice that are given back: what the file says for a model that `is_gone` goes,
    /// whether it can be used or not.
    pub fn save_without(
        &self,
        saved: &mut Saved,
        settings: Settings,
        is_gone: impl Fn(&str) -> bool,
    ) -> Result<(), Error> {
        if saved.is_newer {
            let why = "The settings were written by a newer Ratonera, so this one does not touch \
                       them.";
            return Err(Error::Refused(why.into()));
        }
        let failed = |e: io::Error| {
            Error::Failed(match e.kind() {
                ErrorKind::StorageFull | ErrorKind::QuotaExceeded | ErrorKind::FileTooLarge => {
                    "The settings were not saved, because the disk is full.".into()
                }
                _ => format!("The settings were not saved: {e}."),
            })
        };
        let mut mice = still_unusable(saved, &settings);
        mice.retain(|model, _| !is_gone(model));
        let text = in_file(&settings, &mice).map_err(|e| failed(io::Error::other(e)))?;
        if saved.is_broken || mice.len() < saved.mice.len() {
            self.files.keep_broken(&self.path).map_err(failed)?;
        }
        self.files.replace(&self.path, &text).map_err(failed)?;
        // With what is in force for every mouse, or the last good part of one would be gone after a
        // few changes. Without a backup it is saved all the same.
        let _ = toml::to_string_pretty(&settings).map(|text| self.back_up(text.as_bytes()));
        *saved = Saved {
            settings,
            mice,
            seen: Some(text),
            ..Saved::default()
        };
        Ok(())
    }

    /// A copy of all settings that can be brought in like any other file. Returns where it is.
    pub fn keep(&self, all: &AllSettings) -> Result<PathBuf, Error> {
        let failed = "Nothing has changed, because no copy of your settings could be kept";
        let text = settings_text(all).map_err(|e| Error::Failed(format!("{failed}. {e}")))?;
        let date = date(SystemTime::now());
        let names = (1..).map(|n| match n {
            1 => format!("before-{date}.toml"),
            n => format!("before-{date}-{n}.toml"),
        });
        let mut files = names.map(|name| self.backups.join(name));
        let file = files.find(|file| !file.exists());
        let file = file.expect("there are more names than files");
        let kept = self.files.replace(&file, text.as_bytes());
        kept.map_err(|e| Error::Failed(format!("{failed}: {e}.")))?;
        Ok(file)
    }

    /// By number, the oldest first.
    pub(super) fn backups(&self) -> Vec<(u64, PathBuf)> {
        let number = |path: &Path| {
            let name = path.file_name()?.to_str()?;
            let number = name.strip_prefix("settings.")?;
            number.strip_suffix(".toml")?.parse().ok()
        };
        let files = fs::read_dir(&self.backups).into_iter().flatten().flatten();
        let mut backups: Vec<_> = { files.map(|f| f.path()) }
            .filter_map(|path| Some((number(&path)?, path)))
            .collect();
        backups.sort();
        backups
    }

    fn back_up(&self, text: &[u8]) -> io::Result<()> {
        let mut backups = self.backups();
        let last = backups.last();
        if last.is_some_and(|(_, path)| read(path).is_ok_and(|t| t == text)) {
            return Ok(());
        }
        let number = last.map_or(1, |(n, _)| n + 1);
        let path = self.backups.join(format!("settings.{number}.toml"));
        self.files.replace(&path, text)?;
        backups.push((number, path));
        for (_, old) in &backups[..backups.len().saturating_sub(BACKUPS)] {
            let _ = fs::remove_file(old);
        }
        Ok(())
    }
}

/// `None`: this mouse has nothing.
fn put_part(settings: &mut Settings, model: &str, part: Option<MousePart>) {
    match part {
        Some(part) => settings.mice.insert(model.into(), part),
        None => settings.mice.remove(model),
    };
}

/// Those for which `settings` change nothing.
fn still_unusable(saved: &Saved, settings: &Settings) -> BTreeMap<String, Unusable> {
    // A profile or a macro that is removed goes from every mouse, and is no change for this one.
    let forget_gone = |of: &mut Settings| {
        let profiles = saved.settings.profiles.iter();
        for gone in profiles.filter(|p| settings.profile(&p.id).is_none()) {
            of.remove_profile(&gone.id);
        }
        let is_there = |id: &str| settings.macros.iter().any(|m| m.id == id);
        for gone in saved.settings.macros.iter().filter(|m| !is_there(&m.id)) {
            of.remove_macro(&gone.id);
        }
    };
    let mut before = saved.settings.clone();
    forget_gone(&mut before);
    let mut mice = saved.mice.clone();
    mice.retain(|model, _| before.mice.get(model) == settings.mice.get(model));
    for (model, unusable) in &mut mice {
        if let Written::Part(part) = &mut unusable.written {
            let mut alone = Settings::default();
            alone.mice.insert(model.clone(), std::mem::take(part));
            forget_gone(&mut alone);
            *part = alone.mice.remove(model).unwrap_or_default();
        }
    }
    mice
}

fn in_file(
    settings: &Settings,
    unusable: &BTreeMap<String, Unusable>,
) -> Result<Vec<u8>, toml::ser::Error> {
    // Without `..`: whoever adds something to the settings has to think of it here.
    let Settings {
        version,
        auto_switch,
        on_screen,
        profiles,
        macros,
        mice,
    } = settings;
    let ours = { mice.iter() }.map(|(model, part)| (model.as_str(), Written::Part(part.clone())));
    let theirs = { unusable.iter() }.map(|(model, u)| (model.as_str(), u.written.clone()));
    let text = toml::to_string_pretty(&InFile {
        version: *version,
        auto_switch: *auto_switch,
        on_screen: (!on_screen).then_some(false),
        profiles,
        macros,
        mice: ours.chain(theirs).collect(),
    })?;
    Ok(text.into_bytes())
}

enum Wrong {
    Newer,
    /// Without a full stop.
    Mistake(String),
}

struct Read {
    settings: Settings,
    /// Mice whose part cannot be read, what is wrong with it, without a full stop, and the part. They
    /// are not in `settings`.
    wrong: Vec<(String, String, toml::Value)>,
}

fn parse(text: &[u8]) -> Result<Read, Wrong> {
    let mistake = |what: String| Wrong::Mistake(what);
    let text = str::from_utf8(text).map_err(|_| mistake("it is not text".into()))?;
    let at = |e: toml::de::Error| {
        let line = |at: std::ops::Range<usize>| {
            let before = text.get(..at.start).unwrap_or_default();
            format!("in line {}, ", before.matches('\n').count() + 1)
        };
        let line = e.span().map(line).unwrap_or_default();
        mistake(format!("{line}{}", message(&e)))
    };
    let mut table: toml::Table = text.parse().map_err(at)?;
    let version = i64::from(SETTINGS_VERSION);
    match table.get("version").and_then(toml::Value::as_integer) {
        Some(v) if v == version => {}
        // An older one is brought up to date here, step by step, once there is a next version.
        Some(newer) if newer > version => return Err(Wrong::Newer),
        Some(other) => return Err(mistake(format!("there is no version {other}"))),
        None => {
            return Err(mistake(format!(
                "it needs a line like: version = {version}"
            )));
        }
    }
    let mut wrong = vec![];
    let settings = match toml::from_str::<Settings>(text) {
        // No mouse can have such a part, so it concerns no other one either.
        Ok(mut settings) => {
            let mice = table.get_mut("mice").and_then(toml::Value::as_table_mut);
            let is_odd = |(model, _): &(String, _)| !device::is_id(model);
            for (model, part) in mice
                .map(std::mem::take)
                .into_iter()
                .flatten()
                .filter(is_odd)
            {
                settings.mice.remove(&model);
                wrong.push((model.clone(), not_a_model(&model), part));
            }
            settings
        }
        // In what all mice share, or in the part of one of them?
        Err(e) => {
            let Some(toml::Value::Table(mice)) = table.remove("mice") else {
                return Err(at(e));
            };
            let mut settings: Settings = table.try_into().map_err(|_| at(e))?;
            for (model, part) in mice {
                match part.clone().try_into() {
                    _ if !device::is_id(&model) => {
                        wrong.push((model.clone(), not_a_model(&model), part));
                    }
                    Ok(good) => drop(settings.mice.insert(model, good)),
                    Err(e) => wrong.push((model, message(&e), part)),
                }
            }
            settings
        }
    };
    settings
        .check()
        .map_err(|problems| mistake(problems.0.join("; ")))?;
    Ok(Read { settings, wrong })
}

fn message(e: &toml::de::Error) -> String {
    e.message().trim_end_matches('.').replace('\n', "; ")
}

#[cfg(test)]
mod tests {
    use super::super::files::Step;
    use super::*;
    use ratonera_model::{Action, Bus, ButtonId, Buttons, Capabilities, DESKTOP, MouseId};
    use std::os::unix::fs::{PermissionsExt, symlink};

    struct Home(PathBuf, SettingsFile);

    impl Home {
        fn new() -> Self {
            let root = ratonera_sim::temp::folder("settings");
            let file = SettingsFile {
                path: root.join("config/settings.toml"),
                backups: root.join("state/backups"),
                files: Files::new(),
            };
            Home(root, file)
        }

        fn write(&self, text: &str) {
            fs::create_dir_all(self.0.join("config")).unwrap();
            fs::write(&self.1.path, text).unwrap();
        }

        fn read(&self) -> String {
            fs::read_to_string(&self.1.path).unwrap()
        }

        /// Names of the files beside the settings.
        fn others(&self) -> Vec<String> {
            let files = fs::read_dir(self.0.join("config")).unwrap();
            let names = files.map(|f| f.unwrap().file_name().into_string().unwrap());
            names.filter(|n| n != "settings.toml").collect()
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn named(name: &str) -> Settings {
        let mut settings = Settings::default();
        settings.profiles[0].name = name.into();
        settings
    }

    const MOUSE: &str = "usb-1234-5678";
    const OTHER: &str = "usb-1234-9999";

    /// The back button of both mice does this.
    fn both_do(action: Action) -> Settings {
        let mut settings = named("good");
        for model in [MOUSE, OTHER] {
            let desktop = settings.change(model, &DESKTOP);
            desktop.buttons.insert("linux:275".into(), action.clone());
        }
        settings
    }

    fn mouse() -> Mouse {
        let id = MouseId {
            bus: Bus::Usb,
            vendor: 0x1234,
            product: 0x5678,
            child: None,
        };
        let buttons = Buttons {
            path: ratonera_model::Path::Generic,
            remappable: [ButtonId::Linux(0x113)].into(),
        };
        Mouse {
            id,
            name: "Mouse".into(),
            spec: None,
            capabilities: Capabilities {
                buttons: Some(buttons),
                ..Capabilities::default()
            },
        }
    }

    /// Must stay readable for ever. Never change it; add one for each new version.
    const VERSION_2: &str = r#"
version = 2
auto_switch = true

[[profiles]]
id = "default"
name = "Desktop"

[[profiles]]
id = "game"
name = "Game"
apps = ["steam_app_427520"]

[[macros]]
id = "hello"
name = "Hello"
mode = "once"
steps = [{ type = "key_down", key = 35 }, { type = "delay", ms = 20 }, { type = "key_up", key = 35 }]

[mice.g502-x-plus.default]
report_rate_hz = 500
lighting = { effect = { type = "off" }, brightness = 70, idle_off_s = 300 }
[mice.g502-x-plus.default.buttons]
back = { type = "key", key = 46, modifiers = [29] }
middle = { type = "move_to_scroll" }
tilt_left = { type = "launch", program = "firefox", args = ["--new-window"] }
[mice.g502-x-plus.default.shift_buttons]
back = { type = "g_shift" }

[mice.g502-x-plus.game]
dpi = { stages = [800, 1600], active = 1, shift = 400 }

[mice.usb-1234-5678.default.buttons]
"linux:276" = { type = "macro", id = "hello" }
"#;

    /// As the service writes it, to the last byte.
    const OURS: &str = r#"version = 2
auto_switch = true

[[profiles]]
id = "default"
name = "Desktop"
apps = []

[[profiles]]
id = "game"
name = "Game"
apps = ["steam_app_427520"]

[[macros]]
id = "hello"
name = "Hello"
mode = "once"

[[macros.steps]]
type = "key_down"
key = 35

[[macros.steps]]
type = "delay"
ms = 20

[[macros.steps]]
type = "key_up"
key = 35

[mice."../../x".game.buttons.back]
id = "game"
type = "select_profile"

[mice.g502-x-plus.default]
report_rate_hz = 500

[mice.g502-x-plus.default.lighting]
brightness = 70
idle_off_s = 300

[mice.g502-x-plus.default.lighting.effect]
type = "off"

[mice.g502-x-plus.default.buttons.back]
type = "key"
key = 46
modifiers = [29]

[mice.g502-x-plus.default.buttons.middle]
type = "move_to_scroll"

[mice.g502-x-plus.default.buttons.tilt_left]
type = "launch"
program = "firefox"
args = ["--new-window"]

[mice.g502-x-plus.default.shift_buttons.back]
type = "g_shift"

[mice.g502-x-plus.game.dpi]
stages = [
    800,
    1600,
]
active = 1
shift = 400

[mice.g502-x-plus.game.buttons]

[mice.g502-x-plus.game.shift_buttons]

[mice.usb-1234-5678.default.buttons."linux:276"]
type = "macro"
id = "hello"

[mice.usb-1234-5678.default.shift_buttons]

[mice.usb-1234-5678.game.buttons."linux:276"]
type = "select_profile"
id = "game"

[mice.usb-1234-5678.game.shift_buttons]
"#;

    /// Alone, and beside another mistake.
    #[test]
    fn a_name_that_no_mouse_has_concerns_no_other() {
        let good = toml::to_string(&both_do(Action::Disabled)).unwrap();
        let odd = "[mice.\"../../x\".default]\nreport_rate_hz = 500\n";
        let other = "[mice.usb-1234-7777.default]\nnonsense = 1\n";
        for (text, wrong) in [
            (format!("{good}\n{odd}"), vec!["../../x"]),
            (
                format!("{good}\n{odd}{other}"),
                vec!["../../x", "usb-1234-7777"],
            ),
        ] {
            let home = Home::new();
            home.write(&text);
            let mut saved = home.1.load();
            assert_eq!(saved.trouble, None);
            assert_eq!(saved.settings, both_do(Action::Disabled));
            assert_eq!(saved.mice.keys().collect::<Vec<_>>(), wrong);
            // It is not lost, and does not get into what others are given.
            home.1.save(&mut saved, named("new")).unwrap();
            assert!(home.read().contains("../../x"));
            assert_eq!(home.1.load().settings, named("new"));
        }
    }

    /// A file from before there was this switch says what is usual.
    #[test]
    fn what_is_shown_on_the_screen_is_only_there_when_it_is_off() {
        let home = Home::new();
        let mut saved = Saved::default();
        for on_screen in [true, false, true] {
            let settings = Settings {
                on_screen,
                ..Settings::default()
            };
            home.1.save(&mut saved, settings.clone()).unwrap();
            assert_eq!(home.read().contains("on_screen = false"), !on_screen);
            assert_eq!(home.read().contains("on_screen"), !on_screen);
            assert_eq!(home.1.load().settings, settings);
        }
    }

    #[test]
    fn a_file_of_version_2() {
        let home = Home::new();
        home.write(VERSION_2);
        let loaded = home.1.load();
        assert_eq!((&loaded.trouble, loaded.mice.len()), (&None, 0));
        let settings = loaded.settings;
        let game = &settings.mice["g502-x-plus"][&"game".into()];
        assert_eq!(game.dpi.as_ref().unwrap().stages, [800, 1600]);
        assert_eq!(settings.mice["g502-x-plus"][&DESKTOP].buttons.len(), 3);
        assert_eq!(settings.mice[MOUSE].len(), 1);
        assert_eq!(settings.macros[0].steps.len(), 3);
        // Only read.
        assert_eq!(home.read(), VERSION_2);
        assert!(home.others().is_empty());
    }

    #[test]
    fn saved_and_loaded_again() {
        let home = Home::new();
        let mut saved = home.1.load();
        assert_eq!(saved, Saved::default());
        let settings = parse(VERSION_2.as_bytes()).ok().unwrap().settings;
        home.1.save(&mut saved, settings.clone()).unwrap();
        assert!(!home.1.is_changed(&saved));
        let again = home.1.load();
        assert_eq!(again, saved);
        assert_eq!(again.settings, settings);
        // Macros can have anything in them, so nobody else may read it.
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&home.1.path), 0o600);
        assert_eq!(mode(&home.0.join("config")), 0o700);
        assert!(home.others().is_empty());
        assert_eq!(home.1.backups().len(), 1);
    }

    /// Every form that a name can have, one that no mouse can have included.
    #[test]
    fn a_file_of_ours_stays_as_it_is() {
        let home = Home::new();
        home.write(OURS);
        let mut saved = home.1.load();
        assert_eq!((&saved.trouble, saved.mice.len()), (&None, 1));
        let settings = saved.settings.clone();
        home.1.save(&mut saved, settings).unwrap();
        assert_eq!(home.read(), OURS);
    }

    #[test]
    fn whatever_fails_while_saving_the_old_ones_stay() {
        let mut home = Home::new();
        let mut settings = Saved::default();
        home.1.save(&mut settings, named("old")).unwrap();
        let before = settings.clone();
        let steps: [fn(Step) -> io::Result<()>; 4] = [
            |s| {
                if s == Step::Create {
                    Err(ErrorKind::PermissionDenied.into())
                } else {
                    Ok(())
                }
            },
            |s| {
                if s == Step::Write {
                    Err(ErrorKind::StorageFull.into())
                } else {
                    Ok(())
                }
            },
            |s| {
                if s == Step::Sync {
                    Err(ErrorKind::QuotaExceeded.into())
                } else {
                    Ok(())
                }
            },
            |s| {
                if s == Step::Rename {
                    Err(ErrorKind::Other.into())
                } else {
                    Ok(())
                }
            },
        ];
        for (n, may) in steps.into_iter().enumerate() {
            home.1.files.may = may;
            let why = home.1.save(&mut settings, named("new"));
            let why = why.unwrap_err().to_string();
            assert_eq!(why.contains("the disk is full"), n == 1 || n == 2, "{why}");
            assert_eq!(settings, before);
            assert_eq!(home.1.load(), before);
            assert!(home.others().is_empty());
        }
        home.1.files.may = |_| Ok(());
        // What a power cut leaves behind is in nobody's way.
        fs::write(home.0.join("config/.settings.toml.new"), "half a fi").unwrap();
        assert_eq!(home.1.load(), before);
        home.1.save(&mut settings, named("new")).unwrap();
        assert_eq!(home.1.load().settings, named("new"));
        assert!(home.others().is_empty());
    }

    #[test]
    fn a_mistake_made_by_hand_loses_nothing() {
        let home = Home::new();
        let mut settings = Saved::default();
        home.1.save(&mut settings, named("good")).unwrap();
        let misspelled = home.read().replace("auto_switch", "auto_swich");
        let wrong = [
            (misspelled.as_str(), "line 2"),
            ("version = 2\nthis is no toml", "line 2"),
            ("auto_switch = true", "version = 2"),
            ("version = 1", "no version 1"),
            ("", "version = 2"),
            (&home.read().replace("default", "gone"), "does not exist"),
            (&(home.read() + "[mice]\nx = 1\n[mouse]\n"), "line"),
        ];
        for (text, says) in wrong {
            home.write(text);
            assert!(home.1.is_changed(&settings));
            let mut now = home.1.load();
            assert_eq!(now.settings, named("good"), "{text}");
            let trouble = now.trouble.clone().unwrap();
            assert!(trouble.found.contains(says), "{}", trouble.found);
            assert!(
                trouble.advice.contains("settings.toml"),
                "{}",
                trouble.advice
            );
            assert!(!home.1.is_changed(&now));
            assert_eq!(home.read(), text, "only read");
            home.1.save(&mut now, named("good")).unwrap();
            assert_eq!(now.trouble, None);
            let [copy] = &home.others()[..] else {
                panic!("{:?}", home.others())
            };
            assert!(copy.starts_with("settings.toml.broken-20"), "{copy}");
            let copy = home.0.join("config").join(copy);
            assert_eq!(fs::read_to_string(&copy).unwrap(), text);
            fs::remove_file(copy).unwrap();
        }
    }

    #[test]
    fn what_was_written_by_hand_is_the_last_good_one_too() {
        let home = Home::new();
        home.1.save(&mut Saved::default(), named("ours")).unwrap();
        home.write(&home.read().replace("ours", "by hand"));
        home.1.load();
        home.write("version = 2\nthis is no toml");
        assert_eq!(home.1.load().settings, named("by hand"));
    }

    /// Two mistakes within a second, or in the hour that a clock is set back.
    #[test]
    fn no_copy_takes_the_place_of_another() {
        let home = Home::new();
        for n in 0..5 {
            home.write(&format!("mistake {n}"));
            home.1.save(&mut home.1.load(), named("good")).unwrap();
        }
        let read = |name: &String| fs::read_to_string(home.0.join("config").join(name)).unwrap();
        let mut kept: Vec<_> = home.others().iter().map(read).collect();
        kept.sort();
        assert_eq!(kept, [0, 1, 2, 3, 4].map(|n| format!("mistake {n}")));
    }

    #[test]
    fn a_mistake_that_only_the_mouse_can_tell() {
        let home = Home::new();
        let (mut saved, mouse) = (Saved::default(), mouse());
        let good = both_do(Action::Disabled);
        home.1.save(&mut saved, good.clone()).unwrap();
        home.1.check(&mut saved, &mouse, []);
        assert_eq!((&saved.settings, saved.mice.len()), (&good, 0));
        let wrong = home.read().replace("linux:275", "linux:279");
        home.write(&wrong);
        let mut saved = home.1.load();
        let read = saved.settings.clone();
        assert!(saved.mice.is_empty(), "nobody has asked the mouse");
        for _ in 0..2 {
            home.1.check(&mut saved, &mouse, []);
            assert_eq!(saved.settings.mice[MOUSE], good.mice[MOUSE]);
            assert_eq!(saved.mice.keys().collect::<Vec<_>>(), [MOUSE]);
            // It is not there to say so.
            assert_eq!(saved.settings.mice[OTHER], read.mice[OTHER]);
        }
        home.1.save(&mut saved, both_do(Action::GShift)).unwrap();
        assert!(saved.mice.is_empty());
        let [copy] = &home.others()[..] else {
            panic!("a copy")
        };
        let copy = fs::read_to_string(home.0.join("config").join(copy));
        assert_eq!(copy.unwrap(), wrong);
    }

    #[test]
    fn a_mistake_in_the_part_of_one_mouse_leaves_the_others_alone() {
        let home = Home::new();
        let mut saved = Saved::default();
        home.1.save(&mut saved, both_do(Action::Disabled)).unwrap();
        let mut both = both_do(Action::GShift);
        both.profiles[0].name = "Another name".into();
        let good = toml::to_string_pretty(&both).unwrap();
        // The first one in the file.
        home.write(&good.replacen("g_shift", "g_shfit", 1));
        let saved = home.1.load();
        assert_eq!(saved.trouble, None);
        let found = &saved.mice[MOUSE].trouble.found;
        assert!(
            found.contains("g_shfit") && found.contains(MOUSE),
            "{found}"
        );
        assert_eq!(saved.mice.len(), 1);
        assert_eq!(saved.settings.profiles, both.profiles);
        assert_eq!(saved.settings.mice[OTHER], both.mice[OTHER]);
        // The last one that worked.
        let before = both_do(Action::Disabled);
        assert_eq!(saved.settings.mice[MOUSE], before.mice[MOUSE]);
        fs::remove_dir_all(&home.1.backups).unwrap();
        let saved = home.1.load();
        assert_eq!(saved.settings.mice.get(MOUSE), None);
        assert_eq!(saved.settings.mice[OTHER], both.mice[OTHER]);
    }

    /// Whatever stands there, also if it is no part at all.
    #[test]
    fn what_cannot_be_used_stays_until_that_mouse_is_changed() {
        let home = Home::new();
        let mut text = toml::to_string_pretty(&both_do(Action::Disabled)).unwrap();
        text = text.replacen("disabled", "disbled", 1);
        home.write(&text.replacen("[mice.", "[mice]\nx = 1\n[mice.", 1));
        let mut saved = home.1.load();
        assert_eq!(saved.trouble, None);
        assert_eq!(saved.mice.keys().collect::<Vec<_>>(), [MOUSE, "x"]);
        let in_file = |home: &Home| home.read().parse::<toml::Table>().unwrap()["mice"].clone();
        let before = in_file(&home);
        let mut other = saved.settings.clone();
        other.profiles[0].name = "Another name".into();
        home.1.save(&mut saved, other.clone()).unwrap();
        assert_eq!(in_file(&home), before);
        assert!(!home.1.is_changed(&saved) && home.others().is_empty());
        assert_eq!(home.1.load(), saved);

        other.change(MOUSE, &DESKTOP).report_rate_hz = Some(500);
        home.1.save(&mut saved, other.clone()).unwrap();
        assert_eq!(saved.mice.keys().collect::<Vec<_>>(), ["x"]);
        assert_eq!(home.1.load().settings, other);
        assert_eq!(home.others().len(), 1);
        home.1
            .save_without(&mut saved, other, |id| id == "x")
            .unwrap();
        assert!(home.1.load().mice.is_empty());
    }

    /// The backups have what is in force, and not what the file says, or the last good part would be
    /// gone after five changes for other mice.
    #[test]
    fn the_last_good_part_outlasts_many_changes() {
        let home = Home::new();
        let mut saved = Saved::default();
        let good = both_do(Action::Disabled);
        home.1.save(&mut saved, good.clone()).unwrap();
        // The first one in the file.
        home.write(&home.read().replacen("disabled", "disbled", 1));
        let mut saved = home.1.load();
        for n in 0..=BACKUPS {
            let mut other = saved.settings.clone();
            other.profiles[0].name = format!("Change {n}");
            home.1.save(&mut saved, other).unwrap();
        }
        let saved = home.1.load();
        assert!(saved.mice.contains_key(MOUSE), "the mistake is still there");
        assert_eq!(saved.settings.mice[MOUSE], good.mice[MOUSE]);
    }

    #[test]
    fn a_newer_version_is_not_touched() {
        let home = Home::new();
        let newer = "version = 3\nsomething = \"else\"\n";
        home.write(newer);
        let mut settings = home.1.load();
        assert_eq!(settings.settings, Settings::default());
        assert!(settings.trouble.is_some());
        let refused = home.1.save(&mut settings, named("mine"));
        assert!(matches!(refused, Err(Error::Refused(_))));
        assert_eq!(home.read(), newer);
        assert!(home.others().is_empty());
    }

    #[test]
    fn the_last_five_that_worked() {
        let home = Home::new();
        let mut settings = Saved::default();
        for n in 0..12 {
            // The same again is no new one.
            for _ in 0..2 {
                let config = named(&n.to_string());
                home.1.save(&mut settings, config).unwrap();
            }
        }
        // From the time when each mouse had its own.
        fs::write(home.1.backups.join("g502-x-plus.13.toml"), "version = 1").unwrap();
        let kept: Vec<_> = home.1.backups().iter().map(|b| b.0).collect();
        assert_eq!(kept, [8, 9, 10, 11, 12]);
        // Not even the newest backup is trusted blindly.
        fs::write(home.1.backups.join("settings.12.toml"), "rubbish").unwrap();
        home.write("rubbish");
        assert_eq!(home.1.load().settings, named("10"));
    }

    #[test]
    fn a_link_stays_a_link() {
        let home = Home::new();
        let elsewhere = home.0.join("dotfiles");
        fs::create_dir_all(&elsewhere).unwrap();
        fs::create_dir_all(home.0.join("config")).unwrap();
        symlink("../dotfiles/settings.toml", &home.1.path).unwrap();
        let mut settings = home.1.load();
        for name in ["first", "second"] {
            home.1.save(&mut settings, named(name)).unwrap();
            assert!(&home.1.path.is_symlink());
            assert!(!elsewhere.join("settings.toml").is_symlink());
            assert_eq!(home.1.load().settings, named(name));
        }
    }

    #[test]
    fn a_file_that_cannot_be_read() {
        let home = Home::new();
        fs::create_dir_all(&home.1.path).unwrap();
        let mut settings = home.1.load();
        assert_eq!(settings.settings, Settings::default());
        assert!(settings.trouble.is_some());
        assert!(!home.1.is_changed(&settings));
        assert!(home.1.save(&mut settings, named("new")).is_err());
        assert!(&home.1.path.is_dir());
    }
}
