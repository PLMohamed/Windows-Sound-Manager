//! Process-loopback feasibility spike (task 03-03).
//!
//! This is a deliberately small, non-production probe that answers whether
//! WASAPI process loopback can be the basis of routing:
//!
//! - activate `VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK` for one process (or its
//!   process tree);
//! - capture the stream as 48 kHz stereo `f32` (16-bit PCM on the wire via
//!   `AUTOCONVERTPCM`) and optionally write it to a WAV file;
//! - optionally mute the target's original sessions to see whether capture
//!   continues while the original output is silenced;
//! - fan the same captured audio out to up to two render endpoints with
//!   independent gains through the 03-02 render client;
//! - print underrun, queue, latency, and short-run drift figures.
//!
//! Manual procedure and the go/no-go decision live in
//! `docs/phases/phase-03-audio-engine/03-03-process-loopback-spike.md`.
//!
//! Process loopback always isolates the target process **tree** (the target
//! plus its descendants); `PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE`
//! would instead capture every other process, so the spike always activates
//! the include-tree mode.
//!
//! Run on Windows from the workspace root:
//!
//! ```text
//! cargo run -p wsm-audio --example process_loopback_spike -- --list
//! cargo run -p wsm-audio --example process_loopback_spike -- --name Spotify.exe --seconds 15 --wav capture.wav --mute-original
//! cargo run -p wsm-audio --example process_loopback_spike -- --pid 1234 --outputs 0=1.0,1=0.5
//! ```
//!
//! Deliberate spike shortcuts (not production patterns): the capture thread
//! allocates a decoded `Vec<f32>` per packet, error/activation handoff uses
//! `Mutex` on control threads, and output taps drop newest frames on overflow
//! without clock-drift correction. Production capture and fan-out belong to
//! tasks 03-04, 03-05, and 03-07.

#![allow(clippy::print_stdout, clippy::print_stderr)]

use std::path::PathBuf;

#[cfg(windows)]
use std::collections::HashSet;
#[cfg(windows)]
use std::ffi::c_void;
#[cfg(windows)]
use std::fs::File;
#[cfg(windows)]
use std::io::{Seek, SeekFrom, Write};
#[cfg(windows)]
use std::ptr;
#[cfg(windows)]
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
#[cfg(windows)]
use std::sync::mpsc::{self, SyncSender};
#[cfg(windows)]
use std::sync::{Arc, Condvar, Mutex};
#[cfg(windows)]
use std::thread::{self, JoinHandle};
#[cfg(windows)]
use std::time::{Duration, Instant};

#[cfg(windows)]
use wsm_audio::format::{INTERNAL_CHANNELS, INTERNAL_SAMPLE_RATE, PcmFormat, decode_interleaved};
#[cfg(windows)]
use wsm_audio::{FrameSource, RenderOptions, RenderStream};
#[cfg(windows)]
use wsm_core::DeviceId;

#[cfg(windows)]
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
#[cfg(windows)]
use windows::Win32::Foundation::PROPERTYKEY;
#[cfg(windows)]
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
#[cfg(windows)]
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY, AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
    AUDCLNT_STREAMFLAGS_LOOPBACK, AUDIOCLIENT_ACTIVATION_PARAMS, AUDIOCLIENT_ACTIVATION_PARAMS_0,
    AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK, AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS,
    ActivateAudioInterfaceAsync, DEVICE_STATE_ACTIVE, IActivateAudioInterfaceAsyncOperation,
    IActivateAudioInterfaceCompletionHandler, IActivateAudioInterfaceCompletionHandler_Impl,
    IAudioCaptureClient, IAudioClient, IAudioSessionControl2, IAudioSessionManager2, IMMDevice,
    IMMDeviceCollection, IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator,
    PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE, VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
    WAVEFORMATEX, eRender,
};
#[cfg(windows)]
use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PROPVARIANT_0_0};
#[cfg(windows)]
use windows::Win32::System::Com::{
    BLOB, CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize, STGM_READ,
};
#[cfg(windows)]
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
#[cfg(windows)]
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
#[cfg(windows)]
use windows::Win32::System::Variant::VT_BLOB;
#[cfg(windows)]
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
#[cfg(windows)]
use windows::core::Interface;

/// Maximum audio buffered per output tap in stereo frames. `1 << 18` is
/// 262,144 frames (~5.46 s at 48 kHz) and a power of two for index masking.
const TAP_CAPACITY_FRAMES: usize = 1 << 18;

/// How often the capture thread's event wait wakes to check the stop flag.
const CAPTURE_WAIT_MS: u32 = 50;

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("process_loopback_spike: {message}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let args = match parse_args()? {
        Parsed::Help => {
            print_help();
            return Ok(());
        }
        Parsed::Run(args) => args,
    };

    #[cfg(not(windows))]
    {
        let _ = args;
        return Err("process loopback is only available on Windows".to_owned());
    }

    #[cfg(windows)]
    {
        let _com = ComGuard::init()?;
        let endpoints = list_endpoints()?;

        if args.list {
            print_endpoints(&endpoints);
        }

        if args.target.is_none() {
            if !args.list {
                print_endpoints(&endpoints);
            }
            return Ok(());
        }

        run_spike(&args, &endpoints)
    }
}

#[derive(Debug, Clone)]
enum Target {
    Pid(u32),
    Name(String),
}

#[derive(Debug)]
struct SpikeArgs {
    target: Option<Target>,
    seconds: u64,
    /// Optional `index=gain` output specification.
    outputs: Vec<(usize, f32)>,
    wav: Option<PathBuf>,
    mute_original: bool,
    list: bool,
    /// Opens and closes the capture client without expecting an audible app.
    smoke: bool,
}

enum Parsed {
    Help,
    Run(SpikeArgs),
}

impl Default for SpikeArgs {
    fn default() -> Self {
        Self {
            target: None,
            seconds: 10,
            outputs: Vec::new(),
            wav: None,
            mute_original: false,
            list: false,
            smoke: false,
        }
    }
}

