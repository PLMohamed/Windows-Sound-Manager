//! Design tokens for the application.
//!
//! Three layers live here and nowhere else:
//!
//! - [`Colors`] — semantic colors, resolved per [`Mode`].
//! - [`tokens`] — spacing, control sizes, type scale, motion and shell metrics.
//! - The [`Theme`] aggregate that views receive.
//!
//! Views must never contain a literal color, font size, spacing value or
//! duration. They read the theme passed to them. That keeps light, dark and
//! high contrast honest and makes a future accent change a one-file change.

mod contrast;
mod palette;
pub mod tokens;

pub use palette::Colors;
pub use tokens::radius::{Radius, RadiusExt};
pub use tokens::{Motion, control, duration, layout, size, space, text};

use gpui::{BoxShadow, Global, WindowAppearance, point, px};
use wsm_platform::SystemAppearance;

/// The visual mode currently in effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Dark,
    Light,
    HighContrast,
}

impl Mode {
    /// Resolves the mode from the render surface and the OS preferences.
    ///
    /// High contrast wins over the window appearance: when it is on, the user
    /// has asked for a specific, unambiguous palette.
    pub fn from_appearance(appearance: WindowAppearance, system: SystemAppearance) -> Self {
        if system.high_contrast {
            return Self::HighContrast;
        }

        match appearance {
            WindowAppearance::Light | WindowAppearance::VibrantLight => Self::Light,
            WindowAppearance::Dark | WindowAppearance::VibrantDark => Self::Dark,
        }
    }
}

/// Everything a view needs to render, resolved once per frame.
#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub colors: Colors,
    pub motion: Motion,
}

impl Theme {
    /// Resolves the theme for the given window appearance and OS preferences.
    pub fn resolve(appearance: WindowAppearance, system: SystemAppearance) -> Self {
        let mode = Mode::from_appearance(appearance, system);

        Self {
            colors: Colors::for_mode(mode, system.accent, system.high_contrast_colors),
            motion: Motion {
                enabled: system.animations_enabled,
            },
        }
    }

    /// Outer keyboard focus ring. Drawn as a shadow so it never changes layout.
    pub fn focus_ring(&self) -> Vec<BoxShadow> {
        vec![BoxShadow {
            color: self.colors.border_focus.into(),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(0.0),
            spread_radius: px(2.0),
        }]
    }

    /// Shadow for surfaces that float above the page, such as tooltips.
    ///
    /// Deliberately the only elevation in the product: cards use borders, not
    /// shadows, so the interface stays flat and quiet.
    pub fn floating_shadow(&self) -> Vec<BoxShadow> {
        vec![BoxShadow {
            color: self.colors.shadow.into(),
            offset: point(px(0.0), px(8.0)),
            blur_radius: px(24.0),
            spread_radius: px(0.0),
        }]
    }

    /// Duration for a transition, or `None` when reduced motion is requested.
    pub fn transition(&self, duration: std::time::Duration) -> Option<std::time::Duration> {
        self.motion.duration(duration)
    }
}

impl Global for Theme {}

#[cfg(test)]
mod tests {
    use super::{Mode, Theme};
    use gpui::WindowAppearance;
    use wsm_platform::SystemAppearance;

    fn system(high_contrast: bool) -> SystemAppearance {
        SystemAppearance {
            high_contrast,
            ..SystemAppearance::default()
        }
    }

    #[test]
    fn window_appearance_maps_to_mode() {
        assert_eq!(
            Mode::from_appearance(WindowAppearance::Light, system(false)),
            Mode::Light
        );
        assert_eq!(
            Mode::from_appearance(WindowAppearance::VibrantLight, system(false)),
            Mode::Light
        );
        assert_eq!(
            Mode::from_appearance(WindowAppearance::Dark, system(false)),
            Mode::Dark
        );
        assert_eq!(
            Mode::from_appearance(WindowAppearance::VibrantDark, system(false)),
            Mode::Dark
        );
    }

    #[test]
    fn high_contrast_wins_over_appearance() {
        assert_eq!(
            Mode::from_appearance(WindowAppearance::Light, system(true)),
            Mode::HighContrast
        );
        assert_eq!(
            Mode::from_appearance(WindowAppearance::Dark, system(true)),
            Mode::HighContrast
        );
    }

    #[test]
    fn reduced_motion_disables_transitions() {
        let muted = SystemAppearance {
            animations_enabled: false,
            ..SystemAppearance::default()
        };
        let theme = Theme::resolve(WindowAppearance::Dark, muted);
        assert!(theme.transition(super::duration::BASE).is_none());

        let theme = Theme::resolve(WindowAppearance::Dark, SystemAppearance::default());
        assert!(theme.transition(super::duration::BASE).is_some());
    }
}
