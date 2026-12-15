//! A continuous value slider.
//!
//! GPUI 0.2.2 has no slider primitive, so this is a small focusable div that
//! paints its own track and thumb. Pressing anywhere on the control jumps to
//! that position and holding the button keeps the value following the pointer.
//! The keyboard contract is the Windows one: arrows change by one step, Page Up
//! and Page Down by a larger step, Home and End jump to the ends.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    App, Bounds, Div, FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    Pixels, Point, SharedString, Stateful, Window, canvas, div, relative,
};

use crate::theme::{Mode, Radius, RadiusExt, Theme, control, layout, size, space};

type ChangeHandler = Rc<dyn Fn(f32, &mut Window, &mut App)>;

/// Arrow-key step.
const STEP: f32 = 0.05;
/// Page Up / Page Down step.
const PAGE: f32 = 0.1;
/// Pointer movement below this fraction of the track is ignored, so a resting
/// mouse cannot rewrite the value on every frame.
const POINTER_DEADBAND: f32 = 0.002;

/// Painted bounds of the control. GPUI 0.2.2 does not hand out the bounds of
/// the hovered element, so a zero-drawing canvas records them during prepaint.
type PaintedBounds = Rc<RefCell<Option<Bounds<Pixels>>>>;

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
        let theme = *theme;

        let mut track = div()
            .flex()
            .h(size::SLIDER_TRACK)
            .w_full()
            .overflow_hidden()
            .radius(Radius::Full)
            .child(
                div()
                    .h_full()
                    .flex_none()
                    .w(relative(value))
                    .bg(colors.primary),
            )
            .child(div().h_full().flex_1().bg(colors.secondary));

        if theme.mode == Mode::HighContrast {
            track = track.border_1().border_color(colors.border);
        }

        let thumb_fill = match theme.mode {
            Mode::Light => colors.card,
            Mode::Dark => colors.foreground,
            Mode::HighContrast => colors.primary_foreground,
        };

        let thumb = div()
            .absolute()
            .top(space::XS)
            .left(relative(value))
            .ml(size::SLIDER_THUMB_OFFSET)
            .size(size::SLIDER_THUMB)
            .radius(Radius::Full)
            .border_1()
            .border_color(colors.primary)
            .bg(thumb_fill)
            .shadow(theme.shadow_xs());

        let painted: PaintedBounds = Rc::new(RefCell::new(None));
        let paint_bounds = painted.clone();
        let probe = canvas(
            move |bounds, _, _| *paint_bounds.borrow_mut() = Some(bounds),
            |_, _, _, _| {},
        )
        .absolute()
        .top(space::ZERO)
        .left(space::ZERO)
        .w_full()
        .h_full();

        let mut element = div()
            .id(self.id)
            .relative()
            .flex()
            .items_center()
            .h(control::MIN_HIT)
            .w_full()
            .min_w(layout::SLIDER_MIN_WIDTH)
            .cursor_pointer()
            .child(track)
            .child(thumb)
            .child(probe);

        if let Some(focus) = self.focus.clone() {
            element = element.track_focus(&focus);
        }

        if let Some(handler) = handler {
            let press_bounds = painted.clone();
            let press_handler = handler.clone();
            let press_focus = self.focus;
            element = element.on_mouse_down(
                MouseButton::Left,
                move |event: &MouseDownEvent, window, cx| {
                    if let Some(focus) = press_focus.as_ref() {
                        window.focus(focus);
                    }
                    if let Some(next) = pointer_value(&press_bounds, event.position, value) {
                        (press_handler)(next, window, cx);
                    }
                },
            );

            let drag_bounds = painted;
            let drag_handler = handler.clone();
            element = element.on_mouse_move(move |event: &MouseMoveEvent, window, cx| {
                if event.dragging()
                    && let Some(next) = pointer_value(&drag_bounds, event.position, value)
                {
                    (drag_handler)(next, window, cx);
                }
            });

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
                    "pageup" => value + PAGE,
                    "pagedown" => value - PAGE,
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

/// Maps a pointer position to a slider value. Returns `None` until the control
/// has been painted or when the pointer did not move the value meaningfully.
fn pointer_value(bounds: &PaintedBounds, position: Point<Pixels>, current: f32) -> Option<f32> {
    let bounds = (*bounds.borrow())?;
    if bounds.size.width <= space::ZERO {
        return None;
    }

    let value = ((position.x - bounds.origin.x) / bounds.size.width).clamp(0.0, 1.0);
    ((value - current).abs() >= POINTER_DEADBAND).then_some(value)
}

/// Shorthand for [`Slider::new`].
pub fn slider(id: impl Into<SharedString>, value: f32) -> Slider {
    Slider::new(id, value)
}