fn parse_args() -> Result<Parsed, String> {
    let mut args = SpikeArgs::default();
    let mut iter = std::env::args().skip(1);
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(Parsed::Help),
            "--list" => args.list = true,
            "--mute-original" => args.mute_original = true,
            "--smoke" => args.smoke = true,
            "--pid" => {
                let value = iter.next().ok_or("--pid needs a value")?;
                let pid = value
                    .parse::<u32>()
                    .map_err(|_| format!("--pid value '{value}' is not a process id"))?;
                args.target = Some(Target::Pid(pid));
            }
            "--name" => {
                let value = iter.next().ok_or("--name needs a value")?;
                args.target = Some(Target::Name(value));
            }
            "--seconds" => {
                let value = iter.next().ok_or("--seconds needs a value")?;
                args.seconds = value
                    .parse::<u64>()
                    .map_err(|_| format!("--seconds value '{value}' is not a number"))?
                    .clamp(1, 3600);
            }
            "--wav" => {
                let value = iter.next().ok_or("--wav needs a path")?;
                args.wav = Some(PathBuf::from(value));
            }
            "--outputs" => {
                let value = iter.next().ok_or("--outputs needs a value")?;
                args.outputs = parse_outputs(&value)?;
            }
            other => return Err(format!("unknown argument '{other}' (try --help)")),
        }
    }
    Ok(Parsed::Run(args))
}

fn parse_outputs(spec: &str) -> Result<Vec<(usize, f32)>, String> {
    let mut outputs = Vec::new();
    for part in spec.split(',') {
        let (index, gain) = part
            .split_once('=')
            .ok_or_else(|| format!("output '{part}' must look like index=gain"))?;
        let index = index
            .trim()
            .parse::<usize>()
            .map_err(|_| format!("output index '{index}' is not a number"))?;
        let gain = gain
            .trim()
            .parse::<f32>()
            .map_err(|_| format!("output gain '{gain}' is not a number"))?;
        if !(0.0..=4.0).contains(&gain) {
            return Err(format!("output gain {gain} is outside 0.0..=4.0"));
        }
        outputs.push((index, gain));
    }
    if outputs.is_empty() || outputs.len() > 2 {
        return Err("the spike fans out to one or two outputs".to_owned());
    }
    Ok(outputs)
}

fn print_help() {
    println!(
        "\
process_loopback_spike - WASAPI process-loopback feasibility spike (task 03-03)

USAGE:
  process_loopback_spike --list
  process_loopback_spike (--pid <PID> | --name <EXE>) [OPTIONS]

OPTIONS:
  --pid <PID>          target process id (captures its process tree)
  --name <EXE>         target executable name (for example Spotify.exe); fails if ambiguous
  --seconds <N>        capture duration in seconds (default 10, max 3600)
  --outputs <SPEC>     up to two outputs as index=gain pairs, e.g. 0=1.0,1=0.5
                       indices come from --list; default is the first two endpoints at 1.0
  --wav <PATH>         write the captured target audio as 48 kHz stereo 16-bit PCM WAV
  --mute-original      mute the target's sessions on render endpoints during capture, then restore
  --list               list active render endpoints (indices used by --outputs)
  --smoke              open the capture client, start and stop it briefly without rendering
  -h, --help           show this help"
    );
}

// ---------------------------------------------------------------------------
// Platform helpers (all COM calls stay on the thread that initialized COM).
// ---------------------------------------------------------------------------

#[cfg(windows)]
struct ComGuard;

#[cfg(windows)]
impl ComGuard {
    fn init() -> Result<Self, String> {
        // SAFETY: called once on a thread that will only use COM on this thread.
        let result = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        result
            .ok()
            .map(|()| Self)
            .map_err(|error| format!("CoInitializeEx failed: {error}"))
    }
}

#[cfg(windows)]
impl Drop for ComGuard {
    fn drop(&mut self) {
        // SAFETY: balances the successful `CoInitializeEx` in `init`.
        unsafe { CoUninitialize() };
    }
}

#[cfg(windows)]
#[derive(Debug, Clone)]
struct Endpoint {
    index: usize,
    name: String,
    endpoint_id: String,
    device_id: DeviceId,
}

#[cfg(windows)]
fn stable_device_id(endpoint_id: &str) -> DeviceId {
    DeviceId::new(wsm_core::fnv1a64(endpoint_id))
}

#[cfg(windows)]
fn list_endpoints() -> Result<Vec<Endpoint>, String> {
    // SAFETY: COM is initialized on this thread and all COM objects stay here.
    let enumerator: IMMDeviceEnumerator = unsafe {
        CoCreateInstance(
            &MMDeviceEnumerator,
            None::<&windows::core::IUnknown>,
            CLSCTX_ALL,
        )
    }
    .map_err(|error| format!("CoCreateInstance(MMDeviceEnumerator) failed: {error}"))?;
    // SAFETY: the enumerator is live on this thread.
    let collection: IMMDeviceCollection =
        unsafe { enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) }
            .map_err(|error| format!("EnumAudioEndpoints failed: {error}"))?;
    // SAFETY: the collection is live on this thread.
    let count = unsafe { collection.GetCount() }
        .map_err(|error| format!("IMMDeviceCollection::GetCount failed: {error}"))?;

    let mut endpoints = Vec::new();
    for raw_index in 0..count {
        // SAFETY: `raw_index` is within the reported count.
        let device: IMMDevice = match unsafe { collection.Item(raw_index) } {
            Ok(device) => device,
            Err(error) => {
                eprintln!("skipping endpoint {raw_index}: {error}");
                continue;
            }
        };
        let endpoint_id = match endpoint_id(&device) {
            Ok(id) => id,
            Err(message) => {
                eprintln!("skipping endpoint {raw_index}: {message}");
                continue;
            }
        };
        let name = endpoint_name(&device).unwrap_or_else(|| "Unnamed endpoint".to_owned());
        let device_id = stable_device_id(&endpoint_id);
        endpoints.push(Endpoint {
            index: 0,
            name,
            endpoint_id,
            device_id,
        });
    }

    endpoints.sort_by(|left, right| {
        left.name
            .to_lowercase()
            .cmp(&right.name.to_lowercase())
            .then_with(|| left.endpoint_id.cmp(&right.endpoint_id))
    });
    for (index, endpoint) in endpoints.iter_mut().enumerate() {
        endpoint.index = index;
    }
    Ok(endpoints)
}

