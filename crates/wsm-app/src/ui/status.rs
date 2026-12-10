//! Status indicators.
//!
//! Color is never the only signal: every dot is rendered next to a text label,
//! and the loading tone also changes shape through motion rather than hue.

use gpui::prelude::*;
use gpui::{Animation, AnimationExt, AnyElement, Div, ElementId, Rgba, SharedString, div, px};

use crate::theme::{Theme, duration, space, text};

/// Meaning of a status line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Neutral,
    Accent,
    Success,
    Warning,
    Danger,
    /// Work in progress. Only this tone animates.
    Loading,
}

impl Tone {
    /// Foreground color for the tone's text and dot.
    pub fn color(self, theme: &Theme) -> Rgba {
        let colors = theme.colors;

        match self {
            Self::Neutral => colors.text_muted,
            Self::Accent => colors.accent_text,
            Self::Success => colors.success,
            Self::Warning => colors.warning,
            Self::Danger => colors.danger,
            Self::Loading => colors.accent_text,
        }
    }
}

/// A 7px dot. `id` keeps the loading animation stable across frames, so it
/// must be unique per rendered dot.
pub fn dot(theme: &Theme, tone: Tone, id: impl Into<SharedString>) -> AnyElement {
    let dot = div()
        .flex_none()
        .size(px(7.0))
        .rounded_full()
        .bg(tone.color(theme));

    match (tone, theme.transition(duration::FAST)) {
        (Tone::Loading, Some(duration)) => dot
            .with_animation(
                ElementId::Name(id.into()),
                Animation::new(duration).repeat(),
                |element, delta| element.opacity(0.35 + 0.65 * delta),
            )
            .into_any_element(),
        _ => dot.into_any_element(),
    }
}

/// Dot plus label, the standard inline status line.
pub fn status(
    theme: &Theme,
    tone: Tone,
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
) -> Div {
    div()
        .flex()
        .items_center()
        .gap(space::SM)
        .text_size(text::XS)
        .text_color(tone.color(theme))
        .child(dot(theme, tone, id))
        .child(label.into())
}
