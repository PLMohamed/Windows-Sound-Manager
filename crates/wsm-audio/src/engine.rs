//! Engine lifecycle and configuration.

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

/// A routing update delivered to the audio thread through the bounded command
/// channel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EngineCommand {
    AddRoute {
        route: RouteId,
        application_process: u32,
        output: DeviceId,
        gain: f32,
    },
    RemoveRoute(RouteId),
    SetRouteGain {
        route: RouteId,
        gain: f32,
    },
    SetOutputMuted {
        output: DeviceId,
        muted: bool,
    },
    Shutdown,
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
    /// The audio thread exited its loop.
    Stopped,
}

pub trait AudioEngine: Send {
    fn state(&self) -> EngineState;
    fn start(&mut self) -> Result<(), AudioError>;
    fn stop(&mut self) -> Result<(), AudioError>;
}

/// A no-op engine used by the UI shell and tests before WASAPI is wired.
#[derive(Debug, Default)]
pub struct NullEngine {
    state: EngineState,
    config: EngineConfig,
}

impl NullEngine {
    #[must_use]
    pub fn new(config: EngineConfig) -> Self {
        Self {
            state: EngineState::Stopped,
            config,
        }
    }

    #[must_use]
    pub const fn config(&self) -> &EngineConfig {
        &self.config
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
        self.state = EngineState::Stopped;
        tracing::info!("null audio engine stopped");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{AudioEngine, EngineConfig, EngineState, NullEngine};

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
}
