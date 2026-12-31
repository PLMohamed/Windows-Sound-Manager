//! Streaming sample-rate conversion for the fallback path.
//!
//! WASAPI autoconversion (`AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM` with
//! `AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY`) is always attempted first. When an
//! endpoint rejects it, [`crate::render`] falls back to the endpoint mix format
//! and converts in-process with [`Resampler`].
//!
//! The converter is a fixed-capacity streaming resampler using 4-point cubic
//! Hermite (Catmull-Rom) interpolation. Cubic interpolation was chosen over a
//! windowed sinc because its CPU cost is bounded (a few multiplies per sample
//! per channel), its latency is fixed at two input frames of lookahead, and it
//! needs no coefficient table. It is a fallback, not an audiophile offline
//! resampler: images above the source Nyquist are only attenuated by the cubic
//! kernel. Every operation after construction is allocation-free, lock-free,
//! and does not log, so `process` may run on an audio thread.

use crate::error::AudioError;

/// Default input FIFO capacity in frames (about 170 ms at 48 kHz).
const DEFAULT_CAPACITY_FRAMES: usize = 8_192;

/// Fixed-point scale for the selectable output/input ratio adjustment.
const RATIO_SCALE: i64 = 1_000_000;

/// Bounds for [`Resampler::set_ratio_offset_ppm`] (about ±10%).
const MAX_RATIO_OFFSET_PPM: i32 = 100_000;

/// Counters for one [`Resampler`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ResampleStats {
    /// Input frames accepted into the FIFO since construction.
    pub input_frames: u64,
    /// Output frames produced since construction.
    pub output_frames: u64,
    /// Input frames dropped because the FIFO was full.
    pub dropped_frames: u64,
}

/// Fixed-capacity streaming sample-rate converter for interleaved `f32` frames.
///
/// Call [`Resampler::process`] with the next input chunk and an output slice;
/// it buffers whatever cannot be emitted yet and keeps the samples needed for
/// interpolation history. Output capacity can be smaller than the converted
/// chunk: unconsumed input stays buffered for the next call. The input FIFO is
/// bounded; when the caller pushes more than it can hold, the newest frames are
/// dropped and counted in [`ResampleStats::dropped_frames`] rather than
/// allocating. Size the capacity for the largest chunk plus lookahead.
#[derive(Debug)]
pub struct Resampler {
    input_rate: u32,
    output_rate: u32,
    channels: usize,
    passthrough: bool,
    /// Adjustment to the output/input ratio in parts per million. Positive
    /// values produce slightly more output frames per input frame.
    ratio_offset_ppm: i32,
    buffer: Box<[f32]>,
    capacity_frames: usize,
    len_frames: usize,
    /// Position of the next output frame in units of
    /// `1 / (output_rate * RATIO_SCALE)` input frames, relative to the first
    /// buffered frame. Integer units keep the phase exact over arbitrarily
    /// long runs and across ratio changes.
    phase_units: u128,
    input_frames: u64,
    output_frames: u64,
    dropped_frames: u64,
}

impl Resampler {
    /// Creates a resampler with the default FIFO capacity.
    pub fn new(input_rate: u32, output_rate: u32, channels: u16) -> Result<Self, AudioError> {
        Self::with_capacity(input_rate, output_rate, channels, DEFAULT_CAPACITY_FRAMES)
    }

    /// Creates a resampler whose input FIFO holds at least `capacity_frames`.
    pub fn with_capacity(
        input_rate: u32,
        output_rate: u32,
        channels: u16,
        capacity_frames: usize,
    ) -> Result<Self, AudioError> {
        if input_rate == 0 || output_rate == 0 {
            return Err(AudioError::InvalidConfig(
                "resampler sample rates must be positive",
            ));
        }
        if channels == 0 {
            return Err(AudioError::InvalidConfig(
                "resampler channel count must be positive",
            ));
        }
        if capacity_frames == 0 {
            return Err(AudioError::InvalidConfig(
                "resampler capacity must be positive",
            ));
        }
        let channels = usize::from(channels);
        let sample_capacity =
            capacity_frames
                .checked_mul(channels)
                .ok_or(AudioError::InvalidConfig(
                    "resampler capacity overflows sample count",
                ))?;
        Ok(Self {
            input_rate,
            output_rate,
            channels,
            passthrough: input_rate == output_rate,
            ratio_offset_ppm: 0,
            buffer: vec![0.0; sample_capacity].into_boxed_slice(),
            capacity_frames,
            len_frames: 0,
            phase_units: 0,
            input_frames: 0,
            output_frames: 0,
            dropped_frames: 0,
        })
    }

