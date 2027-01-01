//! Buttons and icon buttons.
//!
//! One component covers both shapes so states, sizing, focus and keyboard
//! activation cannot drift apart. Buttons are ordinary `div`s with an explicit
//! focus handle, which is what makes tab order and Enter/Space activation work
//! without a global key map.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    App, Div, FocusHandle, FontWeight, KeyDownEvent, Pixels, Rgba, SharedString, Stateful, Window,
    div,
};

use crate::theme::{Radius, RadiusExt, TRANSPARENT, Theme, control, space, text};
use crate::ui::{is_activation, status, tooltip};

/// Visual weight of a button, following shadcn/ui.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(dead_code)]
pub enum Variant {
    /// The action the user most likely wants. Solid primary fill.
    #[default]
    Default,
    /// A filled but quiet action.
    Secondary,
    /// A bordered transparent action.
    Outline,
    /// A transparent action with no border until hover.
    Ghost,
    /// A recovery or removal action. Never a solid red fill.
    Destructive,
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

/// Background, border and text for a variant at rest.
fn palette(theme: &Theme, variant: Variant) -> (Rgba, Rgba, Rgba) {
    let colors = theme.colors;

    match variant {
        Variant::Default => (colors.primary, colors.primary, colors.primary_foreground),
        Variant::Secondary => (
            colors.secondary,
            colors.secondary,
            colors.secondary_foreground,
        ),
        Variant::Outline => (TRANSPARENT, colors.input, colors.foreground),
        Variant::Ghost => (TRANSPARENT, TRANSPARENT, colors.foreground),
        Variant::Destructive => (TRANSPARENT, TRANSPARENT, colors.destructive),
    }
}

/// Background, border and text while hovered.
fn hover_palette(theme: &Theme, variant: Variant) -> (Rgba, Rgba, Rgba) {
    let colors = theme.colors;

    match variant {
        Variant::Default => (
            colors.primary_hover,
            colors.primary_hover,
            colors.primary_foreground,
        ),
        Variant::Secondary => (colors.accent, colors.accent, colors.accent_foreground),
        Variant::Outline => (colors.accent, colors.input, colors.foreground),
        Variant::Ghost => (colors.accent, colors.accent, colors.accent_foreground),
        Variant::Destructive => (
            colors.destructive_fill,
            colors.destructive_fill,
            colors.destructive,
        ),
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

    /// Shows a spinner before the label and disables the button while work
    /// runs. The label stays visible; only the leading content becomes the
    /// spinner.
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
        let (height, padding, font_size) = self.size.metrics();
        let loading = self.loading;
        let label = self.label;
        let variant = self.variant;

        let mut element = div()
            .id(self.id.clone())
            .flex()
            .items_center()
            .justify_center()
            .gap(space::SM)
            .min_w(space::ZERO)
            .max_w_full()
            .h(height)
            .radius(Radius::Md)
            .border_1()
            .text_size(font_size)
            .font_weight(FontWeight::MEDIUM)
            .whitespace_nowrap()
            .px(padding);

        if self.size == Size::Icon {
            element = element.w(height);
        }

        if loading {
            let spinner_id = SharedString::from(format!("{}-spinner", self.id));
            element = element
                .bg(theme.colors.secondary)
                .border_color(theme.colors.border)
                .text_color(theme.colors.disabled)
                .cursor_default()
                .child(status::spinner(theme, spinner_id))
                .child(div().min_w(space::ZERO).truncate().child(label));

            // A loading button is disabled, so it must leave the tab order too.
            return element;
        }

        let (background, border, foreground) = palette(theme, variant);
        let (hover_background, hover_border, hover_foreground) = hover_palette(theme, variant);
        let theme = *theme;
        let colors = theme.colors;

        element = element
            .bg(background)
            .border_color(border)
            .text_color(foreground)
            .shadow(theme.shadow_xs())
            .cursor_pointer()
            .hover(move |style| {
                style
                    .bg(hover_background)
                    .border_color(hover_border)
                    .text_color(hover_foreground)
            })
            .active(move |style| style.bg(colors.secondary));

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

        element.child(div().min_w(space::ZERO).truncate().child(label))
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
