//! Device state and the only bridge between the GPUI views and the platform
//! worker.
//!
//! Views read owned snapshot data from this controller and send user intent
//! through it. No COM object or blocking platform call ever reaches the UI
//! thread.

use std::time::Duration;

use gpui::Context;
use wsm_core::{AudioDevice, AudioSession, DeviceDirection, DeviceId, Volume};
use wsm_platform::{PlatformEvent, PlatformWorker};

/// How often the controller drains platform events on the UI thread.
const EVENT_POLL_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlatformStatus {
    Starting,
    Connected,
    Error(String),
}

/// In-progress numeric entry for one endpoint's volume.
#[derive(Debug, Clone)]
struct VolumeEdit {
    device: DeviceId,
    text: String,
    /// The next typed digit replaces the current value instead of appending.
    replace_on_digit: bool,
}

/// Owns the platform worker and the endpoint snapshot shown by the device view.
pub struct DeviceController {
    worker: Option<PlatformWorker>,
    devices: Vec<AudioDevice>,
    sessions: Vec<AudioSession>,
    status: PlatformStatus,
    loading: bool,
    last_error: Option<String>,
    volume_edit: Option<VolumeEdit>,
}

impl DeviceController {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut controller = Self {
            worker: None,
            devices: Vec::new(),
            sessions: Vec::new(),
            status: PlatformStatus::Starting,
            loading: true,
            last_error: None,
            volume_edit: None,
        };