    /// Creates a resampler that always interpolates, even when the input and
    /// output rates match.
    ///
    /// Drift correction uses this so changing [`Self::set_ratio_offset_ppm`]
    /// from zero during playback never switches algorithms or inserts a
    /// discontinuity. The lookahead is the same as any other interpolated
    /// conversion (see [`Self::latency_frames`]).
    pub fn with_ratio_control(
        input_rate: u32,
        output_rate: u32,
        channels: u16,
        capacity_frames: usize,
    ) -> Result<Self, AudioError> {
        let mut resampler =
            Self::with_capacity(input_rate, output_rate, channels, capacity_frames)?;
        resampler.passthrough = false;
        Ok(resampler)
    }

    /// Input sample rate in Hz.
    #[must_use]
    pub const fn input_rate(&self) -> u32 {
        self.input_rate
    }

    /// Output sample rate in Hz.
    #[must_use]
    pub const fn output_rate(&self) -> u32 {
        self.output_rate
    }

    /// Number of interleaved channels per frame.
    #[must_use]
    pub const fn channels(&self) -> usize {
        self.channels
    }

    /// True when input and output rates match, the ratio offset is zero, and
    /// `process` copies frames bit-exactly.
    #[must_use]
    pub const fn is_passthrough(&self) -> bool {
        self.passthrough
    }

    /// Current output/input ratio adjustment in parts per million.
    #[must_use]
    pub const fn ratio_offset_ppm(&self) -> i32 {
        self.ratio_offset_ppm
    }

    /// Sets the output/input ratio adjustment in parts per million.
    ///
    /// A positive value makes the converter emit `1 + ppm / 1_000_000` output
    /// frames per input frame (stretching the signal slightly down in pitch);
    /// a negative value consumes slightly more input per output. The phase is
    /// preserved across calls, so the ratio can be slewed gradually on the
    /// audio path without clicks. A non-zero offset permanently leaves
    /// bit-exact passthrough mode; use [`Self::with_ratio_control`] at stream
    /// start when the ratio may change later.
    pub fn set_ratio_offset_ppm(&mut self, ppm: i32) {
        let ppm = ppm.clamp(-MAX_RATIO_OFFSET_PPM, MAX_RATIO_OFFSET_PPM);
        if ppm != 0 {
            self.passthrough = false;
        }
        self.ratio_offset_ppm = ppm;
    }

    /// Fixed denominator for `phase_units`: input frames are scaled by
    /// `output_rate * RATIO_SCALE` and stay comparable when the ratio moves.
    fn phase_denominator(&self) -> u128 {
        u128::from(self.output_rate) * RATIO_SCALE as u128
    }

    /// Input-frame advance per output frame in `phase_units`, including the
    /// current ratio offset. Integer division error is below
    /// `1 / (output_rate * RATIO_SCALE)` input frames per output frame.
    fn phase_increment(&self) -> u128 {
        let numerator = u128::from(self.input_rate) * RATIO_SCALE as u128 * RATIO_SCALE as u128;
        let denominator = (RATIO_SCALE + i64::from(self.ratio_offset_ppm)) as u128;
        numerator / denominator
    }

    /// Algorithmic latency of the converter in output frames.
    ///
    /// Resampling needs two input frames of lookahead before the interpolated
    /// frame at a position can be computed, so the reported latency covers the
    /// time to collect them. A passthrough converter has zero latency.
    #[must_use]
    pub fn latency_frames(&self) -> usize {
        if self.passthrough {
            return 0;
        }
        let frames = (2_u64 * u64::from(self.output_rate)).div_ceil(u64::from(self.input_rate));
        usize::try_from(frames).unwrap_or(usize::MAX)
    }

    /// Maximum number of frames the input FIFO can hold.
    #[must_use]
    pub const fn capacity_frames(&self) -> usize {
        self.capacity_frames
    }

    /// Frames currently buffered inside the resampler.
    #[must_use]
    pub const fn buffered_frames(&self) -> usize {
        self.len_frames
    }

