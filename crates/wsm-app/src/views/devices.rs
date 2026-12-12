//! Live render-endpoint list for device management.

use gpui::prelude::*;
use gpui::{App, Div, Entity, KeyDownEvent, SharedString, div};
use wsm_core::{AudioDevice, DeviceDirection, DeviceId, DeviceKind, DeviceState};

use crate::controller::DeviceController;
use crate::theme::{Radius, RadiusExt, Theme, control, layout, space, text};
use crate::ui::{self, ButtonVariant, FocusBank, MessageKind};

pub fn panel(
    controller: &Entity<DeviceController>,
    state: &DeviceController,
    theme: Theme,
    focus: &mut FocusBank,
    cx: &App,
) -> Div {
    let render = state.devices_for(DeviceDirection::Render);
    let capture = state.devices_for(DeviceDirection::Capture);

    let mut content = div()
        .flex()
        .flex_col()
        .gap(space::XL)
        .child(toolbar(controller, state, theme, focus, cx));

    if let Some(error) = state.last_error() {
        content = content.child(error_banner(controller, error, theme, focus, cx));
    }

    if state.is_loading() && state.devices().is_empty() {
        content = content.child(ui::message(
            &theme,
            MessageKind::Loading,
            "Scanning audio endpoints",
            "Enumerating Windows render and capture devices.",
        ));
    } else if render.is_empty() && capture.is_empty() {
        content = content.child(ui::message(
            &theme,
            MessageKind::Empty,
            "No audio endpoints found",
            "Windows did not report any render or capture endpoints. Connect a device and refresh.",
        ));
    } else {
        if !render.is_empty() {
            content = content.child(device_group(
                theme,
                "Output devices",
                "Render endpoints that can receive routed audio.",
                &render,
                controller,
                focus,
                cx,
            ));
        }
        if !capture.is_empty() {
            content = content.child(device_group(
                theme,
                "Input devices",
                "Capture endpoints reported by Windows.",
                &capture,
                controller,
                focus,
                cx,
            ));
        }
    }

    content
}

fn toolbar(
    controller: &Entity<DeviceController>,
    state: &DeviceController,
    theme: Theme,
    focus: &mut FocusBank,
    cx: &App,
) -> Div {
    let colors = theme.colors;
    let count = state.devices().len();

    let settings = ui::button("sound-settings", "Sound settings", ButtonVariant::Secondary)
        .size(ui::ButtonSize::Md)
        .focus(focus.handle("sound-settings", cx))
        .on_press({
            let controller = controller.clone();
            move |_, cx| controller.update(cx, |controller, cx| controller.open_sound_settings(cx))
        });

    let refresh = ui::button("refresh-devices", "Refresh", ButtonVariant::Secondary)
        .size(ui::ButtonSize::Md)
        .loading(state.is_loading())
        .focus(focus.handle("refresh-devices", cx))
        .on_press({
            let controller = controller.clone();
            move |_, cx| controller.update(cx, |controller, cx| controller.refresh(cx))
        });

    ui::toolbar()
        .child(
            div()
                .text_size(text::XS)
                .text_color(colors.muted_foreground)
                .child(SharedString::from(format!(
                    "{count} endpoint{}",
                    if count == 1 { "" } else { "s" }
                ))),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(space::SM)
                .child(settings.render(&theme))
                .child(refresh.render(&theme)),
        )
}

fn error_banner(
    controller: &Entity<DeviceController>,
    error: &str,
    theme: Theme,
    focus: &mut FocusBank,
    cx: &App,
) -> Div {
    // Retry is a normal recovery action, not a destructive one.
    let retry = ui::button("retry-platform", "Retry", ButtonVariant::Secondary)
        .size(ui::ButtonSize::Sm)
        .focus(focus.handle("retry-platform", cx))
        .on_press({
            let controller = controller.clone();
            move |_, cx| controller.update(cx, |controller, cx| controller.restart(cx))
        });

    ui::message(
        &theme,
        MessageKind::Error,
        "Platform error",
        error.to_owned(),
    )
    .child(div().flex().justify_end().child(retry.render(&theme)))
}

