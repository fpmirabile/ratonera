//! `ratonera list`. Reads only what the kernel says about each device.
use ratonera_daemon::linux::{self, Connected, Folders, model};
use ratonera_daemon::own_files;
use ratonera_model::{DeviceSpec, device};
use ratonera_proto::hidpp::restores_owed;

pub fn list(folders: &Folders, say: &mut dyn FnMut(&str)) {
    // As the service sees them, with the person's own files.
    let own = own_files::read_all(&folders.config.join(own_files::FOLDER));
    let own: Vec<_> = own.into_iter().filter_map(|f| f.spec.ok()).collect();
    let scan = linux::scan(folders, &own);
    if scan.mice.is_empty() {
        say("No mouse found. Is it plugged in, or its receiver?");
    }
    for mouse in &scan.mice {
        say(&format!("{} ({})", mouse.name, model(&mouse.id)));
        for line in describe(folders, mouse) {
            say(&format!("  {line}"));
        }
    }
    for product in &scan.receivers {
        say(&format!(
            "Logitech receiver (USB 046d:{product:04x})\n  \
             The system does not show me a mouse behind it. Switch the mouse on and move it."
        ));
    }
    let rivals: Vec<_> = linux::rivals(&folders.proc).into_iter().collect();
    if !rivals.is_empty() {
        say(&format!(
            "Also running: {}. Close it before Ratonera uses the mouse, because two such apps \
             disturb each other.",
            rivals.join(", ")
        ));
    }
    match restores_owed(&folders.state) {
        Ok(0) => {}
        Ok(_) => say("A mouse is waiting to be put back as it was. Run: ratonera restore"),
        Err(e) => say(&format!(
            "I cannot see whether a mouse is waiting to be put back: {e}"
        )),
    }
}

fn describe(folders: &Folders, mouse: &Connected) -> Vec<String> {
    let is_tried = |s: &DeviceSpec| s.status == ratonera_model::device::Status::Verified;
    let mut lines = vec![match (&mouse.hidpp, &mouse.spec, &mouse.input) {
        (Some(_), Some(spec), _) if spec.family.is_some() => format!(
            "How: directly, in the language of its maker (all buttons, speed, battery){}",
            if is_tried(spec) {
                ""
            } else {
                ". Not tried on a real one yet"
            }
        ),
        (Some(_), None, _) => {
            "How: directly, in the language of its maker, if it tells what its buttons do. \
             Not tried on a real one yet"
                .into()
        }
        (_, _, Some(input)) if input.needs_consent => {
            "How: not yet. It is a mouse and a keyboard in one, and I do not read a keyboard \
             without your consent"
                .into()
        }
        (_, _, Some(_)) => "How: like any mouse (the buttons that your apps can see)".into(),
        _ => "How: not at all, because the system does not show how it moves".into(),
    }];
    if mouse.spec.is_none() && mouse.hidpp.is_some() {
        lines.push("Model: the mouse itself is asked for its name and its buttons".into());
    } else if mouse.spec.is_none() {
        lines.push("Model: unknown. It works, but its buttons have no names".into());
    } else if mouse.spec != device::find(&mouse.id) {
        lines.push("Model: described in a file of your own. See: ratonera check".into());
    }
    let mut forbidden = mouse.forbidden(folders);
    let is_left_out = mouse.is_left_out(&forbidden);
    if is_left_out {
        lines.push(
            "Not possible yet: Linux takes it for a whole keyboard too. If it is only a mouse, \
             Ratonera can use it after two steps, and 'ratonera status' says the next one"
                .into(),
        );
        let input = mouse.input.as_ref().map(|i| &i.node);
        forbidden.retain(|node| Some(node) != input);
    }
    if !forbidden.is_empty() {
        let nodes: Vec<_> = forbidden.iter().map(|n| n.display().to_string()).collect();
        lines.push(format!(
            "Missing: permission for {}. {}",
            nodes.join(", "),
            crate::permission()
        ));
    } else if !is_left_out {
        lines.push("Missing: nothing".into());
    }
    lines
}
