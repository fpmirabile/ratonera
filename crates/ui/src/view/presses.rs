//! The buttons of the real mouse, as far as the service tells about them. They light up on the drawing
//! while they are held. A recording takes them, and so do the choice of the one to hold and the
//! search for buttons.
use super::news::Request;
use super::{Place, View};
use ratonera_model::ipc::MouseKey;
use ratonera_model::{ButtonEvent, ButtonId};

#[derive(Default)]
pub(super) struct Presses {
    /// The mouse whose presses we see.
    watched: Option<MouseKey>,
    /// Its buttons that are down.
    held: Vec<ButtonId>,
    /// The mouse whose presses are for us alone.
    listening: Option<MouseKey>,
    /// It cannot be heard for this recording, so do not ask again and again.
    is_deaf: bool,
}

impl Presses {
    pub(super) fn held(&self) -> &[ButtonId] {
        &self.held
    }

    pub(super) fn is_listening(&self) -> bool {
        self.listening.is_some()
    }

    /// It has gone away or come back, and nobody tells their release any more.
    pub(super) fn forget_held(&mut self) {
        self.held.clear();
    }

    pub(super) fn hear(&mut self, event: ButtonEvent) {
        self.held.retain(|b| *b != event.button);
        if event.down {
            self.held.push(event.button);
        }
    }

    /// Something new begins, for which it may work.
    pub(super) fn try_again(&mut self) {
        self.is_deaf = false;
    }

    /// Another window listens, or nobody can hold the buttons of this mouse back.
    pub(super) fn refused(&mut self) {
        (self.listening, self.is_deaf) = (None, true);
    }

    pub(super) fn search_refused(&mut self) {
        self.listening = None;
    }

    /// The service does not go on with it.
    pub(super) fn ended(&mut self) {
        self.refused();
        self.forget_held();
    }

    /// There is no service that would tell of them.
    pub(super) fn lost(&mut self) {
        (self.watched, self.listening) = (None, None);
        self.forget_held();
    }

    fn watch(&mut self, wanted: Option<MouseKey>) -> Option<Request> {
        if self.watched == wanted {
            return None;
        }
        self.watched = wanted;
        self.forget_held();
        Some(Request::Watch(wanted))
    }

    /// `ask`: what to ask the service for this mouse.
    fn listen(&mut self, wanted: Option<MouseKey>, ask: fn(MouseKey) -> Request) -> Vec<Request> {
        if self.listening == wanted {
            return vec![];
        }
        self.forget_held();
        let old = std::mem::replace(&mut self.listening, wanted);
        let end = old.map(|old| Request::Listen(old, false));
        end.into_iter().chain(wanted.map(ask)).collect()
    }
}

impl View {
    /// Only what the page needs now.
    pub(super) fn watch_buttons(&mut self) {
        let is_here = self.keyboard.is_here() && self.place == Place::Mouse;
        let watched = self.shown.filter(|_| is_here);
        self.requests.extend(self.presses.watch(watched));
        let is_finding = self.finds_buttons();
        let listens = (self.is_recording() || self.is_choosing_hold()) && !self.presses.is_deaf;
        let wanted = self.shown.filter(|_| listens || is_finding);
        let ask = match is_finding {
            true => Request::Find,
            false => |mouse| Request::Listen(mouse, true),
        };
        self.requests.extend(self.presses.listen(wanted, ask));
    }
}
