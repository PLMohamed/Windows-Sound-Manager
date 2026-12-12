//! Status indicators.
//!
//! Color is never the only signal: every dot is rendered next to a text label,
//! and the loading tone also changes shape through motion rather than hue.

use gpui::prelude::*;
use gpui::{Animation, AnimationExt, AnyElement, Div, ElementId, Rgba, SharedString, div};

use crate::theme::tokens::radius::{Radius, RadiusExt};
use crate::theme::{Theme, duration, size, space, text};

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
            Self::Neutral => colors.muted_foreground,
            Self::Accent => colors.foreground,
            Self::Success => colors.success,
            Self::Warning => colors.warning,
            Self::Danger => colors.destructive,
            Self::Loading => colors.foreground,
        }
    }
}

/// A 6px dot. `id` keeps the loading animation stable across frames, so it
/// must be unique per rendered dot.
pub fn dot(theme: &Theme, tone: Tone, id: impl Into<SharedString>) -> AnyElement {
    let dot = div()
        .flex_none()
        .size(size::DOT)
        .radius(Radius::Full)
        .bg(tone.color(theme));

    match (tone, theme.transition(duration::PULSE)) {
        (Tone::Loading, Some(pulse)) => dot
            .with_animation(
                ElementId::Name(id.into()),
                Animation::new(pulse)
                    .repeat()
                    .with_easing(gpui::ease_in_out),
                |element, delta| element.opacity(0.4 + 0.6 * delta),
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
