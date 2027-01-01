//! Application shell: sidebar, header, content, status bar.

use gpui::prelude::*;
use gpui::{
    Context, Div, Entity, FocusHandle, IntoElement, KeyDownEvent, Render, Stateful, Subscription,
    Window, div,
};

use crate::controller::{DeviceController, PlatformStatus};
use crate::preview::PreviewView;
use crate::theme::{self, RadiusExt, Theme, size};
use crate::ui::{self, FocusBank, StatusTone};
use crate::views::{applications, devices, panels, routing};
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
    pub fn new(window: &mut Window, cx: &mut Context<Self>, preview: Option<PreviewView>) -> Self {
        let devices = match preview {
            Some(_) => cx.new(DeviceController::new_preview),
            None => cx.new(DeviceController::new),
        };
        let devices_subscription = cx.observe(&devices, |_, _, cx| cx.notify());

        let active = match preview {
            Some(PreviewView::Applications) => Section::Applications,
            Some(PreviewView::Routing) => Section::Routing,
            _ => Section::Devices,
        };
        if matches!(active, Section::Applications | Section::Routing) {
            devices.update(cx, |controller, cx| {
                controller.set_session_tracking(true, cx);
            });
        }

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
            active,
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
            .min_w(theme::space::ZERO)
            .bg(theme.colors.background)
            .text_color(theme.colors.foreground)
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
                    .min_w(theme::space::ZERO)
                    .h_full()
                    .min_h(theme::space::ZERO)
                    .child(header(theme, active))
                    .child(
                        div()
                            .id("section-content")
                            .flex_1()
                            .min_h(theme::space::ZERO)
                            .min_w(theme::space::ZERO)
                            .overflow_y_scroll()
                            .overflow_x_hidden()
                            .p(theme::layout::PAGE_PADDING)
                            .child(
                                div()
                                    .w_full()
                                    .min_w(theme::space::ZERO)
                                    .max_w(theme::layout::MAX_CONTENT)
                                    .mx_auto()
                                    .child(match active {
                                        Section::Devices => devices::panel(
                                            &self.devices,
                                            controller,
                                            theme,
                                            &mut self.focus,
                                            cx,
                                        )
                                        .into_any_element(),
                                        Section::Applications => applications::panel(
                                            &self.devices,
                                            controller,
                                            theme,
                                            &mut self.focus,
                                            cx,
                                        )
                                        .into_any_element(),
                                        Section::Routing => routing::panel(
                                            &self.devices,
                                            controller,
                                            theme,
                                            &mut self.focus,
                                            cx,
                                        )
                                        .into_any_element(),
                                        _ => panels::panel(theme, active).into_any_element(),
                                    }),
                            ),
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
        .flex_none()
        .w(theme::layout::SIDEBAR_WIDTH)
        .h_full()
        .bg(colors.background)
        .border_r_1()
        .border_color(colors.border)
        .p(theme::space::MD)
        .gap(theme::space::XS)
        .child(
            div()
                .flex()
                .items_center()
                .gap(theme::space::SM)
                .py(theme::space::SM)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(size::BRAND)
                        .radius(theme::Radius::Md)
                        .bg(colors.primary)
                        .text_color(colors.primary_foreground)
                        .text_size(theme::text::XS)
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child("WS"),
                )
                .child(
                    div()
                        .text_size(theme::text::BASE)
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(colors.foreground)
                        .child("Sound Manager"),
                ),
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
    let view = cx.entity();

    ui::nav_item(section.id(), section.label())
        .selected(section == active)
        .focus(focus)
        .on_press(move |_, cx| {
            view.update(cx, |this, cx| {
                if this.active != section {
                    this.active = section;
                    // Session tracking only runs while the applications or
                    // routing view is visible; other sections do not pay for
                    // WASAPI session callbacks or polling.
                    this.devices.update(cx, |controller, cx| {
                        controller.set_session_tracking(
                            matches!(section, Section::Applications | Section::Routing),
                            cx,
                        );
                    });
                    cx.notify();
                }
            });
        })
        .render(&theme)
}

fn header(theme: Theme, active: Section) -> Div {
    div()
        .px(theme::layout::PAGE_PADDING)
        .pt(theme::space::XXL)
        .pb(theme::space::XL)
        .child(ui::page_header(&theme, active.label(), active.subtitle()))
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
        .h(size::STATUS_BAR)
        .px(theme::space::LG)
        .border_t_1()
        .border_color(colors.border)
        .text_size(theme::text::XS)
        .text_color(colors.muted_foreground)
        .child(ui::status(&theme, tone, "status-bar-platform", label))
}
