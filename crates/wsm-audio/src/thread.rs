//! Deadline-driven real-time audio thread model.
//!
//! [`AudioThread`] owns one [`AudioProcessor`] on a dedicated thread. Each
//! cycle waits until its deadline, drains the bounded command channel, renders
//! one preallocated buffer, and offers a state snapshot through the bounded
//! event channel. Nothing after startup allocates, locks, blocks on another
//! thread, or logs on the audio path.
//!
//! The thread owns its preallocated mix buffer and the processor owns its
//! source readers and output sinks. Commands are [`EngineCommand`] values sent
//! from the control thread; snapshots and fault notifications flow back as
//! [`EngineEvent`] values. If the event queue is full, events are dropped and
//! counted instead of blocking the audio thread.
//!
//! On Windows the thread attempts MMCSS "Pro Audio" registration before it
//! starts rendering and logs the outcome once. It uses a high-resolution
//! waitable timer for deadline waits, falling back to a sleep if the timer is
//! unavailable. A late or overrun cycle emits silence, increments the late
//! deadline counter, and resets the next deadline so the following cycle
//! recovers. Deadline misses are reported through
//! [`EngineEvent::LateDeadline`] so the control thread can log them without
//! touching the audio path.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::engine::{EngineCommand, EngineEvent};
use crate::error::AudioError;
use crate::format::{INTERNAL_CHANNELS, INTERNAL_SAMPLE_RATE, frames_for_ms, samples_for_frames};
use crate::ring::{ChannelReceiver, ChannelSender, bounded_channel};

/// Longest slice the deadline waiter sleeps before rechecking shutdown.
const WAIT_SLICE: Duration = Duration::from_millis(10);

/// Requests for running the audio thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioThreadOptions {
    /// Cycle duration in milliseconds (`5..=500`).
    pub buffer_ms: u32,
    /// Capacity of the control-to-audio command channel.
    pub command_capacity: usize,
    /// Capacity of the audio-to-control event channel.
    pub event_capacity: usize,
}

impl Default for AudioThreadOptions {
    fn default() -> Self {
        Self {
            buffer_ms: 20,
            command_capacity: 64,
            event_capacity: 64,
        }
    }
}

impl AudioThreadOptions {
    /// Validates buffer and channel bounds before any thread is spawned.
    pub fn validate(&self) -> Result<(), AudioError> {
        if !(5..=500).contains(&self.buffer_ms) {
            return Err(AudioError::InvalidConfig(
                "buffer_ms must be between 5 and 500",
            ));
        }
        if self.command_capacity == 0 {
            return Err(AudioError::InvalidConfig(
                "command_capacity must be positive",
            ));
        }
        if self.event_capacity == 0 {
            return Err(AudioError::InvalidConfig("event_capacity must be positive"));
        }
        Ok(())
    }

    /// Frames in one cycle at the internal 48 kHz sample rate.
    #[must_use]
    pub fn frames(&self) -> usize {
        frames_for_ms(INTERNAL_SAMPLE_RATE, self.buffer_ms)
    }
}

/// A cycle processor that runs on the [`AudioThread`].
///
/// Implementations own their preallocated buffers, source readers, and output
/// sinks. Every method runs on the audio thread and must not allocate, lock,
/// block, log, or panic. `render` fills an interleaved stereo `f32` buffer and
/// returns the number of whole frames written; unfilled frames are replaced
/// with silence and counted as an underrun. `deliver` receives the complete
/// cycle, including any silence padding or a missed-deadline silence cycle.
pub trait AudioProcessor: Send + 'static {
    /// Renders one cycle into `output`; returns the whole frames written.
    fn render(&mut self, output: &mut [f32]) -> usize;

    /// Receives the finished cycle. Defaults to discarding it.
    fn deliver(&mut self, _frames: &[f32]) {}

    /// Handles a control command on the audio thread. `EngineCommand::Shutdown`
    /// is consumed by the thread itself and never forwarded. Defaults to
    /// ignoring the command.
    fn handle_command(&mut self, _command: EngineCommand) {}

    /// Cumulative ring overruns observed by the processor. Defaults to zero.
    fn overruns(&self) -> u64 {
        0
    }
}

