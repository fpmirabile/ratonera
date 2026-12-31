//! The service of Ratonera, in its settings: whether it runs, the one button for it, and what it has
//! written down.
use super::news::{Request, Service};
use super::trouble::ONE_MOMENT;
use super::{Panel, View};
use ratonera_ipc::Error;

#[derive(Debug, Clone, PartialEq)]
pub struct Status {
    pub word: &'static str,
    /// What that means, or the reason.
    pub why: String,
    /// Empty when only the person can do something.
    pub button: &'static str,
    pub is_fault: bool,
}

impl View {
    pub fn status_of_service(&self) -> Status {
        let status = |word, why: &str, button| Status {
            word,
            why: why.into(),
            button,
            is_fault: false,
        };
        let mut status = match &self.service {
            Service::Asked | Service::Starting => return status("Starting...", "", ""),
            Service::Running if self.state.paused => {
                status("Paused", "Your mouse uses its own settings.", "Resume")
            }
            Service::Running => status(
                "Running",
                "Your buttons and profiles work while it runs, also with this window closed.",
                "Stop",
            ),
            Service::Down(Error::NotRunning) if self.not_started().is_none() => status(
                "Stopped",
                "Your mouse uses its own settings until it starts.",
                "Start",
            ),
            Service::Down(_) => {
                let notice = self.notice_without_service().unwrap_or_default();
                let button = if notice.button.is_empty() {
                    ""
                } else {
                    "Restart"
                };
                let why = match notice.text.is_empty() {
                    true => format!("{}: {}", notice.title, notice.details),
                    false => format!("{}. {}", notice.title, notice.text),
                };
                Status {
                    is_fault: true,
                    ..status("Not working", &why, button)
                }
            }
        };
        if self.stops || self.repairs.waits_for_service() {
            status.button = ONE_MOMENT;
        }
        status
    }

    /// The button beside it.
    pub fn act_on_service(&mut self) {
        match &self.service {
            _ if self.status_of_service().button.is_empty() => {}
            Service::Running if self.state.paused => self.resume(),
            // See `View::take_requests`.
            Service::Running => self.stops = true,
            _ => self.start_service(),
        }
    }

    pub(super) fn resume(&mut self) {
        self.requests.push(Request::Resume);
    }

    /// Again closes them.
    pub fn show_logs(&mut self) {
        if self.panel == Panel::Logs {
            return self.close();
        }
        self.open_panel(Panel::Logs);
        self.logs = None;
        self.requests.push(Request::Logs);
    }

    /// `None`: they are being read.
    pub fn logs(&self) -> Option<&Result<String, String>> {
        self.logs.as_ref()
    }
}
