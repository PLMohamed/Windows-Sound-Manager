//! Routing: send applications to one or more output devices and follow each
//! route's engine-confirmed lifecycle.
//!
//! Route creation is available both from the destination chips on each
//! application and from the route list, so it works with mouse or keyboard
//! alone. The UI never shows a route as active before the engine confirms it.

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Div, Entity, Pixels, Point, Render, SharedString, Stateful, Window,
    div, img,
};

use crate::controller::DeviceController;
use crate::theme::{Radius, RadiusExt, Theme, control, layout, size, space, text};
use crate::ui::{self, ButtonVariant, FocusBank, MessageKind, StatusTone};
use wsm_core::{
    ApplicationId, AudioApplication, AudioDevice, DeviceDirection, DeviceKind, DeviceState, Route,
    RouteLifecycle,
};

/// Drag payload created from an application header and dropped on an output
/// device card. The menu-based destination buttons remain the keyboard path.
#[derive(Clone)]
struct RouteDrag {
    application: ApplicationId,
    label: SharedString,
}

struct RouteDragPreview {
    label: SharedString,
    position: Point<Pixels>,
    theme: Theme,
}

impl Render for RouteDragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<'_, Self>) -> impl IntoElement {
        let colors = self.theme.colors;
        div().pl(self.position.x).pt(self.position.y).child(
            div()
                .flex()
                .items_center()
                .h(control::MD)
                .px(space::MD)
                .radius(Radius::Md)
                .border_1()
                .border_color(colors.border)
                .bg(colors.card)
                .text_color(colors.foreground)
                .shadow(self.theme.shadow_md())
                .text_size(text::XS)
                .child(self.label.clone()),
        )
    }
}

pub fn panel(
    controller: &Entity<DeviceController>,
    state: &DeviceController,
    theme: Theme,
    focus: &mut FocusBank,
    cx: &App,
) -> Div {
    let render_devices = state.devices_for(DeviceDirection::Render);
    let available_outputs: Vec<&AudioDevice> = render_devices
        .iter()
        .copied()
        .filter(|device| device.is_available())
        .collect();
    let applications = state.applications();
    let graph = state.routing_graph();

    let mut content = div()
        .flex()
        .flex_col()
        .min_w(space::ZERO)
        .gap(space::XL)
        .child(toolbar(controller, state, theme, focus, cx));

    if let Some(warning) = state.routing_store_warning() {
        content = content.child(ui::message(
            &theme,
            MessageKind::Error,
            "Saved routes were not loaded",
            warning.to_owned(),
        ));
    }
    if let Some(warning) = state.handoff_warning() {
        content = content.child(ui::message(
            &theme,
            MessageKind::Error,
            "Original audio was not muted",
            warning.to_owned(),
        ));
    }
    if let Some(error) = state.routing_error() {
        content = content.child(ui::message(
            &theme,
            MessageKind::Error,
            "Route not changed",
            error.to_owned(),
        ));
    }

    if state.is_loading() && render_devices.is_empty() {
        content = content.child(ui::message(
            &theme,
            MessageKind::Loading,
            "Scanning audio endpoints",
            "Waiting for Windows to report available output devices.",
        ));
        return content;
    }

    if render_devices.is_empty() {
        content = content.child(ui::message(
            &theme,
            MessageKind::Empty,
            "No output devices found",
            "Connect a speaker or headphones and refresh before creating routes.",
        ));
    } else {
        content = content.child(output_devices(theme, &render_devices, graph, controller));
    }

    if state.is_loading_sessions() && applications.is_empty() {
        content = content.child(ui::message(
            &theme,
            MessageKind::Loading,
            "Scanning applications",
            "Waiting for Windows to report applications that are producing audio.",
        ));
        return content;
    }

    if applications.is_empty() {
        let refresh = ui::button(
            "refresh-routing-sessions-empty",
            "Refresh",
            ButtonVariant::Outline,
        )
        .size(ui::ButtonSize::Sm)
        .focus(focus.handle("refresh-routing-sessions-empty", cx))
        .on_press({
            let controller = controller.clone();
            move |_, cx| {
                controller.update(cx, |controller, cx| {
                    controller.refresh(cx);
                    controller.refresh_sessions(cx);
                });
            }
        });

        content = content.child(
            ui::message(
                &theme,
                MessageKind::Empty,
                "No applications are producing audio",
                "Start playback in an application and it will appear here so you can route it.",
            )
            .child(div().flex().justify_end().child(refresh.render(&theme))),
        );
        return content;
    }

    let mut sources = div()
        .flex()
        .flex_col()
        .min_w(space::ZERO)
        .gap(space::MD)
        .child(
            ui::section_header("Applications")
                .description(
                    "Choose one or more outputs for each application, or drag an application \
                     header onto an output card. While routed, the original Windows session is \
                     muted so you only hear the routed copy once. If an app becomes silent, turn \
                     on Keep original output for that route.",
                )
                .render(&theme),
        );
    for application in applications {
        sources = sources.child(source_card(
            theme,
            state,
            controller,
            focus,
            cx,
            application,
            &available_outputs,
        ));
    }
    content.child(sources)
}

