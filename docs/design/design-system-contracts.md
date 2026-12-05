# rumahl OS Design System Contracts

Source: Adham Dannaway, *Practical UI* (2nd edition), adapted for an operating
system that happens to run in a browser.

Practical UI mostly describes websites. rumahl OS is a **windowed, persistent,
local-first system**: users manage windows, accounts, files, permissions and
apps, not marketing pages. The contracts below translate the book's principles
into OS rules. They are binding for shell chrome, first-party apps and Store
surfaces.

## 1. Surface scope: OS, not a website

- The desktop, launcher, windows, Settings, Files, Store and mobile shell are
  the product surface.
- Native expectations win over website conventions: windows have titlebars,
  dock items launch apps, Settings has a rail and an independently scrolling
  content column.
- A 12-column marketing grid is not a shell requirement. Use it for editorial
  or form content when it helps; do not force it onto free desktop placement,
  window layouts or the launcher springboard.
- Cards are not the default container. Prefer grouped rows for settings and
  lists, and use cards only when the content is actually a discrete object.
- The surface is persistent. A refresh must not grant permissions, lose a
  draft or change the selected account. Loading, empty, error and interrupted
  states are part of the contract, not afterthoughts.

### Theme base contract

Every theme declares the base it builds on. This is an architecture rule, not a
visual preference:

- **Iris** (`base: "iris"`) is the default theme and the native reference. It
  keeps the green seed, Inter/Space Grotesk, glass chrome and the shared rumahl
  component language. Omitting `base` means Iris.
- **Ground** (`base: "ground"`) is the open foundation for themes that do not
  want Iris: plain, square, flat and shadow-less. It is **not a theme**. It has
  no theme card, store entry, name, seed or default look.
- The legacy values `rumahl` and `clean` are normalized to Iris and Ground at
  load time. No runtime selector uses `clean`.
- Both bases inherit the shell invariants: native windows, navigation, focus,
  targets, state semantics, permissions, recovery, light/dark parity, reduced
  motion/transparency and performance fallbacks. A theme may skin them; it may
  not change their meaning or remove the route to an action.
- A derived theme may override colour, typography, radii, material, component
  appearance and density within those invariants. This includes alternative
  material systems such as glass content cards, as well as its own documented
  type scale, weight roles, shape/border vocabulary and component breakpoints.
  It must preserve contrast, focus, targets, state semantics, reduced
  motion/transparency and performance fallbacks. It must not present Ground as
  a theme or reintroduce Aura as a second default identity.

### Theme safety thresholds

Validation is role-aware, not a blanket pass/fail:

- Primary text on the opaque surfaces: **4.5:1** error below the threshold.
- Muted text: **4.5:1** warning, **3:1** hard error. Legacy themes that miss AA
  remain installable but receive a diagnostic.
- Accent/focus against surfaces: **3:1** error (non-text UI).
- Text on the accent: **4.5:1** warning, **3:1** hard error.
- Translucent `color.surface` is composited over the canvas before checking its
  text.
- CSS that hides or disables critical chrome, unsafe code, undeclared
  capabilities and external resources remain errors.
- Unknown/custom tokens and legacy base names are warnings. They must not block
  an otherwise usable theme.

Static validation cannot prove adaptive wallpaper contrast, focus traversal or
composited glass. Those require the rendered-shell audits
(`frontend/tests/design-system-audit.mjs`, `theme-architecture.mjs`,
`ground-themes.mjs`) and manual review.

### Adaptive wallpaper labels

Desktop labels and wallpaper text use sampled ink, not a permanent colour:

- Photos/videos are sampled around the actual text box; the least favourable
  sample drives the ink decision.
- CSS gradients provide their opaque stops; the representative colour drives
  the ink, while a worst-case halo protects mixed stops.
- The halo polarity follows the ink. If no ink can reach the critical contrast,
  the halo strengthens rather than accepting invisible text.