/// Snapshot of the audio thread counters.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AudioThreadStats {
    /// Render or silence cycles completed since start.
    pub cycles: u64,
    /// Frames delivered to the processor's sink, including silence padding.
    pub frames_rendered: u64,
    /// Cycles where the processor supplied fewer frames than requested.
    pub underrun_cycles: u64,
    /// Frames replaced with silence because of underruns.
    pub underrun_frames: u64,
    /// Cycles skipped with a silence buffer after missing the deadline.
    pub late_deadlines: u64,
    /// Control commands handled since start (excluding shutdown).
    pub commands_processed: u64,
    /// Source ring overruns most recently reported by the processor.
    pub overruns: u64,
    /// Events dropped because the event queue was full.
    pub events_dropped: u64,
}

/// Lock-free counters published by the audio thread for the control side.
#[derive(Debug, Default)]
struct AudioThreadMetrics {
    cycles: AtomicU64,
    frames_rendered: AtomicU64,
    underrun_cycles: AtomicU64,
    underrun_frames: AtomicU64,
    late_deadlines: AtomicU64,
    commands_processed: AtomicU64,
    overruns: AtomicU64,
    events_dropped: AtomicU64,
}

impl AudioThreadMetrics {
    fn publish(&self, stats: AudioThreadStats) {
        self.cycles.store(stats.cycles, Ordering::Relaxed);
        self.frames_rendered
            .store(stats.frames_rendered, Ordering::Relaxed);
        self.underrun_cycles
            .store(stats.underrun_cycles, Ordering::Relaxed);
        self.underrun_frames
            .store(stats.underrun_frames, Ordering::Relaxed);
        self.late_deadlines
            .store(stats.late_deadlines, Ordering::Relaxed);
        self.commands_processed
            .store(stats.commands_processed, Ordering::Relaxed);
        self.overruns.store(stats.overruns, Ordering::Relaxed);
        self.events_dropped
            .store(stats.events_dropped, Ordering::Relaxed);
    }

    fn snapshot(&self) -> AudioThreadStats {
        AudioThreadStats {
            cycles: self.cycles.load(Ordering::Relaxed),
            frames_rendered: self.frames_rendered.load(Ordering::Relaxed),
            underrun_cycles: self.underrun_cycles.load(Ordering::Relaxed),
            underrun_frames: self.underrun_frames.load(Ordering::Relaxed),
            late_deadlines: self.late_deadlines.load(Ordering::Relaxed),
            commands_processed: self.commands_processed.load(Ordering::Relaxed),
            overruns: self.overruns.load(Ordering::Relaxed),
            events_dropped: self.events_dropped.load(Ordering::Relaxed),
        }
    }
}

/// Handle to a running deadline-driven audio thread.
///
/// Dropping the handle stops the thread and joins it.
pub struct AudioThread {
    shutdown: Arc<AtomicBool>,
    metrics: Arc<AudioThreadMetrics>,
    commands: ChannelSender<EngineCommand>,
    events: ChannelReceiver<EngineEvent>,
    thread: Option<JoinHandle<()>>,
}

