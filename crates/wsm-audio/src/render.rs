//! WASAPI render client wrapper.
//!
//! The render client owns a shared-mode, event-driven `IAudioClient` on a
//! dedicated thread that initializes its own COM apartment. Internally it asks
//! WASAPI to autoconvert the engine's 48 kHz stereo `f32` format; when the
//! endpoint rejects that request it converts to the endpoint mix format using
//! the helpers in [`crate::format`].
//!
//! The control side only requests shutdown through an atomic flag and reads
//! lock-free counters. Nothing on the render path allocates after the stream is
//! opened.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::thread::JoinHandle;

use wsm_core::DeviceId;

use crate::error::AudioError;
use crate::format::PcmFormat;

/// `AUDCLNT_E_DEVICE_INVALIDATED` (`0x88890004`): the endpoint was removed,
/// disabled, or reset and the stream must be rebuilt.
const HRESULT_DEVICE_INVALIDATED: i32 = 0x8889_0004_u32 as i32;
/// `E_FAIL` used for non-WASAPI render-thread failures.
const HRESULT_FAIL: i32 = 0x8000_4005_u32 as i32;

/// WAVE format tags from `mmreg.h`.
const WAVE_FORMAT_PCM: u16 = 0x0001;
const WAVE_FORMAT_IEEE_FLOAT: u16 = 0x0003;
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;

/// Requests for opening a render stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RenderOptions {
    /// Render endpoint to open.
    pub device: DeviceId,
    /// Requested buffer duration in milliseconds (`5..=500`).
    pub buffer_ms: u32,
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            device: DeviceId::new(0),
            buffer_ms: 20,
        }
    }
}

impl RenderOptions {
    /// Validates the buffer duration against the engine bounds.
    pub fn validate(&self) -> Result<(), AudioError> {
        if !(5..=500).contains(&self.buffer_ms) {
            return Err(AudioError::InvalidConfig(
                "buffer_ms must be between 5 and 500",
            ));
        }
        Ok(())
    }
}

/// Produces internal-format frames for a running render stream.
///
/// `fill` is called on the render thread and must not allocate, lock, block, or
/// log. It fills `output` with interleaved stereo `f32` samples and returns the
/// number of whole frames written; any frames it does not fill are written as
/// silence and counted as an underrun.
pub trait FrameSource: Send + 'static {
    fn fill(&mut self, output: &mut [f32]) -> usize;

    /// Receives an endpoint clock observation from the render thread.
    ///
    /// `position_frames` is `IAudioClock2::GetDevicePosition`'s raw device
    /// position in frames and `qpc_100ns` is its correlated QPC timestamp in
    /// 100 ns units. Runs on the render thread and must not allocate, lock,
    /// block, log, or panic. The default is a no-op for simple sources.
    fn on_clock_sample(&mut self, _position_frames: u64, _qpc_100ns: u64) {}

    // Keep the blanket FnMut impl usable for clock-agnostic sources.
}

impl<F> FrameSource for F
where
    F: FnMut(&mut [f32]) -> usize + Send + 'static,
{
    fn fill(&mut self, output: &mut [f32]) -> usize {
        self(output)
    }
}

/// Snapshot of the render stream counters.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RenderStats {
    /// Frames written to the endpoint since the stream started.
    pub frames_rendered: u64,
    /// Buffers where the source did not supply every requested frame.
    pub underruns: u64,
    /// Frames written as silence because of underruns.
    pub silent_frames: u64,
}

/// Lock-free counters and fault state shared with the render thread.
#[derive(Debug, Default)]
pub(crate) struct RenderMetrics {
    frames_rendered: AtomicU64,
    underruns: AtomicU64,
    silent_frames: AtomicU64,
    /// First failure HRESULT, or `0` while healthy.
    fault: AtomicI32,
}

impl RenderMetrics {
    fn snapshot(&self) -> RenderStats {
        RenderStats {
            frames_rendered: self.frames_rendered.load(Ordering::Relaxed),
            underruns: self.underruns.load(Ordering::Relaxed),
            silent_frames: self.silent_frames.load(Ordering::Relaxed),
        }
    }

    #[cfg(windows)]
    fn record_fault(&self, hresult: i32) {
        let _ = self
            .fault
            .compare_exchange(0, hresult, Ordering::AcqRel, Ordering::Relaxed);
    }

    fn take_fault(&self) -> Option<AudioError> {
        match self.fault.swap(0, Ordering::AcqRel) {
            0 => None,
            code if code == HRESULT_DEVICE_INVALIDATED => Some(AudioError::DeviceInvalidated(
                "the render endpoint was removed or disabled".to_owned(),
            )),
            code => Some(AudioError::DeviceFailure(format!(
                "render thread stopped (HRESULT 0x{:08X})",
                code as u32
            ))),
        }
    }
}

/// Handle to a running render stream.
///
/// Dropping the handle stops the render thread and joins it.
pub struct RenderStream {
    shutdown: Arc<AtomicBool>,
    metrics: Arc<RenderMetrics>,
    thread: Option<JoinHandle<()>>,
}

