//! Concrete Windows routing engine built on the capture, ring, render and
//! output primitives.
//!
//! The control side keeps the [`AudioEngine`] boundary non-blocking: engine
//! commands are queued to a dedicated worker thread that owns capture sources
//! and render outputs, so opening or stopping a WASAPI client never blocks the
//! UI thread. Each active route captures its application process tree with
//! WASAPI process loopback and feeds one render endpoint through a primed
//! output ring. The capture callback only writes into the preallocated
//! lock-free ring; gain, clock-drift correction, soft limiting and endpoint
//! fault isolation all run on the existing render path.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use wsm_core::{DeviceId, ProcessId, RouteId};

use crate::capture::{CaptureOptions, CapturePacket, CaptureSource};
use crate::engine::{
    AudioEngine, EngineCommand, EngineConfig, EngineEvent, EngineState, RouteFailure,
};
use crate::error::AudioError;
use crate::format::INTERNAL_CHANNELS;
use crate::output::{DEFAULT_TARGET_FILL_FRAMES, Output, OutputConfig, create_output};

/// How often the worker checks capture and render health while idle.
const HEALTH_POLL_INTERVAL: Duration = Duration::from_millis(20);

struct RunningRoute {
    generation: u64,
    output_id: DeviceId,
    gain: f32,
    output: Output,
    capture: CaptureSource,
}

impl RunningRoute {
    fn stop(&mut self) {
        let _ = self.capture.stop();
        let _ = self.output.stop();
    }
}

struct Worker {
    config: EngineConfig,
    routes: BTreeMap<RouteId, RunningRoute>,
    muted_outputs: BTreeMap<DeviceId, bool>,
    events: Sender<EngineEvent>,
    /// Preallocated silence used to prime each output ring so the first render
    /// callbacks do not underrun while capture packets arrive.
    silence: Vec<f32>,
}

impl Worker {
    fn new(config: EngineConfig, events: Sender<EngineEvent>) -> Self {
        let silence = vec![0.0; DEFAULT_TARGET_FILL_FRAMES * usize::from(INTERNAL_CHANNELS)];
        Self {
            config,
            routes: BTreeMap::new(),
            muted_outputs: BTreeMap::new(),
            events,
            silence,
        }
    }

    fn push_event(&self, event: EngineEvent) {
        let _ = self.events.send(event);
    }

    fn effective_gain(&self, output: DeviceId, gain: f32) -> f32 {
        if self.muted_outputs.get(&output).copied().unwrap_or(false) {
            0.0
        } else {
            sanitize_gain(gain)
        }
    }

    fn start_route(
        &self,
        generation: u64,
        application_process: u32,
        output: DeviceId,
        gain: f32,
    ) -> Result<RunningRoute, RouteFailure> {
        let effective = self.effective_gain(output, gain);
        let output_config = OutputConfig {
            device: output,
            buffer_ms: self.config.buffer_ms,
            initial_gain: effective,
            ..OutputConfig::default()
        };
        let (mut output_handle, source) =
            create_output(output_config).map_err(|_| RouteFailure::Other)?;
        let Some(mut feed) = output_handle.take_feed() else {
            return Err(RouteFailure::OutputUnavailable);
        };

        // Prefill the ring with a target's worth of silence before capture and
        // render start, so both sides have enough cushion to absorb packet
        // jitter and endpoint startup latency from the very first callback.
        let prime_frames = DEFAULT_TARGET_FILL_FRAMES.min(output_handle.config().ring_frames);
        let prime_samples = prime_frames * usize::from(INTERNAL_CHANNELS);
        if prime_samples <= self.silence.len() {
            let _ = feed.push_mix(&self.silence[..prime_samples]);
        }

        let options = CaptureOptions::for_process(ProcessId::new(application_process));
        let mut capture = match CaptureSource::start(options, move |packet: CapturePacket<'_>| {
            let _ = feed.push_mix(packet.frames);
        }) {
            Ok(capture) => capture,
            Err(_) => return Err(RouteFailure::CaptureUnavailable),
        };

