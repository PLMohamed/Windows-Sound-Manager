//! Aggregation of audio sessions into one row per application.
//!
//! Windows gives every stream its own audio session, so a browser with two
//! tabs or a game with a voice chat client can surface several sessions for
//! one executable. The view shows one row per application; these pure helpers
//! combine the session values into the aggregate the UI displays and the
//! worker writes back to every session.

use wsm_core::{ApplicationId, AudioApplication, AudioDevice, AudioSession, MuteState, Volume};

/// Two session volumes are treated as mixed when they differ by more than
/// half a percentage point, which is below what the UI can show or hear.
const MIXED_VOLUME_EPSILON: f32 = 0.005;

/// Aggregated live control state for one application.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ApplicationLevels {
    /// Highest session volume. Keeping the slider on the loudest session means
    /// lowering it always lowers every session the user can hear.
    pub volume: Volume,
    /// True when the application's sessions disagree on volume.
    pub mixed_volume: bool,
    /// True only when every session is muted.
    pub muted: bool,
    /// True when some, but not all, sessions are muted.
    pub mixed_mute: bool,
}

impl ApplicationLevels {
    /// Combines the sessions of one application, or `None` when it has none.
    #[must_use]
    pub fn from_sessions<'a>(sessions: impl IntoIterator<Item = &'a AudioSession>) -> Option<Self> {
        let sessions: Vec<&AudioSession> = sessions.into_iter().collect();
        let first = *sessions.first()?;

        let mut volume = first.volume;
        let mut mixed_volume = false;
        let mut muted_count = 0usize;
        for session in &sessions {
            if session.volume.value() > volume.value() {
                volume = session.volume;
            }
            if (session.volume.value() - first.volume.value()).abs() > MIXED_VOLUME_EPSILON {
                mixed_volume = true;
            }
            if session.mute == MuteState::Muted {
                muted_count += 1;
            }
        }

        Some(Self {
            volume,
            mixed_volume,
            muted: muted_count == sessions.len(),
            mixed_mute: muted_count > 0 && muted_count < sessions.len(),
        })
    }

    /// Applies a value the user just chose before Windows confirms it, so the
    /// slider stays where it was dragged.
    #[must_use]
    fn with_override(mut self, volume: Volume) -> Self {
        self.volume = volume;
        self.mixed_volume = false;
        self
    }
}

/// One row of the applications view.
#[derive(Debug, Clone, PartialEq)]
pub struct ApplicationRow<'a> {
    pub application: &'a AudioApplication,
    pub levels: ApplicationLevels,
    /// Number of live sessions owned by the application.
    pub session_count: usize,
    /// Sessions currently producing audio.
    pub active_sessions: usize,
    /// Unique endpoints the application currently plays through, in session
    /// order.
    pub endpoints: Vec<&'a AudioDevice>,
}

impl ApplicationRow<'_> {
    /// Short endpoint summary for the row metadata.
    #[must_use]
    pub fn endpoint_label(&self) -> String {
        match self.endpoints.as_slice() {
            [] => "No active endpoint".to_owned(),
            [only] => only.name.clone(),
            [first, rest @ ..] => format!("{} +{}", first.name, rest.len()),
        }
    }
}

/// Filters and aggregates the application list for the view.
///
/// `query` matches application display names case-insensitively; an empty or
/// whitespace-only query keeps everything. `overrides` holds pending values
/// for applications whose writes have not been confirmed yet.
#[must_use]
pub fn summarize<'a>(
    applications: &'a [AudioApplication],
    sessions: &'a [AudioSession],
    devices: &'a [AudioDevice],
    query: &str,
    overrides: &[(ApplicationId, Volume)],
) -> Vec<ApplicationRow<'a>> {
    let needle = query.trim().to_lowercase();

    let mut rows = Vec::new();
    for application in applications {
        if !needle.is_empty()
            && !application
                .identity
                .display_name()
                .to_lowercase()
                .contains(&needle)
        {
            continue;
        }

        let Some(levels) = ApplicationLevels::from_sessions(
            sessions
                .iter()
                .filter(|session| session.application_id == application.id),
        ) else {
            continue;
        };

        let levels = match overrides
            .iter()
            .find(|(id, _)| *id == application.id)
            .map(|(_, volume)| *volume)
        {
            Some(volume) => levels.with_override(volume),
            None => levels,
        };

        let own_sessions: Vec<&AudioSession> = sessions
            .iter()
            .filter(|session| session.application_id == application.id)
            .collect();
        let active_sessions = own_sessions
            .iter()
            .filter(|session| session.is_active())
            .count();

        let mut endpoints: Vec<&AudioDevice> = Vec::new();
        for session in &own_sessions {
            if endpoints
                .iter()
                .any(|device| device.id == session.device_id)
            {
                continue;
            }
            if let Some(device) = devices.iter().find(|device| device.id == session.device_id) {
                endpoints.push(device);
            }
        }

        rows.push(ApplicationRow {
            application,
            levels,
            session_count: own_sessions.len(),
            active_sessions,
            endpoints,
        });
    }

    rows.sort_by_cached_key(|row| {
        (
            row.application.identity.display_name().to_lowercase(),
            row.application.id,
        )
    });
    rows
}

