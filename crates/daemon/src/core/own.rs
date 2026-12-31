//! "Set up buttons": the person's own device files, as part of `Core`. A mouse is added, described anew
//! and forgotten here, and what is set for it goes with it.
use super::{Core, Known, Look, number, refused};
use crate::orders::{Order, Seen};
use crate::own_files::{self, OwnFile};
use ratonera_ipc::{DescribedBy, Error, Link, Result, SharedMouse};
use ratonera_model::ipc::MouseKey;
use ratonera_model::{Description, DeviceSpec, Mouse, Path, device};
use std::collections::BTreeSet;
use std::path::PathBuf;

/// Why what was set for a mouse is still under its old name.
enum NotRenamed {
    /// The settings file has a mistake that the person has to repair first. They are told of it
    /// (`Saved::trouble`, `Unusable::trouble`).
    FileIsWrong,
    /// In plain words, without a full stop.
    NotSaved(String),
}

impl Core {
    /// All that there are now (`own_files::read_all`). Returns those that can be used, for whoever
    /// looks for mice next (`Core::seen`).
    pub fn own_files(&mut self, all: Vec<OwnFile>) -> Vec<DeviceSpec> {
        if self.look == Look::Asked {
            self.look = Look::Begun;
        }
        self.own_files = all;
        let files = self.own_files.iter();
        files.filter_map(|f| f.spec.clone().ok()).collect()
    }

    fn own_file(&self, mouse: &Known) -> Option<(&std::path::Path, &DeviceSpec)> {
        file_for(&self.own_files, mouse)
    }

    /// Before it is replaced or taken away. Refuses if it is not as it was at the last look: what
    /// somebody has written into it since would be lost.
    fn own_file_now(&mut self, key: MouseKey) -> Result<Option<(PathBuf, DeviceSpec)>> {
        let mouse = self.mice.get(&key).ok_or(Error::NoSuchMouse)?;
        let files = own_files::read_all(self.store.devices());
        let now = file_for(&files, mouse).map(|(path, own)| (path.to_owned(), own.clone()));
        let spec = now.as_ref().map(|(_, own)| own.clone());
        let spec = spec.or_else(|| device::find(&mouse.seen.mouse.id));
        if spec != mouse.seen.mouse.spec {
            self.orders.push(Order::Look);
            return refused(
                "The file of this mouse was changed elsewhere. Look at it and try again.",
            );
        }
        Ok(now)
    }

    pub(super) fn described_by(&self, mouse: &Known) -> DescribedBy {
        match self.own_file(mouse) {
            // Until the next look it still has the one from before.
            Some((path, own)) if mouse.seen.mouse.spec.as_ref() == Some(own) => {
                DescribedBy::Person {
                    file: path.display().to_string(),
                    replaces_ours: device::find(&mouse.seen.mouse.id).is_some(),
                }
            }
            _ if mouse.seen.mouse.spec.is_some() => DescribedBy::Ratonera,
            _ => DescribedBy::Nobody,
        }
    }

    pub(super) fn may_be_described(&self, key: MouseKey) -> Result<()> {
        let mouse = self.mice.get(&key).ok_or(Error::NoSuchMouse)?;
        if self.own_file(mouse).is_none() && device::find(&mouse.seen.mouse.id).is_some() {
            return refused("Ratonera has a description of this mouse already.");
        }
        if mouse.seen.is_receiver {
            return refused(
                "Linux shows only the receiver of this mouse, and other mice can use it too. The \
                 mouse works without a name.",
            );
        }
        if matches!(self.link(mouse), Link::AsksFirst | Link::NoPermission) {
            return refused("This mouse is not used yet.");
        }
        let buttons = mouse.mouse.capabilities.buttons.as_ref();
        if buttons.is_some_and(|b| b.path != Path::Generic) {
            return refused("The buttons of this mouse can only be described in its file.");
        }
        Ok(())
    }

    pub fn add_mouse(&mut self, key: MouseKey, description: &Description) -> Result<()> {
        self.may_be_described(key)?;
        let mouse = &self.mice[&key];
        let file = description.file(&mouse.mouse);
        let file = file.map_err(|problems| Error::Refused(problems.to_string()))?;
        self.own_file_now(key)?;
        let mouse = &self.mice[&key];
        if let Some(old) = mouse.mouse.spec.clone() {
            self.rename_buttons(&old, &file.id)?;
        }
        self.store.write_own_file(&file)?;
        self.orders.push(Order::Look);
        Ok(())
    }

    pub fn forget_mouse(&mut self, key: MouseKey) -> Result<()> {
        let (path, own) = self.own_file_now(key)?.ok_or_else(not_added)?;
        let mouse = &self.mice[&key].seen.mouse;
        let after = Mouse {
            spec: device::find(&mouse.id),
            ..mouse.clone()
        };
        // The file first: as long as it is there, the settings have to be under its name.
        let kept = self.store.forget_own_file(&path)?;
        if let Err(e) = self.rename_buttons(&own, &after.model()) {
            let _ = std::fs::rename(kept, path);
            return Err(e);
        }
        self.orders.push(Order::Look);
        Ok(())
    }