        if output_handle.start(source).is_err() {
            let _ = capture.stop();
            return Err(RouteFailure::OutputUnavailable);
        }
        Ok(RunningRoute {
            generation,
            output_id: output,
            gain,
            output: output_handle,
            capture,
        })
    }

    fn handle_command(&mut self, command: EngineCommand) {
        match command {
            EngineCommand::Shutdown => {}
            EngineCommand::AddRoute {
                route,
                generation,
                application_process,
                output,
                gain,
            } => {
                if let Some(existing) = self.routes.get(&route)
                    && existing.generation >= generation
                {
                    return;
                }
                let replacing = self.routes.contains_key(&route);
                let active_outputs: BTreeSet<DeviceId> = self
                    .routes
                    .iter()
                    .filter(|(id, _)| **id != route)
                    .map(|(_, active)| active.output_id)
                    .collect();
                let needs_output_slot = !active_outputs.contains(&output);
                let capacity_reached = self.routes.len() >= self.config.max_sources
                    || needs_output_slot && active_outputs.len() >= self.config.max_outputs;
                if !replacing && capacity_reached {
                    self.push_event(EngineEvent::RouteFailed {
                        route,
                        generation,
                        failure: RouteFailure::Capacity,
                    });
                    return;
                }
                if let Some(mut previous) = self.routes.remove(&route) {
                    previous.stop();
                }

                match self.start_route(generation, application_process, output, gain) {
                    Ok(active) => {
                        self.routes.insert(route, active);
                        self.push_event(EngineEvent::RouteStarted { route, generation });
                    }
                    Err(failure) => {
                        self.push_event(EngineEvent::RouteFailed {
                            route,
                            generation,
                            failure,
                        });
                    }
                }
            }
            EngineCommand::RemoveRoute { route, generation } => match self.routes.get(&route) {
                Some(active) if active.generation > generation => {}
                Some(_) => {
                    if let Some(mut active) = self.routes.remove(&route) {
                        active.stop();
                    }
                    self.push_event(EngineEvent::RouteStopped { route, generation });
                }
                None => {
                    // Removal is idempotent so a reconciler can converge after
                    // a restart.
                    self.push_event(EngineEvent::RouteStopped { route, generation });
                }
            },
            EngineCommand::SetRouteGain {
                route,
                generation,
                gain,
            } => {
                let muted = self.routes.get(&route).map(|active| active.output_id);
                let is_muted = muted
                    .and_then(|output| self.muted_outputs.get(&output).copied())
                    .unwrap_or(false);
                match self.routes.get_mut(&route) {
                    Some(active) if active.generation <= generation => {
                        active.gain = sanitize_gain(gain);
                        let effective = if is_muted { 0.0 } else { active.gain };
                        active.output.set_gain(effective);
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
                }
            }
            EngineCommand::SetOutputMuted { output, muted } => {
                self.muted_outputs.insert(output, muted);
                for active in self.routes.values_mut() {
                    if active.output_id == output {
                        let effective = if muted { 0.0 } else { active.gain };
                        active.output.set_gain(effective);
                    }
                }
            }
        }
    }

    fn poll_health(&mut self) {
        let mut failed = Vec::new();
        for (route, active) in &mut self.routes {
            let capture_failed = active.capture.take_error().is_some();
            let output_failed = active.output.poll_health().is_some();
            if capture_failed || output_failed {
                failed.push((*route, active.generation));
            }
        }
        for (route, generation) in failed {
            if let Some(mut active) = self.routes.remove(&route) {
                active.stop();
                self.push_event(EngineEvent::RouteStopped { route, generation });
            }
        }
    }

    fn shutdown(&mut self) {
        let routes: Vec<(RouteId, u64)> = self
            .routes
            .iter()
            .map(|(route, active)| (*route, active.generation))
            .collect();
        for (route, generation) in routes {
            if let Some(mut active) = self.routes.remove(&route) {
                active.stop();
                self.push_event(EngineEvent::RouteStopped { route, generation });
            }
        }
    }
}

fn run_worker(
    config: EngineConfig,
    commands: Receiver<EngineCommand>,
    events: Sender<EngineEvent>,
) {
    let mut worker = Worker::new(config, events);
    loop {
        match commands.recv_timeout(HEALTH_POLL_INTERVAL) {
            Ok(EngineCommand::Shutdown) => {
                worker.shutdown();
                break;
            }
            Ok(command) => worker.handle_command(command),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                worker.shutdown();
                break;
            }
        }
        worker.poll_health();
    }
}

/// Windows audio engine with real process-loopback capture and WASAPI render
/// fan-out.
///
/// Commands are handed to a dedicated worker thread; [`AudioEngine::drain_events`]
/// returns the confirmations and failures produced by that worker. Each route
/// owns one capture source and one primed output pipeline, so a failed route
/// stops only itself and its failure is reported as a per-route event.
pub struct WasapiEngine {
    config: EngineConfig,
    state: EngineState,
    commands: Option<Sender<EngineCommand>>,
    events: Option<Receiver<EngineEvent>>,
    worker: Option<JoinHandle<()>>,
}

