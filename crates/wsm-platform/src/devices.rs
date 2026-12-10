//! Audio endpoint discovery and control.
//!
//! Everything in this module that touches COM must run on the platform worker
//! thread, which owns the COM apartment and the `IMMDeviceEnumerator`. The
//! domain only ever sees owned [`wsm_core`] values.

use wsm_core::{
    AudioDevice, AudioFormat, DeviceCapabilities, DeviceDirection, DeviceId, DeviceKind,
    DeviceState, MuteState, Volume,
};

use crate::PlatformError;

/// Result of changing an endpoint's level or mute state.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EndpointLevel {
    pub volume: Volume,
    pub muted: MuteState,
}

/// Read access to the Windows render and capture endpoints.
///
/// Implementations own COM state and must stay on the platform worker thread.
pub trait DeviceProvider {
    fn devices(&mut self) -> Result<Vec<AudioDevice>, PlatformError>;
    fn default_device(&self, direction: DeviceDirection)
    -> Result<Option<DeviceId>, PlatformError>;
}

/// Endpoint operations performed by the platform adapter.
pub trait DeviceControl {
    fn set_volume(
        &mut self,
        device: DeviceId,
        volume: Volume,
    ) -> Result<EndpointLevel, PlatformError>;
    fn set_muted(&mut self, device: DeviceId, muted: bool) -> Result<EndpointLevel, PlatformError>;
    fn set_default(&mut self, device: DeviceId) -> Result<(), PlatformError>;
}

/// FNV-1a 64-bit hash of the endpoint ID string.
///
/// Endpoint IDs are opaque COM strings; the domain never sees them. Hashing
/// keeps `DeviceId` stable across refreshes and process restarts. The 64-bit
/// collision probability is negligible for a machine's endpoint count.
#[must_use]
pub fn stable_device_id(endpoint_id: &str) -> DeviceId {
    const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

    let mut hash = FNV_OFFSET_BASIS;
    for byte in endpoint_id.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    DeviceId::new(hash)
}

/// Maps `EndpointFormFactor` values to the domain device kind.
#[must_use]
pub fn device_kind_from_form_factor(form_factor: i32) -> DeviceKind {
    match form_factor {
        1 => DeviceKind::Speakers,
        3 => DeviceKind::Headphones,
        5 => DeviceKind::Headset,
        9 => DeviceKind::Hdmi,
        _ => DeviceKind::Other,
    }
}

/// Maps a raw `DEVICE_STATE` bit value to the domain state.
#[must_use]
pub fn device_state_from_raw(raw: u32) -> DeviceState {
    match raw {
        1 => DeviceState::Active,
        2 => DeviceState::Disabled,
        4 => DeviceState::NotPresent,
        8 => DeviceState::Unplugged,
        _ => DeviceState::Unknown,
    }
}

fn direction_rank(direction: DeviceDirection) -> u8 {
    match direction {
        DeviceDirection::Render => 0,
        DeviceDirection::Capture => 1,
    }
}

pub(crate) fn sort_devices(devices: &mut [AudioDevice]) {
    devices.sort_by(|left, right| {
        direction_rank(left.direction)
            .cmp(&direction_rank(right.direction))
            .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
    });
}

#[cfg(windows)]
pub(crate) use windows_backend::WindowsBackend as PlatformBackend;

#[cfg(not(windows))]
pub(crate) use unsupported_backend::UnsupportedBackend as PlatformBackend;

#[cfg(windows)]
mod windows_backend {
    use std::collections::HashMap;
    use std::ffi::c_void;
    use std::ptr;
    use std::sync::mpsc::Sender;

