//! Sidebar navigation items.
//!
//! Selection is carried by the accent surface plus a system-accent bar at the
//! leading edge. The bar is drawn in both states as a transparent spacer so the
//! label never shifts.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{App, Div, FocusHandle, FontWeight, KeyDownEvent, SharedString, Stateful, Window, div};

use crate::theme::{Radius, RadiusExt, TRANSPARENT, Theme, control, size, space, text};
use crate::ui::is_activation;

type PressHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// Builder for one navigation row.
pub struct NavItem {
    id: SharedString,
    label: SharedString,
    selected: bool,
    focus: Option<FocusHandle>,
    on_press: Option<PressHandler>,
}

impl NavItem {
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            selected: false,
            focus: None,
            on_press: None,
        }
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn focus(mut self, focus: FocusHandle) -> Self {
        self.focus = Some(focus);
        self
    }

    pub fn on_press(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_press = Some(Rc::new(handler));
        self
    }

    pub fn render(self, theme: &Theme) -> Stateful<Div> {
        let colors = theme.colors;
        let selected = self.selected;
        let theme = *theme;

        let bar = div()
            .flex_none()
            .w(size::NAV_BAR_WIDTH)
            .h(size::NAV_BAR_HEIGHT)
            .radius(Radius::Full)
            .bg(if selected {
                colors.system_accent
            } else {
                TRANSPARENT
            });

        let mut element = div()
            .id(self.id)
            .flex()
            .items_center()
            .h(control::MD)
            .gap(space::MD)
            .radius(Radius::Md)
            .border_1()
            .border_color(TRANSPARENT)
            .text_size(text::BASE)
            .font_weight(FontWeight::MEDIUM)
            .cursor_pointer()
            .child(bar)
            .child(self.label);

        element = if selected {
            element
                .bg(colors.accent)
                .text_color(colors.accent_foreground)
        } else {
            element.bg(TRANSPARENT).text_color(colors.muted_foreground)
        };

        element = element
            .hover(move |style| {
                // Hovering a selected row must not erase the selection.
                style.bg(colors.accent).text_color(colors.accent_foreground)
            })
            .focus(move |style| style.shadow(theme.focus_ring()).border_color(colors.ring));

        if let Some(focus) = self.focus {
            element = element.track_focus(&focus);
        }

        if let Some(handler) = self.on_press {
            let click = handler.clone();
            element = element.on_click(move |_, window, cx| (click)(window, cx));

            let key = handler;
            element = element.on_key_down(move |event: &KeyDownEvent, window, cx| {
                if is_activation(event) {
                    (key)(window, cx);
                    cx.stop_propagation();
                }
            });
        }

        element
    }
}

/// Shorthand for a navigation row.
pub fn nav_item(id: impl Into<SharedString>, label: impl Into<SharedString>) -> NavItem {
    NavItem::new(id, label)
}
