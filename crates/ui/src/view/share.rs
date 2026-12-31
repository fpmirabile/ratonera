//! "Share this mouse": its device file to read, and to save where the person wants it. Nothing is
//! sent.
use super::news::Request;
use super::{Panel, Place, View};
use ratonera_ipc::{Result, SharedMouse};
use ratonera_model::ipc::MouseKey;

#[derive(Debug, Clone, PartialEq)]
pub struct Sharing {
    pub shared: SharedMouse,
    /// Where it goes.
    pub folder: String,
    /// The file, or why there is none.
    pub saved: Option<std::result::Result<String, String>>,
}

impl View {
    /// With what the panel "Edit buttons" has, once that is saved. See `View::take_requests`.
    pub fn share_mouse(&mut self) {
        self.finish_describing();
        self.close_panel();
        self.shares = true;
    }

    /// `folder` is the one for downloads.
    pub(super) fn shared(&mut self, of: MouseKey, result: Result<(SharedMouse, String)>) {
        let is_here = self.place == Place::Mouse && self.shown == Some(of);
        match result {
            // The person has gone on to something else meanwhile.
            _ if !is_here || self.panel != Panel::Closed => {}
            Ok((shared, folder)) => self.open_panel(Panel::Share(Sharing {
                shared,
                folder,
                saved: None,
            })),
            Err(e) => self.tell(e.to_string()),
        }
    }

    pub fn sharing(&self) -> Option<&Sharing> {
        match &self.panel {
            Panel::Share(sharing) => Some(sharing),
            _ => None,
        }
    }

    fn sharing_mut(&mut self) -> Option<&mut Sharing> {
        match &mut self.panel {
            Panel::Share(sharing) => Some(sharing),
            _ => None,
        }
    }

    pub(super) fn choose_folder(&mut self, folder: &str) {
        if let Some(sharing) = self.sharing_mut() {
            sharing.folder = folder.trim().into();
            sharing.saved = None;
        }
    }

    pub fn save_shared(&mut self) {
        if let Some(Sharing { shared, folder, .. }) = self.sharing().cloned() {
            self.requests.push(Request::SaveShared(shared, folder));
        }
    }

    pub(super) fn shared_is_saved(&mut self, saved: std::result::Result<String, String>) {
        if let Some(sharing) = self.sharing_mut() {
            sharing.saved = Some(saved);
        }
    }
}
