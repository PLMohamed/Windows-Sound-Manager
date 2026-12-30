//! WASAPI process-loopback capture client.
//!
//! Each [`CaptureSource`] owns one shared-mode process-loopback `IAudioClient`
//! on a dedicated thread that initializes its own COM MTA. The client asks
//! WASAPI to autoconvert the captured stream to 48 kHz stereo 16-bit PCM and
//! decodes each packet into the engine's internal `f32` format before handing
//! it to the [`CaptureSink`] callback.
//!
//! Process loopback always captures the root process together with its
//! descendants (`PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE`); the
//! exclude mode would capture every other process, so it cannot isolate one
//! application. Excluding descendants while keeping the root is not offered by
//! WASAPI and is rejected by [`CaptureOptions::validate`].
//!
//! The control side only requests shutdown through an atomic flag and reads
//! lock-free counters and fault codes. Nothing on the capture path allocates,
//! locks, or logs after the stream is opened.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::thread::JoinHandle;

use wsm_core::{ProcessId, SourceId};

use crate::error::AudioError;

/// `AUDCLNT_E_DEVICE_INVALIDATED` (`0x88890004`): the endpoint was removed,
/// disabled, or reset and the stream must be rebuilt.
const HRESULT_DEVICE_INVALIDATED: i32 = 0x8889_0004_u32 as i32;
/// `E_FAIL` used for non-WASAPI capture-thread failures.
const HRESULT_FAIL: i32 = 0x8000_4005_u32 as i32;
/// Internal fault code used when the captured process exits.
const FAULT_CAPTURE_ENDED: i32 = 1;

/// Requests for opening one process-loopback capture source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CaptureOptions {
    /// Root process of the captured process tree.
    pub process_id: ProcessId,
    /// Capture descendants of `process_id` as well.
    ///
    /// Process loopback always uses the include-tree mode; setting this to
    /// `false` is rejected because WASAPI cannot capture only the root
    /// process. The field exists so a future backend can opt out explicitly.
    pub include_process_tree: bool,
}

impl CaptureOptions {
    /// Captures `process_id` together with its child processes.
    #[must_use]
    pub const fn for_process(process_id: ProcessId) -> Self {
        Self {
            process_id,
            include_process_tree: true,
        }
    }

    /// Validates the capture parameters before any thread is started.
    pub fn validate(&self) -> Result<(), AudioError> {
        if self.process_id.get() == 0 {
            return Err(AudioError::InvalidConfig(
                "capture process id must be nonzero",
            ));
        }
        if !self.include_process_tree {
            return Err(AudioError::InvalidConfig(
                "WASAPI process loopback always captures the target process tree",
            ));
        }
        Ok(())
    }

    /// Stable ID of the source described by these options.
    #[must_use]
    pub const fn source_id(&self) -> SourceId {
        SourceId::new(self.process_id.get() as u64)
    }
}

/// Packet flags reported by WASAPI for one captured buffer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CapturePacketFlags {
    /// WASAPI reported `AUDCLNT_BUFFERFLAGS_SILENT`; the frames are zero.
    pub silent: bool,
    /// WASAPI reported a gap in the stream (`DATA_DISCONTINUITY`).
    pub discontinuity: bool,
}

/// One decoded capture packet in the engine's internal format.
///
/// `frames` holds interleaved stereo `f32` samples at 48 kHz and is only valid
/// for the duration of the [`CaptureSink::captured`] call.
#[derive(Debug, Clone, Copy)]
pub struct CapturePacket<'a> {
    pub frames: &'a [f32],
    pub flags: CapturePacketFlags,
}

/// Receives decoded capture packets on the capture thread.
///
/// `captured` must not allocate, lock, block, log, or panic. Copy or process
/// the frames into preallocated storage before returning.
pub trait CaptureSink: Send + 'static {
    fn captured(&mut self, packet: CapturePacket<'_>);
}

impl<F> CaptureSink for F
where
    F: for<'a> FnMut(CapturePacket<'a>) + Send + 'static,
{
    fn captured(&mut self, packet: CapturePacket<'_>) {
        self(packet);
    }
}

/// Snapshot of the capture source counters.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CaptureStats {
    /// Frames handed to the sink since the source first started.
    pub frames_captured: u64,
    /// Non-empty packets received since the source first started.
    pub packets: u64,
    /// Packets flagged silent by WASAPI.
    pub silent_packets: u64,
    /// Packets flagged as discontinuous by WASAPI.
    pub discontinuities: u64,
    /// Event waits that timed out before shutdown or the next packet.
    pub wait_timeouts: u64,
}