- `color.on.wallpaper` is the fallback when no wallpaper can be sampled.
- Iris uses a subtle halo; Ground and derived themes may supply their own
  treatment while preserving contrast.

See [`theme-architecture.md`](theme-architecture.md) for the runtime contract.

## 2. Interaction-state contract

Every interactive control documents and implements:

| State | Requirement |
|---|---|
| Default | Legible label, stable geometry, pointer and keyboard affordance |
| Hover | A quiet visual response; no layout shift |
| Focus-visible | A visible `2px` accent ring or an equally clear authored indicator; never invisible |
| Active / pressed | `scale(0.98)` plus the inset press treatment, or an equivalent physical response |
| Selected | Appearance plus a second cue (text/icon/bold/`aria-selected`/`aria-current`) |
| Disabled | Explain why; avoid disabling the only route to recover or continue |
| Loading | Keep width stable, expose `aria-busy`, preserve the task |
| Empty | Say what is missing and the next action |
| Error | Say what happened, why, and how to recover; keep the user's input |

Rules:

- Focus is not only a colour change. It must remain visible at 200% zoom and in
  high-contrast mode.
- Pointer, touch and keyboard share the same action; no click-only control.
- A control that is focusable must not be visually or semantically invisible.
- No hover-only essential information. Tooltips supplement, never replace,
  a label.
- Motion follows the reduced-motion and animations-off contracts. Reduced motion
  preserves state feedback; it does not remove the ability to tell what changed.
- A destructive action has friction: danger styling, a clear object name and a
  cancel route. Low-risk actions use undo where practical.
- A disabled primary action is preferred only when the reason is visible
  nearby; otherwise keep it enabled and validate on activation.

## 3. Form contract

- **Anatomy:** visible label, optional hint, control, inline message.
- The label is persistent and associated with the field. Placeholder text is
  never the only visible label.
- Required and optional fields are marked explicitly. Do not make the user
  infer the convention.
- Hints appear before the control when they affect what to enter.
- Long forms use a single column with one downward path. Short settings forms
  may use a label/control row, but still keep one decision per row.
- Use the narrowest control that matches the expected input: select for a short
  list, radio/segmented for two or three exclusive choices, autocomplete for a
  long list, stepper only for bounded numeric values.
- Validate inline, near the field, in plain language. Focus the first invalid
  field. Preserve every other value.
- Inputs use the correct `type`/`autocomplete`; passwords, usernames and URLs
  have purpose-built autofill hints.
- Mobile controls have a `44px` minimum target. Text inputs stay at least
  `16px` on phones to avoid browser zoom.
- Settings saves are explicit where they change device state; no silent failure.

## 4. Feedback colour contract

Semantic roles are tokens, never local red/green values:

| Token | Meaning |
|---|---|
| `color.success` / `color.success.surface` | Completed, healthy, available |
| `color.warning` / `color.warning.surface` | Needs review, degraded, attention |
| `color.danger` / `color.danger.surface` | Blocking failure, destructive risk, denied |
| `color.info` / `color.info.surface` | Neutral explanation or guidance |

Rules:

- Pair every semantic colour with a label and/or icon. Colour is never the only
  carrier of meaning.
- Text on the paired surface meets WCAG AA (4.5:1 normal, 3:1 large); icons and
  borders meet 3:1 where they carry meaning.
- Use danger for destructive actions and failures, warning for something the
  user can still resolve, success only after a confirmed outcome, and info for
  context.
- Do not tint an entire content card with a status colour. A small symbol,
  badge, border or message is enough.
- Theme overrides flow through the same semantic tokens. Do not add a
  component-local `#e5484d` or `#2f9e68` when a semantic token exists.

## 5. Typography contract

### Roles

- **Display:** Space Grotesk, launcher greeting only in Iris. A theme may choose
  a different display face or remove the display role deliberately.
