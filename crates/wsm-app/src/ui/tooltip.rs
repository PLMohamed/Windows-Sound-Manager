//! Tooltips for icon-only and ambiguous controls.
//!
//! A tooltip never carries information that is unavailable elsewhere: it
//! repeats the accessible name of the control it belongs to.

use gpui::prelude::*;
use gpui::{AnyView, App, Context, IntoElement, Render, SharedString, Window, div};

use crate::theme::{Radius, RadiusExt, Theme, size, space, text};

/// The floating label rendered next to a hovered control.
pub struct Tooltip {
    theme: Theme,
    text: SharedString,
}

impl Tooltip {
    pub fn new(theme: Theme, text: impl Into<SharedString>) -> Self {
        Self {
            theme,
            text: text.into(),
        }
    }
}

impl Render for Tooltip {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.theme.colors;

        div()
            .px(space::MD)
            .py(size::TOOLTIP_PADDING_Y)
            .radius(Radius::Md)
            .bg(colors.foreground)
            .text_color(colors.background)
            .text_size(text::XS)
            .whitespace_nowrap()
            .shadow(self.theme.shadow_md())
            .child(self.text.clone())
    }
}

/// Builds a tooltip view for [`gpui::InteractiveElement::tooltip`].
pub fn view(cx: &mut App, theme: Theme, text: impl Into<SharedString>) -> AnyView {
    cx.new(|_| Tooltip::new(theme, text)).into()
}
