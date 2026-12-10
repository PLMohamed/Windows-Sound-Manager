//! Semantic color tokens.
//!
//! Tokens are named by purpose, never by hue. Views ask for
//! [`Colors::surface_hover`] or [`Colors::danger`], never "dark gray" or
//! "red", so a theme change never touches a view.
//!
//! All opaque pairs used for text and essential boundaries are asserted in the
//! test module against WCAG AA: 4.5:1 for text, 3:1 for boundaries and the
//! focus ring. `border` is the one intentionally decorative token; it draws
//! separators that are not required to understand the interface.

use gpui::{Rgba, rgb, rgba};

use super::Mode;
use super::contrast::{best_foreground, contrast_ratio};
use wsm_platform::Rgb;

/// The resolved palette for one theme mode.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Colors {
    /// Page and window background.
    pub background: Rgba,
    /// Cards, panels and rows raised above the background.
    pub surface: Rgba,
    /// Hovered surface.
    pub surface_hover: Rgba,
    /// Pressed surface.
    pub surface_active: Rgba,
    /// Decorative separators and card outlines.
    pub border: Rgba,
    /// Boundaries that carry meaning, such as inputs and dividers between
    /// regions. Must clear 3:1.
    pub border_strong: Rgba,
    /// Keyboard focus ring. Must clear 3:1 against adjacent surfaces.
    pub border_focus: Rgba,
    /// Primary text.
    pub text: Rgba,
    /// Secondary text and metadata.
    pub text_muted: Rgba,
    /// Disabled text. Exempt from text contrast, still distinguishable.
    pub text_disabled: Rgba,
    /// Text drawn on an accent fill.
    pub on_accent: Rgba,
    /// Accent fill for selection and primary actions.
    pub accent: Rgba,
    /// Hovered accent fill.
    pub accent_hover: Rgba,
    /// Pressed accent fill.
    pub accent_pressed: Rgba,
    /// Accent used as text on the page background. Always clears 4.5:1.
    pub accent_text: Rgba,
    /// Subtle accent wash for selected rows and badges.
    pub accent_subtle: Rgba,
    pub success: Rgba,
    pub success_subtle: Rgba,
    pub warning: Rgba,
    pub warning_subtle: Rgba,
    pub danger: Rgba,
    pub danger_subtle: Rgba,
    /// Shadow color, including the alpha used for elevation.
    pub shadow: Rgba,
}

impl Colors {
    /// Resolves a palette for `mode`, applying the OS accent when one is
    /// available and appropriate.
    pub fn for_mode(mode: Mode, accent: Option<Rgb>) -> Self {
        let base = match mode {
            Mode::Dark => Self::dark(),
            Mode::Light => Self::light(),
            // High contrast is a curated palette: an arbitrary accent could
            // break the guaranteed contrast, so it is ignored there.
            Mode::HighContrast => return Self::high_contrast(),
        };

        match accent {
            Some(accent) => base.with_accent(accent),
            None => base,
        }
    }

    fn dark() -> Self {
        Self {
            background: rgb(0x0b0d10),
            surface: rgb(0x11151b),
            surface_hover: rgb(0x1a2028),
            surface_active: rgb(0x222a35),
            border: rgb(0x2b3542),
            border_strong: rgb(0x77869b),
            border_focus: rgb(0x5b9dff),
            text: rgb(0xe7ebf1),
            text_muted: rgb(0xa7b1c0),
            text_disabled: rgb(0x6b7686),
            on_accent: rgb(0x07121f),
            accent: rgb(0x5b9dff),
            accent_hover: rgb(0x7db0ff),
            accent_pressed: rgb(0x4a8ae8),
            accent_text: rgb(0x5b9dff),
            accent_subtle: rgb(0x16253d),
            success: rgb(0x4ade9b),
            success_subtle: rgb(0x10281e),
            warning: rgb(0xf3c969),
            warning_subtle: rgb(0x2a2110),
            danger: rgb(0xff8a90),
            danger_subtle: rgb(0x2c1618),
            shadow: rgba(0x000000aa),
        }
    }

