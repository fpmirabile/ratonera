//! Everything that the service keeps on the disk. The person's settings, one file for all mice, which
//! can also be written by hand: `settings_file`. Here, the notes beside them: above all what has to
//! be put back when a mouse is given back, as long as it is not in the mouse, and the same for the
//! settings of touchpads, which are the desktop's. `files` is how each file is written.
mod files;
mod settings_file;

pub use settings_file::{Saved, Unusable};

use crate::orders::speed::SpeedKeeper;
use crate::orders::touchpad::{Id, Keeper, Setting, Value};
use crate::own_files;
use files::{Files, file_of, read, remove};
use ratonera_ipc::{Error, beside};
use ratonera_model::{AllSettings, DeviceSpec, LastSteps, Mouse, Settings, device};
use serde::{Deserialize, Serialize};
use settings_file::SettingsFile;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

/// Of the file with the `Note`s.
const NOTES_VERSION: i64 = 1;

pub struct Store {
    settings: SettingsFile,
    /// See `own_files`.
    devices: PathBuf,
    /// Mice with keys that the person has agreed to use, an empty file for each.
    with_keys: PathBuf,
    /// See `speeds`.
    state: PathBuf,
    /// The person's own device file that a mouse had last, a copy for each `file_before`.
    files_before: PathBuf,
    /// One file with all `Note`s.
    touchpads: PathBuf,
    /// See `KeyNote`.
    hold_key: PathBuf,
    /// The DPI step that a button chose last, by `Mouse::model` and the profile.
    steps: PathBuf,
    /// Models that were given back although `Settings::has_work_for` says that we use them, an empty
    /// file for each.
    given_back: PathBuf,
    /// An empty file: see `State::is_new`.
    decided: PathBuf,
    /// The same, for as long as the person is logged in. `None`: nobody remembers that we pause.
    paused: Option<PathBuf>,
    files: Files,
}

/// What the desktop had for a mouse before we changed it.
#[derive(Debug, Clone, PartialEq)]
pub struct SpeedBefore {
    pub speed: f64,
    /// The mouse was given back, and the desktop has not confirmed this speed yet.
    pub is_owed: bool,
    /// What we have set since: the last one, and those that the desktop may still have instead. Empty in
    /// a note of version 0.6.0. That one changes speeds without adding them to a note that is there, so
    /// afterwards they count as the person's own.
    pub ours: Vec<f64>,
}

/// What a setting of a touchpad was before we changed it first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub desktop: Keeper,
    pub setting: Setting,
    pub before: Value,
    /// What we wrote or were about to write, the latest last: we may have been killed in between.
    /// Anything else is from the person.
    pub ours: Vec<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub touchpad: Id,
}

/// What came of asking the desktop for the keys that open the second actions.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct KeyNote {
    /// The person said no to these, and is not asked again by itself.
    #[serde(default)]
    pub refused: BTreeSet<u16>,
    /// The desktop has given us these.
    #[serde(default)]
    pub worked: BTreeSet<u16>,
    /// How often the person was asked anew for each. KDE asks only for what it does not know, so the
    /// shortcut has another name each time.
    #[serde(default)]
    pub rounds: BTreeMap<u16, u32>,
}

/// What `Store::replace_own_files` has done.
#[derive(Default)]
pub struct Replaced {
    /// Where each is now, and where it was.
    gone: Vec<(PathBuf, PathBuf)>,
    new: Vec<PathBuf>,
}

impl Replaced {
    /// What fails stays as it is, beside the others.
    pub fn take_back(self) {
        for new in self.new {
            let _ = fs::remove_file(new);
        }
        for (kept, was) in self.gone {
            let _ = fs::rename(kept, was);
        }
    }
}

impl Note {
    pub fn is_ours(&self, value: Value) -> bool {
        !self.before.is(value) && self.ours.iter().any(|ours| ours.is(value))
    }
}

/// Nothing if it cannot be read: for a note that is no loss.
fn text_of(file: &Path) -> String {
    let text = read(file).ok();
    let text = text.and_then(|text| String::from_utf8(text).ok());
    text.unwrap_or_default()
}

#[derive(Serialize, Deserialize)]
struct Notes {
    version: i64,
    #[serde(default)]
    notes: Vec<Note>,
}

