//! Per-output render state for multi-device fan-out.
//!
//! One [`Output`] represents one destination endpoint. The control/mix side
//! owns the ring producer and the output gain target; [`Output::push_mix`]
//! copies a finished per-output mix into that output's own ring. Starting the
//! output moves the matching [`OutputSource`] into a [`RenderStream`], where
//! it pulls frames from the ring, applies the output gain ramp, corrects clock
//! drift, and feeds WASAPI.
//!
//! Each output has an independent ring, render thread, clock estimator, and
//! fault state. A stalled or removed output therefore only stops itself: the
//! mixer can keep pushing to, and the render thread can keep draining, every
//! other output. Failed outputs are marked isolated by [`Output::poll_health`]
//! (or [`Output::isolate`]) and further pushes become no-ops.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use wsm_core::{DeviceId, Volume};

#[cfg(not(feature = "fallback-resampler"))]
use crate::drift::SlipCorrector;
use crate::drift::{DriftConfig, DriftController, DriftEstimator, QPC_100NS_PER_SECOND};
use crate::error::AudioError;
use crate::format::{INTERNAL_CHANNELS, INTERNAL_SAMPLE_RATE};
use crate::mixer::{GainRamp, apply_ramped_gain};
use crate::render::{FrameSource, RenderOptions, RenderStream};
#[cfg(feature = "fallback-resampler")]
use crate::resample::Resampler;
use crate::ring::{AudioRing, RingConsumer, RingProducer};

/// Default ring capacity per output (8192 stereo frames, about 170 ms at
/// 48 kHz before the power-of-two rounding).
pub const DEFAULT_OUTPUT_RING_FRAMES: usize = 8_192;

/// Default target ring fill used by the fill-trim servo (1920 frames, 40 ms).
pub const DEFAULT_TARGET_FILL_FRAMES: usize = 1_920;

/// Preallocated scratch/input buffer size in stereo frames.
const SOURCE_SCRATCH_FRAMES: usize = 2_048;

/// Largest output chunk converted in one resampler/slip pass.
const SOURCE_CHUNK_FRAMES: usize = 1_024;

/// Fallback-resampler FIFO capacity in frames.
#[cfg(feature = "fallback-resampler")]
const RESAMPLER_CAPACITY_FRAMES: usize = 4_096;

/// Configuration for one destination output.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OutputConfig {
    /// Destination render endpoint.
    pub device: DeviceId,
    /// WASAPI shared-mode buffer duration in milliseconds (`5..=500`).
    pub buffer_ms: u32,
    /// Ring buffer capacity in stereo frames (rounded up to a power of two).
    pub ring_frames: usize,
    /// Desired ring fill for the drift fill-trim servo, in stereo frames.
    pub target_fill_frames: usize,
    /// Initial output gain (`0.0..=1.0`); clamped on creation.
    pub initial_gain: f32,
}

impl Default for OutputConfig {
    fn default() -> Self {
        Self {
            device: DeviceId::new(0),
            buffer_ms: 20,
            ring_frames: DEFAULT_OUTPUT_RING_FRAMES,
            target_fill_frames: DEFAULT_TARGET_FILL_FRAMES,
            initial_gain: 1.0,
        }
    }
}

impl OutputConfig {
    /// Creates a config for `device` with the other fields at their defaults.
    #[must_use]
    pub fn for_device(device: DeviceId) -> Self {
        Self {
            device,
            ..Self::default()
        }
    }

    /// Validates buffer, ring, and fill target bounds before allocation.
    pub fn validate(&self) -> Result<(), AudioError> {
        if !(5..=500).contains(&self.buffer_ms) {
            return Err(AudioError::InvalidConfig(
                "output buffer_ms must be between 5 and 500",
            ));
        }
        if self.ring_frames == 0 {
            return Err(AudioError::InvalidConfig(
                "output ring_frames must be positive",
            ));
        }
        if self.target_fill_frames == 0 {
            return Err(AudioError::InvalidConfig(
                "output target_fill_frames must be positive",
            ));
        }
        if self.target_fill_frames > self.ring_frames {
            return Err(AudioError::InvalidConfig(
                "output target_fill_frames must not exceed ring_frames",
            ));
        }
        Ok(())
    }
}

