---
name: rumahl OS
description: A local-first home operating system with native desktop chrome, restrained adaptive glass, accessible controls, and one quiet green brand signal.
colors:
  primary: "#28694c"
  primary-strong: "#5db78e"
  on-accent: "computed by theme contrast engine; never hardcode"
  paper: "#f5f5f7"
  paper-strong: "#ffffff"
  canvas: "#c9c9ce"
  ink: "#1d1d1f"
  ink-muted: "#6e6e73"
  outline: "rgba(0, 0, 0, 0.12)"
  shadow: "rgba(0, 0, 0, 0.16)"
  dark-canvas: "#181e24"
  dark-panel: "#262e36"
  dark-surface: "#323c44"
  dark-ink: "#f5f7f6"
  dark-ink-muted: "#9aa5a0"
typography:
  display:
    fontFamily: "Space Grotesk Variable, system-ui, sans-serif"
    fontSize: "clamp(40px, 6.4vw, 76px)"
    fontWeight: 500
    lineHeight: 1.02
    letterSpacing: "-0.035em"
  headline:
    fontFamily: "Inter, SF Pro Text, system-ui, sans-serif"
    fontSize: "30px"
    fontWeight: 680
    lineHeight: 1.15
    letterSpacing: "-0.03em"
  title:
    fontFamily: "Inter, SF Pro Text, system-ui, sans-serif"
    fontSize: "20px"
    fontWeight: 600
    lineHeight: 1.2
    letterSpacing: "-0.01em"
  body:
    fontFamily: "Inter, SF Pro Text, system-ui, sans-serif"
    fontSize: "13px"
    fontWeight: 400
    lineHeight: 1.6
  label:
    fontFamily: "Inter, SF Pro Text, system-ui, sans-serif"
    fontSize: "12px"
    fontWeight: 650
    lineHeight: 1.2
    letterSpacing: "0.04em"
rounded:
  window: "23px"
  dock: "28px"
  icon: "18px"
  group: "15px"
  card: "18px"
  media: "16px"
  hero: "22px"
  island: "26px"
  pill: "999px"
spacing:
  xs: "4px"
  sm: "8px"
  md: "12px"
  lg: "16px"
  xl: "24px"
  section: "28px"
components:
  button-primary:
    backgroundColor: "{colors.primary}"
    textColor: "{colors.on-accent}"
    rounded: "{rounded.pill}"
    height: "36px"
    padding: "8px 16px"
  button-secondary:
    backgroundColor: "{colors.paper-strong}"
    textColor: "{colors.ink}"
    rounded: "{rounded.pill}"
    height: "36px"
    padding: "8px 16px"
  input:
    backgroundColor: "{colors.paper-strong}"
    textColor: "{colors.ink}"
    rounded: "{rounded.pill}"
    height: "36px"
    padding: "8px 14px"
  chip:
    backgroundColor: "{colors.paper-strong}"
    textColor: "{colors.ink}"
    rounded: "{rounded.pill}"
    padding: "4px 10px"
  group-row:
    backgroundColor: "{colors.paper-strong}"
    textColor: "{colors.ink}"
    rounded: "{rounded.group}"
    height: "65px"
    padding: "15px 18px"
  sidenav-item:
    backgroundColor: "transparent"
    textColor: "{colors.ink}"
    rounded: "12px"
    height: "39px"
    padding: "10px"
  sidenav-item-active:
    backgroundColor: "{colors.primary}"
    textColor: "{colors.on-accent}"
    rounded: "12px"
    height: "39px"
    padding: "10px"
  app-tile:
    backgroundColor: "transparent"
    textColor: "{colors.ink}"
    rounded: "{rounded.icon}"
    width: "96px"
    padding: "12px 8px"
---

# Design System: rumahl OS

> **Snapshot, not a schema.** The YAML above records the current **Iris**
> appearance for human readers. It is not a resolved token file and must not be
> parsed as CSS. `colors.on-accent` is a computed role. The `components` entries
> are role sketches: the real primary button is a green tint over the shared
> control material, secondary buttons and inputs are recessed controls, and
> group rows use the tonal `--row` surface. Treating those entries as flat fills
> would flatten the material system this document describes.

## How to use this document

This document is the **design decision record for the rumahl OS product**, not a generic landing-page recipe or a substitute for the live component library. It applies to the OS shell, first-party apps and Store. The public marketing site may have a separate design language. The default visual reference is the Iris direction; user themes, accessibility settings and platform constraints are first-class requirements.

### Document map and authority

- **`DESIGN.md`** is the cross-theme decision record: design philosophy, authority order, shell-vs-theme boundaries, quality bar and review process.
- **[`docs/design/theme-architecture.md`](docs/design/theme-architecture.md)** owns theme inheritance, Iris/Ground bases, token resolution, allowed overrides and shell invariants.
- **[`docs/design/design-system-contracts.md`](docs/design/design-system-contracts.md)** owns the enforceable interaction, form, accessibility and verification contracts.
- **The Iris reference in this file** — the YAML snapshot, named measurements and component descriptions — is a concrete implementation reference for Iris, not a universal theme law. If that detail outgrows this document, it moves to `docs/design/iris-design.md` without changing the cross-theme principles here.

### Authority and conflict resolution

When requirements conflict, follow this order:

1. **Safety, task completion and accessibility:** essential actions, understandable feedback, legible contrast, keyboard access, reduced motion/transparency and platform needs win over decoration.
2. **Actual current implementation and documented component contracts:** inspect the relevant code, theme tokens, Storybook stories and [`docs/design/design-system-contracts.md`](docs/design/design-system-contracts.md). This file alone does not prove that a component or command exists.
3. **Shell invariants and theme architecture:** the shared OS behavior in [`docs/design/theme-architecture.md`](docs/design/theme-architecture.md), including what a theme may and may not change.
4. **Shared rumahl OS design principles:** shell consistency, theme inheritance, appropriate density and predictable interaction.
5. **This document's reference measurements:** use as defaults for the named component and viewport, not as universal values.
6. **External design skills and visual references:** inspiration and review tools only; they may not override OS behavior or invent new brand identity.

A conflict is an opportunity to consolidate rules, not to introduce a page-specific override. If intentional deviation is necessary, record its reason, scope, owner and review criteria alongside the component.

### Theme architecture: Iris, Ground and derived themes

rumahl OS has one shell and two theme bases. The full runtime contract lives in
[`docs/design/theme-architecture.md`](docs/design/theme-architecture.md).

| Layer | What it is | What it may change |
| --- | --- | --- |
| **Shell invariants** | The operating-system behavior every theme inherits: windows, navigation, focus, targets, permissions, recovery, light/dark, reduced motion/transparency and performance fallbacks. | Nothing. Themes may skin these surfaces; they may not change their meaning or remove the route to an action. |
| **Iris** (`base: "iris"`) | The default theme, formerly **Aura**, and the native reference: green seed, Inter/Space Grotesk, glass chrome, capsule controls, flat tonal content. | Its own tokens, components and density within the shell invariants. Derived Iris themes may override appearance. |
| **Ground** (`base: "ground"`) | The open foundation for themes that deliberately do not want Iris: plain, square, flat and shadow-less, with no brand identity. | It is **not a theme**. It has no theme card, store entry, name, seed or default look. A theme may build on it and supply its own visual language. |
| **Derived theme** | A theme package that declares `base: "iris"` or `base: "ground"`. | Colour, type, radii, material, component appearance, slots and parameters, provided the shell invariants and state semantics remain intact. |

Rules:

- **Iris is the default.** The default theme id remains `com.rumahl.default`;
  its visible name is Iris. The rename from Aura is nominal: it is not a new
  visual identity.
- **Ground is a foundation, not a selectable theme.** Do not add a Ground theme
  card, a Ground store entry, a Ground seed or a Ground default look.
- **A theme builds on exactly one base.** Omitting `base` means Iris. Legacy
  manifests may say `rumahl` (Iris) or `clean` (Ground); they are normalized at
  load time.