/// Lock-free counters and fault state shared with the capture thread.
#[derive(Debug, Default)]
pub(crate) struct CaptureMetrics {
    frames_captured: AtomicU64,
    packets: AtomicU64,
    silent_packets: AtomicU64,
    discontinuities: AtomicU64,
    wait_timeouts: AtomicU64,
    /// First fault code, or `0` while healthy.
    fault: AtomicI32,
}

impl CaptureMetrics {
    fn snapshot(&self) -> CaptureStats {
        CaptureStats {
            frames_captured: self.frames_captured.load(Ordering::Relaxed),
            packets: self.packets.load(Ordering::Relaxed),
            silent_packets: self.silent_packets.load(Ordering::Relaxed),
            discontinuities: self.discontinuities.load(Ordering::Relaxed),
            wait_timeouts: self.wait_timeouts.load(Ordering::Relaxed),
        }
    }

    fn record_fault(&self, code: i32) {
        let _ = self
            .fault
            .compare_exchange(0, code, Ordering::AcqRel, Ordering::Relaxed);
    }

    fn clear_fault(&self) {
        self.fault.store(0, Ordering::Release);
    }

    fn take_fault(&self, process_id: ProcessId) -> Option<AudioError> {
        match self.fault.swap(0, Ordering::AcqRel) {
            0 => None,
            FAULT_CAPTURE_ENDED => Some(AudioError::CaptureEnded(format!(
                "capture process {} exited",
                process_id.get()
            ))),
            code if code == HRESULT_DEVICE_INVALIDATED => Some(AudioError::DeviceInvalidated(
                format!("capture for process {} was invalidated", process_id.get()),
            )),
            code => Some(AudioError::CaptureFailure(format!(
                "capture thread stopped (HRESULT 0x{:08X})",
                code as u32
            ))),
        }
    }
}

/// Handle to a running process-loopback capture source.
///
/// Dropping the handle stops the capture thread and joins it. Each source owns
/// its own thread, COM apartment, client, and fault slot, so one failing
/// source never affects another.
pub struct CaptureSource {
    options: CaptureOptions,
    metrics: Arc<CaptureMetrics>,
    shutdown: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl CaptureSource {
    /// Opens process-loopback capture for `options` and starts `sink`.
    ///
    /// Returns once the client is initialized and running, or with the
    /// initialization error, including [`AudioError::CaptureEnded`] when the
    /// target process exits during activation. Runtime failures are reported
    /// through [`CaptureSource::take_error`].
    pub fn start(options: CaptureOptions, sink: impl CaptureSink) -> Result<Self, AudioError> {
        options.validate()?;
        let metrics = Arc::new(CaptureMetrics::default());
        let shutdown = Arc::new(AtomicBool::new(false));
        let thread = start_thread(
            options,
            Box::new(sink),
            Arc::clone(&metrics),
            Arc::clone(&shutdown),
        )?;
        Ok(Self {
            options,
            metrics,
            shutdown,
            thread: Some(thread),
        })
    }

    /// Stable identifier of this source, derived from its root process.
    #[must_use]
    pub const fn source_id(&self) -> SourceId {
        self.options.source_id()
    }

    /// Options this source was started with.
    #[must_use]
    pub const fn options(&self) -> CaptureOptions {
        self.options
    }

    /// Reads the capture counters.
    #[must_use]
    pub fn stats(&self) -> CaptureStats {
        self.metrics.snapshot()
    }

    /// Returns and clears the first runtime failure, if any.
    #[must_use]
    pub fn take_error(&self) -> Option<AudioError> {
        self.metrics.take_fault(self.options.process_id)
    }

    /// True while the capture thread is alive.
    #[must_use]
    pub fn is_running(&self) -> bool {
        self.thread
            .as_ref()
            .is_some_and(|thread| !thread.is_finished())
    }

    /// Stops the source and waits for the capture thread to exit.
    ///
    /// Calling `stop` more than once is a no-op after the first successful
    /// call.
    pub fn stop(&mut self) -> Result<(), AudioError> {
        self.shutdown.store(true, Ordering::Release);
        let Some(thread) = self.thread.take() else {
            return Ok(());
        };
        thread
            .join()
            .map_err(|_| AudioError::CaptureFailure("capture thread panicked".to_owned()))
    }

    /// Stops the current capture thread and starts a fresh one with `sink`.
    ///
    /// Counters remain cumulative across restarts; any pending fault from the
    /// previous run is cleared before the new thread starts.
    pub fn restart(&mut self, sink: impl CaptureSink) -> Result<(), AudioError> {
        self.stop()?;
        self.metrics.clear_fault();
        self.shutdown.store(false, Ordering::Release);
        let thread = start_thread(
            self.options,
            Box::new(sink),
            Arc::clone(&self.metrics),
            Arc::clone(&self.shutdown),
        )?;
        self.thread = Some(thread);
        Ok(())
    }
}

impl Drop for CaptureSource {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

#[cfg(windows)]
fn start_thread(
    options: CaptureOptions,
    sink: Box<dyn CaptureSink>,
    metrics: Arc<CaptureMetrics>,
    shutdown: Arc<AtomicBool>,
) -> Result<JoinHandle<()>, AudioError> {
    windows_backend::spawn_thread(options, sink, metrics, shutdown)
}

#[cfg(not(windows))]
fn start_thread(
    _options: CaptureOptions,
    _sink: Box<dyn CaptureSink>,
    _metrics: Arc<CaptureMetrics>,
    _shutdown: Arc<AtomicBool>,
) -> Result<JoinHandle<()>, AudioError> {
    Err(AudioError::Unavailable(
        "WASAPI process-loopback capture is only available on Windows",
    ))
}

#[cfg(windows)]
mod windows_backend {
    use std::ffi::c_void;
    use std::ptr;
    use std::slice;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{self, RecvTimeoutError, SyncSender};
    use std::thread::{self, JoinHandle};
    use std::time::Duration;

