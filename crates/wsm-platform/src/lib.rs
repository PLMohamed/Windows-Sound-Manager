//! Windows platform adapters.
//!
//! The domain never sees COM objects. This crate owns initialization, endpoint
//! and session enumeration, notifications, and the conversion into
//! [`wsm_core`] values. The implementations are intentionally thin so the rest
//! of the application can be developed and tested without a live audio device.

pub mod com;
pub mod devices;
pub mod error;
pub mod notifications;
pub mod sessions;

pub use error::PlatformError;
