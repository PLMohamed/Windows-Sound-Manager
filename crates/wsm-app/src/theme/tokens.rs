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

/// Spacing scale. Only the six shadcn steps plus zero are allowed.
pub mod space {
    use super::{Pixels, px};

    pub const ZERO: Pixels = px(0.0);
    /// 4px. Header gaps and other tight stacks.
    pub const XS: Pixels = px(4.0);
    /// 8px. Icon-to-label gaps and control rows.
    pub const SM: Pixels = px(8.0);
    /// 12px. Sidebar padding and dense horizontal groups.
    pub const MD: Pixels = px(12.0);
    /// 16px. Default horizontal group gap.
    pub const LG: Pixels = px(16.0);
    /// 24px. Card padding and section gaps.
    pub const XL: Pixels = px(24.0);
    /// 32px. Page padding.
    pub const XXL: Pixels = px(32.0);

    /// Every permitted spacing step, in pixels.
    #[allow(dead_code)]
    pub const STEPS: [Pixels; 7] = [ZERO, XS, SM, MD, LG, XL, XXL];
}

/// Control heights.
///
/// Windows accepts a 24px minimum hit target, which is smaller than the 44px
/// mobile convention; the desktop pointer is precise enough for it.
pub mod control {
    use super::{Pixels, px};

    /// Small controls: secondary buttons and retry actions. (32px)
    pub const SM: Pixels = px(32.0);
    /// The default control height: buttons, inputs and nav rows. (36px)
    pub const MD: Pixels = px(36.0);
    /// Large controls: the primary action in a form. (40px)
    #[allow(dead_code)]
    pub const LG: Pixels = px(40.0);
    /// Minimum hit target for icon-only and dense controls. (24px)
    pub const MIN_HIT: Pixels = px(24.0);
    /// Square icon button. (36px)
    pub const ICON: Pixels = px(36.0);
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

    /// Status dot. (8px)
    pub const DOT: Pixels = px(8.0);
    /// Marker dot inside a message. (16px)
    pub const MESSAGE_MARKER: Pixels = px(16.0);
    /// Brand mark in the sidebar. (32px)
    pub const BRAND: Pixels = px(32.0);
    /// Slider track thickness. (6px)
    pub const SLIDER_TRACK: Pixels = px(6.0);
    /// Slider thumb. (16px)
    pub const SLIDER_THUMB: Pixels = px(16.0);
    /// Left offset that centres the 16px thumb on the value line. (-8px)
    pub const SLIDER_THUMB_OFFSET: Pixels = px(-8.0);
    /// Spinner shown in a loading button. (14px)
    pub const SPINNER: Pixels = px(14.0);
    /// Width of the selected-navigation bar. (2px)
    pub const NAV_BAR_WIDTH: Pixels = px(2.0);
    /// Height of the selected-navigation bar. (16px)
    pub const NAV_BAR_HEIGHT: Pixels = px(16.0);
    /// Status bar height. (32px)
    pub const STATUS_BAR: Pixels = px(32.0);
    /// Application icon slot in the applications view. (24px)
    pub const APP_ICON: Pixels = px(24.0);
    /// Badge height. (22px)
    pub const BADGE_HEIGHT: Pixels = px(22.0);
    /// Badge horizontal padding. (8px)
    pub const BADGE_PADDING: Pixels = px(8.0);
    /// Tooltip vertical padding. A component metric, not a layout step. (6px)
    pub const TOOLTIP_PADDING_Y: Pixels = px(6.0);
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
                top_left: Some(value),
                top_right: Some(value),
                bottom_right: Some(value),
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

    /// Hover and press feedback. (150ms)
    #[allow(dead_code)]
    pub const HOVER: Duration = Duration::from_millis(150);
    /// Message fade-in. (200ms)
    pub const MESSAGE: Duration = Duration::from_millis(200);
    /// One full cycle of the loading spinner. (1000ms)
    pub const SPINNER: Duration = Duration::from_millis(1000);
}

/// Fixed layout metrics of the application shell.
pub mod layout {
    use super::{Pixels, px};

    /// Sidebar column. (240px)
    pub const SIDEBAR_WIDTH: Pixels = px(240.0);
    /// The content column never grows wider than this; it is centred instead.
    pub const MAX_CONTENT: Pixels = px(1024.0);
    /// Page padding around the content column. (32px)
    pub const PAGE_PADDING: Pixels = px(32.0);
    pub const MIN_WINDOW_WIDTH: Pixels = px(960.0);
    pub const MIN_WINDOW_HEIGHT: Pixels = px(640.0);
    pub const DEFAULT_WINDOW_WIDTH: Pixels = px(1180.0);
    pub const DEFAULT_WINDOW_HEIGHT: Pixels = px(760.0);
    /// Width of the editable numeric volume value. (56px)
    pub const NUMERIC_WIDTH: Pixels = px(56.0);
    /// Minimum useful width of a volume slider track. (112px)
    pub const SLIDER_MIN_WIDTH: Pixels = px(112.0);
    /// Search field width in the applications toolbar. (220px)
    pub const SEARCH_WIDTH: Pixels = px(220.0);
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

#[cfg(test)]
mod tests {
    use super::{control, layout, space};
    use gpui::px;

    #[test]
    fn spacing_is_the_four_pixel_scale() {
        assert_eq!(
            space::STEPS,
            [
                px(0.0),
                px(4.0),
                px(8.0),
                px(12.0),
                px(16.0),
                px(24.0),
                px(32.0),
            ]
        );
    }

    #[test]
    fn controls_follow_the_32_36_40_scale() {
        assert_eq!(control::SM, px(32.0));
        assert_eq!(control::MD, px(36.0));
        assert_eq!(control::LG, px(40.0));
        assert_eq!(control::ICON, px(36.0));
        assert_eq!(control::MIN_HIT, px(24.0));
    }

    #[test]
    fn shell_metrics_match_the_spec() {
        assert_eq!(layout::SIDEBAR_WIDTH, px(240.0));
        assert_eq!(layout::MAX_CONTENT, px(1024.0));
        assert_eq!(layout::PAGE_PADDING, px(32.0));
        assert_eq!(layout::NUMERIC_WIDTH, px(56.0));
    }
}