    use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
    use windows::Win32::Media::Audio::{
        AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY, AUDCLNT_BUFFERFLAGS_SILENT,
        AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
        AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_LOOPBACK,
        AUDIOCLIENT_ACTIVATION_PARAMS, AUDIOCLIENT_ACTIVATION_PARAMS_0,
        AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK, AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS,
        ActivateAudioInterfaceAsync, IActivateAudioInterfaceAsyncOperation,
        IActivateAudioInterfaceCompletionHandler, IActivateAudioInterfaceCompletionHandler_Impl,
        IAudioCaptureClient, IAudioClient, PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
        VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, WAVEFORMATEX,
    };
    use windows::Win32::System::Com::BLOB;
    use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PROPVARIANT_0_0};
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };
    use windows::Win32::System::Variant::VT_BLOB;
    use windows::core::Interface;

    use super::{
        CAPTURE_WAIT_MS, CaptureMetrics, CaptureOptions, CapturePacket, CapturePacketFlags,
        CaptureSink, FAULT_CAPTURE_ENDED, HRESULT_DEVICE_INVALIDATED, HRESULT_FAIL, ProcessState,
        process_state, wait_timeout,
    };
    use crate::com::{ComApartment, EventHandle};
    use crate::error::AudioError;
    use crate::format::{INTERNAL_CHANNELS, INTERNAL_SAMPLE_RATE, PcmFormat, decode_interleaved};
    use wsm_core::ProcessId;

    /// Bytes per captured frame: 16-bit stereo PCM.
    const CAPTURE_FRAME_BYTES: usize = INTERNAL_CHANNELS as usize * 2;

    /// Negative checks before treating a wait timeout as a process exit.
    const PROCESS_POLL_TIMEOUTS: u32 = 20;

    /// A failure in the capture loop that stops that source only.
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

    fn classify_capture(operation: &str, error: &windows::core::Error) -> AudioError {
        let code = error.code();
        let message = format!(
            "{operation} failed (HRESULT 0x{:08X}): {error}",
            code.0 as u32
        );
        if code.0 == HRESULT_DEVICE_INVALIDATED {
            AudioError::DeviceInvalidated(message)
        } else {
            AudioError::CaptureFailure(message)
        }
    }

    /// Classifies an open-path error, preferring [`AudioError::CaptureEnded`]
    /// when the target process exited while the call was in flight.
    fn classify_target(
        process_id: ProcessId,
        operation: &str,
        error: &windows::core::Error,
    ) -> AudioError {
        if process_state(process_id.get()) == ProcessState::Exited {
            return AudioError::CaptureEnded(format!(
                "process {} exited during {operation}",
                process_id.get()
            ));
        }
        classify_capture(operation, error)
    }

    #[windows::core::implement(IActivateAudioInterfaceCompletionHandler)]
    struct ActivationHandler {
        sender: SyncSender<Result<usize, AudioError>>,
    }

