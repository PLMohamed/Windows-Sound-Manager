//! Surfaces.
//!
//! Cards own their layout: header, content and footer slots with fixed padding
//! and gaps, so views never hand-roll padding. Elevation is one light shadow
//! in the light theme and none elsewhere; the border carries the edge.

use gpui::prelude::*;
use gpui::{AnyElement, Div, FontWeight, IntoElement, SharedString, div};

use crate::theme::{Radius, RadiusExt, Theme, space, text};

/// A bordered surface with header, content and footer slots.
pub struct Card {
    header: Option<(SharedString, Option<SharedString>)>,
    header_trailing: Option<AnyElement>,
    content: Option<AnyElement>,
    footer: Option<AnyElement>,
}

impl Card {
    pub fn new() -> Self {
        Self {
            header: None,
            header_trailing: None,
            content: None,
            footer: None,
        }
    }

    /// Title and optional description. The title is 14/600.
    pub fn header(
        mut self,
        title: impl Into<SharedString>,
        description: Option<impl Into<SharedString>>,
    ) -> Self {
        self.header = Some((title.into(), description.map(Into::into)));
        self
    }

    /// Content aligned with the header's trailing edge, such as badges.
    pub fn header_trailing(mut self, element: impl IntoElement) -> Self {
        self.header_trailing = Some(element.into_any_element());
        self
    }

    pub fn content(mut self, element: impl IntoElement) -> Self {
        self.content = Some(element.into_any_element());
        self
    }

    #[allow(dead_code)]
    pub fn footer(mut self, element: impl IntoElement) -> Self {
        self.footer = Some(element.into_any_element());
        self
    }

    pub fn render(self, theme: &Theme) -> Div {
        let colors = theme.colors;

        let mut card = div()
            .flex()
            .flex_col()
            .min_w(space::ZERO)
            .radius(Radius::Xl)
            .border_1()
            .border_color(colors.border)
            .bg(colors.card)
            .shadow(theme.shadow_xs())
            .p(space::XL)
            .gap(space::XL);

        if let Some((title, description)) = self.header {
            let mut text_column = div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w(space::ZERO)
                .gap(space::XS)
                .child(
                    div()
                        .truncate()
                        .text_size(text::BASE)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(colors.foreground)
                        .child(title),
                );

            if let Some(description) = description {
                text_column = text_column.child(
                    div()
                        .truncate()
                        .text_size(text::XS)
                        .text_color(colors.muted_foreground)
                        .child(description),
                );
            }

            let header = div()
                .flex()
                .flex_wrap()
                .items_start()
                .justify_between()
                .gap(space::LG)
                .min_w(space::ZERO)
                .child(text_column)
                .children(self.header_trailing);

            card = card.child(header);
        }

        if let Some(content) = self.content {
            card = card.child(content);
        }

        if let Some(footer) = self.footer {
            card = card.child(footer);
        }

        card
    }
}

impl Default for Card {
    fn default() -> Self {
        Self::new()
    }
}

/// Starts a card.
pub fn card() -> Card {
    Card::new()
}
