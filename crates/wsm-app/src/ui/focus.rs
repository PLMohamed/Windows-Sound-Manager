//! Focus handles for elements rendered on demand.
//!
//! GPUI keeps focus on a `FocusHandle`, not on an element id. Views that render
//! a changing number of controls (device rows, badges, actions) cannot create a
//! fresh handle every frame without dropping focus, so handles are cached by a
//! stable string key for the lifetime of the view.

use std::collections::HashMap;

use gpui::{App, FocusHandle};

/// A stable, lazily filled map of focus handles.
#[derive(Default)]
pub struct FocusBank {
    handles: HashMap<String, FocusHandle>,
}

impl FocusBank {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the handle registered for `id`, creating it on first use.
    ///
    /// `id` must be stable across frames, typically
    /// `format!("toggle-mute-{device_id}")`.
    pub fn handle(&mut self, id: impl Into<String>, app: &App) -> FocusHandle {
        let id = id.into();

        if let Some(handle) = self.handles.get(&id) {
            return handle.clone();
        }

        // `track_focus` only makes an element focusable; it does not put it in
        // the Tab order. Handles created here are real controls, so they are
        // always tab stops. Insertion order breaks ties inside one tab index.
        let handle = app.focus_handle().tab_stop(true).tab_index(0);
        self.handles.insert(id, handle.clone());
        handle
    }
}