    use windows::Win32::Devices::FunctionDiscovery::{
        PKEY_Device_DeviceDesc, PKEY_Device_FriendlyName,
    };
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{
        DEVICE_STATE, DEVICE_STATE_ACTIVE, DEVICE_STATE_DISABLED, DEVICE_STATE_UNPLUGGED,
        EDataFlow, IAudioClient, IMMDevice, IMMDeviceCollection, IMMDeviceEnumerator,
        MMDeviceEnumerator, PKEY_AudioEndpoint_FormFactor, eCapture, eConsole, eRender,
    };
    use windows::Win32::System::Com::StructuredStorage::{
        PROPVARIANT, PropVariantToInt32, PropVariantToStringAlloc,
    };
    use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, STGM_READ};
    use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
    use windows::core::PCWSTR;

    use super::{
        AudioDevice, AudioFormat, DeviceCapabilities, DeviceControl, DeviceDirection, DeviceId,
        DeviceKind, DeviceProvider, EndpointLevel, MuteState, PlatformError, Volume,
        device_kind_from_form_factor, device_state_from_raw, sort_devices, stable_device_id,
    };
    use crate::notifications::NotificationGuard;
    use crate::worker::WorkerMessage;

    /// Endpoints shown by the app.
    ///
    /// `NOTPRESENT` endpoints are stale entries that Windows keeps for devices
    /// it has seen before. They are hidden by default in Windows Sound
    /// settings, and re-activating them can provoke notification storms, so
    /// they are excluded here instead of being surfaced as a noisy list.
    const VISIBLE_DEVICE_STATES: u32 =
        DEVICE_STATE_ACTIVE.0 | DEVICE_STATE_DISABLED.0 | DEVICE_STATE_UNPLUGGED.0;

    pub(crate) struct WindowsBackend {
        enumerator: IMMDeviceEnumerator,
        /// Maps the opaque domain ID back to the endpoint ID string used by COM.
        endpoints: HashMap<DeviceId, String>,
    }

    impl WindowsBackend {
        pub(crate) fn new() -> Result<Self, PlatformError> {
            // SAFETY: COM is initialized on the platform worker thread before
            // this call, and the returned enumerator stays on this thread.
            let enumerator: IMMDeviceEnumerator = unsafe {
                CoCreateInstance(
                    &MMDeviceEnumerator,
                    None::<&windows::core::IUnknown>,
                    CLSCTX_ALL,
                )
            }
            .map_err(|error| {
                PlatformError::from_windows("CoCreateInstance(MMDeviceEnumerator)", error)
            })?;

            Ok(Self {
                enumerator,
                endpoints: HashMap::new(),
            })
        }

        pub(crate) fn register_notifications(
            &self,
            sender: Sender<WorkerMessage>,
        ) -> Result<NotificationGuard, PlatformError> {
            NotificationGuard::register(&self.enumerator, sender)
        }

        pub(crate) fn enumerate(&mut self) -> Result<Vec<AudioDevice>, PlatformError> {
            let render_default = self.default_id(eRender);
            let capture_default = self.default_id(eCapture);

            self.endpoints.clear();
            let mut devices = Vec::new();

            for (flow, direction, default_id) in [
                (eRender, DeviceDirection::Render, render_default),
                (eCapture, DeviceDirection::Capture, capture_default),
            ] {
                let collection: IMMDeviceCollection =
                    // SAFETY: the enumerator lives on this thread; the returned
                    // collection is released when it goes out of scope.
                    unsafe {
                        self.enumerator.EnumAudioEndpoints(
                            flow,
                            DEVICE_STATE(VISIBLE_DEVICE_STATES),
                        )
                    }
                    .map_err(|error| {
                        PlatformError::from_windows("IMMDeviceEnumerator::EnumAudioEndpoints", error)
                    })?;

                // SAFETY: the collection is a valid COM object owned by this thread.
                let count = unsafe { collection.GetCount() }.map_err(|error| {
                    PlatformError::from_windows("IMMDeviceCollection::GetCount", error)
                })?;

                for index in 0..count {
                    match self.read_device(&collection, index, direction, default_id) {
                        Ok((device, endpoint_id)) => {
                            self.endpoints.insert(device.id, endpoint_id);
                            devices.push(device);
                        }
                        Err(error) => {
                            tracing::warn!(%error, index, "skipping audio endpoint");
                        }
                    }
                }
            }

            sort_devices(&mut devices);
            Ok(devices)
        }

        pub(crate) fn set_volume(
            &mut self,
            device: DeviceId,
            volume: Volume,
        ) -> Result<EndpointLevel, PlatformError> {
            let endpoint = self.endpoint_volume(device)?;
            // SAFETY: a null event context is valid for this call; the endpoint
            // interface was activated on this thread.
            unsafe { endpoint.SetMasterVolumeLevelScalar(volume.value(), ptr::null()) }.map_err(
                |error| {
                    PlatformError::from_windows(
                        "IAudioEndpointVolume::SetMasterVolumeLevelScalar",
                        error,
                    )
                },
            )?;
            read_level(&endpoint, volume)
        }

        pub(crate) fn set_muted(
            &mut self,
            device: DeviceId,
            muted: bool,
        ) -> Result<EndpointLevel, PlatformError> {
            let endpoint = self.endpoint_volume(device)?;
            // SAFETY: a null event context is valid for this call; the endpoint
            // interface was activated on this thread.
            unsafe { endpoint.SetMute(muted, ptr::null()) }.map_err(|error| {
                PlatformError::from_windows("IAudioEndpointVolume::SetMute", error)
            })?;
            read_level(&endpoint, Volume::UNITY)
        }

        pub(crate) fn open_sound_settings(&self) -> Result<(), PlatformError> {
            crate::shell::open_sound_settings()
        }

        pub(crate) fn set_default(&mut self, device: DeviceId) -> Result<(), PlatformError> {
            let endpoint = self
                .endpoints
                .get(&device)
                .ok_or(PlatformError::DeviceNotFound(device))?;

            crate::policy::set_default_endpoint(endpoint)
        }

        fn default_id(&self, flow: EDataFlow) -> Option<DeviceId> {
            // SAFETY: the enumerator is valid on this thread. A missing default
            // endpoint is a normal condition, not an error.
            let device = unsafe { self.enumerator.GetDefaultAudioEndpoint(flow, eConsole) }.ok()?;
            take_endpoint_id(&device)
                .ok()
                .map(|endpoint_id| stable_device_id(&endpoint_id))
        }

        fn read_device(
            &self,
            collection: &IMMDeviceCollection,
            index: u32,
            direction: DeviceDirection,
            default_id: Option<DeviceId>,
        ) -> Result<(AudioDevice, String), PlatformError> {
            // SAFETY: `index` is within the collection's reported count.
            let device: IMMDevice = unsafe { collection.Item(index) }
                .map_err(|error| PlatformError::from_windows("IMMDeviceCollection::Item", error))?;

            let endpoint_id = take_endpoint_id(&device)?;
            let id = stable_device_id(&endpoint_id);

            // SAFETY: the device is a valid COM object owned by this thread.
            let state = unsafe { device.GetState() }
                .map(|state| device_state_from_raw(state.0))
                .map_err(|error| PlatformError::from_windows("IMMDevice::GetState", error))?;

            let name = self
                .read_name(&device)
                .unwrap_or_else(|| "Unnamed audio endpoint".to_owned());
            let kind = self.read_kind(&device).unwrap_or(DeviceKind::Other);
            let format = self.read_format(&device).unwrap_or_else(|| {
                tracing::debug!(%id, "mix format unavailable; using fallback format");
                AudioFormat::STUDIO_QUALITY
            });
            let (volume, muted) = read_volume(&device);

            Ok((
                AudioDevice {
                    id,
                    name,
                    kind,
                    direction,
                    state,
                    is_default: default_id == Some(id),
                    format,
                    capabilities: DeviceCapabilities::default(),
                    volume,
                    muted,
                },
                endpoint_id,
            ))
        }

        fn read_name(&self, device: &IMMDevice) -> Option<String> {
            let store = self.property_store(device)?;
            read_string(&store, &PKEY_Device_FriendlyName)
                .or_else(|| read_string(&store, &PKEY_Device_DeviceDesc))
                .filter(|name| !name.trim().is_empty())
        }

        fn read_kind(&self, device: &IMMDevice) -> Option<DeviceKind> {
            let store = self.property_store(device)?;
            // SAFETY: `value` is a live PROPVARIANT owned by this thread.
            let form_factor = unsafe {
                PropVariantToInt32(&read_property(&store, &PKEY_AudioEndpoint_FormFactor)?)
            }
            .ok()?;
            Some(device_kind_from_form_factor(form_factor))
        }

        fn read_format(&self, device: &IMMDevice) -> Option<AudioFormat> {
            // SAFETY: activation and format queries are performed on the worker
            // thread that owns the device; the client is released immediately.
            let client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None) }.ok()?;

            let mut default_period = 0i64;
            let mut minimum_period = 0i64;
            // SAFETY: both pointers refer to live locals on this thread.
            if unsafe {
                client.GetDevicePeriod(Some(&mut default_period), Some(&mut minimum_period))
            }
            .is_ok()
            {
                tracing::trace!(
                    default_period,
                    minimum_period,
                    "read endpoint device period"
                );
            }

            // SAFETY: the audio client is live on this thread; the returned
            // pointer is owned by the caller and freed below.
            let mix_format = unsafe { client.GetMixFormat() }.ok()?;
            if mix_format.is_null() {
                return None;
            }

            // SAFETY: `GetMixFormat` returns a CoTaskMem-allocated
            // `WAVEFORMATEX`; copy the fields and free the allocation exactly once.
            let wave = unsafe { *mix_format };
            unsafe { CoTaskMemFree(Some(mix_format.cast::<c_void>().cast_const())) };

            AudioFormat::new(wave.nSamplesPerSec, wave.nChannels, wave.wBitsPerSample).ok()
        }

        fn property_store(&self, device: &IMMDevice) -> Option<IPropertyStore> {
            // SAFETY: the property store is opened on this thread and released
            // when it goes out of scope.
            unsafe { device.OpenPropertyStore(STGM_READ) }.ok()
        }

        fn endpoint_volume(&self, device: DeviceId) -> Result<IAudioEndpointVolume, PlatformError> {
            let endpoint = self
                .endpoints
                .get(&device)
                .ok_or(PlatformError::DeviceNotFound(device))?;
            let wide: Vec<u16> = endpoint.encode_utf16().chain(std::iter::once(0)).collect();

            // SAFETY: the enumerator is valid on this thread and `wide` is a
            // NUL-terminated string that outlives the call.
            let device = unsafe { self.enumerator.GetDevice(PCWSTR::from_raw(wide.as_ptr())) }
                .map_err(|error| {
                    PlatformError::from_windows("IMMDeviceEnumerator::GetDevice", error)
                })?;

            // SAFETY: the device is valid on this thread; the activation pointer
            // is null, which means "no activation parameters".
            unsafe { device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) }.map_err(|error| {
                PlatformError::from_windows("IMMDevice::Activate(IAudioEndpointVolume)", error)
            })
        }
    }

    impl DeviceProvider for WindowsBackend {
        fn devices(&mut self) -> Result<Vec<AudioDevice>, PlatformError> {
            self.enumerate()
        }

        fn default_device(
            &self,
            direction: DeviceDirection,
        ) -> Result<Option<DeviceId>, PlatformError> {
            let flow = match direction {
                DeviceDirection::Render => eRender,
                DeviceDirection::Capture => eCapture,
            };
            Ok(self.default_id(flow))
        }
    }

    impl DeviceControl for WindowsBackend {
        fn set_volume(
            &mut self,
            device: DeviceId,
            volume: Volume,
        ) -> Result<EndpointLevel, PlatformError> {
            WindowsBackend::set_volume(self, device, volume)
        }

        fn set_muted(
            &mut self,
            device: DeviceId,
            muted: bool,
        ) -> Result<EndpointLevel, PlatformError> {
            WindowsBackend::set_muted(self, device, muted)
        }

        fn set_default(&mut self, device: DeviceId) -> Result<(), PlatformError> {
            WindowsBackend::set_default(self, device)
        }
    }

    fn mute_state(muted: bool) -> MuteState {
        if muted {
            MuteState::Muted
        } else {
            MuteState::Unmuted
        }
    }

    fn take_endpoint_id(device: &IMMDevice) -> Result<String, PlatformError> {
        // SAFETY: the device is valid and `GetId` returns a CoTaskMem-allocated
        // NUL-terminated UTF-16 string owned by the caller.
        let value = unsafe { device.GetId() }
            .map_err(|error| PlatformError::from_windows("IMMDevice::GetId", error))?;

        // SAFETY: the pointer was allocated by `GetId` and is NUL-terminated.
        let converted = unsafe { value.to_string() };
        unsafe { CoTaskMemFree(Some(value.as_ptr().cast::<c_void>().cast_const())) };

        converted.map_err(|_| PlatformError::WindowsApi {
            operation: "decode endpoint id",
            code: 0,
        })
    }

    fn read_property(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<PROPVARIANT> {
        // SAFETY: the property store is live on this thread. The returned
        // PROPVARIANT clears itself on drop.
        unsafe { store.GetValue(key) }.ok()
    }

    fn read_string(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<String> {
        let value = read_property(store, key)?;
        // SAFETY: the PROPVARIANT is live; `PropVariantToStringAlloc` allocates
        // a NUL-terminated string that must be freed with CoTaskMemFree.
        let string_ptr = unsafe { PropVariantToStringAlloc(&value) }.ok()?;
        let converted = unsafe { string_ptr.to_string() };
        unsafe { CoTaskMemFree(Some(string_ptr.as_ptr().cast::<c_void>().cast_const())) };
        converted.ok()
    }

    fn read_volume(device: &IMMDevice) -> (Volume, MuteState) {
        // SAFETY: the device is valid on this thread; the endpoint volume
        // interface is released when it goes out of scope.
        let Ok(endpoint) = (unsafe { device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) })
        else {
            return (Volume::UNITY, MuteState::Unmuted);
        };

        // SAFETY: the endpoint volume interface is live on this thread.
        let volume = unsafe { endpoint.GetMasterVolumeLevelScalar() }
            .map(Volume::clamped)
            .unwrap_or(Volume::UNITY);
        // SAFETY: the same live endpoint volume interface is used.
        let muted = unsafe { endpoint.GetMute() }
            .map(|value| value.as_bool())
            .unwrap_or(false);

        (volume, mute_state(muted))
    }

    fn read_level(
        endpoint: &IAudioEndpointVolume,
        fallback_volume: Volume,
    ) -> Result<EndpointLevel, PlatformError> {
        // SAFETY: the endpoint interface is live on this thread.
        let volume = unsafe { endpoint.GetMasterVolumeLevelScalar() }
            .map(Volume::clamped)
            .unwrap_or(fallback_volume);
        // SAFETY: the same live endpoint volume interface is used.
        let muted = unsafe { endpoint.GetMute() }
            .map(|value| value.as_bool())
            .unwrap_or(false);

        Ok(EndpointLevel {
            volume,
            muted: mute_state(muted),
        })
    }
}

