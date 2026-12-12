//! Small status badges.
//!
//! Always paired with a label; a badge never communicates state by color
//! alone, because its text already says what the state is.

use gpui::prelude::*;
use gpui::{Div, FontWeight, Rgba, SharedString, div};

use crate::theme::{Radius, RadiusExt, Theme, size, text};
use crate::ui::status::Tone;

/// A pill label such as `DEFAULT` or `UNPLUGGED`.
pub fn badge(theme: &Theme, label: impl Into<SharedString>, tone: Tone) -> Div {
    let colors = theme.colors;
    let (background, foreground): (Rgba, Rgba) = match tone {
        Tone::Neutral => (colors.accent, colors.muted_foreground),
        Tone::Accent | Tone::Loading => (colors.accent, colors.accent_foreground),
        Tone::Success => (colors.success_subtle, colors.success),
        Tone::Warning => (colors.warning_subtle, colors.warning),
        Tone::Danger => (colors.destructive_fill, colors.destructive),
    };

    div()
        .flex_none()
        .flex()
        .items_center()
        .h(size::BADGE_HEIGHT)
        .px(size::BADGE_PADDING)
        .radius(Radius::Md)
        .border_1()
        .border_color(background)
        .bg(background)
        .text_color(foreground)
        .text_size(text::XS)
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .child(label.into())
}
