//! Central design tokens.
//!
//! The palette is intentionally small and neutral. Views must use these
//! functions instead of hard-coded colors so a future light theme only has to
//! change this module.

use gpui::{Rgba, rgb};

pub fn background() -> Rgba {
    rgb(0x0b0d10)
}

pub fn surface() -> Rgba {
    rgb(0x11151b)
}

pub fn surface_hover() -> Rgba {
    rgb(0x1a2028)
}

pub fn accent_muted() -> Rgba {
    rgb(0x16253d)
}

pub fn border() -> Rgba {
    rgb(0x252c36)
}

pub fn text() -> Rgba {
    rgb(0xe7ebf1)
}

pub fn text_muted() -> Rgba {
    rgb(0x8b94a3)
}

pub fn accent() -> Rgba {
    rgb(0x5b9dff)
}

#[allow(dead_code)]
pub fn success() -> Rgba {
    rgb(0x3ddc97)
}

pub fn warning() -> Rgba {
    rgb(0xf3c969)
}

pub fn danger() -> Rgba {
    rgb(0xf07178)
}