#[cfg(windows)]
fn endpoint_id(device: &IMMDevice) -> Result<String, String> {
    // SAFETY: the device is live; `GetId` returns a CoTaskMem-allocated string.
    let value =
        unsafe { device.GetId() }.map_err(|error| format!("IMMDevice::GetId failed: {error}"))?;
    // SAFETY: the pointer is NUL-terminated and owned by the caller.
    let converted =
        unsafe { value.to_string() }.map_err(|_| "endpoint id was not valid UTF-16".to_owned());
    // SAFETY: the pointer was allocated by `GetId` and is freed once.
    unsafe { CoTaskMemFree(Some(value.as_ptr().cast::<c_void>().cast_const())) };
    converted
}

#[cfg(windows)]
fn endpoint_name(device: &IMMDevice) -> Option<String> {
    // SAFETY: the device is live; the store is opened on this thread.
    let store: IPropertyStore = unsafe { device.OpenPropertyStore(STGM_READ) }.ok()?;
    read_string(&store, &PKEY_Device_FriendlyName)
}

#[cfg(windows)]
fn read_string(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<String> {
    // SAFETY: `store` is live; the PROPVARIANT clears itself on drop.
    let value = unsafe { store.GetValue(key) }.ok()?;
    // SAFETY: the PROPVARIANT is live and the returned string is CoTaskMem-allocated.
    let allocated =
        unsafe { windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc(&value) }
            .ok()?;
    // SAFETY: the pointer is NUL-terminated and owned by the caller.
    let text = unsafe { allocated.to_string() }.ok();
    // SAFETY: the pointer was allocated by `PropVariantToStringAlloc`.
    unsafe { CoTaskMemFree(Some(allocated.as_ptr().cast::<c_void>().cast_const())) };
    text.filter(|text| !text.trim().is_empty())
}

#[cfg(windows)]
fn print_endpoints(endpoints: &[Endpoint]) {
    if endpoints.is_empty() {
        println!("no active render endpoints");
        return;
    }
    for endpoint in endpoints {
        println!(
            "  [{}] {} ({})",
            endpoint.index, endpoint.name, endpoint.device_id
        );
    }
}

#[cfg(windows)]
#[derive(Debug, Clone)]
struct ProcessEntry {
    pid: u32,
    parent: u32,
    exe: String,
}

#[cfg(windows)]
fn list_processes() -> Result<Vec<ProcessEntry>, String> {
    // SAFETY: creates an owned snapshot handle.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }
        .map_err(|error| format!("CreateToolhelp32Snapshot failed: {error}"))?;
    // SAFETY: `PROCESSENTRY32W` is a plain data struct; `dwSize` must be set.
    let mut entry = PROCESSENTRY32W {
        dwSize: u32::try_from(std::mem::size_of::<PROCESSENTRY32W>())
            .map_err(|_| "PROCESSENTRY32W is too large".to_owned())?,
        ..PROCESSENTRY32W::default()
    };

    let mut processes = Vec::new();
    // SAFETY: `snapshot` is live and `entry` is a writable buffer.
    if unsafe { Process32FirstW(snapshot, &mut entry) }.is_ok() {
        loop {
            let end = entry
                .szExeFile
                .iter()
                .position(|unit| *unit == 0)
                .unwrap_or(entry.szExeFile.len());
            let exe = String::from_utf16_lossy(&entry.szExeFile[..end]);
            processes.push(ProcessEntry {
                pid: entry.th32ProcessID,
                parent: entry.th32ParentProcessID,
                exe,
            });
            // SAFETY: `snapshot` is live and the previous entry was filled.
            if unsafe { Process32NextW(snapshot, &mut entry) }.is_err() {
                break;
            }
        }
    }
    // SAFETY: the snapshot handle is owned by this function and closed once.
    let _ = unsafe { CloseHandle(snapshot) };
    Ok(processes)
}

#[cfg(windows)]
fn resolve_target(target: &Target, processes: &[ProcessEntry]) -> Result<u32, String> {
    match target {
        Target::Pid(pid) => {
            if processes.iter().any(|process| process.pid == *pid) {
                Ok(*pid)
            } else {
                Err(format!("process id {pid} is not running"))
            }
        }
        Target::Name(name) => {
            let wanted = name.to_ascii_lowercase();
            let wanted = if wanted.ends_with(".exe") {
                wanted
            } else {
                format!("{wanted}.exe")
            };
            let matches: Vec<&ProcessEntry> = processes
                .iter()
                .filter(|process| process.exe.to_ascii_lowercase() == wanted)
                .collect();
            match matches.as_slice() {
                [] => Err(format!("no running process named '{name}'")),
                [single] => Ok(single.pid),
                many => Err(format!(
                    "'{name}' matches several processes (pids {}); use --pid",
                    many.iter()
                        .map(|process| process.pid.to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                )),
            }
        }
    }
}

#[cfg(windows)]
fn process_tree(root: u32, processes: &[ProcessEntry]) -> HashSet<u32> {
    let mut tree = HashSet::from([root]);
    loop {
        let before = tree.len();
        for process in processes {
            if tree.contains(&process.parent) {
                tree.insert(process.pid);
            }
        }
        if tree.len() == before {
            break;
        }
    }
    tree
}

/// Mutes or unmutes every render session owned by one of `pids` and returns how
/// many sessions changed.
#[cfg(windows)]
fn set_processes_muted(pids: &HashSet<u32>, mute: bool) -> Result<usize, String> {
    // SAFETY: COM is initialized on this thread.
    let enumerator: IMMDeviceEnumerator = unsafe {
        CoCreateInstance(
            &MMDeviceEnumerator,
            None::<&windows::core::IUnknown>,
            CLSCTX_ALL,
        )
    }
    .map_err(|error| format!("CoCreateInstance(MMDeviceEnumerator) failed: {error}"))?;
    // SAFETY: the enumerator is live on this thread.
    let collection = unsafe { enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) }
        .map_err(|error| format!("EnumAudioEndpoints failed: {error}"))?;
    // SAFETY: the collection is live on this thread.
    let device_count = unsafe { collection.GetCount() }
        .map_err(|error| format!("IMMDeviceCollection::GetCount failed: {error}"))?;

    let mut changed = 0;
    for device_index in 0..device_count {
        // SAFETY: `device_index` is within the reported count.
        let Ok(device) = (unsafe { collection.Item(device_index) }) else {
            continue;
        };
        // SAFETY: the device is live on this thread.
        let Ok(manager) = (unsafe { device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) })
        else {
            continue;
        };
        // SAFETY: the manager is live on this thread.
        let Ok(sessions) = (unsafe { manager.GetSessionEnumerator() }) else {
            continue;
        };
        // SAFETY: the enumerator is live on this thread.
        let Ok(session_count) = (unsafe { sessions.GetCount() }) else {
            continue;
        };
        for session_index in 0..session_count {
            // SAFETY: `session_index` is within the reported count.
            let Ok(control) = (unsafe { sessions.GetSession(session_index) }) else {
                continue;
            };
            let Ok(control2) = control.cast::<IAudioSessionControl2>() else {
                continue;
            };
            // SAFETY: the control is live on this thread.
            let Ok(process_id) = (unsafe { control2.GetProcessId() }) else {
                continue;
            };
            if !pids.contains(&process_id) {
                continue;
            }
            let Ok(volume) = control.cast::<ISimpleAudioVolume>() else {
                continue;
            };
            // SAFETY: a null event context is valid.
            if unsafe { volume.SetMute(mute, ptr::null()) }.is_ok() {
                changed += 1;
            }
        }
    }
    Ok(changed)
}