/// Snapshot of one output's counters and drift state.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct OutputStats {
    /// Whole stereo frames offered to the ring by the mixer.
    pub frames_pushed: u64,
    /// Whole stereo frames pulled from the ring by the output source.
    pub frames_consumed: u64,
    /// Whole stereo frames filled for the render client (excluding silence
    /// padding on underrun).
    pub frames_filled: u64,
    /// Fill calls that could not supply every requested frame.
    pub underrun_events: u64,
    /// Frames replaced with silence because of underruns.
    pub underrun_frames: u64,
    /// Ring overrun events observed by the consumer.
    pub ring_overruns: u64,
    /// Frames skipped because the producer overwrote the ring.
    pub ring_dropped_frames: u64,
    /// Clock position samples received from the render thread.
    pub clock_samples: u64,
    /// True once the estimator has a valid drift estimate.
    pub drift_locked: bool,
    /// Latest estimated endpoint rate error in ppm.
    pub estimated_ppm: f32,
    /// Latest commanded output/input ratio offset in ppm.
    pub ratio_ppm: f32,
    /// Ramped fallback insertions performed (no-resampler builds only).
    pub slip_inserts: u64,
    /// Ramped fallback drops performed (no-resampler builds only).
    pub slip_drops: u64,
    /// Ring frames currently buffered.
    pub ring_buffered_frames: usize,
}

#[derive(Debug, Default)]
struct OutputMetrics {
    frames_pushed: AtomicU64,
    frames_consumed: AtomicU64,
    frames_filled: AtomicU64,
    underrun_events: AtomicU64,
    underrun_frames: AtomicU64,
    clock_samples: AtomicU64,
    drift_locked: AtomicBool,
    estimated_ppm_bits: AtomicU32,
    ratio_ppm_bits: AtomicU32,
    slip_inserts: AtomicU64,
    slip_drops: AtomicU64,
}

impl OutputMetrics {
    fn snapshot(&self) -> OutputStats {
        OutputStats {
            frames_pushed: self.frames_pushed.load(Ordering::Relaxed),
            frames_consumed: self.frames_consumed.load(Ordering::Relaxed),
            frames_filled: self.frames_filled.load(Ordering::Relaxed),
            underrun_events: self.underrun_events.load(Ordering::Relaxed),
            underrun_frames: self.underrun_frames.load(Ordering::Relaxed),
            clock_samples: self.clock_samples.load(Ordering::Relaxed),
            drift_locked: self.drift_locked.load(Ordering::Relaxed),
            estimated_ppm: f32::from_bits(self.estimated_ppm_bits.load(Ordering::Relaxed)),
            ratio_ppm: f32::from_bits(self.ratio_ppm_bits.load(Ordering::Relaxed)),
            slip_inserts: self.slip_inserts.load(Ordering::Relaxed),
            slip_drops: self.slip_drops.load(Ordering::Relaxed),
            ring_overruns: 0,
            ring_dropped_frames: 0,
            ring_buffered_frames: 0,
        }
    }
}

/// Control-side handle for one destination output.
///
/// Holds the mixing-side ring producer, the atomically shared output gain, and
/// (after [`Output::start`]) the render stream. Dropping the handle stops the
/// render stream and leaves other outputs untouched.
pub struct Output {
    config: OutputConfig,
    gain_target: Arc<AtomicU32>,
    producer: Option<RingProducer>,
    metrics: Arc<OutputMetrics>,
    render: Option<RenderStream>,
    started: bool,
    isolated: bool,
}

/// Mixing-side producer handle detached from an [`Output`].
///
/// Used when another thread (for example a process-loopback capture thread)
/// feeds the output ring directly while the [`Output`] handle stays on the
/// control side for start, stop, gain and health polling. Pushing is
/// preallocated and lock-free.
pub struct OutputFeed {
    producer: RingProducer,
    metrics: Arc<OutputMetrics>,
}

