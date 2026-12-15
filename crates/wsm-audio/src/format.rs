//! Internal sample representation, PCM edge conversions, channel mapping, and
//! bounded sample buffers.
//!
//! The engine works in interleaved `f32` frames at [`INTERNAL_SAMPLE_RATE`]
//! with [`ChannelLayout::Stereo`]. Device buffers are little-endian, matching
//! WASAPI, and are converted at the capture and render edges. Every helper in
//! this module is allocation-free so it can run on the audio thread.

use wsm_core::{AudioDevice, AudioFormat};

/// Sample rate of the engine's internal mix format.
pub const INTERNAL_SAMPLE_RATE: u32 = 48_000;

/// Channel count of the engine's internal mix format.
pub const INTERNAL_CHANNELS: u16 = 2;

/// Channel layout of the engine's internal mix format.
pub const INTERNAL_LAYOUT: ChannelLayout = ChannelLayout::Stereo;

/// The internal format described to the rest of the workspace: 48 kHz,
/// stereo, 32-bit samples (interpreted as `f32` inside the engine).
pub const INTERNAL_FORMAT: AudioFormat = AudioFormat::STUDIO_QUALITY;

/// Interleaved PCM encoding accepted at the device edges.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PcmFormat {
    /// Signed 16-bit little-endian integer.
    I16,
    /// Signed 24-bit little-endian integer packed into three bytes.
    I24,
    /// 32-bit IEEE-754 little-endian float.
    F32,
}

impl PcmFormat {
    /// Bytes occupied by one sample on the wire.
    #[must_use]
    pub const fn bytes_per_sample(self) -> usize {
        match self {
            Self::I16 => 2,
            Self::I24 => 3,
            Self::F32 => 4,
        }
    }

    /// Bits occupied by one sample on the wire.
    #[must_use]
    pub const fn bits_per_sample(self) -> u16 {
        match self {
            Self::I16 => 16,
            Self::I24 => 24,
            Self::F32 => 32,
        }
    }

    /// Maps a WASAPI `wBitsPerSample` value to an encoding the engine supports.
    ///
    /// `None` means the device format is not implemented yet and must be
    /// rejected rather than silently treated as another encoding.
    #[must_use]
    pub const fn from_bits_per_sample(bits: u16) -> Option<Self> {
        match bits {
            16 => Some(Self::I16),
            24 => Some(Self::I24),
            32 => Some(Self::F32),
            _ => None,
        }
    }

    /// True when samples carry a floating-point value instead of an integer.
    #[must_use]
    pub const fn is_float(self) -> bool {
        matches!(self, Self::F32)
    }
}

/// Named channel layouts and their WAVE channel order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChannelLayout {
    Mono,
    Stereo,
    /// 5.1: front left, front right, centre, LFE, back left, back right.
    Surround51,
    /// 7.1: front left, front right, centre, LFE, back left, back right,
    /// side left, side right.
    Surround71,
}

impl ChannelLayout {
    /// Number of interleaved channels in this layout.
    #[must_use]
    pub const fn channels(self) -> u16 {
        match self {
            Self::Mono => 1,
            Self::Stereo => 2,
            Self::Surround51 => 6,
            Self::Surround71 => 8,
        }
    }

    /// Maps a raw channel count to a layout the engine knows how to map.
    ///
    /// Unknown counts return `None` and must be surfaced as unsupported rather
    /// than guessed.
    #[must_use]
    pub const fn from_channels(channels: u16) -> Option<Self> {
        match channels {
            1 => Some(Self::Mono),
            2 => Some(Self::Stereo),
            6 => Some(Self::Surround51),
            8 => Some(Self::Surround71),
            _ => None,
        }
    }

    /// True when `map_channels` has an explicit rule from this layout to
    /// `target`.
    #[must_use]
    pub const fn can_map_to(self, target: Self) -> bool {
        matches!(self, Self::Mono) && matches!(target, Self::Mono)
            || matches!(self, Self::Stereo) && matches!(target, Self::Stereo)
            || matches!(self, Self::Surround51) && matches!(target, Self::Surround51)
            || matches!(self, Self::Surround71) && matches!(target, Self::Surround71)
            || matches!((self, target), (Self::Mono, Self::Stereo))
            || matches!((self, target), (Self::Stereo, Self::Mono))
            || matches!((self, target), (Self::Surround51, Self::Stereo))
            || matches!((self, target), (Self::Surround71, Self::Stereo))
    }
}