#[cfg(test)]
mod tests {
    use super::{ApplicationLevels, summarize};
    use std::path::PathBuf;
    use wsm_core::{
        AppIdentity, ApplicationId, AudioApplication, AudioDevice, AudioFormat, AudioSession,
        DeviceCapabilities, DeviceDirection, DeviceId, DeviceKind, DeviceState, MuteState,
        ProcessId, SessionId, SessionState, Volume,
    };

    fn application(id: u64, name: &str) -> AudioApplication {
        AudioApplication {
            id: ApplicationId::new(id),
            process_id: ProcessId::new(10),
            identity: AppIdentity::Executable {
                name: name.to_owned(),
                path: PathBuf::from("C:/Program Files/Example/example.exe"),
            },
            is_system: false,
            icon_key: None,
        }
    }

    fn session(id: u64, application: u64, device: u64, volume: f32, muted: bool) -> AudioSession {
        AudioSession {
            id: SessionId::new(id),
            application_id: ApplicationId::new(application),
            device_id: DeviceId::new(device),
            state: SessionState::Active,
            volume: Volume::clamped(volume),
            mute: if muted {
                MuteState::Muted
            } else {
                MuteState::Unmuted
            },
            process_id: ProcessId::new(10),
            session_identifier: format!("session-{id}"),
            instance_id: format!("instance-{id}"),
            is_system: false,
        }
    }

    fn device(id: u64, name: &str) -> AudioDevice {
        AudioDevice {
            id: DeviceId::new(id),
            name: name.to_owned(),
            kind: DeviceKind::Speakers,
            direction: DeviceDirection::Render,
            state: DeviceState::Active,
            is_default: false,
            format: AudioFormat::STUDIO_QUALITY,
            capabilities: DeviceCapabilities::default(),
            volume: Volume::UNITY,
            muted: MuteState::Unmuted,
        }
    }

    #[test]
    fn aggregates_volume_and_mute_across_sessions() {
        let sessions = [session(1, 7, 1, 0.4, false), session(2, 7, 1, 0.8, true)];
        let levels = ApplicationLevels::from_sessions(sessions.iter()).expect("levels");

        assert_eq!(levels.volume, Volume::clamped(0.8));
        assert!(levels.mixed_volume);
        assert!(!levels.muted);
        assert!(levels.mixed_mute);

        let muted = [session(1, 7, 1, 0.5, true), session(2, 7, 1, 0.5, true)];
        let levels = ApplicationLevels::from_sessions(muted.iter()).expect("levels");
        assert!(!levels.mixed_volume);
        assert!(levels.muted);
        assert!(!levels.mixed_mute);

        assert!(ApplicationLevels::from_sessions(std::iter::empty()).is_none());
    }

    #[test]
    fn summarize_filters_by_name_and_ignores_case() {
        let applications = [application(1, "Spotify"), application(2, "Discord")];
        let sessions = [session(1, 1, 1, 1.0, false), session(2, 2, 1, 1.0, false)];
        let devices = [device(1, "Speakers")];

        let rows = summarize(&applications, &sessions, &devices, "  spot ", &[]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].application.id, ApplicationId::new(1));

        let all = summarize(&applications, &sessions, &devices, "", &[]);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].application.identity.display_name(), "Discord");
    }

    #[test]
    fn summarize_combines_sessions_and_unique_endpoints() {
        let applications = [application(1, "Browser")];
        let sessions = [
            session(1, 1, 1, 0.5, false),
            session(2, 1, 1, 0.5, false),
            session(3, 1, 2, 0.5, false),
        ];
        let devices = [device(1, "Speakers"), device(2, "Headphones")];

        let rows = summarize(&applications, &sessions, &devices, "", &[]);
        assert_eq!(rows.len(), 1);
        let row = &rows[0];
        assert_eq!(row.session_count, 3);
        assert_eq!(row.active_sessions, 3);
        assert_eq!(row.endpoints.len(), 2);
        assert_eq!(row.endpoint_label(), "Speakers +1");

        let overridden = summarize(
            &applications,
            &sessions,
            &devices,
            "",
            &[(ApplicationId::new(1), Volume::clamped(0.25))],
        );
        assert_eq!(overridden[0].levels.volume, Volume::clamped(0.25));
        assert!(!overridden[0].levels.mixed_volume);
    }

    #[test]
    fn applications_without_sessions_are_hidden() {
        let applications = [application(1, "Silent")];
        let rows = summarize(&applications, &[], &[], "", &[]);
        assert!(rows.is_empty());
    }
}