#[cfg(not(windows))]
mod unsupported_backend {
    use super::{
        AudioDevice, DeviceControl, DeviceDirection, DeviceId, DeviceProvider, EndpointLevel,
        PlatformError, Volume,
    };
    use crate::notifications::NotificationGuard;
    use crate::worker::WorkerMessage;
    use std::sync::mpsc::Sender;

    pub(crate) struct UnsupportedBackend;

    impl UnsupportedBackend {
        pub(crate) fn new() -> Result<Self, PlatformError> {
            Err(PlatformError::Unsupported(
                "WASAPI is only available on Windows",
            ))
        }

        pub(crate) fn register_notifications(
            &self,
            _sender: Sender<WorkerMessage>,
        ) -> Result<NotificationGuard, PlatformError> {
            Ok(NotificationGuard)
        }

        pub(crate) fn enumerate(&mut self) -> Result<Vec<AudioDevice>, PlatformError> {
            Err(PlatformError::Unsupported(
                "WASAPI is only available on Windows",
            ))
        }

        pub(crate) fn set_volume(
            &mut self,
            _device: DeviceId,
            _volume: Volume,
        ) -> Result<EndpointLevel, PlatformError> {
            Err(PlatformError::Unsupported(
                "WASAPI is only available on Windows",
            ))
        }