// Downmix weights are binary fractions whose absolute coefficients sum to
// 31/32 (0.96875) per output channel. Keeping the sum below one leaves
// headroom for rounding, so a full-scale input cannot clip even before the
// limiter runs.
const STEREO_TO_MONO: [(usize, f32); 2] = [(0, 0.5), (1, 0.5)];
const SURROUND51_TO_STEREO: [(usize, f32); 4] = [(0, 0.4375), (2, 0.25), (3, 0.09375), (4, 0.1875)];
const SURROUND51_TO_STEREO_R: [(usize, f32); 4] =
    [(1, 0.4375), (2, 0.25), (3, 0.09375), (5, 0.1875)];
const SURROUND71_TO_STEREO: [(usize, f32); 5] = [
    (0, 0.34375),
    (2, 0.1875),
    (3, 0.09375),
    (4, 0.15625),
    (6, 0.1875),
];
const SURROUND71_TO_STEREO_R: [(usize, f32); 5] = [
    (1, 0.34375),
    (2, 0.1875),
    (3, 0.09375),
    (5, 0.15625),
    (7, 0.1875),
];

/// Decodes one little-endian PCM sample into the internal `f32` range.
///
/// Returns `None` when `bytes` is shorter than `format`.
#[must_use]
pub fn decode_sample(bytes: &[u8], format: PcmFormat) -> Option<f32> {
    match format {
        PcmFormat::I16 => {
            let raw = bytes.get(..2)?;
            let sample = i16::from_le_bytes([raw[0], raw[1]]);
            Some(f32::from(sample) / 32_768.0)
        }
        PcmFormat::I24 => {
            let raw = bytes.get(..3)?;
            // Widen explicitly before shifting so the sign bit lands in bit
            // 31 and the arithmetic shift restores the sign.
            let widened = i32::from(raw[0]) | (i32::from(raw[1]) << 8) | (i32::from(raw[2]) << 16);
            let signed = (widened << 8) >> 8;
            Some(signed as f32 / 8_388_608.0)
        }
        PcmFormat::F32 => {
            let raw = bytes.get(..4)?;
            Some(f32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]))
        }
    }
}

/// Encodes one internal `f32` sample into little-endian PCM bytes.
///
/// Integer formats clamp to `-1.0..=1.0`; float output is written unchanged so
/// a limiter can stay on the engine side.
///
/// Returns `false` when `output` is shorter than `format`.
pub fn encode_sample(sample: f32, format: PcmFormat, output: &mut [u8]) -> bool {
    match format {
        PcmFormat::I16 => {
            let Some(raw) = output.get_mut(..2) else {
                return false;
            };
            let scaled = (sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)).round() as i16;
            raw.copy_from_slice(&scaled.to_le_bytes());
            true
        }
        PcmFormat::I24 => {
            let Some(raw) = output.get_mut(..3) else {
                return false;
            };
            let scaled = (sample.clamp(-1.0, 1.0) * 8_388_607.0).round() as i32;
            raw[0] = (scaled & 0xFF) as u8;
            raw[1] = ((scaled >> 8) & 0xFF) as u8;
            raw[2] = ((scaled >> 16) & 0xFF) as u8;
            true
        }
        PcmFormat::F32 => {
            let Some(raw) = output.get_mut(..4) else {
                return false;
            };
            raw.copy_from_slice(&sample.to_le_bytes());
            true
        }
    }
}

/// Decodes little-endian interleaved PCM into `output`.
///
/// Writes as many complete samples as fit in both slices and returns the
/// count. Incomplete trailing bytes and excess output space are left alone.
pub fn decode_interleaved(input: &[u8], format: PcmFormat, output: &mut [f32]) -> usize {
    let stride = format.bytes_per_sample();
    let mut written = 0;
    for (source, destination) in input.chunks_exact(stride).zip(output.iter_mut()) {
        *destination = decode_sample(source, format).unwrap_or(0.0);
        written += 1;
    }
    written
}

