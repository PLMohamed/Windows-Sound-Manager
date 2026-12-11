# UI guidelines

Status: binding for `wsm-app`. Read this before adding or changing a screen.

The design system lives in three modules and nothing else:

| Module | Owns |
|---|---|
| `crates/wsm-app/src/theme/` | Colors per mode, spacing, type, control sizes, radius, motion, elevation, WCAG math |
| `crates/wsm-app/src/ui/` | Buttons, sliders, badges, cards, headers, toolbars, status lines, messages, tooltips, focus handles |
| `crates/wsm-app/src/views/` | Composition only. A view may not contain a literal color, font size, spacing value or duration. |

If a value is missing, use the nearest token; do not invent one.

---

## 1. Tokens

### Color roles

Named by purpose, never by hue. Views never branch on theme mode.

| Role | Use |
|---|---|
| `background` | Page background |
| `surface`, `surface_hover`, `surface_active` | Cards, rows, and their hover/press states |
| `border` | Decorative separators and card outlines (no contrast requirement, still visible) |
| `border_strong` | Meaningful boundaries: inputs, region dividers (≥ 3:1) |
| `border_focus` | Keyboard focus ring (≥ 3:1, never accent-derived) |
| `text`, `text_muted`, `text_disabled` | Primary, secondary, disabled text |
| `on_accent` | Text on an accent fill (≥ 4.5:1 on rest, hover, and pressed) |
| `on_accent_subtle` | Text on the accent wash; selection and accent badges |
| `accent`, `accent_hover`, `accent_pressed` | Accent fills |
| `accent_text` | Accent used as text on the page; always adjusted to clear 4.5:1 |
| `accent_subtle` | Selected rows and accent badges: mostly surface with a 24% accent wash |
| `success`, `warning`, `danger` (+ `*_subtle`) | Status |
| `shadow` | The only elevation color |

Modes: `Dark`, `Light`, `HighContrast`.

- `Theme::resolve` maps the GPUI window appearance (Light/VibrantLight → Light,
  Dark/VibrantDark → Dark) and lets the OS high-contrast flag win over both.
- A system accent is accepted as a fill. `on_accent` is chosen first, then hover
  and pressed move away from it so the text contrast can only increase. The
  wash uses `mix(surface, accent, 0.24)`, never the reverse.
- An accent that is almost the same color as the surface, or whose wash would
  be less than 1.3:1 away from the surface, falls back to the neutral hover or
  active surface; the accent dot and border still identify selection.
- High contrast is not a second brand palette. It maps `COLOR_WINDOW`,
  `COLOR_WINDOWTEXT`, `COLOR_HIGHLIGHT`, `COLOR_HIGHLIGHTTEXT`, `COLOR_GRAYTEXT`
  and `COLOR_HOTLIGHT` from the active Windows theme, so both dark and light
  high-contrast themes work. Selected and unselected nav items use the system
  highlight and window colors, which are different in a real theme.

Contrast is enforced by tests, not review. Every text pair is asserted at 4.5:1
and every boundary/focus pair at 3:1 in `theme/palette.rs`. Tests run for:

- the built-in dark, light and high-contrast palettes;
- eight real Windows accent colors (`#0078D4`, `#FFB900`, `#8764B8`, `#00B294`,
  `#E81123`, `#767676`, `#F2F2F2`, `#0A0A0A`) in light and dark;
- text on accent rest, hover and pressed fills;
- surface/background ≥ 1.15:1, border/surface ≥ 1.45:1 and selected/unselected
  surface ≥ 1.3:1 separation.

Disabled text is exempt from WCAG text contrast, as the standard allows, but it
must still be visually distinct from enabled text.

### Spacing (4px grid)

`ZERO 0 · XXS 2 · XS 4 · SM 6 · MD 8 · LG 12 · XL 16 · XXL 24 · XXXL 32`

### Type

`MICRO 11 · XS 12 · SM 13 · BASE 14 · LG 16 · DISPLAY 24`

Weights: 400 body, 500 control labels, 600 headings. Uppercase is reserved for
micro kickers and badge labels; everything else is sentence case.

### Controls and shapes

`XS 24 · SM 28 · MD 32` heights. Minimum interactive target is 24px, the
Windows desktop floor; rows are at least 32px apart.

Dots, bullets, the brand mark and the slider track use `theme::size`. The
editable volume value uses `theme::layout::NUMERIC_WIDTH`; the slider uses
`theme::layout::SLIDER_MIN_WIDTH`.

### Radius

GPUI has no generic `radius(px)` API, so `theme::radius::Radius` wraps the
Tailwind suffix methods and is the only radius API views may use:

