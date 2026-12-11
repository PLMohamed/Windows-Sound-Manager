//! Read-only Windows appearance preferences used by the design tokens.
//!
//! The UI needs three facts that live in user settings rather than in the
//! render surface: whether high contrast is on, whether the user allows
//! animations, and the current system accent color. All three are read with
//! documented `user32`/`dwmapi` entry points; nothing here is on the audio
//! path and nothing here fails hard. A missing value falls back to a safe
//! default and the UI keeps working.

/// An sRGB color with 8-bit channels, independent of any UI framework type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }
}

/// The system colors Windows uses for high contrast.
///
/// These are read from the active high-contrast theme, so both dark and light
/// variants work. They are never mixed with the regular palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HighContrastColors {
    /// Window background.
    pub background: Rgb,
    /// Window surface. Windows often reports the same color as the background.
    pub surface: Rgb,
    /// Window text.
    pub text: Rgb,
    /// Secondary text (`COLOR_GRAYTEXT`).
    pub muted: Rgb,
    /// Selection background (`COLOR_HIGHLIGHT`).
    pub highlight: Rgb,
    /// Text drawn on the selection background (`COLOR_HIGHLIGHTTEXT`).
    pub highlight_text: Rgb,
    /// Accent/link color (`COLOR_HOTLIGHT`), or the highlight color when the
    /// theme does not define one.
    pub accent: Rgb,
}

/// User appearance preferences that the design tokens adapt to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SystemAppearance {
    /// Windows high contrast mode is enabled.
    pub high_contrast: bool,
    /// The user allows window and UI animations.
    pub animations_enabled: bool,
    /// The current DWM accent color, when one is available.
    pub accent: Option<Rgb>,
    /// System colors for the active high-contrast theme.
    pub high_contrast_colors: Option<HighContrastColors>,
}

impl Default for SystemAppearance {
    fn default() -> Self {
        Self {
            high_contrast: false,
            animations_enabled: true,
            accent: None,
            high_contrast_colors: None,
        }
    }
}

/// Reads the current appearance preferences.
///
/// Every field is optional at the OS level; failures degrade to
/// [`SystemAppearance::default`] rather than bubbling up. Call this off the
/// audio path, e.g. at startup and when the window appearance changes.
pub fn read_system_appearance() -> SystemAppearance {
    let defaults = SystemAppearance::default();
    let high_contrast = high_contrast().unwrap_or(defaults.high_contrast);

    SystemAppearance {
        high_contrast,
        animations_enabled: animations_enabled().unwrap_or(defaults.animations_enabled),
        accent: accent_color(),
        high_contrast_colors: if high_contrast {
            high_contrast_colors()
        } else {
            None
        },
    }
}

/// Converts an `ARGB` color as returned by DWM into an opaque sRGB color.
///
/// The high byte is the alpha channel and is discarded: the accent is always
/// applied as an opaque fill.
pub const fn rgb_from_argb(argb: u32) -> Rgb {
    Rgb {
        r: ((argb >> 16) & 0xff) as u8,
        g: ((argb >> 8) & 0xff) as u8,
        b: (argb & 0xff) as u8,
    }
}

/// Converts a Win32 `COLORREF` into an opaque sRGB color.
///
/// `COLORREF` is stored as `0x00BBGGRR`, the opposite byte order from ARGB.
pub const fn rgb_from_colorref(colorref: u32) -> Rgb {
    Rgb {
        r: (colorref & 0xff) as u8,
        g: ((colorref >> 8) & 0xff) as u8,
        b: ((colorref >> 16) & 0xff) as u8,
    }
}

#[cfg(windows)]
fn high_contrast() -> Option<bool> {
    use std::ffi::c_void;
    use std::mem::size_of;

    use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
    use windows::Win32::UI::WindowsAndMessaging::{
        SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
    };

    let mut info = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };

    // SAFETY: `info` is a live, correctly sized `HIGHCONTRASTW` whose `cbSize`
    // is set before the call. `SPI_GETHIGHCONTRAST` only writes through the
    // pointer for the duration of the call and performs no ownership transfer.
    unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            info.cbSize,
            Some(&mut info as *mut HIGHCONTRASTW as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .ok()?;
    }

    Some(info.dwFlags.contains(HCF_HIGHCONTRASTON))
}

