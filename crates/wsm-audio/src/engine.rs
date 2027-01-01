//! Engine lifecycle, configuration, and the control/audio command boundary.

use std::collections::{BTreeMap, VecDeque};
use std::fmt;

use wsm_core::{AudioFormat, DeviceId, RouteId};

use crate::AudioError;
use crate::thread::AudioThreadStats;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum EngineState {
    #[default]
    Stopped,
    Running,
    Faulted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineConfig {
    /// Internal mix format. All captured streams are converted to this format.
    pub format: AudioFormat,
    /// Requested buffer duration in milliseconds.
    pub buffer_ms: u32,
    /// Maximum number of routed applications captured at once.
    pub max_sources: usize,
    /// Maximum number of render endpoints fanned out at once.
    pub max_outputs: usize,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            format: AudioFormat::STUDIO_QUALITY,
            buffer_ms: 20,
            max_sources: 32,
            max_outputs: 8,
        }
    }
}

impl EngineConfig {
    pub fn validate(&self) -> Result<(), AudioError> {
        if !(5..=500).contains(&self.buffer_ms) {
            return Err(AudioError::InvalidConfig(
                "buffer_ms must be between 5 and 500",
            ));
        }
        if self.max_sources == 0 {
            return Err(AudioError::InvalidConfig("max_sources must be positive"));
        }
        if self.max_outputs == 0 {
            return Err(AudioError::InvalidConfig("max_outputs must be positive"));
        }
        Ok(())
    }
}

/// Why the engine could not apply one route command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteFailure {
    /// The engine has no capture or render resources left.
    Capacity,
    /// A destination endpoint could not be opened.
    OutputUnavailable,
    /// The capturable application process could not be opened.
    CaptureUnavailable,
    /// A command referenced a route that is not active.
    RouteNotFound,
    /// The platform cannot route audio at all.
    Unsupported,
    /// Any other engine failure.
    Other,
}

impl fmt::Display for RouteFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::Capacity => "the engine has reached its routing capacity",
            Self::OutputUnavailable => "the output device could not be opened",
            Self::CaptureUnavailable => "the application could not be captured",
            Self::RouteNotFound => "the route is not active in the engine",
            Self::Unsupported => "audio routing is unavailable on this platform",
            Self::Other => "the audio engine rejected the route",
        };
        formatter.write_str(message)
    }
}

/// A routing update delivered to the audio thread through the bounded command
/// channel.
///
/// `generation` is assigned by the controller and echoed back in route events.
/// The audio thread uses it to ignore stale commands, and the controller uses
/// it to reject stale confirmations.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EngineCommand {
    AddRoute {
        route: RouteId,
        generation: u64,
        application_process: u32,
        output: DeviceId,
        gain: f32,
    },
    RemoveRoute {
        route: RouteId,
        generation: u64,
    },
    SetRouteGain {
        route: RouteId,
        generation: u64,
        gain: f32,
    },
    SetOutputMuted {
        output: DeviceId,
        muted: bool,
    },
    Shutdown,
}

impl EngineCommand {
    /// Route affected by this command, if any.
    #[must_use]
    pub const fn route(&self) -> Option<RouteId> {
        match self {
            Self::AddRoute { route, .. }
            | Self::RemoveRoute { route, .. }
            | Self::SetRouteGain { route, .. } => Some(*route),
            Self::SetOutputMuted { .. } | Self::Shutdown => None,
        }
    }

    /// Generation tag carried by this command, if any.
    #[must_use]
    pub const fn generation(&self) -> Option<u64> {
        match self {
            Self::AddRoute { generation, .. }
            | Self::RemoveRoute { generation, .. }
            | Self::SetRouteGain { generation, .. } => Some(*generation),
            Self::SetOutputMuted { .. } | Self::Shutdown => None,
        }
    }
}

