//! GPUI application bootstrap.

use gpui::prelude::*;
use gpui::{App, Application, Bounds, WindowBounds, WindowOptions, size};

use crate::preview::PreviewView;
use crate::theme::layout;
use crate::views::RootView;

pub fn run(preview: Option<PreviewView>) {
    Application::new().run(move |cx: &mut App| {
        let bounds = Bounds::centered(
            None,
            size(layout::DEFAULT_WINDOW_WIDTH, layout::DEFAULT_WINDOW_HEIGHT),
            cx,
        );

        if let Err(error) = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                // Below this size the sidebar and the device rows stop being
                // usable, so the window refuses to shrink further.
                window_min_size: Some(size(layout::MIN_WINDOW_WIDTH, layout::MIN_WINDOW_HEIGHT)),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| RootView::new(window, cx, preview)),
        ) {
            tracing::error!(%error, "failed to open the main window");
            return;
        }

        cx.activate(true);
    });
}