        pub(crate) fn set_muted(
            &mut self,
            _device: DeviceId,
            _muted: bool,
        ) -> Result<EndpointLevel, PlatformError> {
            Err(PlatformError::Unsupported(
                "WASAPI is only available on Windows",
            ))
        }

        pub(crate) fn open_sound_settings(&self) -> Result<(), PlatformError> {
            Err(PlatformError::Unsupported(
                "Windows sound settings are only available on Windows",
            ))
        }

        pub(crate) fn set_default(&mut self, _device: DeviceId) -> Result<(), PlatformError> {
            Err(PlatformError::Unsupported(
                "default endpoint switching is only available on Windows",
            ))
        }
    }

    impl DeviceProvider for UnsupportedBackend {
        fn devices(&mut self) -> Result<Vec<AudioDevice>, PlatformError> {
            Err(PlatformError::Unsupported(
                "WASAPI is only available on Windows",
            ))
        }

        fn default_device(
            &self,
            _direction: DeviceDirection,
        ) -> Result<Option<DeviceId>, PlatformError> {
            Err(PlatformError::Unsupported(
                "WASAPI is only available on Windows",
            ))
        }
    }

    impl DeviceControl for UnsupportedBackend {
        fn set_volume(
            &mut self,
            _device: DeviceId,
            _volume: Volume,
        ) -> Result<EndpointLevel, PlatformError> {
            Err(PlatformError::Unsupported(
                "WASAPI is only available on Windows",
            ))
        }

