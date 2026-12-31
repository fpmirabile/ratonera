//! The window. It never touches the mouse: it asks the service, and shows what the service says.
//!
//! - `view` decides everything and knows nothing about the toolkit. A click makes a
//!   `view::Request`; the answer comes back as `view::News`.
//! - `worker` carries the requests to the service, on a thread of its own.
//! - `ui/*.slint` is what it looks like, and `app` connects it with `view`.
//!
//! The program in `main.rs` only puts these together. The tests do the same with simulated mice
//! and without a screen.
#![warn(clippy::unwrap_used)]
#[forbid(unsafe_code)]
mod app;
#[forbid(unsafe_code)]
pub mod demo;
#[forbid(unsafe_code)]
pub mod logs;
#[forbid(unsafe_code)]
mod programs;
#[forbid(unsafe_code)]
pub mod sidebar;
#[forbid(unsafe_code)]
pub mod view;
#[forbid(unsafe_code)]
pub mod worker;

/// Generated from `ui/window.slint`.
#[expect(clippy::unwrap_used, reason = "Slint writes it")]
pub mod window {
    slint::include_modules!();
}

pub use app::App;

/// The name of its `.desktop` file, by which a desktop finds the icon of the window.
pub const APP_ID: &str = "io.github.ratonera";

// Only for its feature; see `Cargo.toml`.
use fontique as _;
