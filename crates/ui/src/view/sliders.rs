//! What is changed by dragging. The value stays with the hand whatever the service says meanwhile,
//! and nothing is saved before the hand lets go.
use super::View;

/// What a slider changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slide {
    Brightness,
    /// How fast a moving light goes.
    Pace,
    Hue,
    /// From white to the full colour.
    Strength,
    /// Of a touchpad.
    ScrollSpeed,
    /// Of the macro on the page.
    Duration,
}

/// One press of an arrow key, where the values are no steps.
const STEP: f32 = 0.05;

impl View {
    /// Where its handle is, 0 to 1, and the value in words. `None`: nothing to change with it now.
    pub fn slider(&self, slide: Slide) -> Option<(f32, String)> {
        match slide {
            Slide::ScrollSpeed => self.scroll_slider(),
            Slide::Duration => self.duration_slider(),
            _ => self.light_slider(slide),
        }
    }

    /// Under the hand. The mouse shows lights at once.
    pub fn slide(&mut self, slide: Slide, place: f32) {
        self.sliding = Some((slide, place));
        if !matches!(slide, Slide::ScrollSpeed | Slide::Duration) {
            self.try_light(slide, place);
        }
    }

    /// Let go.
    pub fn slide_to(&mut self, slide: Slide, place: f32) {
        self.sliding = None;
        match slide {
            Slide::ScrollSpeed => self.set_scroll_place(place),
            Slide::Duration => self.set_duration_place(place),
            _ => self.set_light_place(slide, place),
        }
    }

    /// An arrow key.
    pub fn nudge_slider(&mut self, slide: Slide, more: bool) {
        if let Some((place, _)) = self.slider(slide) {
            let step = match slide {
                Slide::Pace => super::lights::ONE_SECOND,
                Slide::ScrollSpeed => super::touchpad::SCROLL_STEP,
                _ => STEP,
            };
            self.slide_to(slide, if more { place + step } else { place - step });
        }
    }

    /// The hand has gone without letting go, for example because the window has lost it.
    pub fn stop_sliding(&mut self) {
        self.sliding = None;
        self.stop_trying();
    }

    pub(super) fn is_in_hand(&self, what: Slide) -> Option<f32> {
        self.sliding.filter(|(s, _)| *s == what).map(|(_, at)| at)
    }
}
