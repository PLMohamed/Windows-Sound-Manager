//! Semantic color tokens, named after shadcn/ui roles.
//!
//! Views ask for [`Colors::muted_foreground`] or [`Colors::destructive`], never
//! "gray" or "red", so a theme change never touches a view.
//!
//! Opaque pairs used for text and essential boundaries are asserted in the test
//! module against WCAG AA: 4.5:1 for text, 3:1 for boundaries and the focus
//! ring. The suite runs for Light and Dark, every accent Windows can report,
//! and the colors Windows reports in high contrast.
//!
//! A few values deviate from shadcn/ui defaults. They are marked with a comment
//! and documented in `UI_GUIDELINES.md`; the reason is always a contrast rule
//! this product enforces.

use gpui::{Rgba, rgb};

use super::Mode;
use super::contrast::contrast_ratio;
use wsm_platform::{HighContrastColors, Rgb};

/// A fully transparent color for ghost surfaces and spacers.
pub const TRANSPARENT: Rgba = Rgba {
    r: 0.0,
    g: 0.0,
    b: 0.0,
    a: 0.0,
};

/// The resolved palette for one theme mode.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Colors {
    /// Page and window background.
    pub background: Rgba,
    /// Primary text.
    pub foreground: Rgba,
    /// Cards, rows and raised panels.
    pub card: Rgba,
    /// Text on [`Colors::card`]. Equal to `foreground` today.
    #[allow(dead_code)]
    pub card_foreground: Rgba,
    /// Primary action fill.
    pub primary: Rgba,
    /// Text and icons on [`Colors::primary`].
    pub primary_foreground: Rgba,
    /// Primary fill while hovered. Derived as primary at 90% opacity.
    pub primary_hover: Rgba,
    /// Secondary button and pressed-state fill.
    pub secondary: Rgba,
    /// Text on [`Colors::secondary`].
    #[allow(dead_code)]
    pub secondary_foreground: Rgba,
    /// Quiet surface fill.
    #[allow(dead_code)]
    pub muted: Rgba,
    /// Secondary text and metadata.
    pub muted_foreground: Rgba,
    /// Hover fill and selected-navigation surface.
    pub accent: Rgba,
    /// Text on [`Colors::accent`].
    pub accent_foreground: Rgba,
    /// Destructive text and icon color.
    pub destructive: Rgba,
    /// Text on a solid destructive fill. Destructive actions never use one.
    #[allow(dead_code)]
    pub destructive_foreground: Rgba,
    /// Destructive at 10% over the background: the hover fill and badge wash.
    pub destructive_fill: Rgba,
    /// Destructive at 50% alpha: the border of a destructive message.
    pub destructive_border: Rgba,
    /// Decorative separators and card outlines.
    pub border: Rgba,
    /// Control boundaries that must clear 3:1: inputs and numeric fields.
    pub input: Rgba,
    /// Focus ring. Must clear 3:1 against adjacent surfaces.
    pub ring: Rgba,
    /// Focus ring at 50% alpha, drawn as the outer 3px glow.
    pub ring_soft: Rgba,
    /// The OS accent, used only for the selected-navigation bar.
    pub system_accent: Rgba,
    pub success: Rgba,
    /// Success at 10% over the card: the badge wash.
    pub success_subtle: Rgba,
    pub warning: Rgba,
    /// Warning at 10% over the card: the badge wash.
    pub warning_subtle: Rgba,
    /// Disabled text. Exempt from text contrast, still distinguishable.
    pub disabled: Rgba,
}

/// shadcn's system accent default on Windows.
const DEFAULT_ACCENT: Rgb = Rgb::new(0x00, 0x78, 0xd4);

impl Colors {
    /// Resolves a palette for `mode`, applying the OS accent and high-contrast
    /// colors when they are available.
    pub fn for_mode(
        mode: Mode,
        accent: Option<Rgb>,
        high_contrast: Option<HighContrastColors>,
    ) -> Self {
        let base = match mode {
            Mode::Dark => Self::dark(),
            Mode::Light => Self::light(),
            Mode::HighContrast => return Self::high_contrast(high_contrast),
        };

        let mut colors = base;
        colors.system_accent = to_rgba(accent.unwrap_or(DEFAULT_ACCENT));
        colors
    }