impl AudioThread {
    /// Starts `processor` on a dedicated audio thread.
    ///
    /// Returns once the thread is initialized (preallocated, MMCSS attempted)
    /// and the first deadline is scheduled, or with the startup error.
    pub fn start(
        processor: impl AudioProcessor + 'static,
        options: AudioThreadOptions,
    ) -> Result<Self, AudioError> {
        options.validate()?;

        let shutdown = Arc::new(AtomicBool::new(false));
        let metrics = Arc::new(AudioThreadMetrics::default());
        let (commands, command_receiver) =
            bounded_channel::<EngineCommand>(options.command_capacity);
        let (event_sender, events) = bounded_channel::<EngineEvent>(options.event_capacity);
        let (init_tx, init_rx) = mpsc::sync_channel::<Result<(), AudioError>>(1);

        let thread_shutdown = Arc::clone(&shutdown);
        let thread_metrics = Arc::clone(&metrics);
        let handle = thread::Builder::new()
            .name("wsm-audio".to_owned())
            .spawn(move || {
                run(
                    Box::new(processor),
                    options,
                    command_receiver,
                    event_sender,
                    thread_metrics,
                    thread_shutdown,
                    init_tx,
                );
            })
            .map_err(|error| {
                AudioError::ThreadFailure(format!("failed to spawn audio thread: {error}"))
            })?;

        match init_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                shutdown,
                metrics,
                commands,
                events,
                thread: Some(handle),
            }),
            Ok(Err(error)) => {
                let _ = handle.join();
                Err(error)
            }
            Err(_) => {
                let _ = handle.join();
                Err(AudioError::ThreadFailure(
                    "audio thread exited during initialization".to_owned(),
                ))
            }
        }
    }

    /// Tries to enqueue a control command without blocking.
    ///
    /// Returns `false` when the command channel is full.
    pub fn try_send(&mut self, command: EngineCommand) -> bool {
        self.commands.try_send(command)
    }

    /// Dequeues the oldest event without blocking.
    #[must_use]
    pub fn try_recv_event(&mut self) -> Option<EngineEvent> {
        self.events.try_recv()
    }

    /// Reads the latest audio thread counters.
    #[must_use]
    pub fn stats(&self) -> AudioThreadStats {
        self.metrics.snapshot()
    }

    /// True while the audio thread is alive.
    #[must_use]
    pub fn is_running(&self) -> bool {
        self.thread
            .as_ref()
            .is_some_and(|thread| !thread.is_finished())
    }

    /// Stops the thread and waits for it to exit.
    ///
    /// Calling `stop` more than once is a no-op after the first call succeeds.
    pub fn stop(&mut self) -> Result<(), AudioError> {
        self.shutdown.store(true, Ordering::Release);
        let Some(thread) = self.thread.take() else {
            return Ok(());
        };
        thread
            .join()
            .map_err(|_| AudioError::ThreadFailure("audio thread panicked".to_owned()))
    }
}

impl Drop for AudioThread {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

/// One preallocated cycle buffer owned by the audio thread.
struct CycleBuffer {
    samples: Vec<f32>,
    frames: usize,
}

struct RenderOutcome {
    underrun_frames: usize,
}

impl CycleBuffer {
    fn new(frames: usize) -> Self {
        Self {
            samples: vec![0.0; samples_for_frames(frames, INTERNAL_CHANNELS)],
            frames,
        }
    }

    fn frames(&self) -> usize {
        self.frames
    }

    fn samples(&self) -> &[f32] {
        &self.samples
    }

    fn silence(&mut self) {
        self.samples.fill(0.0);
    }

    fn render(&mut self, processor: &mut dyn AudioProcessor) -> RenderOutcome {
        self.samples.fill(0.0);
        let written = processor.render(&mut self.samples).min(self.frames);
        let written_samples = samples_for_frames(written, INTERNAL_CHANNELS);
        if written_samples < self.samples.len() {
            self.samples[written_samples..].fill(0.0);
        }
        RenderOutcome {
            underrun_frames: self.frames - written,
        }
    }
}

/// Audio-thread state for one cycle, shared by the live thread and synthetic
/// tests so the counters exercised by tests are the production counters.
struct AudioLoopState {
    buffer: CycleBuffer,
    stats: AudioThreadStats,
}

impl AudioLoopState {
    fn new(frames: usize) -> Self {
        Self {
            buffer: CycleBuffer::new(frames),
            stats: AudioThreadStats::default(),
        }
    }

    fn snapshot(&self) -> AudioThreadStats {
        self.stats
    }

    fn record_command(&mut self) {
        self.stats.commands_processed = self.stats.commands_processed.saturating_add(1);
    }

    fn record_dropped_event(&mut self) {
        self.stats.events_dropped = self.stats.events_dropped.saturating_add(1);
    }

    fn render_cycle(&mut self, processor: &mut dyn AudioProcessor) -> AudioThreadStats {
        let frames = self.buffer.frames() as u64;
        let outcome = self.buffer.render(processor);
        processor.deliver(self.buffer.samples());
        self.stats.cycles = self.stats.cycles.saturating_add(1);
        self.stats.frames_rendered = self.stats.frames_rendered.saturating_add(frames);
        if outcome.underrun_frames > 0 {
            self.stats.underrun_cycles = self.stats.underrun_cycles.saturating_add(1);
            self.stats.underrun_frames = self
                .stats
                .underrun_frames
                .saturating_add(outcome.underrun_frames as u64);
        }
        self.stats.overruns = processor.overruns();
        self.stats
    }