impl OutputFeed {
    /// Copies a finished stereo mix into the output's ring.
    ///
    /// Returns the number of whole frames processed. Runs on the producer
    /// thread: no allocation, locks, or logging.
    pub fn push_mix(&mut self, frames: &[f32]) -> usize {
        let frames_written = self.producer.push(frames);
        self.metrics
            .frames_pushed
            .fetch_add(frames_written as u64, Ordering::Relaxed);
        frames_written
    }

    /// Ring capacity in stereo frames.
    #[must_use]
    pub fn ring_capacity_frames(&self) -> usize {
        self.producer.capacity_frames()
    }
}

/// Creates a new output and its matching render-thread source.
///
/// The output starts unstarted so tests and non-render paths can push and pull
/// frames without audio hardware. Call [`Output::start`] with the returned
/// source to open the endpoint and run the render stream.
pub fn create_output(config: OutputConfig) -> Result<(Output, OutputSource), AudioError> {
    config.validate()?;
    let gain = Volume::clamped(config.initial_gain).value();

    let ring = AudioRing::new(config.ring_frames);
    let producer = ring.producer();
    let consumer = ring.consumer();
    let capacity = consumer.capacity_frames();
    let target_fill_frames = config.target_fill_frames.min(capacity.max(1));

    let gain_target = Arc::new(AtomicU32::new(gain.to_bits()));
    let metrics = Arc::new(OutputMetrics::default());
    let source = OutputSource::new(
        consumer,
        Arc::clone(&gain_target),
        Arc::clone(&metrics),
        target_fill_frames,
    )?;

    let output = Output {
        config,
        gain_target,
        producer: Some(producer),
        metrics,
        render: None,
        started: false,
        isolated: false,
    };
    Ok((output, source))
}

impl Output {
    /// Output configuration.
    #[must_use]
    pub const fn config(&self) -> &OutputConfig {
        &self.config
    }

    /// Destination endpoint identifier.
    #[must_use]
    pub const fn device(&self) -> DeviceId {
        self.config.device
    }

    /// Starts the render stream for this output using `source`.
    ///
    /// Fails with [`AudioError::Unavailable`] on non-Windows builds or when
    /// the endpoint cannot be opened. An isolated output cannot be restarted;
    /// create a fresh output when a device returns.
    pub fn start(&mut self, source: OutputSource) -> Result<(), AudioError> {
        if self.isolated {
            return Err(AudioError::DeviceFailure(
                "cannot start an isolated output".to_owned(),
            ));
        }
        if self.started {
            return Err(AudioError::InvalidConfig(
                "output render stream is already started",
            ));
        }
        let options = RenderOptions {
            device: self.config.device,
            buffer_ms: self.config.buffer_ms,
        };
        let stream = RenderStream::start(options, source)?;
        self.render = Some(stream);
        self.started = true;
        Ok(())
    }

    /// Stops the render stream if it is running.
    pub fn stop(&mut self) -> Result<(), AudioError> {
        self.started = false;
        match self.render.take() {
            Some(mut stream) => stream.stop(),
            None => Ok(()),
        }
    }

    /// Detaches the ring producer from this output so another thread can feed
    /// it directly.
    ///
    /// After this call [`Output::push_mix`] returns `0`; the render stream,
    /// gain control and health polling stay on this handle. Returns `None`
    /// when the feed was already detached.
    pub fn take_feed(&mut self) -> Option<OutputFeed> {
        let producer = self.producer.take()?;
        Some(OutputFeed {
            producer,
            metrics: Arc::clone(&self.metrics),
        })
    }

    /// True while the output's render thread is alive.
    #[must_use]
    pub fn is_running(&self) -> bool {
        self.render
            .as_ref()
            .is_some_and(|stream| stream.is_running())
    }

    /// True once the output has been marked failed/isolated.
    #[must_use]
    pub const fn is_isolated(&self) -> bool {
        self.isolated
    }

    /// True while the output can still receive mixes.
    #[must_use]
    pub const fn is_active(&self) -> bool {
        !self.isolated
    }

    /// Stops the render stream and marks this output isolated.
    ///
    /// Other outputs share no state with this one and continue running. The
    /// ring is not reset while a render thread might still be reading it; the
    /// render thread is stopped before the source is dropped.
    pub fn isolate(&mut self) {
        self.isolated = true;
        self.started = false;
        if let Some(mut stream) = self.render.take() {
            let _ = stream.stop();
        }
    }

