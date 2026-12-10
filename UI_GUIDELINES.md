# UI guidelines

Status: binding for `wsm-app`. Read this before adding or changing a screen.

The design system lives in two modules and nothing else:

| Module | Owns |
|---|---|
| `crates/wsm-app/src/theme/` | Colors per mode, spacing, type, control sizes, radii, motion, elevation, WCAG math |
| `crates/wsm-app/src/ui/` | Buttons, badges, cards, headers, toolbars, status lines, messages, tooltips, focus handles |

A view may compose these, but it may not contain a literal color, font size,
spacing value or duration. If a value is missing, use the nearest step; do not
invent one.

---

## 1. Tokens

### Color roles

Named by purpose, never by hue. Views never branch on theme mode.

| Role | Use |
|---|---|
| `background` | Page background |
| `surface`, `surface_hover`, `surface_active` | Cards, rows, and their hover/press states |
| `border` | Decorative separators and card outlines (no contrast requirement) |
| `border_strong` | Meaningful boundaries: inputs, region dividers (≥ 3:1) |
| `border_focus` | Keyboard focus ring (≥ 3:1, never accent-derived) |
| `text`, `text_muted`, `text_disabled` | Primary, secondary, disabled text |
| `on_accent` | Text on an accent fill (black or white, whichever wins) |
| `accent`, `accent_hover`, `accent_pressed` | Accent fills |
| `accent_text` | Accent used as text; always adjusted to clear 4.5:1 |
| `accent_subtle` | Selected rows, accent badges |
| `success`, `warning`, `danger` (+ `*_subtle`) | Status |
| `shadow` | The only elevation color |

Modes: `Dark`, `Light`, `HighContrast`. `Theme::resolve` maps the GPUI window
appearance (Light/VibrantLight → Light, Dark/VibrantDark → Dark) and lets the OS
high-contrast flag win over both. A system accent color is applied only after it
is proven readable; high contrast ignores it on purpose.

Contrast is enforced by tests, not review: every text pair is asserted at 4.5:1
and every boundary/focus pair at 3:1, in all three modes
(`theme/palette.rs` and `theme/contrast.rs`). Disabled text is exempt, as WCAG
allows, but must still be visually distinct from enabled text.

### Spacing (4px grid)

`XXS 2 · XS 4 · SM 6 · MD 8 · LG 12 · XL 16 · XXL 24 · XXXL 32`

### Type

`MICRO 11 · XS 12 · SM 13 · BASE 14 · LG 16 · XL 20 · DISPLAY 24`

Weights: 400 body, 500 control labels, 600 headings. Uppercase is reserved for
micro kickers and badge labels; everything else is sentence case.

### Controls

`XS 24 · SM 28 · MD 32` heights. Minimum interactive target is 24px, the
Windows desktop floor; rows are at least 32px apart.

### Radius

`sm 4 · md 6 · lg 8 · xl 12 · full` — the GPUI Tailwind suffixes
(`rounded_sm/md/lg/xl/full`) map to this scale.

### Elevation

Cards use borders, not shadows. The only shadow is
`Theme::floating_shadow`, for surfaces that genuinely float (tooltips). Flat UI
is the default.

### Motion

`FAST 120ms · BASE 180ms`. All animation is gated behind
`Theme::transition(...)`, which returns `None` when Windows reports the user has
disabled animations. Reduced motion is immediate, not merely faster.

---

## 2. Components and states

Every component exposes the same contract where the state applies:

| Component | default | hover | pressed | focused | selected | disabled | loading |
|---|---|---|---|---|---|---|---|
| Button (Primary/Secondary/Ghost/Danger) | yes | yes | yes | ring | — | yes | label + `…`, disabled |
| Icon button | yes | yes | yes | ring | — | yes | — |
| Nav item | yes | yes | yes (active) | ring | accent wash | — | — |
| Badge | yes | — | — | — | — | — | — |
| Card | yes | — | — | — | default-device border | — | — |
| Message | yes | — | — | — | — | — | animated dot |
| Status line | yes | — | — | — | — | — | animated dot |
| Tooltip | yes | — | — | — | — | — | — |

Rules:

- Focus is always visible and drawn as an outer shadow, so it never shifts
  layout.
- Disabled controls keep their space and their label; they are excluded from
  hover, press, focus and keyboard activation.
- Loading is a label plus `…` and a disabled action, never a silent no-op.
- One primary action per surface. Destructive actions are never primary and are
  never filled.

---

## 3. Keyboard and mouse

- Every interactive element registers a `FocusHandle` (see `ui/focus.rs`), so
  tab order follows render order: sidebar, then the content toolbar, then rows,
  then the status bar (non-interactive).
- Enter and Space activate buttons and nav items. Modified Space
  (Ctrl/Alt/Win/Fn) is left to shortcuts.
- Shortcuts use the Windows convention: Enter confirms, Esc closes the
  innermost overlay. No overlay exists yet; when one is added, Esc must close it
  and focus must return to the control that opened it.
- Drag-and-drop is never the only way to do something: every drag interaction
  added later needs a menu or keyboard equivalent (see the routing phase).
- Clicks, double-clicks and right-clicks use the Windows defaults; a
  right-click context menu is expected on rows once rows become actionable.
- Icon-only controls always have a tooltip that repeats their accessible name.
  Hover changes the cursor only on truly interactive elements.

---

## 4. Windows and feedback

- The window uses native decorations and native controls; dragging, snapping,
  maximize and full screen are provided by Windows.
- Minimum window size is 960×640 (`theme::layout`). Below that the sidebar and
  device rows stop being usable.