        controller.restart_worker(cx);
        controller.spawn_event_pump(cx);
        controller
    }

    #[must_use]
    pub fn devices(&self) -> &[AudioDevice] {
        &self.devices
    }

    #[must_use]
    pub fn devices_for(&self, direction: DeviceDirection) -> Vec<&AudioDevice> {
        self.devices
            .iter()
            .filter(|device| device.direction == direction)
            .collect()
    }

    #[must_use]
    pub fn status(&self) -> &PlatformStatus {
        &self.status
    }

    #[must_use]
    pub fn is_loading(&self) -> bool {
        self.loading
    }

    #[must_use]
    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.loading = true;
        if let Some(worker) = &self.worker
            && let Err(error) = worker.refresh()
        {
            self.report_error("refreshing devices", &error.to_string());
        }
        cx.notify();
    }

    pub fn restart(&mut self, cx: &mut Context<Self>) {
        self.restart_worker(cx);
        cx.notify();
    }

    /// Sets a device volume from a continuous 0.0–1.0 value.
    pub fn set_volume(&mut self, device: DeviceId, volume: f32, cx: &mut Context<Self>) {
        let next = Volume::clamped(volume);
        self.send_level_change(device, LevelChange::Volume(next), cx);
    }

    /// Text currently being typed for `device`, if its value is being edited.
    #[must_use]
    pub fn volume_edit_text(&self, device: DeviceId) -> Option<&str> {
        self.volume_edit
            .as_ref()
            .filter(|edit| edit.device == device)
            .map(|edit| edit.text.as_str())
    }

    pub fn begin_volume_edit(&mut self, device: DeviceId, cx: &mut Context<Self>) {
        let Some(current) = self.device(device).map(|entry| entry.volume.value()) else {
            return;
        };

        self.volume_edit = Some(VolumeEdit {
            device,
            text: format!("{}", (current * 100.0).round() as i32),
            replace_on_digit: true,
        });
        cx.notify();
    }

    /// Starts editing by replacing the current value with the typed digit.
    pub fn start_volume_edit_with_digit(
        &mut self,
        device: DeviceId,
        digit: char,
        cx: &mut Context<Self>,
    ) {
        if !digit.is_ascii_digit() || self.device(device).is_none() {
            return;
        }

        self.volume_edit = Some(VolumeEdit {
            device,
            text: digit.to_string(),
            replace_on_digit: false,
        });
        cx.notify();
    }

    pub fn cancel_volume_edit(&mut self, cx: &mut Context<Self>) {
        if self.volume_edit.take().is_some() {
            cx.notify();
        }
    }

    /// Accepts a decimal digit while the numeric value is editable.
    pub fn push_volume_digit(&mut self, device: DeviceId, digit: char, cx: &mut Context<Self>) {
        let Some(edit) = self
            .volume_edit
            .as_mut()
            .filter(|edit| edit.device == device)
        else {
            return;
        };

        if !digit.is_ascii_digit() {
            return;
        }

        if edit.replace_on_digit {
            edit.text.clear();
            edit.replace_on_digit = false;
        }

        if edit.text.len() >= 3 {
            return;
        }

        if edit.text == "0" {
            edit.text.clear();
        }
        edit.text.push(digit);
        cx.notify();
    }

    pub fn backspace_volume(&mut self, device: DeviceId, cx: &mut Context<Self>) {
        let Some(edit) = self
            .volume_edit
            .as_mut()
            .filter(|edit| edit.device == device)
        else {
            return;
        };

        edit.text.pop();
        if edit.text.is_empty() {
            edit.text.push('0');
        }
        edit.replace_on_digit = false;
        cx.notify();
    }

    pub fn commit_volume_edit(&mut self, device: DeviceId, cx: &mut Context<Self>) {
        let Some(edit) = self.volume_edit.take().filter(|edit| edit.device == device) else {
            return;
        };

        if let Ok(percent) = edit.text.parse::<u16>() {
            self.send_level_change(
                device,
                LevelChange::Volume(Volume::clamped(f32::from(percent.min(100)) / 100.0)),
                cx,
            );
        }
        cx.notify();
    }

    pub fn set_muted(&mut self, device: DeviceId, muted: bool, cx: &mut Context<Self>) {
        self.send_level_change(device, LevelChange::Muted(muted), cx);
    }

    pub fn set_default(&mut self, device: DeviceId, cx: &mut Context<Self>) {
        if let Some(worker) = &self.worker
            && let Err(error) = worker.set_default_device(device)
        {
            self.report_error("setting default device", &error.to_string());
        }
        cx.notify();
    }

    pub fn toggle_mute(&mut self, device: DeviceId, cx: &mut Context<Self>) {
        let Some(current) = self.device(device).map(|entry| entry.muted) else {
            return;
        };
        self.set_muted(device, !current.is_muted(), cx);
    }

    pub fn open_sound_settings(&mut self, cx: &mut Context<Self>) {
        if let Some(worker) = &self.worker
            && let Err(error) = worker.open_sound_settings()
        {
            self.report_error("opening sound settings", &error.to_string());
        }
        cx.notify();
    }

    fn restart_worker(&mut self, cx: &mut Context<Self>) {
        // Dropping the previous worker shuts it down and unregisters its
        // notifications before a new one is started.
        self.worker = None;
        self.devices.clear();
        self.sessions.clear();
        self.status = PlatformStatus::Starting;
        self.loading = true;
        self.last_error = None;

        match PlatformWorker::spawn() {
            Ok(worker) => {
                if let Err(error) = worker.refresh() {
                    self.status = PlatformStatus::Error(error.to_string());
                    self.last_error = Some(error.to_string());
                    self.loading = false;
                } else {
                    self.worker = Some(worker);
                }
            }
            Err(error) => {
                self.status = PlatformStatus::Error(error.to_string());
                self.last_error = Some(error.to_string());
                self.loading = false;
                tracing::error!(%error, "failed to start the platform worker");
            }
        }

        cx.notify();
    }

    fn spawn_event_pump(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(EVENT_POLL_INTERVAL).await;

                let alive = this
                    .update(cx, |controller, cx| {
                        if controller.drain_events() {
                            cx.notify();
                        }
                    })
                    .is_ok();

                if !alive {
                    break;
                }
            }
        })
        .detach();
    }

    fn drain_events(&mut self) -> bool {
        let Some(worker) = &self.worker else {
            return false;
        };

        let events = worker.drain_events();
        if events.is_empty() {
            return false;
        }

        let mut render_needed = false;

        for event in events {
            match event {
                PlatformEvent::DevicesSnapshot(devices) => {
                    // The worker already suppresses identical snapshots, but
                    // keep the UI from repainting if a forced refresh returns
                    // unchanged data.
                    let changed = devices != self.devices;
                    let was_loading = self.loading;
                    if changed {
                        self.devices = devices;
                    }
                    self.status = PlatformStatus::Connected;
                    self.loading = false;
                    self.last_error = None;
                    render_needed |= changed || was_loading;
                }
                PlatformEvent::EndpointVolumeChanged {
                    device,
                    volume,
                    muted,
                } => {
                    if let Some(entry) = self.devices.iter_mut().find(|entry| entry.id == device) {
                        entry.volume = volume;
                        entry.muted = muted;
                        render_needed = true;
                    }
                }
                PlatformEvent::SessionsSnapshot(snapshot) => {
                    if snapshot.sessions != self.sessions {
                        self.sessions = snapshot.sessions;
                        render_needed = true;
                    }
                }
                PlatformEvent::ApplicationIcons(_) => {
                    // Icons are consumed by the applications view in 02-04.
                }
                PlatformEvent::PlatformError { operation, message } => {
                    self.report_error(operation, &message);
                    render_needed = true;
                }
            }
        }

        render_needed
    }

    fn send_level_change(&mut self, device: DeviceId, change: LevelChange, cx: &mut Context<Self>) {
        let Some(worker) = &self.worker else {
            return;
        };

        let result = match change {
            LevelChange::Volume(volume) => worker.set_endpoint_volume(device, volume),
            LevelChange::Muted(muted) => worker.set_endpoint_muted(device, muted),
        };

        if let Err(error) = result {
            self.report_error("changing endpoint level", &error.to_string());
        }
        cx.notify();
    }

    fn device(&self, id: DeviceId) -> Option<&AudioDevice> {
        self.devices.iter().find(|device| device.id == id)
    }

    fn report_error(&mut self, operation: &str, message: &str) {
        let detail = format!("{operation}: {message}");
        tracing::warn!(%detail, "device controller error");
        if self.devices.is_empty() {
            self.status = PlatformStatus::Error(detail.clone());
        }
        self.last_error = Some(detail);
        self.loading = false;
    }
}

enum LevelChange {
    Volume(Volume),
    Muted(bool),
}

#[cfg(test)]
mod tests {
    use super::PlatformStatus;

    #[test]
    fn status_compares_by_value() {
        assert_eq!(PlatformStatus::Starting, PlatformStatus::Starting);
        assert_ne!(
            PlatformStatus::Connected,
            PlatformStatus::Error("x".to_owned())
        );
    }
}
