//! Live render-endpoint list for Phase 1 device management.

use gpui::prelude::*;
use gpui::{Context, Div, Entity, Rgba, SharedString, div, px};
use wsm_core::{AudioDevice, DeviceDirection, DeviceKind, DeviceState};

use crate::controller::{DeviceController, PlatformStatus};
use crate::theme;
use crate::views::root::RootView;

pub fn panel(
    controller: &Entity<DeviceController>,
    state: &DeviceController,
    cx: &Context<RootView>,
) -> Div {
    let render = state.devices_for(DeviceDirection::Render);
    let capture = state.devices_for(DeviceDirection::Capture);

    let mut content = div()
        .flex()
        .flex_col()
        .gap_5()
        .child(toolbar(controller, state, cx));

    if let Some(error) = state.last_error() {
        content = content.child(error_banner(controller, error, cx));
    }

    if state.is_loading() && state.devices().is_empty() {
        content = content.child(message_card(
            "Scanning audio endpoints",
            "Enumerating Windows render and capture devices. This is the live list, not a placeholder.",
            theme::accent(),
        ));
    } else if render.is_empty() && capture.is_empty() {
        content = content.child(message_card(
            "No audio endpoints found",
            "Windows did not report any render or capture endpoints. Connect a device and refresh.",
            theme::warning(),
        ));
    } else {
        if !render.is_empty() {
            content = content.child(device_group(
                "Output devices",
                "Render endpoints that can receive routed audio.",
                &render,
                controller,
                cx,
            ));
        }
        if !capture.is_empty() {
            content = content.child(device_group(
                "Input devices",
                "Capture endpoints reported by Windows.",
                &capture,
                controller,
                cx,
            ));
        }
    }

    content
}

fn toolbar(
    controller: &Entity<DeviceController>,
    state: &DeviceController,
    cx: &Context<RootView>,
) -> Div {
    let (status_label, status_color) = match state.status() {
        PlatformStatus::Starting => ("Platform starting", theme::warning()),
        PlatformStatus::Connected => ("Platform connected", theme::success()),
        PlatformStatus::Error(_) => ("Platform error", theme::danger()),
    };

    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_4()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .text_xs()
                .text_color(theme::text_muted())
                .child(div().size(px(7.0)).rounded_full().bg(status_color))
                .child(status_label)
                .child(div().child("·"))
                .child(SharedString::from(format!(
                    "{} endpoint{}",
                    state.devices().len(),
                    if state.devices().len() == 1 { "" } else { "s" }
                ))),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(button(
                    "sound-settings",
                    "Sound settings",
                    false,
                    controller,
                    cx,
                    |controller, cx| controller.open_sound_settings(cx),
                ))
                .child(button(
                    "refresh-devices",
                    if state.is_loading() {
                        "Refreshing…"
                    } else {
                        "Refresh"
                    },
                    state.is_loading(),
                    controller,
                    cx,
                    |controller, cx| controller.refresh(cx),
                )),
        )
}

fn error_banner(controller: &Entity<DeviceController>, error: &str, cx: &Context<RootView>) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_4()
        .rounded_lg()
        .border_1()
        .border_color(theme::danger())
        .bg(theme::surface())
        .p_4()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_sm()
                        .text_color(theme::danger())
                        .child("Platform error"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .child(SharedString::from(error.to_owned())),
                ),
        )
        .child(button(
            "retry-platform",
            "Retry",
            false,
            controller,
            cx,
            |controller, cx| controller.restart(cx),
        ))
}

fn device_group(
    title: &'static str,
    description: &'static str,
    devices: &[&AudioDevice],
    controller: &Entity<DeviceController>,
    cx: &Context<RootView>,
) -> Div {
    let mut rows = Vec::with_capacity(devices.len());
    for device in devices {
        rows.push(device_row(device, controller, cx).into_any_element());
    }

    div()
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(div().text_xs().text_color(theme::accent()).child(title))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .child(description),
                ),
        )
        .children(rows)
}

fn device_row(
    device: &AudioDevice,
    controller: &Entity<DeviceController>,
    cx: &Context<RootView>,
) -> Div {
    let available = device.is_available();
    let default = device.is_default;

    let mut badges = Vec::new();
    if default {
        badges.push(badge("DEFAULT", theme::accent(), theme::accent_muted()));
    }
    if device.state != DeviceState::Active {
        badges.push(badge(
            state_label(device.state),
            theme::warning(),
            theme::surface_hover(),
        ));
    }
    if device.muted.is_muted() {
        badges.push(badge("MUTED", theme::danger(), theme::surface_hover()));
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
        active_controls(device, controller, cx)
    } else {
        div()
            .text_xs()
            .text_color(theme::text_muted())
            .child("Reconnect or enable this endpoint in Windows to control it.")
    };

    div()
        .flex()
        .flex_col()
        .gap_3()
        .rounded_lg()
        .border_1()
        .border_color(if default {
            theme::accent()
        } else {
            theme::border()
        })
        .bg(theme::surface())
        .p_4()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_sm()
                                .child(SharedString::from(device.name.clone())),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme::text_muted())
                                .child(SharedString::from(meta)),
                        ),
                )
                .children(badges),
        )
        .child(controls)
}