    impl IActivateAudioInterfaceCompletionHandler_Impl for ActivationHandler_Impl {
        fn ActivateCompleted(
            &self,
            activateoperation: windows::core::Ref<'_, IActivateAudioInterfaceAsyncOperation>,
        ) -> windows::core::Result<()> {
            let outcome = activation_outcome(&activateoperation);
            let _ = self.sender.send(outcome);
            Ok(())
        }
    }

    fn activation_outcome(
        operation: &windows::core::Ref<'_, IActivateAudioInterfaceAsyncOperation>,
    ) -> Result<usize, AudioError> {
        let operation = operation.ok().map_err(|error| {
            AudioError::CaptureFailure(format!("activation operation was null: {error}"))
        })?;
        let mut activate_result = windows::core::HRESULT(0);
        let mut interface: Option<windows::core::IUnknown> = None;
        // SAFETY: both out pointers are valid for the duration of the call.
        unsafe { operation.GetActivateResult(&mut activate_result, &mut interface) }.map_err(
            |error| {
                classify_capture(
                    "IActivateAudioInterfaceAsyncOperation::GetActivateResult",
                    &error,
                )
            },
        )?;
        activate_result
            .ok()
            .map_err(|error| classify_capture("process-loopback activation", &error))?;
        let unknown = interface.ok_or_else(|| {
            AudioError::CaptureFailure("activation returned no interface".to_owned())
        })?;
        let client: IAudioClient = unknown.cast().map_err(|error| {
            AudioError::CaptureFailure(format!("activated interface is not IAudioClient: {error}"))
        })?;
        // The completion callback runs on an MTA thread and the waiting capture
        // thread also initializes COM as MTA, so the activated interface can be
        // handed across threads without marshaling. Passing the owned pointer
        // as a `usize` avoids wrapping a non-`Send` COM interface for handoff.
        Ok(client.into_raw() as usize)
    }

