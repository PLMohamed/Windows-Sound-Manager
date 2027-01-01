//! Route reconciliation: desired routing graph to engine commands.
//!
//! The reconciler is the only component that decides which engine commands to
//! issue. It compares the desired graph against what the engine currently has
//! active and emits the minimum command set, tagging every route command with
//! a monotonically increasing generation. Engine events are applied only when
//! their route and generation match the in-flight operation, so late or
//! duplicated confirmations cannot overwrite newer state.

use std::collections::{BTreeMap, BTreeSet};

use wsm_audio::{AudioEngine, EngineCommand, EngineEvent, RouteFailure};
use wsm_core::{
    AudioApplication, AudioDevice, DeviceDirection, DeviceId, Route, RouteId, RouteLifecycle,
    RoutingGraph,
};

/// Runtime state the engine confirmed for one route.
#[derive(Debug, Clone, Copy, PartialEq)]
struct AppliedRoute {
    generation: u64,
    process_id: u32,
    output: DeviceId,
    gain: f32,
}

/// The single operation waiting for an engine confirmation on one route.
#[derive(Debug, Clone, Copy, PartialEq)]
enum PendingOperation {
    Add {
        generation: u64,
        desired: AppliedRoute,
    },
    Remove {
        generation: u64,
    },
    Gain {
        generation: u64,
        next: f32,
    },
}

impl PendingOperation {
    const fn generation(&self) -> u64 {
        match self {
            Self::Add { generation, .. }
            | Self::Remove { generation }
            | Self::Gain { generation, .. } => *generation,
        }
    }
}

/// Owns generation counters and the engine-confirmed route state.
#[derive(Debug, Default)]
pub struct RouteReconciler {
    next_generation: u64,
    applied: BTreeMap<RouteId, AppliedRoute>,
    pending: BTreeMap<RouteId, PendingOperation>,
}

impl RouteReconciler {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of routes the engine has confirmed as active.
    #[cfg(test)]
    #[must_use]
    pub fn active_count(&self) -> usize {
        self.applied.len()
    }

    /// True when the engine has confirmed `route` active.
    #[cfg(test)]
    #[must_use]
    pub fn is_applied(&self, route: RouteId) -> bool {
        self.applied.contains_key(&route)
    }

    fn allocate_generation(&mut self) -> u64 {
        self.next_generation = self.next_generation.saturating_add(1).max(1);
        self.next_generation
    }

