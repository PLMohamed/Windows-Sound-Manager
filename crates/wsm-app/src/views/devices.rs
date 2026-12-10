//! Live render-endpoint list for Phase 1 device management.

use gpui::prelude::*;
use gpui::{App, Div, Entity, SharedString, div, px};
use wsm_core::{AudioDevice, DeviceDirection, DeviceKind, DeviceState};

use crate::controller::{DeviceController, PlatformStatus};
use crate::theme::{Theme, space, text};
use crate::ui::{self, ButtonVariant, FocusBank, MessageKind, StatusTone};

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
        .gap(space::XXL)
        .child(toolbar(controller, state, theme, focus, cx));

    if let Some(error) = state.last_error() {
        content = content.child(error_banner(controller, error, theme, focus, cx));
    }

    if state.is_loading() && state.devices().is_empty() {
        content = content.child(ui::message(
            &theme,
            MessageKind::Loading,
            "Scanning audio endpoints",
            "Enumerating Windows render and capture devices. This is the live list, not a placeholder.",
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
    let (tone, status_label) = match state.status() {
        PlatformStatus::Starting => (StatusTone::Loading, "Platform starting"),
        PlatformStatus::Connected => (StatusTone::Success, "Platform connected"),
        PlatformStatus::Error(_) => (StatusTone::Danger, "Platform error"),
    };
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
                .flex()
                .items_center()
                .gap(space::MD)
                .child(ui::status(&theme, tone, "devices-platform", status_label))
                .child(div().text_color(colors.border_strong).child("·"))
                .child(
                    div()
                        .text_size(text::XS)
                        .text_color(colors.text_muted)
                        .child(SharedString::from(format!(
                            "{count} endpoint{}",
                            if count == 1 { "" } else { "s" }
                        ))),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(space::MD)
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
    let retry = ui::button("retry-platform", "Retry", ButtonVariant::Danger)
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
        .gap(space::LG)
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
        badges.push(ui::badge(&theme, "DEFAULT", StatusTone::Accent).into_any_element());
    }
    if device.state != DeviceState::Active {
        badges.push(
            ui::badge(&theme, state_label(device.state), StatusTone::Warning).into_any_element(),
        );
    }
    if device.muted.is_muted() {
        badges.push(ui::badge(&theme, "MUTED", StatusTone::Danger).into_any_element());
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
            .text_color(colors.text_muted)
            .child("Reconnect or enable this endpoint in Windows to control it.")
    };

    ui::card(&theme)
        .gap(space::LG)
        .border_color(if default {
            colors.accent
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
                        .gap(space::XXS)
                        .child(
                            div()
                                .text_size(text::LG)
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .child(SharedString::from(device.name.clone())),
                        )
                        .child(
                            div()
                                .text_size(text::XS)
                                .text_color(colors.text_muted)
                                .child(SharedString::from(meta)),
                        ),
                )
                .children(badges),
        )
        .child(controls)
}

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
    let percent = (device.volume.value() * 100.0).round() as i32;
    let at_min = device.volume.value() <= 0.0;
    let at_max = device.volume.value() >= 1.0;

    let mute = ui::button(
        format!("toggle-mute-{id}"),
        if muted { "Unmute" } else { "Mute" },
        ButtonVariant::Ghost,
    )
    .size(ui::ButtonSize::Xs)
    .focus(focus.handle(format!("toggle-mute-{id}"), cx))
    .on_press({
        let controller = controller.clone();
        move |_, cx| controller.update(cx, |controller, cx| controller.toggle_mute(id, cx))
    });

    let down = ui::icon_button(format!("volume-down-{id}"), "−")
        .size(ui::ButtonSize::Xs)
        .disabled(at_min)
        .tooltip("Decrease volume")
        .focus(focus.handle(format!("volume-down-{id}"), cx))
        .on_press({
            let controller = controller.clone();
            move |_, cx| {
                controller.update(cx, |controller, cx| controller.step_volume(id, -1.0, cx))
            }
        });

    let up = ui::icon_button(format!("volume-up-{id}"), "+")
        .size(ui::ButtonSize::Xs)
        .disabled(at_max)
        .tooltip("Increase volume")
        .focus(focus.handle(format!("volume-up-{id}"), cx))
        .on_press({
            let controller = controller.clone();
            move |_, cx| controller.update(cx, |controller, cx| controller.step_volume(id, 1.0, cx))
        });

    let mut controls = div()
        .flex()
        .items_center()
        .gap(space::MD)
        .child(mute.render(&theme))
        .child(down.render(&theme))
        .child(
            div()
                .w(px(48.0))
                .text_right()
                .text_size(text::XS)
                .text_color(if muted {
                    colors.text_muted
                } else {
                    colors.text
                })
                .child(SharedString::from(format!("{percent}%"))),
        )
        .child(up.render(&theme));

    if device.direction == DeviceDirection::Render && !device.is_default {
        controls = controls.child(
            ui::button(
                format!("set-default-{id}"),
                "Set default",
                ButtonVariant::Secondary,
            )
            .size(ui::ButtonSize::Xs)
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