/// Encodes interleaved `f32` samples into little-endian PCM bytes.
///
/// Writes as many complete samples as fit in both slices and returns the byte
/// count written.
pub fn encode_interleaved(samples: &[f32], format: PcmFormat, output: &mut [u8]) -> usize {
    let stride = format.bytes_per_sample();
    let mut written = 0;
    for (source, destination) in samples.iter().zip(output.chunks_exact_mut(stride)) {
        if encode_sample(*source, format, destination) {
            written += stride;
        }
    }
    written
}

/// Maps interleaved frames from `from` to `to`.
///
/// The output slice must hold whole frames; the number of frames written is
/// returned. Unsupported layout pairs or a short output slice write nothing
/// and return `0`. A mono source keeps its level on both stereo channels, and
/// surround downmixes use fixed weights that cannot clip.
pub fn map_channels(
    input: &[f32],
    from: ChannelLayout,
    output: &mut [f32],
    to: ChannelLayout,
) -> usize {
    let source_channels = from.channels() as usize;
    let target_channels = to.channels() as usize;
    let source_frames = input.len() / source_channels;
    let target_frames = output.len() / target_channels;
    let frames = source_frames.min(target_frames);

    if frames == 0 || !from.can_map_to(to) {
        return 0;
    }

    for frame in 0..frames {
        let src = &input[frame * source_channels..(frame + 1) * source_channels];
        let dst = &mut output[frame * target_channels..(frame + 1) * target_channels];
        match (from, to) {
            (ChannelLayout::Mono, ChannelLayout::Stereo) => {
                dst[0] = src[0];
                dst[1] = src[0];
            }
            (ChannelLayout::Stereo, ChannelLayout::Mono) => {
                dst[0] = src[0] * STEREO_TO_MONO[0].1 + src[1] * STEREO_TO_MONO[1].1;
            }
            (ChannelLayout::Surround51, ChannelLayout::Stereo) => {
                dst[0] = weighted_sum(src, &SURROUND51_TO_STEREO);
                dst[1] = weighted_sum(src, &SURROUND51_TO_STEREO_R);
            }
            (ChannelLayout::Surround71, ChannelLayout::Stereo) => {
                dst[0] = weighted_sum(src, &SURROUND71_TO_STEREO);
                dst[1] = weighted_sum(src, &SURROUND71_TO_STEREO_R);
            }
            _ => dst.copy_from_slice(src),
        }
    }

    frames
}

fn weighted_sum(source: &[f32], weights: &[(usize, f32)]) -> f32 {
    weights
        .iter()
        .map(|(index, gain)| source[*index] * gain)
        .sum()
}

/// Number of frames for a duration in milliseconds at `sample_rate`, rounded
/// up so a request never yields a shorter buffer than asked for.
#[must_use]
pub fn frames_for_ms(sample_rate: u32, duration_ms: u32) -> usize {
    let frames = u64::from(sample_rate)
        .saturating_mul(u64::from(duration_ms))
        .div_ceil(1_000);
    usize::try_from(frames).unwrap_or(usize::MAX)
}

/// Number of interleaved samples needed to hold `frames` frames at `channels`.
#[must_use]
pub fn samples_for_frames(frames: usize, channels: u16) -> usize {
    frames.saturating_mul(usize::from(channels))
}

/// Byte size of `frames` of `format`, or `None` when that would overflow.
#[must_use]
pub fn bytes_for_frames(format: AudioFormat, frames: usize) -> Option<usize> {
    frames.checked_mul(format.frame_size())
}

/// Bytes per frame of the internal `f32` stereo format.
#[must_use]
pub const fn internal_frame_bytes() -> usize {
    INTERNAL_CHANNELS as usize * std::mem::size_of::<f32>()
}

/// A fixed-capacity interleaved `f32` frame buffer.
///
/// Storage is allocated once when the buffer is created. Every operation after
/// that is bounded by the capacity and performs no allocation, so the buffer
/// can be owned by an audio callback.
#[derive(Debug, Clone, PartialEq)]
pub struct SampleBuffer {
    samples: Box<[f32]>,
    channels: usize,
    capacity_frames: usize,
    frames: usize,
}

impl SampleBuffer {
    /// Allocates a buffer for `capacity_frames` frames of `channels` channels.
    ///
    /// A zero channel count is treated as mono so the buffer never performs a
    /// division by zero.
    #[must_use]
    pub fn new(capacity_frames: usize, channels: u16) -> Self {
        let channels = usize::from(channels.max(1));
        let sample_count = capacity_frames.saturating_mul(channels);
        Self {
            samples: vec![0.0; sample_count].into_boxed_slice(),
            channels,
            capacity_frames: sample_count / channels,
            frames: 0,
        }
    }

