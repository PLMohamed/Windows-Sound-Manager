//! Clock-drift estimation and gradual correction for render endpoints.
//!
//! Every output endpoint has its own hardware clock. Even endpoints that
//! advertise the same nominal sample rate run at slightly different rates, and
//! the capture device has a clock of its own. Left uncorrected, the mismatch
//! drains or fills an output's ring buffer until it underruns or drops audio.
//!
//! [`DriftEstimator`] measures an endpoint's consumption rate from
//! `IAudioClock2::GetDevicePosition` positions and their 100-nanosecond QPC
//! timestamps. [`DriftController`] turns the estimate (plus a slow ring-fill
//! trim that absorbs source-clock mismatch and residual estimation error) into
//! a smooth parts-per-million ratio offset. The ratio is applied by
//! [`crate::resample::Resampler`] with no phase discontinuity; when resampling
//! is unavailable, [`SlipCorrector`] provides the ramped single-frame
//! insert/drop fallback.
//!
//! All operations are allocation-free and lock-free so they can run on the
//! render thread. Nothing here resets or discards an audible ring buffer.

/// `IAudioClock2::GetDevicePosition` reports QPC timestamps in 100 ns units.
pub const QPC_100NS_PER_SECOND: u64 = 10_000_000;

/// Number of stored samples in the drift estimator regression window.
const WINDOW_SAMPLES: usize = 32;
/// Minimum spacing between stored estimator samples (250 ms).
const SAMPLE_INTERVAL_100NS: u64 = 2_500_000;
/// Minimum regression baseline before an estimate is considered valid (2 s).
const MIN_ESTIMATE_BASELINE_100NS: u64 = 20_000_000;
/// Estimates beyond ±2% are treated as position glitches, not clock drift.
const MAX_PLAUSIBLE_DRIFT_PPM: f64 = 20_000.0;
/// Default number of stereo frames used to fade a slip in or out.
pub const DEFAULT_SLIP_RAMP_FRAMES: usize = 32;

/// One endpoint position observation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DriftSample {
    /// Device position in frames from `IAudioClock2::GetDevicePosition`.
    pub position_frames: u64,
    /// QPC timestamp in 100 ns units from `GetDevicePosition`.
    pub timestamp_100ns: u64,
}

/// Estimates an endpoint's clock rate error from device-position samples.
///
/// Samples are accepted no more than once every 250 ms and kept in a fixed
/// 32-entry window (about 8 s). The rate is the least-squares slope of
/// position over time, converted to parts per million relative to the nominal
/// sample rate. Duplicate positions, out-of-order timestamps, position resets,
/// and implausible jumps are ignored or restart the window rather than
/// producing a wild correction.
#[derive(Debug, Clone)]
pub struct DriftEstimator {
    nominal_rate: u32,
    samples: [DriftSample; WINDOW_SAMPLES],
    len: usize,
    last_observed: Option<DriftSample>,
    latest_ppm: Option<f32>,
}

impl DriftEstimator {
    /// Creates an estimator for an endpoint whose nominal rate is
    /// `nominal_rate` frames per second. Zero is treated as one.
    #[must_use]
    pub fn new(nominal_rate: u32) -> Self {
        Self {
            nominal_rate: nominal_rate.max(1),
            samples: [DriftSample {
                position_frames: 0,
                timestamp_100ns: 0,
            }; WINDOW_SAMPLES],
            len: 0,
            last_observed: None,
            latest_ppm: None,
        }
    }

    /// Nominal endpoint sample rate in frames per second.
    #[must_use]
    pub const fn nominal_rate(&self) -> u32 {
        self.nominal_rate
    }

    /// Number of samples currently in the regression window.
    #[must_use]
    pub const fn sample_count(&self) -> usize {
        self.len
    }

    /// Most recent valid rate error in ppm, or `None` until the window has a
    /// long enough baseline.
    #[must_use]
    pub const fn estimate_ppm(&self) -> Option<f32> {
        self.latest_ppm
    }

    /// Clears all history; the next sample starts a fresh window.
    pub fn reset(&mut self) {
        self.len = 0;
        self.last_observed = None;
        self.latest_ppm = None;
    }

