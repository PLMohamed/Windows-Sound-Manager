//! Non-color design tokens.
//!
//! These are the only sizes, spacing steps and durations UI code may use.
//! They are deliberately a small, closed set: if a value is missing, the right
//! move is to pick the nearest step, not to hard-code a new number.
//!
//! GPUI's Tailwind radius suffix methods do not match the shadcn scale, so
//! [`radius`] writes exact pixel values. Components ask for a named step
//! instead of picking a number directly; the mapping stays in one file.

use std::time::Duration;

use gpui::{Pixels, px};

/// Spacing scale on a 4px grid with 2px and 6px half-steps.
pub mod space {
    use super::{Pixels, px};

    pub const ZERO: Pixels = px(0.0);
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
///
/// The shadcn scale is closed: 12, 14, 16, 20 and 24. There is no 11 or 13.
pub mod text {
    use super::{Pixels, px};

    /// Helper text, metadata and badges.
    pub const XS: Pixels = px(12.0);
    /// Body copy, control labels and card titles.
    pub const BASE: Pixels = px(14.0);
    /// Section titles.
    pub const LG: Pixels = px(16.0);
    /// Reserved for larger in-page headings.
    #[allow(dead_code)]
    pub const XL: Pixels = px(20.0);
    /// The page title.
    pub const DISPLAY: Pixels = px(24.0);

    /// Every permitted type size, in pixels.
    #[allow(dead_code)]
    pub const SIZES: [Pixels; 5] = [XS, BASE, LG, XL, DISPLAY];

    #[cfg(test)]
    mod tests {
        use super::{BASE, DISPLAY, LG, SIZES, XL, XS};
        use gpui::px;

        #[test]
        fn type_scale_is_the_closed_shadcn_set() {
            assert_eq!(XS, px(12.0));
            assert_eq!(BASE, px(14.0));
            assert_eq!(LG, px(16.0));
            assert_eq!(XL, px(20.0));
            assert_eq!(DISPLAY, px(24.0));
        }

        #[test]
        fn the_scale_is_exactly_the_five_permitted_sizes() {
            assert_eq!(SIZES, [px(12.0), px(14.0), px(16.0), px(20.0), px(24.0)]);
        }
    }
}

/// Small fixed shapes that are neither spacing nor control heights.
pub mod size {
    use super::{Pixels, px};

    /// Status dot.
    pub const DOT: Pixels = px(6.0);
    /// List bullet.
    pub const BULLET: Pixels = px(5.0);
    /// Brand mark in the sidebar.
    pub const BRAND: Pixels = px(32.0);
    /// Slider track thickness.
    pub const SLIDER: Pixels = px(8.0);
}

/// Radius scale. GPUI only ships Tailwind suffix methods whose scale is
/// 4/6/8/12, so the exact shadcn values are written into `corner_radii`
/// directly. This module is the only place allowed to touch corner radii.
pub mod radius {
    use gpui::{AbsoluteLength, CornersRefinement, Pixels, Styled, px};

    /// A corner radius token.
    ///
    /// The full scale is part of the public design system even when the current
    /// screens do not use every step yet.
    #[allow(dead_code)]
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Radius {
        /// Small controls and dense rows. (6px)
        Sm,
        /// Buttons, inputs, badges, tooltips and nav items. (8px)
        Md,
        /// The base radius. Reserved for surfaces that need it. (10px)
        Lg,
        /// Cards and messages. (14px)
        Xl,
        /// Pills, dots, the slider track and the slider thumb. (Full)
        Full,
    }

    impl Radius {
        /// Exact logical pixels for this token.
        pub const fn pixels(self) -> Pixels {
            match self {
                Self::Sm => px(6.0),
                Self::Md => px(8.0),
                Self::Lg => px(10.0),
                Self::Xl => px(14.0),
                Self::Full => px(9999.0),
            }
        }
    }

    /// Applies a [`Radius`] token by writing exact corner radii.
    pub trait RadiusExt: Sized {
        fn radius(self, radius: Radius) -> Self;
    }

    impl<T: Styled> RadiusExt for T {
        fn radius(mut self, radius: Radius) -> Self {
            let value = AbsoluteLength::Pixels(radius.pixels());
            self.style().corner_radii = CornersRefinement {
                top_left: Some(value.clone()),
                top_right: Some(value.clone()),
                bottom_right: Some(value.clone()),
                bottom_left: Some(value),
            };
            self
        }
    }

    #[cfg(test)]
    mod tests {
        use super::Radius;
        use gpui::px;

        #[test]
        fn radius_matches_the_shadcn_scale() {
            assert_eq!(Radius::Sm.pixels(), px(6.0));
            assert_eq!(Radius::Md.pixels(), px(8.0));
            assert_eq!(Radius::Lg.pixels(), px(10.0));
            assert_eq!(Radius::Xl.pixels(), px(14.0));
        }
    }
}

/// Motion durations. Always gate their use on [`crate::theme::Theme::transition`].
pub mod duration {
    use std::time::Duration;

    pub const BASE: Duration = Duration::from_millis(180);
    /// One full opacity cycle for a loading indicator. Slow enough to read as
    /// breathing rather than blinking.
    pub const PULSE: Duration = Duration::from_millis(1200);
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
    /// Width of the editable numeric volume value.
    pub const NUMERIC_WIDTH: Pixels = px(48.0);
    /// Minimum useful width of a volume slider track.
    pub const SLIDER_MIN_WIDTH: Pixels = px(112.0);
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