- **A base is not a skin.** A Ground-based theme still uses the native window,
  navigation, focus, target and recovery contracts. A derived Iris theme may
  change the capsule language, but not the interaction semantics.
- **The demo is not a third identity.** The public demo may apply an Iris look
  (accent/material tuning). A look is not a theme; it must not reintroduce Aura
  as a separate default.

**Shell invariants (all bases).** Windows, navigation and the mobile back/home
model keep their meaning. Focus stays visible and reachable. Phone targets keep
the `44px` floor. Permissions, consent, denial, error and recovery surfaces stay
intact and name the affected resource. Light and dark are peers. Reduced motion
and reduced transparency preserve state feedback. A visual effect may fail
without blocking the task. Persistence never grants permissions or silently
changes a saved preference.

**Ground rules.** Ground is a foundation, not a theme. It is square, flat,
shadow-less and brand-neutral by default. It supplies no theme card, store
entry, name, seed or default look. A theme built on Ground supplies its own
colours, type, radii, material and component appearance, while inheriting the
shell invariants and the target/contrast floors. Packages such as `rumahl UI
Core` and Terminal are themes on Ground, not Ground itself.

### Design-system consolidation (Phase 2)

The architecture is now split into explicit layers:

- **Primitive tokens** own raw colour seeds, font stacks, spacing, radius,
  shadow and motion values.
- **Semantic roles** own meaning: primary/muted text, surfaces, accent and
  accent ink, outline/divider, feedback states and on-wallpaper ink.
- **Component roles** in `recipes.css` own window, menu, dock, group, toolbar,
  widget, control, typography (`--type-*`) and motion (`--motion-*`) decisions.
- Runtime-derived roles (`color.window.background`, `color.side`,
  `color.row`, `color.divider`, `color.accent.ink`) are computed from the
  active tokens, scheme and material; themes do not need to duplicate them.

The approved Iris values are recorded in
[`docs/design/iris-visual-spec.md`](docs/design/iris-visual-spec.md). The token
ownership, portal scope, safety thresholds and compatibility rules live in
[`docs/design/theme-architecture.md`](docs/design/theme-architecture.md).

**Typography.** Iris keeps a 12px functional floor. The role map is: 12px
chrome/labels, 12.5px compact file/store copy, 13px body, 15px window titles,
30px page titles, with optical weights rather than a single global weight. A
`<small>` element may never fall below 12px merely through the user-agent
default. Ground and derived themes may define a different type system within the
floor, target, contrast and localisation contracts.

**Adaptive labels.** Wallpaper text is not permanently white. Photos and videos
are sampled around the label; CSS gradients use their opaque stops. The ink and
halo adapt together, and the halo strengthens when the worst sample cannot meet
the critical contrast. `color.on.wallpaper` is only the unsampled fallback.

**Motion.** Feedback, surfaces, hover and spring gestures have named roles.
Reduced-motion and animations-off keep state, progress and error feedback while
removing decorative movement. Motion is a themeable role, not a fixed house
style.

**Safety.** Primary text must reach 4.5:1. Muted text warns below 4.5:1 and
blocks below 3:1. Accent/focus and on-accent text have hard 3:1 floors, with
AA warnings. Translucent surfaces are composited before checking. Theme
diagnostics distinguish errors from compatibility warnings; existing packages
remain installable unless they are genuinely unusable or unsafe.

### Design task workflow (human or AI agent)

1. **Understand the surface:** identify Desktop, Launcher or Mobile shell; first-party app vs Store; key user task; light/dark theme; density and accessibility settings.
2. **Inspect before changing:** read existing components/tokens and observe the current UI in a running browser when available. Identify what is already working and must remain unchanged.
3. **Define the information hierarchy:** primary task, critical state, supporting information, secondary actions, and overflow. Use real product terminology and realistic data.
4. **Reuse before inventing:** prefer existing rumahl UI primitives. If no primitive fits, define its responsibilities, states, token roles, keyboard/touch behavior and responsive fallbacks.
5. **Implement the smallest cohesive change:** avoid unrelated visual redesigns and do not introduce one-off CSS values when a semantic token exists.
6. **Visually verify:** inspect actual rendered UI at desktop, intermediate sizes and phone; test light/dark, wallpaper extremes, long German/English strings, empty/loading/error states, keyboard and pointer.
7. **Document intentional changes:** update component stories, token mappings and this record only if a new pattern is accepted. Do not document speculative UI as existing behavior.

**Never confuse style guidance with product requirements.** Do not invent features, status claims, rankings, security assurances, marketplace content or settings to fill empty layouts.

## Overview

**Creative North Star: "The Native Desk"**

rumahl OS is designed as an operating system, not as a website that happens to open in a window. The desktop is the ground: a wallpaper, a floating top bar, a dock, windows with titlebars, a springboard launcher, and a Settings app whose two-pane geometry sets the scale for everything else. Every first-party surface behaves like part of the same machine; no app invents a second chrome language.

In Iris, the material is soft and weightless — frosted glass, translucent panels, blurred wallpaper, fine specular rims — but the interaction is precise. Controls are pills and recessed capsules, grouped rows are flat tonal surfaces, and pressable standalone controls use restrained physical feedback without shifting layout. Depth belongs to the chrome and the floating layers; content stays flat so text and controls remain the most legible thing on screen.

The palette is neutral-first. Paper and Charcoal carry the interface, and Rumahl Green is the only chromatic voice, reserved for selection, primary action, active navigation, focus, and the logomark. That restraint is what makes the green read as the brand rather than as decoration.

**Key Characteristics:**
- Native desktop chrome: wallpaper, floating top bar, dock, windows, springboard.
- Iris: soft glass for chrome; flat tonal surfaces for content.
- Iris: neutral-first palette with one green signal.
- Settings-derived control scale: 36px controls, 12px labels, 65px rows.
- Calm, factual copy; no marketing spectacle.
- Light and dark are peers; the accent is generated from one seed.
- Iris is the default and native reference; Ground is the open foundation for themes that leave Iris.

## Colors

The palette is neutral-first: Paper and Charcoal carry the interface, and Rumahl Green is the only chromatic voice.

### Primary

- **Rumahl Green** (`#28694c`): the seed and the single accent. Used for primary buttons, the selected navigation item, the active island pill, focus rings, links, the logomark, and the icon gradient. It is a signal, not a surface wash.
- **Rumahl Green Light** (`#5db78e`): the derived strong accent. It carries the lighter end of the icon gradient and accents on dark surfaces where the base green would sink. It is always derived from the seed, never hand-picked.

### Neutral

- **Paper** (`#f5f5f7`): panel background, window titlebar, and the grouped-row surface in light mode.
- **Paper Strong** (`#ffffff`): the base for glass fills and the solid window surface. Window chrome reads it at 82% over the wallpaper.
- **Canvas** (`#c9c9ce`): the launcher canvas and the fallback desktop ground.
- **Charcoal** (`#1d1d1f`): primary text and icon ink.
- **Charcoal Muted** (`#6e6e73`): secondary text, metadata, and inactive navigation.
- **Outline** (`rgba(0, 0, 0, 0.12)`): hairlines, control borders, and dividers.
- **Shadow** (`rgba(0, 0, 0, 0.16)`): the ambient shadow base.
- **Dark Canvas** (`#181e24`), **Dark Panel** (`#262e36`), **Dark Surface** (`#323c44`), **Dark Ink** (`#f5f7f6`), **Dark Ink Muted** (`#9aa5a0`): the dark-mode peers. Dark mode is derived from the same seed with distinct canvas, panel, and frosted-surface depths.

### Named Rules

**The One Hue Rule.** Rumahl Green is the only *brand* hue in the default Iris theme. Semantic status colours are separate, and user-selected themes may change the accent. Do not introduce competing decorative accents or tint neutral surfaces merely to look branded.

**The Seed Rule.** Every accent role derives from the active theme seed through the colour engine. The values above describe the default Iris direction, not immutable colours for every theme. Never hand-pick a local accent variant to fix contrast; use the computed semantic roles.

