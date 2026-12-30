//! Audio engine errors.

#[derive(Debug, thiserror::Error)]
pub enum AudioError {
    #[error("audio engine is not available: {0}")]
    Unavailable(&'static str),

    #[error("invalid engine configuration: {0}")]
    InvalidConfig(&'static str),

    #[error("audio device failed: {0}")]
    DeviceFailure(String),

    #[error("audio device was invalidated: {0}")]
    DeviceInvalidated(String),

    #[error("audio format negotiation failed: {0}")]
    FormatNegotiation(String),

    #[error("capture session failed: {0}")]
    CaptureFailure(String),

    #[error("capture source ended: {0}")]
    CaptureEnded(String),

    #[error("audio thread failed: {0}")]
    ThreadFailure(String),
}
