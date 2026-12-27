//! Motion: how something the photographer opens comes in and goes out.
//!
//! Only what opens over the photographs moves. Tagging, rating and stepping
//! from frame to frame answer at once, whatever this module says.

use std::time::{Duration, Instant};

use iced::{Animation, animation::Easing};

/// How long a side panel slides.
pub(crate) const PANEL: Duration = Duration::from_millis(200);
/// How long a popover or a dialog fades in.
pub(crate) const FLOAT: Duration = Duration::from_millis(140);

/// Something that is shown or hidden, and takes a moment to change.
#[derive(Debug, Clone)]
pub(crate) struct Reveal {
    animation: Animation<bool>,
    duration: Duration,
}

impl Reveal {
    /// At rest, shown or hidden.
    pub(crate) fn new(is_shown: bool, duration: Duration) -> Self {
        Self {
            animation: Animation::new(is_shown)
                .easing(Easing::EaseOutCubic)
                .duration(duration),
            duration,
        }
    }

    /// Show or hide it from `now` on, at once when `reduced`.
    pub(crate) fn set(&mut self, is_shown: bool, now: Instant, reduced: bool) {
        if reduced {
            *self = Self::new(is_shown, self.duration);
        } else {
            self.animation.go_mut(is_shown, now);
        }
    }

    /// Whether it is shown, or on its way to be.
    pub(crate) fn is_shown(&self) -> bool {
        self.animation.value()
    }

    /// How much of it shows at `now`, from 0 to 1.
    pub(crate) fn amount(&self, now: Instant) -> f32 {
        self.animation.interpolate(0.0, 1.0, now)
    }

    pub(crate) fn is_moving(&self, now: Instant) -> bool {
        self.animation.is_animating(now)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::{PANEL, Reveal};

    #[test]
    fn it_moves_for_its_duration_and_then_rests() {
        let start = Instant::now();
        let mut panel = Reveal::new(false, PANEL);
        assert!(!panel.is_moving(start));
        assert_eq!(panel.amount(start), 0.0);

        panel.set(true, start, false);
        assert!(panel.is_shown());
        let half = panel.amount(start + PANEL / 2);
        assert!(half > 0.0 && half < 1.0, "{half}");
        assert!(panel.is_moving(start + PANEL / 2));
        assert!(!panel.is_moving(start + 2 * PANEL));
        assert_eq!(panel.amount(start + 2 * PANEL), 1.0);
    }

    #[test]
    fn reduced_motion_arrives_at_once() {
        let start = Instant::now();
        let mut panel = Reveal::new(true, PANEL);
        panel.set(false, start, true);
        assert!(!panel.is_moving(start));
        assert_eq!(panel.amount(start), 0.0);
    }
}