    /// Adds a position/timestamp observation and returns the latest valid
    /// estimate in ppm when one exists.
    ///
    /// Positive values mean the endpoint consumes frames faster than nominal.
    pub fn add_sample(&mut self, position_frames: u64, timestamp_100ns: u64) -> Option<f32> {
        let Some(last) = self.last_observed else {
            self.last_observed = Some(DriftSample {
                position_frames,
                timestamp_100ns,
            });
            self.push(DriftSample {
                position_frames,
                timestamp_100ns,
            });
            return self.latest_ppm;
        };

        if timestamp_100ns <= last.timestamp_100ns {
            return self.latest_ppm;
        }

        if position_frames < last.position_frames {
            // The stream was rebuilt and the device position restarted.
            self.reset();
            self.last_observed = Some(DriftSample {
                position_frames,
                timestamp_100ns,
            });
            self.push(DriftSample {
                position_frames,
                timestamp_100ns,
            });
            return None;
        }

        if position_frames == last.position_frames {
            // Same device position: the endpoint made no progress, so do not
            // pollute the regression with a flat segment.
            self.last_observed = Some(DriftSample {
                position_frames,
                timestamp_100ns,
            });
            return self.latest_ppm;
        }

        if self.len > 0 && self.last_stored().position_frames == position_frames {
            return self.latest_ppm;
        }

        self.last_observed = Some(DriftSample {
            position_frames,
            timestamp_100ns,
        });

        if self.len > 0 {
            let newest = self.last_stored();
            let elapsed = timestamp_100ns.saturating_sub(newest.timestamp_100ns);
            if elapsed > 0 && position_frames >= newest.position_frames {
                let seconds = elapsed as f64 / QPC_100NS_PER_SECOND as f64;
                let frames = (position_frames - newest.position_frames) as f64;
                let rate = frames / seconds;
                let ppm = (rate / f64::from(self.nominal_rate) - 1.0) * 1_000_000.0;
                if !ppm.is_finite() || ppm.abs() > MAX_PLAUSIBLE_DRIFT_PPM {
                    self.reset();
                    self.last_observed = Some(DriftSample {
                        position_frames,
                        timestamp_100ns,
                    });
                    self.push(DriftSample {
                        position_frames,
                        timestamp_100ns,
                    });
                    return None;
                }
            }

            if elapsed < SAMPLE_INTERVAL_100NS {
                return self.latest_ppm;
            }
        }

        self.push(DriftSample {
            position_frames,
            timestamp_100ns,
        });
        self.latest_ppm = self.compute_estimate();
        self.latest_ppm
    }

    fn last_stored(&self) -> DriftSample {
        self.samples[self.len.saturating_sub(1)]
    }

    fn push(&mut self, sample: DriftSample) {
        if self.len == WINDOW_SAMPLES {
            self.samples.copy_within(1..WINDOW_SAMPLES, 0);
            self.len -= 1;
        }
        self.samples[self.len] = sample;
        self.len += 1;
    }

    fn compute_estimate(&self) -> Option<f32> {
        if self.len < 2 {
            return None;
        }
        let oldest = self.samples[0];
        let newest = self.last_stored();
        if newest
            .timestamp_100ns
            .saturating_sub(oldest.timestamp_100ns)
            < MIN_ESTIMATE_BASELINE_100NS
        {
            return None;
        }

        let count = self.len as f64;
        let mut sum_t = 0.0_f64;
        let mut sum_p = 0.0_f64;
        for sample in &self.samples[..self.len] {
            let t = (sample.timestamp_100ns - oldest.timestamp_100ns) as f64
                / QPC_100NS_PER_SECOND as f64;
            let p = sample.position_frames.wrapping_sub(oldest.position_frames) as f64;
            sum_t += t;
            sum_p += p;
        }
        let mean_t = sum_t / count;
        let mean_p = sum_p / count;

        let mut covariance = 0.0_f64;
        let mut variance = 0.0_f64;
        for sample in &self.samples[..self.len] {
            let t = (sample.timestamp_100ns - oldest.timestamp_100ns) as f64
                / QPC_100NS_PER_SECOND as f64;
            let p = sample.position_frames.wrapping_sub(oldest.position_frames) as f64;
            let dt = t - mean_t;
            covariance += dt * (p - mean_p);
            variance += dt * dt;
        }
        if variance <= f64::EPSILON {
            return None;
        }

        let slope = covariance / variance;
        let ppm = ((slope / f64::from(self.nominal_rate)) - 1.0) * 1_000_000.0;
        if ppm.is_finite() {
            Some(ppm as f32)
        } else {
            None
        }
    }
}