// ---------------------------------------------------------------------------
// Capture
// ---------------------------------------------------------------------------

#[derive(Debug, Default)]
struct CaptureStats {
    frames_captured: AtomicU64,
    packets: AtomicU64,
    silent_packets: AtomicU64,
    discontinuities: AtomicU64,
    queue_dropped_frames: AtomicU64,
    wait_timeouts: AtomicU64,
}

/// Outcome of `ActivateAudioInterfaceAsync` stored by the COM callback.
#[cfg(windows)]
#[derive(Default)]
struct ActivationState {
    outcome: Mutex<Option<Result<usize, String>>>,
    ready: Condvar,
}

#[cfg(windows)]
#[windows::core::implement(IActivateAudioInterfaceCompletionHandler)]
struct ActivationHandler {
    state: Arc<ActivationState>,
}

#[cfg(windows)]
impl IActivateAudioInterfaceCompletionHandler_Impl for ActivationHandler_Impl {
    fn ActivateCompleted(
        &self,
        activateoperation: windows::core::Ref<'_, IActivateAudioInterfaceAsyncOperation>,
    ) -> windows::core::Result<()> {
        let outcome = activate_result(&activateoperation);
        let mut state = self
            .state
            .outcome
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *state = Some(outcome);
        self.state.ready.notify_all();
        Ok(())
    }
}

#[cfg(windows)]
fn activate_result(
    operation: &windows::core::Ref<'_, IActivateAudioInterfaceAsyncOperation>,
) -> Result<usize, String> {
    let operation = operation
        .ok()
        .map_err(|error| format!("activation operation was null: {error}"))?;
    let mut activate_result = windows::core::HRESULT(0);
    let mut interface: Option<windows::core::IUnknown> = None;
    // SAFETY: both out pointers are valid for the duration of the call.
    unsafe { operation.GetActivateResult(&mut activate_result, &mut interface) }
        .map_err(|error| format!("GetActivateResult failed: {error}"))?;
    activate_result
        .ok()
        .map_err(|error| format!("process-loopback activation failed: {error}"))?;
    let unknown = interface.ok_or("activation returned no interface")?;
    let client: IAudioClient = unknown
        .cast()
        .map_err(|error| format!("activated interface is not IAudioClient: {error}"))?;
    // The completion callback runs on an MTA thread and the waiting capture
    // thread also initializes COM as MTA, so the activated interface can be
    // handed across threads without marshaling. Passing the owned pointer as a
    // `usize` avoids wrapping a non-`Send` COM interface for the handoff.
    Ok(client.into_raw() as usize)
}

#[cfg(windows)]
struct CaptureInfo {
    stream_latency_ms: f32,
    buffer_frames: u32,
}

#[cfg(windows)]
struct CaptureJob {
    pid: u32,
    taps: Vec<Arc<SpscRing>>,
    stats: Arc<CaptureStats>,
    stop: Arc<AtomicBool>,
    error_slot: Arc<Mutex<Option<String>>>,
    wav_path: Option<PathBuf>,
    ready: Option<SyncSender<Result<CaptureInfo, String>>>,
}

#[cfg(windows)]
fn capture_thread(job: CaptureJob) {
    let mut job = job;
    let result = capture_session(&mut job);
    if let Err(message) = result {
        if let Some(sender) = job.ready.take() {
            let _ = sender.send(Err(message.clone()));
        }
        let mut slot = job
            .error_slot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *slot = Some(message);
    }
}