    /// Computes the minimum engine commands needed to converge the engine with
    /// `graph` and the current platform catalog.
    ///
    /// The plan is idempotent: calling it again without state changes emits no
    /// commands. Applying the same desired graph twice is therefore a no-op.
    pub fn plan(
        &mut self,
        graph: &mut RoutingGraph,
        applications: &[AudioApplication],
        devices: &[AudioDevice],
    ) -> Vec<EngineCommand> {
        let mut commands = Vec::new();

        let graph_ids: BTreeSet<RouteId> = graph.routes().iter().map(|route| route.id).collect();
        let tracked: BTreeSet<RouteId> = self
            .applied
            .keys()
            .chain(self.pending.keys())
            .copied()
            .collect();

        // Routes removed from the graph still need their engine resources
        // released. Their lifecycle no longer exists, so no UI state changes.
        for route in tracked {
            if graph_ids.contains(&route) || self.pending.contains_key(&route) {
                continue;
            }
            if self.applied.contains_key(&route) {
                let generation = self.allocate_generation();
                self.pending
                    .insert(route, PendingOperation::Remove { generation });
                commands.push(EngineCommand::RemoveRoute { route, generation });
            }
        }

        for route in graph.routes().to_vec() {
            let id = route.id;
            let desired = route_availability(&route, applications, devices);

            match desired {
                Err(reason) => {
                    if self.pending.contains_key(&id) {
                        continue;
                    }
                    if self.applied.contains_key(&id) {
                        let current = graph.lifecycle(id).cloned();
                        if let Some(current) = current
                            && !current.is_unavailable()
                            && !current.is_error()
                        {
                            let _ = graph.set_lifecycle(id, RouteLifecycle::Unavailable(reason));
                        }
                        let generation = self.allocate_generation();
                        self.pending
                            .insert(id, PendingOperation::Remove { generation });
                        commands.push(EngineCommand::RemoveRoute {
                            route: id,
                            generation,
                        });
                    } else if let Some(current) = graph.lifecycle(id).cloned()
                        && current != RouteLifecycle::Unavailable(reason.clone())
                        && !current.is_unavailable()
                    {
                        let _ = graph.set_lifecycle(id, RouteLifecycle::Unavailable(reason));
                    }
                    continue;
                }
                Ok(process_id) => {
                    if !route.enabled {
                        self.plan_disabled(graph, &route, id, &mut commands);
                        continue;
                    }

                    if graph.lifecycle(id).is_some_and(RouteLifecycle::is_error) {
                        // Failures wait for an explicit retry or a state change
                        // that resets the lifecycle to Pending.
                        continue;
                    }
                    if self.pending.contains_key(&id) {
                        continue;
                    }

                    let gain = route.effective_gain();
                    match self.applied.get(&id).copied() {
                        Some(active)
                            if active.process_id == process_id && active.output == route.output =>
                        {
                            if active.gain != gain {
                                let generation = self.allocate_generation();
                                self.pending.insert(
                                    id,
                                    PendingOperation::Gain {
                                        generation,
                                        next: gain,
                                    },
                                );
                                commands.push(EngineCommand::SetRouteGain {
                                    route: id,
                                    generation,
                                    gain,
                                });
                            } else if let Some(current) = graph.lifecycle(id).cloned()
                                && current != RouteLifecycle::Active
                                && current.can_transition_to(&RouteLifecycle::Active)
                            {
                                let _ = graph.set_lifecycle(id, RouteLifecycle::Active);
                            }
                        }
                        Some(_) => {
                            // The application restarted with a new process or
                            // the route was retargeted: release the old
                            // capture/render before adding the new one.
                            if let Some(current) = graph.lifecycle(id).cloned()
                                && current != RouteLifecycle::Pending
                            {
                                let _ = graph.set_lifecycle(id, RouteLifecycle::Pending);
                            }
                            let generation = self.allocate_generation();
                            self.pending
                                .insert(id, PendingOperation::Remove { generation });
                            commands.push(EngineCommand::RemoveRoute {
                                route: id,
                                generation,
                            });
                        }
                        None => {
                            if let Some(current) = graph.lifecycle(id).cloned()
                                && current != RouteLifecycle::Pending
                            {
                                let _ = graph.set_lifecycle(id, RouteLifecycle::Pending);
                            }
                            let generation = self.allocate_generation();
                            let desired = AppliedRoute {
                                generation,
                                process_id,
                                output: route.output,
                                gain,
                            };
                            self.pending.insert(
                                id,
                                PendingOperation::Add {
                                    generation,
                                    desired,
                                },
                            );
                            commands.push(EngineCommand::AddRoute {
                                route: id,
                                generation,
                                application_process: process_id,
                                output: route.output,
                                gain,
                            });
                        }
                    }
                }
            }
        }

        commands
    }

    fn plan_disabled(
        &mut self,
        graph: &mut RoutingGraph,
        _route: &Route,
        id: RouteId,
        commands: &mut Vec<EngineCommand>,
    ) {
        if self.pending.contains_key(&id) {
            return;
        }
        if self.applied.contains_key(&id) {
            if let Some(current) = graph.lifecycle(id).cloned()
                && current != RouteLifecycle::Pending
                && current.can_transition_to(&RouteLifecycle::Pending)
            {
                let _ = graph.set_lifecycle(id, RouteLifecycle::Pending);
            }
            let generation = self.allocate_generation();
            self.pending
                .insert(id, PendingOperation::Remove { generation });
            commands.push(EngineCommand::RemoveRoute {
                route: id,
                generation,
            });
        } else if let Some(current) = graph.lifecycle(id).cloned()
            && current != RouteLifecycle::Pending
            && current.can_transition_to(&RouteLifecycle::Pending)
        {
            let _ = graph.set_lifecycle(id, RouteLifecycle::Pending);
        }
    }

