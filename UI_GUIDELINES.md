# UI guidelines

Status: binding for `wsm-app`. Read this before adding or changing a screen.

The design system lives in three modules and nothing else:

| Module | Owns |
|---|---|
| `crates/wsm-app/src/theme/` | shadcn semantic colors per mode, spacing, type, control sizes, radius, motion, elevation, WCAG math |
| `crates/wsm-app/src/ui/` | Buttons, sliders, badges, cards, nav items, inputs, headers, toolbars, status lines, messages, tooltips, focus handles |
| `crates/wsm-app/src/views/` | Composition only. A view may not contain a literal color, font size, spacing value, radius or duration. |

If a value is missing, use the nearest token; do not invent one. A unit test
walks `src/views` and `src/ui` and fails on `px(...)` literals, `rgb(`/`rgba(`,
`rounded_`, `rems(` and `Duration::from_millis`.

---

## 1. Tokens

### Color roles (shadcn names)

Named by purpose, never by hue. Views never branch on theme mode.

| Role | Use |
|---|---|
| `background` | Page and sidebar background |
| `foreground` | Primary text |
| `card`, `card_foreground` | Cards, rows and raised panels |
| `primary`, `primary_foreground` | The solid primary action |
| `primary_hover` | Primary at 90% over the background |
| `secondary`, `secondary_foreground` | Secondary button and pressed fill |
| `muted`, `muted_foreground` | Quiet fill, secondary text and metadata |
| `accent`, `accent_foreground` | Hover fill and selected navigation surface |
| `destructive`, `destructive_fill`, `destructive_border` | Destructive text, its 10% fill, and the 50% message border |
| `border` | Decorative separators and card outlines (still ≥ 1.45:1 against the card) |
| `input` | Meaningful control boundaries (≥ 3:1) |
| `ring` | Hover and editing edge for inputs and the search field |
| `system_accent` | OS accent, used only for the selected-nav bar |
| `success`, `success_subtle` | Status text and its 10% badge fill |
| `warning`, `warning_subtle` | Status text and its 10% badge fill |
| `disabled` | Disabled text; exempt from text contrast, still distinct |

Modes: `Dark`, `Light`, `HighContrast`.

- `Theme::resolve` maps the GPUI window appearance and lets the OS
  high-contrast flag win over both. It stores the resolved `mode` so components
  can gate elevation.
- The system accent only drives `system_accent` (the nav bar). shadcn's
  `primary` stays neutral, so an arbitrary accent can never make text
  unreadable.
- High contrast maps `COLOR_WINDOW`, `COLOR_WINDOWTEXT`, `COLOR_GRAYTEXT`,
  `COLOR_HIGHLIGHT`, `COLOR_HIGHLIGHTTEXT` and `COLOR_HOTLIGHT`. Destructive
  and status tones fall back to window text; no new hue is invented.
- Contrast is enforced by tests, not review. `theme/palette.rs` asserts every
  section-9 pair at 4.5:1 (text) or 3:1 (input/ring) for Light, Dark and High
  Contrast, and for the accents `#0078D4`, `#E81123`, `#FFB900`, `#107C10` and
  `#744DA9`.
- Separation is also tested: card/background ≥ 1.15:1, border/card ≥ 1.45:1,
  accent/background ≥ 1.3:1.
- Disabled text is exempt from WCAG text contrast but stays visually distinct.

### Spacing (4px scale)

`ZERO 0 · XS 4 · SM 8 · MD 12 · LG 16 · XL 24 · XXL 32`

There is no 2px or 6px step. Component metrics that need 6px (tooltip vertical
padding) or 22px (badge height) live in `theme::size`, not in the spacing scale.

### Type

`XS 12 · BASE 14 · LG 16 · XL 20 · DISPLAY 24`

Weights: 400 body, 500 control labels and card titles, 600 headings. No 700.
There is no uppercase text: sentence case everywhere, including badges and
device states. Acronyms (`HDMI`, `USB`) and the `WS` brand mark are the only
uppercase strings.

Roles: page title 24/600, section title 16/600, card title 14/600, button and
nav label 14/500, body 14/400, helper and badge 12/400–500.

### Controls and shapes

