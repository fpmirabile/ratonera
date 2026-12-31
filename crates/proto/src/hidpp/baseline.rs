//! What the mouse was like before we took it over, kept in a file until it is like that again.
//! The file is also the marker: while it exists, a restore is owed, whoever wrote it and however
//! that program ended.
use crate::{Error, Result};
use ratonera_model::MouseId;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

const PREFIX: &str = "restore-";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Baseline {
    /// 0x8100: 1 the mouse on its own, 2 host mode.
    pub mode: u8,
    /// 0x8110, one byte per slot. `None`: the button table was never touched.
    pub table: Option<Vec<u8>>,
    pub dpi: Option<u16>,
    pub report_rate_hz: Option<u16>,
    /// We may be driving the lights. Left out otherwise, so that an older program can read it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub lights: bool,
    /// Which of its stored profiles the mouse used: in host mode it does not say so any more. Left
    /// out for the first one, for the same reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<u16>,
    /// `dpi` may not be what the person chose last: the mouse has left host mode by itself since, as
    /// when it is switched off and on, or DPI shift may have been down when it was read. Then the
    /// profile in the mouse has the last word. Left out otherwise.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dpi_in_doubt: bool,
}

impl Baseline {
    /// Writing back a table without exactly one left click would leave the user without it. All
    /// zeros is what some mice answer when they do not want to say.
    fn is_usable(&self) -> bool {
        matches!(self.mode, 1 | 2)
            && self.table.as_ref().is_none_or(|t| {
                t.len() <= 16
                    && t.iter().all(|sends| *sends <= 16)
                    && t.iter().filter(|sends| **sends == 1).count() == 1
            })
    }
}

/// The marker of one mouse.
pub struct Marker {
    dir: PathBuf,
    path: PathBuf,
}

impl Marker {
    pub fn new(dir: &Path, key: u64) -> Self {
        Marker {
            dir: dir.to_owned(),
            path: dir.join(format!("{PREFIX}{key:016x}.json")),
        }
    }

    /// `Err(Invalid)`: a restore is owed, but the file does not say what to restore.
    pub fn load(&self) -> Result<Option<Baseline>> {
        let text = match fs::read(&self.path) {
            Ok(text) => text,
            Err(e) if is_missing(&e) => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        match serde_json::from_slice::<Baseline>(&text) {
            Ok(b) if b.is_usable() => Ok(Some(b)),
            _ => Err(Error::Invalid(
                "the saved state of the mouse is damaged".into(),
            )),
        }
    }

    /// On the disk when this returns: a crash of the computer does not switch off a wireless mouse.
    pub fn save(&self, baseline: &Baseline) -> Result<()> {
        if !baseline.is_usable() {
            return Err(Error::Refused(
                "the button table of the mouse cannot be put back later".into(),
            ));
        }
        let text = serde_json::to_vec(baseline).map_err(io::Error::from)?;
        fs::create_dir_all(&self.dir)?;
        let new = self.path.with_extension("new");
        let mut file = fs::File::create(&new)?;
        file.write_all(&text)?;
        file.sync_all()?;
        fs::rename(&new, &self.path)?;
        fs::File::open(&self.dir)?.sync_all()?;
        Ok(())
    }

    pub fn delete(&self) -> Result<()> {
        match fs::remove_file(&self.path) {
            Err(e) if !is_missing(&e) => Err(e.into()),
            _ => Ok(()),
        }
    }
}

/// There is no such file, or not even such a folder.
fn is_missing(e: &io::Error) -> bool {
    matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}

/// How many mice are waiting for a hand-back. Needs no mouse, so the user can be told "if a button
/// does not respond, switch the mouse off and on" while it sleeps. The error names the folder: then
/// nobody knows whether something is owed.
pub fn restores_owed(dir: &Path) -> io::Result<usize> {
    let entries = fs::read_dir(dir).and_then(Iterator::collect::<io::Result<Vec<_>>>);
    let names = match entries {
        Ok(entries) => entries.into_iter().map(|e| e.file_name()),
        Err(e) if is_missing(&e) => return Ok(0),
        Err(e) => {
            let what = format!("cannot read {}: {e}", dir.display());
            return Err(io::Error::new(e.kind(), what));
        }
    };
    let names = names.filter_map(|name| name.into_string().ok());
    let owed = names.filter(|name| name.starts_with(PREFIX) && name.ends_with(".json"));
    Ok(owed.count())
}

/// The same mouse gets the same key over the cable and over the receiver, in every process.
/// `identity` is unit and model id from the mouse. The unit id is private: only
/// this hash is kept, in the user's own folder, and neither may be logged.
pub fn key(identity: Option<&[u8]>, id: &MouseId) -> u64 {
    let fallback = [id.vendor, id.product, id.child.unwrap_or(0)].map(u16::to_be_bytes);
    hash(identity.unwrap_or(fallback.as_flattened()))
}

/// FNV-1a: the hasher of the standard library may change between versions.
fn hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hidpp::tests::TempDir;

