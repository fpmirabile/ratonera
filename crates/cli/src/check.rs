//! `ratonera check`: whether a device file is right, for whoever writes one by hand. Needs no service
//! and opens no mouse.
use ratonera_daemon::own_files::{self, OwnFile, ours_for};
use ratonera_model::device::Status;
use ratonera_model::{DeviceSpec, Problems, printable};
use std::path::Path;

/// One file, wherever it is. True if it can be used.
pub fn file(path: &Path, say: &mut dyn FnMut(&str)) -> bool {
    tell(path, &own_files::read(path), say)
}

/// All in the person's folder, as the service reads them.
pub fn all(config: &Path, say: &mut dyn FnMut(&str)) -> bool {
    let folder = config.join(own_files::FOLDER);
    let files = own_files::read_all(&folder);
    if files.is_empty() {
        say(&format!(
            "You have no device files of your own. They belong in {}",
            folder.display()
        ));
    }
    let tell = |file: &OwnFile| tell(&file.path, &file.spec, say);
    // Each of them, also after one that is wrong.
    let right: Vec<bool> = files.iter().map(tell).collect();
    right.iter().all(|is_right| *is_right)
}

fn tell(path: &Path, spec: &Result<DeviceSpec, Problems>, say: &mut dyn FnMut(&str)) -> bool {
    let path = printable(&path.to_string_lossy());
    match spec {
        Ok(spec) => {
            say(&format!("{path}: right. It is for {}", mice(spec)));
            for note in notes(spec) {
                say(&format!("  Look again: {note}"));
            }
            if let Some(ours) = ours_for(spec).filter(|ours| *ours != spec) {
                say(&format!(
                    "  Ratonera has a file for this mouse too ({}). In your own folder, yours is \
                     used instead",
                    ours.id
                ));
            }
        }
        Err(problems) => {
            let count = match problems.0.len() {
                1 => "1 mistake".into(),
                n if n > Problems::MOST => format!("more than {} mistakes", Problems::MOST),
                n => format!("{n} mistakes"),
            };
            say(&format!("{path}: {count}"));
            for what in problems.0.iter().flat_map(|p| p.lines()) {
                say(&format!("  {what}"));
            }
        }
    }
    spec.is_ok()
}

/// What is allowed but often a misunderstanding.
fn notes(spec: &DeviceSpec) -> Vec<String> {
    let codes = spec.buttons.iter();
    let codes = codes.filter_map(|b| Some((&b.id, b.linux_code?)));
    let mut notes = spec.doubts();
    for (id, code) in codes.filter(|(_, code)| !(272..=287).contains(code)) {
        notes.push(format!(
            "button '{id}': {code} is not the code of a mouse button. If its line said KEYBOARD_KEY, \
             leave the button out"
        ));
    }
    if spec.status == Status::Verified {
        notes.push(
            "\"verified\" is only for a file that somebody has tried on the real mouse, with the \
             list in docs/adding-a-mouse.md"
                .into(),
        );
    }
    notes
}

fn mice(spec: &DeviceSpec) -> String {
    let of = &spec.matches;
    let lists = [
        ("USB", &of.usb),
        ("Bluetooth", &of.bluetooth),
        ("receiver", &of.receiver),
    ];
    let ids = lists.iter();
    let ids = ids.flat_map(|(how, ids)| ids.iter().map(move |id| format!("{how} {id}")));
    format!("{} ({})", spec.name, ids.collect::<Vec<_>>().join(", "))
}
