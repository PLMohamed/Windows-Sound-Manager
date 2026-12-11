//! Semantic color tokens.
//!
//! Tokens are named by purpose, never by hue. Views ask for
//! [`Colors::surface_hover`] or [`Colors::danger`], never "dark gray" or
//! "red", so a theme change never touches a view.
//!
//! All opaque pairs used for text and essential boundaries are asserted in the
//! test module against WCAG AA: 4.5:1 for text, 3:1 for boundaries and the
//! focus ring. Tests run for the built-in palettes, for a representative set of
//! Windows accent colors, and for the colors Windows reports in high contrast.
//! `border` is the one intentionally decorative token; it draws separators that
//! are not required to understand the interface, though it still has to be
//! visible.

use gpui::{Rgba, rgb, rgba};

use super::Mode;
use super::contrast::{best_foreground, contrast_ratio};
use wsm_platform::{HighContrastColors, Rgb};

/// Weight of an accent color inside [`Colors::accent_subtle`].
///
/// Small enough to stay a wash, large enough that selected and unselected rows
/// are visibly different surfaces.
const ACCENT_WASH: f32 = 0.24;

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
    /// Text drawn on [`Colors::accent_subtle`].
    pub on_accent_subtle: Rgba,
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

        match accent {
            Some(accent) => base.with_accent(accent),
            None => base,
        }
    }

    fn dark() -> Self {
        Self {
            background: rgb(0x07090c),
            surface: rgb(0x161d27),
            surface_hover: rgb(0x202a37),
            surface_active: rgb(0x293545),
            border: rgb(0x3f4b5a),
            border_strong: rgb(0x8b98aa),
            border_focus: rgb(0x6aa6ff),
            text: rgb(0xe9edf3),
            text_muted: rgb(0xaab4c3),
            text_disabled: rgb(0x737e8e),
            on_accent: rgb(0x07121f),
            on_accent_subtle: rgb(0xe9edf3),
            accent: rgb(0x5b9dff),
            accent_hover: rgb(0x86b8ff),
            accent_pressed: rgb(0xa8ccff),
            accent_text: rgb(0x8fbcff),
            accent_subtle: rgb(0x22344e),
            success: rgb(0x4ade9b),
            success_subtle: rgb(0x12291f),
            warning: rgb(0xf3c969),
            warning_subtle: rgb(0x2a2110),
            danger: rgb(0xff8a90),
            danger_subtle: rgb(0x2c1618),
            shadow: rgba(0x000000aa),
        }
    }

    fn light() -> Self {
        Self {
            background: rgb(0xe9edf2),
            surface: rgb(0xffffff),
            surface_hover: rgb(0xdbe1e9),
            surface_active: rgb(0xcfd6df),
            border: rgb(0xc0c9d4),
            border_strong: rgb(0x566273),
            border_focus: rgb(0x1a63d8),
            text: rgb(0x101722),
            text_muted: rgb(0x4f5a6a),
            text_disabled: rgb(0x8b95a4),
            on_accent: rgb(0xffffff),
            on_accent_subtle: rgb(0x101722),
            accent: rgb(0x1a63d8),
            accent_hover: rgb(0x0f55c0),
            accent_pressed: rgb(0x0a469e),
            accent_text: rgb(0x1a63d8),
            accent_subtle: rgb(0xd2e1f7),
            success: rgb(0x0f7b4f),
            success_subtle: rgb(0xe6f4ec),
            warning: rgb(0x8a5a00),
            warning_subtle: rgb(0xfdf3dc),
            danger: rgb(0xb4232c),
            danger_subtle: rgb(0xfbe9ea),
            shadow: rgba(0x0000001f),
        }
    }

    /// Builds the palette from the colors Windows exposes in high contrast.
    ///
    /// A curated fallback is used only when the platform cannot report them
    /// (for example on a non-Windows test host). The real palette deliberately
    /// reuses system colors instead of inventing a yellow-on-black theme, so
    /// light high-contrast themes work too.
    fn high_contrast(system: Option<HighContrastColors>) -> Self {
        let Some(system) = system else {
            return Self::high_contrast_fallback();
        };

        let background = to_rgba(system.background);
        let text = to_rgba(system.text);
        let muted = to_rgba(system.muted);
        let highlight = to_rgba(system.highlight);
        let highlight_text = to_rgba(system.highlight_text);
        let accent_text = if contrast_ratio(to_rgba(system.accent), background) >= 4.5 {
            to_rgba(system.accent)
        } else {
            text
        };
        let focus = if contrast_ratio(to_rgba(system.accent), background) >= 3.0 {
            to_rgba(system.accent)
        } else {
            text
        };

        Self {
            background,
            surface: background,
            // Hover and press stay on the system window color; state is carried
            // by the focus ring and borders so text never lands on a poor pair.
            surface_hover: background,
            surface_active: background,
            border: text,
            border_strong: text,
            border_focus: focus,
            text,
            text_muted: muted,
            text_disabled: muted,
            on_accent: highlight_text,
            on_accent_subtle: highlight_text,
            accent: highlight,
            accent_hover: highlight,
            accent_pressed: highlight,
            accent_text,
            accent_subtle: highlight,
            success: text,
            success_subtle: background,
            warning: text,
            warning_subtle: background,
            danger: text,
            danger_subtle: background,
            shadow: rgba(0x00000000),
        }
    }

    fn high_contrast_fallback() -> Self {
        Self {
            background: rgb(0x000000),
            surface: rgb(0x000000),
            surface_hover: rgb(0x000000),
            surface_active: rgb(0x000000),
            border: rgb(0xffffff),
            border_strong: rgb(0xffffff),
            border_focus: rgb(0xffffff),
            text: rgb(0xffffff),
            text_muted: rgb(0xd8d8d8),
            text_disabled: rgb(0xd8d8d8),
            on_accent: rgb(0x000000),
            on_accent_subtle: rgb(0x000000),
            accent: rgb(0xffff00),
            accent_hover: rgb(0xffff00),
            accent_pressed: rgb(0xffff00),
            accent_text: rgb(0xffff00),
            accent_subtle: rgb(0xffff00),
            success: rgb(0xffffff),
            success_subtle: rgb(0x000000),
            warning: rgb(0xffffff),
            warning_subtle: rgb(0x000000),
            danger: rgb(0xffffff),
            danger_subtle: rgb(0x000000),
            shadow: rgba(0x00000000),
        }
    }

    /// Applies a system accent color without ever producing unreadable text.
    fn with_accent(mut self, accent: Rgb) -> Self {
        let accent = to_rgba(accent);

        // Pick the text color first, then move hover/pressed away from it. That
        // direction always increases contrast, so the pressed fill can never
        // fall below the ratio the rest state already guarantees.
        let on_accent = fill_foreground(accent);
        let away = if on_accent == rgb(0xffffff) {
            rgb(0x000000)
        } else {
            rgb(0xffffff)
        };
        let accent_hover = mix(accent, away, 0.12);
        let accent_pressed = mix(accent, away, 0.22);

        self.accent = accent;
        self.accent_hover = accent_hover;
        self.accent_pressed = accent_pressed;
        // A wash is mostly the surface, with a little of the accent. The
        // previous argument order produced an 86% accent fill.
        //
        // An accent that is almost the same as the surface cannot produce a
        // visible wash. Fall back to the neutral hover surface so selection is
        // still visible; the accent dot and border still carry the accent.
        let mut subtle = mix(self.surface, accent, ACCENT_WASH);
        if contrast_ratio(subtle, self.surface) < 1.3 {
            subtle = self.surface_hover;
        }
        if contrast_ratio(subtle, self.surface) < 1.3 {
            subtle = self.surface_active;
        }
        self.accent_subtle = subtle;
        self.on_accent = on_accent;
        // Text on the selected surface must clear AA for every accent, not
        // only the built-in ones. Nudge it toward a pole when the wash is
        // unusually light or dark.
        self.on_accent_subtle = ensure_contrast(self.text, &[subtle], 4.5);
        // An arbitrary accent may be unreadable as text on the page, so nudge
        // it toward the foreground color until it clears AA on both the page
        // and the subtle wash.
        self.accent_text = ensure_contrast(accent, &[self.background, self.accent_subtle], 4.5);
        self
    }
}

