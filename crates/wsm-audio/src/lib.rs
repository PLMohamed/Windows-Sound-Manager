//! Audio engine foundation.
//!
//! The real engine will own WASAPI capture/render clients on a dedicated
//! real-time thread. This crate currently defines the boundaries and the pure
//! mixing primitives that can be tested without audio hardware.

pub mod capture;
pub mod drift;
pub mod engine;
pub mod error;
pub mod format;
pub mod mixer;
pub mod output;
pub mod render;
#[cfg(feature = "fallback-resampler")]
pub mod resample;
pub mod ring;
pub mod thread;
pub mod wasapi_engine;

#[cfg(windows)]
mod com;

pub use capture::{
    CaptureOptions, CapturePacket, CapturePacketFlags, CaptureSink, CaptureSource, CaptureStats,
};
pub use drift::{
    DriftConfig, DriftController, DriftEstimator, DriftSample, QPC_100NS_PER_SECOND, SlipCorrector,
    SlipKind, SlipResult,
};
pub use engine::{
    AudioEngine, EngineCommand, EngineConfig, EngineEvent, EngineState, NullEngine, RouteFailure,
};
pub use error::AudioError;
pub use format::{
    ChannelLayout, INTERNAL_CHANNELS, INTERNAL_FORMAT, INTERNAL_LAYOUT, INTERNAL_SAMPLE_RATE,
    PcmFormat, SampleBuffer, bytes_for_frames, decode_interleaved, decode_sample,
    encode_interleaved, encode_sample, frames_for_ms, internal_frame_bytes, map_channels,
    pcm_format_for_device, samples_for_frames,
};
pub use mixer::{DEFAULT_GAIN_RAMP_FRAMES, GainRamp, MixBus};
pub use output::{
    DEFAULT_OUTPUT_RING_FRAMES, DEFAULT_TARGET_FILL_FRAMES, Output, OutputConfig, OutputFeed,
    OutputSource, OutputStats, create_output,
};
pub use render::{FrameSource, RenderOptions, RenderStats, RenderStream};
#[cfg(feature = "fallback-resampler")]
pub use resample::{ResampleStats, Resampler};
pub use ring::{
    AudioRing, ChannelReceiver, ChannelSender, RingConsumer, RingProducer, bounded_channel,
};
pub use thread::{AudioProcessor, AudioThread, AudioThreadOptions, AudioThreadStats};
pub use wasapi_engine::WasapiEngine;
