//! Small status badges.
//!
//! Always paired with a label; a badge never communicates state by color
//! alone, because its text already says what the state is.

use gpui::prelude::*;
use gpui::{Div, Rgba, SharedString, div};

use crate::theme::{Radius, RadiusExt, Theme, space, text};
use crate::ui::status::Tone;

/// A pill label such as `DEFAULT` or `UNPLUGGED`.
pub fn badge(theme: &Theme, label: impl Into<SharedString>, tone: Tone) -> Div {
    let colors = theme.colors;
    let (background, foreground): (Rgba, Rgba) = match tone {
        Tone::Neutral => (colors.surface_hover, colors.text_muted),
        Tone::Accent | Tone::Loading => (colors.accent_subtle, colors.on_accent_subtle),
        Tone::Success => (colors.success_subtle, colors.success),
        Tone::Warning => (colors.warning_subtle, colors.warning),
        Tone::Danger => (colors.danger_subtle, colors.danger),
    };

    div()
        .flex_none()
        .flex()
        .items_center()
        .px(space::MD)
        .py(space::XXS)
        .radius(Radius::Full)
        .bg(background)
        .text_color(foreground)
        .text_size(text::XS)
        .whitespace_nowrap()
        .child(label.into())
}