/// Configuration for [`DriftController`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DriftConfig {
    /// Largest correction ratio offset the controller may command, in ppm.
    pub max_correction_ppm: f32,
    /// Maximum change in commanded ppm per second; keeps pitch changes gradual.
    pub slew_ppm_per_second: f32,
    /// Estimates smaller in magnitude than this are treated as zero.
    pub deadband_ppm: f32,
    /// Proportional ring-fill trim in ppm per frame of fill error.
    pub fill_kp_ppm_per_frame: f32,
    /// Integral ring-fill trim in ppm per (frame * second) of fill error.
    pub fill_ki_ppm_per_frame_second: f32,
}

impl Default for DriftConfig {
    fn default() -> Self {
        Self {
            max_correction_ppm: 500.0,
            slew_ppm_per_second: 20.0,
            deadband_ppm: 0.5,
            fill_kp_ppm_per_frame: 1.0,
            fill_ki_ppm_per_frame_second: 0.02,
        }
    }
}

impl DriftConfig {
    fn sanitized(self) -> Self {
        let non_negative = |value: f32| {
            if value.is_finite() {
                value.max(0.0)
            } else {
                0.0
            }
        };
        Self {
            max_correction_ppm: non_negative(self.max_correction_ppm),
            slew_ppm_per_second: non_negative(self.slew_ppm_per_second),
            deadband_ppm: non_negative(self.deadband_ppm),
            fill_kp_ppm_per_frame: non_negative(self.fill_kp_ppm_per_frame),
            fill_ki_ppm_per_frame_second: non_negative(self.fill_ki_ppm_per_frame_second),
        }
    }
}

/// Converts endpoint clock estimates and ring fill into a smooth ratio offset.
///
/// The endpoint estimate is feed-forward: if the endpoint runs fast, the
/// output is stretched by the same amount. A slow proportional/integral trim
/// on the ring fill absorbs source-clock mismatch and residual estimate error.
/// The commanded ratio is rate-limited by `slew_ppm_per_second`, so changes
/// are inaudible and phase-continuous.
#[derive(Debug, Clone)]
pub struct DriftController {
    config: DriftConfig,
    last_estimate_ppm: Option<f32>,
    integral_ppm: f32,
    current_ppm: f32,
}

impl DriftController {
    /// Creates a controller at zero correction.
    #[must_use]
    pub fn new(config: DriftConfig) -> Self {
        Self {
            config: config.sanitized(),
            last_estimate_ppm: None,
            integral_ppm: 0.0,
            current_ppm: 0.0,
        }
    }

    /// Current commanded ratio offset in ppm (positive stretches output).
    #[must_use]
    pub const fn current_ppm(&self) -> f32 {
        self.current_ppm
    }

    /// Current fill integrator value in ppm (exposed for diagnostics/tests).
    #[must_use]
    pub const fn integral_ppm(&self) -> f32 {
        self.integral_ppm
    }