`SM 32 · MD 36 (default) · LG 40` heights; icon buttons 36×36; minimum hit
target 24px (the Windows desktop floor). Button horizontal padding is 12 / 16 /
24 for SM / MD / LG; icon-to-label gap is 8.

`theme::size` owns dots (8), message markers (16), badge height (22), badge
padding (8), brand (32), slider track (6), slider thumb (16), spinner (14),
application icon (24), nav bar (2×16) and status bar (32).

### Radius

GPUI's Tailwind suffixes are 2/4/6/8/12, so shadcn's scale is written exactly
into `corner_radii`. `RadiusExt` is the only radius API outside `theme/`.

| Token | Pixels | Used by |
|---|---|---|
| `Radius::Sm` | 6 | Dense controls |
| `Radius::Md` | 8 | Buttons, inputs, badges, nav items, tooltips, brand |
| `Radius::Lg` | 10 | Base token, reserved |
| `Radius::Xl` | 14 | Cards and messages |
| `Radius::Full` | pill | Dots, slider track and thumb, nav bar |

### Elevation

- Card: 1px `border` + `Theme::shadow_xs()` in Light only.
- Outline button and input: 1px `input` border + `shadow_xs()` in Light only.
- Tooltip: `shadow_md()`, the two-layer shadcn shadow, never in High Contrast.
- Dark and High Contrast get no `shadow_xs`; elevation would read as a glow.
- `floating_shadow` no longer exists.

### Motion

`HOVER 150ms · MESSAGE 200ms · SPINNER 1000ms (linear, repeat)`

All animation is gated behind `Theme::transition(...)`, which returns `None`
when Windows reports reduced motion. Reduced motion is immediate, not faster.
The status dot is static; only spinners animate.

---

## 2. Components and states

| Component | default | hover | pressed | focused | selected | disabled | loading |
|---|---|---|---|---|---|---|---|
| Button | yes | yes | yes | — | — | label kept, not focusable | spinner + label, disabled |
| Slider | yes | — | drag | — | fill | — | — |
| Nav item | yes | accent, selection preserved | — | — | accent + 2×16 system-accent bar | — | — |
| Badge | yes | — | — | — | — | — | — |
| Card | yes | — | — | — | — | — | — |
| Message | yes | — | — | — | — | — | spinner marker |
| Status line | yes | — | — | — | — | — | spinner |
| Tooltip | yes | — | — | — | — | — | — |

### Button

Variants: `Default`, `Secondary`, `Outline`, `Ghost`, `Destructive`.

- Default: solid `primary` fill, `primary_foreground` label.
- Secondary: `secondary` fill.
- Outline: transparent, `input` border, `shadow_xs` in Light.
- Ghost: transparent until hover.
- Destructive: transparent with `destructive` text; hover is the 10%
  `destructive_fill`. It is never a solid red fill.
- Sizes: SM 32/12, MD 36/16 (default), LG 40/24, Icon 36×36.
- Label 14/500. Loading replaces the leading content with a 14px spinner and
  keeps the label; the button becomes disabled.
- Focus: no focus chrome. Hover, press and selection carry the state; Tab
  order and keyboard activation still work.
- A focused button that becomes disabled (Refresh) moves focus to the next tab
  stop in the same handler.

### Badge

Height 22, horizontal padding 8, `Radius::Md`, 12/500, 1px border.

- `Accent` is the secondary badge (used for `Default`).
- `Neutral` is the outline badge.
- `Success` and `Warning` put tone text on a 10% tone fill.
- `Danger` is the destructive badge: destructive text on the 10% fill, never
  solid red.

### Card

Builder with `header(title, description)`, `header_trailing(...)`,
`content(...)` and `footer(...)`. Padding 24, slot gap 24, header gap 4. Views
never add padding to a card. The default-device badge is the signal; no card
gets an accent border.

### Navigation

`ui::nav_item` renders a 36px row: transparent and 14/500 `muted_foreground`
when idle, `accent` + `accent_foreground` on hover and when selected. Selection
adds a 2×16 `system_accent` bar at the leading edge; the bar is an invisible
spacer when idle so the label never moves. Hovering a selected row keeps the
selected surface. The old dot is gone.

