//! Audio engine errors.

#[derive(Debug, thiserror::Error)]
pub enum AudioError {
    #[error("audio engine is not available: {0}")]
    Unavailable(&'static str),

    #[error("invalid engine configuration: {0}")]
    InvalidConfig(&'static str),

    #[error("audio device failed: {0}")]
    DeviceFailure(String),

    #[error("capture session failed: {0}")]
    CaptureFailure(String),
}
