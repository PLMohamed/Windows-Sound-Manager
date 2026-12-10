//! Surfaces.
//!
//! Cards are bordered, not shadowed: the product stays flat, and elevation is
//! reserved for things that actually float (tooltips).

use gpui::prelude::*;
use gpui::{Div, div};

use crate::theme::{Theme, space};

/// A bordered surface with default padding. Callers refine padding or gap.
pub fn card(theme: &Theme) -> Div {
    let colors = theme.colors;

    div()
        .flex()
        .flex_col()
        .rounded_lg()
        .border_1()
        .border_color(colors.border)
        .bg(colors.surface)
        .p(space::XL)
}