impl RenderStream {
    /// Opens `options.device` and starts pulling frames from `source`.
    ///
    /// Returns once the endpoint is initialized and pre-rolled with silence, or
    /// with the initialization error. Runtime failures are reported through
    /// [`RenderStream::take_error`].
    pub fn start(options: RenderOptions, source: impl FrameSource) -> Result<Self, AudioError> {
        options.validate()?;

        #[cfg(windows)]
        {
            windows_backend::spawn(options, Box::new(source))
        }

        #[cfg(not(windows))]
        {
            let _ = source;
            Err(AudioError::Unavailable(
                "WASAPI rendering is only available on Windows",
            ))
        }
    }

    /// Reads the stream counters.
    #[must_use]
    pub fn stats(&self) -> RenderStats {
        self.metrics.snapshot()
    }

    /// Returns and clears the first runtime failure, if any.
    #[must_use]
    pub fn take_error(&self) -> Option<AudioError> {
        self.metrics.take_fault()
    }

    /// True while the render thread is alive.
    #[must_use]
    pub fn is_running(&self) -> bool {
        self.thread
            .as_ref()
            .is_some_and(|thread| !thread.is_finished())
    }

    /// Stops the stream and waits for the render thread to exit.
    ///
    /// Calling `stop` more than once is a no-op after the first call succeeds.
    pub fn stop(&mut self) -> Result<(), AudioError> {
        self.shutdown.store(true, Ordering::Release);
        let Some(thread) = self.thread.take() else {
            return Ok(());
        };
        thread
            .join()
            .map_err(|_| AudioError::DeviceFailure("render thread panicked".to_owned()))
    }
}

impl Drop for RenderStream {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

/// Stable ID of an endpoint derived from its opaque COM identifier.
///
/// This mirrors `wsm_platform::stable_device_id`; both crates depend only on
/// `wsm-core` and must derive the same [`DeviceId`] for the same endpoint.
#[must_use]
fn stable_device_id(endpoint_id: &str) -> DeviceId {
    DeviceId::new(wsm_core::fnv1a64(endpoint_id))
}

/// Decides how an endpoint mix format maps to the engine's sample encodings.
///
/// `tag` is already normalized from `WAVE_FORMAT_EXTENSIBLE` to the PCM or
/// IEEE float tag when the subtype is known, or `0` when it is not. Integer
/// 32-bit layouts are rejected because the engine has no 32-bit integer
/// conversion, and unknown bit depths are never guessed.
fn mix_pcm_format(tag: u16, bits_per_sample: u16) -> Result<PcmFormat, &'static str> {
    match bits_per_sample {
        16 if tag == WAVE_FORMAT_PCM => Ok(PcmFormat::I16),
        24 if tag == WAVE_FORMAT_PCM => Ok(PcmFormat::I24),
        32 if tag == WAVE_FORMAT_IEEE_FLOAT => Ok(PcmFormat::F32),
        16 | 24 => Err("integer mix format is not PCM"),
        32 => Err("32-bit mix format is not IEEE float"),
        _ => Err("unsupported endpoint sample width"),
    }
}

