//! Small status badges.
//!
//! Always paired with a label; a badge never communicates state by color
//! alone, because its text already says what the state is.
//!
//! The tone maps onto the shadcn variants: Accent is the secondary badge,
//! Neutral is the outline badge, Success and Warning put their tone text on a
//! 10% fill, and Danger is the destructive badge without a solid red fill.

use gpui::prelude::*;
use gpui::{Div, FontWeight, Rgba, SharedString, div};

use crate::theme::{Radius, RadiusExt, TRANSPARENT, Theme, size, text};
use crate::ui::status::Tone;

/// A label such as `Default` or `Unplugged`.
pub fn badge(theme: &Theme, label: impl Into<SharedString>, tone: Tone) -> Div {
    let colors = theme.colors;
    let (background, foreground, border): (Rgba, Rgba, Rgba) = match tone {
        Tone::Neutral => (TRANSPARENT, colors.muted_foreground, colors.border),
        Tone::Accent | Tone::Loading => (
            colors.secondary,
            colors.secondary_foreground,
            colors.secondary,
        ),
        Tone::Success => (colors.success_subtle, colors.success, colors.success_subtle),
        Tone::Warning => (colors.warning_subtle, colors.warning, colors.warning_subtle),
        Tone::Danger => (
            colors.destructive_fill,
            colors.destructive,
            colors.destructive,
        ),
    };

    div()
        .flex_none()
        .flex()
        .items_center()
        .h(size::BADGE_HEIGHT)
        .px(size::BADGE_PADDING)
        .radius(Radius::Md)
        .border_1()
        .border_color(border)
        .bg(background)
        .text_color(foreground)
        .text_size(text::XS)
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .child(label.into())
}