- Default size is 1180×760. Remembering position and size across launches is
  phase 6 work (settings persistence), not implemented yet.
- One window. Multi-window behaviour is undefined and must be designed before
  it is introduced.

Feedback hierarchy:

| Mechanism | Use |
|---|---|
| Inline message | Default. Loading, empty, error, planned. Stays while the condition holds, next to the action |
| Tooltip | Explains a control; never the only place information exists |
| Toast | Background events the user must notice; deferred until such events exist |
| Modal | Confirmation of a destructive action only. Must name the object and the consequence, with Cancel as the default |

Destructive actions: prefer undo. When undo is not possible, confirm; never
confirm twice, and never disable Cancel.

Error messages state what failed, why, and what the user can do next. They never
show raw HRESULTs; those belong in the log.

---

## 5. Platform conventions (Windows 11, Fluent)

- Window buttons stay in the native top-right position; no custom title bar.
- Dialog buttons follow Windows order (OK/Cancel, affirmative first) and the
  default button is affirmative unless the action is destructive.
- Menus and settings live where Windows users look: application menu in the
  title area, settings in its own section reachable from the sidebar.
- Capitalization: sentence case for labels, titles, messages and buttons.
  Uppercase only for micro kickers and short badge words (`DEFAULT`, `MUTED`).
- Ellipsis: `…` marks a command that needs more input (`Save as…`,
  `Import…`). A command that runs immediately has no ellipsis. Progress uses
  `…` too, never a fake progress bar.
- Terminology is fixed: *endpoint* (Windows audio device), *device*, *session*,
  *application*, *route*, *route volume*, *device volume*. Route volume and
  device volume are different concepts and are never called just "volume".
- Numbers, sizes and dates follow the user's regional format; strings are
  centralized so localization can replace them later.

---

## 6. Accessibility

Guaranteed today:

- Contrast: asserted in unit tests for all three modes.
- Focus: visible ring on every keyboard-reachable control.
- Color is never the only signal: status lines pair a dot with text, badges
  carry words, meters must expose a number.
- Reduced motion: honored through `Theme::transition`.
- Tooltips repeat accessible names; no icon-only action is unlabeled in text.
- Text scales with the system DPI; all sizes are logical pixels, so 100–200%
  scaling stays proportional.

Known gaps, tracked in `docs/phases/phase-07-ux/07-02-accessibility.md`:

- GPUI 0.2.2 exposes no accessibility tree (no `accesskit`, no `aria_*` API), so
  screen readers cannot announce names, roles or states yet. This is a
  framework limitation, not a design decision. Text alternatives are the
  current mitigation; the gap must be closed when GPUI supports it.
- Right-to-left layout and bidi text are unsupported by GPUI 0.2.2. Layouts
  must not rely on left-to-right assumptions beyond flex direction, and strings
  stay centralized.
- High contrast is read at startup and when the window appearance changes; GPUI
  does not surface `WM_SETTINGCHANGE`, so a toggle while the app is running may
  only apply on the next appearance change or launch.

Manual checks required for any UI change (cannot be automated here): launch on
Windows 11, toggle light/dark and high contrast, run 100/150/200% scaling,
walk the screen with keyboard only.

---

## 7. Checklist mapping

| Area | Status |
|---|---|
| Platform conventions (native window controls, dialog order, menus, capitalization) | Documented; dialog/menu rules apply when those surfaces exist |
| Color, type, spacing, radius, elevation, motion tokens by purpose | Met |
| Light, dark, high contrast, accent | Met (accent applied only when readable) |
| Fonts and density | Met (system font, three control heights) |
| 100–200% scaling, mixed DPI | Scale-correct by construction; manual verification pending |
| Component states, loading/error/inactive | Met for shipped components |
| Keyboard, tab order, Enter/Esc | Met for shipped screens; Esc applies when overlays exist |
| Context menus, double-click, drag and drop, multi-select | Not implemented yet; rules defined above |
| Tooltips and cursors | Met for shipped controls |
| Minimum size, resizing, multi-window | Min size met; multi-window undefined by design |
| Remember window position/size | Planned (phase 6, `wsm-store`) |
| Inline/toast/modal/undo rules | Defined; inline implemented, toast/modal deferred |
| Contrast 4.5:1 / 3:1 | Met and unit-tested |
| Screen-reader names/roles/states | Blocked by GPUI 0.2.2 |
| Focus visible, not color-only | Met |
| Reduced motion, text scaling | Met / scale-correct |
| Terminology, ellipses | Met |
| Empty, offline, long-running, large data, crash recovery | Empty/loading/error/planned met; offline and large-data states belong to the feature phases |
| Translations, RTL, local formats | Strings centralized; RTL blocked by GPUI 0.2.2 |
| Visual hierarchy, spacing, typography, palette, radius, shadows, whitespace, icons, gradients | Met (one accent, no gradients, no decorative shadows) |
| Navigation, layout, grouping, containers, responsive, reading width | Met for the shell; responsive below 960px is out of scope for a desktop app |
| Forms, search, filtering, sorting | No forms yet; rules apply when they arrive |
| Animations, layout shifts, clickability | Met (no layout-shifting focus, motion gated) |

---

## 8. Adding a screen

1. Read the section's `docs/phases` task and this file.
2. Take the theme as a parameter; do not read global state.
3. Compose `ui::` components; add a component only when it will be reused.
4. Cover loading, empty, error, disabled and hover/focus in the same change.
5. Give every interactive element a focus handle from `FocusBank` and a label
   that makes sense without the icon.
6. Add contrast pairs to the palette test if you introduce a new color role.
7. Run `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
   `cargo test --workspace`, then exercise the screen manually on Windows 11.
