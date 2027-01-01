//! The routing graph: which applications play through which devices.
//!
//! The graph stores the user's configured routes together with transient
//! lifecycle state. Configuration (identity, gain, mute, enabled, handoff
//! preference) is serializable and survives restarts; lifecycle state is
//! runtime-only and is always rebuilt from engine confirmations, so a saved
//! route is restored as [`RouteLifecycle::Pending`] rather than trusting a
//! stale "active" flag.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{ApplicationId, CoreError, DeviceId, MuteState, RouteId, Volume};

/// A single application-to-device connection with independent mix settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Route {
    pub id: RouteId,
    pub application: ApplicationId,
    pub output: DeviceId,
    pub gain: Volume,
    pub mute: MuteState,
    pub enabled: bool,
    /// Keep the application's original Windows session audible while it is
    /// routed. Used as the explicit opt-out when muting the original session
    /// would silence process-loopback capture.
    #[serde(default)]
    pub keep_original_output: bool,
}

impl Route {
    #[must_use]
    pub fn new(id: RouteId, application: ApplicationId, output: DeviceId) -> Self {
        Self {
            id,
            application,
            output,
            gain: Volume::UNITY,
            mute: MuteState::Unmuted,
            enabled: true,
            keep_original_output: false,
        }
    }

    /// Effective linear gain after mute and enabled state are applied.
    #[must_use]
    pub fn effective_gain(&self) -> f32 {
        if self.enabled && !self.mute.is_muted() {
            self.gain.value()
        } else {
            0.0
        }
    }
}

/// Runtime state of one configured route.
///
/// The lifecycle is owned by the controller: the domain only validates which
/// transitions are legal so an engine confirmation cannot revive a route that
/// was removed or jump straight from `Unavailable` to `Active`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum RouteLifecycle {
    /// The route is configured but the engine has not confirmed it yet.
    #[default]
    Pending,
    /// The engine confirmed capture and render for this route.
    Active,
    /// The route cannot currently run because its destination or source is
    /// missing. The configuration is kept and the route recovers when the
    /// device or application returns.
    Unavailable(String),
    /// The engine reported a failure for this route. The reason is shown next
    /// to the route and the route retries only after a state change or an
    /// explicit user retry.
    Error(String),
}

impl RouteLifecycle {
    /// True when this state is `Active`.
    #[must_use]
    pub const fn is_active(&self) -> bool {
        matches!(self, Self::Active)
    }

    /// True when this state is `Pending`.
    #[must_use]
    pub const fn is_pending(&self) -> bool {
        matches!(self, Self::Pending)
    }

    /// True when the route is configured and may be applied to the engine.
    #[must_use]
    pub const fn is_routable(&self) -> bool {
        matches!(self, Self::Pending | Self::Active)
    }

    /// True when the route is unavailable because its device or application
    /// is missing.
    #[must_use]
    pub const fn is_unavailable(&self) -> bool {
        matches!(self, Self::Unavailable(_))
    }

    /// True when the route is in an error state.
    #[must_use]
    pub const fn is_error(&self) -> bool {
        matches!(self, Self::Error(_))
    }

    /// Whether a controller may move a route from `self` to `next`.
    ///
    /// Repeating the exact same state is always allowed so duplicate engine
    /// confirmations are harmless. `Unavailable` and `Error` must pass through
    /// `Pending` before becoming `Active`: the controller retries explicitly
    /// instead of flipping a failed route to active on a late or duplicated
    /// event.
    #[must_use]
    pub fn can_transition_to(&self, next: &Self) -> bool {
        if self == next {
            return true;
        }

        match self {
            Self::Pending => matches!(next, Self::Active | Self::Unavailable(_) | Self::Error(_)),
            Self::Active => matches!(next, Self::Pending | Self::Unavailable(_) | Self::Error(_)),
            Self::Unavailable(_) => matches!(next, Self::Pending),
            Self::Error(_) => matches!(next, Self::Pending | Self::Unavailable(_)),
        }
    }
}

