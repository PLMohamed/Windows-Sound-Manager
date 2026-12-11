# wsm-app — Agent Instructions

Read the root `AGENTS.md` first. This file only adds constraints for the GPUI
application crate; the root rules still apply.

`wsm-app` is the composition root and the only place GPUI is allowed. It owns
windows, views, theme tokens, the controller, and the wiring between UI intent and
the platform/audio/store crates.

## GPUI boundaries

- All GPUI code lives here. No `gpui` dependency or type may appear in any other
  crate.
- Views render state; they do not implement behavior. Keep audio, routing rules,
  and platform calls out of event handlers and render functions.
- Keep GPUI/UI state separate from engine and platform state. The controller
  translates between them.
- Notify views when engine/platform state changes; never let a view call into COM
  or the audio thread.
- Prefer the workspace-pinned GPUI version. Do not float or upgrade it as a side
  effect of an unrelated task.

## Composition rules

- `wsm-app` may depend on `wsm-core`, `wsm-platform`, `wsm-audio`, and
  `wsm-store`. It composes them; it does not duplicate their logic.
- Route changes go through the controller, which validates against the domain and
  sends commands to the engine. Never mutate engine state directly from a view.
- Read user-facing text/state from domain values; do not reconstruct business
  rules in the UI.
- Do not add a reverse dependency: other crates must not depend on `wsm-app`.
- Start-up order matters: load settings before opening the window so theme and
  routing restore without flashing or racing.

## UI quality

- Use the design system in `src/theme/` and `src/ui/`, and follow
  `UI_GUIDELINES.md`; no hard-coded colors, sizes, durations or radii.
- Provide loading, empty, error, disabled, and focus/hover states.
- Keep layouts usable at the minimum window size and with many devices/apps.
- Preserve keyboard reachability and visible focus; drag-and-drop always has a
  menu or keyboard equivalent.

## Testing

- Unit-test the controller's pure translation/diff logic where it is not tied to
  GPUI.
- Manual visual checks at common scale factors are part of done for UI tasks.
- Do not claim a screen works because a component compiles; exercise it.