#[cfg(windows)]
fn capture_session(job: &mut CaptureJob) -> Result<(), String> {
    let pid = job.pid;
    let taps = &job.taps;
    let stats = &job.stats;
    let stop = &job.stop;
    let com = CaptureCom::init()?;
    let client = activate_process_loopback(pid)?;

    let capture_format = WAVEFORMATEX {
        wFormatTag: 1, // WAVE_FORMAT_PCM
        nChannels: INTERNAL_CHANNELS,
        nSamplesPerSec: INTERNAL_SAMPLE_RATE,
        nAvgBytesPerSec: INTERNAL_SAMPLE_RATE * u32::from(INTERNAL_CHANNELS) * 2,
        nBlockAlign: INTERNAL_CHANNELS * 2,
        wBitsPerSample: 16,
        cbSize: 0,
    };
    // SAFETY: `capture_format` is a valid PCM format that outlives the call;
    // process loopback requires LOOPBACK | EVENTCALLBACK with periodicity 0,
    // and AUTOCONVERTPCM matches the Microsoft application-loopback sample.
    unsafe {
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK
                | AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
            0,
            0,
            &capture_format,
            None,
        )
    }
    .map_err(|error| format!("IAudioClient::Initialize failed: {error}"))?;

    // SAFETY: the client is initialized on this thread.
    let capture: IAudioCaptureClient = unsafe { client.GetService() }
        .map_err(|error| format!("GetService(IAudioCaptureClient) failed: {error}"))?;
    // SAFETY: the client is initialized on this thread.
    let buffer_frames = unsafe { client.GetBufferSize() }
        .map_err(|error| format!("GetBufferSize failed: {error}"))?;
    // SAFETY: the client is initialized on this thread.
    let stream_latency = unsafe { client.GetStreamLatency() }.unwrap_or(0);
    // SAFETY: creates an owned event handle, wrapped in a guard below.
    let event = unsafe { CreateEventW(None, false, false, None) }
        .map_err(|error| format!("CreateEventW failed: {error}"))?;
    let event = CaptureEvent(event);
    // SAFETY: the event handle lives until the end of this function.
    unsafe { client.SetEventHandle(event.0) }
        .map_err(|error| format!("SetEventHandle failed: {error}"))?;

    let mut wav = match job.wav_path.as_deref() {
        Some(path) => Some(WavWriter::create(path)?),
        None => None,
    };

    // SAFETY: the client is initialized on this thread.
    unsafe { client.Start() }.map_err(|error| format!("IAudioClient::Start failed: {error}"))?;

    if let Some(sender) = job.ready.take() {
        let _ = sender.send(Ok(CaptureInfo {
            stream_latency_ms: stream_latency as f32 / 10_000.0,
            buffer_frames,
        }));
    }

    let mut decoded = Vec::new();
    let mut loop_error = None;
    loop {
        if stop.load(Ordering::Acquire) {
            break;
        }
        // SAFETY: the event handle is live on this thread.
        let waited = unsafe { WaitForSingleObject(event.0, CAPTURE_WAIT_MS) };
        if waited == WAIT_TIMEOUT {
            stats.wait_timeouts.fetch_add(1, Ordering::Relaxed);
            continue;
        }
        if waited != WAIT_OBJECT_0 {
            loop_error = Some(format!("WaitForSingleObject returned {}", waited.0));
            break;
        }

        loop {
            if stop.load(Ordering::Acquire) {
                break;
            }
            // SAFETY: the capture client is live on this thread.
            let next = match unsafe { capture.GetNextPacketSize() } {
                Ok(frames) => frames,
                Err(error) => {
                    loop_error = Some(format!("GetNextPacketSize failed: {error}"));
                    break;
                }
            };
            if next == 0 {
                break;
            }

            let mut data: *mut u8 = ptr::null_mut();
            let mut frames = 0u32;
            let mut flags = 0u32;
            // SAFETY: out pointers are valid; timestamp outputs are not needed.
            let got = unsafe { capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None) };
            if let Err(error) = got {
                loop_error = Some(format!("IAudioCaptureClient::GetBuffer failed: {error}"));
                break;
            }
            if frames == 0 {
                // SAFETY: release zero frames is harmless and keeps state sane.
                let _ = unsafe { capture.ReleaseBuffer(0) };
                continue;
            }

            stats.packets.fetch_add(1, Ordering::Relaxed);
            let flag_bits = flags;
            let silent = flag_bits & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0;
            if silent {
                stats.silent_packets.fetch_add(1, Ordering::Relaxed);
            }
            if flag_bits & (AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32) != 0 {
                stats.discontinuities.fetch_add(1, Ordering::Relaxed);
            }

            let frame_count = frames as usize;
            let sample_count = frame_count * usize::from(INTERNAL_CHANNELS);
            if data.is_null() && !silent {
                loop_error =
                    Some("GetBuffer returned null data for a non-silent packet".to_owned());
                let _ = unsafe { capture.ReleaseBuffer(frames) };
                break;
            }

            if silent {
                if let Some(writer) = wav.as_mut() {
                    let bytes = sample_count * 2;
                    if let Err(error) = writer.write_silence(bytes) {
                        loop_error = Some(error);
                        let _ = unsafe { capture.ReleaseBuffer(frames) };
                        break;
                    }
                }
                decoded.clear();
                decoded.resize(sample_count, 0.0);
            } else {
                // SAFETY: the capture client owns `frames * block_align` bytes
                // (16-bit stereo = 4 bytes) until ReleaseBuffer.
                let bytes = unsafe { std::slice::from_raw_parts(data, frame_count * 4) };
                if let Some(writer) = wav.as_mut()
                    && let Err(error) = writer.write_samples(bytes)
                {
                    loop_error = Some(error);
                    let _ = unsafe { capture.ReleaseBuffer(frames) };
                    break;
                }
                decoded.clear();
                decoded.resize(sample_count, 0.0);
                decode_interleaved(bytes, PcmFormat::I16, &mut decoded);
            }

            // SAFETY: the packet is consumed and released once.
            if let Err(error) = unsafe { capture.ReleaseBuffer(frames) } {
                loop_error = Some(format!(
                    "IAudioCaptureClient::ReleaseBuffer failed: {error}"
                ));
                break;
            }

            stats
                .frames_captured
                .fetch_add(frames as u64, Ordering::Relaxed);
            for tap in taps {
                let dropped = tap.push(&decoded);
                if dropped > 0 {
                    stats
                        .queue_dropped_frames
                        .fetch_add(dropped, Ordering::Relaxed);
                }
            }
        }
        if loop_error.is_some() {
            break;
        }
    }

    // SAFETY: the client is live on this thread; ignoring stop errors on a
    // loop that is already ending is intended.
    let _ = unsafe { client.Stop() };
    drop(capture);
    drop(client);
    if let Some(writer) = wav {
        writer.finish()?;
    }
    drop(com);
    if let Some(message) = loop_error {
        return Err(message);
    }
    Ok(())
}

