//! Persistence for settings and routing profiles.

mod atomic;
pub mod error;
pub mod handoff;
pub mod profiles;
pub mod routing;
pub mod settings;

pub use error::StoreError;
pub use handoff::{HANDOFF_SCHEMA_VERSION, HandoffStore, LoadedHandoffs, RecordedSessionMute};
pub use profiles::{Profile, ProfileCollection};
pub use routing::{LoadedRouting, ROUTING_SCHEMA_VERSION, RoutingStore};
pub use settings::{AppSettings, SettingsStore, ThemePreference};
