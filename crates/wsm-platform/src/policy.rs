//! Default audio endpoint policy.
//!
//! Windows does not expose a documented public API for changing the default
//! audio endpoint. `IPolicyConfig` is the long-standing undocumented interface
//! used by the Windows Settings app and third-party endpoint switchers. It is
//! isolated in this module; callers fall back to the documented Settings deep
//! link when the interface is unavailable.

#![allow(non_snake_case)]

#[cfg(windows)]
pub(crate) use windows_policy::set_default_endpoint;

/// Switches the default playback endpoint for all three console roles.
#[cfg(not(windows))]
pub(crate) fn set_default_endpoint(_endpoint_id: &str) -> Result<(), crate::PlatformError> {
    Err(crate::PlatformError::Unsupported(
        "default endpoint switching is only available on Windows",
    ))
}

#[cfg(windows)]
mod windows_policy {
    use windows::Win32::Media::Audio::{ERole, eCommunications, eConsole, eMultimedia};
    use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
    use windows::core::{GUID, HRESULT, PCWSTR, interface};

    use crate::PlatformError;

    /// `CLSID_CPolicyConfigClient`.
    const CLSID_CPOLICYCONFIGCLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

    /// The subset of `IPolicyConfig` needed to switch the default endpoint.
    ///
    /// Every preceding method is declared so `SetDefaultEndpoint` lands in the
    /// correct vtable slot. Only `SetDefaultEndpoint` is ever called; the
    /// pointer-typed parameters of the others are never dereferenced.
    #[interface("f8679f50-850a-41cf-9c72-430f290290c8")]
    unsafe trait IPolicyConfig: windows_core::IUnknown {
        fn GetMixFormat(&self, device_id: PCWSTR, format: *mut *mut core::ffi::c_void) -> HRESULT;
        fn GetDeviceFormat(
            &self,
            device_id: PCWSTR,
            default_format: i32,
            format: *mut *mut core::ffi::c_void,
        ) -> HRESULT;
        fn ResetDeviceFormat(&self, device_id: PCWSTR) -> HRESULT;
        fn SetDeviceFormat(
            &self,
            device_id: PCWSTR,
            endpoint_format: *const core::ffi::c_void,
            mix_format: *const core::ffi::c_void,
        ) -> HRESULT;
        fn GetProcessingPeriod(
            &self,
            device_id: PCWSTR,
            default_period: i32,
            default_period_out: *mut i64,
            minimum_period_out: *mut i64,
        ) -> HRESULT;
        fn SetProcessingPeriod(&self, device_id: PCWSTR, period: *const i64) -> HRESULT;
        fn GetShareMode(&self, device_id: PCWSTR, mode: *mut core::ffi::c_void) -> HRESULT;
        fn SetShareMode(&self, device_id: PCWSTR, mode: *const core::ffi::c_void) -> HRESULT;
        fn GetPropertyValue(
            &self,
            device_id: PCWSTR,
            key: *const windows::Win32::Foundation::PROPERTYKEY,
            value: *mut windows::Win32::System::Com::StructuredStorage::PROPVARIANT,
        ) -> HRESULT;
        fn SetPropertyValue(
            &self,
            device_id: PCWSTR,
            key: *const windows::Win32::Foundation::PROPERTYKEY,
            value: *const windows::Win32::System::Com::StructuredStorage::PROPVARIANT,
        ) -> HRESULT;
        fn SetDefaultEndpoint(
            &self,
            device_id: PCWSTR,
            role: windows::Win32::Media::Audio::ERole,
        ) -> HRESULT;
    }

    pub(crate) fn set_default_endpoint(endpoint_id: &str) -> Result<(), PlatformError> {
        // SAFETY: COM is initialized on the platform worker thread. The policy
        // client is a local COM object released at the end of this function.
        let policy: IPolicyConfig = unsafe {
            CoCreateInstance(
                &CLSID_CPOLICYCONFIGCLIENT,
                None::<&windows_core::IUnknown>,
                CLSCTX_ALL,
            )
        }
        .map_err(|error| {
            PlatformError::from_windows("CoCreateInstance(CPolicyConfigClient)", error)
        })?;

        let wide: Vec<u16> = endpoint_id
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let device = PCWSTR::from_raw(wide.as_ptr());

        // The console role is the one users mean by "default device". The
        // other two roles are updated best-effort, matching the Settings app,
        // because some drivers reject them even when the console role works.
        set_role(&policy, device, eConsole)?;

        for role in [eMultimedia, eCommunications] {
            if let Err(error) = set_role(&policy, device, role) {
                tracing::warn!(%error, "could not update a secondary default audio role");
            }
        }

        Ok(())
    }

    fn set_role(policy: &IPolicyConfig, device: PCWSTR, role: ERole) -> Result<(), PlatformError> {
        // SAFETY: the policy client and the NUL-terminated endpoint string are
        // alive for the duration of the call.
        let result = unsafe { policy.SetDefaultEndpoint(device, role) };
        result.ok().map_err(|error| {
            PlatformError::from_windows("IPolicyConfig::SetDefaultEndpoint", error)
        })
    }
}
