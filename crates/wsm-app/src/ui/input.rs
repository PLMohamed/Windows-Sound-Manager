//! Single-line text and numeric fields.
//!
//! The field is a focusable div: GPUI 0.2.2 has no text-input primitive that
//! fits the numeric volume editor, so views attach their own key handling to
//! the element this builder returns.

use gpui::prelude::*;
use gpui::{Div, FocusHandle, SharedString, Stateful, div};

use crate::theme::{Radius, RadiusExt, Theme, control, layout, space, text};

/// Builder for a compact numeric or text field.
pub struct Input {
    id: SharedString,
    value: SharedString,
    focus: Option<FocusHandle>,
    editing: bool,
}

impl Input {
    pub fn new(id: impl Into<SharedString>, value: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            value: value.into(),
            focus: None,
            editing: false,
        }
    }

    pub fn focus(mut self, focus: FocusHandle) -> Self {
        self.focus = Some(focus);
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
            .w(layout::NUMERIC_WIDTH)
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
            .hover(move |style| style.border_color(colors.ring))
            .focus(move |style| style.shadow(theme.focus_ring()).border_color(colors.ring));

        if let Some(focus) = self.focus {
            element = element.track_focus(&focus);
        }

        element.child(self.value)
    }
}

/// Shorthand for [`Input::new`].
pub fn input(id: impl Into<SharedString>, value: impl Into<SharedString>) -> Input {
    Input::new(id, value)
}
