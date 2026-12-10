//! Small status badges.
//!
//! Always paired with a label; a badge never communicates state by color
//! alone, because its text already says what the state is.

use gpui::prelude::*;
use gpui::{Div, Rgba, SharedString, div};

use crate::theme::{Theme, space, text};
use crate::ui::status::Tone;

/// A pill label such as `DEFAULT` or `UNPLUGGED`.
pub fn badge(theme: &Theme, label: impl Into<SharedString>, tone: Tone) -> Div {
    let colors = theme.colors;
    let background: Rgba = match tone {
        Tone::Neutral => colors.surface_hover,
        Tone::Accent | Tone::Loading => colors.accent_subtle,
        Tone::Success => colors.success_subtle,
        Tone::Warning => colors.warning_subtle,
        Tone::Danger => colors.danger_subtle,
    };

    div()
        .flex_none()
        .flex()
        .items_center()
        .px(space::MD)
        .py(space::XXS)
        .rounded_full()
        .bg(background)
        .text_color(tone.color(theme))
        .text_size(text::XS)
        .whitespace_nowrap()
        .child(label.into())
}
