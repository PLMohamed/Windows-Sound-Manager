# Windows Sound Manager

Windows Sound Manager gives users control over how audio travels between
applications and physical audio devices. Instead of accepting the limited
routing that Windows exposes, the application owns a software routing and
mixing layer: any application can be sent to one or more output devices, and
each application-to-device connection has independent volume and mute controls.

> Status: Phase 0 foundations and Phase 1 device management are implemented. The
> workspace builds, all unit tests pass, and the GPUI shell opens on Windows 11
> (verified with Rust 1.100.1, VS 2022 Build Tools, and Windows SDK
> 10.0.22621). The Devices section enumerates render and capture endpoints,
> tracks hotplug/default changes, and controls endpoint volume and mute through
> WASAPI. The audio engine itself is not implemented yet.
>
> Manual hardware checks (list parity with Windows sound settings, USB/Bluetooth
> plug/unplug, and volume/mute against real endpoints) still need to be run on a
> Windows 11 machine with at least two output devices.

## Device management

- Enumerates render and capture endpoints, including disabled and unplugged
  devices, with stable IDs across refreshes and restarts. Stale `NOTPRESENT`
  entries that Windows keeps for old hardware are hidden, matching the default
  Sound settings view.
- Reads friendly names, device kind, mix format, endpoint volume, mute, and the
  default render/capture markers.
- Watches Windows endpoint notifications and refreshes the list without
  polling COM from the UI. Property-change and duplicate notifications are
  coalesced so an idle device list does not re-enumerate continuously.
- Controls endpoint volume and mute, and switches the default playback device
  in-app through the undocumented `IPolicyConfig` interface. If that interface
  is unavailable, the app falls back to the documented sound settings page.

## Product goals

- **Device management** — discover, monitor, and control speakers, headphones,
  Bluetooth devices, and the rest of the Windows render endpoints.
- **Application management** — discover applications producing audio and
  control their volume and mute state.
- **Audio routing** — choose which applications play through which devices.
- **Audio mixing** — one application can play through two or more devices, with
  independent volume for every application/device connection.

## Stack

| Layer | Choice |
|---|---|
| Language | Rust (edition 2024, stable toolchain) |
| UI | [GPUI](https://gpui.rs) 0.2.x |
| Audio | WASAPI through the `windows` crate |
| Capture | WASAPI process loopback (Windows 11 22H2+) |
| Persistence | TOML configuration via `serde` |
| Logging | `tracing` |

GPUI is pre-1.0. The workspace pins a single version and confines all GPUI usage
to `wsm-app` so framework upgrades stay contained.

## Platform baseline

The first supported target is **Windows 11 22H2 or newer**. Per-process loopback
capture officially requires Windows 10 build 20348 or later, which in practice
means Windows 11. Supporting older Windows versions requires a virtual audio
driver and is deliberately parked as a later phase.

## Workspace

```
crates/
  wsm-app/        GPUI binary, views, theme, application wiring
  wsm-core/       Pure domain model: devices, sessions, routes, volumes
  wsm-platform/   Windows COM, endpoint/session adapters, notifications
  wsm-audio/      Audio engine, mixing, ring buffers, resampling
  wsm-store/      Settings and profile persistence
```

Dependency direction is inward: `wsm-core` depends on nothing project-specific,
platform and audio crates depend on the domain, and `wsm-app` composes them.

Detailed planning material lives in the local `docs/` directory, which is
gitignored on purpose. It contains the roadmap, architecture notes, ADRs, and
one implementation document per task.

## Build

Prerequisites:

1. Windows 11 22H2+.
2. Rust stable via [rustup](https://rustup.rs).
3. Visual Studio 2022 Build Tools with **Desktop development with C++** and the
   Windows 10/11 SDK.

```powershell
cargo build --workspace
cargo run -p wsm-app
```

Checks:

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## Architecture at a glance

1. `wsm-platform` enumerates render endpoints and audio sessions, watches
   hotplug/default-device changes, and exposes stable domain values.
2. `wsm-audio` captures each routed application through WASAPI process
   loopback, mixes it in `f32`, and fans the result out to every target
   endpoint with per-route gain and drift correction.
3. The original application session is muted while routed so audio is not heard
   twice.
4. `wsm-core` holds the routing graph and is the single source of truth for the
   UI and the engine.
5. `wsm-store` persists routes, gains, and profiles.

The plan is user-mode first. A virtual audio driver is only considered after the
user-mode path has been validated.