**The Contrast Rule.** Accent ink and accent-on-surface pairs are computed and tested for WCAG AA in actual rendering. Never assume white text works on a green fill. Test glass against representative light, dark, patterned and moving wallpapers.

### Semantic feedback

Status is a separate semantic layer from the brand accent:

- `color.success` / `color.success.surface`: completed, healthy, available.
- `color.warning` / `color.warning.surface`: needs review, degraded, attention.
- `color.danger` / `color.danger.surface`: blocking failure, denied, destructive risk.
- `color.info` / `color.info.surface`: neutral explanation or guidance.

Pair every feedback colour with text or an icon. The token pairs are checked for
WCAG AA contrast in light and dark palettes. Do not use a local red or green hex
value when one of these roles applies.

## Typography

**Display Font:** Space Grotesk Variable (with system-ui fallback)
**Body Font:** Inter (with SF Pro Text and system-ui fallback)
**Label/Mono Font:** the same UI sans for labels; the system monospace stack for technical values

**Character:** A quiet neo-grotesk for the interface and a geometric display face for the launcher's one statement moment. The pairing is native and precise, not editorial: app and Store titles stay in the UI sans, and serif is a user-selectable theme face rather than the default voice.

### Iris hierarchy snapshot

The values below describe what Iris renders today. They are reference
measurements, not a universal scale and not a licence to add another
intermediate size or weight.

- **Display** (500, `clamp(40px, 6.4vw, 76px)`, 1.02): the launcher greeting's name line only. The greeting above it uses the same face at `clamp(18px, 2.6vw, 28px)` / 400.
- **Headline** (680, `30px`, 1.15, `-0.03em`): Settings page titles and the shell's top-level page heading. Store page titles step up to `38–48px` / 700, Store section titles to `21–25px` / 720, and Store cover titles to `clamp(32px, 3.4cqi, 40px)` / 720.
- **Title** (600, `20px`, 1.2, `-0.01em`): section and card titles inside content. Group rows use `12px` / 620 for their strong line; window titles render at `13px` / 700.
- **Body** (400, `13px`, 1.6): the current Iris measurement for Settings and Store body copy. New body copy uses `14–16px` where space permits. Controls use `12px` / 600; inputs use `12px` / 560 in the current snapshot.
- **Label** (650, `12px`, `0.04em`, uppercase where it is a heading): Settings section titles, table headers, sidenav section headings, and metadata. `12px` is the minimum for labels and metadata; there is no smaller legacy tier.
- **Dense secondary rows** (`12px`): the compact shell now uses the same floor; wrap, reprioritise or disclose instead of shrinking below it.

### Type floor and weight roles

The `12px` floor and the contrast, focus and zoom requirements are cross-theme. The weight roles below are the **Iris** typographic system; a derived theme may define its own documented scale.

- **Functional text** starts at `12–14px`. Labels, control text, help text, row titles, metadata and body copy are functional text.
- **Extended reading** uses `14–16px` where space permits, with at least `1.5` line height.
- **`12px` is the floor** for every visible text role, including metadata and uppercase eyebrow labels. Nothing below `12px` is acceptable.
- **Iris weight roles:** `400` regular, `500` display, `600` medium, `650` semibold, `750` strong. Existing `560`, `620`, `680`, `700`, `720`, `740`, `760`, `780`, `800` and `900` are legacy Iris measurements; do not introduce new intermediate Iris weights. When touching an existing Iris surface, converge to the nearest role only if the visual result is preserved.
- A derived theme may define a different type scale and weight roles, but it must document them, keep them consistent across components, and preserve the cross-theme floor, contrast, zoom and target requirements.
- Use the established size and weight tokens. Do not invent a one-off value to make an overcrowded layout fit; fix the layout instead.

### Named Rules

**The One Statement Rule.** In the default Iris theme, Space Grotesk is reserved for the launcher greeting. Do not propagate the display face into page titles, buttons or app content. User-selectable typography themes may deliberately change this contract.

**The Native Sans Rule.** The default Iris theme uses the UI sans for app and Store UI, varying weight, size, and spacing. Serif is a deliberate theme choice or display accent, not a default for product and detail titles.

**The Legibility Rule.** Functional text never goes below `12px`, including compact chrome and metadata. Start at `12–14px` or the scaled theme equivalent, with normal body copy around `14–16px` where space permits. Verify the result at 200% zoom and with realistic content instead of shrinking text to fit.

**The Weight Rule (Iris).** Use the five Iris roles. A derived theme may choose a different typographic system, but it must document its roles and avoid a separate arbitrary weight for each component.

## Layout

The shell is a desktop workspace with a `54px` floating top bar and `38px` pill-shaped top-bar islands. The desktop workspace is inset `8px 12px 86px` around the wallpaper; the launcher and mobile workspace use `0 12px 94px`. The dock floats at `bottom: 10px` with `11px` padding. New windows default to `760×540`; the Store prefers `1200×760`; apps may declare their own preferred size.

When the top bar or dock tucks away, the workspace drops the reservation for that chrome: maximized windows and launcher apps use a uniform `12px` edge gap instead of stopping above the dock row.

The Settings two-pane layout uses a `184px` runtime rail (the native reference is `238px`), user-resizable between `150px` and `420px`, with `30px 36px` content padding and `39px` navigation rows. The Store uses a `238px` rail and `30px 38px 42px 36px` content padding. The Store caps its editorial column at `1320px`; other editorial content caps around `1200px`. The launcher is a centered `960px` column with `clamp(16px, 4vh, 56px)` vertical and `clamp(16px, 4vw, 48px)` horizontal padding, a springboard grid, and `92×104` nominal cells.

Density is native-app dense, not marketing-page airy. The base *visual* control height is `36px`; the size scale is `26 / 30 / 36 / 44 / 52px`. Every interactive element must still provide an adequately sized pointer/touch hit area, especially at touch breakpoints. Group rows are `65px` high with `15px 18px` padding; Sidenav items are `39px` high; app tiles are `96px` wide with a `62px` icon.

These measurements are the Iris/native reference. A Ground-based or derived theme
may choose a different density and shape scale, but it keeps the shell
composition, the target floors and the layout-stability rules.

### Breakpoints

Breakpoints have two owners. The shell decides when the overall composition
changes; a component or theme decides when its own content needs to reflow.

**Shell breakpoints (owned by the shell runtime):**
- `760px`: the current boundary between the desktop workspace and the phone
  composition. The navigation rail gives way to the mobile app frame.
- `360px`: the supported minimum phone width. Labels, targets and safe areas
  must remain usable here.

**Component breakpoints (Iris defaults; a theme or component may choose its own):**
- `640px`: the launcher switches to a compact grid.
- `980px`: the Store rail narrows to `196px` and the Files topbar collapses to its compact fallback.
- `1050px`: the Store banner mosaic stacks.
- `620px`: the Settings layout narrows; below `580px` it becomes single-pane.

A derived theme may change component breakpoints and density. It must keep the
shell composition boundary, the `360px` support floor, target sizes, no-overflow
behavior and a usable focus order. Do not add a component breakpoint that
silently removes the only route to an action.

In Iris, mobile apps fill the screen from below an iOS-style navigation bar all the way to the bottom edge. This is the current Iris reference; a derived theme may use different mobile chrome while keeping the back/home model, safe areas, target sizes and the shared app frame. The navigation bar is `44px` high plus the safe-area inset and carries the back affordance, the `17px` title and up to two trailing actions. A floating Liquid Glass app dock/tab bar hovers above the content instead of taking a layout row. Root screens add a `34px` / 700 large title with a `15px` help line; detail screens use the inline title only. Every app uses the same `16px` gutter, grouped lists at `12px`, cards at `14px`, and 44px touch targets. Editorial kickers are not used above mobile headings. The Store suppresses its desktop titlebar and uses the navigation bar; Files gets a native header with the location as an eyebrow, the folder as a large (root) or inline (subfolder) title, a search toggle and a more menu, an inset grouped list by default on phones, and a three-column grid option; the audit log swaps its table for labelled event cards. On desktop and launcher, the user can independently choose whether the top bar and dock hide for maximized/immersive windows, under Settings → Personalization → Window behaviour. The setting is account-scoped, independent of the general workspace save scope. Hiding the top bar gives its space to the window; hiding the dock slides it below the screen and lets the window use the freed bottom strip. On small desktop viewports, floating windows stay fully on-screen instead of keeping only a grabbable strip. On desktop, windows keep their titlebar, drag, resize, and window controls.