    /// Number of output frames `output_frames` would require from the source.
    ///
    /// Useful for sizing source reads when the resampler runs on a render
    /// thread where the output buffer size is fixed.
    #[must_use]
    pub fn input_frames_for_output(&self, output_frames: usize) -> usize {
        if output_frames == 0 {
            return 0;
        }
        if self.passthrough {
            return output_frames;
        }
        let last = self.phase_increment() * (output_frames as u128 - 1);
        let last_index = last / self.phase_denominator();
        let frames = last_index + 3;
        usize::try_from(frames).unwrap_or(usize::MAX)
    }

    /// Number of new input frames needed to produce up to `output_frames`
    /// output frames from the current buffered state.
    ///
    /// This accounts for frames already buffered and the interpolation
    /// lookahead, so a render loop can request exactly the source frames it
    /// needs without overfeeding the FIFO.
    #[must_use]
    pub fn input_frames_to_produce(&self, output_frames: usize) -> usize {
        if output_frames == 0 {
            return 0;
        }
        if self.passthrough {
            return output_frames.saturating_sub(self.len_frames);
        }
        let last = self.phase_units + self.phase_increment() * (output_frames as u128 - 1);
        let last_index = last / self.phase_denominator();
        let required = usize::try_from(last_index + 3).unwrap_or(usize::MAX);
        required.saturating_sub(self.len_frames)
    }

    /// Converts `input` and writes as many whole frames as fit in `output`.
    ///
    /// `input` and `output` hold interleaved frames with [`Self::channels`]
    /// channels; trailing partial frames are ignored. Returns the number of
    /// output frames written. Input frames that do not fit in the FIFO are
    /// dropped and counted in [`ResampleStats::dropped_frames`].
    ///
    /// Runs on the audio thread: no allocation, locks, logging, or panics.
    pub fn process(&mut self, input: &[f32], output: &mut [f32]) -> usize {
        self.push(input);
        let output_capacity = output.len() / self.channels;
        if output_capacity == 0 {
            return 0;
        }

        let written = if self.passthrough {
            self.process_passthrough(output, output_capacity)
        } else {
            self.process_interpolated(output, output_capacity)
        };
        self.output_frames = self.output_frames.wrapping_add(written as u64);
        if !self.passthrough {
            self.discard_consumed_history();
        }
        written
    }

    /// Current counters.
    #[must_use]
    pub const fn stats(&self) -> ResampleStats {
        ResampleStats {
            input_frames: self.input_frames,
            output_frames: self.output_frames,
            dropped_frames: self.dropped_frames,
        }
    }

    /// Number of input frames dropped because the FIFO was full.
    #[must_use]
    pub const fn dropped_frames(&self) -> u64 {
        self.dropped_frames
    }

    fn push(&mut self, input: &[f32]) {
        let channels = self.channels;
        let offered = input.len() / channels;
        if offered == 0 {
            return;
        }
        let free = self.capacity_frames - self.len_frames;
        let accepted = offered.min(free);
        if accepted > 0 {
            let start = self.len_frames * channels;
            let count = accepted * channels;
            self.buffer[start..start + count].copy_from_slice(&input[..count]);
            self.len_frames += accepted;
            self.input_frames = self.input_frames.wrapping_add(accepted as u64);
        }
        let dropped = offered - accepted;
        if dropped > 0 {
            self.dropped_frames = self.dropped_frames.wrapping_add(dropped as u64);
        }
    }

    fn process_passthrough(&mut self, output: &mut [f32], output_capacity: usize) -> usize {
        let frames = output_capacity.min(self.len_frames);
        let samples = frames * self.channels;
        output[..samples].copy_from_slice(&self.buffer[..samples]);
        self.remove_prefix(frames);
        frames
    }

    fn process_interpolated(&mut self, output: &mut [f32], output_capacity: usize) -> usize {
        let denominator = self.phase_denominator();
        let increment = self.phase_increment();
        let channels = self.channels;
        let mut written = 0;

        while written < output_capacity {
            let base_u64 = self.phase_units / denominator;
            let Ok(base) = usize::try_from(base_u64) else {
                break;
            };
            let Some(last_needed) = base.checked_add(2) else {
                break;
            };
            if last_needed >= self.len_frames {
                break;
            }

            let remainder = self.phase_units % denominator;
            let fraction = (remainder as f64 / denominator as f64) as f32;
            for channel in 0..channels {
                let p1 = self.buffer[base * channels + channel];
                let p2 = self.buffer[(base + 1) * channels + channel];
                let p3 = self.buffer[(base + 2) * channels + channel];
                let p0 = if base == 0 {
                    0.0
                } else {
                    self.buffer[(base - 1) * channels + channel]
                };
                output[written * channels + channel] = cubic_hermite(p0, p1, p2, p3, fraction);
            }

            written += 1;
            self.phase_units += increment;
        }

        written
    }

