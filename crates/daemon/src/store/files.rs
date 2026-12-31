//! Writes and reads the files of the service so that nothing is lost, whatever they are about.
use ratonera_ipc::{beside, content};
use ratonera_model::{device, not_a_model};
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Of settings, which are a few thousand bytes for most people. Also with thousands of macros they are
/// not nearly as many. More than a client can send, for whoever writes the file by hand, but not much
/// more: reading one full of mistakes takes some hundred times the memory.
const MAX_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Clone, Copy)]
pub struct Files {
    /// Asked before each step of writing a file. Tests let one fail.
    pub may: fn(Step) -> io::Result<()>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Create,
    Write,
    Sync,
    Rename,
}

impl Files {
    pub fn new() -> Self {
        Files { may: |_| Ok(()) }
    }

    /// A copy beside it, with the time in its name.
    pub fn keep_broken(&self, file: &Path) -> io::Result<()> {
        let text = match read(file) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            text => text?,
        };
        let end = format!("broken-{}", date(SystemTime::now()));
        self.replace(&beside(file, &end), &text)
    }

    /// The file of this mouse in one of our folders.
    pub fn write_for(&self, folder: &Path, id: &str, text: &[u8]) -> io::Result<()> {
        self.replace(&file_of(folder, id)?, text)
    }

    pub fn make_empty(&self, folder: &Path, id: &str) -> io::Result<()> {
        self.write_for(folder, id, &[])
    }

    /// At every moment, also if the power fails, the file has either the old or the new content.
    /// A link, as people who keep their settings elsewhere have, stays one.
    pub fn replace(&self, file: &Path, text: &[u8]) -> io::Result<()> {
        let file = target(file.to_owned());
        let folder = file.parent().unwrap_or(Path::new("/"));
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(folder)?;
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        let new = folder.join(format!(".{name}.new"));
        let written = || {
            (self.may)(Step::Create)?;
            let mut out = OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&new)?;
            (self.may)(Step::Write)?;
            out.write_all(text)?;
            (self.may)(Step::Sync)?;
            out.sync_all()?;
            (self.may)(Step::Rename)?;
            fs::rename(&new, &file)
        };
        if let Err(e) = written() {
            let _ = fs::remove_file(&new);
            return Err(e);
        }
        // From here on it is the new one. This only makes sure that it still is after a power cut.
        let _ = File::open(folder).and_then(|folder| folder.sync_all());
        Ok(())
    }
}

/// Nothing but the name of a mouse becomes the name of a file here, wherever it is from: anything else
/// could lead out of our folder.
pub fn file_of(folder: &Path, id: &str) -> io::Result<PathBuf> {
    match device::is_id(id) {
        true => Ok(folder.join(id)),
        false => Err(io::Error::new(ErrorKind::InvalidInput, not_a_model(id))),
    }
}

pub fn remove(folder: &Path, id: &str) -> io::Result<()> {
    fs::remove_file(file_of(folder, id)?)
}

pub fn read(path: &Path) -> io::Result<Vec<u8>> {
    content(path, MAX_BYTES)
}

/// Where a link leads, also if nothing is there yet.
fn target(file: PathBuf) -> PathBuf {
    let mut file = file;
    // As many as Linux follows.
    for _ in 0..40 {
        let Ok(next) = fs::read_link(&file) else {
            break;
        };
        // A relative one starts from the folder of the link.
        file = file.with_file_name("").join(next);
    }
    file
}

/// Like `2026-12-29-141530`, in UTC, for the name of a file.
pub fn date(time: SystemTime) -> String {
    let seconds = time
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let (mut days, rest) = (seconds / 86_400, seconds % 86_400);
    let is_leap = |y: u64| y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400));
    let mut year = 1970;
    while days >= 365 + u64::from(is_leap(year)) {
        days -= 365 + u64::from(is_leap(year));
        year += 1;
    }
    let february = 28 + u64::from(is_leap(year));
    let mut month = 1;
    for length in [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31] {
        if days < length {
            break;
        }
        days -= length;
        month += 1;
    }
    let (hour, minute, second) = (rest / 3600, rest / 60 % 60, rest % 60);
    let day = days + 1;
    format!("{year}-{month:02}-{day:02}-{hour:02}{minute:02}{second:02}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn dates() {
        let at = |s| date(UNIX_EPOCH + Duration::from_secs(s));
        assert_eq!(at(0), "1970-01-01-000000");
        assert_eq!(at(951_827_696), "2000-02-29-123456");
        assert_eq!(at(1_798_761_599), "2026-12-31-235959");
        assert_eq!(at(1_798_761_600), "2027-01-01-000000");
    }
}
