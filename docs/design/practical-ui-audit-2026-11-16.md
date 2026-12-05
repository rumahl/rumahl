# Practical UI Audit — rumahl OS

Date: 2026-11-16  
Reference: Adham Dannaway, *Practical UI*, 2nd edition (2024)  
Scope: desktop shell, launcher, Files, Settings, Store, login, mobile shell  
Method: rendered review in Chromium 154 + axe-core 4.14 + keyboard/touch geometry checks + source and Impeccable detector scan. Screen-reader and physical-device testing were not part of this pass.

> Historical note: this audit records the 2026-11-16 remediation. The current
> type contract in [`DESIGN.md`](../../DESIGN.md) is stricter: every visible text
> role starts at `12px`, functional text is `12–14px`, and nothing below `12px`
> is acceptable.

## Health score (pre-remediation)

The scores below record the state that triggered the audit; the remediation section at the end lists what was changed.

| Dimension | Score | Key finding |
|---|---:|---|
| Accessibility | 2/4 | Desktop widget text measures ~1.1–1.4:1; invalid `aria-pressed` on links; mobile Settings resizer is an invisible focus/touch target |
| Performance | 3/4 | Glass is expensive by design, but the quality governor, reduced-motion and performance modes are present; no overflow or obvious layout thrash in this pass |
| Theming | 3/4 | Strong token system and coherent dark mode; dark Settings icons fall to ~1.6:1 and the top bar still uses a legacy lavender focus token |
| Responsive design | 3/4 | No horizontal overflow at 1440×900 or 390×664; mobile touch targets and the resizer need work |
| Implementation integrity | 3/4 | Strong, product-specific OS language; a few repeated shortcuts (9–10px text, ARIA misuse, duplicate app labels) interrupt the system |
| **Total** | **14/20** | **Good — address the weak dimensions** |

## Executive summary

The shell has a clear identity: native window chrome, grouped Settings rows, one green signal, soft glass for chrome, flat content surfaces. Settings, Files and the Store read as parts of one operating system rather than unrelated web pages. The mobile layout is substantially complete and does not overflow.

The largest user-facing defect is the desktop widget contrast. On the default dark wallpaper the clock and status widgets use dark text over dark glass; measured contrast is roughly **1.1:1 to 1.4:1**, so the time, date and status are effectively unreadable. This is not a small polish issue; it is the first thing a user sees on the desktop.

The second systemic issue is small functional text. Settings group headings, widget eyebrows and mobile Files context labels use **9–10px**, below the documented 11px floor and below what a dense native UI should tolerate. A close third is mobile interaction quality: the Settings resizer is still an invisible 9px-wide drag target over the content at 390px, and Files row menus are 30–32px.

No task-blocking P0 was found. The interface is usable and coherent; the issues are concentrated in contrast, focus/touch mechanics and a few accessibility annotations.

The Impeccable detector returned 38 source findings: 27 `bounce-easing` advisories, 6 `overused-font` findings for Inter, 4 `side-tab` warnings and 1 `border-accent-on-rounded` warning. Most are intentional parts of the spring/Inter/emergency language; the URL scan additionally caught the widget contrast and 10px eyebrow text. These are not treated as 38 independent defects, but they confirm that the motion language should be audited for reduced-motion and that the 9–10px floor is systemic.

## P1 — Major

### P1.1 Desktop widgets are unreadable on the default wallpaper

**Location:** `frontend/packages/shell/src/shell/desktop/DesktopWidgets.tsx:149–158`, `frontend/packages/shell/src/shell/new-design.css:515–530`, `frontend/packages/shell/src/styles.css:1152–1160`

**Evidence:** measured from the rendered desktop at 1440×900 with the text hidden and the glass background sampled:

| Widget text | Computed ink | Sampled glass | Contrast |
|---|---|---|---:|
| Clock eyebrow | `rgba(30,37,59,.57)` | `rgb(12,28,33)` | **1.08:1** |
| Clock time | `rgb(53,56,59)` | `rgb(24,44,44)` | **1.24:1** |
| Clock date | `rgb(53,56,59)` | `rgb(15,35,35)` | **1.39:1** |
| Status title | `rgb(53,56,59)` | `rgb(29,52,46)` | **1.12:1** |

The detector independently reports 2.2–3.0:1 on the widget eyebrows in a narrow viewport. The dark-mode screenshot shows the same problem.

**Practical UI:** chapter 3, *Ensure sufficient contrast* and *Ensure text on photos is legible*; chapter 4, *Create a clear visual hierarchy*.

**Impact:** the clock, date and system status cannot be read at a glance. This fails WCAG 1.4.3 for normal text and undermines the desktop's primary information layer.