- **UI sans:** Inter/system stack for every app, window and Store surface in
  Iris. Ground-based themes supply their own UI face.
- **Weights:** Iris uses an optical band system: regular `400`, display `500`,
  optical medium `520–560`, medium `600`, optical semibold `620–680`, strong
  `700–750` and display/eyebrow `800`. The `--type-*` roles encode the approved
  uses (`chrome`, `body`, `label`, `compact`, `title`, `window-title`). New
  component work uses a role or a value inside these bands; do not invent an
  arbitrary intermediate weight without a component reason. A derived theme may
  define its own documented weight roles, but must still meet the `12px` floor,
  contrast, focus and zoom requirements.
- **Functional text:** labels, controls, help text, row titles, metadata and body
  copy start at `12–14px`; extended reading uses `14–16px` where space permits.
- **Metadata:** every visible text role, including metadata and uppercase
  eyebrows, has a `12px` floor. Nothing below `12px` is acceptable.
- **Body:** `13px` is the current Iris body measurement; compact file/Store copy
  uses `12.5px`, controls `14px`, window titles `15px`, page titles `30px`.
  Long-form prose uses `15–16px` where space permits.
- **Measure:** `40–80` characters per line; cap prose at `68ch` by default.
- **Line height:** at least `1.5` for long body text; `1.15–1.3` for headings.
- **Alignment:** left-align prose. Centre only short launcher/display statements.
- **Case:** sentence case by default. Uppercase is limited to short eyebrows and
  never used for a long functional label.
- **Truncation:** labels get two lines or a tooltip/full-name fallback. Do not
  silently clip the only label that distinguishes two items.

## 6. Spacing and target contract

Spacing scale: `4 / 8 / 12 / 16 / 24 / 28px` (`--rumahl-ui-space-1…6`). Use it
for layout-level spacing in new work. Component-internal optical spacing
(`5/6/7/9/10/14/15/18px`) is deliberate where the component recipe owns the
rhythm; document the reason instead of forcing it onto the global scale.

Targets:

- `--rumahl-ui-target-min: 44px` for phone controls.
- `--rumahl-ui-target-large: 48px` for primary/standalone controls where space
  allows.
- `--rumahl-ui-target-gap: 8px` between adjacent targets.
- Visual artwork may be smaller than the target; expand the hit area with
  padding or a pseudo-element.
- Desktop pointer targets use the WCAG minimum of `24px` and keep at least `8px`
  separation. Native menu bar controls are allowed to be compact when they are
  not the only route to an action.

### Component token map

| Component | Appearance tokens | Semantic roles | Extension notes |
| --- | --- | --- | --- |
| Window | `--window-*` | surface, text, outline, shadow | Titlebar height/padding/border, content radius, controls. |
| Dock | `--dock-*`, shape tokens | accent, surface, outline | Dock and dock-item radius are separate; mobile has its own composition. |
| Menubar/top bar | `--menubar-*`, `--topbar-*` | surface, text, outline | Portal menus inherit `--menu-*` from `:root`. |
| Menu/popover | `--menu-*` | surface, text, outline, shadow | Background/border/radius/shadow/backdrop are the material contract. |
| Group/settings row | `--group-*` | row, divider, text | Rows, not nested cards; keep one border. |
| Toolbar | `--toolbar-*` | surface, text, outline | Floats over content; does not replace window chrome. |
| Button/input | `--control-*` | accent, on-accent, text, outline | Capsule/radius is a component choice; target floor is fixed. |
| Widget | `--widget-*` | panel, text, on-wallpaper | Ground widgets are solid and set their own ink/muted. |
| Files | `--files-*` plus component CSS | text, muted, accent, row | Explorer keeps locations/toolbar/breadcrumb; search and views are stable. |
| Store | component CSS + `--control-*` | accent, surface, text, feedback | Signed install/permission surfaces keep native chrome. |
| Dialog | `--window-*`, `--control-*` | surface, text, outline | Native top layer, focus restoration, explicit destructive action. |
| Toast | `--toast-*` | feedback roles | Non-blocking, labelled, progress/error stays understandable. |

