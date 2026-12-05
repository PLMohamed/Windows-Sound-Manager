# wsm-store — Agent Instructions

Read the root `AGENTS.md` first. This file only adds constraints for the
persistence crate; the root rules still apply.

`wsm-store` owns configuration, profiles, and on-disk persistence. It depends on
`wsm-core` for domain types and must not depend on Windows, audio, or GPUI crates.

## Format and compatibility

- Use TOML + Serde for settings and profiles.
- Always carry an explicit schema version. Reject unknown future versions with a
  clear error instead of guessing, and make migrations additive.
- Persist only stable domain values (IDs, gain, mute, enabled, names). Do not
  serialize platform handles, transient runtime state, or COM objects.
- A route may be saved while its device is disconnected. Persistence must not
  prune configured routes just because a device is temporarily absent.

## Safety

- Write atomically: write a temporary file, then rename, so a crash cannot leave a
  corrupt file.
- Never store secrets in plaintext settings, and never log file contents that may
  contain them.
- Do not let a corrupt or partial file prevent the application from starting;
  fall back to defaults and surface a visible warning.
- Validate imported profiles against the current domain rules and device catalog;
  sanitize any user-controlled file names.

## Boundaries

- No Windows, COM, WASAPI, audio processing, GPUI, or thread-timing logic.
- Do not enforce routing rules here; the domain owns invariants. The store only
  loads and saves what the domain defines.
- Keep the public surface small: load, save, list, apply-adjacent operations.
  Application-level policy (when to save, when to apply a profile) belongs to the
  controller.

## Testing

- Round-trip tests for every persisted type.
- Tests for unknown schema versions, malformed TOML, missing devices, and atomic
  write failure.
- Tests must run without Windows or audio hardware.