fn toolbar(
    controller: &Entity<DeviceController>,
    state: &DeviceController,
    theme: Theme,
    focus: &mut FocusBank,
    cx: &App,
) -> Div {
    let colors = theme.colors;
    let graph = state.routing_graph();
    let total = graph.len();
    let active = graph
        .routes()
        .iter()
        .filter(|route| {
            graph
                .lifecycle(route.id)
                .is_some_and(RouteLifecycle::is_active)
        })
        .count();

    let refresh = ui::button("refresh-routing", "Refresh", ButtonVariant::Outline)
        .size(ui::ButtonSize::Md)
        .loading(state.is_loading() || state.is_loading_sessions())
        .focus(focus.handle("refresh-routing", cx))
        .on_press({
            let controller = controller.clone();
            move |window, cx| {
                controller.update(cx, |controller, cx| {
                    controller.refresh(cx);
                    controller.refresh_sessions(cx);
                });
                window.focus_next();
            }
        });

    ui::toolbar()
        .child(
            div()
                .min_w(space::ZERO)
                .text_size(text::XS)
                .text_color(colors.muted_foreground)
                .child(SharedString::from(format!(
                    "{total} route{} · {active} active",
                    if total == 1 { "" } else { "s" }
                ))),
        )
        .child(refresh.render(&theme))
}

fn output_devices(
    theme: Theme,
    devices: &[&AudioDevice],
    graph: &wsm_core::RoutingGraph,
    controller: &Entity<DeviceController>,
) -> Div {
    let mut cards = Vec::with_capacity(devices.len());
    for device in devices {
        cards.push(output_device_card(theme, device, graph, controller).into_any_element());
    }

    div()
        .flex()
        .flex_col()
        .min_w(space::ZERO)
        .gap(space::MD)
        .child(
            ui::section_header("Output devices")
                .description("Render endpoints that applications can be routed to.")
                .render(&theme),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .min_w(space::ZERO)
                .gap(space::MD)
                .children(cards),
        )
}

fn output_device_card(
    theme: Theme,
    device: &AudioDevice,
    graph: &wsm_core::RoutingGraph,
    controller: &Entity<DeviceController>,
) -> Stateful<Div> {
    let colors = theme.colors;
    let mut badges = Vec::new();
    if device.is_default {
        badges.push(ui::badge(&theme, "Default", StatusTone::Accent).into_any_element());
    }
    if !device.is_available() {
        badges.push(
            ui::badge(&theme, state_label(device.state), StatusTone::Warning).into_any_element(),
        );
    }
    if device.muted.is_muted() {
        badges.push(ui::badge(&theme, "Muted", StatusTone::Danger).into_any_element());
    }

    let routed = graph.routes_for_output(device.id).count();
    let summary = if !device.is_available() {
        "Unavailable — reconnect it in Windows to restore routes that use it.".to_owned()
    } else if routed == 0 {
        "No applications are routed to this device yet.".to_owned()
    } else {
        format!(
            "{routed} application{} routed here.",
            if routed == 1 { "" } else { "s" }
        )
    };

    ui::card()
        .header(
            device.name.clone(),
            Some(format!(
                "{} · {} Hz",
                kind_label(device.kind),
                device.format.sample_rate()
            )),
        )
        .header_trailing(div().flex().items_center().gap(space::XS).children(badges))
        .content(
            div()
                .text_size(text::XS)
                .text_color(if device.is_available() {
                    colors.muted_foreground
                } else {
                    colors.warning
                })
                .child(SharedString::from(summary)),
        )
        .render(&theme)
        .id(("route-device", device.id.get()))
        .flex_1()
        .min_w(layout::SEARCH_WIDTH)
        .max_w_full()
        .hover(move |style| style.border_color(colors.ring))
        .on_drop({
            let controller = controller.clone();
            let output = device.id;
            let available = device.is_available();
            move |drag: &RouteDrag, _window, cx| {
                if !available {
                    return;
                }
                let application = drag.application;
                controller.update(cx, |controller, cx| {
                    if controller
                        .routing_graph()
                        .route_between(application, output)
                        .is_none()
                    {
                        controller.add_route(application, output, cx);
                    }
                });
            }
        })
}