#[cfg(windows)]
mod windows_backend {
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::ptr;
    use std::slice;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{self, SyncSender};
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, Instant};

    use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
    use windows::Win32::Media::Audio::{
        AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
        AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
        DEVICE_STATE_ACTIVE, IAudioClient, IAudioClock2, IAudioRenderClient, IMMDevice,
        IMMDeviceCollection, IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX,
        WAVEFORMATEXTENSIBLE, WAVEFORMATEXTENSIBLE_0, eRender,
    };
    use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
    use windows::Win32::System::Threading::WaitForSingleObject;
    use windows::core::GUID;

    use super::{
        FrameSource, HRESULT_DEVICE_INVALIDATED, HRESULT_FAIL, RenderMetrics, RenderOptions,
        RenderStream, WAVE_FORMAT_EXTENSIBLE, WAVE_FORMAT_IEEE_FLOAT, WAVE_FORMAT_PCM,
        mix_pcm_format, stable_device_id,
    };
    use crate::com::{ComApartment, EventHandle};
    use crate::error::AudioError;
    use crate::format::{
        ChannelLayout, INTERNAL_CHANNELS, INTERNAL_LAYOUT, INTERNAL_SAMPLE_RATE, PcmFormat,
        encode_interleaved, map_channels,
    };
    #[cfg(feature = "fallback-resampler")]
    use crate::resample::Resampler;

    /// How long the render thread waits for the endpoint event before checking
    /// for shutdown. Bounds how long `stop` can take to notice the request.
    const WAIT_SLICE_MS: u32 = 50;

    /// If the endpoint makes no progress for this long (no frames written to
    /// WASAPI), the render thread records a fault and stops so the stalled
    /// output is isolated instead of spinning forever.
    const STALL_TIMEOUT: Duration = Duration::from_secs(5);

    /// GUIDs from `ksmedia.h`.
    const KSDATAFORMAT_SUBTYPE_IEEE_FLOAT: GUID =
        GUID::from_u128(0x00000003_00000010_800000aa_00389b71);
    const KSDATAFORMAT_SUBTYPE_PCM: GUID = GUID::from_u128(0x00000001_00000010_800000aa_00389b71);
    const SPEAKER_FRONT_LEFT: u32 = 0x1;
    const SPEAKER_FRONT_RIGHT: u32 = 0x2;

    /// A failure in the render loop that stops the stream.
    struct Fault {
        hresult: i32,
        message: String,
    }

    impl Fault {
        fn new(hresult: i32, message: impl Into<String>) -> Self {
            Self {
                hresult,
                message: message.into(),
            }
        }

        fn from_wasapi(operation: &str, error: &windows::core::Error) -> Self {
            let code = error.code();
            Self {
                hresult: code.0,
                message: format!(
                    "{operation} failed (HRESULT 0x{:08X}): {error}",
                    code.0 as u32
                ),
            }
        }
    }

    fn classify(operation: &str, error: &windows::core::Error) -> AudioError {
        let code = error.code();
        let message = format!(
            "{operation} failed (HRESULT 0x{:08X}): {error}",
            code.0 as u32
        );
        if code.0 == HRESULT_DEVICE_INVALIDATED {
            AudioError::DeviceInvalidated(message)
        } else {
            AudioError::DeviceFailure(message)
        }
    }

    /// A mix-format wave format with at least 8-byte alignment for `Initialize`.
    #[repr(align(8))]
    struct AlignedWave(WAVEFORMATEXTENSIBLE);

    /// The endpoint mix format, normalized for format negotiation.
    struct MixFormat {
        wave: AlignedWave,
        sample_rate: u32,
        channels: u16,
        bits_per_sample: u16,
        block_align: u16,
        /// PCM or IEEE float tag; `0` when the tag or subtype is unsupported.
        tag: u16,
    }

    impl MixFormat {
        fn read(client: &IAudioClient) -> Result<Self, AudioError> {
            // SAFETY: the audio client is live on this thread; the returned
            // pointer is a CoTaskMem allocation owned by the caller.
            let pointer = unsafe { client.GetMixFormat() }
                .map_err(|error| classify("IAudioClient::GetMixFormat", &error))?;
            if pointer.is_null() {
                return Err(AudioError::FormatNegotiation(
                    "IAudioClient::GetMixFormat returned a null pointer".to_owned(),
                ));
            }

            let result = Self::parse(pointer);

            // SAFETY: the pointer was allocated by `GetMixFormat` and is freed once.
            unsafe { CoTaskMemFree(Some(pointer.cast::<c_void>().cast_const())) };
            result
        }

        fn parse(pointer: *const WAVEFORMATEX) -> Result<Self, AudioError> {
            // SAFETY: `GetMixFormat` points to a live `WAVEFORMATEX`.
            let header = unsafe { *pointer };
            let mut tag = header.wFormatTag;

            let wave = if tag == WAVE_FORMAT_EXTENSIBLE
                && usize::from(header.cbSize)
                    >= size_of::<WAVEFORMATEXTENSIBLE>() - size_of::<WAVEFORMATEX>()
            {
                // SAFETY: the allocation holds a full `WAVEFORMATEXTENSIBLE`
                // (cbSize >= 22); the type is packed, so read unaligned.
                let wave = unsafe { ptr::read_unaligned(pointer.cast::<WAVEFORMATEXTENSIBLE>()) };
                let sub_format = wave.SubFormat;
                tag = if sub_format == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT {
                    WAVE_FORMAT_IEEE_FLOAT
                } else if sub_format == KSDATAFORMAT_SUBTYPE_PCM {
                    WAVE_FORMAT_PCM
                } else {
                    0
                };
                wave
            } else {
                // Legacy non-extensible format: keep the base header only.
                if tag != WAVE_FORMAT_PCM && tag != WAVE_FORMAT_IEEE_FLOAT {
                    tag = 0;
                }
                WAVEFORMATEXTENSIBLE {
                    Format: header,
                    Samples: WAVEFORMATEXTENSIBLE_0 { wReserved: 0 },
                    dwChannelMask: 0,
                    SubFormat: if tag == WAVE_FORMAT_IEEE_FLOAT {
                        KSDATAFORMAT_SUBTYPE_IEEE_FLOAT
                    } else {
                        KSDATAFORMAT_SUBTYPE_PCM
                    },
                }
            };

            Ok(Self {
                wave: AlignedWave(wave),
                sample_rate: header.nSamplesPerSec,
                channels: header.nChannels,
                bits_per_sample: header.wBitsPerSample,
                block_align: header.nBlockAlign,
                tag,
            })
        }

        /// Pointer to the owned format for `Initialize`.
        fn as_ptr(&self) -> *const WAVEFORMATEX {
            ptr::addr_of!(self.wave.0.Format)
        }

        fn pcm_format(&self) -> Result<PcmFormat, AudioError> {
            let format = mix_pcm_format(self.tag, self.bits_per_sample)
                .map_err(|message| AudioError::FormatNegotiation(message.to_owned()))?;

            let bytes_per_sample = u32::from(format.bits_per_sample() / 8);
            let expected_align = u32::from(self.channels) * bytes_per_sample;
            if u32::from(self.block_align) != expected_align {
                return Err(AudioError::FormatNegotiation(format!(
                    "mix format block align {} does not match {} channels of {} bits",
                    self.block_align, self.channels, self.bits_per_sample
                )));
            }

            Ok(format)
        }
    }

    /// How internal frames are converted for the endpoint buffer.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum OutputEncoding {
        /// WASAPI autoconverts the internal format to the endpoint mix format.
        Autoconvert,
        /// The stream was initialized with the mix format; convert ourselves.
        Mix {
            format: PcmFormat,
            layout: ChannelLayout,
            channels: u16,
        },
    }

    /// The engine's internal format as a `WAVEFORMATEXTENSIBLE`.
    fn internal_wave_format() -> WAVEFORMATEXTENSIBLE {
        let frame_bytes = u32::from(INTERNAL_CHANNELS) * 4;
        WAVEFORMATEXTENSIBLE {
            Format: WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_EXTENSIBLE,
                nChannels: INTERNAL_CHANNELS,
                nSamplesPerSec: INTERNAL_SAMPLE_RATE,
                nAvgBytesPerSec: INTERNAL_SAMPLE_RATE * frame_bytes,
                nBlockAlign: frame_bytes as u16,
                wBitsPerSample: 32,
                cbSize: (size_of::<WAVEFORMATEXTENSIBLE>() - size_of::<WAVEFORMATEX>()) as u16,
            },
            Samples: WAVEFORMATEXTENSIBLE_0 {
                wValidBitsPerSample: 32,
            },
            dwChannelMask: SPEAKER_FRONT_LEFT | SPEAKER_FRONT_RIGHT,
            SubFormat: KSDATAFORMAT_SUBTYPE_IEEE_FLOAT,
        }
    }

    /// An initialized, stopped render client. All buffers are preallocated.
    struct RenderClient {
        client: IAudioClient,
        render: IAudioRenderClient,
        /// Raw hardware clock service used for drift estimation when available.
        clock: Option<IAudioClock2>,
        event: EventHandle,
        buffer_size: u32,
        encoding: OutputEncoding,
        internal: Vec<f32>,
        mapped: Vec<f32>,
        /// Endpoint-rate stereo frames produced by the fallback resampler.
        #[cfg(feature = "fallback-resampler")]
        resampled: Vec<f32>,
        /// Fallback converter used when the endpoint mix rate differs from the
        /// internal rate. `None` when WASAPI autoconverts or the rates match.
        #[cfg(feature = "fallback-resampler")]
        resampler: Option<Resampler>,
    }

    impl RenderClient {
        fn open(options: &RenderOptions) -> Result<Self, AudioError> {
            let device = open_endpoint(options.device)?;

            // SAFETY: the device is live on this thread and the activation
            // context requests no activation parameters.
            let client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None) }
                .map_err(|error| classify("IMMDevice::Activate(IAudioClient)", &error))?;

            let mix = MixFormat::read(&client)?;
            let buffer_duration = i64::from(options.buffer_ms) * 10_000;

            let internal = internal_wave_format();
            let internal_ptr = ptr::addr_of!(internal.Format);
            // SAFETY: `internal` is a valid format that outlives the call;
            // periodicity is zero for event-driven mode, as required.
            let autoconvert = unsafe {
                client.Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                        | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                        | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                    buffer_duration,
                    0,
                    internal_ptr,
                    None,
                )
            };

            let encoding = if autoconvert.is_ok() {
                OutputEncoding::Autoconvert
            } else {
                // A failed `Initialize` leaves the client uninitialized, so the
                // endpoint mix format can still be tried.
                let format = mix.pcm_format()?;
                let layout = ChannelLayout::from_channels(mix.channels).ok_or_else(|| {
                    AudioError::FormatNegotiation(format!(
                        "unsupported endpoint channel count {}",
                        mix.channels
                    ))
                })?;
                if !INTERNAL_LAYOUT.can_map_to(layout) {
                    return Err(AudioError::FormatNegotiation(format!(
                        "cannot map stereo to endpoint layout with {} channels",
                        mix.channels
                    )));
                }
                #[cfg(not(feature = "fallback-resampler"))]
                if mix.sample_rate != INTERNAL_SAMPLE_RATE {
                    return Err(AudioError::FormatNegotiation(format!(
                        "endpoint mix rate {} needs the fallback-resampler feature",
                        mix.sample_rate
                    )));
                }

                // SAFETY: the mix format outlives the call; periodicity is zero
                // for event-driven mode, as required.
                unsafe {
                    client.Initialize(
                        AUDCLNT_SHAREMODE_SHARED,
                        AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                        buffer_duration,
                        0,
                        mix.as_ptr(),
                        None,
                    )
                }
                .map_err(|error| classify("IAudioClient::Initialize(mix format)", &error))?;

                OutputEncoding::Mix {
                    format,
                    layout,
                    channels: mix.channels,
                }
            };

            tracing::debug!(
                device = %options.device,
                sample_rate = mix.sample_rate,
                channels = mix.channels,
                bits = mix.bits_per_sample,
                autoconvert = matches!(encoding, OutputEncoding::Autoconvert),
                "render endpoint opened"
            );

            // SAFETY: the client is initialized; the event handle is owned by
            // the returned stream and outlives the client.
            let event = EventHandle::create().map_err(|error| classify("CreateEventW", &error))?;
            // SAFETY: the event handle lives on this thread until the stream stops.
            unsafe { client.SetEventHandle(event.0) }
                .map_err(|error| classify("IAudioClient::SetEventHandle", &error))?;

            // SAFETY: the client is initialized and on this thread.
            let render: IAudioRenderClient = unsafe { client.GetService() }.map_err(|error| {
                classify("IAudioClient::GetService(IAudioRenderClient)", &error)
            })?;
            // IAudioClock2 is optional; without it the output source falls back
            // to ring-fill feedback only and reports no clock estimate.
            // SAFETY: the client is initialized and on this thread.
            let clock: Option<IAudioClock2> = unsafe { client.GetService() }.ok();
            // SAFETY: the client is initialized and on this thread.
            let buffer_size = unsafe { client.GetBufferSize() }
                .map_err(|error| classify("IAudioClient::GetBufferSize", &error))?;
            let frames = buffer_size as usize;

            let mapped_len = match encoding {
                OutputEncoding::Autoconvert => 0,
                OutputEncoding::Mix { channels, .. } => {
                    frames.saturating_mul(usize::from(channels))
                }
            };

            // The mix-format fallback converts rates in-process when the
            // endpoint mix rate differs from the internal rate. Size the
            // internal buffer for the internal-rate frames needed to produce
            // one endpoint buffer plus resampler slack.
            #[cfg(feature = "fallback-resampler")]
            let (resampler, internal_frames, resampled_len) = {
                if matches!(encoding, OutputEncoding::Mix { .. })
                    && mix.sample_rate != INTERNAL_SAMPLE_RATE
                {
                    let capacity = frames.saturating_mul(4).max(1_024);
                    let resampler = Resampler::with_capacity(
                        INTERNAL_SAMPLE_RATE,
                        mix.sample_rate,
                        INTERNAL_CHANNELS,
                        capacity,
                    )
                    .map_err(|error| {
                        AudioError::FormatNegotiation(format!(
                            "cannot create fallback resampler: {error}"
                        ))
                    })?;
                    let needed = (u128::from(INTERNAL_SAMPLE_RATE) * frames as u128)
                        .div_ceil(u128::from(mix.sample_rate));
                    let internal_frames = usize::try_from(needed)
                        .unwrap_or(usize::MAX)
                        .saturating_add(6);
                    (
                        Some(resampler),
                        internal_frames,
                        frames * usize::from(INTERNAL_CHANNELS),
                    )
                } else {
                    (None, frames, 0)
                }
            };
            #[cfg(not(feature = "fallback-resampler"))]
            let internal_frames = frames;

            tracing::debug!(
                device = %options.device,
                endpoint_rate = mix.sample_rate,
                internal_rate = INTERNAL_SAMPLE_RATE,
                resampled = internal_frames != frames,
                clock_available = clock.is_some(),
                "render client buffers allocated"
            );

            Ok(Self {
                client,
                render,
                clock,
                event,
                buffer_size,
                encoding,
                internal: vec![0.0; internal_frames * usize::from(INTERNAL_CHANNELS)],
                mapped: vec![0.0; mapped_len],
                #[cfg(feature = "fallback-resampler")]
                resampled: vec![0.0; resampled_len],
                #[cfg(feature = "fallback-resampler")]
                resampler,
            })
        }

        /// Pre-rolls a full buffer of silence and starts the client.
        fn start(&self) -> Result<(), AudioError> {
            // Reserve the whole buffer so the first event has room to write.
            // SAFETY: the client is initialized and the render client is live.
            let data = unsafe { self.render.GetBuffer(self.buffer_size) }
                .map_err(|error| classify("IAudioRenderClient::GetBuffer(pre-roll)", &error))?;
            if data.is_null() {
                return Err(AudioError::DeviceFailure(
                    "IAudioRenderClient::GetBuffer returned a null pointer".to_owned(),
                ));
            }
            // SAFETY: `data` is a valid buffer for `buffer_size` frames; the
            // SILENT flag tells WASAPI to ignore its contents.
            unsafe {
                self.render
                    .ReleaseBuffer(self.buffer_size, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)
            }
            .map_err(|error| classify("IAudioRenderClient::ReleaseBuffer(pre-roll)", &error))?;

            // SAFETY: the client is initialized and on this thread.
            unsafe { self.client.Start() }.map_err(|error| classify("IAudioClient::Start", &error))
        }

        fn stop(&self) -> Result<(), AudioError> {
            // SAFETY: the client is live on this thread; stopping a stopped
            // client is an error we ignore at teardown.
            unsafe { self.client.Stop() }.map_err(|error| classify("IAudioClient::Stop", &error))
        }

        /// Writes one buffer to the endpoint. Runs on the render thread.
        ///
        /// Returns the number of whole frames written, which is `0` when the
        /// endpoint buffer is currently full. The render loop uses this to
        /// detect an endpoint that has stopped consuming audio.
        fn write_frames(
            &mut self,
            source: &mut dyn FrameSource,
            metrics: &RenderMetrics,
        ) -> Result<u32, Fault> {
            // SAFETY: the client is live on this thread.
            let padding = unsafe { self.client.GetCurrentPadding() }
                .map_err(|error| Fault::from_wasapi("IAudioClient::GetCurrentPadding", &error))?;
            if padding > self.buffer_size {
                return Err(Fault::new(
                    HRESULT_FAIL,
                    format!(
                        "endpoint padding {padding} exceeds buffer size {}",
                        self.buffer_size
                    ),
                ));
            }
            let available = self.buffer_size - padding;
            if available == 0 {
                return Ok(0);
            }

            let frames = available as usize;
            #[cfg(feature = "fallback-resampler")]
            let internal_frames = self.resampler.as_ref().map_or(frames, |resampler| {
                resampler.input_frames_to_produce(frames)
            });
            #[cfg(not(feature = "fallback-resampler"))]
            let internal_frames = frames;
            let samples = internal_frames * usize::from(INTERNAL_CHANNELS);
            self.internal[..samples].fill(0.0);
            let written = if internal_frames == 0 {
                0
            } else {
                source
                    .fill(&mut self.internal[..samples])
                    .min(internal_frames)
            };
            if written < internal_frames {
                metrics.underruns.fetch_add(1, Ordering::Relaxed);
                metrics
                    .silent_frames
                    .fetch_add((internal_frames - written) as u64, Ordering::Relaxed);
            }

            // SAFETY: the render client is live and the client is initialized.
            let data = unsafe { self.render.GetBuffer(available) }
                .map_err(|error| Fault::from_wasapi("IAudioRenderClient::GetBuffer", &error))?;
            if data.is_null() {
                return Err(Fault::new(
                    HRESULT_FAIL,
                    "IAudioRenderClient::GetBuffer returned a null pointer",
                ));
            }

            match self.encoding {
                OutputEncoding::Autoconvert => {
                    // SAFETY: with autoconvert the endpoint buffer holds
                    // `available` frames in the internal f32 stereo format.
                    let output = unsafe {
                        slice::from_raw_parts_mut(
                            data,
                            frames * usize::from(INTERNAL_CHANNELS) * size_of::<f32>(),
                        )
                    };
                    encode_interleaved(&self.internal[..samples], PcmFormat::F32, output);
                }
                OutputEncoding::Mix {
                    format,
                    layout,
                    channels,
                } => {
                    let stereo_samples = frames * usize::from(INTERNAL_CHANNELS);
                    #[cfg(feature = "fallback-resampler")]
                    let stereo: &[f32] = match self.resampler.as_mut() {
                        Some(resampler) => {
                            let produced = resampler.process(
                                &self.internal[..samples],
                                &mut self.resampled[..stereo_samples],
                            );
                            if produced < frames {
                                self.resampled
                                    [produced * usize::from(INTERNAL_CHANNELS)..stereo_samples]
                                    .fill(0.0);
                            }
                            &self.resampled[..stereo_samples]
                        }
                        None => &self.internal[..stereo_samples],
                    };
                    #[cfg(not(feature = "fallback-resampler"))]
                    let stereo: &[f32] = &self.internal[..stereo_samples];

                    let input: &[f32] = if layout == INTERNAL_LAYOUT {
                        stereo
                    } else {
                        let mapped = &mut self.mapped[..frames * usize::from(channels)];
                        let mapped_frames = map_channels(stereo, INTERNAL_LAYOUT, mapped, layout);
                        if mapped_frames != frames {
                            return Err(Fault::new(
                                HRESULT_FAIL,
                                "channel mapping produced a short buffer",
                            ));
                        }
                        mapped
                    };
                    let byte_len = frames * usize::from(channels) * format.bytes_per_sample();
                    // SAFETY: the endpoint buffer holds `available` frames in
                    // the mix format that was used to initialize the client.
                    let output = unsafe { slice::from_raw_parts_mut(data, byte_len) };
                    encode_interleaved(input, format, output);
                }
            }

            // SAFETY: the buffer acquired above is released once with the
            // number of frames written.
            unsafe { self.render.ReleaseBuffer(available, 0) }
                .map_err(|error| Fault::from_wasapi("IAudioRenderClient::ReleaseBuffer", &error))?;

            metrics
                .frames_rendered
                .fetch_add(u64::from(available), Ordering::Relaxed);
            Ok(available)
        }
    }

    fn open_endpoint(device_id: wsm_core::DeviceId) -> Result<IMMDevice, AudioError> {
        // SAFETY: COM is initialized on this thread before any render client is
        // opened; the enumerator stays on this thread.
        let enumerator: IMMDeviceEnumerator = unsafe {
            CoCreateInstance(
                &MMDeviceEnumerator,
                None::<&windows::core::IUnknown>,
                CLSCTX_ALL,
            )
        }
        .map_err(|error| classify("CoCreateInstance(MMDeviceEnumerator)", &error))?;

        // SAFETY: the enumerator lives on this thread.
        let collection: IMMDeviceCollection =
            unsafe { enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) }
                .map_err(|error| classify("IMMDeviceEnumerator::EnumAudioEndpoints", &error))?;
        // SAFETY: the collection is a valid COM object owned by this thread.
        let count = unsafe { collection.GetCount() }
            .map_err(|error| classify("IMMDeviceCollection::GetCount", &error))?;

        for index in 0..count {
            // SAFETY: `index` is within the reported count.
            let device: IMMDevice = unsafe { collection.Item(index) }
                .map_err(|error| classify("IMMDeviceCollection::Item", &error))?;
            let id = endpoint_id(&device).map_err(|fault| {
                AudioError::DeviceFailure(format!("IMMDevice::GetId failed: {}", fault.message))
            })?;
            if stable_device_id(&id) == device_id {
                return Ok(device);
            }
        }

        Err(AudioError::DeviceFailure(format!(
            "no active render endpoint matches {device_id}"
        )))
    }

    fn endpoint_id(device: &IMMDevice) -> Result<String, Fault> {
        // SAFETY: the device is valid on this thread; `GetId` returns a
        // CoTaskMem-allocated NUL-terminated UTF-16 string owned by the caller.
        let value = unsafe { device.GetId() }
            .map_err(|error| Fault::from_wasapi("IMMDevice::GetId", &error))?;
        // SAFETY: the pointer was allocated by `GetId` and is NUL-terminated.
        let converted = unsafe { value.to_string() };
        // SAFETY: the pointer was allocated by `GetId` and is freed once.
        unsafe { CoTaskMemFree(Some(value.as_ptr().cast::<c_void>().cast_const())) };
        converted.map_err(|_| Fault::new(HRESULT_FAIL, "endpoint id was not valid UTF-16"))
    }

    enum WaitResult {
        Signaled,
        Timeout,
        Failed(Fault),
    }

    fn wait(event: HANDLE, timeout_ms: u32) -> WaitResult {
        // SAFETY: the event handle is owned by the render client on this thread.
        let result = unsafe { WaitForSingleObject(event, timeout_ms) };
        if result == WAIT_OBJECT_0 {
            WaitResult::Signaled
        } else if result == WAIT_TIMEOUT {
            WaitResult::Timeout
        } else {
            WaitResult::Failed(Fault::new(
                HRESULT_FAIL,
                format!("WaitForSingleObject returned {}", result.0),
            ))
        }
    }

    pub(super) fn spawn(
        options: RenderOptions,
        mut source: Box<dyn FrameSource>,
    ) -> Result<RenderStream, AudioError> {
        let shutdown = Arc::new(AtomicBool::new(false));
        let metrics = Arc::new(RenderMetrics::default());
        let (init_tx, init_rx) = mpsc::sync_channel::<Result<(), AudioError>>(1);

        let thread_shutdown = Arc::clone(&shutdown);
        let thread_metrics = Arc::clone(&metrics);
        let handle: JoinHandle<()> = thread::Builder::new()
            .name("wsm-render".to_owned())
            .spawn(move || {
                run(
                    options,
                    source.as_mut(),
                    &thread_shutdown,
                    &thread_metrics,
                    init_tx,
                );
            })
            .map_err(|error| {
                AudioError::DeviceFailure(format!("failed to spawn render thread: {error}"))
            })?;

        match init_rx.recv() {
            Ok(Ok(())) => Ok(RenderStream {
                shutdown,
                metrics,
                thread: Some(handle),
            }),
            Ok(Err(error)) => {
                let _ = handle.join();
                Err(error)
            }
            Err(_) => {
                let _ = handle.join();
                Err(AudioError::DeviceFailure(
                    "render thread exited during initialization".to_owned(),
                ))
            }
        }
    }

    fn run(
        options: RenderOptions,
        source: &mut dyn FrameSource,
        shutdown: &AtomicBool,
        metrics: &RenderMetrics,
        init_tx: SyncSender<Result<(), AudioError>>,
    ) {
        let apartment = match ComApartment::init() {
            Ok(apartment) => apartment,
            Err(error) => {
                let _ = init_tx.send(Err(classify("CoInitializeEx", &error)));
                return;
            }
        };

        let mut client = match RenderClient::open(&options) {
            Ok(client) => client,
            Err(error) => {
                let _ = init_tx.send(Err(error));
                return;
            }
        };

        if let Err(error) = client.start() {
            let _ = init_tx.send(Err(error));
            return;
        }
        if init_tx.send(Ok(())).is_err() {
            let _ = client.stop();
            return;
        }

        let mut last_progress = Instant::now();
        loop {
            if shutdown.load(Ordering::Acquire) {
                break;
            }
            let mut stop = false;
            match wait(client.event.0, WAIT_SLICE_MS) {
                WaitResult::Signaled => match client.write_frames(source, metrics) {
                    Ok(frames) => {
                        if frames > 0 {
                            last_progress = Instant::now();
                        }
                        if let Some(clock) = client.clock.as_ref() {
                            let mut position = 0_u64;
                            let mut qpc = 0_u64;
                            let qpc_ptr: Option<*mut u64> = Some(&mut qpc);
                            // SAFETY: `clock` is a live COM interface on this
                            // thread and both pointers are valid for the call.
                            match unsafe { clock.GetDevicePosition(&mut position, qpc_ptr) } {
                                Ok(()) => source.on_clock_sample(position, qpc),
                                Err(error) if error.code().0 == HRESULT_DEVICE_INVALIDATED => {
                                    let fault = Fault::from_wasapi(
                                        "IAudioClock2::GetDevicePosition",
                                        &error,
                                    );
                                    tracing::warn!(
                                        hresult = format_args!("0x{:08X}", fault.hresult as u32),
                                        message = %fault.message,
                                        "render stream stopped"
                                    );
                                    metrics.record_fault(fault.hresult);
                                    stop = true;
                                }
                                Err(_) => {
                                    // A transient clock-query failure must not
                                    // stop audio; the controller holds its last
                                    // ratio and fill feedback keeps working.
                                }
                            }
                        }
                    }
                    Err(fault) => {
                        tracing::warn!(
                            hresult = format_args!("0x{:08X}", fault.hresult as u32),
                            message = %fault.message,
                            "render stream stopped"
                        );
                        metrics.record_fault(fault.hresult);
                        stop = true;
                    }
                },
                WaitResult::Timeout => {}
                WaitResult::Failed(fault) => {
                    tracing::warn!(
                        hresult = format_args!("0x{:08X}", fault.hresult as u32),
                        message = %fault.message,
                        "render wait failed"
                    );
                    metrics.record_fault(fault.hresult);
                    stop = true;
                }
            }
            if stop {
                break;
            }
            if last_progress.elapsed() >= STALL_TIMEOUT {
                tracing::warn!(
                    timeout_ms = STALL_TIMEOUT.as_millis(),
                    "render endpoint stalled; stopping this output"
                );
                metrics.record_fault(HRESULT_FAIL);
                break;
            }
        }

        if let Err(error) = client.stop() {
            tracing::debug!(%error, "stopping render client failed");
        }
        // Drop the COM objects before the apartment is uninitialized.
        drop(client);
        drop(apartment);
    }
}

