//! Original-session handoff bookkeeping.
//!
//! While a route is active the application's original Windows session is muted
//! so the user hears the software-routed output once. The book tracks the mute
//! state each session had before it was muted, plus which applications have an
//! in-flight mute request, so the controller restores the exact previous state
//! when routing stops and can crash-recover from the persisted records.

use std::collections::{BTreeMap, BTreeSet};

use wsm_core::{ApplicationId, AudioSession, SessionId};
use wsm_store::RecordedSessionMute;

/// One platform action requested by the handoff book.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandoffAction {
    /// Mute every live session of the application, recording originals.
    MuteApplication(ApplicationId),
    /// Restore one session to its original mute state.
    RestoreSession { session: SessionId, muted: bool },
}

/// Tracks recorded handoffs and outstanding mute requests.
#[derive(Debug, Default)]
pub struct HandoffBook {
    records: Vec<RecordedSessionMute>,
    pending_mute: BTreeSet<ApplicationId>,
}

impl HandoffBook {
    /// Creates a book from records loaded from disk.
    #[must_use]
    pub fn from_records(records: Vec<RecordedSessionMute>) -> Self {
        Self {
            records,
            pending_mute: BTreeSet::new(),
        }
    }

    /// Current records that must be persisted so a crash can be recovered.
    #[must_use]
    pub fn records(&self) -> &[RecordedSessionMute] {
        &self.records
    }

    /// Restores sessions left muted by a previous run.
    ///
    /// Sessions that no longer exist are dropped; live sessions whose original
    /// state was recorded are restored with commands. Returns the restore
    /// actions plus whether the persisted records changed.
    pub fn recover_on_startup(&mut self, sessions: &[AudioSession]) -> (Vec<HandoffAction>, bool) {
        if self.records.is_empty() {
            return (Vec::new(), false);
        }
        let live: BTreeSet<SessionId> = sessions.iter().map(|session| session.id).collect();
        let mut actions = Vec::new();
        for record in &self.records {
            if live.contains(&record.session) {
                actions.push(HandoffAction::RestoreSession {
                    session: record.session,
                    muted: record.muted,
                });
            }
        }
        self.records.clear();
        (actions, true)
    }

    /// Converges handoff state with which applications should be muted.
    ///
    /// Applications that became desired get one mute request; applications
    /// that no longer need to be muted have their recorded sessions restored.
    /// Records for sessions that disappeared are dropped without commands.
    pub fn plan(
        &mut self,
        desired_muted: &BTreeSet<ApplicationId>,
        existing_applications: &BTreeSet<ApplicationId>,
        sessions: &[AudioSession],
    ) -> (Vec<HandoffAction>, bool) {
        let live_sessions: BTreeSet<SessionId> =
            sessions.iter().map(|session| session.id).collect();
        let mut changed = false;
        let before = self.records.len();
        self.records
            .retain(|record| live_sessions.contains(&record.session));
        if self.records.len() != before {
            changed = true;
        }

        let mut actions = Vec::new();
        let mut grouped: BTreeMap<ApplicationId, Vec<RecordedSessionMute>> = BTreeMap::new();
        for record in &self.records {
            grouped.entry(record.application).or_default().push(*record);
        }

        let mut restored_apps = Vec::new();
        for (application, records) in &grouped {
            let still_desired =
                desired_muted.contains(application) && existing_applications.contains(application);
            if still_desired {
                continue;
            }
            if existing_applications.contains(application) {
                for record in records {
                    actions.push(HandoffAction::RestoreSession {
                        session: record.session,
                        muted: record.muted,
                    });
                }
            }
            restored_apps.push(*application);
            changed = true;
        }
        if !restored_apps.is_empty() {
            self.records
                .retain(|record| !restored_apps.contains(&record.application));
        }

        for application in desired_muted {
            if !existing_applications.contains(application) {
                continue;
            }
            let has_live_session = sessions
                .iter()
                .any(|session| session.application_id == *application && !session.is_system);
            if !has_live_session {
                continue;
            }
            let has_records = self
                .records
                .iter()
                .any(|record| record.application == *application);
            if has_records || self.pending_mute.contains(application) {
                continue;
            }
            self.pending_mute.insert(*application);
            actions.push(HandoffAction::MuteApplication(*application));
        }

        (actions, changed)
    }

    /// Applies a successful mute confirmation from the platform worker.
    ///
    /// If routing stopped while the request was in flight, the original states
    /// are returned as restore actions instead of being stored.
    pub fn on_mute_result(
        &mut self,
        application: ApplicationId,
        records: Vec<RecordedSessionMute>,
        still_desired: bool,
    ) -> (Vec<HandoffAction>, bool) {
        self.pending_mute.remove(&application);
        if still_desired {
            let changed = !records.is_empty();
            self.records
                .retain(|record| record.application != application);
            self.records.extend(records);
            (Vec::new(), changed)
        } else {
            let actions = records
                .iter()
                .map(|record| HandoffAction::RestoreSession {
                    session: record.session,
                    muted: record.muted,
                })
                .collect();
            let changed = self
                .records
                .iter()
                .any(|record| record.application == application);
            self.records
                .retain(|record| record.application != application);
            (actions, changed)
        }
    }

    /// Clears a failed mute request so a later state change can retry.
    pub fn on_mute_failed(&mut self, application: ApplicationId) {
        self.pending_mute.remove(&application);
    }

