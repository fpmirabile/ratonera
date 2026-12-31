//! "Share this mouse", on the side of the client: the service only gives the text.
use ratonera_model::DeviceSpec;
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

/// A device file for others. Whoever shares it sees all of it first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedMouse {
    /// What to call the file, such as `acme-one.toml`.
    pub file: String,
    pub text: String,
    /// How to hand it in, in plain words.
    pub how: String,
}

/// The address is in the words, because a terminal shows them too.
pub const HOW_TO_SHARE: &str = "Save this file and paste its text into an issue at \
    github.com/fpmirabile/ratonera, so that others with \
    this mouse get these names. Nothing is sent by itself.";

impl SharedMouse {
    /// `file`: from `DeviceSpec::to_share`.
    pub fn of(file: &DeviceSpec) -> Self {
        SharedMouse {
            file: format!("{}.toml", file.id),
            text: file.text(),
            how: HOW_TO_SHARE.into(),
        }
    }

    /// Into this folder, or a folder that is made for it. A file that is there already stays: then
    /// this one gets a number. Returns where it is.
    pub fn save(&self, folder: &Path) -> io::Result<PathBuf> {
        fs::create_dir_all(folder)?;
        // From the service, which is as trustworthy as we are; but only ever a file in this folder.
        let name = Path::new(&self.file).file_stem().unwrap_or_default();
        let name = name.to_string_lossy();
        for n in 1..100 {
            let number = if n == 1 {
                String::new()
            } else {
                format!("-{n}")
            };
            let path = folder.join(format!("{name}{number}.toml"));
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(file) => return written(file, &self.text, path),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
        }
        Err(ErrorKind::AlreadyExists.into())
    }
}

fn written(mut file: File, text: &str, path: PathBuf) -> io::Result<PathBuf> {
    match file.write_all(text.as_bytes()) {
        Ok(()) => Ok(path),
        Err(e) => {
            // Half a file is worse than none.
            let _ = fs::remove_file(&path);
            Err(e)
        }
    }
}

/// The person's folder for downloads, whatever it is called in their language. `None` if there is
/// none to be found. Source: the comment in the file that `xdg-user-dirs-update` writes.
pub fn downloads() -> Option<PathBuf> {
    let folder = |name| std::env::var_os(name).map(PathBuf::from);
    let home = folder("HOME").filter(|home| home.is_absolute())?;
    let config = folder("XDG_CONFIG_HOME").filter(|config| config.is_absolute());
    let config = config.unwrap_or_else(|| home.join(".config"));
    let named = fs::read_to_string(config.join("user-dirs.dirs"));
    let named = named.ok().and_then(|text| named_in(&text, &home));
    named.or_else(|| Some(home.join("Downloads")).filter(|folder| folder.is_dir()))
}

fn named_in(text: &str, home: &Path) -> Option<PathBuf> {
    let mut lines = text.lines();
    let line = lines.find_map(|line| line.trim().strip_prefix("XDG_DOWNLOAD_DIR="))?;
    let value = line.trim().trim_matches('"').replace("\\\"", "\"");
    let folder = match value.strip_prefix("$HOME") {
        Some(rest) => home.join(rest.trim_start_matches('/')),
        None => value.into(),
    };
    folder.is_absolute().then_some(folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_is_there_already_stays() {
        let name = format!("ratonera-share-{}-0", std::process::id());
        let folder = std::env::temp_dir().join(name);
        let mut shared = SharedMouse {
            file: "acme.toml".into(),
            text: "one".into(),
            how: String::new(),
        };
        // Also into a folder that is not there yet.
        let first = shared.save(&folder).unwrap();
        shared.text = "two".into();
        let second = shared.save(&folder).unwrap();
        // Never outside of the folder.
        shared.file = "../../acme.toml".into();
        let third = shared.save(&folder).unwrap();
        let names = ["acme.toml", "acme-2.toml", "acme-3.toml"];
        assert_eq!(
            [&first, &second, &third],
            names.map(|n| folder.join(n)).each_ref()
        );
        assert_eq!(fs::read_to_string(first).unwrap(), "one");
        assert_eq!(fs::read_to_string(second).unwrap(), "two");
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn the_folder_for_downloads() {
        let home = Path::new("/home/me");
        for (text, folder) in [
            (
                "XDG_DOWNLOAD_DIR=\"$HOME/Descargas\"\n",
                Some("/home/me/Descargas"),
            ),
            (
                "# a comment\nXDG_DOWNLOAD_DIR=\"/data/in\"",
                Some("/data/in"),
            ),
            ("XDG_DOWNLOAD_DIR=\"relative\"", None),
            ("XDG_MUSIC_DIR=\"$HOME/Music\"", None),
            ("", None),
        ] {
            assert_eq!(named_in(text, home), folder.map(PathBuf::from), "{text}");
        }
    }
}