    /// Drops frames that no future output needs, keeping one frame of history
    /// before the next interpolation position.
    fn discard_consumed_history(&mut self) {
        let denominator = self.phase_denominator();
        let base = (self.phase_units / denominator)
            .try_into()
            .unwrap_or(usize::MAX);
        let keep_from = base.saturating_sub(1).min(self.len_frames);
        if keep_from == 0 {
            return;
        }
        self.remove_prefix(keep_from);
        self.phase_units -= keep_from as u128 * denominator;
    }

    fn remove_prefix(&mut self, frames: usize) {
        if frames == 0 {
            return;
        }
        let channels = self.channels;
        let drop_samples = frames * channels;
        let keep_samples = (self.len_frames - frames) * channels;
        if keep_samples > 0 {
            self.buffer
                .copy_within(drop_samples..drop_samples + keep_samples, 0);
        }
        self.len_frames -= frames;
    }
}

/// 4-point cubic Hermite interpolation between `p1` (t = 0) and `p2` (t = 1).
fn cubic_hermite(p0: f32, p1: f32, p2: f32, p3: f32, t: f32) -> f32 {
    let a = -0.5 * p0 + 1.5 * p1 - 1.5 * p2 + 0.5 * p3;
    let b = p0 - 2.5 * p1 + 2.0 * p2 - 0.5 * p3;
    let c = -0.5 * p0 + 0.5 * p2;
    ((a * t + b) * t + c) * t + p1
}

#[cfg(test)]
mod tests {
    use super::{Resampler, cubic_hermite};
    use crate::error::AudioError;

    fn stereo_sine(input_rate: u32, frequency: f32, frames: usize) -> Vec<f32> {
        let mut samples = Vec::with_capacity(frames * 2);
        for frame in 0..frames {
            let time = frame as f32 / input_rate as f32;
            let value = (2.0 * std::f32::consts::PI * frequency * time).sin();
            samples.push(value);
            samples.push(value);
        }
        samples
    }

    fn run_in_chunks(
        resampler: &mut Resampler,
        input: &[f32],
        chunk_frames: usize,
        output_capacity_frames: usize,
    ) -> Vec<f32> {
        let channels = resampler.channels();
        let mut collected = Vec::new();
        let mut output = vec![0.0_f32; output_capacity_frames * channels];
        for chunk in input.chunks(chunk_frames * channels) {
            let written = resampler.process(chunk, &mut output);
            collected.extend_from_slice(&output[..written * channels]);
        }
        collected
    }

    fn estimate_frequency(stereo: &[f32], sample_rate: u32) -> f32 {
        let frames = stereo.len() / 2;
        let mut previous = stereo[0];
        let mut first_cross = None;
        let mut last_cross = 0.0_f32;
        let mut crossings = 0_usize;
        for frame in 1..frames {
            let current = stereo[frame * 2];
            if previous < 0.0 && current >= 0.0 {
                let fraction = -previous / (current - previous);
                let position = frame as f32 - 1.0 + fraction;
                if first_cross.is_none() {
                    first_cross = Some(position);
                }
                last_cross = position;
                crossings += 1;
            }
            previous = current;
        }
        assert!(crossings >= 2, "not enough zero crossings");
        let first = first_cross.expect("first crossing recorded");
        (crossings as f32 - 1.0) * sample_rate as f32 / (last_cross - first)
    }

    #[test]
    fn rejects_invalid_configuration() {
        assert!(matches!(
            Resampler::new(0, 48_000, 2),
            Err(AudioError::InvalidConfig(_))
        ));
        assert!(matches!(
            Resampler::new(48_000, 0, 2),
            Err(AudioError::InvalidConfig(_))
        ));
        assert!(matches!(
            Resampler::new(48_000, 48_000, 0),
            Err(AudioError::InvalidConfig(_))
        ));
        assert!(matches!(
            Resampler::with_capacity(48_000, 48_000, 2, 0),
            Err(AudioError::InvalidConfig(_))
        ));
    }