### Input

36px high, `Radius::Md`, `input` border, 12px horizontal padding, 14px text,
`shadow_xs` in Light, `ring` border on hover and while editing. The volume
field is 56px wide;
views attach the numeric editing keys to the returned element. A prose field
may set `placeholder("…")` and `start_aligned(true)`; the applications search
does both and uses the 220px `layout::SEARCH_WIDTH`. The value is left empty
when it should show the placeholder, and the placeholder is a helper, never the
only label.

### Slider

6px `secondary` track (1px `border` in High Contrast), `primary` fill, 16px
thumb with a 1px `primary` border and `shadow_xs` in Light (white in Light,
`foreground` in Dark, `primary_foreground` in High Contrast). The full 32px
control height is the hit area: pressing anywhere jumps to that position and
holding the button keeps the value following the pointer. Keyboard: arrows 5%,
Page Up/Down 10%, Home/End 0/100. No focus chrome is drawn.

### Tooltip

12/400, 12×6 padding, `Radius::Md`, `foreground` fill with `background` text
(inverted), `shadow_md`. Hover only; see Pending below.

### Message

Card-shaped: 16px tone marker, 14/500 title, 14/400 `muted_foreground` body.
Only `Kind::Error` colours its border, using the 50% `destructive_border`.
Fades in over 200ms, gated by reduced motion. Actions are appended as children.

Rules:

- Focus is not drawn; hover, press, selection and editing borders carry state,
  and no state change can shift layout.
- Disabled controls keep their space and label; they leave hover, press, focus,
  tab order and keyboard activation.
- One primary action per surface. Destructive actions are never primary and are
  never filled.

---

## 3. Keyboard and mouse

- Every interactive element registers a `FocusHandle` from `FocusBank`. The
  bank marks handles as tab stops; `track_focus` alone only makes an element
  focusable.
- `RootView` listens for Tab and Shift+Tab on the root and calls
  `window.focus_next()` / `focus_prev()`. Key dispatch falls back to the root,
  so the first Tab works too. Tab order follows render order: sidebar, content
  toolbar, rows, status bar (non-interactive).
- Enter and Space activate buttons and nav items. Modified Space
  (Ctrl/Alt/Win/Fn) is left to shortcuts.
- Sliders use the Windows contract: Left/Down and Right/Up 5%, Page Up/Down
  10%, Home/End 0/100.
- The volume percentage is editable: click or focus then type digits; Enter
  commits, Escape cancels, Tab commits and advances.
- Shortcuts follow Windows: Enter confirms, Esc closes the innermost overlay.
  No overlay exists yet.
- Drag-and-drop is never the only way to do something; every drag needs a menu
  or keyboard equivalent.
- Clicks, double-clicks and right-clicks use Windows defaults. Tooltips repeat
  accessible names.

---

## 4. Windows and feedback

- Native decorations; dragging, snapping, maximize and full screen are Windows
  features.
- Minimum window 960×640; default 1180×760. Remembering position is phase 6.
- One window; multi-window behaviour is undefined until designed.
- Shell: sidebar 240px with 12px padding and 4px nav gap; header title 24/600
  with no kicker and no bottom border; content column max 1024px, centred, with
  32px page padding and 24px section gaps; status bar 32px showing platform
  status only.

Feedback hierarchy:

| Mechanism | Use |
|---|---|
| Inline message | Default. Loading, empty, error, planned. Stays while the condition holds |
| Tooltip | Explains a control; never the only place information exists |
| Toast | Background events the user must notice; deferred |
| Modal | Confirmation of a destructive action only; Cancel is the default |

Destructive actions: prefer undo, then confirm once, never disable Cancel.
Errors state what failed, why and what to do next; raw HRESULTs stay in the log.

---

## 5. Platform conventions (Windows 11, Fluent)

- Native window buttons; no custom title bar.
- Dialog buttons follow Windows order; the default is affirmative unless
  destructive.
- Menus/settings live where Windows users look; settings is reachable from the
  sidebar.
- Capitalization: sentence case everywhere. Acronyms and the `WS` mark aside,
  no uppercase strings.
