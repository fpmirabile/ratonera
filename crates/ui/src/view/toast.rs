//! What the window says for a moment, because it cannot be seen anywhere else: that something was
//! not done, and why, or what came of a click that shows nothing by itself. A change is seen where it
//! was made, so only a screen reader says it.
use super::View;

#[derive(Default)]
pub(super) struct Toast {
    text: String,
    /// Still to pass before it goes.
    seconds: u8,
}

impl Toast {
    /// About as fast as people read, with the time to look there first.
    fn new(text: String) -> Self {
        let seconds = u8::try_from(4 + text.len() / 20).unwrap_or(u8::MAX);
        Self { text, seconds }
    }
}

/// Everything that the window says at the moment.
#[derive(Default)]
pub(super) struct Words {
    toast: Toast,
    /// Why something that was typed does not count. It comes before the toast.
    not_used: Option<Toast>,
    /// For a screen reader.
    announced: String,
    to_announce: Option<String>,
}

impl Words {
    pub(super) fn announce(&mut self, what: impl Into<String>) {
        self.announced = what.into();
    }

    /// The person goes on with something else.
    pub(super) fn stop_explaining(&mut self) {
        self.not_used = None;
    }

    /// What was asked for did not happen.
    pub(super) fn announce_nothing_more(&mut self) {
        self.to_announce = None;
    }
}

impl View {
    pub(super) fn tell(&mut self, what: impl Into<String>) {
        self.words.not_used = None;
        self.words.toast = Toast::new(what.into());
    }

    /// Why something that was typed does not count. The click that ended it may have words of its
    /// own, which wait until this was read.
    pub(super) fn explain(&mut self, why: String) {
        self.hide_toast();
        self.words.not_used = Some(Toast::new(why));
    }

    /// Only for a screen reader.
    pub(super) fn announce(&mut self, what: impl Into<String>) {
        self.words.announce(what);
    }

    /// The same, as soon as the service has everything.
    pub(super) fn announce_when_saved(&mut self, what: String) {
        // The same words again would not be heard.
        self.words.announced.clear();
        self.words.to_announce = Some(what);
    }

    /// Everything is saved.
    pub(super) fn all_is_saved(&mut self) {
        if let Some(what) = self.words.to_announce.take() {
            self.words.announced = what;
        }
    }

    pub(super) fn hide_toast(&mut self) {
        self.words.toast = Toast::default();
    }

    pub fn said(&self) -> &str {
        if let Some(why) = self.words.not_used.as_ref().filter(|_| !self.is_slow) {
            return &why.text;
        }
        match self.is_slow {
            // Everything else goes on meanwhile, and what came of it can be read.
            true if self.waits_for_password() && self.words.toast.text.is_empty() => {
                "Waiting for your password..."
            }
            true if !self.waits_for_password() => "Waiting for Ratonera's service...",
            _ => &self.words.toast.text,
        }
    }

    /// What a screen reader says of what the others see.
    pub fn announced(&self) -> &str {
        &self.words.announced
    }

    /// Whether `second_passed` has something to count.
    pub fn is_counting(&self) -> bool {
        self.words.not_used.is_some() || !self.words.toast.text.is_empty() || self.is_connecting()
    }

    pub fn second_passed(&mut self) {
        self.wait_for_answers();
        let words = &mut self.words;
        let shown = words.not_used.as_mut().unwrap_or(&mut words.toast);
        shown.seconds = shown.seconds.saturating_sub(1);
        words.not_used.take_if(|why| why.seconds == 0);
        if words.toast.seconds == 0 {
            self.hide_toast();
        }
    }
}
