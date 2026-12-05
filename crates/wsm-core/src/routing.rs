//! The routing graph: which applications play through which devices.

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

/// In-memory routing graph. The engine reconciles against this state.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RoutingGraph {
    routes: Vec<Route>,
    next_route_id: u64,
}

impl RoutingGraph {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn routes(&self) -> &[Route] {
        &self.routes
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.routes.is_empty()
    }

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
        Ok(id)
    }

    pub fn remove(&mut self, id: RouteId) -> Result<Route, CoreError> {
        let index = self
            .routes
            .iter()
            .position(|route| route.id == id)
            .ok_or(CoreError::RouteNotFound(id))?;
        Ok(self.routes.remove(index))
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

    #[must_use]
    pub fn routes_for_application(&self, application: ApplicationId) -> impl Iterator<Item = &Route> {
        self.routes
            .iter()
            .filter(move |route| route.application == application)
    }

    #[must_use]
    pub fn routes_for_output(&self, output: DeviceId) -> impl Iterator<Item = &Route> {
        self.routes
            .iter()
            .filter(move |route| route.output == output)
    }

    #[must_use]
    pub fn outputs_for_application(&self, application: ApplicationId) -> Vec<DeviceId> {
        self.routes_for_application(application)
            .map(|route| route.output)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::RoutingGraph;
    use crate::{ApplicationId, DeviceId, Volume};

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

        graph.add(app, DeviceId::new(10)).unwrap();
        graph.add(app, DeviceId::new(11)).unwrap();

        assert_eq!(graph.outputs_for_application(app).len(), 2);
    }

    #[test]
    fn mute_and_gain_affect_effective_gain() {
        let mut graph = RoutingGraph::new();
        let route = graph
            .add(ApplicationId::new(1), DeviceId::new(2))
            .unwrap();

        graph.set_gain(route, Volume::new(0.5).unwrap()).unwrap();
        assert!((graph.routes()[0].effective_gain() - 0.5).abs() < f32::EPSILON);

        graph.set_muted(route, true).unwrap();
        assert_eq!(graph.routes()[0].effective_gain(), 0.0);
    }
}
