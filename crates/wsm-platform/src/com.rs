//! COM apartment management.
//!
//! WASAPI clients are COM objects. The application initializes a
//! multi-threaded apartment on the dedicated platform worker thread instead of
//! on the GPUI thread. This type balances `CoInitializeEx`/`CoUninitialize`.

use crate::PlatformError;

#[must_use = "dropping the guard immediately uninitializes COM for the thread"]
#[derive(Debug)]
pub struct ComApartment {
    #[cfg(windows)]
    _private: (),
}

impl ComApartment {
    /// Initializes a multi-threaded apartment on the current thread.
    ///
    /// `S_FALSE` means COM was already initialized on this thread with the same
    /// apartment model. It is treated as success and still balanced by the
    /// guard, exactly like a fresh `S_OK`.
    #[cfg(windows)]
    pub fn initialize_mta() -> Result<Self, PlatformError> {
        use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

        // SAFETY: `CoInitializeEx` is called on the current thread. When it
        // returns success (including `S_FALSE`), dropping the returned guard
        // calls `CoUninitialize` exactly once on the same thread.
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
        // `CoInitializeEx` call on the same thread, and each guard calls
        // `CoUninitialize` exactly once.
        unsafe { CoUninitialize() };
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::ComApartment;

    #[test]
    fn initializes_and_drops_repeatedly() {
        for _ in 0..8 {
            let apartment = ComApartment::initialize_mta().expect("COM should initialize");
            drop(apartment);
        }
    }
}