    /// Updates the controller and returns the new smooth ratio offset in ppm.
    ///
    /// `estimate_ppm` is the latest [`DriftEstimator`] result (if any).
    /// `fill_frames` is the current ring fill and `target_fill_frames` the
    /// desired fill; pass `None` for the fill until the ring has been primed.
    /// `elapsed_seconds` is the time since the previous update and is clamped
    /// to `0..=1` so a pause cannot cause a step change.
    pub fn update(
        &mut self,
        estimate_ppm: Option<f32>,
        fill_frames: Option<usize>,
        target_fill_frames: usize,
        elapsed_seconds: f32,
    ) -> f32 {
        let dt = if elapsed_seconds.is_finite() {
            elapsed_seconds.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let max_ppm = self.config.max_correction_ppm;

        let feedforward = match estimate_ppm {
            Some(value) if value.is_finite() => {
                self.last_estimate_ppm = Some(value);
                value
            }
            _ => self.last_estimate_ppm.unwrap_or(0.0),
        };
        let feedforward = if feedforward.abs() < self.config.deadband_ppm {
            0.0
        } else {
            feedforward
        };

        let mut fill_p = 0.0_f32;
        if let Some(fill) = fill_frames
            && target_fill_frames > 0
        {
            let error = target_fill_frames as f32 - fill as f32;
            fill_p = self.config.fill_kp_ppm_per_frame * error;
            let delta_i = self.config.fill_ki_ppm_per_frame_second * error * dt;
            let candidate = (self.integral_ppm + delta_i).clamp(-max_ppm, max_ppm);
            let unsaturated = feedforward + fill_p + candidate;
            let saturated_same_direction = (unsaturated > max_ppm && delta_i > 0.0)
                || (unsaturated < -max_ppm && delta_i < 0.0);
            if !saturated_same_direction {
                self.integral_ppm = candidate;
            }
        }

        let target_ppm = (feedforward + fill_p + self.integral_ppm).clamp(-max_ppm, max_ppm);
        if dt > 0.0 {
            let max_delta = self.config.slew_ppm_per_second * dt;
            let delta = (target_ppm - self.current_ppm).clamp(-max_delta, max_delta);
            self.current_ppm += delta;
        }
        self.current_ppm = self.current_ppm.clamp(-max_ppm, max_ppm);
        if !self.current_ppm.is_finite() {
            self.current_ppm = 0.0;
        }
        self.current_ppm
    }
}

/// A single ramped frame insertion or drop performed by [`SlipCorrector`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlipKind {
    /// The output is stretched by inserting one frame.
    Insert,
    /// The output is compressed by consuming one input frame without output.
    Drop,
}

/// Counters returned by one [`SlipCorrector::process`] call.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SlipResult {
    /// Input frames consumed from the provided slice.
    pub consumed_frames: usize,
    /// Output frames written to the provided slice.
    pub produced_frames: usize,
    /// Ramped insertions completed in this call.
    pub inserted: u64,
    /// Ramped drops completed in this call.
    pub dropped: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SlipState {
    Idle,
    FadingOut,
    PendingSlip,
    FadingIn,
}

/// Ramped single-frame insert/drop fallback for drift correction.
///
/// When resampling is unavailable, the endpoint clock mismatch is corrected
/// by occasionally repeating one frame (stretch) or skipping one input frame
/// (compress). Every slip fades the signal to zero over `ramp_frames`, performs
/// the one-frame slip while silent, and fades back in, so there is no step
/// discontinuity and no ring reset. The resampling path is preferred because
/// it is continuous; this fallback trades a tiny periodic amplitude notch for
/// simplicity and no lookahead.
#[derive(Debug, Clone)]
pub struct SlipCorrector {
    channels: usize,
    ramp_frames: usize,
    accumulator: f64,
    state: SlipState,
    pending: Option<SlipKind>,
    fade_pos: usize,
    inserted_total: u64,
    dropped_total: u64,
}

impl SlipCorrector {
    /// Creates a slip corrector for interleaved frames with `channels`
    /// channels. `ramp_frames` bounds the fade length; zero is treated as one.
    #[must_use]
    pub fn new(channels: usize, ramp_frames: usize) -> Self {
        Self {
            channels: channels.max(1),
            ramp_frames: ramp_frames.max(1),
            accumulator: 0.0,
            state: SlipState::Idle,
            pending: None,
            fade_pos: 0,
            inserted_total: 0,
            dropped_total: 0,
        }
    }

    /// Total insertions performed since construction.
    #[must_use]
    pub const fn inserted(&self) -> u64 {
        self.inserted_total
    }

    /// Total drops performed since construction.
    #[must_use]
    pub const fn dropped(&self) -> u64 {
        self.dropped_total
    }

