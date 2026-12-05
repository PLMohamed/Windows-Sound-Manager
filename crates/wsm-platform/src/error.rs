//! Platform adapter errors.

#[derive(Debug, thiserror::Error)]
pub enum PlatformError {
    #[error("COM initialization failed with HRESULT 0x{0:08X}")]
    ComInitialization(i32),

    #[error("Windows audio API is unavailable: {0}")]
    WindowsAudio(String),

    #[error("the requested operation is not implemented yet: {0}")]
    NotImplemented(&'static str),

    #[error("platform unsupported on {0}")]
    Unsupported(&'static str),
}
