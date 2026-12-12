//! Inline messages: loading, empty, error, planned and informational.
//!
//! Inline messages are the default feedback mechanism. They appear where the
//! action happened and stay until the condition changes. Tooltips explain,
//! toasts announce background events, and modals are reserved for
//! confirmations. A message never replaces the content area silently: the
//! surrounding controls stay usable.

use gpui::prelude::*;
use gpui::{Animation, AnimationExt, AnyElement, Div, ElementId, FontWeight, SharedString, div};

use crate::theme::{Radius, RadiusExt, Theme, duration, space, text};
use crate::ui::status::{self, Tone};

/// The kind of message decides both tone and dot behavior.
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

/// A bordered message block. Add an action with `.child(...)` if the user can
/// recover from the condition.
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

    let content = div()
        .flex()
        .flex_col()
        .gap(space::SM)
        .radius(Radius::Xl)
        .border_1()
        .border_color(if kind == Kind::Error {
            colors.destructive
        } else {
            colors.border
        })
        .bg(colors.card)
        .p(space::XL)
        .child(
            div()
                .flex()
                .items_center()
                .gap(space::SM)
                .text_size(text::BASE)
                .font_weight(FontWeight::MEDIUM)
                .text_color(tone.color(theme))
                .child(status::dot(theme, tone, "message-state"))
                .child(title),
        )
        .child(
            div()
                .text_size(text::BASE)
                .text_color(colors.muted_foreground)
                .child(body.into()),
        );

    let inner: AnyElement = match theme.transition(duration::BASE) {
        Some(animation) => content
            .with_animation(animation_id, Animation::new(animation), |element, delta| {
                element.opacity(delta)
            })
            .into_any_element(),
        None => content.into_any_element(),
    };

    div().child(inner)
}