    /// Processes `input` into `output` while targeting the ratio offset
    /// `ratio_ppm` (positive stretches output with inserts, negative compresses
    /// it with drops).
    ///
    /// `input` and `output` hold interleaved frames. The result reports how
    /// many whole input frames were consumed, which lets a caller keep any
    /// unconsumed input for the next call. Allocation-free.
    pub fn process(&mut self, input: &[f32], output: &mut [f32], ratio_ppm: f32) -> SlipResult {
        let channels = self.channels;
        let max_in = input.len() / channels;
        let max_out = output.len() / channels;
        let ratio_delta = if ratio_ppm.is_finite() {
            f64::from(ratio_ppm) * 1e-6
        } else {
            0.0
        };
        let mut in_idx = 0_usize;
        let mut out_idx = 0_usize;
        let inserted_before = self.inserted_total;
        let dropped_before = self.dropped_total;

        while out_idx < max_out {
            match self.state {
                SlipState::Idle => {
                    if in_idx >= max_in {
                        break;
                    }
                    if self.pending.is_none() {
                        if self.accumulator >= 1.0 {
                            self.accumulator -= 1.0;
                            self.pending = Some(SlipKind::Insert);
                            self.state = SlipState::FadingOut;
                            self.fade_pos = 0;
                            continue;
                        } else if self.accumulator <= -1.0 {
                            self.accumulator += 1.0;
                            self.pending = Some(SlipKind::Drop);
                            self.state = SlipState::FadingOut;
                            self.fade_pos = 0;
                            continue;
                        }
                    }
                    copy_scaled(input, in_idx, output, out_idx, channels, 1.0);
                    in_idx += 1;
                    out_idx += 1;
                    self.accumulator += ratio_delta;
                }
                SlipState::FadingOut => {
                    if in_idx >= max_in {
                        break;
                    }
                    let fade = (self.fade_pos + 1) as f32 / self.ramp_frames as f32;
                    copy_scaled(input, in_idx, output, out_idx, channels, 1.0 - fade);
                    in_idx += 1;
                    out_idx += 1;
                    self.fade_pos += 1;
                    self.accumulator += ratio_delta;
                    if self.fade_pos >= self.ramp_frames {
                        self.state = SlipState::PendingSlip;
                    }
                }
                SlipState::PendingSlip => match self.pending {
                    Some(SlipKind::Insert) => {
                        if out_idx >= max_out {
                            break;
                        }
                        let base = out_idx * channels;
                        output[base..base + channels].fill(0.0);
                        out_idx += 1;
                        self.inserted_total = self.inserted_total.saturating_add(1);
                        self.pending = None;
                        self.state = SlipState::FadingIn;
                        self.fade_pos = 0;
                        self.accumulator += ratio_delta;
                    }
                    Some(SlipKind::Drop) => {
                        if in_idx >= max_in {
                            break;
                        }
                        in_idx += 1;
                        self.dropped_total = self.dropped_total.saturating_add(1);
                        self.pending = None;
                        self.state = SlipState::FadingIn;
                        self.fade_pos = 0;
                    }
                    None => {
                        self.state = SlipState::FadingIn;
                        self.fade_pos = 0;
                    }
                },
                SlipState::FadingIn => {
                    if in_idx >= max_in {
                        break;
                    }
                    let fade = (self.fade_pos + 1) as f32 / self.ramp_frames as f32;
                    copy_scaled(input, in_idx, output, out_idx, channels, fade);
                    in_idx += 1;
                    out_idx += 1;
                    self.fade_pos += 1;
                    self.accumulator += ratio_delta;
                    if self.fade_pos >= self.ramp_frames {
                        self.state = SlipState::Idle;
                    }
                }
            }
        }

        SlipResult {
            consumed_frames: in_idx,
            produced_frames: out_idx,
            inserted: self.inserted_total.saturating_sub(inserted_before),
            dropped: self.dropped_total.saturating_sub(dropped_before),
        }
    }
}