impl fmt::Display for RouteLifecycle {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Pending => write!(formatter, "pending"),
            Self::Active => write!(formatter, "active"),
            Self::Unavailable(reason) => write!(formatter, "unavailable: {reason}"),
            Self::Error(reason) => write!(formatter, "error: {reason}"),
        }
    }
}

/// Serializable configuration of a routing graph.
///
/// Lifecycle state is intentionally excluded: it is runtime state rebuilt from
/// engine confirmations after startup.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct RoutingGraphRepr {
    routes: Vec<Route>,
    #[serde(default)]
    next_route_id: u64,
}

impl TryFrom<RoutingGraphRepr> for RoutingGraph {
    type Error = CoreError;

    fn try_from(repr: RoutingGraphRepr) -> Result<Self, Self::Error> {
        let mut graph = RoutingGraph::from_routes(repr.routes)?;
        graph.next_route_id = graph.next_route_id.max(repr.next_route_id);
        Ok(graph)
    }
}

impl From<RoutingGraph> for RoutingGraphRepr {
    fn from(graph: RoutingGraph) -> Self {
        Self {
            routes: graph.routes,
            next_route_id: graph.next_route_id,
        }
    }
}

/// The configured routes and their runtime lifecycle state.
///
/// Routes keep their insertion order so reconciliation, persistence and UI
/// rendering are deterministic. A route is unique by `(application, output)`;
/// fan-out is represented by several routes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "RoutingGraphRepr", into = "RoutingGraphRepr")]
pub struct RoutingGraph {
    routes: Vec<Route>,
    next_route_id: u64,
    /// Runtime-only lifecycle state keyed by route. Never serialized.
    #[serde(skip)]
    lifecycles: BTreeMap<RouteId, RouteLifecycle>,
}

impl RoutingGraph {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Builds a graph from configured routes, validating that route IDs and
    /// `(application, output)` pairs are unique.
    ///
    /// Every restored route starts as [`RouteLifecycle::Pending`]; the
    /// controller reconciles it against the live device and session state.
    pub fn from_routes(routes: Vec<Route>) -> Result<Self, CoreError> {
        let mut lifecycles = BTreeMap::new();
        for (index, route) in routes.iter().enumerate() {
            if routes[..index].iter().any(|other| other.id == route.id) {
                return Err(CoreError::InvalidRoutingGraph(format!(
                    "duplicate route id {}",
                    route.id
                )));
            }
            if routes[..index]
                .iter()
                .any(|other| other.application == route.application && other.output == route.output)
            {
                return Err(CoreError::DuplicateRoute {
                    application: route.application,
                    output: route.output,
                });
            }
            lifecycles.insert(route.id, RouteLifecycle::Pending);
        }

        let highest = routes.iter().map(|route| route.id.get()).max().unwrap_or(0);
        Ok(Self {
            routes,
            next_route_id: highest,
            lifecycles,
        })
    }

    /// Number of configured routes.
    #[must_use]
    pub fn len(&self) -> usize {
        self.routes.len()
    }

    #[must_use]
    pub fn routes(&self) -> &[Route] {
        &self.routes
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.routes.is_empty()
    }

    #[must_use]
    pub fn route(&self, id: RouteId) -> Option<&Route> {
        self.routes.iter().find(|route| route.id == id)
    }

    #[must_use]
    pub fn route_between(&self, application: ApplicationId, output: DeviceId) -> Option<&Route> {
        self.routes
            .iter()
            .find(|route| route.application == application && route.output == output)
    }

    /// Current lifecycle state of a configured route.
    #[must_use]
    pub fn lifecycle(&self, id: RouteId) -> Option<&RouteLifecycle> {
        self.lifecycles.get(&id)
    }

