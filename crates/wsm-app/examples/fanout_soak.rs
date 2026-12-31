//! Manual soak/validation for task 03-07: fans one 440 Hz tone out to two
//! render endpoints with independent route gains and live clock-drift
//! correction.
//!
//! Run from the workspace root on Windows with at least two active render
//! endpoints:
//!
//! ```text
//! cargo run -p wsm-app --example fanout_soak -- 60
//! ```
//!
//! The optional argument is the soak duration in seconds (default 60; use
//! `7200` for the two-hour soak). Output A plays at a steady 20% gain. Output B
//! alternates between 20% and 8% every two seconds so independent gains and
//! click-free ramps can be checked by ear. The console prints per-output fill,
//! underrun/overrun, and drift statistics once per second.
//!
//! Manual checklist:
//! - The same 440 Hz tone is audible on both endpoints.
//! - Output B changes level smoothly every two seconds; output A does not.
//! - During a two-hour run, underrun/overrun counts stay flat and ring fill
//!   stays near 1920 frames once drift locks.
//! - Unplugging output B prints an isolation message and output A continues.

#![allow(clippy::print_stdout, clippy::print_stderr)]

use std::f32::consts::TAU;
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

use wsm_audio::{
    GainRamp, INTERNAL_SAMPLE_RATE, MixBus, Output, OutputConfig, OutputSource, OutputStats,
    create_output,
};
use wsm_core::{AudioDevice, DeviceDirection};
use wsm_platform::{PlatformEvent, PlatformWorker};

const TONE_HZ: f32 = 440.0;
const ROUTE_GAIN_A: f32 = 0.20;
const ROUTE_GAIN_B_LOW: f32 = 0.08;
const ROUTE_GAIN_B_HIGH: f32 = 0.20;
/// 5 ms stereo block at 48 kHz.
const BLOCK_FRAMES: usize = 240;
/// 8 blocks = 40 ms, matching the default output target fill.
const PREFILL_BLOCKS: usize = 8;
const CHANNELS: usize = 2;