    /// Clears a request whose command could not be delivered.
    pub fn cancel_mute_request(&mut self, application: ApplicationId) {
        self.pending_mute.remove(&application);
    }
}

#[cfg(test)]
mod tests {
    use super::{HandoffAction, HandoffBook};
    use std::collections::BTreeSet;
    use wsm_core::{
        ApplicationId, AudioSession, DeviceId, MuteState, ProcessId, SessionId, SessionState,
        Volume,
    };
    use wsm_store::RecordedSessionMute;

    fn session(id: u64, application: u64) -> AudioSession {
        AudioSession {
            id: SessionId::new(id),
            application_id: ApplicationId::new(application),
            device_id: DeviceId::new(1),
            state: SessionState::Active,
            volume: Volume::UNITY,
            mute: MuteState::Unmuted,
            process_id: ProcessId::new(10),
            session_identifier: format!("session-{id}"),
            instance_id: format!("instance-{id}"),
            is_system: false,
        }
    }

    #[test]
    fn mutes_once_and_restores_exact_original_states() {
        let mut book = HandoffBook::default();
        let app = ApplicationId::new(1);
        let desired: BTreeSet<ApplicationId> = [app].into_iter().collect();
        let existing: BTreeSet<ApplicationId> = [app].into_iter().collect();
        let sessions = [session(10, 1), session(11, 1)];

        let (actions, changed) = book.plan(&desired, &existing, &sessions);
        assert!(!changed);
        assert_eq!(actions, vec![HandoffAction::MuteApplication(app)]);

        // A second tick while the request is pending does not repeat it.
        assert!(book.plan(&desired, &existing, &sessions).0.is_empty());

        let records = vec![
            RecordedSessionMute {
                application: app,
                session: SessionId::new(10),
                muted: false,
            },
            RecordedSessionMute {
                application: app,
                session: SessionId::new(11),
                muted: true,
            },
        ];
        let (actions, changed) = book.on_mute_result(app, records.clone(), true);
        assert!(actions.is_empty());
        assert!(changed);
        assert_eq!(book.records(), records.as_slice());

        // Once active, no further commands are planned.
        assert!(book.plan(&desired, &existing, &sessions).0.is_empty());

        // Removing routing restores each session to its own original state.
        let desired = BTreeSet::new();
        let (actions, changed) = book.plan(&desired, &existing, &sessions);
        assert!(changed);
        assert_eq!(
            actions,
            vec![
                HandoffAction::RestoreSession {
                    session: SessionId::new(10),
                    muted: false,
                },
                HandoffAction::RestoreSession {
                    session: SessionId::new(11),
                    muted: true,
                },
            ]
        );
        assert!(book.records().is_empty());
    }

    #[test]
    fn result_arriving_after_route_removal_restores_immediately() {
        let mut book = HandoffBook::default();
        let app = ApplicationId::new(1);
        let records = vec![RecordedSessionMute {
            application: app,
            session: SessionId::new(10),
            muted: false,
        }];
        let (actions, _) = book.on_mute_result(app, records, false);
        assert_eq!(
            actions,
            vec![HandoffAction::RestoreSession {
                session: SessionId::new(10),
                muted: false,
            }]
        );
        assert!(book.records().is_empty());
    }

    #[test]
    fn startup_recovery_restores_live_sessions_and_drops_vanished_ones() {
        let records = vec![
            RecordedSessionMute {
                application: ApplicationId::new(1),
                session: SessionId::new(10),
                muted: false,
            },
            RecordedSessionMute {
                application: ApplicationId::new(1),
                session: SessionId::new(99),
                muted: false,
            },
        ];
        let mut book = HandoffBook::from_records(records);
        let (actions, changed) = book.recover_on_startup(&[session(10, 1)]);
        assert!(changed);
        assert_eq!(
            actions,
            vec![HandoffAction::RestoreSession {
                session: SessionId::new(10),
                muted: false,
            }]
        );
        assert!(book.records().is_empty());
    }

    #[test]
    fn vanished_sessions_are_pruned_without_commands() {
        let records = vec![RecordedSessionMute {
            application: ApplicationId::new(1),
            session: SessionId::new(10),
            muted: false,
        }];
        let mut book = HandoffBook::from_records(records);
        let desired: BTreeSet<ApplicationId> = [ApplicationId::new(1)].into_iter().collect();
        let existing: BTreeSet<ApplicationId> = [ApplicationId::new(1)].into_iter().collect();

        let (actions, changed) = book.plan(&desired, &existing, &[]);
        assert!(actions.is_empty());
        assert!(changed);
        assert!(book.records().is_empty());
    }

    #[test]
    fn failed_request_can_be_retried_on_next_plan() {
        let mut book = HandoffBook::default();
        let app = ApplicationId::new(1);
        let desired: BTreeSet<ApplicationId> = [app].into_iter().collect();
        let existing: BTreeSet<ApplicationId> = [app].into_iter().collect();
        let sessions = [session(10, 1)];

        let (actions, _) = book.plan(&desired, &existing, &sessions);
        assert_eq!(actions, vec![HandoffAction::MuteApplication(app)]);
        book.on_mute_failed(app);
        let (actions, _) = book.plan(&desired, &existing, &sessions);
        assert_eq!(actions, vec![HandoffAction::MuteApplication(app)]);
    }
}
