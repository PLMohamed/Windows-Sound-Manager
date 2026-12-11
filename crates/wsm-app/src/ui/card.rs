//! Surfaces.
//!
//! Cards are bordered, not shadowed: the product stays flat, and elevation is
//! reserved for things that actually float (tooltips).

use gpui::prelude::*;
use gpui::{Div, div};

use crate::theme::{Radius, RadiusExt, Theme, space};

/// A bordered surface with default padding. Callers refine padding or gap.
pub fn card(theme: &Theme) -> Div {
    let colors = theme.colors;

    div()
        .flex()
        .flex_col()
        .radius(Radius::Lg)
        .border_1()
        .border_color(colors.border)
        .bg(colors.surface)
        .p(space::XL)
}