    #[test]
    fn equal_rates_are_bit_exact_passthrough() {
        let mut resampler = Resampler::new(48_000, 48_000, 2).expect("valid resampler");
        assert!(resampler.is_passthrough());
        assert_eq!(resampler.latency_frames(), 0);

        let input: Vec<f32> = (0..256).map(|index| index as f32 * 0.03125).collect();
        let output = run_in_chunks(&mut resampler, &input, 37, 64);
        assert_eq!(output, input);
        assert_eq!(resampler.dropped_frames(), 0);
        assert_eq!(resampler.stats().input_frames, 128);
        assert_eq!(resampler.stats().output_frames, 128);
        assert_eq!(resampler.buffered_frames(), 0);
    }

    #[test]
    fn forty_four_point_one_to_forty_eight_preserves_pitch() {
        let input = stereo_sine(44_100, 1_000.0, 44_100);
        let mut resampler = Resampler::new(44_100, 48_000, 2).expect("valid resampler");
        let output = run_in_chunks(&mut resampler, &input, 1_024, 2_048);

        let output_frames = output.len() / 2;
        assert!(
            (47_980..=48_000).contains(&output_frames),
            "unexpected output frame count {output_frames}"
        );

        let start = 4_000;
        let end = output_frames - 4_000;
        let frequency = estimate_frequency(&output[start * 2..end * 2], 48_000);
        assert!(
            (frequency - 1_000.0).abs() < 2.0,
            "pitch shifted: {frequency} Hz"
        );

        // The sine amplitude survives the conversion (RMS of a unit sine is
        // 1/sqrt(2)).
        let mid = &output[start * 2..end * 2];
        let power: f32 = mid
            .iter()
            .step_by(2)
            .map(|sample| sample * sample)
            .sum::<f32>()
            / (mid.len() / 2) as f32;
        let rms = power.sqrt();
        assert!((rms - std::f32::consts::FRAC_1_SQRT_2).abs() < 0.01);
    }

    #[test]
    fn forty_eight_to_forty_four_point_one_preserves_pitch() {
        let input = stereo_sine(48_000, 1_000.0, 48_000);
        let mut resampler = Resampler::new(48_000, 44_100, 2).expect("valid resampler");
        let output = run_in_chunks(&mut resampler, &input, 1_024, 2_048);

        let output_frames = output.len() / 2;
        assert!(
            (44_080..=44_100).contains(&output_frames),
            "unexpected output frame count {output_frames}"
        );
        let start = 4_000;
        let end = output_frames - 4_000;
        let frequency = estimate_frequency(&output[start * 2..end * 2], 44_100);
        assert!(
            (frequency - 1_000.0).abs() < 2.0,
            "pitch shifted: {frequency} Hz"
        );
    }

    #[test]
    fn chunking_does_not_change_the_output() {
        let input = stereo_sine(44_100, 440.0, 4_096);

        let mut whole = Resampler::new(44_100, 48_000, 2).expect("valid resampler");
        let mut whole_output = vec![0.0_f32; 5_000 * 2];
        let whole_frames = whole.process(&input, &mut whole_output);
        let whole_output = &whole_output[..whole_frames * 2];

        let mut chunked = Resampler::new(44_100, 48_000, 2).expect("valid resampler");
        let chunked_output = run_in_chunks(&mut chunked, &input, 128, 512);

        let common = whole_output.len().min(chunked_output.len());
        if let Some(index) = (0..common).find(|&index| whole_output[index] != chunked_output[index])
        {
            panic!(
                "mismatch at sample {index} (frame {}): whole={} chunked={} lengths {} vs {}",
                index / 2,
                whole_output[index],
                chunked_output[index],
                whole_output.len(),
                chunked_output.len()
            );
        }
        assert_eq!(whole_output.len(), chunked_output.len());
        assert_eq!(whole.stats().output_frames, chunked.stats().output_frames);
    }

    #[test]
    fn stereo_channels_stay_separate() {
        let frames = 8_192;
        let mut input = Vec::with_capacity(frames * 2);
        for frame in 0..frames {
            let value = (2.0 * std::f32::consts::PI * 1_000.0 * frame as f32 / 44_100.0).sin();
            input.push(value);
            input.push(0.0);
        }
        let mut resampler = Resampler::new(44_100, 48_000, 2).expect("valid resampler");
        let output = run_in_chunks(&mut resampler, &input, 512, 1_024);
        assert!(output.len() >= 2_000);
        assert!(
            output
                .iter()
                .skip(1)
                .step_by(2)
                .all(|sample| *sample == 0.0)
        );
        assert!(output.iter().step_by(2).any(|sample| sample.abs() > 0.5));
    }