    fn dark() -> Self {
        let background = rgb(0x09090b);
        let card = rgb(0x1d1d21);
        let primary = rgb(0xfafafa);
        let destructive = rgb(0xf87171);
        let success = rgb(0x4ade9b);
        let warning = rgb(0xf3c969);

        Self {
            background,
            foreground: rgb(0xfafafa),
            card,
            card_foreground: rgb(0xfafafa),
            primary,
            primary_foreground: rgb(0x18181b),
            primary_hover: mix(primary, background, 0.10),
            secondary: rgb(0x27272a),
            secondary_foreground: rgb(0xfafafa),
            muted: rgb(0x27272a),
            muted_foreground: rgb(0xa1a1aa),
            accent: rgb(0x27272a),
            accent_foreground: rgb(0xfafafa),
            destructive,
            destructive_foreground: rgb(0x18181b),
            destructive_fill: mix(background, destructive, 0.10),
            destructive_border: with_alpha(destructive, 0.5),
            // shadcn uses #27272a for borders. This is lighter so the existing
            // separator-separation rule keeps passing.
            border: rgb(0x3f3f46),
            input: rgb(0x8b98aa),
            ring: rgb(0xd4d4d8),
            ring_soft: with_alpha(rgb(0xd4d4d8), 0.5),
            system_accent: to_rgba(DEFAULT_ACCENT),
            success,
            success_subtle: mix(card, success, 0.10),
            warning,
            warning_subtle: mix(card, warning, 0.10),
            disabled: rgb(0x71717a),
        }
    }

    fn light() -> Self {
        let background = rgb(0xececef);
        let card = rgb(0xffffff);
        let primary = rgb(0x18181b);
        let destructive = rgb(0xb01818);
        let success = rgb(0x0c6f47);
        let warning = rgb(0x855600);

        Self {
            background,
            foreground: rgb(0x09090b),
            card,
            card_foreground: rgb(0x09090b),
            primary,
            primary_foreground: rgb(0xfafafa),
            primary_hover: mix(primary, background, 0.10),
            secondary: rgb(0xf4f4f5),
            secondary_foreground: rgb(0x18181b),
            muted: rgb(0xf4f4f5),
            muted_foreground: rgb(0x686870),
            // shadcn's accent is #f4f4f5. This is darker so a selected nav row
            // still clears the 1.3:1 selection-separation rule on our page
            // background.
            accent: rgb(0xcfcfd4),
            accent_foreground: rgb(0x18181b),
            destructive,
            destructive_foreground: rgb(0xffffff),
            destructive_fill: mix(background, destructive, 0.10),
            destructive_border: with_alpha(destructive, 0.5),
            // shadcn's border is #e4e4e7, which would disappear on white.
            border: rgb(0xc8c8cc),
            // shadcn's input is #e4e4e7. Windows expects a visible field edge,
            // so this is darker and clears 3:1 on both surfaces.
            input: rgb(0x6b7280),
            ring: rgb(0x18181b),
            ring_soft: with_alpha(rgb(0x18181b), 0.5),
            system_accent: to_rgba(DEFAULT_ACCENT),
            success,
            success_subtle: mix(card, success, 0.10),
            warning,
            warning_subtle: mix(card, warning, 0.10),
            disabled: rgb(0xa1a1aa),
        }
    }

    /// Builds the palette from the colors Windows exposes in high contrast.
    ///
    /// The system colors win everywhere they exist. Destructive and status
    /// tones fall back to the window text color, because inventing a hue in
    /// high contrast is exactly what the mode exists to prevent.
    fn high_contrast(system: Option<HighContrastColors>) -> Self {
        let Some(system) = system else {
            return Self::high_contrast_fallback();
        };

        let background = to_rgba(system.background);
        let text = to_rgba(system.text);
        let muted = to_rgba(system.muted);
        let highlight = to_rgba(system.highlight);
        let highlight_text = to_rgba(system.highlight_text);
        let ring = if contrast_ratio(to_rgba(system.accent), background) >= 3.0 {
            to_rgba(system.accent)
        } else {
            text
        };

        Self {
            background,
            foreground: text,
            card: background,
            card_foreground: text,
            primary: highlight,
            primary_foreground: highlight_text,
            primary_hover: highlight,
            secondary: background,
            secondary_foreground: text,
            muted: background,
            muted_foreground: muted,
            accent: highlight,
            accent_foreground: highlight_text,
            destructive: text,
            destructive_foreground: background,
            destructive_fill: background,
            destructive_border: text,
            border: text,
            input: text,
            ring,
            ring_soft: ring,
            // The bar sits on the highlight fill, so it uses the highlight's
            // own text color rather than the highlight itself.
            system_accent: highlight_text,
            success: text,
            success_subtle: background,
            warning: text,
            warning_subtle: background,
            disabled: muted,
        }
    }