    /// Checks the render stream for faults or a stalled/removed endpoint.
    ///
    /// If the render thread reported an error or exited unexpectedly while the
    /// output was active, the output is stopped and isolated and the error is
    /// returned for reporting. Other outputs are unaffected.
    pub fn poll_health(&mut self) -> Option<AudioError> {
        if self.isolated {
            return None;
        }
        let fault = self.render.as_ref().and_then(RenderStream::take_error);
        if let Some(error) = fault {
            self.isolate();
            return Some(error);
        }
        if self.started && !self.is_running() {
            self.isolate();
            return Some(AudioError::DeviceFailure(
                "render thread stopped unexpectedly while the output was active".to_owned(),
            ));
        }
        None
    }

    /// Copies a finished stereo mix into this output's ring.
    ///
    /// Returns the number of whole frames processed, or `0` when the output is
    /// isolated. Runs on the mix/audio thread: preallocated, lock-free.
    pub fn push_mix(&mut self, frames: &[f32]) -> usize {
        if self.isolated {
            return 0;
        }
        let Some(producer) = &mut self.producer else {
            return 0;
        };
        let frames_written = producer.push(frames);
        self.metrics
            .frames_pushed
            .fetch_add(frames_written as u64, Ordering::Relaxed);
        frames_written
    }

    /// Sets the output gain target; monotonic click-free ramping happens on
    /// the render thread. Non-finite values become silence and values are
    /// clamped to `0.0..=1.0`.
    pub fn set_gain(&self, gain: f32) {
        let value = Volume::clamped(gain).value();
        self.gain_target.store(value.to_bits(), Ordering::Release);
    }

    /// Current output gain target.
    #[must_use]
    pub fn gain(&self) -> f32 {
        f32::from_bits(self.gain_target.load(Ordering::Acquire))
    }

    /// Snapshot of this output's counters and drift state.
    #[must_use]
    pub fn stats(&self) -> OutputStats {
        let mut stats = self.metrics.snapshot();
        if let Some(producer) = &self.producer {
            stats.ring_overruns = producer.overruns();
            stats.ring_dropped_frames = producer.dropped_frames();
            stats.ring_buffered_frames = producer.buffered_frames();
        }
        stats
    }

    /// Snapshot of the underlying render stream counters, when started.
    #[must_use]
    pub fn render_stats(&self) -> Option<crate::render::RenderStats> {
        self.render.as_ref().map(RenderStream::stats)
    }
}

/// Render-thread side of one output, implementing [`FrameSource`].
///
/// Owns the ring consumer, output gain ramp, drift estimator/controller, and
/// either the ratio-controlled resampler or the ramped slip fallback. Every
/// method runs on the render thread and is allocation-free and lock-free.
pub struct OutputSource {
    consumer: RingConsumer,
    gain_target: Arc<AtomicU32>,
    gain_ramp: GainRamp,
    estimator: DriftEstimator,
    controller: DriftController,
    #[cfg(feature = "fallback-resampler")]
    resampler: Resampler,
    #[cfg(not(feature = "fallback-resampler"))]
    slip: SlipCorrector,
    #[cfg(not(feature = "fallback-resampler"))]
    scratch_start: usize,
    #[cfg(not(feature = "fallback-resampler"))]
    scratch_len: usize,
    scratch: Box<[f32]>,
    target_fill_frames: usize,
    primed: bool,
    last_clock_ticks: Option<u64>,
    metrics: Arc<OutputMetrics>,
}