fn active_controls(
    device: &AudioDevice,
    controller: &Entity<DeviceController>,
    cx: &Context<RootView>,
) -> Div {
    let id = device.id;
    let muted = device.muted.is_muted();
    let percent = (device.volume.value() * 100.0).round() as i32;

    let mut controls = div()
        .flex()
        .items_center()
        .gap_2()
        .child(button(
            format!("toggle-mute-{id}"),
            if muted { "Unmute" } else { "Mute" },
            false,
            controller,
            cx,
            move |controller, cx| controller.toggle_mute(id, cx),
        ))
        .child(step_button(
            format!("volume-down-{id}"),
            "−",
            device.volume.value() <= 0.0,
            controller,
            cx,
            move |controller, cx| controller.step_volume(id, -1.0, cx),
        ))
        .child(
            div()
                .w(px(48.0))
                .text_right()
                .text_xs()
                .text_color(if muted {
                    theme::text_muted()
                } else {
                    theme::text()
                })
                .child(SharedString::from(format!("{percent}%"))),
        )
        .child(step_button(
            format!("volume-up-{id}"),
            "+",
            device.volume.value() >= 1.0,
            controller,
            cx,
            move |controller, cx| controller.step_volume(id, 1.0, cx),
        ));

    if device.direction == DeviceDirection::Render && !device.is_default {
        controls = controls.child(button(
            format!("set-default-{id}"),
            "Set default",
            false,
            controller,
            cx,
            move |controller, cx| controller.set_default(id, cx),
        ));
    }

    controls
}

fn step_button(
    id: impl Into<SharedString>,
    label: &'static str,
    disabled: bool,
    controller: &Entity<DeviceController>,
    cx: &Context<RootView>,
    action: impl Fn(&mut DeviceController, &mut Context<DeviceController>) + 'static,
) -> impl IntoElement {
    let entity = controller.clone();
    let base = div()
        .id(id.into())
        .flex()
        .items_center()
        .justify_center()
        .size(px(28.0))
        .rounded_md()
        .border_1()
        .border_color(theme::border())
        .text_sm();

    if disabled {
        base.text_color(theme::text_muted()).child(label)
    } else {
        base.cursor_pointer()
            .text_color(theme::text())
            .hover(|style| style.bg(theme::surface_hover()))
            .on_click(cx.listener(move |_root, _, _, cx| {
                entity.update(cx, |controller, cx| action(controller, cx));
            }))
            .child(label)
    }
}

fn button(
    id: impl Into<SharedString>,
    label: &'static str,
    disabled: bool,
    controller: &Entity<DeviceController>,
    cx: &Context<RootView>,
    action: impl Fn(&mut DeviceController, &mut Context<DeviceController>) + 'static,
) -> impl IntoElement {
    let entity = controller.clone();
    let base = div()
        .id(id.into())
        .px_3()
        .py_1()
        .rounded_md()
        .border_1()
        .border_color(theme::border())
        .text_xs();

    if disabled {
        base.text_color(theme::text_muted()).child(label)
    } else {
        base.cursor_pointer()
            .text_color(theme::text())
            .hover(|style| style.bg(theme::surface_hover()))
            .on_click(cx.listener(move |_root, _, _, cx| {
                entity.update(cx, |controller, cx| action(controller, cx));
            }))
            .child(label)
    }
}

fn badge(label: &'static str, color: Rgba, background: Rgba) -> Div {
    div()
        .px_2()
        .py_1()
        .rounded_full()
        .bg(background)
        .text_color(color)
        .text_xs()
        .child(label)
}

fn message_card(title: &'static str, body: &'static str, color: Rgba) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .rounded_lg()
        .border_1()
        .border_color(theme::border())
        .bg(theme::surface())
        .p_5()
        .child(div().text_sm().text_color(color).child(title))
        .child(div().text_xs().text_color(theme::text_muted()).child(body))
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
        DeviceState::Active => "ACTIVE",
        DeviceState::Disabled => "DISABLED",
        DeviceState::Unplugged => "UNPLUGGED",
        DeviceState::NotPresent => "NOT PRESENT",
        DeviceState::Unknown => "UNKNOWN",
    }
}
