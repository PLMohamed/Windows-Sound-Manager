//! WCAG 2.x relative luminance and contrast math.
//!
//! Kept free of UI state so the palette can be asserted in unit tests instead
//! of being eyeballed. Alpha is not composited here: design tokens are opaque,
//! and translucent surfaces are always placed over a known token.

use gpui::Rgba;

/// Relative luminance of an sRGB color, as defined by WCAG 2.1.
pub fn relative_luminance(color: Rgba) -> f32 {
    fn channel(value: f32) -> f32 {
        if value <= 0.039_28 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    }

    0.2126 * channel(color.r) + 0.7152 * channel(color.g) + 0.0722 * channel(color.b)
}

/// Contrast ratio between two colors, in the range `1.0..=21.0`.
pub fn contrast_ratio(a: Rgba, b: Rgba) -> f32 {
    let (lighter, darker) = {
        let (a, b) = (relative_luminance(a), relative_luminance(b));
        if a >= b { (a, b) } else { (b, a) }
    };

    (lighter + 0.05) / (darker + 0.05)
}

/// Picks black or white for text drawn on `background`.
///
/// One of the two always clears 4.5:1, so this is the safe choice for
/// arbitrary accents coming from the operating system.
#[allow(dead_code)]
pub fn best_foreground(background: Rgba) -> Rgba {
    let black = gpui::rgb(0x000000);
    let white = gpui::rgb(0xffffff);

    if contrast_ratio(black, background) >= contrast_ratio(white, background) {
        black
    } else {
        white
    }
}

#[cfg(test)]
mod tests {
    use gpui::{rgb, rgba};

    use super::{best_foreground, contrast_ratio, relative_luminance};

    #[test]
    fn luminance_endpoints_are_exact() {
        assert!(relative_luminance(rgb(0x000000)).abs() < 1e-6);
        assert!((relative_luminance(rgb(0xffffff)) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn black_on_white_is_the_maximum_ratio() {
        let ratio = contrast_ratio(rgb(0x000000), rgb(0xffffff));
        assert!((ratio - 21.0).abs() < 0.01, "ratio was {ratio}");
    }

    #[test]
    fn contrast_is_symmetric() {
        let a = rgb(0x11151b);
        let b = rgb(0xa7b1c0);
        assert!((contrast_ratio(a, b) - contrast_ratio(b, a)).abs() < 1e-6);
    }

    #[test]
    fn best_foreground_always_clears_aa() {
        for background in [rgb(0x5b9dff), rgb(0x1a63d8), rgb(0xf3c969), rgb(0x808080)] {
            let foreground = best_foreground(background);
            let ratio = contrast_ratio(foreground, background);
            assert!(ratio >= 4.5, "{foreground:?} on {background:?} was {ratio}");
        }
    }

    #[test]
    fn alpha_does_not_change_channel_luminance() {
        assert!(
            (relative_luminance(rgba(0x11151bff)) - relative_luminance(rgba(0x11151b00))).abs()
                < 1e-6
        );
    }
}