struct SoakOutput {
    output: Output,
    source: Option<OutputSource>,
    device_name: String,
    bus: MixBus,
    route_gain: GainRamp,
    toggles_gain: bool,
    gain_high: bool,
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("fanout_soak: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let seconds = std::env::args()
        .nth(1)
        .map(|value| value.parse::<u64>())
        .transpose()?
        .unwrap_or(60)
        .max(1);
    let duration = Duration::from_secs(seconds);

    let devices = render_devices()?;
    let selected = select_two(devices)?;

    let mut outputs = Vec::with_capacity(selected.len());
    for (index, device) in selected.iter().enumerate() {
        let config = OutputConfig {
            device: device.id,
            initial_gain: 1.0,
            ..OutputConfig::default()
        };
        let (output, source) = create_output(config)?;
        let (gain, toggles_gain) = if index == 0 {
            (ROUTE_GAIN_A, false)
        } else {
            (ROUTE_GAIN_B_HIGH, true)
        };
        outputs.push(SoakOutput {
            output,
            source: Some(source),
            device_name: device.name.clone(),
            bus: MixBus::new(BLOCK_FRAMES),
            route_gain: GainRamp::with_default_ramp(gain),
            toggles_gain,
            gain_high: true,
        });
    }

    // Prime both rings before starting the render threads so the first
    // callback already has a full target fill.
    let silence = vec![0.0_f32; BLOCK_FRAMES * CHANNELS];
    for entry in &mut outputs {
        for _ in 0..PREFILL_BLOCKS {
            if entry.output.push_mix(&silence) == 0 {
                return Err(format!("could not prime output {}", entry.device_name).into());
            }
        }
        let source = entry
            .source
            .take()
            .ok_or_else(|| format!("missing source for {}", entry.device_name))?;
        entry.output.start(source)?;
        println!(
            "started {} ({}) at route gain {:.2}",
            entry.device_name,
            entry.output.device(),
            entry.route_gain.current()
        );
    }

    let step = TAU * TONE_HZ / INTERNAL_SAMPLE_RATE as f32;
    let mut phase = 0.0_f32;
    let mut source_buffer = vec![0.0_f32; BLOCK_FRAMES * CHANNELS];
    let started = Instant::now();
    let mut produced_frames = 0_u64;
    let mut last_toggle = started;
    let mut next_report = started + Duration::from_secs(1);
    let mut failure: Option<String> = None;

    while started.elapsed() < duration {
        let elapsed_frames =
            (started.elapsed().as_secs_f64() * f64::from(INTERNAL_SAMPLE_RATE)).floor() as u64;
        while produced_frames < elapsed_frames {
            for frame in source_buffer.as_chunks_mut::<2>().0 {
                let sample = phase.sin() * 0.9;
                phase += step;
                if phase >= TAU {
                    phase -= TAU;
                }
                frame[0] = sample;
                frame[1] = sample;
            }
            for entry in &mut outputs {
                if !entry.output.is_active() {
                    continue;
                }
                entry.bus.begin();
                if !entry.bus.mix(&source_buffer, &mut entry.route_gain) {
                    return Err("source block did not match mix bus length".into());
                }
                let pushed = entry.output.push_mix(entry.bus.finish());
                if pushed != BLOCK_FRAMES {
                    return Err(format!(
                        "output {} accepted {pushed} of {BLOCK_FRAMES} frames",
                        entry.device_name
                    )
                    .into());
                }
            }
            produced_frames += BLOCK_FRAMES as u64;
        }

        if last_toggle.elapsed() >= Duration::from_secs(2) {
            last_toggle = Instant::now();
            for entry in &mut outputs {
                if entry.toggles_gain && entry.output.is_active() {
                    entry.gain_high = !entry.gain_high;
                    let target = if entry.gain_high {
                        ROUTE_GAIN_B_HIGH
                    } else {
                        ROUTE_GAIN_B_LOW
                    };
                    entry.route_gain.set_target(target);
                }
            }
        }

        for entry in &mut outputs {
            if let Some(error) = entry.output.poll_health() {
                println!("isolated {} ({error})", entry.device_name);
            }
        }
        if outputs.iter().all(|entry| !entry.output.is_active()) {
            failure = Some("all outputs stopped".to_owned());
            break;
        }

        if Instant::now() >= next_report {
            next_report += Duration::from_secs(1);
            println!("--- t = {:.1}s ---", started.elapsed().as_secs_f32());
            for entry in &mut outputs {
                if let Some(error) = entry.output.poll_health() {
                    println!("isolated {} ({error})", entry.device_name);
                }
                print_output(
                    &entry.device_name,
                    entry.output.stats(),
                    entry.route_gain.current(),
                    entry.output.is_active(),
                );
            }
        }

        thread::sleep(Duration::from_millis(2));
    }

    for entry in &mut outputs {
        if let Some(error) = entry.output.poll_health() {
            println!("isolated {} ({error})", entry.device_name);
        }
        print_output(
            &entry.device_name,
            entry.output.stats(),
            entry.route_gain.current(),
            entry.output.is_active(),
        );
        if let Err(error) = entry.output.stop() {
            println!("stop {} failed: {error}", entry.device_name);
        }
    }

    if let Some(message) = failure {
        return Err(message.into());
    }
    Ok(())
}

fn print_output(name: &str, stats: OutputStats, route_gain: f32, active: bool) {
    println!(
        "{name}: active={active} gain={route_gain:.3} fill={} pushed={} consumed={} filled={} underruns={}/{} overruns={} dropped={} clocks={} locked={} est={:.1}ppm ratio={:.1}ppm slips=+{}/-{}",
        stats.ring_buffered_frames,
        stats.frames_pushed,
        stats.frames_consumed,
        stats.frames_filled,
        stats.underrun_events,
        stats.underrun_frames,
        stats.ring_overruns,
        stats.ring_dropped_frames,
        stats.clock_samples,
        stats.drift_locked,
        stats.estimated_ppm,
        stats.ratio_ppm,
        stats.slip_inserts,
        stats.slip_drops,
    );
}

fn render_devices() -> Result<Vec<AudioDevice>, Box<dyn std::error::Error>> {
    let worker = PlatformWorker::spawn()?;
    worker.refresh()?;

    let deadline = Instant::now() + Duration::from_secs(3);
    let mut devices = Vec::new();
    while Instant::now() < deadline && devices.is_empty() {
        for event in worker.drain_events() {
            if let PlatformEvent::DevicesSnapshot(snapshot) = event {
                devices = snapshot
                    .into_iter()
                    .filter(|device| {
                        device.direction == DeviceDirection::Render && device.is_available()
                    })
                    .collect();
            }
        }
        if devices.is_empty() {
            thread::sleep(Duration::from_millis(20));
        }
    }
    Ok(devices)
}

fn select_two(
    mut devices: Vec<AudioDevice>,
) -> Result<Vec<AudioDevice>, Box<dyn std::error::Error>> {
    devices.sort_by_key(|device| (!device.is_default, device.id.get()));
    if devices.len() < 2 {
        return Err("need at least two active render endpoints for the fan-out soak".into());
    }
    devices.truncate(2);
    Ok(devices)
}