### Named Rules

**The Native Window Rule.** A window is a window: titlebar, drag, resize, and controls. Do not replace it with a card or a page header. This is a shell invariant, not an Iris default.

**The Two-Pane Rule.** Settings and other native two-pane apps use a fixed rail and an independently scrolling content column. Do not let the rail scroll with the content. A theme may restyle the rail; it may not turn it into a second page flow.

**The Cap Rule (Iris).** In Iris, editorial content stops at `1200px` (or `1320px` in the Store) and centers on wide windows. Do not stretch cards, covers, or charts edge to edge just because the window is maximized. A derived theme may choose a different cap, but must keep a readable measure and a stable content hierarchy.

## Elevation & Depth

In Iris, depth is a hybrid of glass and tonal layering. Chrome and floating layers use translucency: the window surface is `Paper Strong` at 82% with `blur(45px) saturate(1.65)`, the top-bar islands use `blur(28px) saturate(1.5)`, menus and popovers use a `12–34px` blur, the phone navigation bar uses `blur(20px) saturate(1.6)`, and the floating phone tab bar uses `blur(28px) saturate(1.8)` at 30% panel opacity when transparency is active. The standalone mobile island keeps `blur(24px) saturate(1.4)`. The global material strength is one morphism value (`0` = solid, `1` = full glass) that scales blur, saturation, translucency, sheen, and rim together.

In Iris, content surfaces are flat tonal panels. A group is a subtle `--row` surface with a `1px` hairline, not a glass card; Settings content is transparent so the window glass shows through; the Store is deliberately flatter still, with no backdrop filter and no bespoke sheen, rim, or gradient. The Iris depth rule is: glass for chrome, flat for content. A derived theme may introduce alternative materials, including glass content surfaces, provided contrast, focus, state legibility, hierarchy, reduced-transparency and performance fallbacks remain satisfied.

The shadow vocabulary is soft and ambient, never hard or directional. Windows use a layered `0 30px 85px` shadow with a `1px` rim; the dock uses `0 25px 56px`; the mobile island uses `0 18px 42px`; the group container uses no shadow at all, only a border. Pressing a control inverts the light: it scales to `0.98` and takes an inset shadow instead of a drop shadow.

### Shadow Vocabulary

- **Window** (`0 30px 85px rgba(3, 8, 26, 0.43), 0 4px 15px rgba(0, 0, 0, 0.11), inset 0 1px 0 rgba(255, 255, 255, 0.1)`): the focused shell window; the light variant uses `rgba(12, 36, 67, 0.23)` for the ambient layer.
- **Dock** (`0 25px 56px rgba(5, 12, 36, 0.3)`): the floating dock.
- **Island** (`0 18px 42px #00000066, inset 0 1px 0 rgb(255 255 255 / 0.12)`): the mobile navigation island.
- **Surface** (`0 0 0 0.5px var(--surface-hairline), 0 10px 30px -12px ..., 0 2px 8px -2px ...`): menus, popovers, floating groups.
- **Pressed** (`inset 0 3px 7px #00000030, inset 0 1px 2px #00000024, inset 0 -1px 0 #ffffff28`): the active state of buttons, tiles, and tabs.

### Named Rules

**The Material Rule (Iris).** In Iris, glass belongs to chrome and floating layers: windows, the dock, the top bar, toolbars, menus, popovers, and the mobile island. Iris content cards are flat tonal surfaces. A derived theme may use a different material system, including glass content cards, if it preserves contrast, focus, state legibility, hierarchy and the reduced-transparency/performance fallbacks. Ground is a solid, flat baseline, not a prohibition on a theme's own material.

**The Flat Content Rule (Iris).** In Iris, a card inside a window is a flat tonal surface with a hairline. Do not nest glass in glass, add a bespoke sheen to a content panel, or add a second card shell inside a card. A derived theme may choose a different material for content, but it must keep a single clear surface hierarchy and never weaken text contrast or focus visibility.

**The Press Rule.** Iris action controls, grouped navigation buttons and segmented buttons share `scale(0.98)` plus the Button inset-shadow recipe when motion is allowed. This physical down-press is an Iris characteristic, not merely a hover tint, and stays available with solid materials. The segmented control's painted selection thumb depresses with its label. Text inputs, checkboxes, file/data rows, drag handles, dense toolbars and reduced-motion environments use an equivalent non-scaling state. Feedback never shifts layout; other themes may override the press recipe.

## Shapes

In Iris, the form language is capsule-plus-panel: controls are pills (`999px`), containers are softly rounded panels (`15px` for groups, `18px` for notices and app icons), and the floating island is a `26px` capsule. The current shell renders a `23px` window radius, a `28px` dock, and `18px` app icons; the underlying tokens expose user-tunable ranges (window `0–32px`, dock `0–40px`, icon `0–30px`).

In Iris, Store surfaces have their own scale: cover `18px`, media cards `16px`, library cards `15px`, category cards `20px`, product hero and banner `22px`. Sidenav items use `12px` in Settings and Store (`9px` in the standalone UI-kit Sidenav); menus use `12–15px`; the command palette uses `14px`.

In Iris, borders are hairlines, not frames: `1px` of `Outline` on light, `rgba(255, 255, 255, 0.14)` on dark. Dividers use the same hairline. Do not stack a border and a heavy shadow on the same content surface. A derived theme may use a different border vocabulary, provided state boundaries, contrast and surface hierarchy remain clear.

These are Iris defaults. Ground is square (`0px`) and shadow-less by default;
Ground-based themes supply their own radii and may deliberately stay square. A
derived theme may override component radii, but hit areas, focus rings and
layout stability remain under the shell contract.

### Named Rules

**The Capsule Rule.** In Iris, primary actions, standard fields and chips use capsules. Compact window controls, icon buttons, segmented controls, tab items and embedded widgets may have component-specific radii; use the component token rather than applying `999px` indiscriminately. Containers use panels. Ground-based themes may use square or differently rounded controls; the component token is the unit to override.

**The One Border Rule (Iris).** In Iris, a surface gets one hairline. Do not add an inner border, an outer border, and a rim to the same element. A derived theme may use a different boundary treatment, but avoid redundant competing borders on the same surface unless a state requires a second cue.

**The No-Nesting Rule.** Do not put a window inside a window. In Iris, do not put a glass panel inside a glass panel. A derived theme may layer materials, but it must keep one clear primary surface, contrast, focus visibility and performance fallbacks.

## Components

The component descriptions below are **Iris defaults**. A Ground-based or derived
theme may change shape, fill, type, weight system, material and component
breakpoints, but it must keep the documented states, focus behavior, target
sizes, semantics and copy rules. When a component
is themed, override its component tokens rather than forking its behavior.

### Buttons

- **Shape:** a pill (`999px`) with a `36px` minimum height, `8px 16px` padding, `7px` gap, `12px` / 600 label.
- **Primary:** Rumahl Green tint over the control fill, `on-accent` ink, `45%` accent border. One primary per view or region.
- **Secondary:** the everyday action. The same recessed glass capsule as an input, with `Charcoal` ink and a `1px` outline.
- **Hover / Focus:** hover raises the border and adds `--control-hover`; focus is a visible `2px` accent ring with an offset chosen to avoid clipping; press is `scale(0.98)` plus the inset pressed shadow.
- **Ghost / Danger:** ghost is transparent with muted ink; danger uses the same capsule with the danger tint. Danger is never the default action.