#[cfg(test)]
mod tests {
    use super::{RenderMetrics, RenderOptions, mix_pcm_format, stable_device_id};
    use crate::format::{INTERNAL_CHANNELS, PcmFormat};
    use wsm_core::DeviceId;

    #[test]
    fn options_reject_short_buffer() {
        let options = RenderOptions {
            buffer_ms: 1,
            ..RenderOptions::default()
        };
        assert!(options.validate().is_err());
    }

    #[test]
    fn options_accept_engine_defaults() {
        let options = RenderOptions::default();
        assert!(options.validate().is_ok());
    }

    #[test]
    fn stable_id_matches_platform_derivation() {
        let endpoint = "\\\\?\\SWD#MMDEVAPI#{0.0.0.00000000}.{abc}#";
        assert_eq!(
            stable_device_id(endpoint),
            DeviceId::new(wsm_core::fnv1a64(endpoint))
        );
    }

    #[test]
    fn mix_format_accepts_pcm_and_float() {
        assert_eq!(mix_pcm_format(1, 16), Ok(PcmFormat::I16));
        assert_eq!(mix_pcm_format(1, 24), Ok(PcmFormat::I24));
        assert_eq!(mix_pcm_format(3, 32), Ok(PcmFormat::F32));
    }

    #[test]
    fn mix_format_rejects_unimplemented_layouts() {
        assert!(mix_pcm_format(1, 32).is_err());
        assert!(mix_pcm_format(3, 16).is_err());
        assert!(mix_pcm_format(1, 8).is_err());
        assert!(mix_pcm_format(0, 16).is_err());
    }