    /// Allocates a stereo buffer for `capacity_frames` frames.
    #[must_use]
    pub fn stereo(capacity_frames: usize) -> Self {
        Self::new(capacity_frames, INTERNAL_CHANNELS)
    }

    /// Maximum number of frames the buffer can hold.
    #[must_use]
    pub const fn capacity_frames(&self) -> usize {
        self.capacity_frames
    }

    /// Number of valid frames currently in the buffer.
    #[must_use]
    pub const fn frames(&self) -> usize {
        self.frames
    }

    /// Number of channels per frame.
    #[must_use]
    pub const fn channels(&self) -> usize {
        self.channels
    }

    /// Frames that can still be appended before the buffer is full.
    #[must_use]
    pub const fn remaining_frames(&self) -> usize {
        self.capacity_frames - self.frames
    }

    /// True when no frames are valid.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.frames == 0
    }

    /// True when no more frames can be appended.
    #[must_use]
    pub const fn is_full(&self) -> bool {
        self.frames == self.capacity_frames
    }

    /// Valid interleaved samples in the buffer.
    #[must_use]
    pub fn samples(&self) -> &[f32] {
        let samples = self.frames.saturating_mul(self.channels);
        &self.samples[..samples]
    }

    /// Mutable view of the valid interleaved samples.
    #[must_use]
    pub fn samples_mut(&mut self) -> &mut [f32] {
        let samples = self.frames.saturating_mul(self.channels);
        &mut self.samples[..samples]
    }

    /// Drops every valid frame without freeing capacity.
    pub fn clear(&mut self) {
        self.frames = 0;
    }

    /// Replaces the contents with the leading whole frames of `interleaved`.
    ///
    /// Returns the number of frames written, which is capped at the capacity.
    pub fn write_frames(&mut self, interleaved: &[f32]) -> usize {
        self.frames = 0;
        self.append_frames(interleaved)
    }

    /// Appends whole frames from `interleaved`, dropping any excess beyond the
    /// capacity.
    ///
    /// Returns the number of frames appended. Trailing samples that do not
    /// form a whole frame are ignored.
    pub fn append_frames(&mut self, interleaved: &[f32]) -> usize {
        let incoming = interleaved.len() / self.channels;
        let frames = incoming.min(self.remaining_frames());
        if frames == 0 {
            return 0;
        }

        let start = self.frames.saturating_mul(self.channels);
        let len = frames.saturating_mul(self.channels);
        self.samples[start..start + len].copy_from_slice(&interleaved[..len]);
        self.frames += frames;
        frames
    }

    /// Extends the valid region with `frames` silent frames, capped at the
    /// remaining capacity, and returns the number added.
    pub fn append_silence(&mut self, frames: usize) -> usize {
        let added = frames.min(self.remaining_frames());
        if added == 0 {
            return 0;
        }

        let start = self.frames.saturating_mul(self.channels);
        let len = added.saturating_mul(self.channels);
        self.samples[start..start + len].fill(0.0);
        self.frames += added;
        added
    }
}

/// Convenience wrapper mirroring a device's sample encoding from its bits.
#[must_use]
pub fn pcm_format_for_device(device: &AudioDevice) -> Option<PcmFormat> {
    PcmFormat::from_bits_per_sample(device.format.bits_per_sample())
}

#[cfg(test)]
mod tests {
    use super::{
        ChannelLayout, INTERNAL_CHANNELS, INTERNAL_FORMAT, INTERNAL_LAYOUT, INTERNAL_SAMPLE_RATE,
        PcmFormat, SampleBuffer, bytes_for_frames, decode_interleaved, decode_sample,
        encode_interleaved, encode_sample, frames_for_ms, internal_frame_bytes, map_channels,
        pcm_format_for_device, samples_for_frames,
    };
    use wsm_core::AudioDevice;

