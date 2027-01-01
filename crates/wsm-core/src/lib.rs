//! Pure domain model for Windows Sound Manager.
//!
//! This crate has no knowledge of Windows, COM, WASAPI, or GPUI. It defines the
//! identifiers and value types shared by the platform adapters, the audio
//! engine, persistence, and the UI.

pub mod application;
pub mod device;
pub mod error;
pub mod ids;
pub mod routing;
pub mod volume;

pub use application::{AppIdentity, AudioApplication, AudioSession, ProcessId, SessionState};
pub use device::{
    AudioDevice, AudioFormat, DeviceCapabilities, DeviceDirection, DeviceKind, DeviceState,
};
pub use error::CoreError;
pub use ids::{ApplicationId, DeviceId, ProfileId, RouteId, SessionId, SourceId, fnv1a64};
pub use routing::{Route, RouteLifecycle, RoutingGraph};
pub use volume::{MuteState, Volume};