    fn activate_process_loopback(process_id: ProcessId) -> Result<IAudioClient, AudioError> {
        let pid = process_id.get();
        let mut params = AUDIOCLIENT_ACTIVATION_PARAMS {
            ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
            Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
                ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                    TargetProcessId: pid,
                    // Process loopback only captures the target process tree in
                    // this mode; the exclude mode means "every process except".
                    ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
                },
            },
        };
        let mut variant = PROPVARIANT::default();
        // SAFETY: `variant` is zero-initialized; the inner PROPVARIANT layout
        // is written through pointers because the outer type is a union. The
        // blob points at `params`, which stays at this stack address until the
        // callback below has completed.
        unsafe {
            let inner = ptr::addr_of_mut!(variant.Anonymous).cast::<PROPVARIANT_0_0>();
            (*inner).vt = VT_BLOB;
            (*inner).Anonymous.blob = BLOB {
                cbSize: std::mem::size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
                pBlobData: ptr::addr_of_mut!(params).cast::<u8>(),
            };
        }

        let (sender, receiver) = mpsc::sync_channel(1);
        let handler: IActivateAudioInterfaceCompletionHandler = ActivationHandler { sender }.into();

        // SAFETY: `variant` and its `params` blob outlive the asynchronous
        // activation because this function waits for the callback below.
        let operation = unsafe {
            ActivateAudioInterfaceAsync(
                VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
                &IAudioClient::IID,
                Some(&variant),
                &handler,
            )
        }
        .map_err(|error| classify_target(process_id, "ActivateAudioInterfaceAsync", &error))?;

        let outcome = match receiver.recv_timeout(Duration::from_secs(10)) {
            Ok(outcome) => outcome,
            Err(RecvTimeoutError::Timeout) => {
                Err(wait_timeout(process_id, "process-loopback activation"))
            }
            Err(RecvTimeoutError::Disconnected) => Err(AudioError::CaptureFailure(
                "process-loopback activation handler disconnected".to_owned(),
            )),
        };
        drop(operation);
        drop(handler);

        let raw = outcome.map_err(|error| {
            if process_state(pid) == ProcessState::Exited {
                AudioError::CaptureEnded(format!(
                    "process {pid} exited during process-loopback activation"
                ))
            } else {
                error
            }
        })?;
        if raw == 0 {
            return Err(AudioError::CaptureFailure(
                "activation returned a null IAudioClient".to_owned(),
            ));
        }
        // SAFETY: the raw pointer came from `IAudioClient::into_raw` in the MTA
        // callback and ownership is reclaimed exactly once on this MTA thread.
        Ok(unsafe { IAudioClient::from_raw(raw as *mut c_void) })
    }

    /// Watches the root process so an idle capture notices that it exited.
    struct ProcessWatch(HANDLE);

    impl ProcessWatch {
        fn open(pid: u32) -> Option<Self> {
            // SAFETY: opens a SYNCHRONIZE handle owned by this wrapper.
            unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) }
                .ok()
                .map(Self)
        }

        fn has_exited(&self) -> bool {
            // SAFETY: the handle is a live process handle owned by `self`.
            (unsafe { WaitForSingleObject(self.0, 0) }) == WAIT_OBJECT_0
        }
    }

    impl Drop for ProcessWatch {
        fn drop(&mut self) {
            // SAFETY: the handle was opened by `OpenProcess` and is closed once.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }

    /// A capture wave format with at least 8-byte alignment for `Initialize`.
    #[repr(align(8))]
    struct AlignedWave(WAVEFORMATEX);

    impl AlignedWave {
        fn as_ptr(&self) -> *const WAVEFORMATEX {
            ptr::addr_of!(self.0)
        }
    }

    /// The fixed 48 kHz stereo 16-bit PCM capture format.
    fn capture_wave_format() -> AlignedWave {
        AlignedWave(WAVEFORMATEX {
            wFormatTag: 1, // WAVE_FORMAT_PCM
            nChannels: INTERNAL_CHANNELS,
            nSamplesPerSec: INTERNAL_SAMPLE_RATE,
            nAvgBytesPerSec: INTERNAL_SAMPLE_RATE * CAPTURE_FRAME_BYTES as u32,
            nBlockAlign: CAPTURE_FRAME_BYTES as u16,
            wBitsPerSample: 16,
            cbSize: 0,
        })
    }

    /// An initialized, running capture client. All buffers are preallocated.
    struct CaptureSession {
        client: IAudioClient,
        capture: IAudioCaptureClient,
        event: EventHandle,
        watch: Option<ProcessWatch>,
        scratch: Vec<f32>,
    }

    impl CaptureSession {
        fn open(process_id: ProcessId) -> Result<Self, AudioError> {
            if process_state(process_id.get()) == ProcessState::Exited {
                return Err(AudioError::CaptureEnded(format!(
                    "process {} is not running",
                    process_id.get()
                )));
            }

            let client = activate_process_loopback(process_id)?;
            let format = capture_wave_format();
            // SAFETY: `format` is an aligned, valid PCM format that outlives
            // the call; process loopback requires LOOPBACK | EVENTCALLBACK
            // with periodicity 0, and AUTOCONVERTPCM converts the endpoint
            // mix to the requested 16-bit format as in Microsoft's sample.
            unsafe {
                client.Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    AUDCLNT_STREAMFLAGS_LOOPBACK
                        | AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                        | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
                    0,
                    0,
                    format.as_ptr(),
                    None,
                )
            }
            .map_err(|error| {
                classify_target(
                    process_id,
                    "IAudioClient::Initialize(process loopback)",
                    &error,
                )
            })?;

            // SAFETY: the client is initialized on this thread.
            let capture: IAudioCaptureClient = unsafe { client.GetService() }.map_err(|error| {
                classify_target(
                    process_id,
                    "IAudioClient::GetService(IAudioCaptureClient)",
                    &error,
                )
            })?;
            // SAFETY: the client is initialized on this thread.
            let buffer_frames = unsafe { client.GetBufferSize() }.map_err(|error| {
                classify_target(process_id, "IAudioClient::GetBufferSize", &error)
            })?;
            let event = EventHandle::create()
                .map_err(|error| classify_target(process_id, "CreateEventW", &error))?;
            // SAFETY: the event handle is owned by this session and outlives
            // the client.
            unsafe { client.SetEventHandle(event.0) }.map_err(|error| {
                classify_target(process_id, "IAudioClient::SetEventHandle", &error)
            })?;

            let scratch = vec![0.0; buffer_frames as usize * usize::from(INTERNAL_CHANNELS)];
            let watch = ProcessWatch::open(process_id.get());

            // SAFETY: the client is initialized on this thread.
            unsafe { client.Start() }
                .map_err(|error| classify_target(process_id, "IAudioClient::Start", &error))?;

            tracing::debug!(
                process = process_id.get(),
                buffer_frames,
                "process-loopback capture started"
            );

            Ok(Self {
                client,
                capture,
                event,
                watch,
                scratch,
            })
        }

        fn run(
            &mut self,
            sink: &mut dyn CaptureSink,
            shutdown: &AtomicBool,
            metrics: &CaptureMetrics,
        ) -> Option<Fault> {
            let mut consecutive_timeouts = 0_u32;
            loop {
                if shutdown.load(Ordering::Acquire) {
                    return None;
                }
                // SAFETY: the event handle is live on this thread.
                let waited = unsafe { WaitForSingleObject(self.event.0, CAPTURE_WAIT_MS) };
                if waited == WAIT_TIMEOUT {
                    metrics.wait_timeouts.fetch_add(1, Ordering::Relaxed);
                    consecutive_timeouts = consecutive_timeouts.saturating_add(1);
                    if consecutive_timeouts >= PROCESS_POLL_TIMEOUTS {
                        consecutive_timeouts = 0;
                        if self.watch.as_ref().is_some_and(ProcessWatch::has_exited) {
                            return Some(Fault::new(FAULT_CAPTURE_ENDED, "capture process exited"));
                        }
                    }
                    continue;
                }
                if waited != WAIT_OBJECT_0 {
                    return Some(Fault::new(
                        HRESULT_FAIL,
                        format!("WaitForSingleObject returned {}", waited.0),
                    ));
                }
                consecutive_timeouts = 0;
                if let Err(fault) = self.drain(sink, shutdown, metrics) {
                    return Some(fault);
                }
            }
        }

        fn drain(
            &mut self,
            sink: &mut dyn CaptureSink,
            shutdown: &AtomicBool,
            metrics: &CaptureMetrics,
        ) -> Result<(), Fault> {
            loop {
                if shutdown.load(Ordering::Acquire) {
                    return Ok(());
                }
                // SAFETY: the capture client is live on this thread.
                let next = unsafe { self.capture.GetNextPacketSize() }.map_err(|error| {
                    Fault::from_wasapi("IAudioCaptureClient::GetNextPacketSize", &error)
                })?;
                if next == 0 {
                    return Ok(());
                }

                let mut data: *mut u8 = ptr::null_mut();
                let mut frames = 0_u32;
                let mut flags = 0_u32;
                // SAFETY: the out pointers are valid; timestamp outputs are not
                // needed for process-loopback capture.
                unsafe {
                    self.capture
                        .GetBuffer(&mut data, &mut frames, &mut flags, None, None)
                }
                .map_err(|error| Fault::from_wasapi("IAudioCaptureClient::GetBuffer", &error))?;
                if frames == 0 {
                    // SAFETY: releasing zero frames is a no-op on the buffer.
                    let _ = unsafe { self.capture.ReleaseBuffer(0) };
                    continue;
                }

                let flag_bits = flags;
                let silent = flag_bits & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0;
                let discontinuity =
                    flag_bits & (AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32) != 0;
                let frame_count = frames as usize;
                let sample_count = frame_count * usize::from(INTERNAL_CHANNELS);
                if sample_count > self.scratch.len() {
                    // Defensive growth for an unexpected packet size; the
                    // preallocated buffer covers the endpoint buffer size.
                    self.scratch.resize(sample_count, 0.0);
                }

                if silent || data.is_null() {
                    if !silent {
                        // SAFETY: the packet was acquired above and is released once.
                        let _ = unsafe { self.capture.ReleaseBuffer(frames) };
                        return Err(Fault::new(
                            HRESULT_FAIL,
                            "IAudioCaptureClient::GetBuffer returned null data for a non-silent packet",
                        ));
                    }
                    self.scratch[..sample_count].fill(0.0);
                } else {
                    // SAFETY: `data` is valid for `frames` frames of 16-bit
                    // stereo PCM (4 bytes per frame) until `ReleaseBuffer`.
                    let bytes =
                        unsafe { slice::from_raw_parts(data, frame_count * CAPTURE_FRAME_BYTES) };
                    decode_interleaved(bytes, PcmFormat::I16, &mut self.scratch[..sample_count]);
                }

                // SAFETY: the packet acquired above is released once, before
                // the sink runs; its audio is already copied into `scratch`.
                if let Err(error) = unsafe { self.capture.ReleaseBuffer(frames) } {
                    return Err(Fault::from_wasapi(
                        "IAudioCaptureClient::ReleaseBuffer",
                        &error,
                    ));
                }

                sink.captured(CapturePacket {
                    frames: &self.scratch[..sample_count],
                    flags: CapturePacketFlags {
                        silent,
                        discontinuity,
                    },
                });

                metrics.packets.fetch_add(1, Ordering::Relaxed);
                if silent {
                    metrics.silent_packets.fetch_add(1, Ordering::Relaxed);
                }
                if discontinuity {
                    metrics.discontinuities.fetch_add(1, Ordering::Relaxed);
                }
                metrics
                    .frames_captured
                    .fetch_add(u64::from(frames), Ordering::Relaxed);
            }
        }

        fn stop(&self) {
            // SAFETY: the client is live on this thread; stopping a stopped
            // client is an error that is ignored at teardown.
            let _ = unsafe { self.client.Stop() };
        }
    }

    fn run(
        process_id: ProcessId,
        sink: &mut dyn CaptureSink,
        shutdown: &AtomicBool,
        metrics: &CaptureMetrics,
        init_tx: SyncSender<Result<(), AudioError>>,
    ) {
        let apartment = match ComApartment::init() {
            Ok(apartment) => apartment,
            Err(error) => {
                let _ = init_tx.send(Err(classify_capture("CoInitializeEx", &error)));
                return;
            }
        };

        let mut session = match CaptureSession::open(process_id) {
            Ok(session) => session,
            Err(error) => {
                let _ = init_tx.send(Err(error));
                return;
            }
        };

        if init_tx.send(Ok(())).is_err() {
            session.stop();
            return;
        }

        if let Some(fault) = session.run(sink, shutdown, metrics) {
            tracing::warn!(
                process = process_id.get(),
                hresult = format_args!("0x{:08X}", fault.hresult as u32),
                message = %fault.message,
                "capture source stopped"
            );
            metrics.record_fault(fault.hresult);
        }

        session.stop();
        drop(session);
        drop(apartment);
    }

    pub(super) fn spawn_thread(
        options: CaptureOptions,
        mut sink: Box<dyn CaptureSink>,
        metrics: Arc<CaptureMetrics>,
        shutdown: Arc<AtomicBool>,
    ) -> Result<JoinHandle<()>, AudioError> {
        let (init_tx, init_rx) = mpsc::sync_channel::<Result<(), AudioError>>(1);
        let thread_metrics = Arc::clone(&metrics);
        let thread_shutdown = Arc::clone(&shutdown);
        let handle = thread::Builder::new()
            .name(format!("wsm-capture-{}", options.process_id.get()))
            .spawn(move || {
                run(
                    options.process_id,
                    sink.as_mut(),
                    &thread_shutdown,
                    &thread_metrics,
                    init_tx,
                );
            })
            .map_err(|error| {
                AudioError::CaptureFailure(format!("failed to spawn capture thread: {error}"))
            })?;

        match init_rx.recv() {
            Ok(Ok(())) => Ok(handle),
            Ok(Err(error)) => {
                let _ = handle.join();
                Err(error)
            }
            Err(_) => {
                let _ = handle.join();
                Err(AudioError::CaptureFailure(
                    "capture thread exited during initialization".to_owned(),
                ))
            }
        }
    }
}

