//! `ratonerad --release`: puts back what a service that has crashed or was killed still owes to a
//! mouse. systemd runs it after every end of the service, also a good one.
use crate::Access;
use crate::linux::{Folders, LinuxMice};
use crate::shell::Mice;
use ratonera_model::wake;
use ratonera_proto::hidpp::restores_owed;
use std::sync::Arc;
use std::time::Duration;

/// For a mouse that sleeps, or is in use for a moment longer.
pub const PATIENCE: Duration = Duration::from_secs(5);
const PAUSE: Duration = Duration::from_millis(250);

/// Opens nothing when nothing is owed. If this fails it stays on record, and the next start of the
/// service or `ratonera restore` does it.
pub fn release(folders: Folders, patience: Duration) -> Result<(), String> {
    let state = folders.state.clone();
    let is_owed = || restores_owed(&state).map(|owed| owed > 0);
    if !is_owed().map_err(|e| e.to_string())? {
        return Ok(());
    }
    let mut mice = LinuxMice::to_hand_back(folders);
    let clock = mice.clock();
    let end = clock.now() + patience;
    // Never used. Without it every wait would end at once.
    let (_waker, wakeup) = wake::pair().map_err(|e| e.to_string())?;
    let wakeup = Arc::new(wakeup);
    loop {
        let mut why = "it is not connected".to_owned();
        for seen in mice.look() {
            let access = mice.access(&seen.place, wakeup.clone());
            let Some(opened) = access.and_then(|mut a| a.native(end)) else {
                continue;
            };
            if let Err(e) = opened.and_then(|mut mouse| mouse.hand_back(end)) {
                why = e.to_string();
            }
        }
        if !is_owed().map_err(|e| e.to_string())? {
            return Ok(());
        }
        if clock.now() + PAUSE >= end {
            return Err(why);
        }
        std::thread::sleep(PAUSE);
    }
}
