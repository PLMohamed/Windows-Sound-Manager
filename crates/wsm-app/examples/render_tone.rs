//! Manual validation for task 03-02: plays a 440 Hz stereo tone on the default
//! render endpoint.
//!
//! Run from the workspace root on Windows:
//!
//! ```text
//! cargo run -p wsm-app --example render_tone -- 5
//! ```
//!
//! The optional argument is the playback duration in seconds (default 5). The
//! example runs at 20% amplitude so it is safe to listen to on headphones.

#![allow(clippy::print_stdout, clippy::print_stderr)]

use std::f32::consts::TAU;
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

use wsm_audio::{INTERNAL_SAMPLE_RATE, RenderOptions, RenderStream};
use wsm_core::{AudioDevice, DeviceDirection};
use wsm_platform::{PlatformEvent, PlatformWorker};

const TONE_HZ: f32 = 440.0;
const AMPLITUDE: f32 = 0.2;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("render_tone: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let seconds = std::env::args()
        .nth(1)
        .map(|value| value.parse::<u64>())
        .transpose()?
        .unwrap_or(5)
        .max(1);
    let duration = Duration::from_secs(seconds);

    let device = default_render_device()?;
    println!(
        "playing {TONE_HZ} Hz tone on {} ({})",
        device.name, device.id
    );

    let source = tone_source();
    let mut stream = RenderStream::start(
        RenderOptions {
            device: device.id,
            buffer_ms: 20,
        },
        source,
    )?;

    let started = Instant::now();
    let mut failure = None;
    while started.elapsed() < duration {
        if let Some(error) = stream.take_error() {
            failure = Some(error);
            break;
        }
        if !stream.is_running() {
            failure = stream.take_error();
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }

    let stats = stream.stats();
    stream.stop()?;
    println!(
        "rendered {} frames in {:.2}s, underruns {}, silent frames {}",
        stats.frames_rendered,
        started.elapsed().as_secs_f32(),
        stats.underruns,
        stats.silent_frames
    );

    if let Some(error) = failure {
        return Err(error.into());
    }
    Ok(())
}

fn default_render_device() -> Result<AudioDevice, Box<dyn std::error::Error>> {
    let worker = PlatformWorker::spawn()?;
    worker.refresh()?;

    let deadline = Instant::now() + Duration::from_secs(3);
    let mut device = None;
    while Instant::now() < deadline && device.is_none() {
        for event in worker.drain_events() {
            if let PlatformEvent::DevicesSnapshot(devices) = event {
                device = devices.into_iter().find(|device| {
                    device.direction == DeviceDirection::Render
                        && device.is_default
                        && device.is_available()
                });
            }
        }
        if device.is_none() {
            thread::sleep(Duration::from_millis(20));
        }
    }

    device.ok_or_else(|| "no active default render endpoint was found".into())
}

/// Generates a phase-continuous stereo sine wave without allocating.
fn tone_source() -> impl FnMut(&mut [f32]) -> usize + Send + 'static {
    let step = TAU * TONE_HZ / INTERNAL_SAMPLE_RATE as f32;
    let mut phase = 0.0_f32;
    move |output: &mut [f32]| -> usize {
        let frames = output.len() / 2;
        for frame in output.as_chunks_mut::<2>().0 {
            let sample = phase.sin() * AMPLITUDE;
            phase += step;
            if phase >= TAU {
                phase -= TAU;
            }
            frame[0] = sample;
            frame[1] = sample;
        }
        frames
    }
}
