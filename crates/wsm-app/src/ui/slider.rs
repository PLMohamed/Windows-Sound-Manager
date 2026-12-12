//! A continuous value slider.
//!
//! GPUI 0.2.2 has no slider primitive, so this is a small focusable div split
//! into hit segments. The keyboard contract is the Windows one: arrows change
//! by one step, Page Up and Page Down by a larger step, Home and End jump to
//! the ends. Clicking a segment jumps to that position.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{App, Div, FocusHandle, KeyDownEvent, SharedString, Stateful, Window, div};

use crate::theme::{Radius, RadiusExt, Theme, control, layout, size};

type ChangeHandler = Rc<dyn Fn(f32, &mut Window, &mut App)>;

/// Arrow-key step.
const STEP: f32 = 0.05;
/// Mouse hit segments. Twenty segments make a click worth 5%.
const SEGMENTS: usize = 20;

/// Builder for a horizontal slider.
pub struct Slider {
    id: SharedString,
    value: f32,
    focus: Option<FocusHandle>,
    on_change: Option<ChangeHandler>,
}

impl Slider {
    /// `value` is clamped to `0.0..=1.0`.
    pub fn new(id: impl Into<SharedString>, value: f32) -> Self {
        Self {
            id: id.into(),
            value: value.clamp(0.0, 1.0),
            focus: None,
            on_change: None,
        }
    }

    /// Registers the keyboard focus handle. A slider without one is mouse-only,
    /// so real sliders always pass one.
    pub fn focus(mut self, focus: FocusHandle) -> Self {
        self.focus = Some(focus);
        self
    }

    pub fn on_change(mut self, handler: impl Fn(f32, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }

    pub fn render(self, theme: &Theme) -> Stateful<Div> {
        let colors = theme.colors;
        let value = self.value;
        let handler = self.on_change;
        let id = self.id.clone();
        let segment_focus = self.focus.clone();

        let mut segments: Vec<Stateful<Div>> = Vec::with_capacity(SEGMENTS);
        for index in 0..SEGMENTS {
            let center = (index as f32 + 0.5) / SEGMENTS as f32;
            let mut segment = div()
                .id(SharedString::from(format!("{id}-segment-{index}")))
                .flex_1()
                .h_full()
                .cursor_pointer()
                .bg(if center <= value {
                    colors.accent
                } else {
                    colors.surface_active
                });

            if let Some(handler) = handler.clone() {
                let next = (index + 1) as f32 / SEGMENTS as f32;
                let focus = segment_focus.clone();
                segment = segment.on_click(move |_, window, cx| {
                    if let Some(focus) = focus.as_ref() {
                        window.focus(focus);
                    }
                    (handler)(next, window, cx);
                });
            }

            segments.push(segment);
        }

        let mut element = div()
            .id(self.id)
            .flex()
            .items_center()
            .h(control::MIN_HIT)
            .w_full()
            .min_w(layout::SLIDER_MIN_WIDTH)
            .cursor_pointer()
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(size::SLIDER_TRACK)
                    .w_full()
                    .overflow_hidden()
                    .radius(Radius::Full)
                    .children(segments),
            );

        if let Some(focus) = self.focus {
            let click_focus = focus.clone();
            element = element
                .track_focus(&focus)
                .on_click(move |_, window, _| window.focus(&click_focus));
        }

        if let Some(handler) = handler {
            element = element.on_key_down(move |event: &KeyDownEvent, window, cx| {
                let keystroke = &event.keystroke;
                if keystroke.modifiers.control
                    || keystroke.modifiers.alt
                    || keystroke.modifiers.platform
                    || keystroke.modifiers.function
                {
                    return;
                }

                let next = match keystroke.key.as_str() {
                    "left" | "down" => value - STEP,
                    "right" | "up" => value + STEP,
                    "pageup" => value + 0.1,
                    "pagedown" => value - 0.1,
                    "home" => 0.0,
                    "end" => 1.0,
                    _ => return,
                };

                (handler)(next.clamp(0.0, 1.0), window, cx);
                cx.stop_propagation();
            });
        }

        element
    }
}

/// Shorthand for [`Slider::new`].
pub fn slider(id: impl Into<SharedString>, value: f32) -> Slider {
    Slider::new(id, value)
}