#[allow(clippy::too_many_arguments)]
fn source_card(
    theme: Theme,
    state: &DeviceController,
    controller: &Entity<DeviceController>,
    focus: &mut FocusBank,
    cx: &App,
    application: &AudioApplication,
    available_outputs: &[&AudioDevice],
) -> Div {
    let colors = theme.colors;
    let graph = state.routing_graph();
    let name = application.identity.display_name();
    let app_id = application.id;
    let routes: Vec<&Route> = graph.routes_for_application(app_id).collect();

    let icon = match state.icon(application.icon_key.as_deref()) {
        Some(image) => div()
            .flex_none()
            .size(size::APP_ICON)
            .radius(Radius::Sm)
            .overflow_hidden()
            .child(img(image).size(size::APP_ICON))
            .into_any_element(),
        None => div()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .size(size::APP_ICON)
            .radius(Radius::Sm)
            .bg(colors.muted)
            .text_size(text::XS)
            .text_color(colors.muted_foreground)
            .child(SharedString::from(initial(name)))
            .into_any_element(),
    };

    let route_count = routes.len();
    let meta = if application.is_system {
        "System sounds cannot be routed".to_owned()
    } else {
        format!(
            "{route_count} route{} configured",
            if route_count == 1 { "" } else { "s" }
        )
    };

    let mut badges = Vec::new();
    if application.is_system {
        badges.push(ui::badge(&theme, "System", StatusTone::Neutral).into_any_element());
    }

    let header_inner = div()
        .flex()
        .flex_wrap()
        .items_center()
        .min_w(space::ZERO)
        .gap(space::SM)
        .child(icon)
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
                        .text_color(colors.foreground)
                        .child(SharedString::from(name.to_owned())),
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
                .flex_wrap()
                .gap(space::XS)
                .children(badges),
        );

    let header: AnyElement = if application.is_system {
        header_inner.into_any_element()
    } else {
        header_inner
            .id(("route-source", app_id.get()))
            .cursor_move()
            .on_drag(
                RouteDrag {
                    application: app_id,
                    label: SharedString::from(name.to_owned()),
                },
                move |drag: &RouteDrag, position, _window, cx| {
                    cx.new(|_| RouteDragPreview {
                        label: drag.label.clone(),
                        position,
                        theme,
                    })
                },
            )
            .into_any_element()
    };

    let mut body = div()
        .flex()
        .flex_col()
        .min_w(space::ZERO)
        .gap(space::MD)
        .child(header);

    if !application.is_system {
        if available_outputs.is_empty() {
            body = body.child(
                div()
                    .text_size(text::XS)
                    .text_color(colors.muted_foreground)
                    .child("No available output devices to route to. Reconnect a device first."),
            );
        } else {
            let mut choices = Vec::new();
            for device in available_outputs {
                let existing_route = graph.route_between(app_id, device.id).map(|route| route.id);
                let routed = existing_route.is_some();
                let label = if routed {
                    format!("Routed: {}", device.name)
                } else {
                    device.name.clone()
                };
                let tooltip = if routed {
                    format!("Remove the route to {}", device.name)
                } else {
                    format!("Route {} to {}", name, device.name)
                };
                let button = ui::button(
                    format!("route-toggle-{app_id}-{}", device.id.get()),
                    label,
                    if routed {
                        ButtonVariant::Default
                    } else {
                        ButtonVariant::Outline
                    },
                )
                .size(ui::ButtonSize::Sm)
                .tooltip(tooltip)
                .focus(focus.handle(format!("route-toggle-{app_id}-{}", device.id.get()), cx))
                .on_press({
                    let controller = controller.clone();
                    let device_id = device.id;
                    move |_, cx| {
                        controller.update(cx, |controller, cx| match existing_route {
                            Some(route_id) => controller.remove_route(route_id, cx),
                            None => controller.add_route(app_id, device_id, cx),
                        });
                    }
                });
                choices.push(button.render(&theme).into_any_element());
            }
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .min_w(space::ZERO)
                    .gap(space::XS)
                    .child(
                        div()
                            .text_size(text::XS)
                            .text_color(colors.muted_foreground)
                            .child("Send to"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .min_w(space::ZERO)
                            .gap(space::XS)
                            .children(choices),
                    ),
            );
        }
    }

    if !routes.is_empty() {
        let mut rows = Vec::with_capacity(routes.len());
        for route in routes {
            rows.push(route_row(
                theme,
                state,
                controller,
                focus,
                cx,
                application,
                route,
                available_outputs,
            ));
        }
        body = body.child(
            div()
                .flex()
                .flex_col()
                .min_w(space::ZERO)
                .gap(space::SM)
                .child(
                    div()
                        .text_size(text::XS)
                        .text_color(colors.muted_foreground)
                        .child("Routes"),
                )
                .children(rows),
        );
    }

    ui::card().content(body).render(&theme).min_w(space::ZERO)
}