#[cfg(windows)]
fn animations_enabled() -> Option<bool> {
    use std::ffi::c_void;

    use windows::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
    };
    use windows::core::BOOL;

    let mut enabled = BOOL(1);

    // SAFETY: `SPI_GETCLIENTAREAANIMATION` writes a single `BOOL` to the
    // provided pointer, which points at a live local of exactly that type.
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(&mut enabled as *mut BOOL as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .ok()?;
    }

    Some(enabled.as_bool())
}

#[cfg(windows)]
fn accent_color() -> Option<Rgb> {
    use windows::Win32::Graphics::Dwm::DwmGetColorizationColor;
    use windows::core::BOOL;

    let mut argb = 0u32;
    let mut opaque = BOOL(0);

    // SAFETY: both pointers reference live locals of the exact types DWM
    // writes. The call is documented as read-only with respect to settings.
    unsafe { DwmGetColorizationColor(&mut argb, &mut opaque) }.ok()?;

    Some(rgb_from_argb(argb))
}

#[cfg(windows)]
fn high_contrast_colors() -> Option<HighContrastColors> {
    use windows::Win32::Graphics::Gdi::{
        COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_HOTLIGHT, COLOR_WINDOW,
        COLOR_WINDOWTEXT, GetSysColor,
    };

    fn sys_color(index: windows::Win32::Graphics::Gdi::SYS_COLOR_INDEX) -> Rgb {
        // SAFETY: `GetSysColor` only reads the current system color table.
        rgb_from_colorref(unsafe { GetSysColor(index) })
    }

    let background = sys_color(COLOR_WINDOW);
    let text = sys_color(COLOR_WINDOWTEXT);
    let highlight = sys_color(COLOR_HIGHLIGHT);
    let hotlight = sys_color(COLOR_HOTLIGHT);
    // `COLOR_HOTLIGHT` is zero on themes that do not define a link color.
    let accent = if hotlight == Rgb::new(0, 0, 0) {
        highlight
    } else {
        hotlight
    };

    Some(HighContrastColors {
        background,
        surface: background,
        text,
        muted: {
            let muted = sys_color(COLOR_GRAYTEXT);
            if muted == background { text } else { muted }
        },
        highlight,
        highlight_text: sys_color(COLOR_HIGHLIGHTTEXT),
        accent,
    })
}

#[cfg(not(windows))]
fn high_contrast() -> Option<bool> {
    None
}

#[cfg(not(windows))]
fn high_contrast_colors() -> Option<HighContrastColors> {
    None
}

#[cfg(not(windows))]
fn animations_enabled() -> Option<bool> {
    None
}

#[cfg(not(windows))]
fn accent_color() -> Option<Rgb> {
    None
}

#[cfg(test)]
mod tests {
    use super::{Rgb, SystemAppearance, rgb_from_argb, rgb_from_colorref};

    #[test]
    fn argb_conversion_drops_alpha_and_keeps_channel_order() {
        assert_eq!(rgb_from_argb(0xff1a_63d8), Rgb::new(0x1a, 0x63, 0xd8));
        assert_eq!(rgb_from_argb(0x0000_0000), Rgb::new(0, 0, 0));
        assert_eq!(rgb_from_argb(0x80ff_ffff), Rgb::new(0xff, 0xff, 0xff));
    }

    #[test]
    fn colorref_conversion_reverses_the_byte_order() {
        // COLORREF red is 0x000000FF; blue is 0x00FF0000.
        assert_eq!(rgb_from_colorref(0x0000_00ff), Rgb::new(0xff, 0, 0));
        assert_eq!(rgb_from_colorref(0x00ff_0000), Rgb::new(0, 0, 0xff));
        assert_eq!(rgb_from_colorref(0x001a_63d8), Rgb::new(0xd8, 0x63, 0x1a));
    }

    #[test]
    fn defaults_favour_animations_and_no_high_contrast() {
        let defaults = SystemAppearance::default();
        assert!(!defaults.high_contrast);
        assert!(defaults.animations_enabled);
        assert!(defaults.accent.is_none());
        assert!(defaults.high_contrast_colors.is_none());
    }
}
