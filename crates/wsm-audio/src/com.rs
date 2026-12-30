//! Shared COM and Win32 handle helpers for the audio backends.
//!
//! Both the capture and render backends run on dedicated MTA threads. These
//! wrappers keep the apartment and event-handle lifetime rules in one place.

#[cfg(windows)]
use windows::Win32::Foundation::{CloseHandle, HANDLE};
#[cfg(windows)]
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
#[cfg(windows)]
use windows::Win32::System::Threading::CreateEventW;

/// Owns the COM initialization of an audio thread.
#[cfg(windows)]
pub(crate) struct ComApartment;

#[cfg(windows)]
impl ComApartment {
    /// Initializes the current thread as a multithreaded apartment.
    pub(crate) fn init() -> windows::core::Result<Self> {
        // SAFETY: called once per audio thread before any COM object is
        // created on it. MTA matches the audio engine's worker model.
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
            .ok()
            .map(|()| Self)
    }
}

#[cfg(windows)]
impl Drop for ComApartment {
    fn drop(&mut self) {
        // SAFETY: balances the successful `CoInitializeEx` in `init`.
        unsafe { CoUninitialize() };
    }
}

/// Owns a Win32 event handle and closes it on drop.
#[cfg(windows)]
pub(crate) struct EventHandle(pub(crate) HANDLE);

#[cfg(windows)]
impl EventHandle {
    /// Creates an auto-reset event.
    pub(crate) fn create() -> windows::core::Result<Self> {
        // SAFETY: no security attributes, manual reset, initially unsignaled,
        // and no name; the returned handle is owned by this wrapper.
        unsafe { CreateEventW(None, false, false, None) }.map(Self)
    }
}

#[cfg(windows)]
impl Drop for EventHandle {
    fn drop(&mut self) {
        // SAFETY: the handle was created by `CreateEventW` and is closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}