    /// Applies one engine event.
    ///
    /// Returns `true` when the reconciler or graph state changed. Events with
    /// a mismatched generation or no in-flight operation are stale and ignored.
    pub fn handle_event(&mut self, event: &EngineEvent, graph: &mut RoutingGraph) -> bool {
        match *event {
            EngineEvent::RouteStarted { route, generation } => {
                let Some(PendingOperation::Add {
                    generation: expected,
                    desired,
                }) = self.pending.get(&route).copied()
                else {
                    return false;
                };
                if expected != generation {
                    return false;
                }
                self.pending.remove(&route);
                self.applied.insert(route, desired);
                if graph.route(route).is_some()
                    && let Some(current) = graph.lifecycle(route).cloned()
                    && current != RouteLifecycle::Active
                    && current.can_transition_to(&RouteLifecycle::Active)
                {
                    let _ = graph.set_lifecycle(route, RouteLifecycle::Active);
                }
                true
            }
            EngineEvent::RouteUpdated { route, generation } => {
                let Some(PendingOperation::Gain {
                    generation: expected,
                    next,
                }) = self.pending.get(&route).copied()
                else {
                    return false;
                };
                if expected != generation {
                    return false;
                }
                self.pending.remove(&route);
                if let Some(active) = self.applied.get_mut(&route) {
                    active.gain = next;
                }
                true
            }
            EngineEvent::RouteStopped { route, generation } => {
                match self.pending.get(&route).copied() {
                    Some(PendingOperation::Remove {
                        generation: expected,
                    }) if expected == generation => {
                        self.pending.remove(&route);
                        if let Some(active) = self.applied.get(&route)
                            && active.generation <= generation
                        {
                            self.applied.remove(&route);
                        }
                        self.mark_stopped_graph(graph, route);
                        true
                    }
                    Some(_) => false,
                    None => {
                        let Some(active) = self.applied.get(&route).copied() else {
                            return false;
                        };
                        if active.generation > generation {
                            return false;
                        }
                        self.applied.remove(&route);
                        self.mark_stopped_graph(graph, route);
                        true
                    }
                }
            }
            EngineEvent::RouteFailed {
                route,
                generation,
                failure,
            } => {
                let Some(pending) = self.pending.get(&route).copied() else {
                    return false;
                };
                if pending.generation() != generation {
                    return false;
                }
                self.pending.remove(&route);
                if graph.route(route).is_some()
                    && let Some(current) = graph.lifecycle(route).cloned()
                {
                    let next = RouteLifecycle::Error(failure.to_string());
                    if current != next && current.can_transition_to(&next) {
                        let _ = graph.set_lifecycle(route, next);
                    }
                }
                true
            }
            EngineEvent::Started { .. }
            | EngineEvent::Snapshot(_)
            | EngineEvent::LateDeadline { .. }
            | EngineEvent::Stopped => false,
        }
    }

    fn mark_stopped_graph(&self, graph: &mut RoutingGraph, route: RouteId) {
        if graph.route(route).is_none() {
            return;
        }
        if let Some(current) = graph.lifecycle(route).cloned()
            && current == RouteLifecycle::Active
            && current.can_transition_to(&RouteLifecycle::Pending)
        {
            let _ = graph.set_lifecycle(route, RouteLifecycle::Pending);
        }
    }

    /// Records that a command could not even be sent to the engine.
    ///
    /// The route enters `Error` instead of pretending to be active; other
    /// routes keep their state.
    pub fn command_failed(
        &mut self,
        route: RouteId,
        generation: u64,
        failure: RouteFailure,
        graph: &mut RoutingGraph,
    ) -> bool {
        let Some(pending) = self.pending.get(&route).copied() else {
            return false;
        };
        if pending.generation() != generation {
            return false;
        }
        self.pending.remove(&route);
        if graph.route(route).is_some()
            && let Some(current) = graph.lifecycle(route).cloned()
        {
            let next = RouteLifecycle::Error(failure.to_string());
            if current != next && current.can_transition_to(&next) {
                let _ = graph.set_lifecycle(route, next);
            }
        }
        true
    }
}

/// Checks whether a route can run and returns the capturable process ID.
fn route_availability(
    route: &Route,
    applications: &[AudioApplication],
    devices: &[AudioDevice],
) -> Result<u32, String> {
    let Some(device) = devices.iter().find(|device| device.id == route.output) else {
        return Err("Output device is not connected".to_owned());
    };
    if device.direction != DeviceDirection::Render || !device.is_available() {
        return Err(format!("Output device “{}” is not available", device.name));
    }

    let Some(application) = applications
        .iter()
        .find(|application| application.id == route.application)
    else {
        return Err("Application is not producing audio".to_owned());
    };
    if application.is_system {
        return Err("System sounds cannot be routed".to_owned());
    }
    let process_id = application.process_id.get();
    if process_id == 0 {
        return Err("Application process is not capturable".to_owned());
    }
    Ok(process_id)
}