fn device_group(
    theme: Theme,
    title: &'static str,
    description: &'static str,
    devices: &[&AudioDevice],
    controller: &Entity<DeviceController>,
    focus: &mut FocusBank,
    cx: &App,
) -> Div {
    let mut rows = Vec::with_capacity(devices.len());
    for device in devices {
        rows.push(device_row(theme, device, controller, focus, cx).into_any_element());
    }

    div()
        .flex()
        .flex_col()
        .gap(space::MD)
        .child(
            ui::section_header(title)
                .description(description)
                .render(&theme),
        )
        .children(rows)
}

fn device_row(
    theme: Theme,
    device: &AudioDevice,
    controller: &Entity<DeviceController>,
    focus: &mut FocusBank,
    cx: &App,
) -> Div {
    let colors = theme.colors;
    let available = device.is_available();
    let default = device.is_default;

    let mut badges = Vec::new();
    if default {
        badges.push(ui::badge(&theme, "Default", ui::StatusTone::Accent).into_any_element());
    }
    if device.state != DeviceState::Active {
        badges.push(
            ui::badge(&theme, state_label(device.state), ui::StatusTone::Warning)
                .into_any_element(),
        );
    }
    if device.muted.is_muted() {
        badges.push(ui::badge(&theme, "Muted", ui::StatusTone::Danger).into_any_element());
    }

    let meta = if available {
        format!(
            "{} · {} Hz · {} ch",
            kind_label(device.kind),
            device.format.sample_rate(),
            device.format.channels()
        )
    } else {
        format!("{} · controls unavailable", kind_label(device.kind))
    };

    let controls = if available {
        active_controls(theme, device, controller, focus, cx)
    } else {
        div()
            .text_size(text::XS)
            .text_color(colors.muted_foreground)
            .child("Reconnect or enable this endpoint in Windows to control it.")
    };

    // The accent border repeats the DEFAULT badge, which is the primary
    // signal. The border never carries the meaning by itself.
    ui::card(&theme)
        .gap(space::XL)
        .border_color(if default {
            colors.primary
        } else {
            colors.border
        })
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(space::LG)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w(space::ZERO)
                        .gap(space::XS)
                        .child(
                            div()
                                .truncate()
                                .text_size(text::BASE)
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(SharedString::from(device.name.clone())),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(text::XS)
                                .text_color(colors.muted_foreground)
                                .child(SharedString::from(meta)),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .flex_none()
                        .gap(space::SM)
                        .children(badges),
                ),
        )
        .child(controls)
}

/// Mute, a continuous slider, and an editable percentage.
fn active_controls(
    theme: Theme,
    device: &AudioDevice,
    controller: &Entity<DeviceController>,
    focus: &mut FocusBank,
    cx: &App,
) -> Div {
    let colors = theme.colors;
    let id = device.id;
    let muted = device.muted.is_muted();
    let value = device.volume.value();
    let percent = (value * 100.0).round() as i32;

    let mute = ui::button(
        format!("toggle-mute-{id}"),
        if muted { "Unmute" } else { "Mute" },
        ButtonVariant::Ghost,
    )
    .size(ui::ButtonSize::Icon)
    .focus(focus.handle(format!("toggle-mute-{id}"), cx))
    .on_press({
        let controller = controller.clone();
        move |_, cx| controller.update(cx, |controller, cx| controller.toggle_mute(id, cx))
    });

    let slider = volume_slider(theme, device, controller, focus, cx);

    let value_handle = focus.handle(format!("volume-value-{id}"), cx);
    let editing = controller
        .read(cx)
        .volume_edit_text(id)
        .map(|text| SharedString::from(text.to_owned()));
    let display = editing
        .clone()
        .map(|text| SharedString::from(format!("{text}%")))
        .unwrap_or_else(|| SharedString::from(format!("{percent}%")));

    let editing_now = editing.is_some();
    let value_controller = controller.clone();
    let click_handle = value_handle.clone();
    let value_control = div()
        .id(SharedString::from(format!("volume-value-{id}")))
        .flex()
        .items_center()
        .justify_center()
        .h(control::MD)
        .w(layout::NUMERIC_WIDTH)
        .radius(Radius::Md)
        .border_1()
        .border_color(if editing_now {
            colors.ring
        } else {
            colors.input
        })
        .bg(colors.card)
        .text_size(text::BASE)
        .text_color(if muted {
            colors.muted_foreground
        } else {
            colors.foreground
        })
        .cursor_pointer()
        .track_focus(&value_handle)
        .hover(move |style| style.border_color(colors.ring))
        .focus(move |style| style.shadow(theme.focus_ring()))
        .on_click(move |_, window, cx| {
            window.focus(&click_handle);
            value_controller.update(cx, |controller, cx| controller.begin_volume_edit(id, cx));
        })
        .on_key_down(volume_key_handler(id, controller.clone()))
        .child(display);

    let mut controls = div()
        .flex()
        .items_center()
        .gap(space::SM)
        .child(mute.render(&theme))
        .child(slider)
        .child(value_control);

    if device.direction == DeviceDirection::Render && !device.is_default {
        controls = controls.child(
            ui::button(
                format!("set-default-{id}"),
                "Set default",
                ButtonVariant::Secondary,
            )
            .size(ui::ButtonSize::Sm)
            .tooltip("Set as the system default output device")
            .focus(focus.handle(format!("set-default-{id}"), cx))
            .on_press({
                let controller = controller.clone();
                move |_, cx| controller.update(cx, |controller, cx| controller.set_default(id, cx))
            })
            .render(&theme),
        );
    }

    controls
}

