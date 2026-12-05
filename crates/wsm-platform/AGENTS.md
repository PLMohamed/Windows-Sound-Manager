# wsm-platform — Agent Instructions

Read the root `AGENTS.md` first. This file only adds constraints for the Windows
platform crate; the root rules still apply.

`wsm-platform` owns everything that talks to Windows: COM, `IMMDevice`,
`IAudioClient`, endpoint volume, sessions, and device/session notifications. It
depends on `wsm-core` and returns owned domain values across the boundary.

## COM and lifetime

- Initialize COM only on the platform worker thread, never on the GPUI thread.
- Use the `ComApartment` guard; keep it alive for the full worker lifetime and
  call `CoUninitialize` exactly once. Treat `S_FALSE` from `CoInitializeEx` as
  success and still balance it.
- Respect apartments: WASAPI objects live on the thread that created them. Do not
  move a COM object across threads unless its interface explicitly allows it.
- Unregister notification clients before dropping the worker. Never let a COM
  callback run into a torn-down engine.
- Translate every `HRESULT` into a typed `PlatformError` with the code. No silent
  success on failure paths.

## API rules

- Use WASAPI through the `windows` crate (the workspace-pinned version).
- Prefer documented APIs. Isolate any undocumented interface (for example
  `IPolicyConfig` for default-device changes) behind a narrow adapter with a
  documented fallback such as opening Windows sound settings.
- Distinguish render endpoints from capture endpoints and from audio sessions.
  They use different APIs and have different lifetimes.
- Handle device state transitions (`Active`, `Disabled`, `Unplugged`,
  `NotPresent`) explicitly. Represent unavailable devices; do not silently drop
  them.
- Handle hotplug and session notifications by translating callbacks into owned
  `PlatformEvent` values and sending them over the event channel. Never call UI
  code from inside a COM callback.
- Never assume an endpoint ID or device ID is permanent. Expect driver updates and
  reconnects to change them; surface a repair path rather than deleting state.

## Boundaries

- No GPUI types, no UI state, no view logic.
- No audio mixing, resampling, or scheduling. Capture/render stream handling that
  belongs to the engine goes in `wsm-audio`, not here.
- Return owned `wsm-core` values; do not leak `windows` types into other crates.
- Windows-only code must be behind `#[cfg(windows)]` or confined to this crate so
  the rest of the workspace stays compilable and testable.

## Testing

- Unit-test pure mapping logic (form-factor mapping, HRESULT mapping, ID mapping).
- Add Windows integration tests where practical; gate them so non-Windows builds
  still compile.
- Manual verification against Windows sound settings and the volume mixer is part
  of done for discovery, volume, and notification tasks.