#[cfg(windows)]
struct CaptureCom;

#[cfg(windows)]
impl CaptureCom {
    fn init() -> Result<Self, String> {
        // SAFETY: the capture thread has not used COM before.
        let result = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        result
            .ok()
            .map(|()| Self)
            .map_err(|error| format!("capture CoInitializeEx failed: {error}"))
    }
}

#[cfg(windows)]
impl Drop for CaptureCom {
    fn drop(&mut self) {
        // SAFETY: balances the successful `CoInitializeEx` in `init`.
        unsafe { CoUninitialize() };
    }
}

#[cfg(windows)]
struct CaptureEvent(HANDLE);

#[cfg(windows)]
impl Drop for CaptureEvent {
    fn drop(&mut self) {
        // SAFETY: the handle was created by `CreateEventW` and is closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

#[cfg(windows)]
fn activate_process_loopback(pid: u32) -> Result<IAudioClient, String> {
    let mut params = AUDIOCLIENT_ACTIVATION_PARAMS {
        ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
            ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                TargetProcessId: pid,
                // Process loopback only captures the target process tree in
                // this mode; the EXCLUDE mode means "every process except".
                ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
            },
        },
    };

    let mut variant = PROPVARIANT::default();
    // SAFETY: `variant` is zero-initialized; the inner PROPVARIANT layout is
    // written through pointers because the outer type is a union.
    unsafe {
        let inner = ptr::addr_of_mut!(variant.Anonymous).cast::<PROPVARIANT_0_0>();
        (*inner).vt = VT_BLOB;
        (*inner).Anonymous.blob = BLOB {
            cbSize: u32::try_from(std::mem::size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>())
                .map_err(|_| "activation params are too large".to_owned())?,
            pBlobData: ptr::addr_of_mut!(params).cast::<u8>(),
        };
    }

    let state = Arc::new(ActivationState::default());
    let handler: IActivateAudioInterfaceCompletionHandler = ActivationHandler {
        state: Arc::clone(&state),
    }
    .into();

    // SAFETY: `variant`, `params`, and `handler` outlive the activation call;
    // the blob pointer inside `variant` points at `params` until it completes.
    let operation = unsafe {
        ActivateAudioInterfaceAsync(
            VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
            &IAudioClient::IID,
            Some(&variant),
            &handler,
        )
    }
    .map_err(|error| format!("ActivateAudioInterfaceAsync failed: {error}"))?;

    let raw = wait_for_activation(&state)?;
    drop(operation);
    drop(handler);

    if raw == 0 {
        return Err("activation returned a null IAudioClient".to_owned());
    }
    // SAFETY: the raw pointer came from `IAudioClient::into_raw` in the MTA
    // callback and ownership is reclaimed exactly once here on the MTA capture
    // thread.
    Ok(unsafe { IAudioClient::from_raw(raw as *mut c_void) })
}

#[cfg(windows)]
fn wait_for_activation(state: &ActivationState) -> Result<usize, String> {
    let mut guard = state
        .outcome
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(outcome) = guard.take() {
            return outcome;
        }
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return Err("timed out waiting for process-loopback activation".to_owned());
        };
        let (next, timeout) = state
            .ready
            .wait_timeout(guard, remaining)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard = next;
        if timeout.timed_out() && guard.is_none() {
            return Err("timed out waiting for process-loopback activation".to_owned());
        }
    }
}

#[cfg(windows)]
struct WavWriter {
    file: File,
    data_bytes: u32,
}

#[cfg(windows)]
impl WavWriter {
    fn create(path: &std::path::Path) -> Result<Self, String> {
        let mut file = File::create(path)
            .map_err(|error| format!("cannot create {}: {error}", path.display()))?;
        let mut header = Vec::with_capacity(44);
        header.extend_from_slice(b"RIFF");
        header.extend_from_slice(&0u32.to_le_bytes());
        header.extend_from_slice(b"WAVE");
        header.extend_from_slice(b"fmt ");
        header.extend_from_slice(&16u32.to_le_bytes());
        header.extend_from_slice(&1u16.to_le_bytes()); // PCM
        header.extend_from_slice(&INTERNAL_CHANNELS.to_le_bytes());
        header.extend_from_slice(&INTERNAL_SAMPLE_RATE.to_le_bytes());
        header.extend_from_slice(
            &(INTERNAL_SAMPLE_RATE * u32::from(INTERNAL_CHANNELS) * 2).to_le_bytes(),
        );
        header.extend_from_slice(&(INTERNAL_CHANNELS * 2).to_le_bytes());
        header.extend_from_slice(&16u16.to_le_bytes());
        header.extend_from_slice(b"data");
        header.extend_from_slice(&0u32.to_le_bytes());
        file.write_all(&header)
            .map_err(|error| format!("cannot write WAV header: {error}"))?;
        Ok(Self {
            file,
            data_bytes: 0,
        })
    }

    fn write_samples(&mut self, bytes: &[u8]) -> Result<(), String> {
        let len = u32::try_from(bytes.len()).map_err(|_| "packet is too large".to_owned())?;
        self.data_bytes = self
            .data_bytes
            .checked_add(len)
            .ok_or("WAV file exceeds 4 GiB")?;
        self.file
            .write_all(bytes)
            .map_err(|error| format!("cannot write WAV data: {error}"))
    }

    fn write_silence(&mut self, bytes: usize) -> Result<(), String> {
        let len = u32::try_from(bytes).map_err(|_| "packet is too large".to_owned())?;
        self.data_bytes = self
            .data_bytes
            .checked_add(len)
            .ok_or("WAV file exceeds 4 GiB")?;
        let zeros = [0u8; 512];
        let mut remaining = bytes;
        while remaining > 0 {
            let chunk = remaining.min(zeros.len());
            self.file
                .write_all(&zeros[..chunk])
                .map_err(|error| format!("cannot write WAV silence: {error}"))?;
            remaining -= chunk;
        }
        Ok(())
    }

