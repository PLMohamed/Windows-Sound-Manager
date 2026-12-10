//! Windows shell helpers.

use crate::PlatformError;

/// Opens the Windows sound settings page.
///
/// Default-device switching uses the documented Settings UI rather than the
/// undocumented `IPolicyConfig` interface. See Phase 1 task 01-03.
#[cfg(windows)]
pub(crate) fn open_sound_settings() -> Result<(), PlatformError> {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::{HSTRING, PCWSTR};

    let operation = HSTRING::from("open");
    let target = HSTRING::from("ms-settings:sound");

    // SAFETY: the strings are valid for the duration of the call and the
    // remaining parameters are null or a standard show command.
    let result = unsafe {
        ShellExecuteW(
            None,
            &operation,
            &target,
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };

    if result.0 as isize <= 32 {
        return Err(PlatformError::WindowsApi {
            operation: "ShellExecuteW(ms-settings:sound)",
            code: result.0 as i32,
        });
    }

    Ok(())
}

#[cfg(not(windows))]
pub(crate) fn open_sound_settings() -> Result<(), PlatformError> {
    Err(PlatformError::Unsupported(
        "Windows sound settings are only available on Windows",
    ))
}