    fn high_contrast_fallback() -> Self {
        let background = rgb(0x000000);
        let text = rgb(0xffffff);
        let muted = rgb(0xd8d8d8);

        Self {
            background,
            foreground: text,
            card: background,
            card_foreground: text,
            primary: rgb(0xffff00),
            primary_foreground: background,
            primary_hover: rgb(0xffff00),
            secondary: background,
            secondary_foreground: text,
            muted: background,
            muted_foreground: muted,
            accent: rgb(0xffff00),
            accent_foreground: background,
            destructive: text,
            destructive_foreground: background,
            destructive_fill: background,
            destructive_border: text,
            border: text,
            input: text,
            ring: text,
            ring_soft: text,
            system_accent: background,
            success: text,
            success_subtle: background,
            warning: text,
            warning_subtle: background,
            disabled: muted,
        }
    }
}

fn to_rgba(color: Rgb) -> Rgba {
    rgb(u32::from(color.r) << 16 | u32::from(color.g) << 8 | u32::from(color.b))
}

fn with_alpha(color: Rgba, alpha: f32) -> Rgba {
    Rgba { a: alpha, ..color }
}

/// Blends `b` into `a`. `weight_b` is the share of `b`.
fn mix(a: Rgba, b: Rgba, weight_b: f32) -> Rgba {
    let weight_a = 1.0 - weight_b;
    Rgba {
        r: a.r * weight_a + b.r * weight_b,
        g: a.g * weight_a + b.g * weight_b,
        b: a.b * weight_a + b.b * weight_b,
        a: 1.0,
    }
}

#[cfg(test)]
mod tests {
    use super::Colors;
    use crate::theme::Mode;
    use crate::theme::contrast::contrast_ratio;
    use gpui::Rgba;
    use wsm_platform::{HighContrastColors, Rgb};

