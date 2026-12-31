//! Pure mixing primitives.
//!
//! Everything here is allocation-free on the mixing path so it can run on the
//! audio thread. The real-time engine feeds interleaved stereo `f32` frames
//! into these functions and per-output [`MixBus`] buffers.

use crate::format::INTERNAL_CHANNELS;

/// Default ramp length for a full-scale gain change at the internal rate
/// (about 5 ms at 48 kHz), long enough to avoid clicks on gain changes.
pub const DEFAULT_GAIN_RAMP_FRAMES: usize = 240;

/// Adds `input` into `output` with a linear gain.
///
/// Returns `false` when the buffers have different lengths; in that case
/// nothing is written.
pub fn mix_into(output: &mut [f32], input: &[f32], gain: f32) -> bool {
    if output.len() != input.len() {
        return false;
    }

    if gain == 0.0 {
        return true;
    }

    for (destination, sample) in output.iter_mut().zip(input) {
        *destination += sample * gain;
    }

    true
}

/// Adds interleaved stereo `input` into `output` using a per-frame gain ramp.
///
/// The ramp advances once per stereo frame so both channels receive the same
/// gain. Returns `false` when the buffers have different lengths or are not
/// whole stereo frames; in that case neither buffer nor ramp is touched.
pub fn mix_into_ramped(output: &mut [f32], input: &[f32], ramp: &mut GainRamp) -> bool {
    if output.len() != input.len() || !output.len().is_multiple_of(stereo_channels()) {
        return false;
    }

    let (output_frames, _) = output.as_chunks_mut::<2>();
    let (input_frames, _) = input.as_chunks::<2>();
    for (destination, source) in output_frames.iter_mut().zip(input_frames) {
        let gain = ramp.next_gain();
        destination[0] += source[0] * gain;
        destination[1] += source[1] * gain;
    }

    true
}

/// Applies a gain to an interleaved buffer in place.
pub fn apply_gain(buffer: &mut [f32], gain: f32) {
    if gain == 1.0 {
        return;
    }
    for sample in buffer {
        *sample *= gain;
    }
}

/// Applies a per-frame gain ramp to an interleaved stereo buffer in place.
///
/// Returns `false` when `buffer` is not whole stereo frames; in that case
/// neither the buffer nor the ramp is touched.
pub fn apply_ramped_gain(buffer: &mut [f32], ramp: &mut GainRamp) -> bool {
    if !buffer.len().is_multiple_of(stereo_channels()) {
        return false;
    }

    let (frames, _) = buffer.as_chunks_mut::<2>();
    for frame in frames {
        let gain = ramp.next_gain();
        frame[0] *= gain;
        frame[1] *= gain;
    }

    true
}

/// Soft-clips a sample into `-1.0..=1.0` with a cubic knee above 0.8.
#[must_use]
pub fn soft_limit(sample: f32) -> f32 {
    const KNEE: f32 = 0.8;
    let magnitude = sample.abs();
    if magnitude <= KNEE {
        sample
    } else {
        let excess = magnitude - KNEE;
        let compressed = (KNEE + excess / (1.0 + excess * 4.0)).min(1.0);
        compressed.copysign(sample)
    }
}

/// Advances a per-sample gain ramp by `step`, clamped at the target.
#[must_use]
pub fn ramp_gain(current: f32, target: f32, step: f32) -> f32 {
    // Allow a hair of floating-point slack so repeated additions of `step`
    // settle on the exact target frame count instead of overshooting by one.
    if (current - target).abs() <= step * (1.0 + 1e-5) + f32::EPSILON {
        target
    } else if current < target {
        current + step
    } else {
        current - step
    }
}

/// Soft-limits and hard-clamps every sample of a finished mix buffer.
///
/// Non-finite samples are replaced with silence so a single bad arithmetic
/// result cannot poison the render path.
pub fn limit_and_clamp(buffer: &mut [f32]) {
    for sample in buffer {
        *sample = if sample.is_finite() {
            soft_limit(*sample).clamp(-1.0, 1.0)
        } else {
            0.0
        };
    }
}