    fn light() -> Self {
        Self {
            background: rgb(0xf6f7f9),
            surface: rgb(0xffffff),
            surface_hover: rgb(0xeef1f5),
            surface_active: rgb(0xe2e7ee),
            border: rgb(0xd5dbe3),
            border_strong: rgb(0x5f6b7c),
            border_focus: rgb(0x1a63d8),
            text: rgb(0x111823),
            text_muted: rgb(0x525d6d),
            text_disabled: rgb(0x8a94a3),
            on_accent: rgb(0xffffff),
            accent: rgb(0x1a63d8),
            accent_hover: rgb(0x1560d0),
            accent_pressed: rgb(0x124ba3),
            accent_text: rgb(0x1a63d8),
            accent_subtle: rgb(0xe3edfd),
            success: rgb(0x0f7b4f),
            success_subtle: rgb(0xe6f4ec),
            warning: rgb(0x8a5a00),
            warning_subtle: rgb(0xfdf3dc),
            danger: rgb(0xb4232c),
            danger_subtle: rgb(0xfbe9ea),
            shadow: rgba(0x0000001f),
        }
    }

    fn high_contrast() -> Self {
        Self {
            background: rgb(0x000000),
            surface: rgb(0x000000),
            surface_hover: rgb(0x1a1a1a),
            surface_active: rgb(0x262626),
            border: rgb(0xffffff),
            border_strong: rgb(0xffffff),
            border_focus: rgb(0xffff00),
            text: rgb(0xffffff),
            text_muted: rgb(0xe0e0e0),
            text_disabled: rgb(0xa0a0a0),
            on_accent: rgb(0x000000),
            accent: rgb(0xffff00),
            accent_hover: rgb(0xffff66),
            accent_pressed: rgb(0xcccc00),
            accent_text: rgb(0xffff00),
            accent_subtle: rgb(0x000000),
            success: rgb(0x3ff23f),
            success_subtle: rgb(0x000000),
            warning: rgb(0xffff00),
            warning_subtle: rgb(0x000000),
            danger: rgb(0xff6b6b),
            danger_subtle: rgb(0x000000),
            shadow: rgba(0x00000000),
        }
    }

    /// Applies a system accent color without ever producing unreadable text.
    fn with_accent(mut self, accent: Rgb) -> Self {
        let accent =
            rgb(u32::from(accent.r) << 16 | u32::from(accent.g) << 8 | u32::from(accent.b));

        self.accent = accent;
        self.accent_hover = lighten(accent, 0.12);
        self.accent_pressed = darken(accent, 0.12);
        self.accent_subtle = mix(accent, self.surface, 0.14);
        self.on_accent = best_foreground(accent);
        // An arbitrary accent may be unreadable as text on the page, so nudge
        // it toward the foreground color until it clears AA on both the page
        // and the subtle wash.
        self.accent_text = ensure_contrast(accent, &[self.background, self.accent_subtle], 4.5);
        self
    }
}

fn mix(a: Rgba, b: Rgba, weight_b: f32) -> Rgba {
    let weight_a = 1.0 - weight_b;
    Rgba {
        r: a.r * weight_a + b.r * weight_b,
        g: a.g * weight_a + b.g * weight_b,
        b: a.b * weight_a + b.b * weight_b,
        a: 1.0,
    }
}

fn lighten(color: Rgba, amount: f32) -> Rgba {
    mix(color, rgb(0xffffff), amount)
}

fn darken(color: Rgba, amount: f32) -> Rgba {
    mix(color, rgb(0x000000), amount)
}

/// Moves `foreground` toward the opposite pole until it clears `target` on
/// every background it is used against.
fn ensure_contrast(foreground: Rgba, backgrounds: &[Rgba], target: f32) -> Rgba {
    let pole = best_foreground(backgrounds[0]);
    let mut candidate = foreground;

    for step in 1..=10 {
        let clears = backgrounds
            .iter()
            .all(|background| contrast_ratio(candidate, *background) >= target);
        if clears {
            break;
        }
        candidate = mix(foreground, pole, step as f32 * 0.1);
    }

    candidate
}