**Fix:** give glass widgets an ink that is resolved against the composited glass, not the underlying theme surface. Use a light ink on dark glass and a dark ink on light glass, or add a consistent scrim. Test at least a dark and a light wallpaper before shipping.

### P1.2 The mobile Settings resizer is an invisible interactive overlay

**Location:** `frontend/packages/shell/src/pages/SettingsPage.tsx:174–177`, `frontend/packages/shell/src/pages/settings.css:26–55`, `frontend/packages/shell/src/pages/settings.css:330–339`

**Evidence:** at 390×664 the sidebar is hidden, but the resizer remains:

```text
x=180, y=0, width=9, height=664, pointer-events:auto, z-index:4
document.elementFromPoint(184, 300) → div.settings-resizer
```

It is the first focus stop in the mobile Settings tab walk, has no visible outline in that state, and axe reports the missing `aria-valuenow` while the width is still the default.

**Practical UI:** chapter 1, *Ensure an interface is accessible* and *Clearly indicate interaction states*; chapter 4, *Ensure your interface is unbreakable*.

**Impact:** a 9px strip in the middle of the content swallows taps and drags; keyboard users land on an invisible control; the ARIA separator is incomplete.

**Fix:** hide the resizer below the 580px single-pane breakpoint and remove it from the tab order there. On desktop, always expose the computed width through `aria-valuenow` and give the focused separator a clearly visible indicator.

### P1.3 Desktop app links use invalid ARIA

**Location:** `frontend/packages/shell/src/shell/desktop/DesktopHome.tsx:250–258`

**Evidence:** axe-core reports `aria-allowed-attr` as **critical** on Settings and Store surfaces for each desktop app link:

```text
<a data-grid-id="files" aria-pressed="false">Files</a>
```

`aria-pressed` is not allowed on a link. The visual multi-select state is not exposed to assistive technology.

**Practical UI:** chapter 1, *Ensure an interface is accessible* and *Clearly indicate interaction states*.

**Impact:** screen-reader users do not hear whether an app icon is selected; the annotation is invalid even though the visual state exists.

**Fix:** use the correct grid pattern (`role="listbox"` + `role="option"` with `aria-selected`) or make each icon a button if it performs an action. Keep the visual selected state and test with axe.

## P2 — Minor

### P2.1 Dark-mode Settings icons are nearly invisible

**Location:** `frontend/packages/shell/src/pages/settings.css:415–431`

**Evidence:** the icon ink is `rgb(40,105,76)` on a sampled dark tile of roughly `rgb(52,62,70)` — **1.6:1**. The labels remain readable, so the icons are supplementary, not essential, but they read as broken decoration.

**Fix:** use an accent ink that is contrast-corrected for dark surfaces, or raise the tile/icon contrast. Aim for at least 3:1 for meaningful graphics.

### P2.2 Functional text below the 11px floor

**Location:** widget eyebrows (`new-design.css:518–523`), Settings group headings (`settings.css`), mobile Files context (`apps/files/files.css:1976–1980`), Settings secondary copy (`settings.css:732–738`).

**Evidence:** 9px Settings headings, 9–10px widget eyebrows, 10px `FILES` context, 10.5px help copy. The detector flags 10px `Clock` and `System status`; our manual audit found the same values in Settings.

**Practical UI:** chapter 5, *Use a type scale* and *Make long body text bigger*.

**Impact:** legibility drops at 100% zoom, high-DPI screens and for low-vision users.

**Fix:** raise functional text to at least 11px; use 12–13px for secondary body copy. Keep 9–10px only for non-essential, purely decorative eyebrow text, if at all.

### P2.3 Mobile Files row actions are 30–32px

**Location:** `frontend/packages/shell/src/apps/files/FileViews.tsx:207–227`, `frontend/packages/shell/src/apps/files/files.css:840–853`, `2156–2166`, `2214–2219`

**Evidence:** row menus are 32×32; grid tile menus are 30×30. The book asks for 48×48 targets; the mobile system elsewhere uses 44px as its minimum.

**Fix:** keep the 18px glyph but expand the button or its hit area to at least 44×44, with at least 8px separation from adjacent row actions.

### P2.4 Login uses a placeholder as the visible label

**Location:** `platform-web/src/login.css:72–79` and the server-rendered login form

**Evidence:** the input has a visually hidden “Password” label and a visible `placeholder="Password"`. Once typing begins, the visible label disappears. The field and submit button are 36px high at mobile width.

**Practical UI:** chapter 8, *Don’t use placeholder text instead of a label* and *Ensure form field borders are high contrast*.

**Impact:** visual users lose the field context; the mobile controls are below the 44px target.

**Fix:** keep the accessible label and add a persistent visible label above the field, or use a properly implemented floating label. Raise the mobile field and button hit areas to 44px.

### P2.5 The mobile SVG switch is 58×36

**Location:** `frontend/packages/shell/src/pages/MobileSettings.tsx:24–29`