/// An event sent from the audio thread back to the control thread through the
/// bounded event channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineEvent {
    /// The audio thread initialized and started its deadline loop. `mmcss`
    /// reports whether real-time MMCSS registration succeeded.
    Started { mmcss: bool },
    /// State snapshot published after each rendered or silence cycle.
    Snapshot(AudioThreadStats),
    /// The thread woke too late, delivered a silence cycle, and reset its
    /// deadline so the next cycle recovers. The control thread logs this event.
    LateDeadline { cycle: u64, lateness_us: u64 },
    /// The thread exited its loop.
    Stopped,
    /// Capture and render for `route` are active at `generation`.
    RouteStarted { route: RouteId, generation: u64 },
    /// The route's gain or mute setting was applied at `generation`.
    RouteUpdated { route: RouteId, generation: u64 },
    /// Capture and render for `route` were released for `generation`.
    RouteStopped { route: RouteId, generation: u64 },
    /// The engine could not apply `route` for `generation`.
    RouteFailed {
        route: RouteId,
        generation: u64,
        failure: RouteFailure,
    },
}

/// Control boundary for the audio engine.
///
/// The controller only sends [`EngineCommand`] values and drains owned
/// [`EngineEvent`] values; it never touches audio threads or COM objects.
pub trait AudioEngine: Send {
    fn state(&self) -> EngineState;
    fn start(&mut self) -> Result<(), AudioError>;
    fn stop(&mut self) -> Result<(), AudioError>;

    /// Sends one routing command to the engine.
    ///
    /// The default implementation reports that the engine cannot accept
    /// commands so a partial engine remains constructible.
    fn send_command(&mut self, command: EngineCommand) -> Result<(), AudioError> {
        let _ = command;
        Err(AudioError::Unavailable("engine commands are not supported"))
    }

    /// Drains pending engine events without blocking.
    fn drain_events(&mut self) -> Vec<EngineEvent> {
        Vec::new()
    }
}

/// Route state tracked by the null engine.
#[derive(Debug, Clone, Copy, PartialEq)]
struct ActiveRoute {
    generation: u64,
    application_process: u32,
    output: DeviceId,
    gain: f32,
}

/// A no-op engine used by the UI shell and reconciler integration tests.
///
/// It performs no audio I/O but implements the full control contract:
/// commands confirm per route through the event queue with their generation
/// echoed, capacity failures become [`RouteFailure`] events, and stale
/// commands are ignored.
pub struct NullEngine {
    state: EngineState,
    config: EngineConfig,
    routes: BTreeMap<RouteId, ActiveRoute>,
    muted_outputs: BTreeMap<DeviceId, bool>,
    events: VecDeque<EngineEvent>,
    /// Optional capacity override used by failure-injection tests.
    fail_next_add: Option<RouteFailure>,
}

impl Default for NullEngine {
    fn default() -> Self {
        Self::new(EngineConfig::default())
    }
}

impl NullEngine {
    #[must_use]
    pub fn new(config: EngineConfig) -> Self {
        Self {
            state: EngineState::Stopped,
            config,
            routes: BTreeMap::new(),
            muted_outputs: BTreeMap::new(),
            events: VecDeque::new(),
            fail_next_add: None,
        }
    }

    #[must_use]
    pub const fn config(&self) -> &EngineConfig {
        &self.config
    }

    /// Makes the next accepted `AddRoute` fail with `failure`, for tests.
    pub fn fail_next_add(&mut self, failure: RouteFailure) {
        self.fail_next_add = Some(failure);
    }

    /// Effective gain currently applied to `route`.
    #[must_use]
    pub fn route_gain(&self, route: RouteId) -> Option<f32> {
        self.routes.get(&route).map(|active| active.gain)
    }

    /// Number of routes currently active in the engine.
    #[must_use]
    pub fn active_route_count(&self) -> usize {
        self.routes.len()
    }

    /// Mute flag currently applied to an output.
    #[must_use]
    pub fn output_muted(&self, output: DeviceId) -> bool {
        self.muted_outputs.get(&output).copied().unwrap_or(false)
    }

    #[must_use]
    pub fn is_route_active(&self, route: RouteId) -> bool {
        self.routes.contains_key(&route)
    }

    fn push_event(&mut self, event: EngineEvent) {
        // The null engine is driven by tests/UI threads with no bounded
        // channel; keep the queue from growing without bound if nobody drains.
        const MAX_QUEUED_EVENTS: usize = 4_096;
        if self.events.len() >= MAX_QUEUED_EVENTS {
            self.events.pop_front();
        }
        self.events.push_back(event);
    }