    fn silence_cycle(&mut self, processor: &mut dyn AudioProcessor) -> AudioThreadStats {
        let frames = self.buffer.frames() as u64;
        self.buffer.silence();
        processor.deliver(self.buffer.samples());
        self.stats.cycles = self.stats.cycles.saturating_add(1);
        self.stats.frames_rendered = self.stats.frames_rendered.saturating_add(frames);
        self.stats.late_deadlines = self.stats.late_deadlines.saturating_add(1);
        self.stats.overruns = processor.overruns();
        self.stats
    }
}

fn period_for_frames(frames: usize) -> Duration {
    let nanos = (frames as u64).saturating_mul(1_000_000_000) / u64::from(INTERNAL_SAMPLE_RATE);
    Duration::from_nanos(nanos.max(1))
}

fn deadline_missed(lateness: Duration, period: Duration) -> bool {
    lateness >= period / 2
}

fn lateness_us(duration: Duration) -> u64 {
    u64::try_from(duration.as_micros()).unwrap_or(u64::MAX)
}

fn run(
    mut processor: Box<dyn AudioProcessor>,
    options: AudioThreadOptions,
    mut commands: ChannelReceiver<EngineCommand>,
    mut events: ChannelSender<EngineEvent>,
    metrics: Arc<AudioThreadMetrics>,
    shutdown: Arc<AtomicBool>,
    init_tx: SyncSender<Result<(), AudioError>>,
) {
    let _mmcss = acquire_mmcss();
    let mmcss_active = _mmcss.is_some();
    let frames = options.frames();
    let mut state = AudioLoopState::new(frames);
    let period = period_for_frames(frames);
    let timer = WaitableTimer::new();

    if !events.try_send(EngineEvent::Started {
        mmcss: mmcss_active,
    }) {
        state.record_dropped_event();
    }
    if init_tx.send(Ok(())).is_err() {
        return;
    }

    let mut next_deadline = Instant::now() + period;
    let mut cycle_index = 0_u64;

    loop {
        while !shutdown.load(Ordering::Acquire) && Instant::now() < next_deadline {
            let remaining = next_deadline.saturating_duration_since(Instant::now());
            wait_slice(timer.as_ref(), remaining.min(WAIT_SLICE));
        }
        if shutdown.load(Ordering::Acquire) {
            break;
        }

        let mut requested_shutdown = false;
        while let Some(command) = commands.try_recv() {
            match command {
                EngineCommand::Shutdown => {
                    requested_shutdown = true;
                    break;
                }
                other => {
                    processor.handle_command(other);
                    state.record_command();
                }
            }
        }
        if requested_shutdown {
            shutdown.store(true, Ordering::Release);
            break;
        }

        let now = Instant::now();
        let lateness = now.saturating_duration_since(next_deadline);
        let snapshot = if deadline_missed(lateness, period) {
            let snapshot = state.silence_cycle(processor.as_mut());
            metrics.publish(snapshot);
            if !events.try_send(EngineEvent::LateDeadline {
                cycle: cycle_index,
                lateness_us: lateness_us(lateness),
            }) {
                state.record_dropped_event();
            }
            next_deadline = now + period;
            snapshot
        } else {
            let snapshot = state.render_cycle(processor.as_mut());
            metrics.publish(snapshot);
            next_deadline += period;
            snapshot
        };

        if !events.try_send(EngineEvent::Snapshot(snapshot)) {
            state.record_dropped_event();
            metrics.publish(state.snapshot());
        }
        cycle_index = cycle_index.wrapping_add(1);
    }

    let _ = events.try_send(EngineEvent::Stopped);
}

/// Attempts MMCSS "Pro Audio" registration for the current thread and logs
/// the outcome once at thread startup.
fn acquire_mmcss() -> Option<MmcssRegistration> {
    match MmcssRegistration::register() {
        Ok(registration) => {
            tracing::info!(task = "Pro Audio", "audio thread registered with MMCSS");
            Some(registration)
        }
        Err(error) => {
            tracing::warn!(
                %error,
                task = "Pro Audio",
                "MMCSS registration failed; continuing without real-time priority"
            );
            None
        }
    }
}

#[cfg(windows)]
struct MmcssRegistration {
    handle: windows::Win32::Foundation::HANDLE,
}

#[cfg(windows)]
impl MmcssRegistration {
    fn register() -> windows::core::Result<Self> {
        use windows::Win32::System::Threading::AvSetMmThreadCharacteristicsW;
        use windows::core::PCWSTR;

        const TASK_NAME: &[u16] = &[
            'P' as u16, 'r' as u16, 'o' as u16, ' ' as u16, 'A' as u16, 'u' as u16, 'd' as u16,
            'i' as u16, 'o' as u16, 0,
        ];
        let mut task_index = 0_u32;
        // SAFETY: `TASK_NAME` is a NUL-terminated UTF-16 string that outlives
        // the call and `task_index` is a valid out pointer.
        let handle = unsafe {
            AvSetMmThreadCharacteristicsW(PCWSTR::from_raw(TASK_NAME.as_ptr()), &mut task_index)
        }?;
        Ok(Self { handle })
    }
}

#[cfg(windows)]
impl Drop for MmcssRegistration {
    fn drop(&mut self) {
        // SAFETY: the handle was returned by `AvSetMmThreadCharacteristicsW`
        // on this thread and is reverted once.
        let _ = unsafe {
            windows::Win32::System::Threading::AvRevertMmThreadCharacteristics(self.handle)
        };
    }
}

#[cfg(not(windows))]
struct MmcssRegistration;

#[cfg(not(windows))]
impl MmcssRegistration {
    fn register() -> Result<Self, &'static str> {
        Err("MMCSS is only available on Windows")
    }
}

