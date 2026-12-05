//! Volume and mute value objects.

use serde::{Deserialize, Serialize};

use crate::CoreError;

/// A normalized linear gain in the inclusive range `0.0..=1.0`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Volume(f32);

impl Volume {
    pub const SILENT: Self = Self(0.0);
    pub const UNITY: Self = Self(1.0);

    /// Creates a volume, rejecting values outside the normalized range.
    pub fn new(value: f32) -> Result<Self, CoreError> {
        if value.is_finite() && (0.0..=1.0).contains(&value) {
            Ok(Self(value))
        } else {
            Err(CoreError::InvalidVolume(value))
        }
    }

    /// Clamps any finite value into the valid range.
    #[must_use]
    pub fn clamped(value: f32) -> Self {
        if value.is_finite() {
            Self(value.clamp(0.0, 1.0))
        } else {
            Self::SILENT
        }
    }

    #[must_use]
    pub const fn value(self) -> f32 {
        self.0
    }

    #[must_use]
    pub fn is_silent(self) -> bool {
        self.0 <= f32::EPSILON
    }

    /// Converts the linear gain to decibels. Silence has no finite dB value.
    #[must_use]
    pub fn to_db(self) -> Option<f32> {
        if self.is_silent() {
            None
        } else {
            Some(20.0 * self.0.log10())
        }
    }

    /// Builds a volume from decibels, clamping the result to the normalized range.
    #[must_use]
    pub fn from_db(db: f32) -> Self {
        if db.is_finite() {
            Self::clamped(10f32.powf(db / 20.0))
        } else {
            Self::SILENT
        }
    }
}

impl Default for Volume {
    fn default() -> Self {
        Self::UNITY
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MuteState {
    #[default]
    Unmuted,
    Muted,
}

impl MuteState {
    #[must_use]
    pub const fn is_muted(self) -> bool {
        matches!(self, Self::Muted)
    }

    #[must_use]
    pub const fn toggled(self) -> Self {
        match self {
            Self::Muted => Self::Unmuted,
            Self::Unmuted => Self::Muted,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{MuteState, Volume};

    #[test]
    fn rejects_out_of_range_values() {
        assert!(Volume::new(-0.1).is_err());
        assert!(Volume::new(1.1).is_err());
        assert!(Volume::new(f32::NAN).is_err());
    }

    #[test]
    fn clamps_instead_of_failing() {
        assert_eq!(Volume::clamped(-1.0), Volume::SILENT);
        assert_eq!(Volume::clamped(2.0), Volume::UNITY);
    }

    #[test]
    fn converts_between_db_and_linear() {
        assert_eq!(Volume::from_db(0.0), Volume::UNITY);
        assert!(Volume::from_db(-6.0).value() < 0.51);
        assert_eq!(Volume::SILENT.to_db(), None);
    }

    #[test]
    fn mute_toggles() {
        assert_eq!(MuteState::Unmuted.toggled(), MuteState::Muted);
        assert!(MuteState::Muted.is_muted());
    }
}