#[allow(clippy::too_many_arguments)]
fn route_row(
    theme: Theme,
    state: &DeviceController,
    controller: &Entity<DeviceController>,
    focus: &mut FocusBank,
    cx: &App,
    application: &AudioApplication,
    route: &Route,
    available_outputs: &[&AudioDevice],
) -> Div {
    let colors = theme.colors;
    let graph = state.routing_graph();
    let lifecycle = graph.lifecycle(route.id).cloned().unwrap_or_default();
    let target = state
        .devices()
        .iter()
        .find(|device| device.id == route.output);
    let target_name = target
        .map(|device| device.name.clone())
        .unwrap_or_else(|| format!("Missing device #{}", route.output.get()));

    let (state_label, tone) = if !route.enabled {
        ("Disabled", StatusTone::Neutral)
    } else {
        match &lifecycle {
            RouteLifecycle::Pending => ("Applying", StatusTone::Loading),
            RouteLifecycle::Active => ("Active", StatusTone::Success),
            RouteLifecycle::Unavailable(_) => ("Unavailable", StatusTone::Warning),
            RouteLifecycle::Error(_) => ("Error", StatusTone::Danger),
        }
    };

    let mut badges = vec![ui::badge(&theme, state_label, tone).into_any_element()];
    if route.keep_original_output {
        badges
            .push(ui::badge(&theme, "Original output kept", StatusTone::Accent).into_any_element());
    }

    let status_line = match &lifecycle {
        RouteLifecycle::Unavailable(reason) | RouteLifecycle::Error(reason) => Some(reason.clone()),
        _ => None,
    };

    let remove = ui::button(
        format!("remove-route-{}", route.id.get()),
        "Remove",
        ButtonVariant::Destructive,
    )
    .size(ui::ButtonSize::Sm)
    .tooltip("Remove this route and stop sending the application to this device")
    .focus(focus.handle(format!("remove-route-{}", route.id.get()), cx))
    .on_press({
        let controller = controller.clone();
        let route_id = route.id;
        move |_, cx| controller.update(cx, |controller, cx| controller.remove_route(route_id, cx))
    });

    let keep_label = if route.keep_original_output {
        "Keep original output: On"
    } else {
        "Keep original output: Off"
    };
    let keep = ui::button(
        format!("keep-original-{}", route.id.get()),
        keep_label,
        if route.keep_original_output {
            ButtonVariant::Secondary
        } else {
            ButtonVariant::Outline
        },
    )
    .size(ui::ButtonSize::Sm)
    .tooltip(
        "Fallback: leave the application audible on its original device while it is routed. \
         Use this only if the app goes silent when routed.",
    )
    .focus(focus.handle(format!("keep-original-{}", route.id.get()), cx))
    .on_press({
        let controller = controller.clone();
        let route_id = route.id;
        let next = !route.keep_original_output;
        move |_, cx| {
            controller.update(cx, |controller, cx| {
                controller.set_route_keep_original(route_id, next, cx);
            });
        }
    });

    let mut actions = Vec::new();
    if lifecycle.is_error() || lifecycle.is_unavailable() {
        actions.push(
            ui::button(
                format!("retry-route-{}", route.id.get()),
                "Retry",
                ButtonVariant::Outline,
            )
            .size(ui::ButtonSize::Sm)
            .tooltip("Try applying this route again")
            .focus(focus.handle(format!("retry-route-{}", route.id.get()), cx))
            .on_press({
                let controller = controller.clone();
                let route_id = route.id;
                move |_, cx| {
                    controller.update(cx, |controller, cx| controller.retry_route(route_id, cx))
                }
            })
            .render(&theme)
            .into_any_element(),
        );
    }
    actions.push(keep.render(&theme).into_any_element());
    actions.push(remove.render(&theme).into_any_element());

    // A missing endpoint can be repaired by moving the route to a connected
    // output without deleting its identity or settings.
    let missing_target = target.is_none();
    let mut repair = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .min_w(space::ZERO)
        .gap(space::XS);
    let mut repair_controls = Vec::new();
    let mut has_repair_controls = false;
    if missing_target && !application.is_system {
        for device in available_outputs {
            if graph.route_between(application.id, device.id).is_some() {
                continue;
            }
            let button = ui::button(
                format!("repair-route-{}-{}", route.id.get(), device.id.get()),
                format!("Use {}", device.name),
                ButtonVariant::Outline,
            )
            .size(ui::ButtonSize::Sm)
            .tooltip(format!(
                "Move this route to {} without losing its configuration",
                device.name
            ))
            .focus(focus.handle(
                format!("repair-route-{}-{}", route.id.get(), device.id.get()),
                cx,
            ))
            .on_press({
                let controller = controller.clone();
                let route_id = route.id;
                let output = device.id;
                move |_, cx| {
                    controller.update(cx, |controller, cx| {
                        controller.repair_route(route_id, output, cx);
                    });
                }
            });
            repair_controls.push(button.render(&theme).into_any_element());
        }
        if !repair_controls.is_empty() {
            has_repair_controls = true;
            repair = repair
                .child(
                    div()
                        .text_size(text::XS)
                        .text_color(colors.muted_foreground)
                        .child("Move route to"),
                )
                .children(repair_controls);
        }
    }

    let header = div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(space::SM)
        .min_w(space::ZERO)
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(space::SM)
                .flex_1()
                .min_w(space::ZERO)
                .child(
                    div()
                        .truncate()
                        .min_w(space::ZERO)
                        .text_size(text::BASE)
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(colors.foreground)
                        .child(SharedString::from(target_name)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .flex_none()
                        .flex_wrap()
                        .gap(space::XS)
                        .children(badges),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .flex_none()
                .flex_wrap()
                .min_w(space::ZERO)
                .gap(space::XS)
                .children(actions),
        );

    let mut row = div()
        .flex()
        .flex_col()
        .min_w(space::ZERO)
        .gap(space::SM)
        .p(space::MD)
        .radius(Radius::Md)
        .border_1()
        .border_color(colors.border)
        .child(header);

    if let Some(reason) = status_line {
        row = row.child(
            div()
                .min_w(space::ZERO)
                .text_size(text::XS)
                .text_color(if lifecycle.is_error() {
                    colors.destructive
                } else {
                    colors.warning
                })
                .child(SharedString::from(reason)),
        );
    }
    if has_repair_controls {
        row = row.child(repair);
    }

    row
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

fn initial(name: &str) -> String {
    name.chars()
        .next()
        .map(|character| character.to_uppercase().collect())
        .unwrap_or_else(|| "?".to_owned())
}