fn copy_scaled(
    input: &[f32],
    input_frame: usize,
    output: &mut [f32],
    output_frame: usize,
    channels: usize,
    gain: f32,
) {
    let source = input_frame * channels;
    let destination = output_frame * channels;
    for channel in 0..channels {
        output[destination + channel] = input[source + channel] * gain;
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DriftConfig, DriftController, DriftEstimator, QPC_100NS_PER_SECOND, SlipCorrector,
    };

    fn feed_clock(
        estimator: &mut DriftEstimator,
        nominal_rate: u32,
        ppm: f64,
        seconds: f64,
        step_seconds: f64,
    ) -> Option<f32> {
        let mut estimate = None;
        let rate = f64::from(nominal_rate) * (1.0 + ppm * 1e-6);
        let steps = (seconds / step_seconds).round() as u64;
        for step in 0..=steps {
            let time = step as f64 * step_seconds;
            let position = (rate * time).floor() as u64;
            let timestamp = (time * QPC_100NS_PER_SECOND as f64).round() as u64;
            estimate = estimator.add_sample(position, timestamp);
        }
        estimate
    }

    #[test]
    fn estimator_tracks_nominal_and_drifting_clocks() {
        for ppm in [0.0_f64, 100.0, -75.0] {
            let mut estimator = DriftEstimator::new(48_000);
            let estimate =
                feed_clock(&mut estimator, 48_000, ppm, 10.0, 0.05).expect("estimate after 10 s");
            assert!(
                (f64::from(estimate) - ppm).abs() < 5.0,
                "ppm {ppm}: estimate {estimate}"
            );
            assert!(estimator.sample_count() <= super::WINDOW_SAMPLES);
        }
    }

    #[test]
    fn estimator_needs_a_baseline_before_reporting() {
        let mut estimator = DriftEstimator::new(48_000);
        assert_eq!(estimator.sample_count(), 0);
        assert_eq!(estimator.add_sample(0, 0), None);
        assert_eq!(estimator.add_sample(48_000, 10_000_000), None);
        assert!(estimator.estimate_ppm().is_none());
        assert_eq!(estimator.sample_count(), 2);
        let estimate = feed_clock(&mut estimator, 48_000, 0.0, 3.0, 0.25);
        assert!(estimate.is_some());
        assert!(estimate.expect("estimated").abs() < 5.0);
    }

    #[test]
    fn estimator_ignores_duplicates_and_resets_on_reset_or_glitch() {
        let mut estimator = DriftEstimator::new(48_000);
        feed_clock(&mut estimator, 48_000, 100.0, 5.0, 0.1);
        let baseline = estimator.estimate_ppm().expect("estimate");

        // Same timestamp and same position are ignored.
        let same = estimator.add_sample(240_000, 50_000_000);
        assert_eq!(same, Some(baseline));

        // A backwards position resets the window.
        assert_eq!(estimator.add_sample(10, 60_000_000), None);
        assert_eq!(estimator.sample_count(), 1);

        // A jump of 50% is treated as a glitch and restarts the window.
        let mut estimator = DriftEstimator::new(48_000);
        feed_clock(&mut estimator, 48_000, 0.0, 5.0, 0.1);
        assert_eq!(estimator.add_sample(10_000_000, 60_000_000), None);
        assert_eq!(estimator.sample_count(), 1);
    }

    #[test]
    fn controller_slews_and_respects_deadband_and_limits() {
        let mut controller = DriftController::new(DriftConfig::default());
        let ppm = controller.update(Some(100.0), None, 1920, 0.1);
        assert!((ppm - 2.0).abs() < 0.001, "slew-limited ppm {ppm}");
        for _ in 0..10 {
            controller.update(Some(100.0), None, 1920, 0.1);
        }
        assert!((controller.current_ppm() - 22.0).abs() < 0.01);
        for _ in 0..100 {
            controller.update(Some(100.0), None, 1920, 0.1);
        }
        assert!((controller.current_ppm() - 100.0).abs() < 0.01);

        let mut controller = DriftController::new(DriftConfig::default());
        for _ in 0..10 {
            controller.update(Some(0.25), None, 1920, 0.1);
        }
        assert_eq!(controller.current_ppm(), 0.0);

        let mut controller = DriftController::new(DriftConfig::default());
        for _ in 0..260 {
            controller.update(Some(10_000.0), None, 1920, 0.1);
        }
        assert_eq!(controller.current_ppm(), 500.0);
    }

    #[test]
    fn controller_fill_trim_has_the_right_sign() {
        // Low fill needs more output per input -> positive ratio offset.
        let mut low = DriftController::new(DriftConfig::default());
        let mut low_ppm = 0.0;
        for _ in 0..10 {
            low_ppm = low.update(None, Some(1_000), 1_920, 0.1);
        }
        assert!(low_ppm > 0.0, "low fill should stretch, got {low_ppm}");

        // High fill needs less output per input -> negative ratio offset.
        let mut high = DriftController::new(DriftConfig::default());
        let mut high_ppm = 0.0;
        for _ in 0..10 {
            high_ppm = high.update(None, Some(3_000), 1_920, 0.1);
        }
        assert!(high_ppm < 0.0, "high fill should compress, got {high_ppm}");
    }

    #[test]
    fn slip_corrector_stretches_and_compresses_with_ramped_slips() {
        let channels = 2;
        let ramp = 32;
        let frames = 96_000; // 2 s at 48 kHz
        let input: Vec<f32> = (0..frames)
            .flat_map(|frame| {
                let value =
                    (2.0 * std::f32::consts::PI * 1_000.0 * frame as f32 / 48_000.0).sin() * 0.8;
                [value, value]
            })
            .collect();

        for ppm in [200.0_f32, -200.0_f32] {
            let mut corrector = SlipCorrector::new(channels, ramp);
            let mut consumed = 0_usize;
            let mut produced = 0_usize;
            let mut output_all = Vec::new();
            let mut output = vec![0.0_f32; 480 * channels];
            while consumed < frames {
                let result = corrector.process(&input[consumed * channels..], &mut output, ppm);
                assert!(result.consumed_frames > 0 || result.produced_frames > 0);
                consumed += result.consumed_frames;
                produced += result.produced_frames;
                output_all.extend_from_slice(&output[..result.produced_frames * channels]);
            }
            assert_eq!(corrector.inserted() > 0, ppm > 0.0);
            assert_eq!(corrector.dropped() > 0, ppm < 0.0);
            let expected_slips = (frames as f64 * f64::from(ppm.abs()) * 1e-6).round() as u64;
            let actual_slips = corrector.inserted() + corrector.dropped();
            assert!(
                actual_slips.abs_diff(expected_slips) <= 1,
                "ppm {ppm}: {actual_slips} slips, expected {expected_slips}"
            );
            assert!(produced > 0);

            // Slips happen while faded to zero; every adjacent output sample
            // stays within the input's own slope plus the ramp step.
            let max_delta = output_all
                .chunks_exact(channels)
                .collect::<Vec<_>>()
                .windows(2)
                .map(|pair| (pair[1][0] - pair[0][0]).abs())
                .fold(0.0_f32, f32::max);
            let ambient_step = 2.0 * std::f32::consts::PI * 1_000.0 / 48_000.0 * 0.8;
            assert!(
                max_delta <= ambient_step + 0.8 / ramp as f32 + 1e-4,
                "ppm {ppm}: click-sized step {max_delta}"
            );
            // The fade reaches exact zero at each slip.
            let zero_frames = output_all
                .chunks_exact(channels)
                .filter(|frame| frame.iter().all(|sample| *sample == 0.0))
                .count();
            assert!(
                zero_frames as u64 >= actual_slips,
                "ppm {ppm}: expected at least one zero frame per slip"
            );
        }
    }

    #[test]
    fn two_hour_fast_forward_two_endpoints_hold_fill_without_accumulated_drift() {
        // Fast-forward 2 hours in 100 ms control steps. The source capture
        // clock is +30 ppm; the two endpoint clocks are +100 ppm and -75 ppm.
        const NOMINAL: f64 = 48_000.0;
        const SOURCE_PPM: f64 = 30.0;
        const TARGET_FILL: usize = 1_920;
        const CAPACITY: f64 = 8_192.0;
        const STEP_SECONDS: f64 = 0.1;
        const STEPS: usize = 72_000; // 7200 s
        let endpoint_ppms = [100.0_f64, -75.0_f64];

        struct EndpointSim {
            estimator: DriftEstimator,
            controller: DriftController,
            fill: f64,
            position_frames: f64,
            request_accum: f64,
            consume_accum: f64,
            clock_step: usize,
            underruns: u64,
            overruns: u64,
            min_fill: f64,
            max_fill: f64,
        }

        impl EndpointSim {
            fn new() -> Self {
                Self {
                    estimator: DriftEstimator::new(48_000),
                    controller: DriftController::new(DriftConfig::default()),
                    fill: f64::from(TARGET_FILL as u32),
                    position_frames: 0.0,
                    request_accum: 0.0,
                    consume_accum: 0.0,
                    clock_step: 0,
                    underruns: 0,
                    overruns: 0,
                    min_fill: f64::from(TARGET_FILL as u32),
                    max_fill: f64::from(TARGET_FILL as u32),
                }
            }

            fn step(&mut self, ppm: f64, produced: u64, tick: u64) {
                self.clock_step += 1;
                let rate = NOMINAL * (1.0 + ppm * 1e-6);
                self.position_frames += rate * STEP_SECONDS;
                let position = self.position_frames.floor() as u64;
                let timestamp =
                    self.clock_step as u64 * (STEP_SECONDS * QPC_100NS_PER_SECOND as f64) as u64;
                debug_assert_eq!(timestamp, self.clock_step as u64 * 1_000_000);
                let estimate = self.estimator.add_sample(position, timestamp);
                debug_assert!(tick > 0);

                // The render endpoint requests internal frames at its clock
                // rate; the output source's resampling ratio converts that to
                // source frames pulled from the ring.
                self.request_accum += rate * STEP_SECONDS;
                let requested = self.request_accum.floor();
                self.request_accum -= requested;

                self.fill += produced as f64;
                if self.fill > CAPACITY {
                    self.overruns += 1;
                    self.fill = CAPACITY;
                }

                // Apply the controller before consuming this block's frames.
                let ratio = 1.0 + f64::from(self.controller.current_ppm()) * 1e-6;
                self.consume_accum += requested / ratio;
                let consumed = self.consume_accum.floor();
                self.consume_accum -= consumed;
                if self.fill >= consumed {
                    self.fill -= consumed;
                } else {
                    self.underruns += 1;
                    self.fill = 0.0;
                }

                let fill_int = self.fill.round() as usize;
                self.controller
                    .update(estimate, Some(fill_int), TARGET_FILL, STEP_SECONDS as f32);
                self.min_fill = self.min_fill.min(self.fill);
                self.max_fill = self.max_fill.max(self.fill);
            }
        }

        let mut endpoints: Vec<EndpointSim> =
            endpoint_ppms.iter().map(|_| EndpointSim::new()).collect();
        let mut source_accum = 0.0_f64;
        let mut tick = 0_u64;

        for _ in 0..STEPS {
            tick += 1;
            source_accum += NOMINAL * (1.0 + SOURCE_PPM * 1e-6) * STEP_SECONDS;
            let produced = source_accum.floor();
            source_accum -= produced;
            let produced = produced as u64;
            for (endpoint, ppm) in endpoints.iter_mut().zip(endpoint_ppms) {
                endpoint.step(ppm, produced, tick);
            }
        }

        for (endpoint, ppm) in endpoints.iter().zip(endpoint_ppms) {
            assert_eq!(endpoint.underruns, 0, "endpoint {ppm} underran");
            assert_eq!(endpoint.overruns, 0, "endpoint {ppm} overflowed");
            assert!(
                qual_remaining(endpoint.fill, TARGET_FILL) <= 64.0,
                "endpoint {ppm}: final fill {} drifted from {TARGET_FILL}",
                endpoint.fill
            );
            assert!(
                endpoint.min_fill >= 0.0 && endpoint.max_fill <= CAPACITY,
                "endpoint {ppm}: fill excursion {}..{}",
                endpoint.min_fill,
                endpoint.max_fill
            );
            let estimate = endpoint.estimator.estimate_ppm().expect("estimate");
            assert!(
                (f64::from(estimate) - ppm).abs() < 5.0,
                "endpoint {ppm}: estimate {estimate}"
            );
            let expected_ratio =
                ((1.0 + ppm * 1e-6) / (1.0 + SOURCE_PPM * 1e-6) - 1.0) * 1_000_000.0;
            assert!(
                (f64::from(endpoint.controller.current_ppm()) - expected_ratio).abs() < 10.0,
                "endpoint {ppm}: ratio {} expected {expected_ratio}",
                endpoint.controller.current_ppm()
            );
        }
    }

    fn qual_remaining(fill: f64, target: usize) -> f64 {
        (fill - target as f64).abs()
    }
}