    #[test]
    fn internal_format_matches_constants() {
        assert_eq!(INTERNAL_SAMPLE_RATE, 48_000);
        assert_eq!(INTERNAL_CHANNELS, 2);
        assert_eq!(INTERNAL_LAYOUT, ChannelLayout::Stereo);
        assert_eq!(INTERNAL_FORMAT.sample_rate(), 48_000);
        assert_eq!(INTERNAL_FORMAT.channels(), 2);
        assert_eq!(INTERNAL_FORMAT.bits_per_sample(), 32);
        assert_eq!(internal_frame_bytes(), 8);
    }

    #[test]
    fn i16_round_trips_within_one_lsb() {
        let samples = [-1.0_f32, -0.5, 0.0, 0.25, 1.0];
        for sample in samples {
            let mut bytes = [0_u8; 2];
            assert!(encode_sample(sample, PcmFormat::I16, &mut bytes));
            let decoded = decode_sample(&bytes, PcmFormat::I16).unwrap();
            assert!((sample - decoded).abs() <= 1.0 / 32_767.0);
        }
    }

    #[test]
    fn i24_round_trips_within_one_lsb() {
        let samples = [-1.0_f32, -0.75, 0.0, 0.1, 0.999, 1.0];
        for sample in samples {
            let mut bytes = [0_u8; 3];
            assert!(encode_sample(sample, PcmFormat::I24, &mut bytes));
            let decoded = decode_sample(&bytes, PcmFormat::I24).unwrap();
            assert!(
                (sample - decoded).abs() <= 1.0 / 8_388_607.0,
                "{sample} -> {decoded}"
            );
        }
    }

    #[test]
    fn f32_is_bit_exact() {
        for sample in [-1.0_f32, -0.125, 0.0, 0.3, 1.0] {
            let mut bytes = [0_u8; 4];
            assert!(encode_sample(sample, PcmFormat::F32, &mut bytes));
            assert_eq!(decode_sample(&bytes, PcmFormat::F32), Some(sample));
            assert_eq!(bytes, sample.to_le_bytes());
        }
    }

    #[test]
    fn decode_handles_silence_and_full_scale_edges() {
        let silence = [0_u8; 4];
        assert_eq!(decode_sample(&silence, PcmFormat::I16), Some(0.0));
        assert_eq!(decode_sample(&[0, 0, 0], PcmFormat::I24), Some(0.0));
        assert_eq!(decode_sample(&silence, PcmFormat::F32), Some(0.0));

        // Minimum signed value is the only way to hit -1.0 exactly.
        let min_i16 = i16::MIN.to_le_bytes();
        assert_eq!(decode_sample(&min_i16, PcmFormat::I16), Some(-1.0));
        let max_i16 = i16::MAX.to_le_bytes();
        assert!(decode_sample(&max_i16, PcmFormat::I16).unwrap() < 1.0);

        let min_i24 = [0_u8, 0, 0x80];
        assert_eq!(decode_sample(&min_i24, PcmFormat::I24), Some(-1.0));
        let max_i24 = [0xFF, 0xFF, 0x7F];
        assert!(decode_sample(&max_i24, PcmFormat::I24).unwrap() < 1.0);
    }

    #[test]
    fn integer_encoding_clamps_out_of_range_samples() {
        for format in [PcmFormat::I16, PcmFormat::I24] {
            let mut high = [0_u8; 4];
            let high_len = format.bytes_per_sample();
            assert!(encode_sample(4.0, format, &mut high));
            let decoded_high = decode_sample(&high[..high_len], format).unwrap();
            assert!((0.99..=1.0).contains(&decoded_high));

            let mut low = [0_u8; 4];
            assert!(encode_sample(-4.0, format, &mut low));
            let decoded_low = decode_sample(&low[..high_len], format).unwrap();
            assert!((-1.0..-0.99).contains(&decoded_low));
        }
    }

    #[test]
    fn sample_helpers_reject_short_slices() {
        assert_eq!(decode_sample(&[0_u8; 1], PcmFormat::I16), None);
        assert_eq!(decode_sample(&[0_u8; 2], PcmFormat::I24), None);
        assert_eq!(decode_sample(&[0_u8; 3], PcmFormat::F32), None);

        let mut short = [0_u8; 1];
        assert!(!encode_sample(0.5, PcmFormat::I16, &mut short));
        assert!(!encode_sample(0.5, PcmFormat::I24, &mut short));
        assert!(!encode_sample(0.5, PcmFormat::F32, &mut short));
    }