impl OutputSource {
    fn new(
        consumer: RingConsumer,
        gain_target: Arc<AtomicU32>,
        metrics: Arc<OutputMetrics>,
        target_fill_frames: usize,
    ) -> Result<Self, AudioError> {
        let initial_gain = f32::from_bits(gain_target.load(Ordering::Acquire));
        let channels = usize::from(INTERNAL_CHANNELS);
        #[cfg(feature = "fallback-resampler")]
        let resampler = Resampler::with_ratio_control(
            INTERNAL_SAMPLE_RATE,
            INTERNAL_SAMPLE_RATE,
            INTERNAL_CHANNELS,
            RESAMPLER_CAPACITY_FRAMES,
        )?;
        Ok(Self {
            consumer,
            gain_target,
            gain_ramp: GainRamp::with_default_ramp(initial_gain),
            estimator: DriftEstimator::new(INTERNAL_SAMPLE_RATE),
            controller: DriftController::new(DriftConfig::default()),
            #[cfg(feature = "fallback-resampler")]
            resampler,
            #[cfg(not(feature = "fallback-resampler"))]
            slip: SlipCorrector::new(channels, crate::drift::DEFAULT_SLIP_RAMP_FRAMES),
            #[cfg(not(feature = "fallback-resampler"))]
            scratch_start: 0,
            #[cfg(not(feature = "fallback-resampler"))]
            scratch_len: 0,
            scratch: vec![0.0; SOURCE_SCRATCH_FRAMES * channels].into_boxed_slice(),
            target_fill_frames,
            primed: false,
            last_clock_ticks: None,
            metrics,
        })
    }

    /// Current commanded resampling ratio offset in ppm.
    #[must_use]
    pub fn ratio_ppm(&self) -> f32 {
        self.controller.current_ppm()
    }

    /// Latest valid endpoint drift estimate in ppm.
    #[must_use]
    pub fn estimated_ppm(&self) -> Option<f32> {
        self.estimator.estimate_ppm()
    }

    fn handle_clock_sample(&mut self, position_frames: u64, qpc_100ns: u64) {
        if let Some(previous) = self.last_clock_ticks
            && qpc_100ns <= previous
        {
            return;
        }
        let elapsed_seconds = self
            .last_clock_ticks
            .map(|previous| (qpc_100ns - previous) as f32 / QPC_100NS_PER_SECOND as f32);
        self.last_clock_ticks = Some(qpc_100ns);

        let estimate = self.estimator.add_sample(position_frames, qpc_100ns);
        let fill = self.consumer.buffered_frames();
        if !self.primed && fill >= self.target_fill_frames / 2 {
            self.primed = true;
        }
        let fill_arg = if self.primed { Some(fill) } else { None };
        let ratio = self.controller.update(
            estimate,
            fill_arg,
            self.target_fill_frames,
            elapsed_seconds.unwrap_or(0.0),
        );

        self.metrics.clock_samples.fetch_add(1, Ordering::Relaxed);
        if let Some(value) = estimate {
            self.metrics.drift_locked.store(true, Ordering::Relaxed);
            self.metrics
                .estimated_ppm_bits
                .store(value.to_bits(), Ordering::Relaxed);
        }
        self.metrics
            .ratio_ppm_bits
            .store(ratio.to_bits(), Ordering::Relaxed);
    }

    fn fill_output(&mut self, output: &mut [f32]) -> usize {
        let channels = usize::from(INTERNAL_CHANNELS);
        let output_frames = output.len() / channels;
        if output_frames == 0 {
            return 0;
        }

        let target_gain = f32::from_bits(self.gain_target.load(Ordering::Relaxed));
        self.gain_ramp.set_target(target_gain);
        let ppm = self.controller.current_ppm();

        #[cfg(feature = "fallback-resampler")]
        let written = self.fill_with_resampler(output, output_frames, ppm);
        #[cfg(not(feature = "fallback-resampler"))]
        let written = self.fill_with_slip(output, output_frames, ppm);

        if written < output_frames {
            self.metrics.underrun_events.fetch_add(1, Ordering::Relaxed);
            self.metrics
                .underrun_frames
                .fetch_add((output_frames - written) as u64, Ordering::Relaxed);
            output[written * channels..].fill(0.0);
        }
        written
    }