#[cfg(test)]
mod tests {
    use super::Colors;
    use crate::theme::Mode;
    use crate::theme::contrast::contrast_ratio;
    use gpui::Rgba;
    use wsm_platform::Rgb;

    type Pair = (&'static str, fn(&Colors) -> Rgba, fn(&Colors) -> Rgba);

    const TEXT_PAIRS: [Pair; 9] = [
        ("text on background", |c| c.text, |c| c.background),
        ("text on surface", |c| c.text, |c| c.surface),
        ("muted on background", |c| c.text_muted, |c| c.background),
        ("muted on surface", |c| c.text_muted, |c| c.surface),
        ("muted on hover", |c| c.text_muted, |c| c.surface_hover),
        (
            "accent text on background",
            |c| c.accent_text,
            |c| c.background,
        ),
        ("on accent over accent", |c| c.on_accent, |c| c.accent),
        ("text on accent subtle", |c| c.text, |c| c.accent_subtle),
        (
            "accent text on subtle",
            |c| c.accent_text,
            |c| c.accent_subtle,
        ),
    ];

    const STATUS_PAIRS: [Pair; 6] = [
        ("success on surface", |c| c.success, |c| c.surface),
        ("warning on surface", |c| c.warning, |c| c.surface),
        ("danger on surface", |c| c.danger, |c| c.surface),
        ("success on subtle", |c| c.success, |c| c.success_subtle),
        ("warning on subtle", |c| c.warning, |c| c.warning_subtle),
        ("danger on subtle", |c| c.danger, |c| c.danger_subtle),
    ];

    const UI_PAIRS: [Pair; 4] = [
        (
            "focus ring on background",
            |c| c.border_focus,
            |c| c.background,
        ),
        ("focus ring on surface", |c| c.border_focus, |c| c.surface),
        (
            "strong border on background",
            |c| c.border_strong,
            |c| c.background,
        ),
        (
            "strong border on surface",
            |c| c.border_strong,
            |c| c.surface,
        ),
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

    #[test]
    fn every_mode_meets_text_contrast() {
        for mode in [Mode::Dark, Mode::Light, Mode::HighContrast] {
            let colors = Colors::for_mode(mode, None);
            assert_pairs(mode, &colors, &TEXT_PAIRS, 4.5);
            assert_pairs(mode, &colors, &STATUS_PAIRS, 4.5);
        }
    }

    #[test]
    fn every_mode_meets_ui_contrast() {
        for mode in [Mode::Dark, Mode::Light, Mode::HighContrast] {
            let colors = Colors::for_mode(mode, None);
            assert_pairs(mode, &colors, &UI_PAIRS, 3.0);
        }
    }

    #[test]
    fn system_accent_text_stays_readable() {
        // An almost-background accent is the worst case for accent text.
        for (mode, accent) in [
            (Mode::Dark, Rgb::new(0x10, 0x12, 0x16)),
            (Mode::Light, Rgb::new(0xf0, 0xf2, 0xf4)),
        ] {
            let colors = Colors::for_mode(mode, Some(accent));
            let ratio = contrast_ratio(colors.accent_text, colors.background);
            assert!(ratio >= 4.5, "{mode:?} accent text was {ratio:.2}:1");
            let on_accent = contrast_ratio(colors.on_accent, colors.accent);
            assert!(on_accent >= 4.5, "{mode:?} on-accent was {on_accent:.2}:1");
        }
    }

    #[test]
    fn high_contrast_ignores_the_system_accent() {
        let plain = Colors::for_mode(Mode::HighContrast, None);
        let accented = Colors::for_mode(Mode::HighContrast, Some(Rgb::new(0x12, 0x34, 0x56)));
        assert_eq!(plain, accented);
    }
}