    pub fn share_mouse(&self, key: MouseKey) -> Result<SharedMouse> {
        let mouse = self.mice.get(&key).ok_or(Error::NoSuchMouse)?;
        let (_, own) = self.own_file(mouse).ok_or_else(not_added)?;
        Ok(SharedMouse::of(&own.to_share()))
    }

    /// The settings do not depend on `old` any more, and belong to `id`: both files know them then.
    fn rename_buttons(&mut self, old: &DeviceSpec, id: &str) -> Result<()> {
        self.read_again();
        let mut settings = self.saved.settings.clone();
        settings.without_names(old);
        if let Some(part) = settings.mice.remove(&old.id) {
            settings.mice.insert(id.into(), part);
        }
        if settings != self.saved.settings {
            let before = self.configs();
            self.store.save(&mut self.saved, settings)?;
            self.preview = None;
            self.follow(before, &BTreeSet::new());
        }
        Ok(())
    }

    /// Its device file has changed, come or gone.
    pub(super) fn described_anew(&mut self, key: MouseKey, seen: Seen) {
        self.stop_listening(key);
        let had = self.mice[&key].seen.mouse.spec.clone();
        let problem = self.take_along(vec![had], &seen.mouse);
        let mouse = self.mice.get_mut(&key).expect("one of them");
        mouse.id = seen.mouse.model();
        mouse.mouse = seen.mouse.clone();
        mouse.seen = seen;
        mouse.begin_anew();
        mouse.problems.extend(problem);
        let mouse = mouse.mouse.clone();
        self.check_file(&mouse);
        // Its loop knows the old file.
        if !self.rest.is_empty() && self.mice[&key].is_running {
            self.orders.push(Order::End(key));
            self.mice.get_mut(&key).expect("one of them").is_running = false;
        }
        self.start(key);
    }

    /// The name of a mouse in the settings changes with its device file. What was set for it goes
    /// with it, from the files that it `had` (`None`: from its number). Returns what went wrong, if
    /// the person does not see it already.
    pub(super) fn take_along(
        &mut self,
        had: Vec<Option<DeviceSpec>>,
        mouse: &Mouse,
    ) -> Option<String> {
        let number = number(mouse);
        for file in had {
            // Then the next time that the mouse comes is another chance.
            match self.rename(&number, file, &mouse.model()) {
                Ok(()) => {}
                Err(NotRenamed::FileIsWrong) => return None,
                Err(NotRenamed::NotSaved(why)) => return Some(why),
            }
        }
        let is_own = |file: &&DeviceSpec| device::named(&file.id).as_ref() != Some(*file);
        let own = mouse.spec.as_ref().filter(is_own);
        self.store.note_file(&number, own);
        None
    }

    fn rename(
        &mut self,
        number: &str,
        file: Option<DeviceSpec>,
        new: &str,
    ) -> std::result::Result<(), NotRenamed> {
        let old = file.as_ref().map_or(number, |f| &f.id);
        if old == new {
            return Ok(());
        }
        // Another mouse may go on under the old name.
        let files = self.own_files.iter().filter_map(|f| f.spec.as_ref().ok());
        let is_free = !{ files }.any(|f| f.id == old) && device::named(old).is_none();
        self.speeds_before.renamed(&self.store, old, new, is_free);
        self.read_again();
        self.steps.renamed(old, new, self.clock.now());
        if self.given_back.contains(old) {
            // Without the note this service still knows it.
            let _ = self.store.note_given_back(new);
            self.given_back.insert(new.into());
            if is_free {
                self.store.forget_given_back(old);
                self.given_back.remove(old);
            }
        }
        let saved = &self.saved;
        let is_whole =
            saved.trouble.is_none() && ![old, new].iter().any(|id| saved.mice.contains_key(*id));
        let mut settings = saved.settings.clone();
        if let Some(file) = &file {
            settings.without_names(file);
        }
        if !is_whole {
            return Err(NotRenamed::FileIsWrong);
        }
        // What is there already for the new name stays.
        let part = settings.mice.get(old).cloned();
        let Some(part) = part.filter(|_| !settings.mice.contains_key(new)) else {
            return Ok(());
        };
        settings.mice.insert(new.into(), part);
        if is_free {
            settings.mice.remove(old);
        }
        self.store.save(&mut self.saved, settings).map_err(|e| {
            let failed = e.to_string();
            let failed = failed.trim_end_matches('.');
            NotRenamed::NotSaved(format!(
                "what was set for it is still under the name {old}. {failed}"
            ))
        })
    }
}

fn not_added() -> Error {
    Error::Refused("You have not added this mouse.".into())
}

/// The one that is used for this mouse.
fn file_for<'a>(
    files: &'a [OwnFile],
    mouse: &Known,
) -> Option<(&'a std::path::Path, &'a DeviceSpec)> {
    let usable = files.iter();
    let mut usable = usable.filter_map(|f| Some((f.path.as_path(), f.spec.as_ref().ok()?)));
    usable.find(|(_, spec)| spec.matches.accepts(&mouse.seen.mouse.id))
}