    fn baseline(table: &[u8]) -> Baseline {
        Baseline {
            mode: 1,
            table: Some(table.to_vec()),
            dpi: Some(1200),
            report_rate_hz: Some(1000),
            lights: false,
            profile: None,
            dpi_in_doubt: false,
        }
    }

    #[test]
    fn saved_found_and_deleted() {
        let dir = TempDir::new();
        let state = dir.path().join("not/yet/there");
        let marker = Marker::new(&state, 7);
        assert!(marker.load().unwrap().is_none());
        assert_eq!(restores_owed(&state).unwrap(), 0);
        marker.save(&baseline(&[1, 2, 3])).unwrap();
        let again = Marker::new(&state, 7);
        assert_eq!(again.load().unwrap(), Some(baseline(&[1, 2, 3])));
        assert!(Marker::new(&state, 8).load().unwrap().is_none());
        assert_eq!(restores_owed(&state).unwrap(), 1);
        again.delete().unwrap();
        again.delete().unwrap();
        assert_eq!(restores_owed(&state).unwrap(), 0);
    }

    /// The power can fail while it is written, and then the old one has to be there still.
    #[test]
    fn a_new_record_does_not_touch_the_old_one() {
        let dir = TempDir::new();
        let marker = Marker::new(dir.path(), 7);
        marker.save(&baseline(&[1, 2, 3])).unwrap();
        let old = fs::File::open(&marker.path).unwrap();
        marker.save(&baseline(&[3, 1, 2])).unwrap();
        let old: Baseline = serde_json::from_reader(old).unwrap();
        assert_eq!(old, baseline(&[1, 2, 3]));
        assert_eq!(marker.load().unwrap(), Some(baseline(&[3, 1, 2])));
    }

    #[test]
    fn what_older_programs_do_not_know_is_named_only_when_needed() {
        let dir = TempDir::new();
        let marker = Marker::new(dir.path(), 7);
        let mut owed = baseline(&[1, 2, 3]);
        marker.save(&owed).unwrap();
        let text = fs::read_to_string(&marker.path).unwrap();
        for newer in ["lights", "profile", "dpi_in_doubt"] {
            assert!(!text.contains(newer), "{newer}");
        }
        assert_eq!(marker.load().unwrap(), Some(owed.clone()));
        (owed.lights, owed.profile, owed.dpi_in_doubt) = (true, Some(2), true);
        marker.save(&owed).unwrap();
        assert_eq!(marker.load().unwrap(), Some(owed));
    }

    /// Not being able to look is not the same as finding nothing: a restore may be owed.
    #[test]
    fn a_marker_that_cannot_be_read() {
        let dir = TempDir::new();
        let marker = Marker::new(dir.path(), 7);
        fs::create_dir(&marker.path).unwrap();
        assert!(matches!(marker.load(), Err(Error::Io(_))));
        assert!(marker.delete().is_err());
    }

    /// Nor is a folder that cannot be read an empty one. A link to itself stops root too.
    #[test]
    fn a_folder_that_cannot_be_read() {
        let dir = TempDir::new();
        let state = dir.path().join("state");
        std::os::unix::fs::symlink(&state, &state).unwrap();
        let why = restores_owed(&state).unwrap_err().to_string();
        assert!(why.contains(state.to_str().unwrap()), "{why}");
    }

    #[test]
    fn a_table_without_a_left_click_is_no_baseline() {
        let dir = TempDir::new();
        let marker = Marker::new(dir.path(), 7);
        for bad in [&[0, 0, 0][..], &[2, 3], &[1, 1], &[1, 17]] {
            assert!(marker.save(&baseline(bad)).is_err());
            assert_eq!(restores_owed(dir.path()).unwrap(), 0);
            let text = serde_json::to_vec(&baseline(bad)).unwrap();
            fs::write(&marker.path, text).unwrap();
            assert!(matches!(marker.load(), Err(Error::Invalid(_))));
            marker.delete().unwrap();
        }
        fs::write(&marker.path, "{").unwrap();
        assert!(matches!(marker.load(), Err(Error::Invalid(_))));
        assert_eq!(restores_owed(dir.path()).unwrap(), 1);
    }
}