    fn finish(mut self) -> Result<(), String> {
        let riff_size = self
            .data_bytes
            .checked_add(36)
            .ok_or("WAV file exceeds 4 GiB")?;
        self.file
            .seek(SeekFrom::Start(4))
            .and_then(|_| self.file.write_all(&riff_size.to_le_bytes()))
            .and_then(|_| self.file.seek(SeekFrom::Start(40)))
            .and_then(|_| self.file.write_all(&self.data_bytes.to_le_bytes()))
            .and_then(|_| self.file.flush())
            .map_err(|error| format!("cannot finalize WAV file: {error}"))
    }
}

// ---------------------------------------------------------------------------
// Fan-out
// ---------------------------------------------------------------------------

/// Bounded, preallocated single-producer/single-consumer ring of stereo
/// frames. The capture thread is the only producer and each output render
/// thread is the only consumer, so no locks are needed on the audio path.
#[cfg(windows)]
struct SpscRing {
    /// Interleaved stereo samples stored as `f32` bit patterns.
    samples: Vec<AtomicU32>,
    /// Frames consumed by the render thread (monotonic, wrapping-free in
    /// practice because the spike is bounded to an hour).
    head: AtomicUsize,
    /// Frames published by the capture thread.
    tail: AtomicUsize,
}

#[cfg(windows)]
impl SpscRing {
    fn new() -> Self {
        let mut samples = Vec::with_capacity(TAP_CAPACITY_FRAMES * 2);
        for _ in 0..(TAP_CAPACITY_FRAMES * 2) {
            samples.push(AtomicU32::new(0));
        }
        Self {
            samples,
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
        }
    }

    /// Pushes interleaved stereo frames. Drops the newest frames when the
    /// ring is full and returns how many frames were dropped.
    fn push(&self, frames: &[f32]) -> u64 {
        let frame_count = frames.len() / 2;
        let head = self.head.load(Ordering::Acquire);
        let mut tail = self.tail.load(Ordering::Relaxed);
        let occupied = tail.wrapping_sub(head);
        let free = TAP_CAPACITY_FRAMES.saturating_sub(occupied);
        let accepted = frame_count.min(free);
        for index in 0..accepted {
            let slot = (tail.wrapping_add(index) & (TAP_CAPACITY_FRAMES - 1)) * 2;
            self.samples[slot].store(frames[index * 2].to_bits(), Ordering::Relaxed);
            self.samples[slot + 1].store(frames[index * 2 + 1].to_bits(), Ordering::Relaxed);
        }
        if accepted > 0 {
            tail = tail.wrapping_add(accepted);
            self.tail.store(tail, Ordering::Release);
        }
        (frame_count - accepted) as u64
    }

    /// Pops up to `output.len() / 2` frames, applying `gain`, and returns the
    /// number of frames written.
    fn fill(&self, output: &mut [f32], gain: f32) -> usize {
        let frame_capacity = output.len() / 2;
        let mut head = self.head.load(Ordering::Relaxed);
        let tail = self.tail.load(Ordering::Acquire);
        let available = tail.wrapping_sub(head).min(frame_capacity);
        for index in 0..available {
            let slot = (head.wrapping_add(index) & (TAP_CAPACITY_FRAMES - 1)) * 2;
            let left = f32::from_bits(self.samples[slot].load(Ordering::Relaxed));
            let right = f32::from_bits(self.samples[slot + 1].load(Ordering::Relaxed));
            output[index * 2] = left * gain;
            output[index * 2 + 1] = right * gain;
        }
        if available > 0 {
            head = head.wrapping_add(available);
            self.head.store(head, Ordering::Release);
        }
        available
    }
}

#[cfg(windows)]
struct TapSource {
    ring: Arc<SpscRing>,
    gain: f32,
}

#[cfg(windows)]
impl FrameSource for TapSource {
    fn fill(&mut self, output: &mut [f32]) -> usize {
        self.ring.fill(output, self.gain)
    }
}

#[cfg(windows)]
struct OutputHandle {
    endpoint: String,
    gain: f32,
    stream: RenderStream,
}