    #[cfg(feature = "fallback-resampler")]
    fn fill_with_resampler(&mut self, output: &mut [f32], output_frames: usize, ppm: f32) -> usize {
        let channels = usize::from(INTERNAL_CHANNELS);
        let scratch_frames = self.scratch.len() / channels;
        self.resampler.set_ratio_offset_ppm(ppm.round() as i32);
        let mut written = 0;

        while written < output_frames {
            let remaining = output_frames - written;
            let max_chunk = scratch_frames.saturating_sub(8).max(1);
            let chunk = remaining.min(SOURCE_CHUNK_FRAMES).min(max_chunk);
            if chunk == 0 {
                break;
            }
            let needed = self.resampler.input_frames_to_produce(chunk);
            let pull_frames = needed.min(scratch_frames);
            let got = if pull_frames == 0 {
                0
            } else {
                self.consumer
                    .pull(&mut self.scratch[..pull_frames * channels])
            };
            if got > 0 {
                self.metrics
                    .frames_consumed
                    .fetch_add(got as u64, Ordering::Relaxed);
            }

            let out_start = written * channels;
            let out_end = (written + chunk) * channels;
            let produced = self.resampler.process(
                &self.scratch[..got * channels],
                &mut output[out_start..out_end],
            );
            if produced > 0 {
                apply_ramped_gain(
                    &mut output[out_start..out_start + produced * channels],
                    &mut self.gain_ramp,
                );
                written += produced;
                self.metrics
                    .frames_filled
                    .fetch_add(produced as u64, Ordering::Relaxed);
            }
            if got == 0 && produced == 0 {
                break;
            }
        }
        written
    }

    #[cfg(not(feature = "fallback-resampler"))]
    fn fill_with_slip(&mut self, output: &mut [f32], output_frames: usize, ppm: f32) -> usize {
        let channels = usize::from(INTERNAL_CHANNELS);
        let scratch_frames = self.scratch.len() / channels;
        let mut written = 0;

        while written < output_frames {
            if self.scratch_start >= self.scratch_len {
                let got = self.consumer.pull(&mut self.scratch[..]);
                self.metrics
                    .frames_consumed
                    .fetch_add(got as u64, Ordering::Relaxed);
                self.scratch_start = 0;
                self.scratch_len = got.min(scratch_frames);
                if self.scratch_len == 0 {
                    break;
                }
            }

            let out_start = written * channels;
            let input = &self.scratch[self.scratch_start * channels..self.scratch_len * channels];
            let result = self.slip.process(input, &mut output[out_start..], ppm);
            self.scratch_start += result.consumed_frames;
            if result.inserted > 0 {
                self.metrics
                    .slip_inserts
                    .fetch_add(result.inserted, Ordering::Relaxed);
            }
            if result.dropped > 0 {
                self.metrics
                    .slip_drops
                    .fetch_add(result.dropped, Ordering::Relaxed);
            }
            if result.produced_frames > 0 {
                apply_ramped_gain(
                    &mut output[out_start..out_start + result.produced_frames * channels],
                    &mut self.gain_ramp,
                );
                written += result.produced_frames;
                self.metrics
                    .frames_filled
                    .fetch_add(result.produced_frames as u64, Ordering::Relaxed);
            }
            if result.consumed_frames == 0 && result.produced_frames == 0 {
                break;
            }
        }
        written
    }
}

impl FrameSource for OutputSource {
    fn fill(&mut self, output: &mut [f32]) -> usize {
        self.fill_output(output)
    }

    fn on_clock_sample(&mut self, position_frames: u64, qpc_100ns: u64) {
        self.handle_clock_sample(position_frames, qpc_100ns);
    }
}

#[cfg(test)]
mod tests {
    use super::{OutputConfig, OutputSource, create_output};
    use crate::format::INTERNAL_CHANNELS;
    use crate::render::FrameSource;
    use wsm_core::DeviceId;

    const CHANNELS: usize = INTERNAL_CHANNELS as usize;

    fn config(device: u64, initial_gain: f32) -> OutputConfig {
        OutputConfig {
            device: DeviceId::new(device),
            buffer_ms: 20,
            ring_frames: 1_024,
            target_fill_frames: 256,
            initial_gain,
        }
    }

    fn constant_frames(frames: usize, value: f32) -> Vec<f32> {
        vec![value; frames * CHANNELS]
    }

    fn fill_output(source: &mut OutputSource, frames: usize) -> Vec<f32> {
        let mut buffer = vec![0.0_f32; frames * CHANNELS];
        let written = source.fill(&mut buffer);
        assert_eq!(written, frames, "unexpected underrun in test");
        buffer
    }