/// `WAIT_SLICE_MS` between event waits so shutdown and process exit are noticed.
const CAPTURE_WAIT_MS: u32 = 50;

/// `ERROR_INVALID_PARAMETER` converted with `HRESULT_FROM_WIN32`.
const HRESULT_FROM_WIN32_INVALID_PARAMETER: i32 = 0x8007_0057_u32 as i32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProcessState {
    Running,
    Exited,
    Unknown,
}

#[cfg(windows)]
fn process_state(pid: u32) -> ProcessState {
    use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };

    match unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) } {
        Ok(handle) => {
            // SAFETY: the handle was opened by `OpenProcess` and is live.
            let exited = (unsafe { WaitForSingleObject(handle, 0) }) == WAIT_OBJECT_0;
            // SAFETY: the handle is owned by this function and closed once.
            let _ = unsafe { CloseHandle(handle) };
            if exited {
                ProcessState::Exited
            } else {
                ProcessState::Running
            }
        }
        Err(error) if error.code().0 == HRESULT_FROM_WIN32_INVALID_PARAMETER => {
            ProcessState::Exited
        }
        Err(_) => ProcessState::Unknown,
    }
}

#[cfg(not(windows))]
fn process_state(_pid: u32) -> ProcessState {
    ProcessState::Unknown
}