### Chips

- **Style:** the UI chip is a pill with `4px 10px` padding, `12px` type, a `1px` outline, the shared surface fill, and the surface rim.
- **State:** selected chips tint the accent at `24%` over the fill and set the border to `45%` accent. Chips filter or multi-select; they are not actions.
- **Store chips:** In Iris, Store filter chips are flat: transparent field, divider stroke, `36px` height, and an accent-filled selected state.

### Cards / Containers

- **Corner Style:** groups `15px`; notices and app icons `18px`; windows `23px`; Store media `16px`; Store hero/banner `22px`.
- **Background:** In Iris, groups use the subtle `--row` surface, not glass. Iris Store panels are deliberately flat: no backdrop filter, no bespoke sheen, rim, or gradient. A derived theme may use another material with the usual contrast, focus and performance checks.
- **Shadow Strategy:** groups have no shadow; only floating surfaces and windows use the elevation vocabulary.
- **Border:** one `1px` hairline. Group rows are separated by the same hairline.
- **Internal Padding:** group rows `15px 18px`; Settings content `30px 36px`; Store content `30px 38px 42px 36px`.

### Inputs / Fields

- **Style:** the same pill capsule as a button, `36px` high, `8px 14px` padding, `12px` / 560, recessed fill, `1px` outline.
- **Focus:** a visible `2px` accent outline that is not clipped; compound fields (input groups) own one focus boundary around the whole group.
- **Error / Disabled:** errors use a text message plus an icon, never colour alone; disabled controls drop to `50%` opacity.

### Navigation

- **Sidenav:** a `184px` runtime rail in Settings (`238px` native reference) and `238px` in the Store, `39px` rows, `13px` labels, `12px` item radius. The active row is an accent tint or solid accent fill with `on-accent` ink.
- **Top bar:** `54px` high with `38px` pill islands, `13px` type, a glass bar with a `28px` blur; the brand mark sits at `15px` tall.
- **Mobile navigation:** In Iris, below `760px` the rail is replaced by the iOS-style navigation bar and tab bar described below. A derived theme may use a different mobile navigation chrome with the same back/home semantics.

### Mobile Island

The draggable navigation island is the Storybook/standalone fallback. In Iris, the active app's destinations render in a static tab bar instead; Open windows is the only system action outside the app tabs. Home is the centered action inside the Open windows surface.

- **Shape:** a `48px`-high capsule, `26px` radius, `6px` padding, `2px` gap, and a maximum width of `430px` (`min(calc(100% - 12px), 430px)`).
- **Material:** the theme's panel colour at 92%, a `1px` white `14%` border, `blur(24px) saturate(1.4)`, a `0 18px 42px` shadow, and a `1px` inset highlight.
- **Items:** four to six destinations, each `48px` high, `20px` radius, `3px` gap, an `18px` icon, and a `12px` / 620 label. Inactive ink is muted; active is an accent pill with `on-accent` ink.
- **Behavior:** a tap uses the native click path; dragging starts after `5px` of horizontal movement and commits on release; Arrow/Home/End move the selection. The tab bar variant is static and has no drag indicator.

### Mobile App Frame

Every phone app shares the shell's mobile frame, regardless of whether it is a shell page or a first-party app. In Iris, that frame is iOS-style; a derived theme may restyle it while keeping the same navigation and touch semantics.

- **Navigation bar:** `44px` plus the top safe-area inset, a `17px` / 600 inline title, a back affordance on detail screens, and up to two `44px` trailing actions. It uses the panel colour at 84% with `blur(20px) saturate(1.6)` and a hairline bottom edge.
- **Large title:** `34px` / 700 with a `15px` / 1.42 help line on root screens. Detail screens keep only the inline `17px` title. Editorial kickers above headings are not used on mobile.
- **Gutter:** `16px` on both sides for Store, Settings, Pets, Files and Activity. The launcher uses the same outer gutter.
- **Bottom:** a floating Liquid Glass app dock: `58px` high, inset `10px` from the sides and bottom safe area, `30px` radius, the panel colour at 30%, `blur(28px) saturate(1.8)`, a specular gradient rim and a soft lifted shadow. It carries `27px` icons, `12px` / 500 labels, accent active ink, and one system action, **Open windows**, at the trailing edge. Home is not a tab; it lives inside Open windows as the centered bottom action. When an app registers no destinations, the bar collapses to a single round `52px` Open windows button at the trailing edge. The app content runs to the bottom edge and scrolls beneath it; scroll surfaces reserve `--mobile-tabbar-height + inset + 16px` at the end.
- **Lists and cards:** mobile keeps the theme's existing group, notice and card shapes. Do not invent mobile-only radii or a second surface language.
- **Touch:** `44px` minimum for buttons, selects and text inputs, including the Settings back button and Files toolbar; checkboxes and radios may stay `24px` inside a `44px` row. Small visual affordances such as carousel dots and file-item menus expand their hit area with a pseudo-element rather than growing the artwork.
- **Controls:** switches, segmented controls, fields and buttons keep the theme's component design. Mobile adjusts touch size and layout only; it does not replace their radii, colours or selected-state styling.
- **Open windows:** a full-screen shell surface beneath the launcher top bar. In Iris it uses an iOS-style horizontal deck of window cards, no floating app tab bar, and a centered Home button at the bottom; a derived theme may use another spatial switcher with equivalent semantics. The current app is centered and in front; the apps before and after it stay visible at both edges as full cards, scaled down and lowered behind it. A floating app-icon rail above the deck shows every open app, with the current app enlarged and named; tapping an icon or a side card brings that window to the centre. Tapping the front card opens it. Closing the last window leaves Open windows and lands on the launcher.
- **Activity:** the filter form becomes a two-column grid over a full-width Apply button; the audit table becomes labelled event cards with `12px` uppercase labels and `13px` values.
- **Launcher:** keeps a genuine dock with app icons, not the in-app tab bar. It uses the launcher's glass dock material across the full phone width, with the icon cluster centered as on the desktop/launcher, `60px` icon tiles, `19px` radii, and no labels.

#### Mobile and themes

Mobile does not define a second theme contract. The theme's colours, surfaces, typography, controls, component shapes and radii apply unchanged; a theme needs no mobile-specific tokens to look right on a phone. The phone navigation bar, floating bottom bar, Open windows surface and launcher dock are shell chrome and read the same `--rumahl-ui-*` theme tokens. Only their composition is mobile-specific. A theme with `"material": "solid"` automatically gets opaque phone chrome with blur removed, and `typography.scale` continues to scale mobile text. A Ground-based theme may be square and flat on mobile as well; the shared frame and 44px targets still apply. The iOS-style navigation bar, tab bar and Open windows deck are Iris's reference composition, not a requirement for every theme; a derived theme may replace their visual form while keeping the shared frame, back/home model and target floors.

### Window

In Iris, the shell window is the signature surface: a `23px`-radius glass panel, a `54px` titlebar, a `13px` / 700 title, a `12px` muted subtitle, and `33×30` window controls with `8px` radii. The focused window gets a stronger shadow and a brighter inset; the unfocused window recedes. The content area is a near-opaque panel with a slight blur, and the content inside it stays flat.

### Dock

In Iris, on desktop, a floating capsule at the bottom center: `28px` radius, `11px` padding, `58px` items with `17px` icon radii, `8px` gaps, a `20px` backdrop blur, and a `0 25px 56px` shadow. The start item is the accent; running windows get a small accent dot.

In Iris, on phones, the launcher dock stays a real dock: the launcher's glass capsule spanning the full width, `92px` high with `12px` padding, centered `60px` app-icon tiles at `19px` radii, `30px` glyphs and `14px` gaps, and no labels. The in-app tab bar is a separate floating Liquid Glass shelf above the content, with icon-and-label items; the two remain distinct because one opens apps and the other switches app sections.

