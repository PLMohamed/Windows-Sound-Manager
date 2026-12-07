//! Pure mixing primitives.
//!
//! Everything here is allocation-free so it can run on the audio thread. The
//! real-time engine feeds interleaved `f32` frames into these functions.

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

/// Applies a gain to an interleaved buffer in place.
pub fn apply_gain(buffer: &mut [f32], gain: f32) {
    if gain == 1.0 {
        return;
    }
    for sample in buffer {
        *sample *= gain;
    }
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
    if (current - target).abs() <= step {
        target
    } else if current < target {
        current + step
    } else {
        current - step
    }
}

#[cfg(test)]
mod tests {
    use super::{apply_gain, mix_into, ramp_gain, soft_limit};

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
}
