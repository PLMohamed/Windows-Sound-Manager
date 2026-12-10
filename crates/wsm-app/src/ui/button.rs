//! Buttons and icon buttons.
//!
//! One component covers both shapes so states, sizing, focus and keyboard
//! activation cannot drift apart. Buttons are ordinary `div`s with an explicit
//! focus handle, which is what makes tab order and Enter/Space activation work
//! without a global key map.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    App, Div, FocusHandle, FontWeight, KeyDownEvent, Pixels, SharedString, Stateful, Window, div,
};

use crate::theme::{Theme, control, space, text};
use crate::ui::{is_activation, tooltip};

/// Visual weight of a button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    /// One per surface: the action the user most likely wants.
    Primary,
    /// The default: actions that are available but not emphasized.
    Secondary,
    /// Low-emphasis actions inside toolbars and rows.
    Ghost,
    /// Actions that destroy or interrupt. Never filled, never primary.
    Danger,
}

/// Control height, following the density scale.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Size {
    Xs,
    Sm,
    Md,
}

impl Size {
    fn metrics(self) -> (Pixels, Pixels, Pixels) {
        match self {
            Self::Xs => (control::XS, space::MD, text::XS),
            Self::Sm => (control::SM, space::MD, text::XS),
            Self::Md => (control::MD, space::LG, text::SM),
        }
    }
}

type PressHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// Builder for a button. Finish with [`Button::render`].
pub struct Button {
    id: SharedString,
    label: SharedString,
    square: bool,
    variant: Variant,
    size: Size,
    disabled: bool,
    loading: bool,
    focus: Option<FocusHandle>,
    tooltip: Option<SharedString>,
    on_press: Option<PressHandler>,
}

impl Button {
    /// A text button.
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            square: false,
            variant: Variant::Secondary,
            size: Size::Sm,
            disabled: false,
            loading: false,
            focus: None,
            tooltip: None,
            on_press: None,
        }
    }

    /// A square, glyph-only button. The glyph is a short text symbol.
    pub fn icon(id: impl Into<SharedString>, glyph: impl Into<SharedString>) -> Self {
        Self {
            square: true,
            ..Self::new(id, glyph)
        }
    }

    pub fn variant(mut self, variant: Variant) -> Self {
        self.variant = variant;
        self
    }

    pub fn size(mut self, size: Size) -> Self {
        self.size = size;
        self
    }

    /// Disables hover, press, focus and keyboard activation, and mutes the
    /// label. The button stays in the layout so nothing jumps.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Appends a progress ellipsis and disables the button while work runs.
    pub fn loading(mut self, loading: bool) -> Self {
        self.loading = loading;
        self
    }

    /// Registers the keyboard focus handle. Without it the button is
    /// mouse-only, so every real button in the app passes one.
    pub fn focus(mut self, focus: FocusHandle) -> Self {
        self.focus = Some(focus);
        self
    }

    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some(text.into());
        self
    }

    /// Runs on click, and on Enter or Space while focused.
    pub fn on_press(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_press = Some(Rc::new(handler));
        self
    }

    /// Builds the element. Always call this last.
    pub fn render(self, theme: &Theme) -> Stateful<Div> {
        let colors = theme.colors;
        let (height, padding, font_size) = self.size.metrics();
        let disabled = self.disabled || self.loading;
        let label = self.label_with_state();

        let mut element = div()
            .id(self.id.clone())
            .flex()
            .items_center()
            .justify_center()
            .gap(space::SM)
            .h(height)
            .rounded_md()
            .border_1()
            .text_size(font_size)
            .font_weight(FontWeight::MEDIUM)
            .whitespace_nowrap();

        element = if self.square {
            element.w(height)
        } else {
            element.px(padding)
        };

        if disabled {
            return element
                .bg(if self.variant == Variant::Primary {
                    colors.surface_active
                } else {
                    colors.surface
                })
                .border_color(colors.border)
                .text_color(colors.text_disabled)
                .child(label);
        }

        element = match self.variant {
            Variant::Primary => element
                .bg(colors.accent)
                .border_color(colors.accent)
                .text_color(colors.on_accent),
            Variant::Secondary => element
                .bg(colors.surface)
                .border_color(colors.border_strong)
                .text_color(colors.text),
            Variant::Ghost => element
                .bg(colors.surface)
                .border_color(colors.surface)
                .text_color(colors.text_muted),
            Variant::Danger => element
                .bg(colors.surface)
                .border_color(colors.danger)
                .text_color(colors.danger),
        };

        let hover = match self.variant {
            Variant::Primary => (colors.accent_hover, colors.accent_hover),
            Variant::Secondary => (colors.surface_hover, colors.border_strong),
            Variant::Ghost => (colors.surface_hover, colors.surface_hover),
            Variant::Danger => (colors.danger_subtle, colors.danger),
        };
        let pressed = match self.variant {
            Variant::Primary => colors.accent_pressed,
            _ => colors.surface_active,
        };
        let theme = *theme;

        element = element
            .cursor_pointer()
            .hover(move |style| style.bg(hover.0).border_color(hover.1))
            .active(move |style| style.bg(pressed))
            .focus(move |style| style.shadow(theme.focus_ring()));

        if let Some(focus) = self.focus {
            element = element.track_focus(&focus);
        }

        if let Some(text) = self.tooltip {
            element = element.tooltip(move |_, cx| tooltip::view(cx, theme, text.clone()));
        }

        if let Some(handler) = self.on_press {
            let click = handler.clone();
            element = element.on_click(move |_, window, cx| (click)(window, cx));

            let key = handler.clone();
            element = element.on_key_down(move |event: &KeyDownEvent, window, cx| {
                if is_activation(event) {
                    (key)(window, cx);
                    cx.stop_propagation();
                }
            });
        }

        element.child(label)
    }

    fn label_with_state(&self) -> SharedString {
        if self.loading {
            SharedString::from(format!("{}…", self.label))
        } else {
            self.label.clone()
        }
    }
}

/// Shorthand for a text button.
pub fn button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    variant: Variant,
) -> Button {
    Button::new(id, label).variant(variant)
}

/// Shorthand for a glyph button.
pub fn icon_button(id: impl Into<SharedString>, glyph: impl Into<SharedString>) -> Button {
    Button::icon(id, glyph)
}
