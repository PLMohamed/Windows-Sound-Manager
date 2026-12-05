//! Placeholder content for each workspace section.
//!
//! These are deliberately honest: the foundation shell describes what the
//! feature will do and which phase implements it. Real data arrives in the
//! roadmap phases that follow.

use gpui::prelude::*;
use gpui::{ Div, SharedString, div, px };

use crate::theme;
use crate::views::root::Section;

pub fn panel(section: Section) -> Div {
    match section {
        Section::Devices =>
            page(
                "DEVICE MANAGEMENT",
                "Every output in one place",
                "Speakers, headphones, headsets, Bluetooth devices, HDMI receivers, and virtual endpoints will appear here with live state, default-device markers, and independent volume control.",
                &[
                    "Enumerate WASAPI render and capture endpoints with stable IDs.",
                    "React to device arrival, removal, state, and default-device changes.",
                    "Show capabilities, current format, and volume/mute controls.",
                    "Phase 1 delivers the production device list and controls.",
                ]
            ),
        Section::Applications =>
            page(
                "APPLICATION MANAGEMENT",
                "Know what is making sound",
                "Applications producing audio are discovered from their Windows audio sessions. Each application gets a stable identity, an icon, and controls for its own volume and mute state.",
                &[
                    "Enumerate sessions on every render endpoint.",
                    "Map processes to friendly names, executables, and packaged app identities.",
                    "Track session lifecycle events without polling the UI.",
                    "Phase 2 delivers the application list and session controls.",
                ]
            ),
        Section::Routing =>
            page(
                "AUDIO ROUTING",
                "One source, many destinations",
                "Routing will let you drag an application onto one or more devices. The engine captures the application once and fans the audio out without asking Windows to choose a single endpoint.",
                &[
                    "Model routes as application-to-device edges with independent settings.",
                    "Apply routing changes atomically through the engine reconciliation loop.",
                    "Mute the original session while routed to avoid double playback.",
                    "Phase 4 delivers the routing workspace and persistence.",
                ]
            ),
        Section::Mixer =>
            page(
                "AUDIO MIXING",
                "Independent control for every connection",
                "Each application-to-device route has its own gain, mute, and level meter. Two devices fed by the same application can have completely different levels.",
                &[
                    "Per-route gain and mute with click-free ramps.",
                    "Peak and RMS meters on the audio thread, sampled by the UI.",
                    "Soft limiting and clip protection before the device render client.",
                    "Phase 5 delivers the mixer and metering.",
                ]
            ),
        Section::Settings =>
            page(
                "SETTINGS",
                "Make it behave like your machine",
                "Settings will cover startup, buffer size, themes, profiles, diagnostics, and recovery behaviour.",
                &[
                    "Start with Windows and optionally minimize to the tray.",
                    "Buffer and latency preferences with safe defaults.",
                    "Profile import/export and auto-apply rules.",
                    "Phase 6 and 7 deliver automation, theming, and diagnostics.",
                ]
            ),
    }
}

fn page(
    kicker: &'static str,
    title: &'static str,
    description: &'static str,
    items: &'static [&'static str]
) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_6()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(div().text_xs().text_color(theme::accent()).child(kicker))
                .child(div().text_2xl().child(title))
                .child(
                    div()
                        .max_w(px(680.0))
                        .text_sm()
                        .text_color(theme::text_muted())
                        .child(SharedString::from(description))
                )
        )
        .child(
            div()
                .flex()
                .flex_col()
                .rounded_lg()
                .border_1()
                .border_color(theme::border())
                .bg(theme::surface())
                .p_5()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_xs()
                        .text_color(theme::warning())
                        .child(div().size(px(6.0)).rounded_full().bg(theme::warning()))
                        .child("PLANNED")
                )
                .children(
                    items.iter().map(|item| {
                        div()
                            .flex()
                            .items_start()
                            .gap_3()
                            .child(
                                div().mt(px(2.0)).size(px(5.0)).rounded_full().bg(theme::accent())
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme::text_muted())
                                    .child(SharedString::from(*item))
                            )
                    })
                )
        )
}
