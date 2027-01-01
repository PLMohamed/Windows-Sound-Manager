//! Single-line text and numeric fields.
//!
//! The field is a focusable div: GPUI 0.2.2 has no text-input primitive that
//! fits the numeric volume editor, so views attach their own key handling to
//! the element this builder returns.

use gpui::prelude::*;
use gpui::{AnyElement, Div, FocusHandle, Pixels, SharedString, Stateful, div};

use crate::theme::{Radius, RadiusExt, Theme, control, layout, space, text};

/// Builder for a compact numeric or text field.
pub struct Input {
    id: SharedString,
    value: SharedString,
    focus: Option<FocusHandle>,
    editing: bool,
    width: Option<Pixels>,
    placeholder: Option<SharedString>,
    start_aligned: bool,
}

impl Input {
    pub fn new(id: impl Into<SharedString>, value: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            value: value.into(),
            focus: None,
            editing: false,
            width: None,
            placeholder: None,
            start_aligned: false,
        }
    }

    pub fn focus(mut self, focus: FocusHandle) -> Self {
        self.focus = Some(focus);
        self
    }

    /// Overrides the default numeric width, for text fields such as search.
    pub fn width(mut self, width: Pixels) -> Self {
        self.width = Some(width);
        self
    }

    /// Shows muted helper text while the value is empty.
    pub fn placeholder(mut self, text: impl Into<SharedString>) -> Self {
        self.placeholder = Some(text.into());
        self
    }

    /// Aligns the value to the leading edge for prose fields such as search.
    pub fn start_aligned(mut self, aligned: bool) -> Self {
        self.start_aligned = aligned;
        self
    }

    /// Draws the focused edge while the value is being edited.
    pub fn editing(mut self, editing: bool) -> Self {
        self.editing = editing;
        self
    }

    /// Builds the field. Callers may chain `on_click` and `on_key_down`.
    pub fn render(self, theme: &Theme) -> Stateful<Div> {
        let colors = theme.colors;
        let theme = *theme;

        let mut element = div()
            .id(self.id)
            .flex()
            .items_center()
            .justify_center()
            .h(control::MD)
            .w(self.width.unwrap_or(layout::NUMERIC_WIDTH))
            .min_w(space::ZERO)
            .max_w_full()
            .overflow_hidden()
            .when(self.start_aligned, |element| element.justify_start())
            .radius(Radius::Md)
            .border_1()
            .border_color(if self.editing {
                colors.ring
            } else {
                colors.input
            })
            .bg(colors.card)
            .shadow(theme.shadow_xs())
            .px(space::MD)
            .text_size(text::BASE)
            .text_color(colors.foreground)
            .cursor_pointer()
            .hover(move |style| style.border_color(colors.ring));

        if let Some(focus) = self.focus {
            element = element.track_focus(&focus);
        }

        let content: AnyElement = if self.value.is_empty() {
            match self.placeholder {
                Some(placeholder) => div()
                    .min_w(space::ZERO)
                    .truncate()
                    .text_color(colors.muted_foreground)
                    .child(placeholder)
                    .into_any_element(),
                None => div()
                    .min_w(space::ZERO)
                    .truncate()
                    .child(self.value)
                    .into_any_element(),
            }
        } else {
            div()
                .min_w(space::ZERO)
                .truncate()
                .child(self.value)
                .into_any_element()
        };

        element.child(content)
    }
}

/// Shorthand for [`Input::new`].
pub fn input(id: impl Into<SharedString>, value: impl Into<SharedString>) -> Input {
    Input::new(id, value)
}