fn volume_slider(
    theme: Theme,
    device: &AudioDevice,
    controller: &Entity<DeviceController>,
    focus: &mut FocusBank,
    cx: &App,
) -> Div {
    let id = device.id;
    let controller = controller.clone();
    let slider = ui::slider(format!("volume-slider-{id}"), device.volume.value())
        .focus(focus.handle(format!("volume-slider-{id}"), cx))
        .on_change(move |value, _, cx| {
            controller.update(cx, |controller, cx| controller.set_volume(id, value, cx))
        })
        .render(&theme);

    div().flex_1().min_w(layout::SLIDER_MIN_WIDTH).child(slider)
}

fn volume_key_handler(
    id: DeviceId,
    controller: Entity<DeviceController>,
) -> impl Fn(&KeyDownEvent, &mut gpui::Window, &mut App) + 'static {
    move |event, _window, cx| {
        let key = event.keystroke.key.as_str();
        let editing = controller.read(cx).volume_edit_text(id).is_some();

        if !editing {
            match key {
                "enter" | "space" | " " => {
                    controller.update(cx, |controller, cx| controller.begin_volume_edit(id, cx));
                    cx.stop_propagation();
                    return;
                }
                _ => {}
            }
        }

        if let Some(digit) = key.chars().next().filter(|_| key.len() == 1)
            && digit.is_ascii_digit()
        {
            controller.update(cx, |controller, cx| {
                if controller.volume_edit_text(id).is_some() {
                    controller.push_volume_digit(id, digit, cx);
                } else {
                    controller.start_volume_edit_with_digit(id, digit, cx);
                }
            });
            cx.stop_propagation();
            return;
        }

        match key {
            "backspace" => {
                controller.update(cx, |controller, cx| controller.backspace_volume(id, cx));
                cx.stop_propagation();
            }
            "enter" => {
                controller.update(cx, |controller, cx| controller.commit_volume_edit(id, cx));
                cx.stop_propagation();
            }
            "escape" => {
                controller.update(cx, |controller, cx| controller.cancel_volume_edit(cx));
                cx.stop_propagation();
            }
            // Commit before the focus moves on, then let the window-level Tab
            // handler continue and advance focus normally.
            "tab" => {
                controller.update(cx, |controller, cx| controller.commit_volume_edit(id, cx));
            }
            _ => {}
        }
    }
}

fn kind_label(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::Speakers => "Speakers",
        DeviceKind::Headphones => "Headphones",
        DeviceKind::Headset => "Headset",
        DeviceKind::Bluetooth => "Bluetooth",
        DeviceKind::Hdmi => "HDMI",
        DeviceKind::Usb => "USB",
        DeviceKind::Virtual => "Virtual",
        DeviceKind::Other => "Audio endpoint",
    }
}

fn state_label(state: DeviceState) -> &'static str {
    match state {
        DeviceState::Active => "Active",
        DeviceState::Disabled => "Disabled",
        DeviceState::Unplugged => "Unplugged",
        DeviceState::NotPresent => "Not present",
        DeviceState::Unknown => "Unknown",
    }
}
