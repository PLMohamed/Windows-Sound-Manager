//! Placeholder content for workspace sections that are not built yet.
//!
//! These pages are honest about being unavailable without exposing internal
//! roadmap bookkeeping. The page header comes from the shell, so a placeholder
//! never stacks a second title on top of it.

use gpui::prelude::*;
use gpui::{Div, SharedString, div};

use crate::theme::{Radius, RadiusExt, Theme, size, space, text};
use crate::ui::{self, MessageKind};
use crate::views::root::Section;

pub fn panel(theme: Theme, section: Section) -> Div {
    let items: &[&str] = match section {
        Section::Devices => &[
            "List every render and capture endpoint with stable identities.",
            "React to device arrival, removal, state, and default-device changes.",
            "Show capabilities, current format, and volume/mute controls.",
        ],
        Section::Applications => &[
            "Find applications that are producing audio.",
            "Show friendly names, executables, and packaged app identities.",
            "Track session lifecycle without polling the interface.",
        ],
        Section::Routing => &[
            "Send one application to one or more devices at the same time.",
            "Apply routing changes atomically through the engine.",
            "Avoid double playback while an application is routed.",
        ],
        Section::Mixer => &[
            "Give every application-to-device route its own gain and mute.",
            "Show peak and RMS levels for each route.",
            "Protect the output from clipping before it reaches the device.",
        ],
        Section::Settings => &[
            "Start with Windows and optionally minimize to the tray.",
            "Choose buffer and latency preferences with safe defaults.",
            "Import and export profiles, and run diagnostics.",
        ],
    };

    let body = ui::message(
        &theme,
        MessageKind::Planned,
        "Not available yet",
        "This section is designed but not built yet. Nothing here changes your audio.",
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
                            .mt(space::SM)
                            .flex_none()
                            .size(size::DOT)
                            .radius(Radius::Full)
                            .bg(theme.colors.primary),
                    )
                    .child(
                        div()
                            .text_size(text::BASE)
                            .text_color(theme.colors.muted_foreground)
                            .child(SharedString::from(*item)),
                    )
            })),
    );

    div()
        .flex()
        .flex_col()
        .min_w(space::ZERO)
        .gap(space::XL)
        .child(
            ui::section_header("Planned capabilities")
                .description("What this workspace will include when it ships.")
                .render(&theme),
        )
        .child(body)
}
