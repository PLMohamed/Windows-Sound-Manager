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

pub use palette::{Colors, TRANSPARENT};
pub use tokens::radius::{Radius, RadiusExt};
pub use tokens::{Motion, control, duration, layout, size, space, text};

use gpui::{BoxShadow, Global, WindowAppearance, point, px, rgba};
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
    /// The resolved mode. Components use it to gate elevation: shadows only
    /// exist in the light theme.
    pub mode: Mode,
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
            mode,
        }
    }

    /// Outer keyboard focus ring: a 3px, 50%-alpha glow drawn as a shadow so
    /// it never changes layout. Components also set the border to `ring`.
    pub fn focus_ring(&self) -> Vec<BoxShadow> {
        vec![BoxShadow {
            color: self.colors.ring_soft.into(),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(0.0),
            spread_radius: px(3.0),
        }]
    }

    /// The light, barely-there shadow shadcn puts under cards and inputs.
    ///
    /// Absent in Dark and HighContrast: elevation would read as a glow there.
    pub fn shadow_xs(&self) -> Vec<BoxShadow> {
        if self.mode != Mode::Light {
            return Vec::new();
        }

        vec![BoxShadow {
            color: rgba(0x0000000d).into(),
            offset: point(px(0.0), px(1.0)),
            blur_radius: px(2.0),
            spread_radius: px(0.0),
        }]
    }

    /// The two-layer shadcn `shadow-md`, reserved for floating surfaces.
    pub fn shadow_md(&self) -> Vec<BoxShadow> {
        if self.mode == Mode::HighContrast {
            return Vec::new();
        }

        vec![
            BoxShadow {
                color: rgba(0x0000001a).into(),
                offset: point(px(0.0), px(4.0)),
                blur_radius: px(6.0),
                spread_radius: px(-1.0),
            },
            BoxShadow {
                color: rgba(0x0000001a).into(),
                offset: point(px(0.0), px(2.0)),
                blur_radius: px(4.0),
                spread_radius: px(-2.0),
            },
        ]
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
    fn shadows_are_gated_by_mode() {
        let appearance = |mode| match mode {
            super::Mode::Light => WindowAppearance::Light,
            _ => WindowAppearance::Dark,
        };

        for mode in [
            super::Mode::Light,
            super::Mode::Dark,
            super::Mode::HighContrast,
        ] {
            let system = system(mode == super::Mode::HighContrast);
            let theme = Theme::resolve(appearance(mode), system);

            if mode == super::Mode::Light {
                assert_eq!(theme.shadow_xs().len(), 1, "light cards get shadow-xs");
            } else {
                assert!(theme.shadow_xs().is_empty(), "no shadow-xs outside light");
            }

            if mode == super::Mode::HighContrast {
                assert!(
                    theme.shadow_md().is_empty(),
                    "no shadow-md in high contrast"
                );
            } else {
                assert_eq!(theme.shadow_md().len(), 2, "shadow-md is two layers");
            }
        }
    }

    #[test]
    fn reduced_motion_disables_transitions() {
        let muted = SystemAppearance {
            animations_enabled: false,
            ..SystemAppearance::default()
        };
        let theme = Theme::resolve(WindowAppearance::Dark, muted);
        assert!(theme.transition(super::duration::MESSAGE).is_none());

        let theme = Theme::resolve(WindowAppearance::Dark, SystemAppearance::default());
        assert!(theme.transition(super::duration::MESSAGE).is_some());
    }
}

/// Source guards: components and views may only use tokens.
#[cfg(test)]
mod source_guard {
    use std::fs;
    use std::path::{Path, PathBuf};

    fn rust_files(directory: &Path, found: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(directory).expect("read source directory") {
            let path = entry.expect("directory entry").path();
            if path.is_dir() {
                rust_files(&path, found);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                found.push(path);
            }
        }
    }

    fn has_px_literal(source: &str) -> bool {
        let bytes = source.as_bytes();
        for index in 0..bytes.len().saturating_sub(3) {
            if &bytes[index..index + 3] == b"px("
                && (index == 0 || bytes[index - 1] != b'.')
                && bytes[index + 3].is_ascii_digit()
            {
                return true;
            }
        }
        false
    }

    #[test]
    fn views_and_ui_use_tokens_only() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        for directory in ["views", "ui"] {
            rust_files(&root.join(directory), &mut files);
        }
        assert!(!files.is_empty(), "source scan found no files");

        for file in files {
            let source = fs::read_to_string(&file).expect("read source file");
            let name = file.display();
            assert!(!has_px_literal(&source), "{name} contains a px() literal");
            for forbidden in [
                "rgb(",
                "rgba(",
                "Duration::from_millis",
                "rounded_",
                "rems(",
            ] {
                assert!(
                    !source.contains(forbidden),
                    "{name} contains `{forbidden}`; use a theme token"
                );
            }
        }
    }
}