impl Default for WasapiEngine {
    fn default() -> Self {
        Self::new(EngineConfig::default())
    }
}

impl WasapiEngine {
    #[must_use]
    pub fn new(config: EngineConfig) -> Self {
        Self {
            config,
            state: EngineState::Stopped,
            commands: None,
            events: None,
            worker: None,
        }
    }

    #[must_use]
    pub const fn config(&self) -> &EngineConfig {
        &self.config
    }

    fn stop_inner(&mut self) {
        if let Some(commands) = self.commands.take() {
            let _ = commands.send(EngineCommand::Shutdown);
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        if let Some(events) = &self.events {
            while events.try_recv().is_ok() {}
        }
        self.events = None;
        self.state = EngineState::Stopped;
    }
}

impl AudioEngine for WasapiEngine {
    fn state(&self) -> EngineState {
        self.state
    }

    fn start(&mut self) -> Result<(), AudioError> {
        if self.state == EngineState::Running {
            return Ok(());
        }
        self.config.validate()?;
        let (command_sender, command_receiver) = mpsc::channel();
        let (event_sender, event_receiver) = mpsc::channel();
        let config = self.config.clone();
        let worker = thread::Builder::new()
            .name("wsm-engine".to_owned())
            .spawn(move || run_worker(config, command_receiver, event_sender))
            .map_err(|error| {
                AudioError::ThreadFailure(format!("failed to spawn engine worker: {error}"))
            })?;
        self.commands = Some(command_sender);
        self.events = Some(event_receiver);
        self.worker = Some(worker);
        self.state = EngineState::Running;
        tracing::info!(
            buffer_ms = self.config.buffer_ms,
            "WASAPI routing engine started"
        );
        Ok(())
    }

    fn stop(&mut self) -> Result<(), AudioError> {
        self.stop_inner();
        tracing::info!("WASAPI routing engine stopped");
        Ok(())
    }

    fn send_command(&mut self, command: EngineCommand) -> Result<(), AudioError> {
        if self.state != EngineState::Running {
            return Err(AudioError::Unavailable("audio engine is not running"));
        }
        let Some(commands) = &self.commands else {
            return Err(AudioError::Unavailable("audio engine is not running"));
        };
        commands
            .send(command)
            .map_err(|_| AudioError::ThreadFailure("engine worker stopped".to_owned()))
    }

    fn drain_events(&mut self) -> Vec<EngineEvent> {
        let Some(events) = &self.events else {
            return Vec::new();
        };
        events.try_iter().collect()
    }
}

impl Drop for WasapiEngine {
    fn drop(&mut self) {
        self.stop_inner();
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
        AudioEngine, EngineCommand, EngineConfig, EngineState, RouteFailure, WasapiEngine,
        sanitize_gain,
    };
    use wsm_core::RouteId;

    #[test]
    fn gain_is_clamped_and_non_finite_gains_are_silenced() {
        assert_eq!(sanitize_gain(-1.0), 0.0);
        assert_eq!(sanitize_gain(2.0), 1.0);
        assert_eq!(sanitize_gain(0.25), 0.25);
        assert_eq!(sanitize_gain(f32::NAN), 0.0);
    }

    #[test]
    fn lifecycle_starts_and_stops_worker_without_touching_audio() {
        let mut engine = WasapiEngine::default();
        assert_eq!(engine.state(), EngineState::Stopped);
        assert!(matches!(
            engine.send_command(EngineCommand::RemoveRoute {
                route: RouteId::new(1),
                generation: 1,
            }),
            Err(crate::AudioError::Unavailable(_))
        ));

        engine.start().expect("engine starts");
        assert_eq!(engine.state(), EngineState::Running);
        assert!(engine.drain_events().is_empty());
        engine.stop().expect("engine stops");
        assert_eq!(engine.state(), EngineState::Stopped);
    }

    #[test]
    fn invalid_config_is_rejected_before_spawning_worker() {
        let mut engine = WasapiEngine::new(EngineConfig {
            buffer_ms: 1,
            ..EngineConfig::default()
        });
        assert!(engine.start().is_err());
        assert_eq!(engine.state(), EngineState::Stopped);
    }

    #[test]
    fn route_failure_messages_are_descriptive() {
        assert!(
            RouteFailure::OutputUnavailable
                .to_string()
                .contains("output")
        );
        assert!(
            RouteFailure::CaptureUnavailable
                .to_string()
                .contains("captured")
        );
        assert!(
            RouteFailure::Unsupported
                .to_string()
                .contains("unavailable")
        );
    }
}
