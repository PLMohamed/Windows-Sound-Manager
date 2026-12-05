# Windows Sound Manager — Agent Instructions

This file is the authoritative rulebook for any automated agent (and any human
contributor) working in this repository. It applies to the whole workspace.
Crate-level `AGENTS.md` files add constraints; they never override this file. If a
crate file appears to conflict with this one, stop and report the conflict instead
of choosing silently.

Read this file before changing code. Then read the crate-level file for the crate
you are about to touch, and the relevant material in `docs/` (see below).

## Where the source of truth lives

- `docs/VISION.md` — product scope and non-goals.
- `docs/ARCHITECTURE.md` — system shape, threading, lifecycle, failure model.
- `docs/ROADMAP.md` — phases, tasks, status, ordering.
- `docs/adr/` — binding architectural decisions (ADR 0001–0003).
- `docs/phases/` — one implementation document per task.
- `docs/DEFINITION_OF_DONE.md` — what completes a task.

`docs/` is gitignored by design. It is the working plan, not shipped code. Do not
commit it and do not move its content into tracked files without being asked.

The product: a Windows application that routes the audio of one application to
multiple physical output devices, with independent gain and mute per
application-to-device connection. Windows 11 22H2+ is the baseline. The first
release is user mode only, built on WASAPI process loopback.

---

## A. Workspace architecture and dependency direction

The workspace has five crates with one-way dependencies. The direction is
**non-negotiable**.

```
                    wsm-app
          ┌───────────┼───────────┐
          │           │           │
   wsm-platform    wsm-audio   wsm-store
          │           │           │
          └───────────┼───────────┘
                    wsm-core
```

| Crate | Owns |
|---|---|
| `wsm-app` | GPUI UI, application composition, controller wiring, view state |
| `wsm-platform` | Windows APIs, COM, WASAPI, endpoint/session discovery, notifications |
| `wsm-audio` | Capture, mixing, resampling, fan-out, clock-drift correction, audio threads |
| `wsm-core` | Pure domain model, identifiers, routing rules and invariants, state types |
| `wsm-store` | Persistence, configuration, profiles, TOML serialization |

Dependency rules:

- `wsm-core` depends on **no other project crate**, and on no Windows, GPUI,
  WASAPI, audio, or persistence crate. It is pure Rust.
- `wsm-platform` depends on `wsm-core`. All Windows/COM/WASAPI code lives here.
- `wsm-audio` depends on `wsm-core`. All audio processing and mixing live here.
- `wsm-store` depends on `wsm-core` **only** (for domain serialization). The core
  must never depend on storage. The application composes these layers.
- `wsm-app` composes the other crates. It is the only crate that depends on GPUI.
- No circular dependencies. No dependencies between crates that are not related in
  the graph above (for example, `wsm-platform` must not depend on `wsm-audio`).
- Use traits/interfaces at crate boundaries where an implementation must be
  replaceable (for example `AudioEngine`, `DeviceProvider`, `SessionProvider`,
  `SettingsStore`). Keep those boundaries narrow.
- The diagram is conceptual. **Enforce the real graph in `Cargo.toml`.** Do not
  assume a rule is respected just because the picture says so; verify the
  manifests.

If a change would require a dependency edge that does not match this graph, that
is an architectural change: stop, explain it, consult the relevant ADR, and update
the documentation before coding.

---

## B. Real-time audio is a special environment

This is the most important rule in the file. Audio callbacks have different
requirements from ordinary application code.

The agent MUST:

- Avoid heap allocations in real-time audio callbacks.
- Avoid blocking mutexes and synchronous locks in audio callbacks.
- Never perform disk I/O, logging, network requests, or UI work in the audio
  callback.
- Avoid unbounded queues and uncontrolled buffer growth.
- Use bounded, preallocated buffers and appropriate ring buffers.
- Handle buffer underruns and overruns explicitly (count and recover; do not hide).
- Keep sample formats and channel layouts explicit.
- Handle sample-rate mismatches correctly.
- Account for clock drift between physical output devices.
- Prevent clipping and unexpected gain accumulation.
- Handle device removal and reconnection without crashing the engine.

A particularly important rule:

> **Never let the GPUI thread control the timing of audio processing.**

UI commands are communicated to the engine through a command channel. The audio
engine owns its processing lifecycle. The UI observes state; it does not drive the
audio clock.

---

## C. Respect Windows audio APIs

The agent MUST:

- Use WASAPI through the `windows` crate.
- Prefer official, documented Windows APIs over undocumented interfaces. Any use
  of an undocumented interface (for example `IPolicyConfig`) must be isolated,
  best-effort, feature-gated if practical, and documented as a risk with a
  fallback.
- Isolate COM initialization and lifetime management (see `wsm-platform`).
- Respect COM apartment requirements. WASAPI objects live on the thread that
  created them.
- Handle `HRESULT` errors explicitly and map them to typed errors.
- Handle device enumeration changes and audio-session lifecycle notifications.
- Distinguish between **render endpoints** and **audio sessions**. They are
  different concepts with different APIs.
- Account for Windows default-device changes.
- Respect the minimum supported Windows version (Windows 11 22H2+).
- Never silently fall back to an unsupported audio implementation. Unsupported
  cases must be surfaced in the UI, not hidden.

For process loopback: capturing an **application's** audio and capturing an
**ordinary endpoint's** audio are different operations. Do not treat them as
interchangeable. The product is built on process loopback; endpoint capture is a
different product with different routing capabilities.

---

## D. Write testable and maintainable Rust

The agent MUST:

- Prefer ownership and borrowing over unnecessary cloning.
- Avoid unnecessary `Arc<Mutex<T>>`; justify shared mutable state and keep it off
  the audio path.
- Use strong domain types instead of passing unrelated primitive values around.
- Make error types meaningful and descriptive; map low-level failures to typed
  errors at the boundary.
- Avoid `.unwrap()` and `.expect()` in production paths.
- Document public APIs and any non-obvious safety invariants.
- Keep functions focused and reasonably small.
- Use `Result` for recoverable failures.
- Use `tracing` for structured diagnostics **outside** real-time callbacks.
- Write unit tests for domain logic.
- Add integration tests for platform and audio behavior where practical.

Every `unsafe` block needs a `// SAFETY:` comment that states the invariants being
relied on. Do not silence compiler or Clippy warnings to make a build pass; fix the
cause or, if a suppression is genuinely justified, document it narrowly.

---

## E. Preserve audio routing correctness

The defining feature is routing one application to multiple physical devices with
independent controls. The following invariants are enforced:

- Each application has a stable identity, independent of its display name.
- Each route represents a specific application-to-device connection.
- Every route has its own gain and mute state.
- Muting one route must not mute the application's other routes.
- Changing one route's volume must not affect other routes.
- Removing a device must not corrupt the routing graph.
- Routing the same application to multiple devices must not produce duplicate
  audio on the same destination.
- The original Windows session must not remain audible alongside the software-
  routed output.
- Route changes must be handled safely while audio is playing.

Important architectural decision: **separate saved configuration from runtime
state.** A route can exist in the saved configuration while its destination device
is disconnected. Do not delete the user's configuration just because a device is
temporarily unavailable. Mark it unavailable and recover when the device returns.

Route volume is not the same as application volume, and neither is the same as
endpoint (device) volume. Keep the three concepts distinct in code and in the UI.

---

## F. Keep UI and audio engine independent

The UI represents application state; it does not implement audio behavior.

The agent MUST:

- Use domain/application commands to modify routing.
- Keep audio processing out of GPUI event handlers.
- Keep GPUI state separate from engine state.
- Avoid accessing Windows COM objects from UI components.
- Avoid putting business logic inside view rendering functions.
- Notify the UI when relevant engine or platform state changes.
- Ensure UI updates cannot block audio processing.

The controller is the only component allowed to translate user intent into engine
commands and to reconcile engine events back into UI/domain state.

---

## G. Verify every change

Before considering a task complete:

1. Run `cargo fmt --all --check`.
2. Run `cargo check --workspace`.
3. Run `cargo clippy --workspace --all-targets -- -D warnings`.
4. Run `cargo test --workspace`.
5. Verify Windows-specific behavior on a supported Windows environment.
6. Report checks that could not be performed, and why.

