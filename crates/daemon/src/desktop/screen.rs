//! What a button of the mouse has just changed, on the screen for a moment: "1600 DPI", or the name of
//! the profile.
//!
//! - Plasma has a display for the volume and the like, which any program may use. Source: `Osd` in
//!   `shell/osd.h` and `shell/osd.cpp` of plasma-workspace. Who has switched it off there gets nothing.
//! - Everywhere else it is a short notification. Source: the desktop notifications specification of
//!   freedesktop, "Notify" (`replaces_id`, `expire_timeout`) and the hint `transient`, which keeps it
//!   out of the history.
//! - The display of GNOME (`ShowOSD` of `org.gnome.Shell`) only takes calls from GNOME's own programs.
//!   Source: `_senderChecker` in `js/ui/shellDBus.js` of gnome-shell.
use super::{NOTIFICATIONS, Place, patience};
use std::collections::HashMap;
use std::time::Instant;
use tokio::sync::watch::Receiver;
use zbus::Connection;
use zbus::zvariant::Value;

const PLASMA: Place = Place {
    service: "org.kde.plasmashell",
    path: "/org/kde/osdService",
    interface: "org.kde.osdService",
};
/// From the icon naming specification of freedesktop, so every theme has it.
const ICON: &str = "input-mouse";
/// In milliseconds, for a notification. Plasma has a time of its own.
const MOMENT: i32 = 1500;

/// Until nobody sends any more. Only the latest text counts: whatever came while the desktop was busy
/// is not shown one after the other.
///
/// What a desktop was asked it does some day, however long it hangs. So it is asked nothing more
/// before it has answered, and after a long time nobody wants to see what was chosen meanwhile.
pub async fn run(bus: Connection, mut texts: Receiver<String>) {
    let mut last = 0;
    while texts.changed().await.is_ok() {
        let text = texts.borrow_and_update().clone();
        let end = Instant::now() + patience(&bus);
        show(&bus, &text, &mut last, end).await;
        if Instant::now() >= end {
            texts.mark_unchanged();
        }
    }
}

/// `last` is the number of our notification, for the next one to take its place.
async fn show(bus: &Connection, text: &str, last: &mut u32, end: Instant) {
    let shown = PLASMA.ask::<()>(bus, "showText", &(ICON, text)).await;
    if shown.is_ok() || Instant::now() >= end {
        return;
    }
    let hints = HashMap::from([("transient", Value::from(true))]);
    let none: &[&str] = &[];
    let body = ("Ratonera", *last, ICON, text, "", none, hints, MOMENT);
    if let Ok(shown) = NOTIFICATIONS.ask(bus, "Notify", &body).await {
        *last = shown;
    }
}