    fn apply_command(&mut self, command: EngineCommand) -> Result<(), AudioError> {
        if self.state != EngineState::Running {
            return Err(AudioError::Unavailable("audio engine is not running"));
        }

        match command {
            EngineCommand::Shutdown => {
                let routes: Vec<RouteId> = self.routes.keys().copied().collect();
                for route in routes {
                    if let Some(active) = self.routes.remove(&route) {
                        self.push_event(EngineEvent::RouteStopped {
                            route,
                            generation: active.generation,
                        });
                    }
                }
            }
            EngineCommand::AddRoute {
                route,
                generation,
                application_process,
                output,
                gain,
            } => {
                if let Some(active) = self.routes.get(&route)
                    && active.generation > generation
                {
                    // A late duplicate of an older command must not roll back
                    // newer applied state.
                    return Ok(());
                }
                let is_new = !self.routes.contains_key(&route);
                let active_outputs: std::collections::BTreeSet<DeviceId> =
                    self.routes.values().map(|active| active.output).collect();
                let needs_output_slot = !active_outputs.contains(&output);
                if is_new
                    && (self.routes.len() >= self.config.max_sources
                        || needs_output_slot && active_outputs.len() >= self.config.max_outputs)
                {
                    self.push_event(EngineEvent::RouteFailed {
                        route,
                        generation,
                        failure: RouteFailure::Capacity,
                    });
                    return Ok(());
                }
                if let Some(failure) = self.fail_next_add.take() {
                    self.push_event(EngineEvent::RouteFailed {
                        route,
                        generation,
                        failure,
                    });
                    return Ok(());
                }
                if application_process == 0 {
                    self.push_event(EngineEvent::RouteFailed {
                        route,
                        generation,
                        failure: RouteFailure::CaptureUnavailable,
                    });
                    return Ok(());
                }
                let gain = sanitize_gain(gain);
                self.routes.insert(
                    route,
                    ActiveRoute {
                        generation,
                        application_process,
                        output,
                        gain,
                    },
                );
                self.push_event(EngineEvent::RouteStarted { route, generation });
            }
            EngineCommand::RemoveRoute { route, generation } => {
                match self.routes.get(&route) {
                    Some(active) if active.generation > generation => {
                        // Stale remove for a superseded route generation.
                        return Ok(());
                    }
                    Some(_) => {
                        self.routes.remove(&route);
                        self.push_event(EngineEvent::RouteStopped { route, generation });
                    }
                    None => {
                        // Removal is idempotent: confirm it even when already
                        // absent so a reconciler can converge after a restart.
                        self.push_event(EngineEvent::RouteStopped { route, generation });
                    }
                }
            }
            EngineCommand::SetRouteGain {
                route,
                generation,
                gain,
            } => match self.routes.get_mut(&route) {
                Some(active) if active.generation <= generation => {
                    active.gain = sanitize_gain(gain);
                    self.push_event(EngineEvent::RouteUpdated { route, generation });
                }
                Some(_) => {}
                None => {
                    self.push_event(EngineEvent::RouteFailed {
                        route,
                        generation,
                        failure: RouteFailure::RouteNotFound,
                    });
                }
            },
            EngineCommand::SetOutputMuted { output, muted } => {
                self.muted_outputs.insert(output, muted);
            }
        }

        Ok(())
    }
}

impl AudioEngine for NullEngine {
    fn state(&self) -> EngineState {
        self.state
    }

    fn start(&mut self) -> Result<(), AudioError> {
        self.config.validate()?;
        self.state = EngineState::Running;
        tracing::info!("null audio engine started");
        Ok(())
    }

    fn stop(&mut self) -> Result<(), AudioError> {
        self.routes.clear();
        self.events.clear();
        self.state = EngineState::Stopped;
        tracing::info!("null audio engine stopped");
        Ok(())
    }

    fn send_command(&mut self, command: EngineCommand) -> Result<(), AudioError> {
        self.apply_command(command)
    }

    fn drain_events(&mut self) -> Vec<EngineEvent> {
        self.events.drain(..).collect()
    }
}