impl Store {
    /// `config` and `state` are our folders in `~/.config` and `~/.local/state`.
    pub fn new(config: &Path, state: &Path) -> Self {
        let files = Files::new();
        Store {
            settings: SettingsFile {
                path: config.join("settings.toml"),
                backups: state.join("backups"),
                files,
            },
            decided: state.join("start-decided"),
            paused: None,
            devices: config.join(own_files::FOLDER),
            with_keys: config.join("with-keys"),
            state: state.into(),
            files_before: state.join("device-files"),
            touchpads: state.join("touchpads.toml"),
            hold_key: state.join("hold-key.toml"),
            steps: state.join("dpi-steps.toml"),
            given_back: state.join("given-back"),
            files,
        }
    }

    /// `folder` is ours, and gone when the person logs out: in `XDG_RUNTIME_DIR`.
    pub fn for_session(self, folder: &Path) -> Self {
        let paused = Some(folder.join("paused"));
        Store { paused, ..self }
    }

    pub fn load(&self) -> Saved {
        self.settings.load()
    }

    /// See `SettingsFile::check`.
    pub fn check<'a>(
        &self,
        saved: &mut Saved,
        mouse: &Mouse,
        all: impl IntoIterator<Item = &'a Mouse>,
    ) {
        self.settings.check(saved, mouse, all);
    }

    /// Somebody else has changed, made or removed the file.
    pub fn is_changed(&self, saved: &Saved) -> bool {
        self.settings.is_changed(saved)
    }

    /// If it fails, nothing has changed.
    pub fn save(&self, saved: &mut Saved, settings: Settings) -> Result<(), Error> {
        self.settings.save(saved, settings)
    }

    /// See `SettingsFile::save_without`.
    pub fn save_without(
        &self,
        saved: &mut Saved,
        settings: Settings,
        is_gone: impl Fn(&str) -> bool,
    ) -> Result<(), Error> {
        self.settings.save_without(saved, settings, is_gone)
    }

    /// See `SettingsFile::keep`.
    pub fn keep(&self, all: &AllSettings) -> Result<PathBuf, Error> {
        self.settings.keep(all)
    }

    /// Where they are.
    pub fn devices(&self) -> &Path {
        &self.devices
    }

    /// These and no others. Those that were there and are not among them stay beside them, as after
    /// `forget_own_file`. If it fails, nothing has changed.
    pub fn replace_own_files(&self, new: &[DeviceSpec]) -> Result<Replaced, Error> {
        let mut done = Replaced::default();
        let mut new: Vec<_> = new.iter().collect();
        let mut replace = || {
            for old in own_files::read_all(&self.devices) {
                let same = old.spec.ok();
                let same = same.and_then(|old| new.iter().position(|new| **new == old));
                if let Some(same) = same {
                    new.remove(same);
                } else {
                    let kept = self.forget_own_file(&old.path)?;
                    done.gone.push((kept, old.path));
                }
            }
            for file in &new {
                done.new.push(self.write_own_file(file)?);
            }
            Ok(())
        };
        match replace() {
            Ok(()) => Ok(done),
            Err(e) => {
                done.take_back();
                Err(e)
            }
        }
    }

    /// In place of the one with this name. If that has a mistake in it, a copy stays beside it.
    /// Returns where it is.
    pub fn write_own_file(&self, file: &DeviceSpec) -> Result<PathBuf, Error> {
        let written = || {
            let path = file_of(&self.devices, &file.id)?.with_extension("toml");
            if own_files::read(&path).is_err() {
                self.files.keep_broken(&path)?;
            }
            self.files.replace(&path, file.text().as_bytes())?;
            Ok(path)
        };
        written().map_err(|e: io::Error| Error::Failed(format!("The mouse was not added: {e}.")))
    }

    /// It stays beside the others under a name that nobody reads and that no other has. Returns where
    /// it is: `fs::rename` puts it back.
    pub fn forget_own_file(&self, path: &Path) -> Result<PathBuf, Error> {
        let new = beside(path, "old");
        fs::rename(path, &new)
            .map_err(|e| Error::Failed(format!("The file could not be taken away: {e}.")))?;
        Ok(new)
    }

    pub fn may_use_with_keys(&self, id: &str) -> bool {
        file_of(&self.with_keys, id).is_ok_and(|file| file.exists())
    }

    pub fn use_with_keys(&self, id: &str) -> Result<(), Error> {
        self.files
            .make_empty(&self.with_keys, id)
            .map_err(|e| Error::Failed(format!("Your answer could not be saved: {e}.")))
    }

    /// `None`: of every mouse.
    pub fn forget_with_keys(&self, id: Option<&str>) -> Result<(), Error> {
        let gone = match id {
            Some(id) => remove(&self.with_keys, id),
            None => fs::remove_dir_all(&self.with_keys),
        };
        match gone {
            Err(e) if e.kind() != ErrorKind::NotFound => {
                let failed = format!("Your answer about the keys could not be removed: {e}.");
                Err(Error::Failed(failed))
            }
            _ => Ok(()),
        }
    }

    pub fn is_start_decided(&self) -> bool {
        self.decided.exists()
    }

    /// Without this note the window turns it on once more after the next start of the service.
    pub fn start_is_decided(&self) -> Result<(), Error> {
        if self.is_start_decided() {
            return Ok(());
        }
        self.files.replace(&self.decided, &[]).map_err(|e| {
            Error::Failed(format!(
                "Ratonera does not start when the computer turns on now, but that could not be \
                 noted: {e}. It may be switched on again when you open this window another time."
            ))
        })
    }

    /// One that cannot be read says nothing.
    pub fn key_note(&self) -> KeyNote {
        toml::from_str(&text_of(&self.hold_key)).unwrap_or_default()
    }

    pub fn note_key(&self, note: &KeyNote) -> io::Result<()> {
        let text = toml::to_string(note).map_err(io::Error::other)?;
        self.files.replace(&self.hold_key, text.as_bytes())
    }

    /// A damaged one says nothing. Then each profile begins with the step of the settings.
    pub fn last_steps(&self) -> BTreeMap<String, LastSteps> {
        toml::from_str(&text_of(&self.steps)).unwrap_or_default()
    }

    pub fn note_steps(&self, steps: &BTreeMap<String, LastSteps>) -> io::Result<()> {
        let text = toml::to_string(steps).map_err(io::Error::other)?;
        self.files.replace(&self.steps, text.as_bytes())
    }

    /// See `note_given_back`.
    pub fn given_back(&self) -> BTreeSet<String> {
        let files = fs::read_dir(&self.given_back).into_iter().flatten();
        let names = files.flatten().map(|f| f.file_name().into_string());
        { names.flatten() }
            .filter(|name| device::is_id(name))
            .collect()
    }

    /// Without the note the next start of the service uses the mouse again.
    pub fn note_given_back(&self, model: &str) -> Result<(), Error> {
        let noted = self.files.make_empty(&self.given_back, model);
        noted.map_err(|e| {
            Error::Failed(format!(
                "It could not be noted that this mouse was given back: {e}. Ratonera may use it \
                 again after its next start."
            ))
        })
    }

    pub fn forget_given_back(&self, model: &str) {
        let _ = remove(&self.given_back, model);
    }

    pub fn is_paused(&self) -> bool {
        self.paused.as_ref().is_some_and(|file| file.exists())
    }

    /// Without the note the pause ends with the service.
    pub fn pause(&self, on: bool) {
        if let Some(file) = &self.paused {
            let _ = match on {
                true => self.files.replace(file, &[]),
                false => fs::remove_file(file),
            };
        }
    }

    /// The person's own device file that a mouse had when it was here last, by what it is called
    /// without one. `None`: one of ours, or none.
    pub fn file_before(&self, number: &str) -> Option<DeviceSpec> {
        let file = file_of(&self.files_before, number).ok()?;
        DeviceSpec::parse(&own_files::text(&file).ok()?).ok()
    }

    /// Without the note, what was set for the mouse stays behind only if its file gets another id
    /// while nobody looks.
    pub fn note_file(&self, number: &str, file: Option<&DeviceSpec>) {
        if self.file_before(number).as_ref() == file {
            return;
        }
        let _ = match file {
            Some(file) => self
                .files
                .write_for(&self.files_before, number, file.text().as_bytes()),
            None => remove(&self.files_before, number),
        };
    }

    /// Of every mouse, connected or not, on every desktop.
    pub fn speeds_before(&self) -> BTreeMap<(SpeedKeeper, String), SpeedBefore> {
        let mut all = BTreeMap::new();
        for keeper in SpeedKeeper::ALL {
            let files = fs::read_dir(self.speeds(keeper));
            for id in { files.into_iter().flatten().flatten() }
                .filter_map(|file| file.file_name().into_string().ok())
            {
                if let Some(before) = self.speed_before(keeper, &id) {
                    all.insert((keeper, id), before);
                }
            }
        }
        all
    }

    /// `None`: we have not changed it.
    fn speed_before(&self, keeper: SpeedKeeper, id: &str) -> Option<SpeedBefore> {
        let text = own_files::text(&file_of(&self.speeds(keeper), id).ok()?).ok()?;
        let mut lines = text.lines();
        let speed = lines.next()?.trim().parse().ok();
        Some(SpeedBefore {
            speed: speed.filter(|s: &f64| s.is_finite())?,
            is_owed: lines.next() == Some(OWED),
            ours: { lines.next().unwrap_or_default().split(' ') }
                .filter_map(|speed| speed.parse().ok())
                .collect(),
        })
    }

    /// Before the first change, because afterwards nobody knows it any more.
    pub fn remember_speed(
        &self,
        keeper: SpeedKeeper,
        id: &str,
        before: &SpeedBefore,
    ) -> Result<(), Error> {
        let failed = |e| {
            Error::Failed(format!(
                "The speed was not changed, because the one of now could not be noted: {e}."
            ))
        };
        self.note_speed(keeper, id, before).map_err(failed)
    }

    /// The mouse was given back.
    pub fn owe_speed(
        &self,
        keeper: SpeedKeeper,
        id: &str,
        before: &SpeedBefore,
    ) -> Result<(), Error> {
        let failed = |e| {
            Error::Failed(format!(
                "It could not be noted that the pointer gets its old speed back: {e}. See whether it \
                 has it."
            ))
        };
        self.note_speed(keeper, id, before).map_err(failed)
    }

    fn note_speed(&self, keeper: SpeedKeeper, id: &str, before: &SpeedBefore) -> io::Result<()> {
        let owed = if before.is_owed { OWED } else { "" };
        // Written so that reading it gives exactly the same number.
        let mut text = format!("{}\n{owed}", before.speed);
        for (i, speed) in before.ours.iter().enumerate() {
            text += if i == 0 { "\n" } else { " " };
            text += &speed.to_string();
        }
        self.files
            .write_for(&self.speeds(keeper), id, text.as_bytes())
    }

    /// The speed of the pointer before we changed it first, a file for each model.
    fn speeds(&self, keeper: SpeedKeeper) -> PathBuf {
        self.state.join(match keeper {
            // From when there was no other.
            SpeedKeeper::Kde => "speeds",
            SpeedKeeper::Gnome => "speeds-gnome",
            SpeedKeeper::Cinnamon => "speeds-cinnamon",
            SpeedKeeper::Mate => "speeds-mate",
        })
    }

    /// It is put back.
    pub fn forget_speed(&self, keeper: SpeedKeeper, id: &str) {
        // If it stays, the same is put back once more some day.
        let _ = remove(&self.speeds(keeper), id);
    }

    /// Fails if there are some that nobody can read: they must not be replaced.
    pub fn touchpad_notes(&self) -> Result<Vec<Note>, Error> {
        let failed = |why: String| {
            let file = self.touchpads.display();
            Error::Failed(format!(
                "Touchpads are not changed, because what they had before is noted in {file}, and \
                 {why}."
            ))
        };
        let text = match read(&self.touchpads) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(vec![]),
            Err(e) => return Err(failed(e.to_string())),
            Ok(text) => String::from_utf8(text).map_err(|e| failed(e.to_string()))?,
        };
        // First of all: it can have settings and desktops that we do not know.
        let table = text.parse::<toml::Table>();
        let version = table.as_ref().ok().and_then(|table| table.get("version"));
        if version.and_then(toml::Value::as_integer) > Some(NOTES_VERSION) {
            return Err(failed("a newer Ratonera wrote it".into()));
        }
        match table.and_then(toml::Table::try_into::<Notes>) {
            Ok(notes) => Ok(notes.notes),
            Err(e) => {
                // Nothing here can be put back any more, and that must not last for ever.
                self.files
                    .keep_broken(&self.touchpads)
                    .map_err(|_| failed(e.message().replace('\n', "; ")))?;
                Ok(vec![])
            }
        }
    }

    /// Before a change, because afterwards nobody knows any more what was before.
    pub fn note_touchpads(&self, notes: &[Note]) -> Result<(), Error> {
        let written = || {
            if notes.is_empty() {
                return match fs::remove_file(&self.touchpads) {
                    Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
                    _ => Ok(()),
                };
            }
            let notes = Notes {
                version: NOTES_VERSION,
                notes: notes.to_vec(),
            };
            let text = toml::to_string_pretty(&notes).map_err(io::Error::other)?;
            self.files.replace(&self.touchpads, text.as_bytes())
        };
        written().map_err(|e| {
            Error::Failed(format!(
                "The touchpad was not changed, because what it has now could not be noted: {e}."
            ))
        })
    }
}