/// Sends a planned command list to the engine and turns send failures into
/// per-route errors instead of leaving routes pending forever.
pub fn dispatch_plan(
    engine: &mut dyn AudioEngine,
    reconciler: &mut RouteReconciler,
    graph: &mut RoutingGraph,
    commands: &[EngineCommand],
) {
    for command in commands {
        if let Err(error) = engine.send_command(*command) {
            tracing::warn!(%error, command = ?command, "engine rejected route command");
            if let (Some(route), Some(generation)) = (command.route(), command.generation()) {
                reconciler.command_failed(route, generation, RouteFailure::Other, graph);
            }
        }
    }
}

/// Convenience helper used by integration tests: converges the engine with the
/// desired graph, allowing release-then-add passes to settle.
#[cfg(test)]
pub fn reconcile_once(
    engine: &mut dyn AudioEngine,
    reconciler: &mut RouteReconciler,
    graph: &mut RoutingGraph,
    applications: &[AudioApplication],
    devices: &[AudioDevice],
) {
    for _ in 0..8 {
        let commands = reconciler.plan(graph, applications, devices);
        if !commands.is_empty() {
            dispatch_plan(engine, reconciler, graph, &commands);
        }
        let events = engine.drain_events();
        if events.is_empty() && commands.is_empty() {
            break;
        }
        for event in &events {
            reconciler.handle_event(event, graph);
        }
        if events.is_empty() {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{RouteReconciler, dispatch_plan, reconcile_once};
    use wsm_audio::{AudioEngine, EngineCommand, EngineEvent, NullEngine, RouteFailure};
    use wsm_core::{
        AppIdentity, ApplicationId, AudioApplication, AudioDevice, AudioFormat, DeviceCapabilities,
        DeviceDirection, DeviceId, DeviceKind, DeviceState, MuteState, ProcessId, RouteLifecycle,
        RoutingGraph, Volume,
    };

    fn application(id: u64, process: u32) -> AudioApplication {
        AudioApplication {
            id: ApplicationId::new(id),
            process_id: ProcessId::new(process),
            identity: AppIdentity::Executable {
                name: format!("App {id}"),
                path: std::path::PathBuf::from(format!("C:/Apps/{id}.exe")),
            },
            is_system: false,
            icon_key: None,
        }
    }

    fn device(id: u64) -> AudioDevice {
        AudioDevice {
            id: DeviceId::new(id),
            name: format!("Output {id}"),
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

    fn setup() -> (
        NullEngine,
        RouteReconciler,
        RoutingGraph,
        Vec<AudioApplication>,
        Vec<AudioDevice>,
    ) {
        let mut engine = NullEngine::default();
        engine.start().unwrap();
        (
            engine,
            RouteReconciler::new(),
            RoutingGraph::new(),
            vec![application(1, 100), application(2, 200)],
            vec![device(10), device(11)],
        )
    }

    #[test]
    fn adding_a_route_issues_one_add_and_confirms_active() {
        let (mut engine, mut reconciler, mut graph, apps, devices) = setup();
        let route = graph.add(ApplicationId::new(1), DeviceId::new(10)).unwrap();

        let commands = reconciler.plan(&mut graph, &apps, &devices);
        assert_eq!(commands.len(), 1);
        assert!(matches!(
            commands[0],
            EngineCommand::AddRoute {
                route: issued,
                generation: 1,
                application_process: 100,
                output,
                gain,
            } if issued == route && output == DeviceId::new(10) && gain == 1.0
        ));
        assert_eq!(graph.lifecycle(route), Some(&RouteLifecycle::Pending));
        assert!(!reconciler.is_applied(route));

        dispatch_plan(&mut engine, &mut reconciler, &mut graph, &commands);
        for event in engine.drain_events() {
            assert!(reconciler.handle_event(&event, &mut graph));
        }
        assert_eq!(graph.lifecycle(route), Some(&RouteLifecycle::Active));
        assert_eq!(reconciler.active_count(), 1);
        assert_eq!(engine.active_route_count(), 1);

        // Applying the same graph again is a no-op.
        assert!(reconciler.plan(&mut graph, &apps, &devices).is_empty());
        assert_eq!(reconciler.active_count(), 1);
    }

    #[test]
    fn fan_out_issues_one_command_per_destination() {
        let (mut engine, mut reconciler, mut graph, apps, devices) = setup();
        let app = ApplicationId::new(1);
        graph.add(app, DeviceId::new(10)).unwrap();
        graph.add(app, DeviceId::new(11)).unwrap();

        let commands = reconciler.plan(&mut graph, &apps, &devices);
        assert_eq!(commands.len(), 2);
        assert!(commands.iter().all(|command| matches!(
            command,
            EngineCommand::AddRoute {
                application_process: 100,
                ..
            }
        )));

        dispatch_plan(&mut engine, &mut reconciler, &mut graph, &commands);
        for event in engine.drain_events() {
            reconciler.handle_event(&event, &mut graph);
        }
        assert_eq!(reconciler.active_count(), 2);
        assert_eq!(engine.active_route_count(), 2);
    }

    #[test]
    fn removing_a_route_releases_resources_exactly_once() {
        let (mut engine, mut reconciler, mut graph, apps, devices) = setup();
        let route = graph.add(ApplicationId::new(1), DeviceId::new(10)).unwrap();
        reconcile_once(&mut engine, &mut reconciler, &mut graph, &apps, &devices);
        assert_eq!(graph.lifecycle(route), Some(&RouteLifecycle::Active));

        graph.remove(route).unwrap();
        let commands = reconciler.plan(&mut graph, &apps, &devices);
        assert_eq!(commands.len(), 1);
        assert!(matches!(
            commands[0],
            EngineCommand::RemoveRoute { route: removed, .. } if removed == route
        ));
        dispatch_plan(&mut engine, &mut reconciler, &mut graph, &commands);
        for event in engine.drain_events() {
            reconciler.handle_event(&event, &mut graph);
        }
        assert_eq!(engine.active_route_count(), 0);
        assert_eq!(reconciler.active_count(), 0);

        // Nothing left to remove.
        assert!(reconciler.plan(&mut graph, &apps, &devices).is_empty());
    }

    #[test]
    fn failure_is_surfaced_per_route_without_affecting_others() {
        let (mut engine, mut reconciler, mut graph, apps, devices) = setup();
        let first = graph.add(ApplicationId::new(1), DeviceId::new(10)).unwrap();
        let second = graph.add(ApplicationId::new(2), DeviceId::new(11)).unwrap();

        let commands = reconciler.plan(&mut graph, &apps, &devices);
        assert_eq!(commands.len(), 2);
        // Fail the second command in the engine, let the first succeed.
        dispatch_plan(&mut engine, &mut reconciler, &mut graph, &commands[..1]);
        for event in engine.drain_events() {
            reconciler.handle_event(&event, &mut graph);
        }
        engine.fail_next_add(RouteFailure::OutputUnavailable);
        dispatch_plan(&mut engine, &mut reconciler, &mut graph, &commands[1..]);
        for event in engine.drain_events() {
            reconciler.handle_event(&event, &mut graph);
        }

        assert_eq!(graph.lifecycle(first), Some(&RouteLifecycle::Active));
        assert!(matches!(
            graph.lifecycle(second),
            Some(RouteLifecycle::Error(reason)) if reason.contains("output device")
        ));
        assert_eq!(reconciler.active_count(), 1);
        assert_eq!(engine.active_route_count(), 1);

        // Error routes are not retried automatically.
        assert!(reconciler.plan(&mut graph, &apps, &devices).is_empty());

        // An explicit retry resets to pending and reissues only the failed route.
        graph
            .set_lifecycle(second, RouteLifecycle::Pending)
            .unwrap();
        let retry = reconciler.plan(&mut graph, &apps, &devices);
        assert_eq!(retry.len(), 1);
        assert!(matches!(retry[0], EngineCommand::AddRoute { route, .. } if route == second));
    }

    #[test]
    fn synchronous_send_failure_marks_route_error() {
        let mut engine = NullEngine::default();
        engine.start().unwrap();
        let mut reconciler = RouteReconciler::new();
        let mut graph = RoutingGraph::new();
        let apps = vec![application(1, 100)];
        let devices = vec![device(10)];
        let route = graph.add(ApplicationId::new(1), DeviceId::new(10)).unwrap();

        let commands = reconciler.plan(&mut graph, &apps, &devices);
        engine.stop().unwrap();
        dispatch_plan(&mut engine, &mut reconciler, &mut graph, &commands);
        assert!(matches!(
            graph.lifecycle(route),
            Some(RouteLifecycle::Error(_))
        ));
        assert!(!reconciler.is_applied(route));
    }

    #[test]
    fn stale_confirmations_are_rejected() {
        let (mut engine, mut reconciler, mut graph, apps, devices) = setup();
        let route = graph.add(ApplicationId::new(1), DeviceId::new(10)).unwrap();
        let commands = reconciler.plan(&mut graph, &apps, &devices);
        let generation = commands[0].generation().unwrap();
        dispatch_plan(&mut engine, &mut reconciler, &mut graph, &commands);

        // A late event from an earlier generation is ignored.
        assert!(!reconciler.handle_event(
            &EngineEvent::RouteStarted {
                route,
                generation: generation - 1,
            },
            &mut graph,
        ));
        assert_eq!(graph.lifecycle(route), Some(&RouteLifecycle::Pending));
        assert!(!reconciler.is_applied(route));

        // The matching event applies.
        assert!(
            reconciler.handle_event(&EngineEvent::RouteStarted { route, generation }, &mut graph,)
        );
        assert_eq!(graph.lifecycle(route), Some(&RouteLifecycle::Active));

        // A duplicate confirmation is stale.
        assert!(
            !reconciler.handle_event(&EngineEvent::RouteStarted { route, generation }, &mut graph,)
        );
    }

    #[test]
    fn gain_changes_are_minimal_and_confirmed() {
        let (mut engine, mut reconciler, mut graph, apps, devices) = setup();
        let route = graph.add(ApplicationId::new(1), DeviceId::new(10)).unwrap();
        reconcile_once(&mut engine, &mut reconciler, &mut graph, &apps, &devices);

        graph.set_gain(route, Volume::new(0.4).unwrap()).unwrap();
        let commands = reconciler.plan(&mut graph, &apps, &devices);
        assert_eq!(commands.len(), 1);
        assert!(matches!(
            commands[0],
            EngineCommand::SetRouteGain { route: issued, gain, .. }
                if issued == route && (gain - 0.4).abs() < f32::EPSILON
        ));
        assert_eq!(graph.lifecycle(route), Some(&RouteLifecycle::Active));

        dispatch_plan(&mut engine, &mut reconciler, &mut graph, &commands);
        for event in engine.drain_events() {
            reconciler.handle_event(&event, &mut graph);
        }
        assert_eq!(engine.route_gain(route), Some(0.4));
        assert!(reconciler.plan(&mut graph, &apps, &devices).is_empty());
    }

    #[test]
    fn missing_device_becomes_unavailable_and_recovers() {
        let (mut engine, mut reconciler, mut graph, apps, mut devices) = setup();
        let route = graph.add(ApplicationId::new(1), DeviceId::new(10)).unwrap();
        reconcile_once(&mut engine, &mut reconciler, &mut graph, &apps, &devices);
        assert_eq!(graph.lifecycle(route), Some(&RouteLifecycle::Active));

        devices.retain(|device| device.id != DeviceId::new(10));
        let commands = reconciler.plan(&mut graph, &apps, &devices);
        assert_eq!(commands.len(), 1);
        assert!(matches!(commands[0], EngineCommand::RemoveRoute { route: id, .. } if id == route));
        assert!(matches!(
            graph.lifecycle(route),
            Some(RouteLifecycle::Unavailable(_))
        ));
        dispatch_plan(&mut engine, &mut reconciler, &mut graph, &commands);
        for event in engine.drain_events() {
            reconciler.handle_event(&event, &mut graph);
        }
        assert_eq!(engine.active_route_count(), 0);
        // The route is kept configured, never deleted.
        assert_eq!(graph.len(), 1);

        // Reconnecting the device restores the route.
        devices.push(device(10));
        reconcile_once(&mut engine, &mut reconciler, &mut graph, &apps, &devices);
        assert_eq!(graph.lifecycle(route), Some(&RouteLifecycle::Active));
        assert_eq!(engine.active_route_count(), 1);
    }

    #[test]
    fn process_change_releases_old_route_before_adding_new() {
        let (mut engine, mut reconciler, mut graph, mut apps, devices) = setup();
        let route = graph.add(ApplicationId::new(1), DeviceId::new(10)).unwrap();
        reconcile_once(&mut engine, &mut reconciler, &mut graph, &apps, &devices);

        apps[0] = application(1, 101);
        let commands = reconciler.plan(&mut graph, &apps, &devices);
        assert_eq!(commands.len(), 1);
        assert!(matches!(commands[0], EngineCommand::RemoveRoute { .. }));
        dispatch_plan(&mut engine, &mut reconciler, &mut graph, &commands);
        for event in engine.drain_events() {
            reconciler.handle_event(&event, &mut graph);
        }
        let commands = reconciler.plan(&mut graph, &apps, &devices);
        assert_eq!(commands.len(), 1);
        assert!(matches!(
            commands[0],
            EngineCommand::AddRoute {
                application_process: 101,
                ..
            }
        ));
        dispatch_plan(&mut engine, &mut reconciler, &mut graph, &commands);
        for event in engine.drain_events() {
            reconciler.handle_event(&event, &mut graph);
        }
        assert_eq!(graph.lifecycle(route), Some(&RouteLifecycle::Active));
    }

    #[test]
    fn disabled_routes_are_stopped_and_can_be_reenabled() {
        let (mut engine, mut reconciler, mut graph, apps, devices) = setup();
        let route = graph.add(ApplicationId::new(1), DeviceId::new(10)).unwrap();
        reconcile_once(&mut engine, &mut reconciler, &mut graph, &apps, &devices);

        graph.set_enabled(route, false).unwrap();
        reconcile_once(&mut engine, &mut reconciler, &mut graph, &apps, &devices);
        assert_eq!(engine.active_route_count(), 0);
        assert_eq!(reconciler.active_count(), 0);
        assert_eq!(graph.lifecycle(route), Some(&RouteLifecycle::Pending));

        graph.set_enabled(route, true).unwrap();
        reconcile_once(&mut engine, &mut reconciler, &mut graph, &apps, &devices);
        assert_eq!(graph.lifecycle(route), Some(&RouteLifecycle::Active));
    }

    #[test]
    fn retargeting_uses_remove_then_add() {
        let (mut engine, mut reconciler, mut graph, apps, devices) = setup();
        let route = graph.add(ApplicationId::new(1), DeviceId::new(10)).unwrap();
        reconcile_once(&mut engine, &mut reconciler, &mut graph, &apps, &devices);

        graph.set_output(route, DeviceId::new(11)).unwrap();
        reconcile_once(&mut engine, &mut reconciler, &mut graph, &apps, &devices);
        assert_eq!(engine.active_route_count(), 1);
        assert_eq!(graph.lifecycle(route), Some(&RouteLifecycle::Active));
        let active = graph.route(route).unwrap();
        assert_eq!(active.output, DeviceId::new(11));
    }

    #[test]
    fn system_applications_cannot_be_routed() {
        let (engine, mut reconciler, mut graph, mut apps, devices) = setup();
        apps[0].is_system = true;
        let route = graph.add(ApplicationId::new(1), DeviceId::new(10)).unwrap();
        let commands = reconciler.plan(&mut graph, &apps, &devices);
        assert!(commands.is_empty());
        assert!(matches!(
            graph.lifecycle(route),
            Some(RouteLifecycle::Unavailable(reason)) if reason.contains("System")
        ));
        assert_eq!(engine.active_route_count(), 0);
    }

    #[test]
    fn duplicated_add_event_does_not_inflate_active_count() {
        let (mut engine, mut reconciler, mut graph, apps, devices) = setup();
        let route = graph.add(ApplicationId::new(1), DeviceId::new(10)).unwrap();
        let commands = reconciler.plan(&mut graph, &apps, &devices);
        let generation = commands[0].generation().unwrap();
        dispatch_plan(&mut engine, &mut reconciler, &mut graph, &commands);

        // Simulate the engine confirming twice.
        assert!(
            reconciler.handle_event(&EngineEvent::RouteStarted { route, generation }, &mut graph,)
        );
        assert!(
            !reconciler.handle_event(&EngineEvent::RouteStarted { route, generation }, &mut graph,)
        );
        assert_eq!(reconciler.active_count(), 1);
    }
}