- Ellipsis only for commands that need more input (`Save as…`). Progress is a
  spinner plus a plain label.
- Terminology: *endpoint*, *device*, *session*, *application*, *route*, *route
  volume*, *device volume*. Route and device volume are never just "volume".
- Numbers, sizes and dates follow the user's regional format.
- Placeholder pages never repeat the shell header and never show phase numbers.

---

## 6. Accessibility

Guaranteed today:

- Contrast asserted for every section-9 pair, both built-in themes, High
  Contrast and five real accents.
- High contrast honors Windows system colors, including light themes.
- Focus: no ring or border is drawn on keyboard focus (deliberate, per the
  product owner); Tab order is still wired on the root.
- Color is never the only signal: dots pair with text, badges carry words, the
  default device has a badge, meters expose a number.
- Reduced motion honored through `Theme::transition`.
- Tooltips repeat accessible names; no icon-only action is unlabeled.
- Text scales with DPI; all sizes are logical pixels.

Known gaps:

- GPUI 0.2.2 exposes no accessibility tree, so screen readers cannot announce
  names, roles or states. Framework limitation; text alternatives are the
  mitigation.
- RTL/bidi is unsupported by GPUI 0.2.2.
- High contrast is read at startup and on appearance change; GPUI does not
  surface `WM_SETTINGCHANGE`, so a live toggle may wait for the next change.
- Tooltips are hover-only and cannot open on keyboard focus with delay 0.
- Keyboard focus has no visual indicator after an explicit product decision;
  the pointer cursor and hover/press states are the only affordances.
- GPUI 0.2.2 has no letter-spacing API, so a `-0.01em` tracking step is omitted.

### Unverified on Windows 11 (Pending)

- Light/Dark/High Contrast visual pass on a real desktop, including 100/150/200%
  scaling.
- Keyboard-only walk with a screen reader.
- Live theme and high-contrast toggling while the app runs.
- Before/after screenshots for Devices and Applications in loaded state in all
  three modes. The CI capture script passes `--preview devices|applications`
  so machines without audio hardware render deterministic fixture devices and
  applications instead of empty states. Loading, empty and error screens still
  have no preview switch and are Pending.
- The status spinner is an opacity pulse rather than a rotating arc because
  GPUI 0.2.2 cannot rotate a `div`. It still runs at 1s linear and is gated by
  reduced motion.
- No icon font is bundled: Mute/Set default use text labels instead of Segoe
  MDL2 glyphs.

---

## 7. Deviations from shadcn/ui defaults

| Token | shadcn | Here | Reason |
|---|---|---|---|
| Light `background` | `#ffffff` | `#ececef` | Cards need ≥ 1.15:1 separation on a white card |
| Light `accent` | `#f4f4f5` | `#cfcfd4` | Selected nav must clear 1.3:1 against the page |
| Light `border` | `#e4e4e7` | `#c8c8cc` | Must stay visible on white and clear 1.45:1 |
| Light `input` | `#e4e4e7` | `#6b7280` | Control edges must clear 3:1 |
| Dark `card` | `#09090b` | `#1d1d21` | Same 1.15:1 separation rule |
| Dark `border` | `#27272a` | `#3f3f46` | Same 1.45:1 rule |
| Destructive | solid red + white text | text + 10% fill | Product rule: destructive is never a solid fill |
| Status text | — | darker/lighter than the raw hue | 4.5:1 on the 10% fill |

Everything else follows shadcn: role names, radius scale, control heights,
type scale, variant semantics and the two-layer `shadow-md`.

---

## 8. Adding a screen

1. If your working copy has the gitignored `docs/` plan, read the matching
   task; otherwise this file is the source of truth.
2. Take the theme as a parameter; do not read global state.
3. Compose `ui::` components; add one only when it will be reused.
4. Cover loading, empty, error, disabled and hover/focus in the same change.
5. Give every interactive element a focus handle from `FocusBank` and a label
   that makes sense without an icon.
6. Add contrast pairs to the palette test when adding a color role or a new
   text-on-fill pair.
7. Run `cargo fmt --all --check`,
   `cargo clippy --workspace --all-targets -- -D warnings`,
   `cargo test --workspace`, then exercise the screen on Windows 11.