    #[test]
    fn metrics_snapshot_is_consistent() {
        let metrics = RenderMetrics::default();
        assert_eq!(metrics.snapshot().frames_rendered, 0);
        metrics
            .frames_rendered
            .store(480, std::sync::atomic::Ordering::Relaxed);
        metrics
            .underruns
            .store(1, std::sync::atomic::Ordering::Relaxed);
        let snapshot = metrics.snapshot();
        assert_eq!(snapshot.frames_rendered, 480);
        assert_eq!(snapshot.underruns, 1);
    }

    #[test]
    fn metrics_report_and_clear_faults() {
        let metrics = RenderMetrics::default();
        assert!(metrics.take_fault().is_none());
        metrics.fault.store(
            super::HRESULT_DEVICE_INVALIDATED,
            std::sync::atomic::Ordering::Relaxed,
        );
        assert!(matches!(
            metrics.take_fault(),
            Some(crate::AudioError::DeviceInvalidated(_))
        ));
        assert!(metrics.take_fault().is_none());
    }

    #[test]
    fn frame_source_accepts_closures() {
        use super::FrameSource;

        let mut source = |output: &mut [f32]| -> usize {
            let frames = output.len() / usize::from(INTERNAL_CHANNELS);
            output.fill(0.25);
            frames
        };
        let mut output = [0.0; 8];
        assert_eq!(source.fill(&mut output), 4);
        assert!(output.iter().all(|sample| *sample == 0.25));
    }
}
