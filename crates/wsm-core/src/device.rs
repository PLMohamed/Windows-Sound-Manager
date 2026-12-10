//! Audio endpoint domain types.

use serde::{Deserialize, Serialize};

use crate::{CoreError, DeviceId, MuteState, Volume};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeviceDirection {
    Render,
    Capture,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeviceKind {
    Speakers,
    Headphones,
    Headset,
    Bluetooth,
    Hdmi,
    Usb,
    Virtual,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeviceState {
    Active,
    Disabled,
    Unplugged,
    NotPresent,
    Unknown,
}

/// A validated interleaved PCM format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioFormat {
    sample_rate: u32,
    channels: u16,
    bits_per_sample: u16,
}

impl AudioFormat {
    pub const CD_QUALITY: Self = Self {
        sample_rate: 44_100,
        channels: 2,
        bits_per_sample: 16,
    };

    pub const STUDIO_QUALITY: Self = Self {
        sample_rate: 48_000,
        channels: 2,
        bits_per_sample: 32,
    };

    pub fn new(sample_rate: u32, channels: u16, bits_per_sample: u16) -> Result<Self, CoreError> {
        if sample_rate == 0 {
            return Err(CoreError::InvalidFormat(
                "sample rate must be greater than zero".into(),
            ));
        }
        if channels == 0 {
            return Err(CoreError::InvalidFormat(
                "channel count must be greater than zero".into(),
            ));
        }
        if bits_per_sample == 0 {
            return Err(CoreError::InvalidFormat(
                "bits per sample must be greater than zero".into(),
            ));
        }

        Ok(Self {
            sample_rate,
            channels,
            bits_per_sample,
        })
    }

    #[must_use]
    pub const fn sample_rate(self) -> u32 {
        self.sample_rate
    }

    #[must_use]
    pub const fn channels(self) -> u16 {
        self.channels
    }

    #[must_use]
    pub const fn bits_per_sample(self) -> u16 {
        self.bits_per_sample
    }

    #[must_use]
    pub const fn bytes_per_sample(self) -> u16 {
        self.bits_per_sample / 8
    }

    #[must_use]
    pub const fn frame_size(self) -> usize {
        self.bytes_per_sample() as usize * self.channels as usize
    }

    #[must_use]
    pub const fn bytes_per_second(self) -> u32 {
        self.sample_rate * self.frame_size() as u32
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceCapabilities {
    pub min_sample_rate: u32,
    pub max_sample_rate: u32,
    pub max_channels: u16,
    pub supports_exclusive_mode: bool,
    pub supports_event_driven_mode: bool,
}

impl Default for DeviceCapabilities {
    fn default() -> Self {
        Self {
            min_sample_rate: 44_100,
            max_sample_rate: 48_000,
            max_channels: 2,
            supports_exclusive_mode: false,
            supports_event_driven_mode: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioDevice {
    pub id: DeviceId,
    pub name: String,
    pub kind: DeviceKind,
    pub direction: DeviceDirection,
    pub state: DeviceState,
    pub is_default: bool,
    pub format: AudioFormat,
    pub capabilities: DeviceCapabilities,
    pub volume: Volume,
    pub muted: MuteState,
}

impl AudioDevice {
    #[must_use]
    pub fn is_available(&self) -> bool {
        self.state == DeviceState::Active
    }
}

#[cfg(test)]
mod tests {
    use super::{AudioDevice, AudioFormat, DeviceCapabilities};
    use crate::{DeviceDirection, DeviceId, DeviceKind, DeviceState, MuteState, Volume};

    fn sample_device(state: DeviceState) -> AudioDevice {
        AudioDevice {
            id: DeviceId::new(1),
            name: "Speakers".to_owned(),
            kind: DeviceKind::Speakers,
            direction: DeviceDirection::Render,
            state,
            is_default: false,
            format: AudioFormat::CD_QUALITY,
            capabilities: DeviceCapabilities::default(),
            volume: Volume::UNITY,
            muted: MuteState::Unmuted,
        }
    }

    #[test]
    fn computes_frame_and_byte_rates() {
        let format = AudioFormat::new(48_000, 2, 32).unwrap();
        assert_eq!(format.frame_size(), 8);
        assert_eq!(format.bytes_per_second(), 384_000);
    }

    #[test]
    fn rejects_zero_values() {
        assert!(AudioFormat::new(0, 2, 16).is_err());
        assert!(AudioFormat::new(48_000, 0, 16).is_err());
        assert!(AudioFormat::new(48_000, 2, 0).is_err());
    }

    #[test]
    fn only_active_devices_are_available() {
        assert!(sample_device(DeviceState::Active).is_available());
        for state in [
            DeviceState::Disabled,
            DeviceState::Unplugged,
            DeviceState::NotPresent,
            DeviceState::Unknown,
        ] {
            assert!(!sample_device(state).is_available());
        }
    }
}
