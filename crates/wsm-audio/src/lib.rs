//! Audio engine foundation.
//!
//! The real engine will own WASAPI capture/render clients on a dedicated
//! real-time thread. This crate currently defines the boundaries and the pure
//! mixing primitives that can be tested without audio hardware.

pub mod engine;
pub mod error;
pub mod mixer;

pub use engine::{AudioEngine, EngineConfig, EngineState, NullEngine};
pub use error::AudioError;
