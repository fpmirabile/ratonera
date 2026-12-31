//! What the service has written down, from programs that stand in for `journalctl`.
use ratonera_sim::temp;
use ratonera_ui::logs::read_with;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

const HOME: &str = "/home/maria";

struct Journal(PathBuf);

impl Journal {
    /// This is all that the program does.
    fn new(script: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("ratonera-logs-{}-{n}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        std::fs::create_dir(&folder).unwrap();
        let program = folder.join("journalctl");
        temp::program(&program, &format!("#!/bin/sh\n{script}\n"));
        Journal(folder)
    }

    fn read_for(&self, patience: Duration) -> Result<String, String> {
        let program = self.0.join("journalctl");
        read_with(program.to_str().unwrap(), Path::new(HOME), patience)
    }

    fn read(&self) -> Result<String, String> {
        self.read_for(Duration::from_secs(20))
    }
}

impl Drop for Journal {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn the_newest_lines_of_the_service() {
    let journal = Journal::new("echo \"$@\"");
    let asked = "--user -u ratonerad -n 200 --no-pager --no-hostname";
    assert_eq!(journal.read().unwrap(), asked);
    let journal = Journal::new("echo '-- Boot 1234 --'; echo first; echo second");
    assert_eq!(journal.read().unwrap(), "first\nsecond");
}

#[test]
fn without_a_journal_or_a_line_one_sentence_says_so() {
    let missing = read_with(
        "/nowhere/journalctl",
        Path::new(HOME),
        Duration::from_secs(1),
    );
    let why = "This system has no journal, so there are no logs.";
    assert_eq!(missing.unwrap_err(), why);
    for script in ["", "echo '-- No entries --'", "echo; echo", "exit 1"] {
        let empty = Journal::new(script).read();
        assert_eq!(empty.unwrap_err(), "Nothing has been logged yet.");
    }
}

/// It is ended, and nobody waits for it longer than that.
#[test]
fn a_slow_one_and_an_endless_one() {
    let start = Instant::now();
    let slow = Journal::new("exec sleep 60").read_for(Duration::from_millis(100));
    assert_eq!(slow.unwrap_err(), "The logs did not arrive. Try again.");
    let endless = Journal::new("exec yes 'the same line'").read().unwrap();
    assert!(endless.len() <= 256 * 1024 && endless.starts_with("the same line\n"));
    assert!(start.elapsed() < Duration::from_secs(15));
}

#[test]
fn odd_bytes_are_no_problem() {
    let journal = Journal::new(r"printf 'one\377two\033[31m\000\tthree\r\nfour'");
    let text = journal.read().unwrap();
    assert_eq!(text, "one\u{fffd}two[31m    three\nfour");
}

/// Somebody may put them on a public page.
#[test]
fn the_folder_of_the_person_is_left_out() {
    for (line, clean) in [
        (
            "/home/maria/.config/ratonera/settings.toml is damaged",
            "~/.config/ratonera/settings.toml is damaged",
        ),
        ("in /home/maria.", "in ~."),
        ("in /home/maria. Next", "in ~. Next"),
        ("(/home/maria)", "(~)"),
        ("/home/maria", "~"),
        ("/home/mariano/x", "/home/mariano/x"),
        ("/home/maria-2/x", "/home/maria-2/x"),
    ] {
        let text = Journal::new(&format!("echo '{line}'")).read().unwrap();
        assert_eq!(text, clean);
    }
    let journal = Journal::new("echo '/etc/x'");
    let program = journal.0.join("journalctl");
    let without_one = read_with(
        program.to_str().unwrap(),
        Path::new(""),
        Duration::from_secs(20),
    );
    assert_eq!(without_one.unwrap(), "/etc/x");
}