#[cfg(windows)]
struct WaitableTimer {
    handle: windows::Win32::Foundation::HANDLE,
}

#[cfg(windows)]
impl WaitableTimer {
    fn new() -> Option<Self> {
        use windows::Win32::System::Threading::{
            CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateWaitableTimerExW, TIMER_ALL_ACCESS,
        };
        // SAFETY: no security attributes, an unnamed timer, and the returned
        // handle is owned by this wrapper.
        let result = unsafe {
            CreateWaitableTimerExW(
                None,
                None,
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS.0,
            )
        };
        match result {
            Ok(handle) => Some(Self { handle }),
            Err(error) => {
                tracing::warn!(
                    %error,
                    "high-resolution waitable timer unavailable; falling back to thread sleep"
                );
                None
            }
        }
    }

    fn wait(&self, duration: Duration) {
        use windows::Win32::System::Threading::{SetWaitableTimer, WaitForSingleObject};

        let ticks = i64::try_from(duration.as_nanos().div_ceil(100).max(1))
            .unwrap_or(i64::MAX)
            .max(1);
        let due = -ticks;
        // SAFETY: the timer handle is live and owned by this thread; `due` is a
        // valid relative due time for the duration of the call.
        if unsafe { SetWaitableTimer(self.handle, &due, 0, None, None, false) }.is_ok() {
            // SAFETY: the timer handle is live; the timer signals when `due`
            // elapses or the wait is interrupted.
            let _ = unsafe { WaitForSingleObject(self.handle, u32::MAX) };
        } else {
            thread::sleep(duration);
        }
    }
}

#[cfg(windows)]
impl Drop for WaitableTimer {
    fn drop(&mut self) {
        // SAFETY: the handle was created by `CreateWaitableTimerExW` and is
        // closed once.
        let _ = unsafe { windows::Win32::Foundation::CloseHandle(self.handle) };
    }
}

#[cfg(not(windows))]
struct WaitableTimer;

#[cfg(not(windows))]
impl WaitableTimer {
    fn new() -> Option<Self> {
        None
    }

    fn wait(&self, duration: Duration) {
        thread::sleep(duration);
    }
}