On desktop and launcher, the dock tucks downward when a window is maximized/immersive (or a launcher app is open) and reveals again near the bottom edge. This is independent of the topbar tuck-away preference. The launcher search field uses the same Liquid Glass material at a 62% panel fill so its text stays readable over the wallpaper.

### App Tiles

In Iris, app tiles are flat by design: no card, no glass, no shadow. A `96px` tile with a `62px` icon (`18px` radius), a `13px` label, and hover/press feedback on the artwork. This is the deliberate exception to the control material.

### Store Cards

In Iris, the Store is the one editorial surface, and it still belongs to the OS. It uses the `238px` Store rail, the `36px` control scale, a `1320px` content cap, `38–48px` page titles, `32–40px` cover titles, and a `12px` metadata floor. Cover copy and artwork are separate panels; copy never sits directly on a screenshot without a scrim.

- **Cover:** a split `0.92fr / 1.08fr` panel, `310–360px` high, `18px` radius. Copy sits on the left with `76px 24px 22px` padding; artwork fills the right; a small bottom scrim is the only text-over-image treatment. The title is `clamp(32px, 3.4cqi, 40px)` / 720.
- **App card:** no outer card shell. A `2.5/1` media banner at `16px` radius, a `42px` icon at `12px` radius, a `14px` / 700 title, a `12.5px` summary, `12px` metadata, and a `36px` install pill. Hover lifts the image to `1.025` over `400ms`; press scales the card to `0.98`, translates it `1px`, and applies the inset pressed shadow.
- **Library card:** the one contained Store card: a `--row` background, a `1px` divider, a `15px` radius, a `168px` minimum height, and `13px` padding; three columns on desktop, one below `640px`.
- **Category / collection card:** `260×200`, `20px` radius, a bright tonal gradient, white text, a `22px` title, `12px` top/bottom metadata, and a tight shadow.
- **Product hero:** `22px` radius, a three-column icon/identity/action layout, a `250px` minimum height, `26px 30px` padding, a blurred screenshot backdrop at `blur(28px) saturate(1.25) brightness(1.28)`, an `112px` icon at `26px` radius, and a `34–48px` title.
- **Discover banner:** `22px` radius, `340–460px` high, a full-bleed screenshot with a left/bottom scrim, a `38–54px` title, a `38px` white pill CTA, and `28–30px` circular controls. The copy sits on a dark, blurred panel over the artwork, never as raw text on the screenshot.
- **Store chips:** In Iris, flat, not raised glass: a transparent field, a divider stroke, `36px` height, `12px` label, and an accent-filled selected state.
- **One surface per card:** the media is content, not a second card. Do not add an inner bevel, a second hairline, or a nested card shell.
- **Phone:** Store sections do not shrink inside the scrolling flex column. Category chips and the showcase spotlights become single horizontal swipe rails, the hero title uses the `28px` page scale, and the hero plus spotlight rail fit above the fold at `390px`.

## Design-System Contracts

The detailed, enforceable contracts live in
[`docs/design/design-system-contracts.md`](docs/design/design-system-contracts.md).
They adapt Practical UI to a windowed OS rather than a marketing website.

### Theme base

Every theme declares `base: "iris"` or `base: "ground"`. Iris is the default and
the native reference. Ground is the open foundation, not a theme. Both inherit
the shell invariants; the base controls the component and material defaults.
Legacy `rumahl` and `clean` values are normalized to Iris and Ground. See
[`docs/design/theme-architecture.md`](docs/design/theme-architecture.md).

### Theme override contract

- **Binding for every theme:** the shell invariants, state semantics, contrast and focus requirements, target sizes, permission/consent/recovery paths, reduced motion/transparency and performance fallbacks.
- **Iris defaults, not universal laws:** glass placement, flat content surfaces, capsule geometry, border vocabulary, gradients, weight roles, component descriptions and component breakpoints.
- **A derived theme may** introduce alternative materials (including glass content cards), its own documented type system, shapes, borders, component breakpoints, density and component appearance when it keeps the binding requirements true.
- **A theme override must not** remove the only route to an action, hide a permission or recovery surface, make focus invisible or colour-only, shrink functional text below `12px`, or make a visual effect a prerequisite for using the screen.

### Interaction states

Every control implements `default`, `hover`, `focus-visible`, `active`,
`selected`, `disabled`, `loading`, `empty` and `error` where applicable. This is
the canonical state list; component documentation references it instead of
restating a second version. Focus is never colour-only or invisible. Pointer,
keyboard and touch share one action; a focusable control must be visibly
present. Destructive actions use danger plus a named object and a cancel path.

### Forms

Labels are persistent and associated with the field; placeholder text is never
the only label. Required and optional fields are explicit, hints precede the
field, validation is inline, and a failed submit preserves the user's input.
Settings forms use one decision per row; long forms use one column.

### Semantic feedback

`color.success`, `color.warning`, `color.danger` and `color.info` are the only
semantic status colours, paired with a `*.surface` token. Every status also has
a label or icon; colour never carries meaning alone. The token pairs are checked
for AA contrast in light and dark themes.

### Type and measure

Every visible text role starts at `12px`; there is no `10–11px` legacy tier.
Default to `12–14px` for functional labels and `14–16px` for extended reading,
subject to theme scaling. Nothing below `12px` is acceptable, including
metadata and uppercase eyebrows. Long prose is capped at `68ch`, body text uses
at least `1.5` line height, and labels expose their full meaning through
wrapping or a full-name fallback. Iris uses the weight roles
`400 / 500 / 600 / 650 / 750` and established typography tokens instead of
inventing one-off sizes and weights; a derived theme may define its own
documented roles, but must still meet the floor, contrast and zoom requirements.
Validate at 200% zoom, with long translations and dynamic text sizes.

### Space and targets

Use the `4 / 8 / 12 / 16 / 24 / 28px` scale. Phone controls use
`--rumahl-ui-target-min` (`44px`), primary/standalone controls target `48px`, and
adjacent targets keep an `8px` gap. Small artwork may grow its hit area without
growing its visible shape.

### Copy

Status copy says what is happening and what to do next. Errors say what happened,
why, and how to recover. Empty states name the missing thing and the next step.
Buttons use verb + object; links describe their destination. German and English
stay equivalent.

### Verification

When available in the repository, `pnpm --dir frontend design-system:audit` checks axe, rendered widget contrast,
text floor, overflow, touch targets and the mobile single-pane resizer against
the development server. The audit hard-fails every visible text node below
`12px`. The manual gate adds a screen reader, 200% zoom, light and dark
wallpapers, reduced transparency and a physical phone.

## Do's and Don'ts

### Do:

- **Do** declare the theme base: `base: "iris"` for native/derived Iris themes, `base: "ground"` for a theme built on the open foundation. Omitting it means Iris.
- **Do** use the `36px` control scale and the `12px` / 600 control label in Iris; Ground and derived themes use their own component tokens.
- **Do** use readable `12–14px` functional text and verify scaling/zoom. Never go below `12px`.
- **Do** use Rumahl Green only for selection, primary action, active navigation, focus, and the mark in Iris.
- **Do** use a clearly visible focus indicator with at least a `2px` stroke or equivalent contrast and area; ensure it is not clipped by containers.
- **Do** use the component-approved pressed state; use `scale(0.98)` only when it will not harm input accuracy, layout or reduced-motion preferences.
- **Do** keep content surfaces flat and let the window glass show through in Iris.
- **Do** keep Iris Store surfaces flat: no backdrop filter, bespoke sheen, rim, or gradient.
- **Do** keep Store media inside its card; the media is content, not a second card.
- **Do** cap editorial content at `1200px` (`1320px` in the Store) on wide windows.
- **Do** keep app and Store UI in the UI sans in Iris; reserve Space Grotesk for the launcher greeting.
- **Do** provide at least `44px` mobile touch targets and use `16px` input text on iOS-class browsers to avoid focus zoom.
- **Do** keep Ground a foundation, not a theme card or store identity.
- **Do** let a derived theme define its own documented typography, shape, material and component language, provided it keeps the shell invariants, contrast, focus, target sizes, reduced motion/transparency and performance fallbacks.

