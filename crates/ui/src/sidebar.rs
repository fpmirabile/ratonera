//! Whether the person has folded the column with the devices, for the next time that the window
//! opens. It is no setting: nothing depends on it but this window, on this computer.
use crate::App;
use crate::window::Page;
use slint::ComponentHandle;
use std::path::{Path, PathBuf};
use std::{env, fs, io};

const FILE: &str = "sidebar-folded";

/// Where Ratonera keeps what is no setting. `None` when the system does not say where that is.
pub fn state_folder() -> Option<PathBuf> {
    let folder = |name| { env::var_os(name).map(PathBuf::from) }.filter(|f| f.is_absolute());
    let state = folder("XDG_STATE_HOME").or_else(|| Some(folder("HOME")?.join(".local/state")));
    Some(state?.join("ratonera"))
}

/// An empty file in this folder says that it is folded.
pub fn remember(app: &App, folder: PathBuf) {
    let page = app.window.global::<Page>();
    page.set_sidebar_is_folded(folder.join(FILE).exists());
    page.on_keep_sidebar(move |is_folded| {
        // If it cannot be kept, it is only wide again the next time.
        let _ = keep(&folder, is_folded);
    });
}

fn keep(folder: &Path, is_folded: bool) -> io::Result<()> {
    let file = folder.join(FILE);
    if !is_folded {
        return fs::remove_file(file);
    }
    fs::create_dir_all(folder)?;
    fs::write(file, "")
}