Because this repository began as a foundation scaffold, the agent must distinguish
honestly between:

- **Implemented and verified.**
- **Implemented but not tested.**
- **Partially implemented.**
- **Planned but not implemented.**

Never report a feature as working merely because its types or UI controls exist.
If the toolchain is unavailable, say so explicitly and mark the work unverified
rather than implying it compiles.

---

## H. Prohibited practices

| Area | Never do this |
|---|---|
| Architecture | Put Windows API calls inside `wsm-core`. |
| Architecture | Put GPUI code inside `wsm-platform`, `wsm-audio`, or `wsm-store`. |
| Architecture | Introduce circular crate dependencies. |
| Architecture | Make `wsm-core` depend on `wsm-store`. |
| Audio | Allocate memory inside real-time callbacks. |
| Audio | Perform blocking I/O or acquire blocking locks inside callbacks. |
| Audio | Use arbitrary sleeps to synchronize audio devices. |
| Audio | Assume two output devices share the same audio clock. |
| Audio | Assume all devices support the same sample rate or channel count. |
| Audio | Ignore buffer underruns, overruns, or clipping. |
| Routing | Treat application volume as equivalent to route volume. |
| Routing | Mute the entire application when only one route should be muted. |
| Windows | Assume device IDs remain valid forever. |
| Windows | Ignore COM apartment and object-lifetime requirements. |
| Rust | Use `unsafe` without a documented justification and safety invariants. |
| Rust | Add dependencies without a concrete reason. |
| Rust | Silence compiler or Clippy warnings to get a passing build. |
| UI | Perform audio processing on the UI thread. |
| Testing | Claim Windows audio functionality works based only on mocked tests. |
| Scope | Implement a virtual audio driver before the user-mode architecture is validated. |

---

## I. Fixed project decisions (do not invent alternatives)

These decisions have consequences across the architecture. Do not change them
independently.

| Decision | Required behavior |
|---|---|
| Minimum Windows version | Windows 11 22H2+ baseline. |
| Audio capture | WASAPI process loopback. |
| Audio format | Sample format, rate, and channel layout explicit everywhere. |
| Mixing | Floating-point (`f32`) internal mixing unless an ADR says otherwise. |
| Persistence | TOML + Serde. |
| Logging | `tracing`, never inside real-time callbacks. |
| UI | Workspace-pinned GPUI version (see `Cargo.toml`; currently `0.2.2`). |
| Driver | No virtual audio driver in the initial implementation. |
| Dependency changes | Explain why the dependency is needed before adding it. |
| Architecture changes | Consult existing ADRs and update documentation when necessary. |

Do not let a "simpler" implementation silently change the audio architecture.
Replacing per-process loopback capture with endpoint capture might look easier, but
it fundamentally changes the product's routing capabilities. That requires an ADR
and explicit approval, not an agent's judgement call.

---

## J. Rules specific to AI coding agents

### Before modifying code

- Read this root `AGENTS.md`.
- Read the relevant crate-level `AGENTS.md` and crate documentation.
- Inspect existing implementations before creating new abstractions.
- Check `docs/` for architecture decisions, roadmap items, and task specs.
- Identify which crate owns the functionality being modified.
- Understand existing types and interfaces before introducing replacements.
- Verify an API's documented behavior; do not assume it.

### While implementing

- Implement only what the task requires.
- Prefer extending existing abstractions over creating duplicate ones.
- Do not introduce speculative abstractions for hypothetical future requirements.
- Do not silently change public interfaces.
- Do not rewrite unrelated code.
- Do not remove existing functionality to simplify an implementation.
- Ask for clarification when a task conflicts with an architectural decision.

### After implementing

- Review the changes for architectural violations (especially dependency edges).
- Run formatting, compilation, linting, and tests as described in section G.
- Update documentation when behavior or architecture changes.
- Explicitly list incomplete functionality and known limitations.

### Reporting

Keep completion reports short and factual: what changed and in which files, the
architectural decisions that mattered, checks run and their results, any backend
or platform issues found, known limitations, and the branch/worktree state. Never
claim a check passed if it did not run.