    #[test]
    fn interleaved_decode_and_encode_use_complete_samples() {
        let samples = [-1.0_f32, -0.25, 0.25, 1.0];
        let mut bytes = [0_u8; 16];
        let written = encode_interleaved(&samples, PcmFormat::F32, &mut bytes);
        assert_eq!(written, 16);

        let mut decoded = [0.0_f32; 4];
        let count = decode_interleaved(&bytes[..14], PcmFormat::F32, &mut decoded);
        assert_eq!(count, 3);
        assert_eq!(&decoded[..3], &samples[..3]);

        let mut small = [0.0_f32; 2];
        assert_eq!(decode_interleaved(&bytes, PcmFormat::F32, &mut small), 2);
        assert_eq!(small, samples[..2]);
    }

    #[test]
    fn pcm_format_maps_known_bit_depths() {
        assert_eq!(PcmFormat::from_bits_per_sample(16), Some(PcmFormat::I16));
        assert_eq!(PcmFormat::from_bits_per_sample(24), Some(PcmFormat::I24));
        assert_eq!(PcmFormat::from_bits_per_sample(32), Some(PcmFormat::F32));
        assert_eq!(PcmFormat::from_bits_per_sample(8), None);
        assert_eq!(PcmFormat::I16.bytes_per_sample(), 2);
        assert_eq!(PcmFormat::I24.bits_per_sample(), 24);
        assert!(PcmFormat::F32.is_float());
        assert!(!PcmFormat::I24.is_float());
    }

    #[test]
    fn channel_layouts_expose_wave_counts() {
        assert_eq!(ChannelLayout::Mono.channels(), 1);
        assert_eq!(ChannelLayout::Stereo.channels(), 2);
        assert_eq!(ChannelLayout::Surround51.channels(), 6);
        assert_eq!(ChannelLayout::Surround71.channels(), 8);
        assert_eq!(ChannelLayout::from_channels(2), Some(ChannelLayout::Stereo));
        assert_eq!(
            ChannelLayout::from_channels(6),
            Some(ChannelLayout::Surround51)
        );
        assert_eq!(
            ChannelLayout::from_channels(8),
            Some(ChannelLayout::Surround71)
        );
        assert_eq!(ChannelLayout::from_channels(3), None);
    }

    #[test]
    fn mono_to_stereo_duplicates_the_channel() {
        let input = [0.25_f32, -0.5];
        let mut output = [0.0_f32; 4];
        let frames = map_channels(
            &input,
            ChannelLayout::Mono,
            &mut output,
            ChannelLayout::Stereo,
        );
        assert_eq!(frames, 2);
        assert_eq!(output, [0.25, 0.25, -0.5, -0.5]);
    }

    #[test]
    fn stereo_to_mono_averages_without_clipping() {
        let input = [1.0_f32, 1.0];
        let mut output = [0.0_f32; 1];
        let frames = map_channels(
            &input,
            ChannelLayout::Stereo,
            &mut output,
            ChannelLayout::Mono,
        );
        assert_eq!(frames, 1);
        assert_eq!(output[0], 1.0);

        let input = [-1.0_f32, 1.0];
        let frames = map_channels(
            &input,
            ChannelLayout::Stereo,
            &mut output,
            ChannelLayout::Mono,
        );
        assert_eq!(frames, 1);
        assert_eq!(output[0], 0.0);
    }

    #[test]
    fn surround_downmixes_do_not_clip_full_scale_input() {
        let mut input51 = [1.0_f32; 6];
        input51[1] = -1.0;
        let mut left = [0.0_f32; 2];
        let frames = map_channels(
            &input51,
            ChannelLayout::Surround51,
            &mut left,
            ChannelLayout::Stereo,
        );
        assert_eq!(frames, 1);
        assert!(left.iter().all(|sample| sample.abs() <= 1.0));

        let mut input71 = [1.0_f32; 8];
        input71[1] = -1.0;
        let mut out71 = [0.0_f32; 2];
        let frames = map_channels(
            &input71,
            ChannelLayout::Surround71,
            &mut out71,
            ChannelLayout::Stereo,
        );
        assert_eq!(frames, 1);
        assert!(out71.iter().all(|sample| sample.abs() <= 1.0));
    }

