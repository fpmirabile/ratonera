//! The programs of this computer that a button can open, from the files that put them into the menu
//! of the desktop. Format: the Desktop Entry Specification of freedesktop.org, version 1.5.
use crate::view::App;
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

/// Where those files are, the person's own first.
pub fn folders() -> Vec<PathBuf> {
    let folder = |name| std::env::var_os(name).filter(|v: &OsString| !v.is_empty());
    let own = folder("XDG_DATA_HOME").map(PathBuf::from).or_else(|| {
        let home = folder("HOME")?;
        Some(Path::new(&home).join(".local/share"))
    });
    let shared = folder("XDG_DATA_DIRS").unwrap_or("/usr/local/share:/usr/share".into());
    let all = own.into_iter().chain(std::env::split_paths(&shared));
    // A relative one does not count, says the Base Directory Specification.
    all.filter(|p| p.is_absolute())
        .map(|p| p.join("applications"))
        .collect()
}

/// By name. Of two files with the same name the first one counts, also if it hides the program.
pub fn installed(folders: &[PathBuf]) -> Vec<App> {
    let mut seen = BTreeSet::new();
    let mut apps = vec![];
    for folder in folders {
        for file in fs::read_dir(folder).into_iter().flatten().flatten() {
            let is_entry = file.path().extension().is_some_and(|e| e == "desktop");
            if is_entry && seen.insert(file.file_name()) {
                let text = fs::read_to_string(file.path()).unwrap_or_default();
                apps.extend(app(&text));
            }
        }
    }
    apps.sort_by_key(|a| a.name.to_lowercase());
    apps.dedup();
    apps
}

/// `None` for what is no program, does not belong into a menu, or needs a terminal around it.
fn app(text: &str) -> Option<App> {
    let mut lines = text.lines().map(str::trim);
    lines.find(|l| *l == "[Desktop Entry]")?;
    let lines: Vec<&str> = lines.take_while(|l| !l.starts_with('[')).collect();
    let value = |key: &str| {
        let pairs = lines.iter().filter_map(|l| l.split_once('='));
        let mut found = pairs.filter(|(k, _)| k.trim_end() == key);
        found.next().map(|(_, v)| v.trim_start())
    };
    let is = |key| value(key) == Some("true");
    let is_shown = value("Type") == Some("Application") && !is("NoDisplay") && !is("Hidden");
    if !is_shown || is("Terminal") {
        return None;
    }
    // `\\` stands for one backslash in every value, before the quotes of `Exec` are looked at.
    let mut words = words(&value("Exec")?.replace("\\\\", "\\"))?.into_iter();
    Some(App {
        name: value("Name").filter(|n| !n.is_empty())?.into(),
        program: words.next()?,
        args: words.collect(),
    })
}

/// The command without the places for files, which there are none of. `None` if a quote is open.
fn words(command: &str) -> Option<Vec<String>> {
    let mut words = vec![];
    let mut word: Option<String> = None;
    let mut is_quoted = false;
    let mut rest = command.chars();
    while let Some(c) = rest.next() {
        match c {
            '"' => {
                is_quoted = !is_quoted;
                word.get_or_insert_default();
            }
            '\\' if is_quoted => word.get_or_insert_default().push(rest.next()?),
            ' ' if !is_quoted => words.extend(word.take()),
            '%' => {
                if rest.next()? == '%' {
                    word.get_or_insert_default().push('%');
                }
            }
            c => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    (!is_quoted).then_some(words)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_without_its_places_for_files() {
        for (command, expected) in [
            ("firefox %u", &["firefox"][..]),
            (
                "/opt/a/run --new-window %F",
                &["/opt/a/run", "--new-window"],
            ),
            (
                r#""/opt/My Game/run" "a \"b\"" """#,
                &["/opt/My Game/run", "a \"b\"", ""],
            ),
            ("show 100%%", &["show", "100%"]),
        ] {
            assert_eq!(words(command).unwrap(), expected, "{command}");
        }
        assert_eq!(words("\"open"), None);
    }

    #[test]
    fn what_is_hidden_stays_hidden() {
        let base = std::env::temp_dir().join(format!("ratonera-apps-{}", std::process::id()));
        let (own, shared) = (base.join("own"), base.join("shared"));
        let write = |folder: &Path, name: &str, text: &str| {
            fs::create_dir_all(folder).unwrap();
            let text =
                format!("[Desktop Entry]\nType=Application\n{text}\n[Desktop Action x]\nName=X");
            fs::write(folder.join(name), text).unwrap();
        };
        write(&own, "b.desktop", "Name=b\nExec=b\nHidden=true");
        write(&own, "notes.txt", "Name=no\nExec=no");
        write(&shared, "b.desktop", "Name=B\nExec=b");
        write(&shared, "z.desktop", "Name=Zed\nName[es]=Zeta\nExec=zed %U");
        write(&shared, "a.desktop", "Name=alpha\nExec=alpha");
        write(&shared, "t.desktop", "Name=Top\nExec=top\nTerminal=true");
        write(&shared, "s.desktop", "Name=Part\nExec=part\nNoDisplay=true");
        write(&shared, "n.desktop", "Name=Nothing");
        let found = installed(&[own, base.join("missing"), shared]);
        fs::remove_dir_all(base).unwrap();
        let names: Vec<_> = found.iter().map(|a| (&*a.name, &*a.program)).collect();
        assert_eq!(names, [("alpha", "alpha"), ("Zed", "zed")]);
        assert!(found.iter().all(|a| a.args.is_empty()));
    }
}
