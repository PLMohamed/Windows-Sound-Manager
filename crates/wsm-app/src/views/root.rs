//! Application shell: sidebar, header, content, status bar.

use gpui::prelude::*;
use gpui::{Context, Div, IntoElement, Render, SharedString, Window, div, px};

use crate::theme;
use crate::views::panels;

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
}

impl RootView {
    pub fn new() -> Self {
        Self {
            active: Section::Devices,
        }
    }
}

impl Default for RootView {
    fn default() -> Self {
        Self::new()
    }
}

impl Render for RootView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.active;

        div()
            .flex()
            .flex_row()
            .size_full()
            .bg(theme::background())
            .text_color(theme::text())
            .child(sidebar(active, cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .h_full()
                    .child(header(active))
                    .child(
                        div()
                            .flex_1()
                            .min_h(px(0.0))
                            .overflow_hidden()
                            .p_8()
                            .child(panels::panel(active)),
                    )
                    .child(status_bar()),
            )
    }
}

fn sidebar(active: Section, cx: &mut Context<RootView>) -> Div {
    let mut nav = Vec::with_capacity(Section::ALL.len());
    for section in Section::ALL {
        nav.push(nav_item(section, active, cx).into_any_element());
    }

    div()
        .flex()
        .flex_col()
        .w(px(248.0))
        .h_full()
        .bg(theme::surface())
        .border_r_1()
        .border_color(theme::border())
        .p_4()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .px_2()
                .py_4()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(34.0))
                        .rounded_lg()
                        .bg(theme::accent_muted())
                        .text_color(theme::accent())
                        .text_sm()
                        .child("WSM"),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(div().text_sm().child("Windows Sound"))
                        .child(div().text_sm().child("Manager")),
                ),
        )
        .child(
            div()
                .px_2()
                .pt_4()
                .pb_2()
                .text_xs()
                .text_color(theme::text_muted())
                .child("WORKSPACE"),
        )
        .children(nav)
        .child(div().flex_1())
        .child(
            div()
                .rounded_md()
                .border_1()
                .border_color(theme::border())
                .p_3()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .child(div().size(px(7.0)).rounded_full().bg(theme::warning()))
                        .child("Engine disconnected"),
                ),
        )
}

fn nav_item(section: Section, active: Section, cx: &mut Context<RootView>) -> impl IntoElement {
    let selected = section == active;
    let base = div()
        .id(section.id())
        .flex()
        .items_center()
        .gap_3()
        .px_3()
        .py_2()
        .rounded_md()
        .cursor_pointer()
        .text_sm();

    let item = if selected {
        base.bg(theme::accent_muted()).text_color(theme::text())
    } else {
        base.text_color(theme::text_muted())
            .hover(|style| style.bg(theme::surface_hover()).text_color(theme::text()))
    };

    item.on_click(cx.listener(move |this, _, _, cx| {
        if this.active != section {
            this.active = section;
            cx.notify();
        }
    }))
    .child(
        div()
            .size(px(6.0))
            .rounded_full()
            .bg(if selected {
                theme::accent()
            } else {
                theme::border()
            }),
    )
    .child(section.label())
}

fn header(active: Section) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .px_8()
        .py_6()
        .border_b_1()
        .border_color(theme::border())
        .child(
            div()
                .text_xs()
                .text_color(theme::accent())
                .child("WINDOWS SOUND MANAGER"),
        )
        .child(div().text_xl().child(active.label()))
        .child(
            div()
                .text_sm()
                .text_color(theme::text_muted())
                .child(active.subtitle()),
        )
}

fn status_bar() -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .px_6()
        .py_3()
        .border_t_1()
        .border_color(theme::border())
        .text_xs()
        .text_color(theme::text_muted())
        .child("Foundation build · no audio engine attached")
        .child(SharedString::from(format!("v{}", env!("CARGO_PKG_VERSION"))))
}