    #[test]
    fn downmix_routes_centre_and_surround_to_both_sides() {
        // Centre channel is index 2 in 5.1.
        let mut input = [0.0_f32; 6];
        input[2] = 1.0;
        let mut output = [0.0_f32; 2];
        assert_eq!(
            map_channels(
                &input,
                ChannelLayout::Surround51,
                &mut output,
                ChannelLayout::Stereo
            ),
            1
        );
        assert!(output[0] > 0.0 && output[1] > 0.0);
        assert_eq!(output[0], output[1]);
    }

    #[test]
    fn unsupported_channel_mapping_writes_nothing() {
        let input = [0.5_f32; 2];
        let mut output = [0.0_f32; 6];
        assert_eq!(
            map_channels(
                &input,
                ChannelLayout::Stereo,
                &mut output,
                ChannelLayout::Surround51
            ),
            0
        );
        assert!(output.iter().all(|sample| *sample == 0.0));
    }

    #[test]
    fn frame_and_byte_math_is_bounded() {
        assert_eq!(frames_for_ms(48_000, 20), 960);
        assert_eq!(frames_for_ms(44_100, 1), 45);
        assert_eq!(samples_for_frames(960, 2), 1_920);
        assert_eq!(bytes_for_frames(INTERNAL_FORMAT, 960), Some(7_680));
        assert_eq!(bytes_for_frames(INTERNAL_FORMAT, usize::MAX), None);
    }

    #[test]
    fn sample_buffer_appends_within_capacity() {
        let mut buffer = SampleBuffer::stereo(2);
        assert!(buffer.is_empty());
        assert_eq!(buffer.channels(), 2);

        assert_eq!(buffer.append_frames(&[0.1, 0.2, 0.3, 0.4]), 2);
        assert!(buffer.is_full());
        assert_eq!(buffer.frames(), 2);
        assert_eq!(buffer.samples(), &[0.1, 0.2, 0.3, 0.4]);

        // Excess input is dropped, never allocated for.
        assert_eq!(buffer.append_frames(&[0.5, 0.6]), 0);
        assert_eq!(buffer.frames(), 2);

        buffer.clear();
        assert!(buffer.is_empty());
        assert_eq!(buffer.samples(), &[] as &[f32]);
        assert_eq!(buffer.write_frames(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0]), 2);
        assert_eq!(buffer.samples(), &[1.0, 2.0, 3.0, 4.0]);
    }

    #[test]
    fn sample_buffer_ignores_partial_frames_and_appends_silence() {
        let mut buffer = SampleBuffer::new(4, 2);
        assert_eq!(buffer.append_frames(&[0.5, 0.5, 0.25]), 1);
        assert_eq!(buffer.frames(), 1);
        assert_eq!(buffer.samples(), &[0.5, 0.5]);

        assert_eq!(buffer.append_silence(2), 2);
        assert_eq!(buffer.frames(), 3);
        assert_eq!(buffer.samples(), &[0.5, 0.5, 0.0, 0.0, 0.0, 0.0]);
        assert_eq!(buffer.remaining_frames(), 1);
        assert_eq!(buffer.append_silence(5), 1);
        assert_eq!(buffer.frames(), 4);

        let channels = buffer.samples_mut();
        channels[0] = 0.75;
        assert_eq!(buffer.samples()[0], 0.75);
    }

    #[test]
    fn sample_buffer_treats_zero_channels_as_mono() {
        let buffer = SampleBuffer::new(8, 0);
        assert_eq!(buffer.channels(), 1);
        assert_eq!(buffer.capacity_frames(), 8);
    }

    #[test]
    fn device_format_lookup_rejects_unsupported_bits() {
        let mut device = AudioDevice {
            id: wsm_core::DeviceId::new(1),
            name: "Speakers".to_owned(),
            kind: wsm_core::DeviceKind::Speakers,
            direction: wsm_core::DeviceDirection::Render,
            state: wsm_core::DeviceState::Active,
            is_default: true,
            format: INTERNAL_FORMAT,
            capabilities: wsm_core::DeviceCapabilities::default(),
            volume: wsm_core::Volume::UNITY,
            muted: wsm_core::MuteState::Unmuted,
        };
        assert_eq!(pcm_format_for_device(&device), Some(PcmFormat::F32));

        device.format = wsm_core::AudioFormat::new(48_000, 2, 8).unwrap();
        assert_eq!(pcm_format_for_device(&device), None);
    }
}