fn wait_timeout(process_id: ProcessId, operation: &str) -> AudioError {
    if process_state(process_id.get()) == ProcessState::Exited {
        AudioError::CaptureEnded(format!(
            "process {} exited during {operation}",
            process_id.get()
        ))
    } else {
        AudioError::CaptureFailure(format!("timed out waiting for {operation}"))
    }
}

#[cfg(test)]
mod tests {
    use wsm_core::{ProcessId, SourceId};

    use super::{
        AudioError, CaptureMetrics, CaptureOptions, CapturePacket, CapturePacketFlags,
        CaptureSource, CaptureStats, FAULT_CAPTURE_ENDED, HRESULT_DEVICE_INVALIDATED, HRESULT_FAIL,
        ProcessState, process_state,
    };

    #[test]
    fn options_require_a_real_process_and_process_tree() {
        let valid = CaptureOptions::for_process(ProcessId::new(42));
        assert!(valid.validate().is_ok());
        assert_eq!(valid.source_id(), SourceId::new(42));
        assert!(valid.include_process_tree);

        let unnamed = CaptureOptions::for_process(ProcessId::new(0));
        assert!(matches!(
            unnamed.validate(),
            Err(AudioError::InvalidConfig(_))
        ));

        let no_tree = CaptureOptions {
            process_id: ProcessId::new(42),
            include_process_tree: false,
        };
        assert!(matches!(
            no_tree.validate(),
            Err(AudioError::InvalidConfig(_))
        ));
    }

