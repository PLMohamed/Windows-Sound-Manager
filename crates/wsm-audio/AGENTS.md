# wsm-audio — Agent Instructions

Read the root `AGENTS.md` first. This file only adds constraints for the audio
engine crate; the root rules still apply.

`wsm-audio` owns capture, resampling, channel mapping, mixing, fan-out, clock
drift, and the audio threads. It depends on `wsm-core` and exposes the
`AudioEngine` boundary used by the application.

## Real-time safety (non-negotiable)

The audio callback path is sacred. On it, do **not**:

- allocate or free heap memory;
- acquire blocking locks or wait on another thread;
- write logs, touch disk, do network I/O, or call into the UI;
- grow an unbounded queue or buffer;
- panic.

Do:

- preallocate everything at stream start and keep bounded ring buffers;
- use lock-free SPSC structures or atomics for cross-thread state;
- count underruns, overruns, deadline misses, and dropped frames, and recover;
- reset ramp/limiter state on stream start, not on every buffer.

## Formats and signal integrity

- Output the engine's explicit internal format; convert at the edges. Keep sample
  rate, channel layout, and sample type visible in code.
- Prefer WASAPI autoconversion where available; use a fallback resampler only when
  necessary and account for its latency.
- Apply per-route gain between source and output mix. Mute is a zero target gain
  with preserved state, not a stream teardown.
- Ramp gain changes (short, click-free) and run a limiter plus a final clamp so the
  sum never exceeds full scale.
- Never assume two endpoints share a clock. Estimate each output's consumption and
  correct drift gradually; never hard-reset an audible ring.

## Lifecycle and failure

- The engine owns processing timing. The UI sends commands over a channel; it
  never drives the clock.
- Apply the same desired graph twice as a no-op (idempotent reconciliation).
- Adding capture/render starts resources exactly once; removing a route releases
  them.
- A failing source or output must not stop the others. Isolate failures, report
  them as typed errors/events, and keep running.
- On device loss, stop that output cleanly and report it; do not crash or block.

## Boundaries

- No GPUI, no UI types, no persistence.
- Do not reach into `wsm-platform` internals; depend on `wsm-core` domain types and
  the documented engine boundary.
- Keep the engine behind `AudioEngine` so a future driver-backed implementation can
  replace the user-mode one without touching the UI.

## Testing

- Unit-test pure mixer, ramp, limiter, ring-buffer, and drift logic without audio
  hardware.
- Add synthetic-run tests for xrun counters and long-run stability where practical.
- Manual two-output listening and soak tests belong to the phase tasks; record
  what was actually run.
