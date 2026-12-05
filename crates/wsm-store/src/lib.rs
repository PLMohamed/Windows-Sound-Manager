//! Persistence for settings and routing profiles.

pub mod error;
pub mod profiles;
pub mod settings;

pub use error::StoreError;
pub use profiles::{Profile, ProfileCollection};
pub use settings::{AppSettings, SettingsStore, ThemePreference};