## 7. Microcopy contract

Voice: calm, factual, concise. Plain system language, not marketing or protocol
language.

Patterns:

| Context | Pattern | Example |
|---|---|---|
| Status | State + cause + next step | “2 apps need attention. Open system status.” |
| Error | What happened + why + recovery | “The folder is not empty. Remove its files first.” |
| Empty | What is missing + how to add it | “Add a store address in Settings.” |
| Button | Verb + object | “Add source”, not “OK” |
| Link | Describe the destination | “Open system status” |
| Selection | Name the consequence | “Delete 3 files” |

Rules:

- Sentence case; front-load the important word.
- Prefer short words and short sentences; break long explanations into headings
  or bullets.
- Define unavoidable technical terms in place. “HTTPS store index” becomes
  “store address” for household users; protocol detail belongs in the source
  settings, not the empty state.
- Buttons and links must make sense when read out of context by a screen reader.
- German and English strings stay semantically equivalent.
- Do not use “my” in field labels. Navigation names such as “My files” may stay
  when they are the established object label.
- Error copy never exposes an internal error code without a human explanation.

## 8. Verification contract

The design system is not done when the document says so. The browser is the
source of truth.

Run:

```bash
pnpm --dir frontend design-system:audit
```

The audit requires the development server and the local developer credentials
(`.rumahl-dev/credentials.json`). It checks:

- axe-core WCAG A/AA violations on desktop root, Settings, Files, Store and the
  mobile equivalents;
- no horizontal overflow at `1440×900` and `390×664`;
- no visible text below `12px` (hard failure);
- `44px` mobile targets for buttons and links (switches are measured through
  their row label);
- no `aria-pressed` on links;
- no visible Settings resizer in the single-pane mobile layout;
- rendered contrast for desktop widget glass, sampling the actual background
  pixels rather than guessing from tokens;
- the expected focus ring and adaptive ink after the scene settles.

Manual checks that automation cannot reliably cover:

- Screen-reader flow (VoiceOver/NVDA) on the primary task.
- 200% browser zoom and long German copy.
- Physical phone safe areas and one-handed reach.
- Glass over at least one dark and one light wallpaper, plus reduced
  transparency.
- Destructive dialogs and interrupted/offline flows.

Definition of done for a UI change:

1. The relevant state matrix is implemented.
2. The form or control contract is followed.
3. Contrast is verified on the rendered surface.
4. Keyboard and touch paths both work.
5. Light and dark themes are reviewed.
6. `design-system:audit` is green.
7. `DESIGN.md` is updated when the change alters a system rule.

## 9. Deliberate OS adaptations

These are not exceptions to accessibility; they are the OS translation of the
book:

- **12px text floor:** dense native chrome and Store metadata use the same
  `12px` floor as functional text. There is no smaller metadata tier; if a
  layout cannot fit at `12px`, change the layout or disclosure instead.
- **Free desktop grid:** the desktop uses arbitrary icon placement, not a
  marketing 12-column grid.
- **Space Grotesk:** the launcher greeting keeps a second display face. It is a
  brand/display accent, not the UI typeface.
- **Glass:** for Iris, glass is an optional material for chrome and floating
  layers. It is not a content surface by default. A derived theme may define a
  documented glass content material, provided contrast, focus, state semantics
  and the performance/reduced-transparency fallbacks remain valid.
- **High contrast and forced colours:** chrome becomes opaque and border-led,
  backdrop filters/shadows are removed, widget glass is replaced by the panel
  surface, and wallpaper labels use semantic ink on an opaque label surface.
  This is an accessibility adaptation, not a new visual identity.
- **Window chrome:** native window controls and titlebars are allowed to be more
  compact than 44px on desktop; mobile gets the 44px target treatment.