#[cfg(windows)]
fn run_spike(args: &SpikeArgs, endpoints: &[Endpoint]) -> Result<(), String> {
    let processes = list_processes()?;
    let pid = match &args.target {
        Some(target) => resolve_target(target, &processes)?,
        None => {
            return Err(
                "a target is required (--pid or --name); use --list for endpoints".to_owned(),
            );
        }
    };
    let tree = process_tree(pid, &processes);
    let selected = select_outputs(args, endpoints)?;
    if selected.is_empty() {
        return Err("no active render endpoints to render to".to_owned());
    }

    println!(
        "target pid {pid} (process tree of {} process(es)); {} output(s), {:.0}s capture",
        tree.len(),
        selected.len(),
        args.seconds
    );
    if let Some(wav) = &args.wav {
        println!("recording target audio to {}", wav.display());
    }

    let stats = Arc::new(CaptureStats::default());
    let stop = Arc::new(AtomicBool::new(false));
    let error_slot: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let taps: Vec<Arc<SpscRing>> = selected.iter().map(|_| Arc::new(SpscRing::new())).collect();

    let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<CaptureInfo, String>>(1);
    let capture_handle: JoinHandle<()> = {
        let job = CaptureJob {
            pid,
            taps: taps.clone(),
            stats: Arc::clone(&stats),
            stop: Arc::clone(&stop),
            error_slot: Arc::clone(&error_slot),
            wav_path: args.wav.clone(),
            ready: Some(ready_tx),
        };
        thread::Builder::new()
            .name("wsm-spike-capture".to_owned())
            .spawn(move || capture_thread(job))
            .map_err(|error| format!("cannot spawn capture thread: {error}"))?
    };

    let info = match ready_rx.recv() {
        Ok(Ok(info)) => info,
        Ok(Err(message)) => {
            let _ = capture_handle.join();
            return Err(message);
        }
        Err(_) => {
            let _ = capture_handle.join();
            return Err("capture thread exited before reporting readiness".to_owned());
        }
    };
    println!(
        "capture client ready (stream latency {:.2} ms, buffer {} frames)",
        info.stream_latency_ms, info.buffer_frames
    );

    if args.smoke {
        stop.store(true, Ordering::Release);
        let _ = capture_handle.join();
        print_capture_summary(&stats, Duration::ZERO);
        return Ok(());
    }

    let mut muted_sessions = 0;
    if args.mute_original {
        match set_processes_muted(&tree, true) {
            Ok(count) => {
                muted_sessions = count;
                println!("muted {count} original session(s); capture must continue");
            }
            Err(message) => eprintln!("could not mute original sessions: {message}"),
        }
    }

    let mut outputs: Vec<OutputHandle> = Vec::new();
    let start_result = (|| -> Result<(), String> {
        for (i, (endpoint, gain)) in selected.iter().enumerate() {
            let source = TapSource {
                ring: Arc::clone(&taps[i]),
                gain: *gain,
            };
            let stream = RenderStream::start(
                RenderOptions {
                    device: endpoint.device_id,
                    buffer_ms: 20,
                },
                source,
            )
            .map_err(|error| format!("cannot render to {}: {error}", endpoint.name))?;
            outputs.push(OutputHandle {
                endpoint: endpoint.name.clone(),
                gain: *gain,
                stream,
            });
        }
        Ok(())
    })();
    if let Err(message) = start_result {
        restore_muted(&tree, muted_sessions);
        stop.store(true, Ordering::Release);
        let _ = capture_handle.join();
        return Err(message);
    }

    let started = Instant::now();
    let duration = Duration::from_secs(args.seconds);
    let mut runtime_failure = None;
    while started.elapsed() < duration {
        if let Some(message) = error_slot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
        {
            runtime_failure = Some(format!("capture failed: {message}"));
            break;
        }
        for output in &outputs {
            if let Some(error) = output.stream.take_error() {
                runtime_failure = Some(format!("render to {} failed: {error}", output.endpoint));
                break;
            }
            if !output.stream.is_running() {
                runtime_failure = Some(format!(
                    "render to {} stopped unexpectedly",
                    output.endpoint
                ));
                break;
            }
        }
        if runtime_failure.is_some() {
            break;
        }
        thread::sleep(Duration::from_millis(25));
    }
    let elapsed = started.elapsed();

    for output in &mut outputs {
        if let Err(error) = output.stream.stop() {
            eprintln!("stopping render to {}: {error}", output.endpoint);
        }
    }
    restore_muted(&tree, muted_sessions);
    stop.store(true, Ordering::Release);
    let capture_result = capture_handle.join();

    let capture_frames = stats.frames_captured.load(Ordering::Relaxed);
    print_capture_summary(&stats, elapsed);

    let wall_frames = elapsed.as_secs_f64() * f64::from(INTERNAL_SAMPLE_RATE);
    for output in &outputs {
        let output_stats = output.stream.stats();
        let rendered = output_stats.frames_rendered as f64;
        let ppm = if wall_frames > 0.0 {
            (rendered - wall_frames) / wall_frames * 1_000_000.0
        } else {
            0.0
        };
        println!(
            "output '{}' gain {:.2}: rendered {} frames, underruns {}, silent frames {}, rate vs wall clock {:+.1} ppm",
            output.endpoint,
            output.gain,
            output_stats.frames_rendered,
            output_stats.underruns,
            output_stats.silent_frames,
            ppm
        );
    }
    if capture_frames == 0 {
        println!(
            "no captured frames: play audio in the target process during the run to verify isolation"
        );
    }
    println!(
        "decision inputs: check the WAV/outputs contain only the target app, the original stayed silent while capture continued, and underrun counts stay low"
    );

    if capture_result.is_err() {
        return Err("capture thread panicked".to_owned());
    }
    if let Some(message) = runtime_failure {
        return Err(message);
    }
    Ok(())
}

#[cfg(windows)]
fn restore_muted(tree: &HashSet<u32>, muted: usize) {
    if muted == 0 {
        return;
    }
    match set_processes_muted(tree, false) {
        Ok(count) => println!("restored {count} original session(s)"),
        Err(message) => eprintln!("could not restore original session mute state: {message}"),
    }
}

#[cfg(windows)]
fn print_capture_summary(stats: &CaptureStats, elapsed: Duration) {
    let frames = stats.frames_captured.load(Ordering::Relaxed);
    let seconds = frames as f64 / f64::from(INTERNAL_SAMPLE_RATE);
    let wall = elapsed.as_secs_f64();
    let ppm = if wall > 0.0 {
        (seconds - wall) / wall * 1_000_000.0
    } else {
        0.0
    };
    println!(
        "capture: {} frames ({:.2}s), {} packets, {} silent, {} discontinuities, {} dropped frames, {} idle waits, {:.1} ppm vs wall clock",
        frames,
        seconds,
        stats.packets.load(Ordering::Relaxed),
        stats.silent_packets.load(Ordering::Relaxed),
        stats.discontinuities.load(Ordering::Relaxed),
        stats.queue_dropped_frames.load(Ordering::Relaxed),
        stats.wait_timeouts.load(Ordering::Relaxed),
        ppm
    );
}

#[cfg(windows)]
fn select_outputs(
    args: &SpikeArgs,
    endpoints: &[Endpoint],
) -> Result<Vec<(Endpoint, f32)>, String> {
    let chosen: Vec<(Endpoint, f32)> = if args.outputs.is_empty() {
        endpoints
            .iter()
            .take(2)
            .map(|endpoint| (endpoint.clone(), 1.0_f32))
            .collect()
    } else {
        let mut chosen = Vec::new();
        for (index, gain) in &args.outputs {
            let endpoint = endpoints
                .iter()
                .find(|endpoint| endpoint.index == *index)
                .ok_or_else(|| format!("output index {index} is not in --list"))?;
            chosen.push(((*endpoint).clone(), *gain));
        }
        chosen
    };
    Ok(chosen)
}