fn wait_slice(timer: Option<&WaitableTimer>, slice: Duration) {
    match timer {
        Some(timer) => timer.wait(slice),
        None => thread::sleep(slice),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use wsm_core::DeviceId;

    use super::{
        AudioLoopState, AudioProcessor, AudioThread, AudioThreadOptions, AudioThreadStats,
        deadline_missed, period_for_frames,
    };
    use crate::engine::{EngineCommand, EngineEvent};
    use crate::format::{
        INTERNAL_CHANNELS, INTERNAL_SAMPLE_RATE, frames_for_ms, samples_for_frames,
    };
    use crate::ring::AudioRing;

    struct RecordingProcessor {
        frames: usize,
        delivered: Arc<AtomicU64>,
        commands: Arc<AtomicUsize>,
        shutdown_seen: Arc<AtomicBool>,
    }

    impl AudioProcessor for RecordingProcessor {
        fn render(&mut self, output: &mut [f32]) -> usize {
            output.fill(0.25);
            self.frames
                .min(output.len() / usize::from(INTERNAL_CHANNELS))
        }

        fn deliver(&mut self, frames: &[f32]) {
            self.delivered
                .fetch_add(frames.len() as u64, Ordering::Relaxed);
        }

        fn handle_command(&mut self, command: EngineCommand) {
            if matches!(command, EngineCommand::Shutdown) {
                self.shutdown_seen.store(true, Ordering::Relaxed);
            } else {
                self.commands.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    #[test]
    fn options_validate_bounds_and_derive_frame_count() {
        let options = AudioThreadOptions::default();
        assert!(options.validate().is_ok());
        assert_eq!(
            options.frames(),
            frames_for_ms(INTERNAL_SAMPLE_RATE, options.buffer_ms)
        );

        assert!(
            AudioThreadOptions {
                buffer_ms: 1,
                ..options
            }
            .validate()
            .is_err()
        );
        assert!(
            AudioThreadOptions {
                command_capacity: 0,
                ..options
            }
            .validate()
            .is_err()
        );
        assert!(
            AudioThreadOptions {
                event_capacity: 0,
                ..options
            }
            .validate()
            .is_err()
        );

        // Invalid options fail before spawning a thread.
        let result = AudioThread::start(
            RecordingProcessor {
                frames: 0,
                delivered: Arc::new(AtomicU64::new(0)),
                commands: Arc::new(AtomicUsize::new(0)),
                shutdown_seen: Arc::new(AtomicBool::new(false)),
            },
            AudioThreadOptions {
                buffer_ms: 0,
                ..AudioThreadOptions::default()
            },
        );
        assert!(matches!(result, Err(crate::AudioError::InvalidConfig(_))));
    }

    #[test]
    fn deadline_miss_uses_half_period_tolerance() {
        let period = Duration::from_millis(20);
        assert!(!deadline_missed(Duration::from_millis(0), period));
        assert!(!deadline_missed(Duration::from_millis(9), period));
        assert!(deadline_missed(Duration::from_millis(10), period));
        assert!(deadline_missed(Duration::from_millis(25), period));
        assert_eq!(period_for_frames(960), Duration::from_millis(20));
    }

    #[test]
    fn loop_state_counts_underruns_and_pads_silence() {
        let delivered = Arc::new(AtomicU64::new(0));
        let commands = Arc::new(AtomicUsize::new(0));
        let shutdown_seen = Arc::new(AtomicBool::new(false));
        let mut processor = RecordingProcessor {
            frames: 2,
            delivered: Arc::clone(&delivered),
            commands,
            shutdown_seen,
        };

        // 4-frame buffer, processor supplies only 2 frames.
        let mut state = AudioLoopState::new(4);
        let snapshot = state.render_cycle(&mut processor);
        assert_eq!(
            snapshot,
            AudioThreadStats {
                cycles: 1,
                frames_rendered: 4,
                underrun_cycles: 1,
                underrun_frames: 2,
                late_deadlines: 0,
                commands_processed: 0,
                overruns: 0,
                events_dropped: 0,
            }
        );
        assert_eq!(delivered.load(Ordering::Relaxed), 8);

        // A missed deadline delivers silence and counts the miss.
        let snapshot = state.silence_cycle(&mut processor);
        assert_eq!(snapshot.cycles, 2);
        assert_eq!(snapshot.frames_rendered, 8);
        assert_eq!(snapshot.late_deadlines, 1);
        assert_eq!(delivered.load(Ordering::Relaxed), 16);
    }

    #[test]
    fn audio_thread_handles_commands_and_reports_events() {
        let delivered = Arc::new(AtomicU64::new(0));
        let commands = Arc::new(AtomicUsize::new(0));
        let shutdown_seen = Arc::new(AtomicBool::new(false));
        let processor = RecordingProcessor {
            frames: 480,
            delivered: Arc::clone(&delivered),
            commands: Arc::clone(&commands),
            shutdown_seen: Arc::clone(&shutdown_seen),
        };

        let mut audio = AudioThread::start(
            processor,
            AudioThreadOptions {
                buffer_ms: 10,
                command_capacity: 8,
                event_capacity: 64,
            },
        )
        .expect("audio thread starts");

        assert!(audio.try_send(EngineCommand::SetOutputMuted {
            output: DeviceId::new(1),
            muted: true,
        }));

        let deadline = Instant::now() + Duration::from_secs(2);
        let mut started_mmcss = None;
        let mut saw_command_snapshot = false;
        while Instant::now() < deadline {
            while let Some(event) = audio.try_recv_event() {
                match event {
                    EngineEvent::Started { mmcss } => started_mmcss = Some(mmcss),
                    EngineEvent::Snapshot(stats) if stats.commands_processed >= 1 => {
                        saw_command_snapshot = true;
                    }
                    _ => {}
                }
            }
            if saw_command_snapshot {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }

        assert!(started_mmcss.is_some());
        assert!(saw_command_snapshot);
        assert_eq!(commands.load(Ordering::Relaxed), 1);
        assert!(!shutdown_seen.load(Ordering::Relaxed));

        let stats = audio.stats();
        assert!(stats.cycles >= 1);
        assert!(stats.frames_rendered >= 480);
        assert_eq!(stats.underrun_cycles, 0);
        assert!(delivered.load(Ordering::Relaxed) >= 480 * 2);

        audio.stop().expect("audio thread stops");
        assert!(!audio.is_running());
        let mut saw_stopped = false;
        while let Some(event) = audio.try_recv_event() {
            if matches!(event, EngineEvent::Stopped) {
                saw_stopped = true;
            }
        }
        assert!(saw_stopped);
    }

    struct RingProcessor {
        consumer: crate::ring::RingConsumer,
    }

    impl AudioProcessor for RingProcessor {
        fn render(&mut self, output: &mut [f32]) -> usize {
            self.consumer.pull(output)
        }

        fn overruns(&self) -> u64 {
            self.consumer.overruns()
        }
    }

    #[test]
    fn thirty_minute_synthetic_run_is_stable_and_xrun_free() {
        const BUFFER_MS: u32 = 20;
        let frames = frames_for_ms(INTERNAL_SAMPLE_RATE, BUFFER_MS);
        let cycles = (30 * 60 * 1_000) / u64::from(BUFFER_MS);
        let samples = samples_for_frames(frames, INTERNAL_CHANNELS);

        let ring = AudioRing::new(frames * 2);
        let mut producer = ring.producer();
        let consumer = ring.consumer();
        let input = vec![0.125_f32; samples];

        // Prefill one cycle so the ring stays at a steady occupancy while the
        // producer and consumer run for 30 minutes of synthetic audio.
        assert_eq!(producer.push(&input), frames);

        let mut processor = RingProcessor { consumer };
        let mut state = AudioLoopState::new(frames);
        for _ in 0..cycles {
            assert_eq!(producer.push(&input), frames);
            let snapshot = state.render_cycle(&mut processor);
            assert_eq!(snapshot.underrun_cycles, 0);
        }

        let stats = state.snapshot();
        assert_eq!(stats.cycles, cycles);
        assert_eq!(stats.frames_rendered, cycles * frames as u64);
        assert_eq!(stats.underrun_cycles, 0);
        assert_eq!(stats.underrun_frames, 0);
        assert_eq!(stats.late_deadlines, 0);
        assert_eq!(stats.overruns, 0);
        assert_eq!(stats.events_dropped, 0);
        assert_eq!(ring.overruns(), 0);
        assert_eq!(ring.dropped_frames(), 0);
        assert_eq!(ring.buffered_frames(), frames);
    }
}
