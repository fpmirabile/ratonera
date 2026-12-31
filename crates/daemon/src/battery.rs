//! What Linux knows about the battery of a mouse, for those that do not tell us themselves. Anybody
//! may read it, so it needs no permission.
//! Source: Linux, `Documentation/ABI/testing/sysfs-class-power`.
use crate::linux::Folders;
use ratonera_model::ipc::{Battery, BatteryLevel};
use std::fs;
use std::path::{Path, PathBuf};

/// Reads them. That can take seconds, because Linux asks some mice by radio at that moment.
pub type Read = Box<dyn FnOnce() -> Vec<Found> + Send>;

/// A mouse with a battery, by `Seen::place`, and what it said. `None` if it did not answer.
pub type Found = (String, Option<Battery>);

/// `mice`: each with its place and that of its input device in `/sys`.
pub fn read(folders: &Folders, mice: Vec<(String, String)>) -> Read {
    let sys = folders.sys.clone();
    Box::new(move || {
        let found = |(place, input): (String, String)| Some((place, of(&folder(&sys, &input)?)));
        mice.into_iter().filter_map(found).collect()
    })
}

/// Only below the same device: behind one receiver there can be a keyboard with a battery too.
fn folder(sys: &Path, input: &str) -> Option<PathBuf> {
    let (device, _) = input.rsplit_once("/input/")?;
    let all = sys
        .join(device.trim_start_matches('/'))
        .join("power_supply");
    let mut all = fs::read_dir(all).ok()?.filter_map(|e| Some(e.ok()?.path()));
    all.find(|one| text(one, "type").as_deref() == Some("Battery"))
}

fn text(folder: &Path, name: &str) -> Option<String> {
    let text = fs::read_to_string(folder.join(name)).ok()?;
    Some(text.trim().to_owned())
}

fn of(folder: &Path) -> Option<Battery> {
    let percent = text(folder, "capacity").and_then(|t| t.parse().ok());
    let status = text(folder, "status");
    // Before a mouse has said anything Linux calls it empty.
    let is_known = |p: &u8| *p <= 100 && (*p > 0 || status.as_deref() != Some("Unknown"));
    let percent = percent.filter(is_known);
    let level = match text(folder, "capacity_level").as_deref() {
        Some("Critical") => Some(BatteryLevel::Critical),
        Some("Low") => Some(BatteryLevel::Low),
        Some("Normal" | "High") => Some(BatteryLevel::Good),
        Some("Full") => Some(BatteryLevel::Full),
        _ => None,
    };
    (percent.is_some() || level.is_some()).then_some(Battery {
        percent,
        level,
        charging: status.as_deref() == Some("Charging"),
    })
}