    /// Adds a route and starts it in [`RouteLifecycle::Pending`].
    pub fn add(
        &mut self,
        application: ApplicationId,
        output: DeviceId,
    ) -> Result<RouteId, CoreError> {
        if self
            .routes
            .iter()
            .any(|route| route.application == application && route.output == output)
        {
            return Err(CoreError::DuplicateRoute {
                application,
                output,
            });
        }

        self.next_route_id += 1;
        let id = RouteId::new(self.next_route_id);
        self.routes.push(Route::new(id, application, output));
        self.lifecycles.insert(id, RouteLifecycle::Pending);
        Ok(id)
    }

    /// Removes a route and its lifecycle state.
    pub fn remove(&mut self, id: RouteId) -> Result<Route, CoreError> {
        let index = self
            .routes
            .iter()
            .position(|route| route.id == id)
            .ok_or(CoreError::RouteNotFound(id))?;
        self.lifecycles.remove(&id);
        Ok(self.routes.remove(index))
    }

    /// Applies a validated lifecycle transition.
    ///
    /// Invalid transitions are rejected and leave the current state unchanged.
    pub fn set_lifecycle(&mut self, id: RouteId, next: RouteLifecycle) -> Result<(), CoreError> {
        if self.route(id).is_none() {
            return Err(CoreError::RouteNotFound(id));
        }

        let current = self
            .lifecycles
            .get(&id)
            .cloned()
            .unwrap_or(RouteLifecycle::Pending);
        if !current.can_transition_to(&next) {
            return Err(CoreError::InvalidRouteTransition {
                route: id,
                from: current,
                to: next,
            });
        }
        self.lifecycles.insert(id, next);
        Ok(())
    }

    /// Resets every route to [`RouteLifecycle::Pending`], used when the
    /// application re-applies the saved graph after startup or an engine
    /// restart.
    pub fn reset_lifecycles(&mut self) {
        for route in &self.routes {
            self.lifecycles.insert(route.id, RouteLifecycle::Pending);
        }
    }

    pub fn set_gain(&mut self, id: RouteId, gain: Volume) -> Result<(), CoreError> {
        let route = self
            .routes
            .iter_mut()
            .find(|route| route.id == id)
            .ok_or(CoreError::RouteNotFound(id))?;
        route.gain = gain;
        Ok(())
    }

    pub fn set_muted(&mut self, id: RouteId, muted: bool) -> Result<(), CoreError> {
        let route = self
            .routes
            .iter_mut()
            .find(|route| route.id == id)
            .ok_or(CoreError::RouteNotFound(id))?;
        route.mute = if muted {
            MuteState::Muted
        } else {
            MuteState::Unmuted
        };
        Ok(())
    }

    pub fn set_enabled(&mut self, id: RouteId, enabled: bool) -> Result<(), CoreError> {
        let route = self
            .routes
            .iter_mut()
            .find(|route| route.id == id)
            .ok_or(CoreError::RouteNotFound(id))?;
        route.enabled = enabled;
        Ok(())
    }

    /// Changes the destination of an existing route.
    ///
    /// Used by the repair action when an endpoint ID changes. The route keeps
    /// its identity and mix settings, is rejected if the new pair already
    /// exists, and returns to `Pending` so the controller reapplies it.
    pub fn set_output(&mut self, id: RouteId, output: DeviceId) -> Result<(), CoreError> {
        let Some(index) = self.routes.iter().position(|route| route.id == id) else {
            return Err(CoreError::RouteNotFound(id));
        };
        let application = self.routes[index].application;
        if self.routes.iter().any(|route| {
            route.id != id && route.application == application && route.output == output
        }) {
            return Err(CoreError::DuplicateRoute {
                application,
                output,
            });
        }
        if self.routes[index].output == output {
            return Ok(());
        }
        self.routes[index].output = output;
        self.lifecycles.insert(id, RouteLifecycle::Pending);
        Ok(())
    }

    pub fn set_keep_original_output(
        &mut self,
        id: RouteId,
        keep_original_output: bool,
    ) -> Result<(), CoreError> {
        let route = self
            .routes
            .iter_mut()
            .find(|route| route.id == id)
            .ok_or(CoreError::RouteNotFound(id))?;
        route.keep_original_output = keep_original_output;
        Ok(())
    }

