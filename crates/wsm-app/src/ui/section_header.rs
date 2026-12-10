//! Section and page headers.
//!
//! Two levels only: a page header for the section title, and a quieter group
//! header for lists inside a page. Both use sentence case; uppercase is
//! reserved for the small kicker label.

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
        let mut header = div().flex().flex_col().gap(space::XXS).child(
            div()
                .text_size(text::BASE)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(colors.text)
                .child(self.title),
        );

        if let Some(description) = self.description {
            header = header.child(
                div()
                    .text_size(text::XS)
                    .text_color(colors.text_muted)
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

/// The page-level header used by placeholder and feature pages.
pub fn page_header(
    theme: &Theme,
    kicker: impl Into<SharedString>,
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
) -> Div {
    let colors = theme.colors;

    div()
        .flex()
        .flex_col()
        .gap(space::SM)
        .child(
            div()
                .text_size(text::MICRO)
                .font_weight(FontWeight::MEDIUM)
                .text_color(colors.accent_text)
                .child(kicker.into()),
        )
        .child(
            div()
                .text_size(text::DISPLAY)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(colors.text)
                .child(title.into()),
        )
        .child(
            div()
                .max_w(layout::READING_WIDTH)
                .text_size(text::SM)
                .text_color(colors.text_muted)
                .child(description.into()),
        )
}
