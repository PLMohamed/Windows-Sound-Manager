//! Deterministic fixture data for UI screenshots on machines without audio
//! hardware.
//!
//! GitHub's Windows runners expose no audio endpoints or sessions, so the live
//! screens are empty there. The `--preview <devices|applications>` switch
//! swaps the platform worker for the fixed snapshot below. It is never used in
//! normal runs and never touches COM or WASAPI.

use std::path::PathBuf;

use wsm_core::{
    AppIdentity, ApplicationId, AudioApplication, AudioDevice, AudioFormat, AudioSession,
    DeviceCapabilities, DeviceDirection, DeviceId, DeviceKind, DeviceState, MuteState, ProcessId,
    SessionId, SessionState, Volume,
};

/// Which screen a preview run should open on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewView {
    Devices,
    Applications,
    Routing,
}

impl PreviewView {
    /// Parses `--preview [devices|applications]` from command-line arguments.
    ///
    /// A bare `--preview` defaults to the Devices screen. Unknown section
    /// names also fall back to Devices rather than failing the screenshot run.
    #[must_use]
    pub fn from_args(args: impl IntoIterator<Item = String>) -> Option<Self> {
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            if arg != "--preview" {
                continue;
            }
            return Some(match args.next().as_deref() {
                Some("applications" | "apps") => Self::Applications,
                Some("routing" | "routes") => Self::Routing,
                _ => Self::Devices,
            });
        }
        None
    }
}

/// The snapshot shown by preview mode.
pub struct Fixtures {
    pub devices: Vec<AudioDevice>,
    pub applications: Vec<AudioApplication>,
    pub sessions: Vec<AudioSession>,
}

/// Builds the fixed preview snapshot.
#[must_use]
pub fn fixtures() -> Fixtures {
    let speakers = device(
        1,
        "Speakers (Realtek USB Audio)",
        DeviceKind::Speakers,
        DeviceDirection::Render,
        true,
        AudioFormat::STUDIO_QUALITY,
        0.68,
        MuteState::Unmuted,
    );
    let headphones = device(
        2,
        "Headphones (WH-1000XM5)",
        DeviceKind::Bluetooth,
        DeviceDirection::Render,
        false,
        AudioFormat::CD_QUALITY,
        0.45,
        MuteState::Unmuted,
    );
    let monitor = device(
        3,
        "HDMI (LG UltraFine)",
        DeviceKind::Hdmi,
        DeviceDirection::Render,
        false,
        AudioFormat::STUDIO_QUALITY,
        0.35,
        MuteState::Muted,
    );
    let microphone = device(
        4,
        "Microphone (Blue Yeti)",
        DeviceKind::Usb,
        DeviceDirection::Capture,
        true,
        AudioFormat::new(48_000, 1, 16).unwrap_or(AudioFormat::CD_QUALITY),
        0.8,
        MuteState::Unmuted,
    );

    let spotify = application(
        101,
        4100,
        "Spotify",
        r"C:\Program Files\Spotify\Spotify.exe",
    );
    let chrome = application(
        102,
        5200,
        "Google Chrome",
        r"C:\Program Files\Google\Chrome\Application\chrome.exe",
    );
    let discord = application(
        103,
        6300,
        "Discord",
        r"C:\Users\user\AppData\Local\Discord\Discord.exe",
    );

    let sessions = vec![
        session(
            1001,
            spotify.id,
            speakers.id,
            4100,
            SessionState::Active,
            0.72,
            MuteState::Unmuted,
        ),
        session(
            1002,
            chrome.id,
            speakers.id,
            5200,
            SessionState::Active,
            0.45,
            MuteState::Unmuted,
        ),
        session(
            1003,
            chrome.id,
            headphones.id,
            5200,
            SessionState::Active,
            0.45,
            MuteState::Unmuted,
        ),
        session(
            1004,
            discord.id,
            headphones.id,
            6300,
            SessionState::Active,
            0.55,
            MuteState::Unmuted,
        ),
    ];

    Fixtures {
        devices: vec![speakers, headphones, monitor, microphone],
        applications: vec![spotify, chrome, discord],
        sessions,
    }
}

#[allow(clippy::too_many_arguments)]
fn device(
    id: u64,
    name: &str,
    kind: DeviceKind,
    direction: DeviceDirection,
    is_default: bool,
    format: AudioFormat,
    volume: f32,
    muted: MuteState,
) -> AudioDevice {
    AudioDevice {
        id: DeviceId::new(id),
        name: name.to_owned(),
        kind,
        direction,
        state: DeviceState::Active,
        is_default,
        format,
        capabilities: DeviceCapabilities::default(),
        volume: Volume::clamped(volume),
        muted,
    }
}

fn application(id: u64, process_id: u32, name: &str, path: &str) -> AudioApplication {
    AudioApplication {
        id: ApplicationId::new(id),
        process_id: ProcessId::new(process_id),
        identity: AppIdentity::Executable {
            name: name.to_owned(),
            path: PathBuf::from(path),
        },
        is_system: false,
        icon_key: None,
    }
}

fn session(
    id: u64,
    application_id: ApplicationId,
    device_id: DeviceId,
    process_id: u32,
    state: SessionState,
    volume: f32,
    mute: MuteState,
) -> AudioSession {
    let key = format!("preview-session-{id}");
    AudioSession {
        id: SessionId::new(id),
        application_id,
        device_id,
        state,
        volume: Volume::clamped(volume),
        mute,
        process_id: ProcessId::new(process_id),
        session_identifier: key.clone(),
        instance_id: key,
        is_system: false,
    }
}

#[cfg(test)]
mod tests {
    use super::{PreviewView, fixtures};

    #[test]
    fn parses_preview_arguments() {
        assert_eq!(PreviewView::from_args(Vec::new()), None);
        assert_eq!(
            PreviewView::from_args(vec!["--preview".to_owned()]),
            Some(PreviewView::Devices)
        );
        assert_eq!(
            PreviewView::from_args(vec!["--preview".to_owned(), "applications".to_owned()]),
            Some(PreviewView::Applications)
        );
        assert_eq!(
            PreviewView::from_args(vec!["--preview".to_owned(), "apps".to_owned()]),
            Some(PreviewView::Applications)
        );
        assert_eq!(
            PreviewView::from_args(vec!["--preview".to_owned(), "routing".to_owned()]),
            Some(PreviewView::Routing)
        );
        assert_eq!(
            PreviewView::from_args(vec!["--preview".to_owned(), "unknown".to_owned()]),
            Some(PreviewView::Devices)
        );
    }

    #[test]
    fn fixtures_reference_existing_devices_and_applications() {
        let fixtures = fixtures();
        assert_eq!(fixtures.devices.len(), 4);
        assert_eq!(fixtures.applications.len(), 3);
        assert_eq!(fixtures.sessions.len(), 4);
        for session in &fixtures.sessions {
            assert!(
                fixtures
                    .devices
                    .iter()
                    .any(|device| device.id == session.device_id)
            );
            assert!(
                fixtures
                    .applications
                    .iter()
                    .any(|application| application.id == session.application_id)
            );
        }
    }
}