    #[test]
    fn impulse_stays_bounded_and_lands_at_the_expected_time() {
        let frames = 2_048;
        let mut input = vec![0.0_f32; frames * 2];
        input[1_000 * 2] = 1.0;
        input[1_000 * 2 + 1] = 1.0;

        let mut resampler = Resampler::new(44_100, 48_000, 2).expect("valid resampler");
        let output = run_in_chunks(&mut resampler, &input, 256, 512);

        let expected_frame = 1_000.0_f32 * 48_000.0 / 44_100.0;
        let (peak_frame, peak) = output
            .as_chunks::<2>()
            .0
            .iter()
            .enumerate()
            .map(|(frame, pair)| (frame, pair[0].abs()))
            .fold((0_usize, 0.0_f32), |best, candidate| {
                if candidate.1 > best.1 {
                    candidate
                } else {
                    best
                }
            });
        assert!(
            (peak_frame as f32 - expected_frame).abs() <= 2.0,
            "impulse peaked at {peak_frame}, expected near {expected_frame}"
        );
        // Cubic interpolation can overshoot an impulse slightly but never
        // beyond a few percent; the engine's limiter covers the rest.
        assert!(peak <= 1.05, "impulse overshoot {peak}");
        assert!(output.iter().all(|sample| sample.abs() <= 1.05));
    }

    #[test]
    fn cubic_hermite_hits_endpoints_and_midpoint() {
        assert!((cubic_hermite(0.0, 0.25, -0.5, 1.0, 0.0) - 0.25).abs() < 1e-6);
        assert!((cubic_hermite(0.0, 0.25, -0.5, 1.0, 1.0) + 0.5).abs() < 1e-6);
        // Straight line stays a straight line.
        for step in 0..=10 {
            let t = step as f32 / 10.0;
            assert!((cubic_hermite(0.0, 0.5, 1.0, 1.5, t) - (0.5 + 0.5 * t)).abs() < 1e-5);
        }
    }

    #[test]
    fn overflow_drops_newest_frames_and_counts_them() {
        let mut resampler =
            Resampler::with_capacity(48_000, 48_000, 2, 4).expect("valid resampler");
        let input = vec![0.25_f32; 10 * 2];
        let mut output = vec![0.0_f32; 10 * 2];
        let written = resampler.process(&input, &mut output);
        // Four frames fit in the FIFO; six are dropped; passthrough copies all
        // four buffered frames into the output.
        assert_eq!(written, 4);
        assert_eq!(resampler.dropped_frames(), 6);
        assert_eq!(resampler.stats().input_frames, 4);
        assert_eq!(resampler.stats().output_frames, 4);
    }

    #[test]
    fn latency_and_frame_estimation_are_exact() {
        let up = Resampler::new(44_100, 48_000, 2).expect("valid resampler");
        let latency = up.latency_frames();
        assert_eq!(latency, 3);
        let down = Resampler::new(48_000, 44_100, 2).expect("valid resampler");
        let latency = down.latency_frames();
        assert_eq!(latency, 2);

        // 480 output frames starting at phase 0 need frames 0..=442.
        assert_eq!(up.input_frames_for_output(480), 443);
        assert_eq!(up.input_frames_to_produce(480), 443);
        assert_eq!(up.input_frames_to_produce(0), 0);
    }

    #[test]
    fn render_style_feeding_never_drops_and_stays_bounded() {
        let total_frames = 44_100;
        let input = stereo_sine(44_100, 1_000.0, total_frames);
        let mut resampler =
            Resampler::with_capacity(44_100, 48_000, 2, 1_024).expect("valid resampler");
        let mut output = vec![0.0_f32; 480 * 2];
        let mut cursor = 0_usize;
        let mut produced_total = 0_usize;

        while cursor < total_frames {
            let needed = resampler
                .input_frames_to_produce(480)
                .min(total_frames - cursor);
            let chunk = &input[cursor * 2..(cursor + needed) * 2];
            let written = resampler.process(chunk, &mut output);
            cursor += needed;
            produced_total += written;
            assert_eq!(resampler.dropped_frames(), 0);
            assert!(
                resampler.buffered_frames() <= 3,
                "FIFO grew to {} frames",
                resampler.buffered_frames()
            );
            if cursor > 1_024 && cursor < total_frames {
                assert_eq!(written, 480);
            }
        }
        assert!((47_900..=48_000).contains(&produced_total));
    }