    #[test]
    fn starting_with_invalid_options_fails_before_spawning() {
        let options = CaptureOptions::for_process(ProcessId::new(0));
        let result = CaptureSource::start(options, |_packet: CapturePacket<'_>| {});
        assert!(matches!(result, Err(AudioError::InvalidConfig(_))));
    }

    #[test]
    fn packet_flags_are_plain_data() {
        let flags = CapturePacketFlags {
            silent: true,
            discontinuity: false,
        };
        assert!(flags.silent);
        assert!(!flags.discontinuity);
        assert_eq!(
            CapturePacketFlags::default(),
            CapturePacketFlags {
                silent: false,
                discontinuity: false
            }
        );
    }

    #[test]
    fn stats_snapshot_reads_counters() {
        let metrics = CaptureMetrics::default();
        metrics
            .packets
            .fetch_add(3, std::sync::atomic::Ordering::Relaxed);
        metrics
            .frames_captured
            .fetch_add(480, std::sync::atomic::Ordering::Relaxed);
        metrics
            .silent_packets
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        metrics
            .discontinuities
            .fetch_add(2, std::sync::atomic::Ordering::Relaxed);
        metrics
            .wait_timeouts
            .fetch_add(5, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(
            metrics.snapshot(),
            CaptureStats {
                frames_captured: 480,
                packets: 3,
                silent_packets: 1,
                discontinuities: 2,
                wait_timeouts: 5,
            }
        );
    }

    #[test]
    fn faults_map_to_typed_errors_and_clear() {
        let metrics = CaptureMetrics::default();
        let pid = ProcessId::new(7);

        metrics.record_fault(HRESULT_DEVICE_INVALIDATED);
        assert!(matches!(
            metrics.take_fault(pid),
            Some(AudioError::DeviceInvalidated(_))
        ));
        assert!(metrics.take_fault(pid).is_none());

        metrics.record_fault(FAULT_CAPTURE_ENDED);
        assert!(matches!(
            metrics.take_fault(pid),
            Some(AudioError::CaptureEnded(_))
        ));

        metrics.record_fault(HRESULT_FAIL);
        assert!(matches!(
            metrics.take_fault(pid),
            Some(AudioError::CaptureFailure(_))
        ));
    }

    #[test]
    fn first_fault_is_kept_until_taken() {
        let metrics = CaptureMetrics::default();
        let pid = ProcessId::new(9);
        metrics.record_fault(HRESULT_DEVICE_INVALIDATED);
        metrics.record_fault(HRESULT_FAIL);
        assert!(matches!(
            metrics.take_fault(pid),
            Some(AudioError::DeviceInvalidated(_))
        ));
        metrics.record_fault(HRESULT_FAIL);
        metrics.clear_fault();
        assert!(metrics.take_fault(pid).is_none());
    }

    #[test]
    fn faults_are_isolated_per_source() {
        let first = CaptureMetrics::default();
        let second = CaptureMetrics::default();
        let pid = ProcessId::new(11);
        first.record_fault(HRESULT_DEVICE_INVALIDATED);
        assert!(second.take_fault(pid).is_none());
        assert!(matches!(
            first.take_fault(pid),
            Some(AudioError::DeviceInvalidated(_))
        ));
    }

    #[test]
    fn process_state_never_reports_running_for_no_process() {
        // Process id 0 is never a user-mode process; only assert it is not
        // reported as running on any platform.
        assert_ne!(process_state(0), ProcessState::Running);
    }
}
