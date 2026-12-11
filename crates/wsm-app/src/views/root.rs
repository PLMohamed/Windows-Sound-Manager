//! Application shell: sidebar, header, content, status bar.

use gpui::prelude::*;
use gpui::{
    Context, Div, Entity, FocusHandle, IntoElement, KeyDownEvent, Render, SharedString, Stateful,
    Subscription, Window, div,
};

use crate::controller::{DeviceController, PlatformStatus};
use crate::theme::{self, RadiusExt, Theme, size};
use crate::ui::{self, FocusBank, StatusTone};
use crate::views::{devices, panels};
use wsm_platform::SystemAppearance;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Devices,
    Applications,
    Routing,
    Mixer,
    Settings,
}

impl Section {
    pub const ALL: [Self; 5] = [
        Self::Devices,
        Self::Applications,
        Self::Routing,
        Self::Mixer,
        Self::Settings,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Devices => "devices",
            Self::Applications => "applications",
            Self::Routing => "routing",
            Self::Mixer => "mixer",
            Self::Settings => "settings",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Devices => "Devices",
            Self::Applications => "Applications",
            Self::Routing => "Routing",
            Self::Mixer => "Mixer",
            Self::Settings => "Settings",
        }
    }

    pub const fn subtitle(self) -> &'static str {
        match self {
            Self::Devices => "Discover, monitor, and control physical audio endpoints.",
            Self::Applications => "Find applications producing audio and control their sessions.",
            Self::Routing => "Send each application to one or more output devices.",
            Self::Mixer => "Balance every application-to-device connection independently.",
            Self::Settings => "Configure startup behaviour, profiles, and diagnostics.",
        }
    }
}

pub struct RootView {
    active: Section,
    devices: Entity<DeviceController>,
    theme: Theme,
    appearance: SystemAppearance,
    focus: FocusBank,
    _devices_subscription: Subscription,
    _appearance_subscription: Subscription,
}

impl RootView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let devices = cx.new(DeviceController::new);
        let devices_subscription = cx.observe(&devices, |_, _, cx| cx.notify());

        // Start-up order matters: read settings-backed appearance before the
        // first frame so the window does not flash the wrong theme.
        let appearance = wsm_platform::read_system_appearance();
        let theme = Theme::resolve(window.appearance(), appearance);

        let appearance_subscription = cx.observe_window_appearance(window, |this, window, cx| {
            this.appearance = wsm_platform::read_system_appearance();
            this.theme = Theme::resolve(window.appearance(), this.appearance);
            cx.notify();
        });

        Self {
            active: Section::Devices,
            devices,
            theme,
            appearance,
            focus: FocusBank::new(),
            _devices_subscription: devices_subscription,
            _appearance_subscription: appearance_subscription,
        }
    }
}

impl Render for RootView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.active;
        let theme = self.theme;
        let sidebar = sidebar(theme, active, &mut self.focus, cx);
        let controller = self.devices.read(cx);

        div()
            .flex()
            .flex_row()
            .size_full()
            .bg(theme.colors.background)
            .text_color(theme.colors.text)
            .on_key_down(|event: &KeyDownEvent, window, _cx| {
                // GPUI 0.2.2 does not bind Tab itself. A root handler sees the
                // event even when nothing is focused, because key dispatch
                // falls back to the root node.
                if event.keystroke.key.as_str() != "tab" {
                    return;
                }

                if event.keystroke.modifiers.shift {
                    window.focus_prev();
                } else {
                    window.focus_next();
                }
            })
            .child(sidebar)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .h_full()
                    .child(header(theme, active))
                    .child(
                        div()
                            .id("section-content")
                            .flex_1()
                            .min_h(theme::space::ZERO)
                            .overflow_y_scroll()
                            .p(theme::space::XXXL)
                            .child(match active {
                                Section::Devices => devices::panel(
                                    &self.devices,
                                    controller,
                                    theme,
                                    &mut self.focus,
                                    cx,
                                )
                                .into_any_element(),
                                _ => panels::panel(theme, active).into_any_element(),
                            }),
                    )
                    .child(status_bar(theme, controller)),
            )
    }
}