**Evidence:** the checkbox/switch target is 58×36; only the control, not the whole setting row, is clickable.

**Fix:** make the row label the hit area, or add padding so the effective target reaches 44px without changing the visual track.

### P2.6 Legacy lavender focus ring in the top bar

**Location:** `frontend/packages/shell/src/shell/reference/reference.css:1487`

**Evidence:** top-bar and menu focus rings compute to `rgb(184,165,255)` from `--primary: #b8a5ff`, while the rest of the shell uses Rumahl green for focus.

**Impact:** focus looks like it belongs to a different product and weakens the one-hue rule.

**Fix:** point the legacy focus rules at the current accent token (or the focus token used by app content), and verify at least 3:1 against the focus surface.

### P2.7 Truncated and duplicate app labels

**Location:** desktop launcher items; `frontend/packages/shell/src/shell/desktop/DesktopHome.tsx`

**Evidence:** “Container D...” and “rumahl Dev ...” are truncated; two entries both read “Notes”. Long mobile labels wrap while neighbours stay on one line.

**Practical UI:** chapter 6, *Ensure text length is similar across similar interface elements*; chapter 1, *Use common design patterns*.

**Impact:** users cannot reliably distinguish apps or predict what will open.

**Fix:** widen the label area or expose the full title on focus/hover; disambiguate duplicate apps by source/installation. Keep labels on a predictable line count.

### P2.8 “Needs attention” does not say what needs attention

**Location:** desktop status widget, `DesktopWidgets.tsx:154–158`

**Evidence:** the widget says “Needs attention” and “Installed apps: 8” without a reason or action.

**Practical UI:** chapter 6, *Front-load text* and *Write clear error messages*.

**Fix:** lead with the concrete state, for example “2 apps need permission” or “1 update available”, and link to the relevant Settings surface.

## P3 — Polish

- **Store empty state:** “Add an HTTPS store index” is technical language for a household user. Prefer “Add a store address in Settings”.
- **Mobile Files context:** the `FILES` eyebrow is 10px; raise it to the 11px floor.
- **Desktop widget labels:** “Clock” and “System status” are functional labels, not decorative microcopy; they should follow the same 11px floor as Settings metadata.

## What is working

- The native shell language is specific and coherent: one window chrome, one dock, one Settings geometry, one green accent.
- Settings, Files and Store use the same grouped-row rhythm and control scale; this is a real design system, not a collection of pages.
- The mobile shell is not a shrunken desktop: large titles, bottom navigation, thumb-sized primary controls and safe-area spacing are handled.
- No horizontal overflow was found at 1440×900 or 390×664 across the audited surfaces.
- Destructive file operations use a confirmation alert dialog and handle the non-empty-folder error path.
- Most app-content controls have visible keyboard focus rings; the mobile bottom nav and Settings back button meet 44px.
- Dark mode is a peer, not an afterthought; body copy and grouped rows remain readable.
- The Store empty state is actionable and explains the next step.
- The glass governor, reduced-motion preference and animations-off path show awareness of the performance cost.

## Practical UI chapter map

| Chapter | Assessment | Evidence |
|---|---|---|
| 1. Fundamentals | Solid system, weak accessibility edges | ARIA errors, invisible resizer, target sizes |
| 2. Less is more | Strong | Progressive disclosure in Settings, focused empty states, no obvious clutter |
| 3. Colour | Needs work at the glass/wallpaper boundary | Widget contrast, dark icon contrast; one-accent system otherwise works |
| 4. Layout and spacing | Strong | Grouped rows, consistent gutters, no overflow, clear page hierarchy |
| 5. Typography | Mostly coherent, floor too low | Type scale and weights work; 9–10px functional text and truncation |
| 6. Copywriting | Mostly clear | Concise labels; vague “Needs attention” and “HTTPS store index” |
| 7. Buttons | Hierarchy good, targets inconsistent | Primary/secondary/tertiary language works; Files and switches undersized |
| 8. Forms | Accessible baseline, visual label gap | Hidden password label, placeholder-only visible label, 36px controls |

## Recommended sequence

1. **[P1] Widget contrast** — fix the adaptive ink against the composited glass; verify with pixel contrast, not only tokens.
2. **[P1] Mobile resizer** — hide it in the single-pane layout, remove its tab stop, and fix `aria-valuenow` on desktop.
3. **[P1] Desktop app ARIA** — replace `aria-pressed` on links with a correct selectable-grid pattern.
4. **[P2] Touch targets** — Files row menus and the mobile SVG switch to at least 44×44 effective targets.
5. **[P2] Typography** — remove 9–10px functional text and fix truncated/duplicate labels.
6. **[P2] Focus and forms** — unify focus rings on the green token; add a persistent login label.
7. **[P2] Copy** — make the status widget and Store empty state say what to do next.