    /// Routes of one application in stable insertion order.
    pub fn routes_for_application(
        &self,
        application: ApplicationId,
    ) -> impl Iterator<Item = &Route> {
        self.routes
            .iter()
            .filter(move |route| route.application == application)
    }

    /// Routes targeting one output in stable insertion order.
    pub fn routes_for_output(&self, output: DeviceId) -> impl Iterator<Item = &Route> {
        self.routes
            .iter()
            .filter(move |route| route.output == output)
    }

    /// Destination devices of one application in route order, without
    /// duplicates (duplicates are impossible by invariant, kept defensive).
    #[must_use]
    pub fn outputs_for_application(&self, application: ApplicationId) -> Vec<DeviceId> {
        let mut outputs = Vec::new();
        for route in self.routes_for_application(application) {
            if !outputs.contains(&route.output) {
                outputs.push(route.output);
            }
        }
        outputs
    }

    /// Distinct applications with configured routes, sorted by ID so every
    /// consumer iterates deterministically.
    #[must_use]
    pub fn applications(&self) -> Vec<ApplicationId> {
        let mut applications: Vec<ApplicationId> =
            self.routes.iter().map(|route| route.application).collect();
        applications.sort_unstable();
        applications.dedup();
        applications
    }

    /// Distinct outputs with configured routes, sorted by ID.
    #[must_use]
    pub fn outputs(&self) -> Vec<DeviceId> {
        let mut outputs: Vec<DeviceId> = self.routes.iter().map(|route| route.output).collect();
        outputs.sort_unstable();
        outputs.dedup();
        outputs
    }

    /// True when `application` has at least one configured route.
    #[must_use]
    pub fn is_application_routed(&self, application: ApplicationId) -> bool {
        self.routes
            .iter()
            .any(|route| route.application == application)
    }

    /// True when any route of `application` asks to keep the original Windows
    /// session audible.
    #[must_use]
    pub fn keeps_original_output(&self, application: ApplicationId) -> bool {
        self.routes_for_application(application)
            .any(|route| route.keep_original_output)
    }