### Don't:

- **Don't (Iris):** put glass on a content card, or nest glass inside glass. Derived themes may use glass content surfaces when contrast, focus, state legibility, hierarchy, reduced-transparency and performance fallbacks remain satisfied.
- **Don't** introduce a second accent hue in Iris or use the accent as a decorative surface wash.
- **Don't** use serif for product, detail, or app titles in Iris by default; a derived theme may choose a serif voice deliberately.
- **Don't** replace the native window chrome with a card or page header.
- **Don't** stretch a card, cover, or chart edge to edge just because the window is maximized.
- **Don't** put body copy directly on a screenshot without a scrim or a separate copy panel.
- **Don't** create a second card shell inside a card; one surface per card.
- **Don't** make the Iris Store look like a website inside a window; use the native rail, control scale, and window chrome. A derived theme may reinterpret the Store, but keeps OS navigation and window semantics.
- **Don't** use colour alone for selection, status, or errors.
- **Don't** invent rankings, badges, testimonials, or claims to fill a layout.
- **Don't** use sub-`12px` text for any visible role; never use tiny text to fix an overcrowded layout.
- **Don't** present Ground as a selectable theme or a second default identity.
- **Don't** reintroduce Aura as a separate theme or look; Iris is the renamed default.
- **Don't** treat an Iris aesthetic choice — glass placement, capsule shapes, type roles, gradients, borders or component breakpoints — as a universal theme law. Scope it to Iris or record why the shell itself requires it.

## System boundaries and theming

### One system, multiple shells

- **Desktop** is a true windowed workspace: resizable/dragging windows, persistent chrome when configured, multitasking and density suited to a keyboard/pointer.
- **Launcher / touch** preserves OS semantics while increasing reachability and hit areas; a grid is a launcher, not a website hero.
- **Mobile** uses the shared app frame, native-feeling navigation hierarchy and thumb-accessible actions; it does not clone desktop geometry at smaller widths.
- **First-party apps** inherit shell and rumahl UI tokens. They may have task-specific layouts, but never fork system navigation or change what close/back/home means.
- **Third-party apps** remain visually and functionally distinct inside their declared bounds. Do not assume rumahl can style cross-origin content; system-provided permission, error, loading and install surfaces use rumahl chrome.
- **Marketing website** and **Store editorial surfaces** may feature stronger art direction. The OS shell remains quiet and task-first.

### Two bases

- **Iris** is the default theme and the native reference. It is the starting point for themes that want the rumahl component language.
- **Ground** is not a theme. It is the open, brand-neutral foundation for themes that want to build their own presentation. It has no theme card, no store entry and no default look.
- A theme declares one base in its manifest. The shell resolves the base and applies the matching foundation before the theme's own tokens and CSS.
- Shell invariants are inherited by both. A theme may skin the shell; it may not change what the shell means.

### Token contract

The opening YAML is a **human-readable snapshot**, not a fully resolved token schema. Its `colors.primary` represents the default Iris seed; `colors.on-accent` is a *computed semantic role*, not a literal hex. Implementers must resolve all roles through the real theme engine; never parse descriptive placeholders as CSS values.

Use three levels, without assuming this Markdown defines actual exported variable names:

| Level | Purpose | Example roles |
| --- | --- | --- |
| Primitive | Theme-specific raw material | Neutral ramps, accent seed, opacity, radius, blur |
| Semantic | Usage and contrast meaning | Surface, on-surface, accent, on-accent, border, focus, danger |
| Component | Local appearance from semantic roles | Button fill, nav selected, window rim, row hover |

A component should consume semantic/component roles, **not** hardcoded palette entries. In an alternative user theme, retain the role while changing the resolved value. User accent and radius preferences may alter the default Iris appearance; preserve meaning and contrast.

The YAML's `components` block is a role sketch, not a literal fill specification. In Iris the primary button is a tint over the shared control material, secondary buttons and inputs are recessed, and group rows use the tonal `--row` surface. A Ground-based theme may replace those appearances through its own component tokens.

### Visual composition vs functional behavior

The next maturity step is not more tokens; it is a clear line between what a
theme composes and what the shell guarantees.

- **Themeable composition:** surfaces, borders, radii, typography, colour roles,
  material, motion, icon treatment and the inner composition of a component,
  provided the component contract still holds (label, state, target, focus,
  scroll behaviour).
- **Protected behavior:** what an action means, the only route to an action,
  consent and permission surfaces, focus visibility, target floors, text floor,
  state feedback under reduced motion, and the absence of privilege escalation.
  Themes may restyle a window control; they may not remove it.

Evidence for that line is the `com.example.retro` "Retro Desk" theme: an opaque,
square, serif/monospace 1990s desktop built with `!important`-free CSS on the
Ground base. It restyles the real shell rather than isolated Storybook
components. The exercise produced the remaining shell recipe hooks (dock
material, opaque label ink, adaptive fade duration) and exposed fixed palette
leaks in the Ground base; those are fixed at the host, not in the theme.

Icon packs follow the same rule: a theme supplies artwork as validated shape
data for the fixed system-icon vocabulary, never HTML or SVG source. The shell
keeps size, position, the accessible name and the `currentColor` contract; app
icons and third-party content remain app data.

**Meridian** is the production-shaped proof: a dark editorial theme with brass
roles, serif display type, a taskbar shell layout, compact chrome and its own
icon pack. It ships as an installable package and the public demo installs it
automatically as a non-native theme, so the same artifact is exercised without a
backend and through the normal installer. Iris stays the built-in default; a
theme is never presented as native.

Rule of thumb for new shell CSS: consume a semantic role or a named recipe
variable. If a visual property cannot be changed without editing shell code,
that is a missing recipe, not a theme limitation to work around with
`!important`.

### Appearance and performance modes

- **Light / dark:** equal quality, not a dark inversion of light. Verify both. With mode `auto`, the UI reflects the scheme the shell actually resolves from the browser preference; an explicit light/dark choice is stored separately.
- **Scheme-aware glass chrome:** the dock and widget tint is composited over a light or dark glass base, so toggling the scheme changes their background even when the accent is unchanged. The custom glass colour remains an optional accent tuning.
- **Adaptive contrast:** keep text legible over glass as the wallpaper or video changes. Do not rely on a single sampled frame; use a stable fallback surface when uncertain. Avoid distracting flicker.
- **Reduced transparency / solid materials:** replace translucent chrome with opaque theme surfaces, preserving depth through borders and hierarchy rather than blur.
- **Reduced motion:** remove nonessential movement, parallax, scale and animated glass. State changes must remain understandable.
- **Transparency vs. performance:** transparency and the performance/ultra switches are mutually exclusive. Enabling transparency leaves performance mode; turning transparency off never disables the control that turns it back on.
- **High performance / ultra performance:** degrade effects gracefully; content, focus rings and feedback remain usable with blur, advanced contrast or animation disabled.
- **High-contrast and text scaling:** allow theme typography to grow without clipping, lost labels or off-screen action buttons.

**Progressive enhancement rule:** if a visual effect fails, the screen must remain complete, readable and operable. Glass and shader effects are enhancements, never prerequisites for using the OS.

## Information architecture and composition

### Start with the user's job

Each screen has an explicit primary question: *What is the user trying to find, understand or change?* The first visible region should answer that question. Put the main action near the relevant object rather than adding a detached prominent button just to balance the composition.

- **Settings:** discoverable navigation, current state, reversible changes, contextual explanation. Favor grouped rows over decorative dashboards.
- **Files:** location and selection context, clear file metadata, predictable commands; bulk actions appear with selection.
- **Store:** application identity, trustworthy screenshots, compatibility, permissions, price (where applicable), install/update state and relevant actions. Do not fabricate reviews or metrics.
- **Launcher:** fast app discovery and search; wallpaper and greeting support the user rather than competing with apps.
- **System alerts and recovery:** clear severity, affected resource, what happened, next safe step and how to learn more. Never obscure recovery behind effects.