    #[test]
    fn fan_out_reaches_two_outputs_with_independent_gains() {
        let (mut output_a, mut source_a) = create_output(config(1, 0.5)).expect("create output a");
        let (mut output_b, mut source_b) = create_output(config(2, 0.25)).expect("create output b");
        let source = constant_frames(640, 0.4);

        assert_eq!(output_a.push_mix(&source), 640);
        assert_eq!(output_b.push_mix(&source), 640);

        let rendered_a = fill_output(&mut source_a, 480);
        let rendered_b = fill_output(&mut source_b, 480);
        assert!(rendered_a.iter().all(|sample| (*sample - 0.2).abs() < 1e-6));
        assert!(rendered_b.iter().all(|sample| (*sample - 0.1).abs() < 1e-6));

        // Change only output B's gain and verify A is unchanged while B ramps
        // without a step discontinuity.
        output_b.set_gain(0.75);
        assert_eq!(output_a.gain(), 0.5);
        assert_eq!(output_b.gain(), 0.75);
        assert_eq!(output_a.push_mix(&source), 640);
        assert_eq!(output_b.push_mix(&source), 640);
        let rendered_a = fill_output(&mut source_a, 480);
        let rendered_b = fill_output(&mut source_b, 480);
        assert!(rendered_a.iter().all(|sample| (*sample - 0.2).abs() < 1e-6));
        assert!(rendered_b[0] > 0.1 && rendered_b[0] < 0.15);
        assert!(
            rendered_b
                .iter()
                .skip(rendered_b.len() - 2)
                .all(|sample| (*sample - 0.3).abs() < 1e-6)
        );
        let max_step = rendered_b
            .as_chunks::<2>()
            .0
            .windows(2)
            .map(|pair| (pair[1][0] - pair[0][0]).abs())
            .fold(0.0_f32, f32::max);
        assert!(max_step <= 0.4 / 240.0 + 1e-4, "gain step {max_step}");

        let stats_a = output_a.stats();
        let stats_b = output_b.stats();
        assert_eq!(stats_a.frames_pushed, 1_280);
        assert_eq!(stats_b.frames_pushed, 1_280);
        assert_eq!(stats_a.underrun_events, 0);
        assert_eq!(stats_b.underrun_events, 0);
    }

    #[test]
    fn stalled_output_does_not_affect_healthy_output() {
        let (mut stalled, mut stalled_source) =
            create_output(config(1, 1.0)).expect("create stalled");
        let (mut healthy, mut healthy_source) =
            create_output(config(2, 1.0)).expect("create healthy");
        let ring_capacity = stalled.config().ring_frames;

        // Prefill with headroom for resampler lookahead.
        let prefill = constant_frames(128, 0.5);
        assert_eq!(stalled.push_mix(&prefill), 128);
        assert_eq!(healthy.push_mix(&prefill), 128);
        let mut block = vec![0.0_f32; 48 * CHANNELS];

        for round in 0..20 {
            let block_source = constant_frames(48, 0.25 + round as f32 * 0.001);
            assert_eq!(stalled.push_mix(&block_source), 48);
            assert_eq!(healthy.push_mix(&block_source), 48);
            // Only the healthy output is drained; the stalled one stops
            // pulling and its ring overwrites old frames by itself.
            let written = healthy_source.fill(&mut block);
            assert_eq!(written, 48);
        }

        let healthy_stats = healthy.stats();
        assert_eq!(healthy_stats.ring_overruns, 0);
        assert_eq!(healthy_stats.ring_dropped_frames, 0);
        assert_eq!(healthy_stats.underrun_events, 0);
        assert_eq!(healthy_stats.frames_filled, 960);
        assert!(
            healthy_stats.ring_buffered_frames <= ring_capacity,
            "healthy ring should stay bounded"
        );

        // The stalled output's ring stayed bounded and reports its own lost
        // frames when it finally pulls again.
        let stalled_before = stalled.stats();
        assert!(stalled_before.ring_buffered_frames <= ring_capacity);
        let mut drained = vec![0.0_f32; 512 * CHANNELS];
        let _ = stalled_source.fill(&mut drained);
        let stalled_after = stalled.stats();
        assert!(
            stalled_after.ring_dropped_frames > 0,
            "stalled output should report dropped frames"
        );
        assert!(stalled_after.ring_overruns > 0);
        // The healthy output is still untouched.
        assert_eq!(healthy.stats().ring_overruns, 0);
        assert_eq!(healthy.stats().ring_dropped_frames, 0);
    }

