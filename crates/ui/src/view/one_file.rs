//! All settings in one file, on the page "Settings": to save them, and to use those of such a file.
//! It may be from a stranger, so what is in it is said before.
use super::memory::Thing;
use super::news::Request;
use super::{Place, View};
use ratonera_model::AllSettings;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    Save,
    Bring,
}

/// What became of `Request::OneFile`.
#[derive(Debug, Clone, PartialEq)]
pub enum Came {
    /// The person has changed their mind.
    Nothing,
    /// This desktop has no window to choose a file. With a path to begin with.
    NoDialog(String),
    /// Where it is.
    Saved(String),
    /// Those that there are now, and those of the file.
    Read(Box<[AllSettings; 2]>),
}

/// As far as it is, for as long as the page is open.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct OneFile {
    /// The path has to be typed.
    pub typed: Option<(Way, String)>,
    /// As in `Came::Read`. Nothing is changed yet.
    read: Option<Box<[AllSettings; 2]>>,
    /// What came of it, or why nothing did.
    pub said: Option<Result<String, String>>,
}

impl OneFile {
    /// What somebody who uses the file has afterwards, and what to think of before.
    pub fn question(&self) -> Option<(String, String)> {
        let [_, file] = &**self.read.as_ref()?;
        let inside = format!(
            "This replaces your settings with {}. A backup of them is kept.",
            file.inside().trim_end_matches('.')
        );
        Some((inside, file.warning().unwrap_or_default()))
    }
}

impl View {
    pub fn one_file(&self) -> Option<&OneFile> {
        (self.place == Place::Settings).then_some(&self.one_file)
    }

    fn one_file_mut(&mut self) -> Option<&mut OneFile> {
        (self.place == Place::Settings).then_some(&mut self.one_file)
    }

    pub fn save_to_file(&mut self) {
        self.choose_file(Way::Save);
    }

    pub fn bring_from_file(&mut self) {
        self.choose_file(Way::Bring);
    }

    fn choose_file(&mut self, way: Way) {
        if self.is_choosing {
            return self.tell("The file window is already open");
        }
        if let Some(file) = self.one_file_mut() {
            *file = OneFile::default();
            self.is_choosing = true;
            self.requests.push(Request::OneFile(way, None));
        }
    }

    pub(super) fn type_path(&mut self, path: &str) {
        if let Some(OneFile {
            typed: Some((_, typed)),
            said,
            ..
        }) = self.one_file_mut()
        {
            *typed = path.trim().into();
            *said = None;
        }
    }

    pub fn use_path(&mut self) {
        let Some(OneFile {
            typed: Some(typed),
            said,
            ..
        }) = self.one_file()
        else {
            return;
        };
        // A second click would find the file that the first one has made.
        if self.is_choosing || matches!(said, Some(Ok(_))) {
            return;
        }
        let (way, path) = typed.clone();
        self.is_choosing = true;
        self.requests.push(Request::OneFile(way, Some(path)));
    }

    pub(super) fn file_came(&mut self, way: Way, came: Result<Came, String>) {
        self.is_choosing = false;
        // The other window was open for as long as the person liked.
        if matches!(came, Ok(Came::Read(_))) && !self.is_busy() {
            self.show_settings();
        }
        let said = match &came {
            Ok(Came::Saved(path)) => Some(Ok(format!("Saved as {path}"))),
            Err(why) => Some(Err(why.clone())),
            _ => None,
        };
        let Some(file) = self.one_file_mut() else {
            return match (said, came) {
                (Some(Ok(said) | Err(said)), _) => self.tell(said),
                (_, Ok(Came::Read(_))) => {
                    self.tell("The file was not used. Choose it again in Settings.");
                }
                (_, Ok(Came::NoDialog(_))) => {
                    self.tell("No file window available. Enter the path in Settings.");
                }
                _ => {}
            };
        };
        file.said = said;
        match came {
            Ok(Came::NoDialog(path)) => file.typed = Some((way, path)),
            Ok(Came::Read(both)) => (file.typed, file.read) = (None, Some(both)),
            // What was typed can be corrected.
            Ok(Came::Nothing | Came::Saved(_)) | Err(_) => {}
        }
    }

    /// `old` was there until the service had `new`, and is in the file `kept`.
    pub(super) fn replaced(&mut self, old: &AllSettings, new: &AllSettings, kept: String) {
        // The device files of the time when the question came may be old by now. If the person was
        // faster, Ctrl+Z is on its way with those.
        if let Some([before, now]) = self.history.had_files(new, &old.own_files)
            && let Some(back) = self
                .document
                .brings_in
                .as_mut()
                .filter(|back| **back == before)
        {
            *back = now;
        }
        if let Some(file) = self.one_file_mut() {
            file.said = Some(Ok(format!("Your previous settings are in {kept}")));
        }
    }

    pub fn leave_file(&mut self) {
        if let Some(file) = self.one_file_mut() {
            *file = OneFile::default();
        }
    }

    pub fn use_file(&mut self) {
        let read = self.one_file_mut().and_then(|f| f.read.take());
        let Some([mut now, file]) = read.map(|both| *both) else {
            return;
        };
        // With a change that was still on its way.
        now.settings = self.document.shown.clone();
        if now == file {
            return self.tell("Your settings are already the same");
        }
        let [now, file] = [now, file].map(|all| Thing::All(Box::new(all)));
        let step = vec![[now, file.clone()]];
        self.history.add(step);
        self.want(file);
        self.hide_toast();
        self.announce_when_saved("Settings loaded from file".into());
    }
}
