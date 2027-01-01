//! Section and page headers.
//!
//! Two levels only: a page header for the section title, and a quieter group
//! header for lists inside a page. Both use sentence case; the design system
//! has no uppercase text.

use gpui::prelude::*;
use gpui::{Div, FontWeight, SharedString, div};

use crate::theme::{Theme, layout, space, text};

/// A group label with an optional description, used above lists.
pub struct SectionHeader {
    title: SharedString,
    description: Option<SharedString>,
}

impl SectionHeader {
    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    pub fn render(self, theme: &Theme) -> Div {
        let colors = theme.colors;
        let mut header = div()
            .flex()
            .flex_col()
            .min_w(space::ZERO)
            .gap(space::XS)
            .child(
                div()
                    .text_size(text::LG)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(colors.foreground)
                    .child(self.title),
            );

        if let Some(description) = self.description {
            header = header.child(
                div()
                    .min_w(space::ZERO)
                    .text_size(text::XS)
                    .text_color(colors.muted_foreground)
                    .child(description),
            );
        }

        header
    }
}

/// Starts a group header.
pub fn section_header(title: impl Into<SharedString>) -> SectionHeader {
    SectionHeader {
        title: title.into(),
        description: None,
    }
}

/// The page-level header used by feature and placeholder pages.
///
/// The shell supplies the title and description; there is no kicker above it.
pub fn page_header(
    theme: &Theme,
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
) -> Div {
    let colors = theme.colors;

    div()
        .flex()
        .flex_col()
        .min_w(space::ZERO)
        .gap(space::SM)
        .child(
            div()
                .text_size(text::DISPLAY)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(colors.foreground)
                .child(title.into()),
        )
        .child(
            div()
                .max_w(layout::MAX_CONTENT)
                .min_w(space::ZERO)
                .text_size(text::BASE)
                .text_color(colors.muted_foreground)
                .child(description.into()),
        )
}
