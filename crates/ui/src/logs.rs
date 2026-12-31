//! What the service has written down lately, for the person or for whoever helps them.
use std::io::{ErrorKind, Read};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::channel;
use std::thread;
use std::time::Duration;

/// So many of the newest lines. Without the name of the computer.
const ARGS: [&str; 7] = [
    "--user",
    "-u",
    "ratonerad",
    "-n",
    "200",
    "--no-pager",
    "--no-hostname",
];
/// Far more than that many lines are.
const MOST: u64 = 256 * 1024;
const PATIENCE: Duration = Duration::from_secs(5);

/// Blocks until they are there. An error says in one sentence why there are none.
pub fn read() -> Result<String, String> {
    let home = std::env::home_dir().unwrap_or_default();
    read_with("journalctl", &home, PATIENCE)
}

pub fn read_with(journalctl: &str, home: &Path, patience: Duration) -> Result<String, String> {
    let journal = Command::new(journalctl)
        .args(ARGS)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let mut journal = journal.map_err(|e| match e.kind() {
        ErrorKind::NotFound => "This system has no journal, so there are no logs.".into(),
        _ => format!("The logs cannot be read: {e}."),
    })?;
    let out = journal.stdout.take().expect("piped above");
    let (tell, told) = channel();
    thread::spawn(move || {
        let mut bytes = vec![];
        let is_read = out.take(MOST).read_to_end(&mut bytes);
        let _ = tell.send(is_read.map(|_| bytes));
    });
    let bytes = told.recv_timeout(patience);
    // It may have more to say, or nothing at all.
    let _ = journal.kill();
    let _ = journal.wait();
    let bytes = bytes.map_err(|_| "The logs did not arrive. Try again.")?;
    let bytes = bytes.map_err(|e| format!("The logs cannot be read: {e}."))?;
    let lines = for_others(&String::from_utf8_lossy(&bytes), home);
    match lines.is_empty() {
        true => Err("Nothing has been logged yet.".into()),
        false => Ok(lines),
    }
}

/// They may end up on a public page: without the folder of the person, whose name is in it.
/// `daemon/src/shell.rs` writes no serial number, key or name of a program.
fn for_others(text: &str, home: &Path) -> String {
    let home = home.to_string_lossy();
    let home = home.trim_end_matches('/');
    let lines = text.lines().filter(|line| !line.starts_with("-- "));
    let clean = |line: &str| {
        let line = without(line, home);
        line.replace('\t', "    ").replace(char::is_control, "")
    };
    let lines: Vec<String> = lines.map(clean).collect();
    lines.join("\n").trim().into()
}

/// "~" in the place of this folder, and not where another one only begins like it.
fn without(line: &str, home: &str) -> String {
    if home.is_empty() {
        return line.into();
    }
    let mut parts = line.split(home);
    let mut clean = String::from(parts.next().unwrap_or_default());
    for part in parts {
        let is_longer = part.starts_with(|c: char| c.is_alphanumeric() || "-_.".contains(c));
        // A sentence may end there.
        let is_other = is_longer && !part.starts_with(". ") && part != ".";
        clean += if is_other { home } else { "~" };
        clean += part;
    }
    clean
}
