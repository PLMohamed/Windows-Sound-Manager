//! Placeholder content for each workspace section.
//!
//! These are deliberately honest: the foundation shell describes what the
//! feature will do and which phase implements it. Real data arrives in the
//! roadmap phases that follow.

use gpui::prelude::*;
use gpui::{Div, SharedString, div, px};

use crate::theme::{Theme, space, text};
use crate::ui::{self, MessageKind};
use crate::views::root::Section;

pub fn panel(theme: Theme, section: Section) -> Div {
    let (kicker, title, description, items) = match section {
        Section::Devices => (
            "DEVICE MANAGEMENT",
            "Every output in one place",
            "Speakers, headphones, headsets, Bluetooth devices, HDMI receivers, and virtual endpoints will appear here with live state, default-device markers, and independent volume control.",
            &[
                "Enumerate WASAPI render and capture endpoints with stable IDs.",
                "React to device arrival, removal, state, and default-device changes.",
                "Show capabilities, current format, and volume/mute controls.",
                "Phase 1 delivers the production device list and controls.",
            ][..],
        ),
        Section::Applications => (
            "APPLICATION MANAGEMENT",
            "Know what is making sound",
            "Applications producing audio are discovered from their Windows audio sessions. Each application gets a stable identity, an icon, and controls for its own volume and mute state.",
            &[
                "Enumerate sessions on every render endpoint.",
                "Map processes to friendly names, executables, and packaged app identities.",
                "Track session lifecycle events without polling the UI.",
                "Phase 2 delivers the application list and session controls.",
            ][..],
        ),
        Section::Routing => (
            "AUDIO ROUTING",
            "One source, many destinations",
            "Routing will let you drag an application onto one or more devices. The engine captures the application once and fans the audio out without asking Windows to choose a single endpoint.",
            &[
                "Model routes as application-to-device edges with independent settings.",
                "Apply routing changes atomically through the engine reconciliation loop.",
                "Mute the original session while routed to avoid double playback.",
                "Phase 4 delivers the routing workspace and persistence.",
            ][..],
        ),
        Section::Mixer => (
            "AUDIO MIXING",
            "Independent control for every connection",
            "Each application-to-device route has its own gain, mute, and level meter. Two devices fed by the same application can have completely different levels.",
            &[
                "Per-route gain and mute with click-free ramps.",
                "Peak and RMS meters on the audio thread, sampled by the UI.",
                "Soft limiting and clip protection before the device render client.",
                "Phase 5 delivers the mixer and metering.",
            ][..],
        ),
        Section::Settings => (
            "SETTINGS",
            "Make it behave like your machine",
            "Settings will cover startup, buffer size, themes, profiles, diagnostics, and recovery behaviour.",
            &[
                "Start with Windows and optionally minimize to the tray.",
                "Buffer and latency preferences with safe defaults.",
                "Profile import/export and auto-apply rules.",
                "Phase 6 and 7 deliver automation, theming, and diagnostics.",
            ][..],
        ),
    };

    let body = ui::message(
        &theme,
        MessageKind::Planned,
        "PLANNED",
        "This section is scaffolding on purpose. The shell, tokens, and states are real; the feature lands in its roadmap phase.",
    )
    .child(
        div()
            .flex()
            .flex_col()
            .gap(space::MD)
            .children(items.iter().map(|item| {
                div()
                    .flex()
                    .items_start()
                    .gap(space::MD)
                    .child(
                        div()
                            .mt(px(6.0))
                            .flex_none()
                            .size(px(5.0))
                            .rounded_full()
                            .bg(theme.colors.accent),
                    )
                    .child(
                        div()
                            .text_size(text::SM)
                            .text_color(theme.colors.text_muted)
                            .child(SharedString::from(*item)),
                    )
            })),
    );

    div()
        .flex()
        .flex_col()
        .gap(space::XXL)
        .child(ui::page_header(&theme, kicker, title, description))
        .child(body)
}