/// Click-free gain ramp with a bounded maximum change per stereo frame.
///
/// The ramp owns the smoothed gain used by one route or one output. Changes
/// to [`GainRamp::set_target`] take effect from the current value, so changing
/// gain rapidly never produces a step discontinuity. Mute is represented by a
/// target of `0.0` with the underlying value preserved by the caller.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GainRamp {
    // f64 accumulation keeps long ramps exact enough to settle on the target
    // frame count without an extra step from rounding drift.
    current: f64,
    target: f64,
    max_step: f64,
}

impl GainRamp {
    /// Creates a settled ramp at `initial`.
    ///
    /// `ramp_frames` is the number of stereo frames a full-scale change takes;
    /// values below one are treated as one. Gains are clamped to `0.0..=1.0`.
    #[must_use]
    pub fn new(initial: f32, ramp_frames: usize) -> Self {
        let initial = f64::from(sanitize_gain(initial));
        Self {
            current: initial,
            target: initial,
            max_step: 1.0 / ramp_frames.max(1) as f64,
        }
    }

    /// Creates a settled ramp using [`DEFAULT_GAIN_RAMP_FRAMES`].
    #[must_use]
    pub fn with_default_ramp(initial: f32) -> Self {
        Self::new(initial, DEFAULT_GAIN_RAMP_FRAMES)
    }

    /// Current smoothed linear gain.
    #[must_use]
    pub fn current(&self) -> f32 {
        self.current as f32
    }

    /// Target linear gain.
    #[must_use]
    pub fn target(&self) -> f32 {
        self.target as f32
    }

    /// True when the ramp has reached its target.
    #[must_use]
    pub fn is_settled(&self) -> bool {
        self.current == self.target
    }

    /// Sets a new target; the current value is kept so the change ramps.
    pub fn set_target(&mut self, target: f32) {
        self.target = f64::from(sanitize_gain(target));
    }

    /// Jumps directly to `value` without ramping.
    ///
    /// Use at stream start or after a stream has been restarted, never during
    /// audible playback.
    pub fn snap(&mut self, value: f32) {
        let value = f64::from(sanitize_gain(value));
        self.current = value;
        self.target = value;
    }

    /// Advances the ramp by one stereo frame and returns the new gain.
    pub fn next_gain(&mut self) -> f32 {
        let remaining = self.target - self.current;
        if remaining.abs() <= self.max_step * (1.0 + 1e-9) {
            self.current = self.target;
        } else if remaining > 0.0 {
            self.current += self.max_step;
        } else {
            self.current -= self.max_step;
        }
        self.current as f32
    }
}

/// Preallocated per-output mix buffer for one render cycle.
///
/// Call [`MixBus::begin`] at the start of a cycle, add each source routed to
/// this output with [`MixBus::mix`] (or [`MixBus::mix_with_gain`]), then call
/// [`MixBus::finish`] once to apply the limiter and final clamp before the
/// buffer is written to the output ring.
#[derive(Debug)]
pub struct MixBus {
    frames: usize,
    samples: Box<[f32]>,
}

impl MixBus {
    /// Allocates a stereo mix buffer holding `frames` frames.
    #[must_use]
    pub fn new(frames: usize) -> Self {
        let frames = frames.max(1);
        let samples = vec![0.0; frames * stereo_channels()];
        Self {
            frames,
            samples: samples.into_boxed_slice(),
        }
    }

    /// Number of stereo frames in the buffer.
    #[must_use]
    pub const fn frames(&self) -> usize {
        self.frames
    }

    /// Clears the mix buffer and starts a new cycle.
    pub fn begin(&mut self) {
        self.samples.fill(0.0);
    }

    /// Mixes `source` into this output using a smoothed route gain.
    ///
    /// `source` must hold exactly [`MixBus::frames`] stereo frames; returns
    /// `false` without writing when the length does not match.
    pub fn mix(&mut self, source: &[f32], ramp: &mut GainRamp) -> bool {
        mix_into_ramped(&mut self.samples, source, ramp)
    }

    /// Mixes `source` into this output with a constant gain.
    ///
    /// Prefer [`MixBus::mix`] on audible changes; this is intended for fixed
    /// gains and tests.
    pub fn mix_with_gain(&mut self, source: &[f32], gain: f32) -> bool {
        if !gain.is_finite() {
            return false;
        }
        mix_into(&mut self.samples, source, gain)
    }

    /// Limits and clamps the finished mix and returns it.
    pub fn finish(&mut self) -> &[f32] {
        limit_and_clamp(&mut self.samples);
        &self.samples
    }