fn sidebar(
    theme: Theme,
    active: Section,
    focus: &mut FocusBank,
    cx: &mut Context<RootView>,
) -> Div {
    let colors = theme.colors;
    let mut nav = Vec::with_capacity(Section::ALL.len());

    for section in Section::ALL {
        let handle = focus.handle(format!("nav-{}", section.id()), cx);
        nav.push(nav_item(theme, section, active, handle, cx).into_any_element());
    }

    div()
        .flex()
        .flex_col()
        .w(theme::layout::SIDEBAR_WIDTH)
        .h_full()
        .bg(colors.surface)
        .border_r_1()
        .border_color(colors.border)
        .p(theme::space::XL)
        .gap(theme::space::MD)
        .child(
            div()
                .flex()
                .items_center()
                .gap(theme::space::LG)
                .px(theme::space::MD)
                .py(theme::space::XL)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(size::BRAND)
                        .radius(theme::Radius::Lg)
                        .bg(colors.accent_subtle)
                        .text_color(colors.on_accent_subtle)
                        .text_size(theme::text::XS)
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child("WSM"),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .text_size(theme::text::SM)
                        .child("Windows Sound")
                        .child("Manager"),
                ),
        )
        .child(
            div()
                .px(theme::space::MD)
                .pt(theme::space::XL)
                .pb(theme::space::MD)
                .text_size(theme::text::MICRO)
                .text_color(colors.text_muted)
                .child("WORKSPACE"),
        )
        .children(nav)
        .child(div().flex_1())
}

fn nav_item(
    theme: Theme,
    section: Section,
    active: Section,
    focus: FocusHandle,
    cx: &mut Context<RootView>,
) -> Stateful<Div> {
    let colors = theme.colors;
    let selected = section == active;
    let (background, border, foreground, dot) = if selected {
        (
            colors.accent_subtle,
            colors.accent_subtle,
            colors.on_accent_subtle,
            colors.accent,
        )
    } else {
        (
            colors.surface,
            colors.surface,
            colors.text_muted,
            colors.border_strong,
        )
    };

    div()
        .id(section.id())
        .flex()
        .items_center()
        .gap(theme::space::MD)
        .px(theme::space::LG)
        .py(theme::space::MD)
        .radius(theme::Radius::Md)
        .border_1()
        .border_color(border)
        .bg(background)
        .text_size(theme::text::SM)
        .text_color(foreground)
        .cursor_pointer()
        .track_focus(&focus)
        .hover(move |style| {
            if selected {
                // Hover must not erase selection. Keep the selected wash and
                // strengthen its border instead of switching to the neutral
                // hover surface.
                style
                    .bg(colors.accent_subtle)
                    .border_color(colors.accent)
                    .text_color(colors.on_accent_subtle)
            } else {
                style
                    .bg(colors.surface_hover)
                    .border_color(colors.surface_hover)
                    .text_color(colors.text)
            }
        })
        .focus(move |style| style.shadow(theme.focus_ring()))
        .on_click(cx.listener(move |this, _, _, cx| {
            if this.active != section {
                this.active = section;
                cx.notify();
            }
        }))
        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
            if ui::is_activation(event) {
                if this.active != section {
                    this.active = section;
                    cx.notify();
                }
                cx.stop_propagation();
            }
        }))
        .child(
            div()
                .flex_none()
                .size(size::DOT)
                .radius(theme::Radius::Full)
                .bg(dot),
        )
        .child(section.label())
}

fn header(theme: Theme, active: Section) -> Div {
    let colors = theme.colors;

    div()
        .px(theme::space::XXXL)
        .py(theme::space::XXL)
        .border_b_1()
        .border_color(colors.border)
        .child(ui::page_header(
            &theme,
            "WINDOWS SOUND MANAGER",
            active.label(),
            active.subtitle(),
        ))
}

fn status_bar(theme: Theme, controller: &DeviceController) -> Div {
    let colors = theme.colors;
    let (tone, label) = match controller.status() {
        PlatformStatus::Starting => (StatusTone::Loading, "Platform starting"),
        PlatformStatus::Connected => (StatusTone::Success, "Platform connected"),
        PlatformStatus::Error(_) => (StatusTone::Danger, "Platform error"),
    };

    div()
        .flex()
        .items_center()
        .justify_between()
        .px(theme::space::XXL)
        .py(theme::space::LG)
        .border_t_1()
        .border_color(colors.border)
        .text_size(theme::text::XS)
        .text_color(colors.text_muted)
        .child(ui::status(&theme, tone, "status-bar-platform", label))
        .child(SharedString::from(format!(
            "v{}",
            env!("CARGO_PKG_VERSION")
        )))
}
