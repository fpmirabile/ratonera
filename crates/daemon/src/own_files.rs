//! The person's own device files, `devices/<id>.toml` in their folder: read and checked like the ones
//! that come with Ratonera, and used instead of those. One with a mistake is left out. That is said,
//! and concerns nobody but its own mouse.
use ratonera_ipc::content;
use ratonera_model::{DeviceSpec, Problems, device, printable};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// In the folder with the settings.
pub const FOLDER: &str = "devices";
pub const MAX_BYTES: u64 = DeviceSpec::MAX_BYTES as u64;

pub struct OwnFile {
    pub path: PathBuf,
    /// What is wrong with it, all at once.
    pub spec: Result<DeviceSpec, Problems>,
}

/// All of this folder, by name. Without the folder there are none.
pub fn read_all(folder: &Path) -> Vec<OwnFile> {
    let files = fs::read_dir(folder).into_iter().flatten().flatten();
    let mut paths: Vec<_> = files.map(|f| f.path()).filter(|p| is_one(p)).collect();
    paths.sort();
    let mut all: Vec<OwnFile> = vec![];
    for path in paths {
        let mut spec = read(&path);
        let twin = { spec.iter() }.find_map(|new| {
            let is_twin =
                |f: &&OwnFile| f.spec.iter().any(|old| old.matches.overlaps(&new.matches));
            all.iter().find(is_twin)
        });
        if let Some(twin) = twin {
            let twin = name(&twin.path);
            let why = format!("it is for the same mouse as {twin}, which is used");
            spec = Err(Problems(vec![why]));
        }
        all.push(OwnFile { path, spec });
    }
    all
}

/// Programs that write a file make others beside it for a moment.
fn is_one(path: &Path) -> bool {
    let is_hidden = name(path).starts_with('.');
    !is_hidden && path.extension().is_some_and(|e| e == "toml")
}

/// Of the file, without its folder.
pub fn name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    printable(&name.to_string_lossy())
}

/// One file, wherever it is.
pub fn read(path: &Path) -> Result<DeviceSpec, Problems> {
    let problem = |what: String| Problems(vec![what]);
    let text = text(path).map_err(|e| problem(format!("it cannot be read: {e}")))?;
    let spec = DeviceSpec::parse(&text)?;
    let mut bad = vec![];
    if path.file_stem().is_none_or(|stem| stem != spec.id.as_str()) {
        bad.push(format!(
            "id = \"{}\" has to be the name of the file, so call the file {}.toml or change the id",
            spec.id, spec.id
        ));
    }
    if spec.has_anothers_id() {
        bad.push(format!(
            "id = \"{}\" belongs to another mouse. Choose another one, such as brand-model",
            spec.id
        ));
    }
    Problems::none_or(bad).map(|()| spec)
}

/// A device file, or anything else of ours that is as small.
pub fn text(path: &Path) -> io::Result<String> {
    String::from_utf8(content(path, MAX_BYTES)?).map_err(io::Error::other)
}

/// Whether Ratonera has a file for a mouse of this one.
pub fn ours_for(spec: &DeviceSpec) -> Option<&'static DeviceSpec> {
    let mut ours = device::builtin().iter();
    ours.find(|ours| ours.matches.overlaps(&spec.matches))
}