    /// Returns the raw mix buffer (unlimited) for inspection.
    #[must_use]
    pub fn samples(&self) -> &[f32] {
        &self.samples
    }

    /// Mutable access to the raw mix buffer for custom processing.
    #[must_use]
    pub fn samples_mut(&mut self) -> &mut [f32] {
        &mut self.samples
    }
}

fn stereo_channels() -> usize {
    usize::from(INTERNAL_CHANNELS)
}

fn sanitize_gain(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DEFAULT_GAIN_RAMP_FRAMES, GainRamp, MixBus, apply_gain, apply_ramped_gain, limit_and_clamp,
        mix_into, mix_into_ramped, ramp_gain, soft_limit,
    };

    #[test]
    fn mixes_at_unity() {
        let mut output = [0.0, 0.0];
        assert!(mix_into(&mut output, &[0.25, -0.5], 1.0));
        assert_eq!(output, [0.25, -0.5]);
    }

    #[test]
    fn applies_gain() {
        let mut output = [0.0, 0.0];
        assert!(mix_into(&mut output, &[0.5, 0.5], 0.5));
        assert_eq!(output, [0.25, 0.25]);
    }

    #[test]
    fn rejects_length_mismatch() {
        let mut output = [0.0];
        assert!(!mix_into(&mut output, &[0.0, 1.0], 1.0));
    }

    #[test]
    fn gain_is_applied_in_place() {
        let mut buffer = [1.0, -1.0];
        apply_gain(&mut buffer, 0.25);
        assert_eq!(buffer, [0.25, -0.25]);
    }

    #[test]
    fn limiter_keeps_samples_in_range() {
        for sample in [-4.0, -1.0, 0.0, 0.7, 0.81, 1.0, 4.0] {
            assert!(soft_limit(sample).abs() <= 1.0);
        }
        assert_eq!(soft_limit(0.5), 0.5);
    }

    #[test]
    fn gain_ramp_reaches_target_without_overshoot() {
        assert_eq!(ramp_gain(0.0, 1.0, 0.3), 0.3);
        assert_eq!(ramp_gain(0.9, 1.0, 0.3), 1.0);
        assert_eq!(ramp_gain(1.0, 0.0, 0.3), 0.7);
    }

    #[test]
    fn ramp_is_monotonic_and_reaches_target_without_click() {
        let mut ramp = GainRamp::with_default_ramp(0.0);
        assert_eq!(ramp.current(), 0.0);
        ramp.set_target(1.0);
        let max_step = 1.0 / DEFAULT_GAIN_RAMP_FRAMES as f32;
        let mut previous = ramp.current();
        let mut steps = 0_usize;
        while !ramp.is_settled() {
            let next = ramp.next_gain();
            assert!(
                (next - previous).abs() <= max_step + f32::EPSILON,
                "click-sized gain step {}",
                next - previous
            );
            assert!(next >= previous);
            previous = next;
            steps += 1;
            assert!(steps <= DEFAULT_GAIN_RAMP_FRAMES + 1);
        }
        assert_eq!(ramp.current(), 1.0);
        assert_eq!(steps, DEFAULT_GAIN_RAMP_FRAMES);
    }

    #[test]
    fn retargeting_mid_ramp_stays_click_free() {
        let mut ramp = GainRamp::new(1.0, 8);
        ramp.set_target(0.0);
        ramp.next_gain();
        ramp.next_gain();
        let mid = ramp.current();
        ramp.set_target(1.0);
        let next = ramp.next_gain();
        assert!((next - mid).abs() <= 0.125 + f32::EPSILON);
        assert!(next > mid);
    }

    #[test]
    fn gain_is_clamped_and_non_finite_is_silence() {
        let mut ramp = GainRamp::new(f32::NAN, 4);
        assert_eq!(ramp.current(), 0.0);
        ramp.set_target(4.0);
        assert_eq!(ramp.target(), 1.0);
        ramp.set_target(-2.0);
        assert_eq!(ramp.target(), 0.0);
        ramp.set_target(f32::INFINITY);
        assert_eq!(ramp.target(), 0.0);
    }

    #[test]
    fn ramped_mix_applies_same_gain_to_both_channels() {
        let mut output = [0.0; 8];
        let input = [1.0, -1.0, 1.0, -1.0, 1.0, -1.0, 1.0, -1.0];
        let mut ramp = GainRamp::new(0.0, 4);
        ramp.set_target(1.0);
        assert!(mix_into_ramped(&mut output, &input, &mut ramp));
        let left: Vec<f32> = output.iter().step_by(2).copied().collect();
        let right: Vec<f32> = output.iter().skip(1).step_by(2).copied().collect();
        assert_eq!(left, vec![0.25, 0.5, 0.75, 1.0]);
        assert_eq!(right, vec![-0.25, -0.5, -0.75, -1.0]);
        assert!(ramp.is_settled());
    }

    #[test]
    fn ramped_mix_rejects_bad_buffers_without_advancing() {
        let mut output = [0.0; 4];
        let mut ramp = GainRamp::new(0.0, 4);
        ramp.set_target(1.0);
        assert!(!mix_into_ramped(&mut output, &[0.0; 2], &mut ramp));
        assert!(!mix_into_ramped(&mut output, &[0.0; 3], &mut ramp));
        assert_eq!(ramp.current(), 0.0);
        assert_eq!(output, [0.0; 4]);
    }

    #[test]
    fn ramped_gain_in_place_rejects_odd_buffers() {
        let mut buffer = [1.0, 1.0, 1.0];
        let mut ramp = GainRamp::new(0.0, 2);
        ramp.set_target(1.0);
        assert!(!apply_ramped_gain(&mut buffer, &mut ramp));
        assert_eq!(buffer, [1.0, 1.0, 1.0]);
        let mut even = [1.0, -1.0];
        assert!(apply_ramped_gain(&mut even, &mut ramp));
        assert_eq!(even, [0.5, -0.5]);
    }

    #[test]
    fn fan_out_mixes_one_source_into_two_outputs_with_independent_gains() {
        let source = [0.5, -0.5, 0.25, -0.25];
        let mut bus_a = MixBus::new(2);
        let mut bus_b = MixBus::new(2);
        let mut ramp_a = GainRamp::with_default_ramp(0.5);
        let mut ramp_b = GainRamp::with_default_ramp(0.25);

        bus_a.begin();
        bus_b.begin();
        assert!(bus_a.mix(&source, &mut ramp_a));
        assert!(bus_b.mix(&source, &mut ramp_b));

        assert_eq!(bus_a.finish(), &[0.25, -0.25, 0.125, -0.125]);
        assert_eq!(bus_b.finish(), &[0.125, -0.125, 0.0625, -0.0625]);

        // Changing one route's gain does not touch the other output.
        ramp_a.set_target(0.0);
        ramp_a.next_gain();
        let previous_b = bus_b.samples().to_vec();
        bus_b.begin();
        assert!(bus_b.mix(&source, &mut ramp_b));
        assert_eq!(bus_b.samples(), previous_b.as_slice());
    }

    #[test]
    fn mix_bus_limits_summed_sources_and_guards_non_finite() {
        let source = [0.75, -0.75, 0.75, -0.75];
        let mut bus = MixBus::new(2);
        bus.begin();
        assert!(bus.mix_with_gain(&source, 1.0));
        assert!(bus.mix_with_gain(&source, 1.0));
        let finished = bus.finish();
        assert!(finished.iter().all(|sample| sample.abs() <= 1.0));
        assert!(finished.iter().all(|sample| sample.is_finite()));

        let mut bad = [f32::NAN, f32::INFINITY, 2.0, -2.0];
        limit_and_clamp(&mut bad);
        assert_eq!(bad, [0.0, 0.0, 1.0, -1.0]);
    }

    #[test]
    fn mix_bus_rejects_wrong_length_without_changing_output() {
        let mut bus = MixBus::new(2);
        bus.begin();
        assert!(bus.mix_with_gain(&[0.5, 0.5, 0.5, 0.5], 1.0));
        let before = bus.samples().to_vec();
        assert!(!bus.mix_with_gain(&[0.5, 0.5, 0.5, 0.5, 0.5, 0.5], 1.0));
        assert!(!bus.mix_with_gain(&[0.5, 0.5, 0.5, 0.5], f32::NAN));
        assert_eq!(bus.samples(), before.as_slice());
    }
}
