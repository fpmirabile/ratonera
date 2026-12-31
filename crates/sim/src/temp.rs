//! Folders for tests, below the one for temporary files. Whoever asks for one removes it at the end.
//! Tests that were stopped by force cannot, so the next ones do it for them.
use std::path::{Path, PathBuf};
use std::sync::Once;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;
use std::{env, fs, process};

/// Programs that see other processes than we do can use the same folder. Their tests end long before
/// this.
const LONG_AGO: Duration = Duration::from_secs(3600);

/// One that nobody else has. It is not made yet.
pub fn folder(what: &str) -> PathBuf {
    static CLEANED: Once = Once::new();
    static NEXT: AtomicU32 = AtomicU32::new(0);
    CLEANED.call_once(|| remove_left_behind(&env::temp_dir(), LONG_AGO));
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    env::temp_dir().join(format!("ratonera-{what}-{}-{n}", process::id()))
}

/// A copy of this program, to be run by a test. Another process makes it: a program that a test
/// beside this one starts would inherit our open file for a moment, and Linux runs nothing that
/// somebody still has open for writing ("Text file busy").
pub fn copy_program(from: impl AsRef<Path>, to: &Path) {
    let mut install = process::Command::new("install");
    let install = install.args(["-m", "755"]).arg(from.as_ref()).arg(to);
    assert!(install.status().unwrap().success(), "{}", to.display());
}

/// The same for a script.
pub fn program(at: &Path, script: &str) {
    let text = at.with_extension("text");
    fs::write(&text, script).unwrap();
    copy_program(&text, at);
    fs::remove_file(text).unwrap();
}

fn remove_left_behind(all: &Path, age: Duration) {
    for entry in fs::read_dir(all).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let is_over = |id: u32| !Path::new("/proc").join(id.to_string()).exists();
        // Not through a link, which this one does not follow.
        let about = entry.metadata().ok().filter(fs::Metadata::is_dir);
        let changed = about.and_then(|about| about.modified().ok());
        let is_old = changed.is_some_and(|at| at.elapsed().is_ok_and(|passed| passed >= age));
        if is_old && name.to_str().and_then(maker).is_some_and(is_over) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

/// The process in a name like `ratonera-daemon-bus-1234-0`.
fn maker(name: &str) -> Option<u32> {
    let mut parts = name.strip_prefix("ratonera-")?.rsplit('-');
    let _number: u32 = parts.next()?.parse().ok()?;
    let id = parts.next()?.parse().ok()?;
    parts.next().map(|_| id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_ended_tests_have_left_goes() {
        let all = folder("temp");
        // No process has this number: Linux ends at 4194304.
        let left = ["ratonera-daemon-bus-4194999-0", "ratonera-sim-4194999-12"];
        let ours = format!("ratonera-sim-{}-7", process::id());
        let others = ["ratonera-4194999", "ratonera-sim-4194999-x", "a-4194999-0"];
        for name in left.iter().chain(&others).chain([&ours.as_str()]) {
            fs::create_dir_all(all.join(name).join("inside")).unwrap();
        }
        let is_there = |name: &str| all.join(name).exists();
        remove_left_behind(&all, LONG_AGO);
        assert!(left.iter().all(|name| is_there(name)), "it is too early");
        remove_left_behind(&all, Duration::ZERO);
        assert!(!left.iter().any(|name| is_there(name)));
        assert!(is_there(&ours) && others.iter().all(|name| is_there(name)));
        fs::remove_dir_all(all).unwrap();
    }
}