| Token | GPUI suffix | Pixels |
|---|---|---|
| `Radius::Md` | `rounded_md` | 6 |
| `Radius::Lg` | `rounded_lg` | 8 |
| `Radius::Full` | `rounded_full` | pill |

### Elevation

Cards use borders, not shadows. The only shadow is
`Theme::floating_shadow`, for surfaces that genuinely float (tooltips). Flat UI
is the default.

### Motion

`BASE 180ms` for entrances, `PULSE 1200ms` for the loading dot (eased in and
out, roughly one breath per cycle). All animation is gated behind
`Theme::transition(...)`, which returns `None` when Windows reports the user has
disabled animations. Reduced motion is immediate, not merely faster.

---

## 2. Components and states

Every component exposes the same contract where the state applies:

| Component | default | hover | pressed | focused | selected | disabled | loading |
|---|---|---|---|---|---|---|---|
| Button (Primary/Secondary/Ghost) | yes | yes | yes | ring | — | excluded from tab order | animated dot, disabled |
| Slider | yes | yes | — | ring | — | — | — |
| Nav item | yes | yes, selection preserved | yes (active) | ring | accent wash + dot + border | — | — |
| Badge | yes | — | — | — | — | — | — |
| Card | yes | — | — | — | default-device badge; border repeats it | — | — |
| Message | yes | — | — | — | — | — | animated dot |
| Status line | yes | — | — | — | — | — | animated dot |
| Tooltip | yes | — | — | — | — | — | — |

Rules:

- Focus is always visible and drawn as an outer shadow, so it never shifts
  layout.
- Disabled controls keep their space and their label; they are excluded from
  hover, press, focus, tab order and keyboard activation.
- Loading is an animated dot plus a disabled action, never a silent no-op.
- Hovering the active nav item keeps the selected wash. It only strengthens the
  border; it never replaces selection with the neutral hover surface.
- One primary action per surface. Destructive actions are never primary and are
  never filled.
- A default-device accent border is decorative redundancy. The `DEFAULT` badge
  is the signal; the border must never be the only way to know.

---

## 3. Keyboard and mouse

- Every interactive element registers a `FocusHandle` from `FocusBank`. The
  bank marks handles as tab stops; `track_focus` alone only makes an element
  focusable.
- `RootView` listens for Tab and Shift+Tab on the root element and calls
  `window.focus_next()` / `focus_prev()`. Key dispatch falls back to the root
  when nothing is focused, so the first Tab works too. Tab order follows render
  order: sidebar, content toolbar, rows, status bar (non-interactive).
- Enter and Space activate buttons and nav items. Modified Space
  (Ctrl/Alt/Win/Fn) is left to shortcuts.
- Sliders use the Windows keyboard contract: Left/Down and Right/Up change by
  5%, Page Up/Page Down by 10%, Home and End jump to 0% and 100%.
- The volume percentage is editable: click it or focus it and type digits;
  Enter commits, Escape cancels. This replaces the old 20-click `−`/`+` pair.
- Shortcuts use the Windows convention: Enter confirms, Esc closes the
  innermost overlay. No overlay exists yet; when one is added, Esc must close it
  and focus must return to the control that opened it.
- Drag-and-drop is never the only way to do something: every drag interaction
  added later needs a menu or keyboard equivalent (see the routing phase).
- Clicks, double-clicks and right-clicks use the Windows defaults; a
  right-click context menu is expected on rows once rows become actionable.
- Tooltips repeat accessible names. Hover changes the cursor only on truly
  interactive elements.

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

The platform status appears once, in the global status bar. The devices toolbar
shows only the endpoint count. The engine is not attached yet, so the UI does
not claim one is missing in two places.

---

## 5. Platform conventions (Windows 11, Fluent)

- Window buttons stay in the native top-right position; no custom title bar.
- Dialog buttons follow Windows order (OK/Cancel, affirmative first) and the
  default button is affirmative unless the action is destructive.
- Menus and settings live where Windows users look: application menu in the
  title area, settings in its own section reachable from the sidebar.
- Capitalization: sentence case for labels, titles, messages and buttons.
  Uppercase only for micro kickers and short badge words (`DEFAULT`, `MUTED`).
- Ellipsis: `…` belongs only to a command that needs more input before it can
  run (`Save as…`, `Import…`). It is not a progress indicator. Work in progress
  uses the animated status dot and a plain label.
- Terminology is fixed: *endpoint* (Windows audio device), *device*, *session*,
  *application*, *route*, *route volume*, *device volume*. Route volume and
  device volume are different concepts and are never called just "volume".