fn sanitize_gain(gain: f32) -> f32 {
    if gain.is_finite() {
        gain.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AudioEngine, EngineCommand, EngineConfig, EngineEvent, EngineState, NullEngine,
        RouteFailure,
    };
    use wsm_core::{DeviceId, RouteId};

    fn add(route: u64, generation: u64) -> EngineCommand {
        EngineCommand::AddRoute {
            route: RouteId::new(route),
            generation,
            application_process: 42,
            output: DeviceId::new(7),
            gain: 1.0,
        }
    }

    #[test]
    fn null_engine_tracks_lifecycle() {
        let mut engine = NullEngine::default();
        assert_eq!(engine.state(), EngineState::Stopped);
        engine.start().unwrap();
        assert_eq!(engine.state(), EngineState::Running);
        engine.stop().unwrap();
        assert_eq!(engine.state(), EngineState::Stopped);
    }

    #[test]
    fn rejects_invalid_buffer_sizes() {
        let config = EngineConfig {
            buffer_ms: 1,
            ..EngineConfig::default()
        };
        assert!(config.validate().is_err());
    }

    #[test]
    fn commands_confirm_per_route_with_generation() {
        let mut engine = NullEngine::default();
        engine.start().unwrap();
        engine.send_command(add(1, 10)).unwrap();
        engine
            .send_command(EngineCommand::SetRouteGain {
                route: RouteId::new(1),
                generation: 11,
                gain: 0.25,
            })
            .unwrap();

        assert!(engine.is_route_active(RouteId::new(1)));
        assert_eq!(engine.route_gain(RouteId::new(1)), Some(0.25));
        assert_eq!(
            engine.drain_events(),
            vec![
                EngineEvent::RouteStarted {
                    route: RouteId::new(1),
                    generation: 10
                },
                EngineEvent::RouteUpdated {
                    route: RouteId::new(1),
                    generation: 11
                }
            ]
        );

        engine
            .send_command(EngineCommand::RemoveRoute {
                route: RouteId::new(1),
                generation: 12,
            })
            .unwrap();
        assert!(!engine.is_route_active(RouteId::new(1)));
        assert_eq!(
            engine.drain_events(),
            vec![EngineEvent::RouteStopped {
                route: RouteId::new(1),
                generation: 12
            }]
        );
    }

    #[test]
    fn stale_commands_do_not_roll_back_newer_state() {
        let mut engine = NullEngine::default();
        engine.start().unwrap();
        engine.send_command(add(1, 20)).unwrap();
        engine.drain_events();

        engine.send_command(add(1, 10)).unwrap();
        engine
            .send_command(EngineCommand::RemoveRoute {
                route: RouteId::new(1),
                generation: 10,
            })
            .unwrap();
        assert!(engine.is_route_active(RouteId::new(1)));
        assert!(engine.drain_events().is_empty());
    }

    #[test]
    fn capacity_failure_is_reported_per_route() {
        let config = EngineConfig {
            max_sources: 1,
            ..EngineConfig::default()
        };
        let mut engine = NullEngine::new(config);
        engine.start().unwrap();
        engine.send_command(add(1, 1)).unwrap();
        engine.send_command(add(2, 2)).unwrap();
        let events = engine.drain_events();
        assert!(events.contains(&EngineEvent::RouteStarted {
            route: RouteId::new(1),
            generation: 1
        }));
        assert!(events.contains(&EngineEvent::RouteFailed {
            route: RouteId::new(2),
            generation: 2,
            failure: RouteFailure::Capacity
        }));
        assert!(!engine.is_route_active(RouteId::new(2)));
    }

    #[test]
    fn commands_require_a_running_engine() {
        let mut engine = NullEngine::default();
        assert!(engine.send_command(add(1, 1)).is_err());
    }

    #[test]
    fn failing_add_does_not_activate_route() {
        let mut engine = NullEngine::default();
        engine.start().unwrap();
        engine.fail_next_add(RouteFailure::OutputUnavailable);
        engine.send_command(add(1, 1)).unwrap();
        assert!(!engine.is_route_active(RouteId::new(1)));
        assert_eq!(
            engine.drain_events(),
            vec![EngineEvent::RouteFailed {
                route: RouteId::new(1),
                generation: 1,
                failure: RouteFailure::OutputUnavailable
            }]
        );
    }
}