        fn set_muted(
            &mut self,
            _device: DeviceId,
            _muted: bool,
        ) -> Result<EndpointLevel, PlatformError> {
            Err(PlatformError::Unsupported(
                "WASAPI is only available on Windows",
            ))
        }

        fn set_default(&mut self, _device: DeviceId) -> Result<(), PlatformError> {
            Err(PlatformError::Unsupported(
                "WASAPI is only available on Windows",
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{device_kind_from_form_factor, device_state_from_raw, stable_device_id};
    use wsm_core::{DeviceKind, DeviceState};

    #[test]
    fn device_ids_are_stable_and_distinct() {
        let first = stable_device_id("{0.0.0.00000000}.{device-a}");
        let second = stable_device_id("{0.0.0.00000000}.{device-b}");

        assert_eq!(first, stable_device_id("{0.0.0.00000000}.{device-a}"));
        assert_ne!(first, second);
    }

    #[test]
    fn maps_known_form_factors() {
        assert_eq!(device_kind_from_form_factor(1), DeviceKind::Speakers);
        assert_eq!(device_kind_from_form_factor(3), DeviceKind::Headphones);
        assert_eq!(device_kind_from_form_factor(5), DeviceKind::Headset);
        assert_eq!(device_kind_from_form_factor(9), DeviceKind::Hdmi);
        assert_eq!(device_kind_from_form_factor(999), DeviceKind::Other);
    }

    #[test]
    fn maps_device_states() {
        assert_eq!(device_state_from_raw(1), DeviceState::Active);
        assert_eq!(device_state_from_raw(2), DeviceState::Disabled);
        assert_eq!(device_state_from_raw(4), DeviceState::NotPresent);
        assert_eq!(device_state_from_raw(8), DeviceState::Unplugged);
        assert_eq!(device_state_from_raw(0), DeviceState::Unknown);
    }
}
