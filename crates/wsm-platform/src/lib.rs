//! Windows platform adapters.
//!
//! The domain never sees COM objects. This crate owns initialization, endpoint
//! and session enumeration, notifications, and the conversion into
//! [`wsm_core`] values. All COM work runs on the dedicated platform worker
//! thread ([`PlatformWorker`]); the UI only exchanges owned values and commands.

pub mod com;
pub mod devices;
pub mod error;
pub mod notifications;
pub mod sessions;
pub mod worker;

mod policy;
mod shell;

pub use devices::{DeviceControl, DeviceProvider, EndpointLevel, stable_device_id};
pub use error::PlatformError;
pub use notifications::{PlatformEvent, PlatformEventSink};
pub use worker::{PlatformCommand, PlatformWorker};