    #[test]
    fn partial_output_keeps_the_rest_buffered() {
        let input: Vec<f32> = (0..64)
            .flat_map(|frame| [frame as f32, -(frame as f32)])
            .collect();
        let mut resampler = Resampler::new(44_100, 48_000, 2).expect("valid resampler");
        let mut output = [0.0_f32; 20];

        let first = resampler.process(&input, &mut output);
        assert_eq!(first, 10);
        assert!(resampler.buffered_frames() > 0);

        let second = resampler.process(&[], &mut output);
        assert!(second > 0);
        assert_eq!(resampler.dropped_frames(), 0);
    }

    #[test]
    fn ratio_control_interpolates_even_at_equal_rates() {
        let mut resampler =
            Resampler::with_ratio_control(48_000, 48_000, 2, 64).expect("valid resampler");
        assert!(!resampler.is_passthrough());
        assert_eq!(resampler.latency_frames(), 2);

        let input: Vec<f32> = (0..10)
            .flat_map(|frame| [frame as f32, -(frame as f32)])
            .collect();
        let mut output = vec![0.0_f32; 20 * 2];
        let written = resampler.process(&input, &mut output);
        assert_eq!(written, 8);
        for frame in 0..written {
            assert_eq!(output[frame * 2], frame as f32);
            assert_eq!(output[frame * 2 + 1], -(frame as f32));
        }
        assert!(!resampler.is_passthrough());
    }

    #[test]
    fn ratio_offset_stretches_and_compresses_output_without_drift() {
        const INPUT_FRAMES: usize = 20_000;
        for ppm in [100_i32, -100_i32] {
            let mut resampler = Resampler::with_ratio_control(48_000, 48_000, 2, INPUT_FRAMES + 64)
                .expect("valid resampler");
            resampler.set_ratio_offset_ppm(ppm);
            assert_eq!(resampler.ratio_offset_ppm(), ppm);

            let input = vec![0.25_f32; INPUT_FRAMES * 2];
            let capacity = INPUT_FRAMES + 256;
            let mut output = vec![0.0_f32; capacity * 2];
            let written = resampler.process(&input, &mut output);
            let expected = (INPUT_FRAMES as f64) * (1.0 + f64::from(ppm) / 1_000_000.0);
            // Two frames of interpolation lookahead remain buffered.
            assert!(
                (written as f64 - expected).abs() <= 4.0,
                "ppm {ppm}: wrote {written}, expected about {expected}"
            );
            assert_eq!(resampler.dropped_frames(), 0);
        }
    }

    #[test]
    fn changing_ratio_mid_stream_keeps_the_signal_continuous() {
        let mut resampler =
            Resampler::with_ratio_control(48_000, 48_000, 2, 256).expect("valid resampler");
        let input = vec![0.5_f32; 512 * 2];
        let mut output = vec![0.0_f32; 128 * 2];

        let first = resampler.process(&input[..256 * 2], &mut output);
        assert!(first > 0);
        assert!(output[..first * 2].iter().all(|sample| *sample == 0.5));

        resampler.set_ratio_offset_ppm(500);
        let second = resampler.process(&input[256 * 2..384 * 2], &mut output);
        assert!(second > 0);
        assert!(output[..second * 2].iter().all(|sample| *sample == 0.5));

        resampler.set_ratio_offset_ppm(-500);
        let third = resampler.process(&input[384 * 2..512 * 2], &mut output);
        assert!(third > 0);
        assert!(output[..third * 2].iter().all(|sample| *sample == 0.5));
    }

    #[test]
    fn ratio_offset_is_clamped_and_non_zero_leaves_passthrough() {
        let mut resampler = Resampler::new(48_000, 48_000, 2).expect("valid resampler");
        assert!(resampler.is_passthrough());
        resampler.set_ratio_offset_ppm(200_000);
        assert_eq!(resampler.ratio_offset_ppm(), 100_000);
        assert!(!resampler.is_passthrough());
        resampler.set_ratio_offset_ppm(-200_000);
        assert_eq!(resampler.ratio_offset_ppm(), -100_000);
        resampler.set_ratio_offset_ppm(0);
        assert_eq!(resampler.ratio_offset_ppm(), 0);
        assert!(!resampler.is_passthrough());
    }
}