fn to_rgba(color: Rgb) -> Rgba {
    rgb(u32::from(color.r) << 16 | u32::from(color.g) << 8 | u32::from(color.b))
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

/// Text color for an arbitrary fill. White is preferred when it is readable
/// because that is the Windows convention for accent-filled controls; black is
/// the fallback when white would fail.
fn fill_foreground(fill: Rgba) -> Rgba {
    let white = rgb(0xffffff);
    if contrast_ratio(white, fill) >= 4.5 {
        white
    } else {
        rgb(0x000000)
    }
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
    use wsm_platform::{HighContrastColors, Rgb};

    type Pair = (&'static str, fn(&Colors) -> Rgba, fn(&Colors) -> Rgba);

    const TEXT_PAIRS: [Pair; 10] = [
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
        ("on accent over hover", |c| c.on_accent, |c| c.accent_hover),
        (
            "on accent over pressed",
            |c| c.on_accent,
            |c| c.accent_pressed,
        ),
        (
            "text on accent subtle",
            |c| c.on_accent_subtle,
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

    /// Accents a Windows user can actually select. Both the light and dark
    /// defaults are included, plus the extremes that used to break the wash.
    const SYSTEM_ACCENTS: [Rgb; 8] = [
        Rgb::new(0x00, 0x78, 0xd4),
        Rgb::new(0xff, 0xb9, 0x00),
        Rgb::new(0x87, 0x64, 0xb8),
        Rgb::new(0x00, 0xb2, 0x94),
        Rgb::new(0xe8, 0x11, 0x23),
        Rgb::new(0x76, 0x76, 0x76),
        Rgb::new(0xf2, 0xf2, 0xf2),
        Rgb::new(0x0a, 0x0a, 0x0a),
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
            (
                "surface from background",
                colors.surface,
                colors.background,
                1.15,
            ),
            ("border from surface", colors.border, colors.surface, 1.45),
            (
                "selected from unselected surface",
                colors.accent_subtle,
                colors.surface,
                1.3,
            ),
            (
                "hover from background",
                colors.surface_hover,
                colors.background,
                1.1,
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
        assert_pairs(mode, colors, &STATUS_PAIRS, 4.5);
        assert_pairs(mode, colors, &UI_PAIRS, 3.0);
        if mode != Mode::HighContrast {
            // High contrast surfaces are whatever the system theme dictates;
            // separation there comes from the highlight color, not our scale.
            assert_separation(mode, colors);
        }
    }

    #[test]
    fn built_in_modes_meet_text_contrast() {
        for mode in [Mode::Dark, Mode::Light, Mode::HighContrast] {
            let colors = Colors::for_mode(mode, None, None);
            assert_accessible(mode, &colors);
        }
    }

    #[test]
    fn every_system_accent_meets_text_contrast() {
        for mode in [Mode::Dark, Mode::Light] {
            for accent in SYSTEM_ACCENTS {
                let colors = Colors::for_mode(mode, Some(accent), None);
                assert_accessible(mode, &colors);
            }
        }
    }

    #[test]
    fn accent_wash_is_a_wash_not_a_fill() {
        // The wash must stay much closer to the surface than to the accent.
        for mode in [Mode::Dark, Mode::Light] {
            for accent in SYSTEM_ACCENTS {
                let colors = Colors::for_mode(mode, Some(accent), None);
                // Accents that already blend into the surface fall back to a
                // neutral selected surface, so there is no accent fill to
                // compare against.
                if contrast_ratio(colors.accent, colors.surface) < 1.2
                    || colors.accent_subtle == colors.surface_hover
                    || colors.accent_subtle == colors.surface_active
                {
                    continue;
                }
                let wash = contrast_ratio(colors.accent_subtle, colors.surface);
                let fill = contrast_ratio(colors.accent_subtle, colors.accent);
                assert!(
                    wash < fill,
                    "{mode:?}: wash should be closer to the surface for {accent:?}"
                );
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
                surface: background,
                text,
                muted: text,
                highlight,
                highlight_text,
                accent: highlight_text,
            };
            let colors = Colors::for_mode(Mode::HighContrast, None, Some(system));
            assert_accessible(Mode::HighContrast, &colors);
            assert_eq!(colors.background, super::to_rgba(background));
            assert_eq!(colors.accent_subtle, super::to_rgba(highlight));
            assert_eq!(colors.on_accent_subtle, super::to_rgba(highlight_text));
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
    fn system_accent_text_stays_readable() {
        // An almost-background accent is the worst case for accent text.
        for (mode, accent) in [
            (Mode::Dark, Rgb::new(0x10, 0x12, 0x16)),
            (Mode::Light, Rgb::new(0xf0, 0xf2, 0xf4)),
        ] {
            let colors = Colors::for_mode(mode, Some(accent), None);
            let ratio = contrast_ratio(colors.accent_text, colors.background);
            assert!(ratio >= 4.5, "{mode:?} accent text was {ratio:.2}:1");
        }
    }
}
