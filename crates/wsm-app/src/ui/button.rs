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

use crate::theme::{Radius, RadiusExt, Theme, control, space, text};
use crate::ui::{
    is_activation,
    status::{self, Tone},
    tooltip,
};

/// Visual weight of a button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    /// One per surface: the action the user most likely wants.
    Primary,
    /// The default: actions that are available but not emphasized.
    Secondary,
    /// Low-emphasis actions inside toolbars and rows.
    Ghost,
}

/// Control height, following the 32/36/40 scale.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Size {
    /// 32px high, 12px horizontal padding.
    Sm,
    /// 36px high, 16px horizontal padding. The default.
    #[default]
    Md,
    /// 40px high, 24px horizontal padding.
    #[allow(dead_code)]
    Lg,
    /// 36×36 square, no horizontal padding.
    Icon,
}

impl Size {
    /// Height, horizontal padding and label size.
    fn metrics(self) -> (Pixels, Pixels, Pixels) {
        match self {
            Self::Sm => (control::SM, space::MD, text::BASE),
            Self::Md => (control::MD, space::LG, text::BASE),
            Self::Lg => (control::LG, space::XL, text::BASE),
            Self::Icon => (control::ICON, space::ZERO, text::BASE),
        }
    }
}

type PressHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// Builder for a button. Finish with [`Button::render`].
pub struct Button {
    id: SharedString,
    label: SharedString,
    variant: Variant,
    size: Size,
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
            variant: Variant::Secondary,
            size: Size::Md,
            loading: false,
            focus: None,
            tooltip: None,
            on_press: None,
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

    /// Appends a progress indicator and disables the button while work runs.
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
        let disabled = self.loading;
        let loading = self.loading;
        let loading_id = SharedString::from(format!("{}-loading", self.id));
        let label = self.label;

        let mut element = div()
            .id(self.id.clone())
            .flex()
            .items_center()
            .justify_center()
            .gap(space::SM)
            .h(height)
            .radius(Radius::Md)
            .border_1()
            .text_size(font_size)
            .font_weight(FontWeight::MEDIUM)
            .whitespace_nowrap();

        element = element.px(padding);

        if self.size == Size::Icon {
            element = element.w(height);
        }

        if disabled {
            element = element
                .bg(if self.variant == Variant::Primary {
                    colors.surface_active
                } else {
                    colors.surface
                })
                .border_color(colors.border)
                .text_color(colors.text_disabled);

            if loading {
                element = element.child(status::dot(theme, Tone::Loading, loading_id));
            }

            return element.child(label);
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
        };

        let hover = match self.variant {
            Variant::Primary => (colors.accent_hover, colors.accent_hover),
            Variant::Secondary => (colors.surface_hover, colors.border_strong),
            Variant::Ghost => (colors.surface_hover, colors.surface_hover),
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
}

/// Shorthand for a text button.
pub fn button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    variant: Variant,
) -> Button {
    Button::new(id, label).variant(variant)
}
