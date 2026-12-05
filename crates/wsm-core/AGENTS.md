# wsm-core — Agent Instructions

Read the root `AGENTS.md` first. This file only adds constraints for the domain
crate; the root rules still apply.

`wsm-core` is the pure domain model: identifiers, devices, applications, sessions,
volume, routing rules, and state. It is the stable center of the workspace.

## Hard boundaries

- No dependency on `windows`, COM, WASAPI, `gpui`, `wsm-platform`, `wsm-audio`,
  `wsm-app`, or `wsm-store`. Only general-purpose crates (for example `serde`,
  `thiserror`) are allowed, and each new dependency needs a reason.
- No I/O, no threads, no clocks, no platform handles, no GPUI types.
- Never store transient COM handles, raw endpoint strings, or OS resource IDs in
  domain values. The platform layer owns the mapping; the domain owns stable,
  opaque identifiers.

## Modeling rules

- Represent identifiers with the newtypes in `ids.rs` (`DeviceId`,
  `ApplicationId`, `SessionId`, `RouteId`, `ProfileId`). Never pass bare `u64`,
  `u32`, or `String` where a domain type exists.
- Keep formats explicit: sample rate, channel count, and sample format must be
  visible on `AudioFormat`; validate non-zero and sane values with typed errors.
- `Volume` is the single source of gain normalization and dB conversion. Do not
  add a second volume representation elsewhere.
- `RoutingGraph` owns route identity and invariants. A route is unique by
  (application, destination device); fan-out is represented by multiple routes,
  never by a single multi-destination route.
- `Route::effective_gain` is the only place where `enabled`, `mute`, and user gain
  collapse into a linear gain. Do not duplicate that logic in the engine or UI.
- Separate saved configuration from runtime state. Fields that describe
  "currently reachable" must not destroy the configured route.

## Testing

- Unit-test every validator, invariant, and conversion.
- Cover duplicate-route rejection, fan-out, mute/enable collapse, format
  validation, and volume clamping.
- Domain tests must run without Windows or audio hardware.
- Keep tests deterministic; compare floats with an epsilon, not `==`.
