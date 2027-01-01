//! Inline messages: loading, empty, error and planned.
//!
//! Inline messages are the default feedback mechanism. They appear where the
//! action happened and stay until the condition changes. A message is a card:
//! a 16px tone marker, a 14/500 title and 14/400 muted body. Only the
//! destructive kind colours its border, and only at 50% alpha.

use gpui::prelude::*;
use gpui::{Animation, AnimationExt, AnyElement, Div, ElementId, FontWeight, SharedString, div};

use crate::theme::{Radius, RadiusExt, Theme, duration, size, space, text};
use crate::ui::card::card;
use crate::ui::status::{self, Tone};

/// The kind of message decides both tone and border.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Loading,
    Empty,
    Error,
    Planned,
}

impl Kind {
    fn tone(self) -> Tone {
        match self {
            Self::Loading => Tone::Loading,
            Self::Empty => Tone::Neutral,
            Self::Error => Tone::Danger,
            Self::Planned => Tone::Accent,
        }
    }
}

/// A card-shaped message block. Add recovery actions with `.child(...)`.
pub fn message(
    theme: &Theme,
    kind: Kind,
    title: impl Into<SharedString>,
    body: impl Into<SharedString>,
) -> Div {
    let colors = theme.colors;
    let tone = kind.tone();
    let title = title.into();
    let animation_id = ElementId::Name(format!("message-{title}").into());

    let marker: AnyElement = if tone == Tone::Loading {
        div()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .size(size::MESSAGE_MARKER)
            .child(status::spinner(
                theme,
                SharedString::from(format!("message-spinner-{title}")),
            ))
            .into_any_element()
    } else {
        div()
            .flex_none()
            .size(size::MESSAGE_MARKER)
            .radius(Radius::Full)
            .bg(tone.color(theme))
            .into_any_element()
    };

    let content = div()
        .flex()
        .flex_col()
        .min_w(space::ZERO)
        .gap(space::SM)
        .child(
            div()
                .flex()
                .items_center()
                .gap(space::SM)
                .min_w(space::ZERO)
                .text_size(text::BASE)
                .font_weight(FontWeight::MEDIUM)
                .text_color(colors.foreground)
                .child(marker)
                .child(div().flex_1().min_w(space::ZERO).child(title)),
        )
        .child(
            div()
                .min_w(space::ZERO)
                .text_size(text::BASE)
                .text_color(colors.muted_foreground)
                .child(body.into()),
        );

    let mut element = card().content(content).render(theme);
    if kind == Kind::Error {
        element = element.border_color(colors.destructive_border);
    }

    let inner: AnyElement = match theme.transition(duration::MESSAGE) {
        Some(animation) => element
            .with_animation(animation_id, Animation::new(animation), |element, delta| {
                element.opacity(delta)
            })
            .into_any_element(),
        None => element.into_any_element(),
    };

    div().min_w(space::ZERO).max_w_full().child(inner)
}