### Hierarchy without noise

Make hierarchy with position, grouping, whitespace, readable text size and restrained emphasis **before** adding a new surface, shadow or accent. Do not use a large bold heading for every card. Related items align to the same invisible grid; compact interfaces still need consistent rhythm. A section should be recognizable by its heading and content relationship, not by an extra border around everything.

A screenshot, photo or app artwork must be authentic or clearly labelled as mock/demo content. Use appropriate crop and focal point; screenshots must remain understandable. No generic stock photos, fabricated user identities, fake testimonials, pseudo-code decoration, random chart data or gratuitous gradients to make a screen appear finished.

### Windows and a visible dock

The dock can slide away for maximized windows and launcher apps (**Hide dock**).
When that is off, the optional **Keep windows above the dock** setting reserves
the dock row: maximized, snapped and floating windows end above the visible dock
instead of running behind it. The reserved space is measured from the real dock,
so theme-specific dock heights and offsets are respected, and fullscreen windows
still own the whole screen.

## Interaction behavior

The canonical state list is defined once in [Interaction states](#interaction-states). The rules below govern behavior within those states; they do not restate the state inventory.

- **Focus:** visible under keyboard navigation, not clipped by rounded containers or translucent overlays. Maintain a logical tab order and restore focus after closing dialogs.
- **Touch:** no hover-only instructions or actions. Hit regions and visual controls may differ in size; avoid invisible overlapping hit targets.
- **Keyboard:** Enter/Space activate relevant controls, Escape dismisses applicable overlays, arrows navigate documented composite widgets, and dragging has an accessible alternative where practical.
- **Async actions:** distinguish request pending from completion. Prevent accidental duplicate actions, preserve user input after errors and explain how to retry.
- **Destructive changes:** name the object and consequences; offer cancel and undo where possible. Do not use danger color for routine navigation.
- **Motion:** animation communicates relationship (opening, moving, selection or progress); never masks latency or invents progress. Use consistent timing and easing from the implementation's motion tokens.
- **Persistence:** preview temporary changes when appropriate. A saved preference should report its scope clearly (device, user account or system) rather than implying global behavior.

### Layout stress tests

Before accepting a component or screen, test: empty data; one item; 50+ items; a very long filename; German/English translations; narrow and ultrawide windows; high zoom; offline or partial failure; system font fallback; a bright patterned wallpaper; a dark high-detail wallpaper; and a theme without transparency. Fix truncation at the layout level rather than shrinking text until it fits.

## Accessibility and inclusive design

Accessibility is a **quality gate**, not a special theme or post-processing task.

- Aim for at least WCAG 2.2 AA where applicable. In particular, normal text should meet 4.5:1 contrast and large text 3:1; essential non-text UI boundaries and state indicators should meet 3:1 where required. Test against the *composited* wallpaper and glass, not only against token hex values.
- Never convey state only by color, blur, motion, position, icon shape or sound. Pair statuses with visible labels or accessible descriptions.
- Preserve keyboard operation, semantic roles, accessible names, field associations, error messages and screen-reader announcements for asynchronous outcomes.
- Default phone hit targets follow the current 44px contract; check spacing and occlusion for tiny adjacent actions. Respect safe areas, virtual keyboards and screen readers.
- Support 200% zoom without information loss; accommodate text resizing and browser/system font changes. User preferences take precedence over the density examples in this file.
- Keep motion optional; avoid rapid flashing and unnecessary infinite animation. For dynamic wallpaper, stabilize adaptive text-color changes to avoid strobing.
- Dialogs must identify their title and purpose, contain a predictable close/cancel path and manage focus appropriately.

## Quality bar: anti-patterns

Avoid the common AI-generated UI failure modes:

| Avoid | Prefer |
| --- | --- |
| A gradient or accent fill on every panel | Neutral surfaces with accent reserved for true state/action |
| Nested glass with no hierarchy or contrast check | One clear material boundary; flat content in Iris, alternative materials only with contrast and performance validation |
| Every element treated as a floating card | Real grouping, whitespace and dividers |
| Inconsistent custom pill/radius/blur per screen | Shared component tokens |
| Tiny text used to fit an overcrowded window | Reprioritized content, wrapping, responsive disclosure |
| Arbitrary marketing-style hero in a utility app | Context, content and primary task visible immediately |
| Unrelated icons, emoji or invented illustrations | Existing system iconography and authentic product imagery |
| Fake chart values, fabricated success states or empty lorem ipsum | Real content, realistic fixtures clearly labelled, truthful placeholders |
| Motion on every hover or scroll | Reserved, purposeful state transitions with reduced-motion fallback |
| Desktop UI compressed to phone width | Deliberate mobile navigation, priorities and reachability |
| Per-page overrides that fight the global theme | Shared semantic roles and component updates |
| Visual polish without behavior checks | Rendered, keyboard, touch, screen-reader and performance review |
| A second default theme or an Aura identity beside Iris | One default: Iris; Ground is a foundation, not a theme |

A distinctive design is not a louder design. The recognizable rumahl signature is **native spatial structure, coherent materials, precise interaction and a restrained brand signal**.

## Review and acceptance checklist

Use this checklist when reviewing a design change or AI-generated implementation. A checked item requires real observation or a verified test result; do not claim automated checks ran unless they did.

- [ ] **Task:** the primary user goal and next step are obvious; product terminology is accurate.
- [ ] **System fit:** the surface uses existing chrome, tokens and components; no parallel visual language was created.
- [ ] **Theme base:** the theme declares Iris or Ground; Ground is not presented as a theme; shell invariants survive.
- [ ] **Hierarchy:** primary/secondary actions and informational relationships are clear without decoration.
- [ ] **States:** applicable default, focus, pressed, disabled, pending, empty, success, error and destructive flows are covered.
- [ ] **Themes:** light/dark, theme accent changes, solid mode and wallpaper extremes are readable.
- [ ] **Responsive:** desktop, small window, launcher/touch and phone behavior have been inspected where relevant.
- [ ] **Accessibility:** contrast, focus, keyboard, names/labels, zoom, target sizes and reduced-motion behavior have been evaluated.
- [ ] **Data integrity:** all labels, screenshots, statuses and claims are real or explicitly presented as fixtures.
- [ ] **Resilience:** no effect or loading failure blocks the core task; long content and localization do not break layout.
- [ ] **Performance:** animations, blur and sampling do not create unacceptable interaction lag; low-effects fallback works.
- [ ] **Verification:** review includes screenshots at relevant viewports and a short manual task walkthrough; automated audit output is attached if available.
- [ ] **Documentation:** intentional new patterns are reflected in the real component contracts/stories before this document is updated.

### Change-review template

For significant changes, include in the PR description:

```text
Surface / shell:
Theme base (Iris / Ground / derived):
User task:
Existing pattern reused (or reason for new pattern):
Before / after screenshots (light, dark and relevant mobile viewport):
States tested (empty/loading/error/focus/etc.):
Accessibility and reduced-effects check:
Unresolved tradeoffs / exceptions:
```

## Source influences and scope

This design record combines the established rumahl OS UI with principles informed by:

- [Impeccable](https://impeccable.style/): deliberate visual critique, focused polish, reusable decisions and browser-based verification. Its recommendations are not product requirements.
- [Taste Skill](https://github.com/Leonxlnx/taste-skill): strong art direction, non-generic presentation, authentic assets and rendered consistency checks. Its landing-page templates, section-per-screen layouts, hero animations and page-specific effects **do not apply automatically** to a native OS.
- [Practical UI](https://www.practical-ui.com/) by Adham Dannaway: actionable principles for hierarchy, restraint, typography, color, spacing, forms, buttons, copy and accessibility. This document paraphrases general principles; it does not reproduce the book.

All three are **reference material**. For rumahl OS, a functioning, understandable, accessible interface outranks any external aesthetic recipe.
