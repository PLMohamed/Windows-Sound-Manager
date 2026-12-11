//! A single-row container with a leading group and a trailing group.

use gpui::prelude::*;
use gpui::{Div, div};

use crate::theme::space;

/// Horizontal toolbar: content on the left, actions on the right.
pub fn toolbar() -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(space::LG)
}