- Numbers, sizes and dates follow the user's regional format; strings are
  centralized so localization can replace them later.
- Placeholder pages never repeat the page header supplied by the shell, and
  they never show roadmap phase numbers or other internal bookkeeping.

---

## 6. Accessibility

Guaranteed today:

- Contrast: asserted in unit tests for built-in modes, system accents and both
  rest and pressed accent fills.
- High contrast: honors the Windows system colors, including light themes.
- Focus: visible ring on every keyboard-reachable control, with a Tab order
  wired on the root element. The keyboard walk itself still needs a manual pass.
- Color is never the only signal: status lines pair a dot with text, badges
  carry words, the default device has a badge, meters must expose a number.
- Reduced motion: honored through `Theme::transition`.
- Tooltips repeat accessible names; no icon-only action is unlabeled in text.
- Text scales with the system DPI; all sizes are logical pixels, so 100–200%
  scaling stays proportional.

Known gaps:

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
- The `docs/` tree is gitignored. Accessibility follow-up is tracked in the
  external working plan, not in a repository file.

Manual checks required for any UI change (cannot be automated reliably here):
launch on Windows 11, toggle light/dark and both high-contrast variants, run
100/150/200% scaling, walk the screen with keyboard only.

Automated before/after screenshots are captured by
`.github/workflows/ui-screenshots.yml` on pull requests and attached to the PR
body. The action runs on a headless Windows runner with no audio endpoints, so
it proves layout and theme rendering, not device-specific behaviour.

---

## 7. Checklist mapping

| Area | Status |
|---|---|
| Platform conventions (native window controls, dialog order, menus, capitalization) | Documented; dialog/menu rules apply when those surfaces exist |
| Color, type, spacing, radius, elevation, motion tokens by purpose | Met |
| Light, dark, high contrast, accent | Met (system accent adapted; high contrast maps Windows colors; manual high-contrast pass pending) |
| Fonts and density | Met (system font, three control heights) |
| 100–200% scaling, mixed DPI | Scale-correct by construction; manual verification pending |
| Component states, loading/error/inactive | Met for shipped components |
| Keyboard, tab order, Enter/Esc | Tab order and activation implemented; manual keyboard walk pending. Esc applies when overlays exist |
| Context menus, double-click, drag and drop, multi-select | Not implemented yet; rules defined above |
| Tooltips and cursors | Met for shipped controls |
| Minimum size, resizing, multi-window | Min size met; multi-window undefined by design |
| Remember window position/size | Planned (phase 6, `wsm-store`) |
| Inline/toast/modal/undo rules | Defined; inline implemented, toast/modal deferred |
| Contrast 4.5:1 / 3:1 | Met and unit-tested, including system accents and pressed fills |
| Screen-reader names/roles/states | Blocked by GPUI 0.2.2 |
| Focus visible, not color-only | Met |
| Reduced motion, text scaling | Met / scale-correct |
| Terminology, ellipses | Met (ellipsis reserved for commands needing input) |
| Empty, offline, long-running, large data, crash recovery | Empty/loading/error/planned met; offline and large-data states belong to the feature phases |
| Translations, RTL, local formats | Strings centralized; RTL blocked by GPUI 0.2.2 |
| Visual hierarchy, spacing, typography, palette, radius, shadows, whitespace, icons, gradients | Met (one accent, no gradients, no decorative shadows) |
| Navigation, layout, grouping, containers, responsive, reading width | Met for the shell; responsive below 960px is out of scope for a desktop app |
| Forms, search, filtering, sorting | No forms yet; rules apply when they arrive |
| Animations, layout shifts, clickability | Met (no layout-shifting focus, motion gated, slow loading pulse) |
| Before/after screenshots on pull requests | Automated workflow added; rendering on the CI runner is not verified locally |

---

## 8. Adding a screen

1. If your working copy has the gitignored `docs/` plan, read the matching task;
   otherwise this file is the tracked source of truth.
2. Take the theme as a parameter; do not read global state.
3. Compose `ui::` components; add a component only when it will be reused.
4. Cover loading, empty, error, disabled and hover/focus in the same change.
5. Give every interactive element a focus handle from `FocusBank` and a label
   that makes sense without an icon.
6. Add contrast pairs to the palette test if you introduce a new color role or
   use a new text-on-fill pair.
7. Run `cargo fmt --all --check`,
   `cargo clippy --workspace --all-targets -- -D warnings`,
   `cargo test --workspace`, then exercise the screen manually on Windows 11.