    /// True when any route of `application` is currently active.
    #[must_use]
    pub fn has_active_route(&self, application: ApplicationId) -> bool {
        self.routes_for_application(application).any(|route| {
            self.lifecycle(route.id)
                .is_some_and(RouteLifecycle::is_active)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Route, RouteLifecycle, RoutingGraph};
    use crate::{ApplicationId, CoreError, DeviceId, RouteId, Volume};

    fn route(id: u64, application: u64, output: u64) -> Route {
        Route::new(
            RouteId::new(id),
            ApplicationId::new(application),
            DeviceId::new(output),
        )
    }

    #[test]
    fn prevents_duplicate_application_device_pairs() {
        let mut graph = RoutingGraph::new();
        let app = ApplicationId::new(1);
        let device = DeviceId::new(2);

        graph.add(app, device).unwrap();
        assert!(graph.add(app, device).is_err());
    }

    #[test]
    fn supports_fan_out_to_multiple_devices() {
        let mut graph = RoutingGraph::new();
        let app = ApplicationId::new(1);

        let first = graph.add(app, DeviceId::new(11)).unwrap();
        let second = graph.add(app, DeviceId::new(10)).unwrap();

        assert_eq!(
            graph.outputs_for_application(app),
            vec![DeviceId::new(11), DeviceId::new(10)]
        );
        assert_eq!(graph.routes_for_application(app).count(), 2);
        assert_eq!(graph.lifecycle(first), Some(&RouteLifecycle::Pending));
        assert_eq!(graph.lifecycle(second), Some(&RouteLifecycle::Pending));
    }

    #[test]
    fn mute_and_gain_affect_effective_gain() {
        let mut graph = RoutingGraph::new();
        let route = graph.add(ApplicationId::new(1), DeviceId::new(2)).unwrap();

        graph.set_gain(route, Volume::new(0.5).unwrap()).unwrap();
        assert!((graph.routes()[0].effective_gain() - 0.5).abs() < f32::EPSILON);

        graph.set_muted(route, true).unwrap();
        assert_eq!(graph.routes()[0].effective_gain(), 0.0);
    }

    #[test]
    fn lifecycle_transitions_accept_valid_paths() {
        let mut graph = RoutingGraph::new();
        let id = graph.add(ApplicationId::new(1), DeviceId::new(2)).unwrap();

        graph.set_lifecycle(id, RouteLifecycle::Active).unwrap();
        assert!(graph.lifecycle(id).unwrap().is_active());

        // Duplicate confirmation is a harmless no-op.
        graph.set_lifecycle(id, RouteLifecycle::Active).unwrap();

        graph
            .set_lifecycle(
                id,
                RouteLifecycle::Unavailable("device unplugged".to_owned()),
            )
            .unwrap();
        assert!(graph.lifecycle(id).unwrap().is_unavailable());

        // Recovery must pass through Pending.
        graph.set_lifecycle(id, RouteLifecycle::Pending).unwrap();
        graph.set_lifecycle(id, RouteLifecycle::Active).unwrap();
        graph
            .set_lifecycle(id, RouteLifecycle::Error("capture failed".to_owned()))
            .unwrap();
        graph.set_lifecycle(id, RouteLifecycle::Pending).unwrap();
        graph.set_lifecycle(id, RouteLifecycle::Active).unwrap();
    }

    #[test]
    fn lifecycle_transitions_reject_invalid_jumps() {
        let mut graph = RoutingGraph::new();
        let id = graph.add(ApplicationId::new(1), DeviceId::new(2)).unwrap();

        graph
            .set_lifecycle(id, RouteLifecycle::Unavailable("missing".to_owned()))
            .unwrap();
        let result = graph.set_lifecycle(id, RouteLifecycle::Active);
        assert!(matches!(
            result,
            Err(CoreError::InvalidRouteTransition { .. })
        ));
        assert!(graph.lifecycle(id).unwrap().is_unavailable());

        graph.set_lifecycle(id, RouteLifecycle::Pending).unwrap();
        graph
            .set_lifecycle(id, RouteLifecycle::Error("failed".to_owned()))
            .unwrap();
        assert!(graph.set_lifecycle(id, RouteLifecycle::Active).is_err());
    }

    #[test]
    fn lifecycle_of_missing_route_is_rejected() {
        let mut graph = RoutingGraph::new();
        assert!(matches!(
            graph.set_lifecycle(RouteId::new(9), RouteLifecycle::Active),
            Err(CoreError::RouteNotFound(_))
        ));
    }

    #[test]
    fn removing_a_route_drops_its_lifecycle() {
        let mut graph = RoutingGraph::new();
        let id = graph.add(ApplicationId::new(1), DeviceId::new(2)).unwrap();
        graph.set_lifecycle(id, RouteLifecycle::Active).unwrap();
        graph.remove(id).unwrap();

        assert!(graph.lifecycle(id).is_none());
        assert!(graph.is_empty());
    }

    #[test]
    fn inserts_restored_routes_as_pending() {
        let routes = vec![route(2, 1, 10), route(7, 1, 11), route(3, 2, 10)];
        let graph = RoutingGraph::from_routes(routes).unwrap();

        assert_eq!(graph.len(), 3);
        for route in graph.routes() {
            assert_eq!(graph.lifecycle(route.id), Some(&RouteLifecycle::Pending));
        }
        // The next generated ID continues after the highest restored route.
        let mut graph = graph;
        let next = graph.add(ApplicationId::new(9), DeviceId::new(99)).unwrap();
        assert_eq!(next, RouteId::new(8));
    }

    #[test]
    fn restored_graph_rejects_duplicates() {
        assert!(RoutingGraph::from_routes(vec![route(1, 1, 10), route(2, 1, 10)]).is_err());
        assert!(RoutingGraph::from_routes(vec![route(1, 1, 10), route(1, 2, 11)]).is_err());
    }

    #[test]
    fn round_trips_through_serde_without_lifecycle_state() {
        let mut graph = RoutingGraph::new();
        let first = graph.add(ApplicationId::new(1), DeviceId::new(2)).unwrap();
        let second = graph.add(ApplicationId::new(1), DeviceId::new(3)).unwrap();
        graph.set_gain(first, Volume::new(0.25).unwrap()).unwrap();
        graph.set_muted(second, true).unwrap();
        graph.set_keep_original_output(second, true).unwrap();
        graph.set_lifecycle(first, RouteLifecycle::Active).unwrap();

        let json = serde_json::to_string(&graph).unwrap();
        assert!(!json.contains("lifecycle"));
        assert!(!json.contains("Active"));

        let restored: RoutingGraph = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.routes(), graph.routes());
        // Runtime state is rebuilt as pending instead of trusting saved state.
        assert_eq!(restored.lifecycle(first), Some(&RouteLifecycle::Pending));
        assert_eq!(restored.lifecycle(second), Some(&RouteLifecycle::Pending));

        // IDs keep advancing after a round trip.
        let mut restored = restored;
        assert_eq!(
            restored
                .add(ApplicationId::new(4), DeviceId::new(5))
                .unwrap(),
            RouteId::new(3)
        );
    }

    #[test]
    fn deserialization_rejects_duplicate_routes() {
        let json = r#"{"routes":[
            {"id":1,"application":1,"output":2,"gain":1.0,"mute":"Unmuted","enabled":true},
            {"id":2,"application":1,"output":2,"gain":1.0,"mute":"Unmuted","enabled":true}
        ],"next_route_id":2}"#;
        assert!(serde_json::from_str::<RoutingGraph>(json).is_err());
    }

    #[test]
    fn retargeting_rejects_duplicates_and_resets_to_pending() {
        let mut graph = RoutingGraph::new();
        let app = ApplicationId::new(1);
        let first = graph.add(app, DeviceId::new(10)).unwrap();
        let second = graph.add(app, DeviceId::new(11)).unwrap();
        graph.set_lifecycle(first, RouteLifecycle::Active).unwrap();

        assert!(matches!(
            graph.set_output(first, DeviceId::new(11)),
            Err(CoreError::DuplicateRoute { .. })
        ));

        graph.set_output(first, DeviceId::new(12)).unwrap();
        assert_eq!(graph.route(first).unwrap().output, DeviceId::new(12));
        assert_eq!(graph.lifecycle(first), Some(&RouteLifecycle::Pending));
        assert_eq!(graph.route(second).unwrap().output, DeviceId::new(11));
        assert!(matches!(
            graph.set_output(RouteId::new(99), DeviceId::new(1)),
            Err(CoreError::RouteNotFound(_))
        ));
    }

    #[test]
    fn property_adding_and_removing_never_leaves_duplicates_or_stale_lifecycles() {
        // Deterministic property test: run a long pseudo-random add/remove
        // sequence and check the invariants after every step.
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };

        let mut graph = RoutingGraph::new();
        for step in 0..2_000 {
            let application = ApplicationId::new(next() % 12);
            let output = DeviceId::new(next() % 8);

            if next() % 3 == 0 && !graph.routes().is_empty() {
                let index = (next() as usize) % graph.routes().len();
                let id = graph.routes()[index].id;
                graph.remove(id).unwrap();
            } else {
                let _ = graph.add(application, output);
            }

            let routes = graph.routes();
            for (index, route) in routes.iter().enumerate() {
                assert!(
                    graph.lifecycle(route.id).is_some(),
                    "route {route:?} lost its lifecycle at step {step}"
                );
                for other in &routes[index + 1..] {
                    assert!(route.id != other.id, "duplicate route id at step {step}");
                    assert!(
                        !(route.application == other.application && route.output == other.output),
                        "duplicate application/output pair at step {step}"
                    );
                }
            }
            assert_eq!(graph.lifecycles.len(), graph.len());
        }
    }
}
