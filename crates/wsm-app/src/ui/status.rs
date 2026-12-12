//! Status indicators.
//!
//! Color is never the only signal: every dot is rendered next to a text label.
//! Loading uses a spinner; passive state dots are static.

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
    /// Work in progress. Uses a spinner instead of a dot.
    Loading,
}

impl Tone {
    /// Foreground color for the tone's text and marker.
    pub fn color(self, theme: &Theme) -> Rgba {
        let colors = theme.colors;

        match self {
            Self::Neutral => colors.muted_foreground,
            Self::Accent | Self::Loading => colors.foreground,
            Self::Success => colors.success,
            Self::Warning => colors.warning,
            Self::Danger => colors.destructive,
        }
    }
}

/// A static 8px dot.
pub fn dot(theme: &Theme, tone: Tone, _id: impl Into<SharedString>) -> AnyElement {
    div()
        .flex_none()
        .size(size::DOT)
        .radius(Radius::Full)
        .bg(tone.color(theme))
        .into_any_element()
}

/// A 14px spinner. GPUI 0.2.2 cannot rotate a div, so the ring pulses at 30%
/// to full opacity on a 1s linear loop; reduced motion renders it static.
pub fn spinner(theme: &Theme, id: impl Into<SharedString>) -> AnyElement {
    let ring = div()
        .flex_none()
        .size(size::SPINNER)
        .radius(Radius::Full)
        .border_2()
        .border_color(theme.colors.system_accent);

    match theme.transition(duration::SPINNER) {
        Some(spin) => ring
            .with_animation(
                ElementId::Name(id.into()),
                Animation::new(spin).repeat().with_easing(gpui::linear),
                |element, delta| element.opacity(0.3 + 0.7 * delta),
            )
            .into_any_element(),
        None => ring.into_any_element(),
    }
}

/// Dot plus label, the standard inline status line.
pub fn status(
    theme: &Theme,
    tone: Tone,
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
) -> Div {
    let marker = if tone == Tone::Loading {
        spinner(theme, id)
    } else {
        dot(theme, tone, id)
    };

    div()
        .flex()
        .items_center()
        .gap(space::SM)
        .text_size(text::XS)
        .text_color(tone.color(theme))
        .child(marker)
        .child(label.into())
}
