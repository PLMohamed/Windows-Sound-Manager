//! COM apartment management.
//!
//! WASAPI clients are COM objects. The application initializes a
//! multi-threaded apartment on the dedicated audio worker thread instead of on
//! the GPUI thread. This type balances `CoInitializeEx`/`CoUninitialize`.

use crate::PlatformError;

#[derive(Debug)]
pub struct ComApartment {
    #[cfg(windows)]
    _private: (),
}

impl ComApartment {
    /// Initializes a multi-threaded apartment on the current thread.
    #[cfg(windows)]
    pub fn initialize_mta() -> Result<Self, PlatformError> {
        use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

        // SAFETY: the caller is responsible for calling this on a thread that
        // will keep the returned guard alive for the lifetime of its COM use.
        let result = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if result.0 < 0 {
            return Err(PlatformError::ComInitialization(result.0));
        }

        Ok(Self { _private: () })
    }

    /// Initializes a multi-threaded apartment on the current thread.
    #[cfg(not(windows))]
    pub fn initialize_mta() -> Result<Self, PlatformError> {
        Err(PlatformError::Unsupported(
            "COM is only available on Windows",
        ))
    }
}

#[cfg(windows)]
impl Drop for ComApartment {
    fn drop(&mut self) {
        use windows::Win32::System::Com::CoUninitialize;

        // SAFETY: this guard is only constructed after a successful
        // CoInitializeEx call on the same thread.
        unsafe { CoUninitialize() };
    }
}
