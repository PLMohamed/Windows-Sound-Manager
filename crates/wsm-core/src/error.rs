//! Domain errors.

use crate::ids::{ApplicationId, DeviceId};

#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("invalid audio format: {0}")]
    InvalidFormat(String),

    #[error("invalid volume value: {0}")]
    InvalidVolume(f32),

    #[error("device not found: {0}")]
    DeviceNotFound(DeviceId),

    #[error("application not found: {0}")]
    ApplicationNotFound(ApplicationId),

    #[error("a route already exists for application {application} on device {output}")]
    DuplicateRoute {
        application: ApplicationId,
        output: DeviceId,
    },

    #[error("route not found: {0}")]
    RouteNotFound(crate::ids::RouteId),
}
