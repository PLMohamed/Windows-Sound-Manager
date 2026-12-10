//! Non-color design tokens.
//!
//! These are the only sizes, spacing steps and durations UI code may use.
//! They are deliberately a small, closed set: if a value is missing, the right
//! move is to pick the nearest step, not to hard-code a new number.
//!
//! Radius has no `Pixels` constant because GPUI only exposes the Tailwind
//! radius suffixes (`rounded_sm` = 4px, `rounded_md` = 6px, `rounded_lg` = 8px,
//! `rounded_xl` = 12px). Components use those suffixes, which match this scale.

use std::time::Duration;

use gpui::{Pixels, px};

/// Spacing scale on a 4px grid with 2px and 6px half-steps.
pub mod space {
    use super::{Pixels, px};

    pub const XXS: Pixels = px(2.0);
    pub const XS: Pixels = px(4.0);
    pub const SM: Pixels = px(6.0);
    pub const MD: Pixels = px(8.0);
    pub const LG: Pixels = px(12.0);
    pub const XL: Pixels = px(16.0);
    pub const XXL: Pixels = px(24.0);
    pub const XXXL: Pixels = px(32.0);
}

/// Control heights.
pub mod control {
    use super::{Pixels, px};

    pub const XS: Pixels = px(24.0);
    pub const SM: Pixels = px(28.0);
    pub const MD: Pixels = px(32.0);
}

/// Type scale in logical pixels.
pub mod text {
    use super::{Pixels, px};

    pub const MICRO: Pixels = px(11.0);
    pub const XS: Pixels = px(12.0);
    pub const SM: Pixels = px(13.0);
    pub const BASE: Pixels = px(14.0);
    pub const LG: Pixels = px(16.0);
    pub const XL: Pixels = px(20.0);
    pub const DISPLAY: Pixels = px(24.0);
}

/// Motion durations. Always gate their use on [`crate::theme::Theme::transition`].
pub mod duration {
    use std::time::Duration;

    pub const FAST: Duration = Duration::from_millis(120);
    pub const BASE: Duration = Duration::from_millis(180);
}

/// Fixed layout metrics of the application shell.
pub mod layout {
    use super::{Pixels, px};

    pub const SIDEBAR_WIDTH: Pixels = px(248.0);
    pub const MIN_WINDOW_WIDTH: Pixels = px(960.0);
    pub const MIN_WINDOW_HEIGHT: Pixels = px(640.0);
    pub const DEFAULT_WINDOW_WIDTH: Pixels = px(1180.0);
    pub const DEFAULT_WINDOW_HEIGHT: Pixels = px(760.0);
    pub const READING_WIDTH: Pixels = px(680.0);
}

/// Whether transitions may run. Resolved from the OS reduced-motion setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Motion {
    pub enabled: bool,
}

impl Motion {
    /// Returns the duration when motion is allowed, `None` when it is not.
    ///
    /// Callers skip the animation entirely on `None` rather than shortening it,
    /// so reduced motion is immediate, not merely faster.
    pub fn duration(self, duration: Duration) -> Option<Duration> {
        self.enabled.then_some(duration)
    }
}