Suggested commands if this is worked through the Impeccable workflow: `/impeccable colorize`, `/impeccable adapt`, `/impeccable harden`, `/impeccable typeset`, `/impeccable clarify`, then `/impeccable polish`.

## Remediation — 2026-11-16

All findings in this audit were addressed in the same pass. The glass material itself was left intact: no default was switched to solid, and the existing quality governor, reduction and performance modes remain the optional cost controls.

| Finding | Status | Evidence |
|---|---|---|
| P1.1 widget contrast | Fixed | Adaptive widget rules now win over the legacy light-theme ink; widget eyebrows are 11px and the tone settles in 280ms. Rendered ink measures about 6.6–7.8:1 against the sampled dark glass. |
| P1.2 mobile resizer | Fixed | `display:none` inside the single-pane settings container; `aria-valuenow` defaults to 184 on desktop. `elementFromPoint(184,300)` no longer hits a resizer. |
| P1.3 app-link ARIA | Fixed | Replaced invalid `aria-pressed` with `aria-current`; axe no longer reports `aria-allowed-attr`. |
| P2.1 dark icons | Fixed | Icons now use the contrast-corrected accent ink; sampled contrast is about 3.6:1 on the dark tile. |
| P2.2 small functional text | Fixed | All 8–9.5px text was eliminated; functional labels and help use 11px+, and 10px is reserved for non-interactive metadata. |
| P2.3 Files touch targets | Fixed | Mobile row and tile menus have a 44px button box; the tile keeps its 30px visual circle inside that box. |
| P2.4 login form | Fixed | Visible Password/Username labels replace placeholder-only labels; input and submit target are 44px on mobile and 40px on desktop. |
| P2.5 SVG switch | Fixed | The whole settings row is a `<label>`; clicking the copy/help area toggles the switch. |
| P2.6 focus ring | Fixed | Reference focus now derives from the current green accent; the top bar no longer shows the lavender legacy token. |
| P2.7 app labels | Fixed | Desktop labels wrap to two lines, expose the full title, and duplicate installed titles receive a short origin suffix. |
| P2.8 status widget | Fixed | “Review required” plus a direct “Open system status” action and a concrete local-app count replace the vague dead end. |
| P3 store copy | Fixed | Empty state now says “Add a store address in Settings”. |
| P3 Files eyebrow | Fixed | Mobile context label is 11px. |

Additional issues found while verifying the remediation and fixed:

- Empty Files scroll surface: `tabIndex={0}` makes the scroll region keyboard reachable.
- Mobile Files rows: the row action is wrapped in a `cell`, so the table row no longer has an illegal button child.
- Splash progress: explicit `aria-labelledby` and a higher-contrast muted label.

After remediation, axe-core reports no WCAG A/AA violations on the tested desktop root, Settings, Files, Store, mobile Settings and mobile Files surfaces. The Impeccable source scan is clean except for the intentional `overused-font` advisory on the brand’s Inter face.

## Design-system adoption — 2026-11-16

The remediation was then promoted from one-off fixes into the system:

- Added `docs/design/design-system-contracts.md` covering interaction states,
  forms, feedback colours, typography, spacing/targets, microcopy and
  verification, with explicit OS adaptations.
- Added semantic `color.success`, `color.warning`, `color.danger`,
  `color.info` and `*.surface` tokens in light and dark palettes, with a
  contrast test.
- Added `target.min`, `target.large`, `target.gap`, the spacing scale,
  typography weight roles, and metadata/body floors to the token contract.
- Replaced nested interactive Files-grid semantics with a list of selectable
  buttons and a separate per-item action; list rows now put roving focus on the
  first cell rather than on a row that contains a button.
- Added `frontend/tests/design-system-audit.mjs` and the
  `design-system:audit` package script. It verifies axe, desktop widget pixel
  contrast, text floor, overflow, mobile touch targets and the single-pane
  Settings resizer in the rendered shell.
- The audit mounts each surface in a fresh context with reduced motion so
  entrance transforms cannot create false geometry failures.

`DESIGN.md`, `docs/design/practical-ui-checklist.md` and the audit report now
link to the same contracts. The audit is a local pre-release gate and requires
the running development server and `.rumahl-dev/credentials.json`.

## Limits of this audit

- Automated contrast sampling is reliable for the sampled points, but glass over a photograph varies by position. The widget finding is large enough to be unambiguous, but a final fix needs screenshots across multiple wallpapers and themes.
- Screen-reader behaviour was checked structurally with axe-core, not with VoiceOver/NVDA.
- Touch geometry was measured in an emulated 390×664 Chromium context, not on a physical phone.
- The Store audit used the current empty catalog; populated catalogue, lightbox and detail screens were not re-reviewed in this pass.
