//! All settings in one file, on the side of the client: it writes and reads the file, and the
//! service knows what the text means.
use crate::{Error, Result, Session, wire};
use ratonera_model::{AllSettings, printable};
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

/// What to call it.
pub const FILE_NAME: &str = "ratonera-settings.toml";

/// Or why not, in one sentence.
type Said<T> = std::result::Result<T, String>;

/// The text of such a file. Fails if nobody could bring it in again.
pub fn settings_text(all: &AllSettings) -> Result<String> {
    let home = std::env::home_dir();
    let text = all.text(home.as_deref());
    // As for whoever reads it.
    let read = AllSettings::parse(&text, home.as_deref()).map_err(Error::Refused);
    match read.and_then(|all| wire::encode(&all)) {
        Ok(_) => Ok(text),
        Err(why) => Err(Error::Refused(format!(
            "Your settings do not fit into a file that can be read again. {why}"
        ))),
    }
}

/// `replaces`: the person knows that a file with this name is there.
pub fn save_settings(service: &dyn Session, file: &Path, replaces: bool) -> Said<()> {
    let text = service.settings_text().map_err(|e| e.to_string())?;
    write(&text, file, replaces)
}

fn write(text: &str, file: &Path, replaces: bool) -> Said<()> {
    let written = || {
        if text.len() > AllSettings::MAX_BYTES {
            return Err(io::Error::other("it would be too large to be read again"));
        }
        if !replaces && fs::symlink_metadata(file).is_ok() {
            return Err(io::Error::other("there is a file with this name already"));
        }
        // Half a file is worse than none, and than the one from before.
        file.file_name().ok_or(ErrorKind::IsADirectory)?;
        let new = beside(file, "new");
        let mut options = OpenOptions::new();
        let mut out = options
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&new)?;
        let done = out.write_all(text.as_bytes());
        let done = done.and_then(|()| out.sync_all());
        done.and_then(|()| fs::rename(&new, file)).inspect_err(|_| {
            let _ = fs::remove_file(&new);
        })
    };
    written().map_err(|e| format!("Not saved as {}: {e}.", name(file)))
}

/// Or why not, in one sentence. The file may be from a stranger, or something else altogether.
pub fn read_settings(service: &dyn Session, file: &Path) -> Said<AllSettings> {
    let text = read(file)?;
    service.read_settings(&text).map_err(|e| e.to_string())
}

fn read(file: &Path) -> Said<String> {
    let content = content(file, AllSettings::MAX_BYTES as u64);
    let content = content.map_err(|e| format!("{} cannot be read: {e}.", name(file)))?;
    // The bus carries no other text, and in none of these are settings.
    let text = String::from_utf8(content).ok();
    Ok(text.filter(|t| !t.contains('\0')).unwrap_or_default())
}

/// As it can be shown.
fn name(file: &Path) -> String {
    printable(&file.display().to_string())
}

/// A name that nobody has yet, like that of `file` with this at its end.
pub fn beside(file: &Path, end: &str) -> PathBuf {
    let named = |end: String| {
        let mut name = file.file_name().unwrap_or_default().to_owned();
        name.push(end);
        file.with_file_name(name)
    };
    let names = (1..).map(|n| match n {
        1 => named(format!(".{end}")),
        n => named(format!(".{end}-{n}")),
    });
    let mut free = names.filter(|new| fs::symlink_metadata(new).is_err());
    free.next().expect("there are more names than files")
}

/// Of a file that somebody may have put there by hand.
pub fn content(path: &Path, most: u64) -> io::Result<Vec<u8>> {
    // Opening a pipe would wait for ever.
    let about = fs::metadata(path)?;
    if !about.is_file() {
        return Err(io::Error::other("it is not a file"));
    }
    if about.len() > most {
        return Err(io::Error::other("it is far too big"));
    }
    let mut content = vec![];
    File::open(path)?.take(most).read_to_end(&mut content)?;
    Ok(content)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_file_is_written_whole_or_not_at_all() {
        let name = format!("ratonera-one-file-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join(FILE_NAME);
        write("one", &file, false).unwrap();
        assert_eq!(read(&file).as_deref(), Ok("one"));
        let mode = fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let why = write("two", &file, false).unwrap_err();
        assert!(
            why.ends_with("there is a file with this name already."),
            "{why}"
        );
        assert_eq!(read(&file).as_deref(), Ok("one"));
        write("two", &file, true).unwrap();
        assert_eq!(read(&file).as_deref(), Ok("two"));
        // Left behind by a program that was ended while it wrote.
        let left = folder.join(format!("{FILE_NAME}.new"));
        fs::write(&left, "half").unwrap();
        write("three", &file, true).unwrap();
        assert_eq!(read(&file).as_deref(), Ok("three"));
        assert_eq!(read(&left).as_deref(), Ok("half"), "it is not ours to take");
        fs::remove_file(&left).unwrap();
        // Too much to be brought in again.
        let much = "x".repeat(AllSettings::MAX_BYTES + 1);
        assert!(write(&much, &file, true).is_err());
        for not_there in [&folder, &folder.join("no/such/folder"), Path::new("/")] {
            assert!(write("one", not_there, true).is_err());
        }
        let names = fs::read_dir(&folder).unwrap();
        assert_eq!(names.count(), 1, "nothing is left behind");
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn whatever_is_chosen_does_no_harm() {
        let name = format!("ratonera-one-file-{}-read", std::process::id());
        let folder = std::env::temp_dir().join(name);
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("file");
        // Without the bytes on the disk.
        File::create(&file).unwrap().set_len(1 << 40).unwrap();
        assert!(read(&file).unwrap_err().contains("far too big"));
        for no_text in [&[0xff, 0xfe][..], b"ratonera = 1\0"] {
            fs::write(&file, no_text).unwrap();
            assert_eq!(read(&file).as_deref(), Ok(""));
        }
        for other in [folder.join("gone"), folder.clone(), "/dev/zero".into()] {
            assert!(read(&other).unwrap_err().contains("cannot be read"));
        }
        fs::remove_dir_all(&folder).unwrap();
    }
}