/// The second line of a speed that has to be put back.
const OWED: &str = "put it back";

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const MOUSE: &str = "usb-1234-5678";

    struct Home(PathBuf, Store);

    impl Home {
        fn new() -> Self {
            let root = ratonera_sim::temp::folder("store");
            let store = Store::new(&root.join("config"), &root.join("state"));
            Home(root, store)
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

    /// Whoever asks, and whatever the settings or a file say.
    #[test]
    fn only_the_name_of_a_mouse_becomes_one_of_a_file() {
        let home = Home::new();
        fs::create_dir_all(home.0.join("state/given-back")).unwrap();
        let mine = home.0.join("mine");
        fs::write(&mine, "precious").unwrap();
        let store = &home.1;
        let long = "x".repeat(201);
        let whole = mine.to_str().unwrap();
        for id in [whole, "../../mine", "../mine", "..", ".", "", "a/b", &long] {
            let file = DeviceSpec {
                id: id.into(),
                ..device::builtin()[0].clone()
            };
            let before = SpeedBefore {
                speed: 0.5,
                is_owed: false,
                ours: vec![],
            };
            assert!(store.note_given_back(id).is_err(), "{id}");
            assert!(store.use_with_keys(id).is_err(), "{id}");
            assert!(
                store.remember_speed(SpeedKeeper::Kde, id, &before).is_err(),
                "{id}"
            );
            assert!(store.write_own_file(&file).is_err(), "{id}");
            assert!(store.forget_with_keys(Some(id)).is_err(), "{id}");
            store.note_file(id, Some(&file));
            store.note_file(id, None);
            store.forget_given_back(id);
            store.forget_speed(SpeedKeeper::Kde, id);
            assert!(!store.may_use_with_keys(id), "{id}");
            assert_eq!(store.speed_before(SpeedKeeper::Kde, id), None);
            assert_eq!(store.file_before(id), None);
            assert_eq!(fs::read_to_string(&mine).unwrap(), "precious", "{id}");
        }
        store.note_given_back(MOUSE).unwrap();
        fs::write(home.0.join("state/given-back/.mouse.new"), "").unwrap();
        assert_eq!(store.given_back(), [MOUSE.to_owned()].into());
    }

    #[test]
    fn what_is_remembered_beside_the_settings() {
        let home = Home::new();
        assert!(!home.1.is_start_decided());
        home.1.start_is_decided().unwrap();
        assert!(home.1.is_start_decided());
        // Nowhere to note it.
        home.1.pause(true);
        assert!(!home.1.is_paused());
        let folders = [home.0.join("config"), home.0.join("state")];
        let store = Store::new(&folders[0], &folders[1]).for_session(&home.0.join("run"));
        for on in [true, false] {
            store.pause(on);
            assert_eq!(store.is_paused(), on);
        }
        for id in ["one", "two", "three"] {
            home.1.use_with_keys(id).unwrap();
        }
        let left = || ["one", "two", "three"].map(|id| home.1.may_use_with_keys(id));
        home.1.forget_with_keys(Some("one")).unwrap();
        assert_eq!(left(), [false, true, true]);
        for _ in 0..2 {
            home.1.forget_with_keys(None).unwrap();
            assert_eq!(left(), [false; 3]);
        }
    }

    #[test]
    fn the_steps_stay_as_they_are() {
        let home = Home::new();
        let ours = "[g502-x-plus.default]\nstage = 1\ndpi = 1600\ninstead_of = 800\n\n\
                    [g502-x-plus.game]\nstage = 0\ndpi = 400\n\n\
                    [usb-1234-5678.default]\nstage = 2\ndpi = 3200\n";
        fs::create_dir_all(home.0.join("state")).unwrap();
        fs::write(&home.1.steps, ours).unwrap();
        let steps = home.1.last_steps();
        assert_eq!(steps.len(), 2);
        fs::remove_file(&home.1.steps).unwrap();
        home.1.note_steps(&steps).unwrap();
        assert_eq!(fs::read_to_string(&home.1.steps).unwrap(), ours);
    }

    /// To open a pipe waits for somebody who writes into it, which nobody may ever do.
    #[test]
    fn a_pipe_in_the_place_of_a_file() {
        let home = Home::new();
        let mut saved = Saved::default();
        home.1.save(&mut saved, named("good")).unwrap();
        let pipe = |path: &Path| {
            let _ = fs::remove_file(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            let made = std::process::Command::new("mkfifo").arg(path).status();
            assert!(made.unwrap().success());
        };
        let backup = home.1.settings.backups().remove(0).1;
        for path in [&home.1.settings.path, &home.1.touchpads, &backup] {
            pipe(path);
        }
        for path in [
            &home.1.speeds(SpeedKeeper::Kde).join("mouse"),
            &home.1.hold_key,
            &home.1.steps,
        ] {
            pipe(path);
        }
        let (done, is_done) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut saved = home.1.load();
            assert!(saved.trouble.is_some() && !home.1.is_changed(&saved));
            assert!(home.1.save(&mut saved, named("new")).is_err());
            assert!(home.1.touchpad_notes().is_err());
            assert_eq!(home.1.speed_before(SpeedKeeper::Kde, "mouse"), None);
            assert_eq!(home.1.key_note(), KeyNote::default());
            assert!(home.1.last_steps().is_empty());
            // The program may end as soon as it hears that all is done, and leave the folder.
            drop(home);
            done.send(()).unwrap();
        });
        is_done.recv_timeout(Duration::from_secs(10)).unwrap();
    }

    #[test]
    fn the_speed_from_before() {
        let mut home = Home::new();
        assert_eq!(home.1.speed_before(SpeedKeeper::Kde, "mouse"), None);
        let before = |speed, is_owed| SpeedBefore {
            speed,
            is_owed,
            ours: vec![0.1 + 0.2, -1.0],
        };
        for speed in [0.25, -0.1, 0.1 + 0.2, 0.0, -1.0] {
            for note in [before(speed, true), before(speed, false)] {
                home.1
                    .remember_speed(SpeedKeeper::Kde, "mouse", &note)
                    .unwrap();
                assert_eq!(home.1.speed_before(SpeedKeeper::Kde, "mouse"), Some(note));
            }
        }
        home.1
            .owe_speed(SpeedKeeper::Kde, "mouse", &before(-1.0, true))
            .unwrap();
        assert_eq!(
            home.1.speed_before(SpeedKeeper::Kde, "mouse"),
            Some(before(-1.0, true))
        );
        home.1.files.may = |_| Err(ErrorKind::StorageFull.into());
        let refused = home
            .1
            .remember_speed(SpeedKeeper::Kde, "mouse", &before(0.5, false));
        assert!(refused.is_err());
        assert_eq!(
            home.1.speed_before(SpeedKeeper::Kde, "mouse"),
            Some(before(-1.0, true))
        );
        // From 0.6.0. Without a second word nothing is owed.
        fs::write(home.1.speeds(SpeedKeeper::Kde).join("mouse"), "0.25\n").unwrap();
        assert_eq!(
            home.1.speed_before(SpeedKeeper::Kde, "mouse"),
            Some(SpeedBefore {
                ours: vec![],
                ..before(0.25, false)
            })
        );
        for rubbish in ["", "fast", "NaN", "inf"] {
            fs::write(home.1.speeds(SpeedKeeper::Kde).join("mouse"), rubbish).unwrap();
            assert_eq!(
                home.1.speed_before(SpeedKeeper::Kde, "mouse"),
                None,
                "{rubbish}"
            );
        }
        home.1.forget_speed(SpeedKeeper::Kde, "mouse");
        assert!(!home.1.speeds(SpeedKeeper::Kde).join("mouse").exists());
    }
}