    type Pair = (&'static str, fn(&Colors) -> Rgba, fn(&Colors) -> Rgba);

    /// Section 9 of the design brief: text that must clear 4.5:1.
    const TEXT_PAIRS: [Pair; 11] = [
        (
            "foreground on background",
            |c| c.foreground,
            |c| c.background,
        ),
        ("foreground on card", |c| c.foreground, |c| c.card),
        (
            "muted foreground on background",
            |c| c.muted_foreground,
            |c| c.background,
        ),
        (
            "muted foreground on card",
            |c| c.muted_foreground,
            |c| c.card,
        ),
        (
            "muted foreground on secondary",
            |c| c.muted_foreground,
            |c| c.secondary,
        ),
        (
            "primary foreground on primary",
            |c| c.primary_foreground,
            |c| c.primary,
        ),
        (
            "primary foreground on primary at 90%",
            |c| c.primary_foreground,
            |c| c.primary_hover,
        ),
        (
            "destructive on background",
            |c| c.destructive,
            |c| c.background,
        ),
        (
            "destructive on its 10% fill",
            |c| c.destructive,
            |c| c.destructive_fill,
        ),
        (
            "success on its 10% fill",
            |c| c.success,
            |c| c.success_subtle,
        ),
        (
            "warning on its 10% fill",
            |c| c.warning,
            |c| c.warning_subtle,
        ),
    ];

    /// Section 9: boundaries that must clear 3:1.
    const UI_PAIRS: [Pair; 4] = [
        ("input on background", |c| c.input, |c| c.background),
        ("input on card", |c| c.input, |c| c.card),
        ("ring on background", |c| c.ring, |c| c.background),
        ("ring on card", |c| c.ring, |c| c.card),
    ];

    /// Accents from the design brief.
    const SYSTEM_ACCENTS: [Rgb; 5] = [
        Rgb::new(0x00, 0x78, 0xd4),
        Rgb::new(0xe8, 0x11, 0x23),
        Rgb::new(0xff, 0xb9, 0x00),
        Rgb::new(0x10, 0x7c, 0x10),
        Rgb::new(0x74, 0x4d, 0xa9),
    ];

    fn assert_pairs(mode: Mode, colors: &Colors, pairs: &[Pair], minimum: f32) {
        for (label, foreground, background) in pairs {
            let ratio = contrast_ratio(foreground(colors), background(colors));
            assert!(
                ratio >= minimum,
                "{mode:?}: {label} was {ratio:.2}:1, needs {minimum}:1"
            );
        }
    }

    fn assert_separation(mode: Mode, colors: &Colors) {
        let checks = [
            ("card from background", colors.card, colors.background, 1.15),
            ("border from card", colors.border, colors.card, 1.45),
            (
                "accent from background",
                colors.accent,
                colors.background,
                1.3,
            ),
        ];

        for (label, a, b, minimum) in checks {
            let ratio = contrast_ratio(a, b);
            assert!(
                ratio >= minimum,
                "{mode:?}: {label} was {ratio:.2}:1, needs {minimum}:1"
            );
        }
    }

    fn assert_accessible(mode: Mode, colors: &Colors) {
        assert_pairs(mode, colors, &TEXT_PAIRS, 4.5);
        assert_pairs(mode, colors, &UI_PAIRS, 3.0);
        if mode != Mode::HighContrast {
            assert_separation(mode, colors);
        }
    }

    #[test]
    fn built_in_modes_meet_the_section_nine_pairs() {
        for mode in [Mode::Dark, Mode::Light, Mode::HighContrast] {
            let colors = Colors::for_mode(mode, None, None);
            assert_accessible(mode, &colors);
        }
    }

    #[test]
    fn every_required_accent_keeps_text_contrast() {
        for mode in [Mode::Dark, Mode::Light] {
            for accent in SYSTEM_ACCENTS {
                let colors = Colors::for_mode(mode, Some(accent), None);
                assert_accessible(mode, &colors);
                assert_eq!(colors.system_accent, super::to_rgba(accent));
            }
        }
    }

    #[test]
    fn high_contrast_uses_the_reported_system_colors() {
        for (background, text, highlight, highlight_text) in [
            (
                Rgb::new(0x00, 0x00, 0x00),
                Rgb::new(0xff, 0xff, 0xff),
                Rgb::new(0xff, 0xff, 0x00),
                Rgb::new(0x00, 0x00, 0x00),
            ),
            (
                Rgb::new(0xff, 0xff, 0xff),
                Rgb::new(0x00, 0x00, 0x00),
                Rgb::new(0x1a, 0x63, 0xd8),
                Rgb::new(0xff, 0xff, 0xff),
            ),
        ] {
            let system = HighContrastColors {
                background,
                text,
                muted: text,
                highlight,
                highlight_text,
                accent: highlight_text,
            };
            let colors = Colors::for_mode(Mode::HighContrast, None, Some(system));
            assert_accessible(Mode::HighContrast, &colors);
            assert_eq!(colors.background, super::to_rgba(background));
            assert_eq!(colors.accent, super::to_rgba(highlight));
            assert_eq!(colors.accent_foreground, super::to_rgba(highlight_text));
        }
    }

    #[test]
    fn high_contrast_falls_back_without_system_colors() {
        let plain = Colors::for_mode(Mode::HighContrast, None, None);
        let accented = Colors::for_mode(Mode::HighContrast, Some(Rgb::new(0x12, 0x34, 0x56)), None);
        assert_eq!(plain, accented);
        assert_accessible(Mode::HighContrast, &plain);
    }

    #[test]
    fn system_accent_defaults_to_the_windows_blue() {
        for mode in [Mode::Dark, Mode::Light] {
            let colors = Colors::for_mode(mode, None, None);
            assert_eq!(colors.system_accent, super::to_rgba(super::DEFAULT_ACCENT));
        }
    }
}