    #[test]
    fn isolated_output_ignores_pushes_without_affecting_other_outputs() {
        let (mut isolated, _source) = create_output(config(1, 1.0)).expect("create isolated");
        let (mut healthy, mut healthy_source) =
            create_output(config(2, 1.0)).expect("create healthy");

        isolated.isolate();
        assert!(isolated.is_isolated());
        assert!(!isolated.is_active());
        let frames = constant_frames(96, 0.5);
        assert_eq!(isolated.push_mix(&frames), 0);

        assert!(healthy.is_active());
        assert_eq!(healthy.push_mix(&frames), 96);
        let rendered = fill_output(&mut healthy_source, 64);
        assert!(rendered.iter().all(|sample| (*sample - 0.5).abs() < 1e-6));
        assert_eq!(healthy.stats().frames_filled, 64);
    }

    #[test]
    fn output_gain_changes_are_ramped_and_click_free() {
        let (mut output, mut source) = create_output(config(1, 0.0)).expect("create output");
        let signal = constant_frames(640, 1.0);
        assert_eq!(output.push_mix(&signal), 640);

        output.set_gain(1.0);
        let rendered = fill_output(&mut source, 480);
        let left: Vec<f32> = rendered.iter().step_by(CHANNELS).copied().collect();
        assert!(left[0] > 0.0 && left[0] <= 1.0 / 240.0 + 1e-6);
        let max_step = left
            .windows(2)
            .map(|pair| (pair[1] - pair[0]).abs())
            .fold(0.0_f32, f32::max);
        assert!(max_step <= 1.0 / 240.0 + 1e-6, "gain click {max_step}");
        assert!(left.windows(2).all(|pair| pair[1] >= pair[0]));
        assert_eq!(*left.last().expect("last sample"), 1.0);
    }

    #[test]
    fn clock_samples_lock_estimate_and_slew_ratio() {
        let mut cfg = config(1, 1.0);
        cfg.ring_frames = 8_192;
        cfg.target_fill_frames = 1_920;
        let (mut output, mut source) = create_output(cfg).expect("create output");

        let initial = constant_frames(1_920, 0.25);
        assert_eq!(output.push_mix(&initial), 1_920);

        let mut position = 0.0_f64;
        let mut timestamp = 0_u64;
        for step in 0..60_u64 {
            let block = constant_frames(480, 0.25);
            assert_eq!(output.push_mix(&block), 480);
            let mut rendered = vec![0.0_f32; 480 * CHANNELS];
            assert_eq!(source.fill(&mut rendered), 480);
            position += 48_000.0 * 1.0001 * 0.1;
            timestamp += 1_000_000;
            source.on_clock_sample(position.floor() as u64, timestamp);
            if step == 0 {
                assert_eq!(output.stats().clock_samples, 1);
            }
        }

        let stats = output.stats();
        assert_eq!(stats.clock_samples, 60);
        assert!(stats.drift_locked);
        assert!(
            (stats.estimated_ppm - 100.0).abs() < 8.0,
            "estimated {} ppm",
            stats.estimated_ppm
        );
        assert!(stats.ratio_ppm > 0.0);
        assert!(source.ratio_ppm() > 0.0);
    }

    #[test]
    fn detached_feed_keeps_feeding_the_render_source() {
        let (mut output, mut source) = create_output(config(1, 1.0)).expect("create output");
        let mut feed = output.take_feed().expect("output feed");
        assert!(output.take_feed().is_none());
        assert_eq!(output.push_mix(&constant_frames(64, 0.5)), 0);

        assert_eq!(feed.push_mix(&constant_frames(256, 0.25)), 256);
        let rendered = fill_output(&mut source, 200);
        assert!(rendered.iter().all(|sample| (*sample - 0.25).abs() < 1e-6));
        assert_eq!(output.stats().frames_pushed, 256);
    }
}
