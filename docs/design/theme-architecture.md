# Theme architecture: Iris and Ground

Status: normative for the shell and UI theme runtime. This document is the
short contract behind `DESIGN.md`; it does not replace the component and
accessibility contracts in [`design-system-contracts.md`](design-system-contracts.md).

## Two bases, one shell

rumahl OS has **one shell** and **two theme bases**. A base is not a theme. It
is the starting material a theme builds on.

| Base | Manifest value | Role | Not |
| --- | --- | --- | --- |
| **Iris** | `base: "iris"` | The native default theme and the reference for themes that want the rumahl component language: green seed, Inter/Space Grotesk, glass chrome, capsule controls, flat tonal content. | Not a requirement for every theme. A theme may deliberately leave Iris. |
| **Ground** | `base: "ground"` | The open foundation for themes that do not want Iris: a plain, square, flat, shadow-less baseline with no brand identity. | Not a theme. It has no theme card, no store entry, no name, no seed and no default look. |

A theme declares the base it builds on in its manifest:

```json
{
  "id": "com.example.theme",
  "name": "Example",
  "base": "ground",
  "tokens": { "color.accent": "#..." }
}
```

`base` is optional. Omitting it means **Iris**. The shell never guesses a base
from a theme's colours or CSS. Packages such as `rumahl UI Core` and Terminal
declare `base: "ground"`; they are themes built on Ground, not Ground itself.

### The default theme

`com.rumahl.default` is the default theme. Its visible name is **Iris**; it was
previously called **Aura**. This is a rename, not a new visual identity: the
theme keeps its green seed (`#28694c`), Inter body face and Space Grotesk
launcher face. There is no separate Aura look or Aura theme in the product.

The public demo and the appearance picker may apply **looks** (accent/material
tunings). A look is not a theme and must not introduce a second default
identity. Selecting the Iris look restores the theme defaults.

## Shell invariants

These rules apply to Iris, Ground and every derived theme. A theme may change
appearance; it may not change what the operating system means or how it is
operated.

- **Window semantics.** Windows keep titlebar, drag, resize and window
  controls. Mobile keeps the shared navigation bar, back affordance and Home
  action. A theme may restyle them; it may not replace them with a page header
  or remove the exit path.
- **Focus and keyboard.** Every focusable control has a visible focus
  indicator under keyboard navigation, is reachable in a logical tab order and
  is not clipped by a rounded or translucent container.
- **Targets.** Phone controls keep the `44px` target contract. Adjacent
  targets keep an `8px` gap. Visual artwork may be smaller than its hit area.
- **State semantics.** Default, hover, focus-visible, pressed, selected,
  disabled, pending, empty and error states remain distinguishable. Colour is
  never the only carrier of meaning.
- **Permissions and recovery.** Permission, consent, denied, error and
  recovery surfaces use rumahl chrome, name the affected resource and offer a
  safe next step. A theme cannot hide or bypass them.
- **Light and dark are peers.** Both are complete, readable palettes; dark is
  not a mechanical inversion of light.
- **Reduced motion and reduced transparency.** Non-essential motion, scale,
  parallax and blur can be removed without losing state feedback. Solid mode
  replaces glass with opaque theme surfaces.
- **Performance fallbacks.** If blur, sampling or a shader fails, the screen
  remains complete, readable and operable.
- **Persistence.** Reloading, restoring a session or reconnecting must not
  grant permissions, change the selected account or silently change a saved
  preference.
- **Native composition.** The top bar, dock, launcher, windows, Settings rail
  and phone frame remain recognisably rumahl OS chrome. Themes may skin them;
  they may not invent a second navigation language or a second window model.
- **No privileged host access from apps.** Visual theming never widens an
  app's bridge or filesystem permissions.

## What a theme may change

Within a base, a theme may override:

- semantic colour roles and the accent seed;
- typography families, roles, scale, weight system and measure;
- radii, control heights, density and spacing tokens, provided target floors
  and layout stability are preserved;
- material: glass, solid, or a theme-specific surface treatment, including
  alternative content materials such as glass content cards;
- component breakpoints, provided the shell composition boundary and the
  `360px` support floor remain usable;
- component appearance through component tokens and CSS;
- slot composition, where the theme manifest supports slots;
- its own parameters and preset metadata.

A theme must not:

- change what close, back, home, install, allow, deny or cancel mean;
- remove the only route to an action or hide a permission/consent surface;
- introduce sub-`12px` text or an undersized target;
- make focus invisible, colour-only or clipped;
- rely on a single wallpaper frame for text contrast;
- make blur or animation a prerequisite for using the surface;
- present Ground as a selectable theme.

## Runtime contract

- `ThemeBase` is `"iris" | "ground"`.
- Manifest and SDK input may still use the legacy values `"rumahl"` (Iris) and
  `"clean"` (Ground). They are normalized at load time by
  `normalizeThemeBase` in `@rumahl/ui` and by `defineTheme`/`themeFromPackage`.
- The shell exposes the resolved base as `data-theme-base="iris"` or
  `data-theme-base="ground"` on the shell root. No runtime selector uses
  `data-theme-base="clean"`.
- `base.css` owns the Ground foundation variables. `shell/base-ground.css` owns
  the Ground shell chrome reset; its override rules join the `reference` layer
  after `reference.css` so they beat the reference solid-surface material
  without an extra specificity war. The variables stay unlayered so they beat
  the shared recipes. Iris is the default component language and needs no base
  selector.
- An unknown or missing base resolves to Iris. A malformed base must not grant
  a theme additional shell behaviour.

## Base-specific defaults

`tokensForBase(base)` in `@rumahl/ui/tokens` is the single source of structural
fallbacks. `defineTheme`, `themeFromPackage` and the shell's
`buildSnapshotTheme` all resolve the base first and start from that set.

| Role | Iris defaults | Ground defaults |
| --- | --- | --- |
| Accent | rumahl green `#28694c` | neutral browser blue `#1a73e8` |
| Type | Inter body, Space Grotesk display | system UI stack for both |
| Shape | `23px` window, `28px` dock, `18px` icon | `0px` via `--ground-radius` |
| Material | glass, blur/saturation, morphism | solid, no blur, no sheen/rim |
| Wallpaper | bundled photographic wallpaper | plain white gradient |
| App inputs | glass | solid |

A theme package merges its own tokens over its base defaults. It cannot inherit
the other base by accident: a Ground theme that declares no typography gets the
system stack, not Inter or Space Grotesk.

A Ground theme that declares both `light` and `dark` modes opts into the
generated scheme palette (derived from its accent and neutral surface roles) by
default. Set `"paletteTuning": false` to own every scheme token and keep the
authored palette in all system modes. A single-mode theme keeps its authored
palette regardless. `locked` themes never receive device colour/material tuning.
Bundled Core opts in explicitly; Dashboard and Terminal opt out. This is why Core
can follow the system scheme while Dashboard stays light-only and Terminal stays
dark-only.

## Cascade ownership

From lowest to highest authority:

| Layer / source | Owner | Responsibility |
| --- | --- | --- |
| `foundation` | `styles.css`, `@rumahl/ui/base.css` | root reset, box model, base typography and the Ground foundation |
| `presentation` | `materials.css`, `default-theme.css`, `new-design.css`, shell layouts | legacy Iris chrome and presentation |
| `reference` | `shell/reference/reference.css`, Ground reset rules from `base-ground.css` | reference chrome and the Ground chrome override; layered above presentation, appended in source order |
| Unlayered host CSS | `controls.css`, shell components, `mobile-system.css`, `font-scale.css` | component contracts and accessibility corrections |
| Theme CSS | installed stylesheet (adopted, unlayered) | theme-specific presentation and recipe overrides |
| Token CSSOM | `ThemeProvider` on `<html>` | resolved token values for the active theme |

`!important` is reserved for three families: the Ground foundation reset
(variable-driven and scoped to `[data-theme-base="ground"]`), accessibility/OS
invariants (font scaling, reduced motion, forced colours, protected chrome), and
legacy reference guards. Themes should not need it; recipe variables are the
override surface. The Ground reset lives in the `reference` layer so it beats the
reference solid material while remaining overridable through its variables.

Consequences:

- A theme stylesheet can override the `reference` layer without `!important`.
- Host component contracts stay in the unlayered group so themes cannot remove
  focus, target or reduced-motion behaviour.
- Themes that need values on portalled menus and dialogs should set recipe
  variables on `:root`, not only on `.shell`.
- The top bar is a transparent strip with floating islands. Solid material makes
  the islands and windows opaque but must not paint `.menubar` itself, otherwise
  the wallpaper stops below the top of the screen.
- `styles.css` must not reintroduce a second unlayered `:root` block with a
  branded font stack; the reference stylesheet already uses the typography
  token.

## Ground geometry and material overrides

Ground keeps its square, solid default with a universal chrome reset, then
re-exposes the recipe variables for the main families:

1. `--ground-radius` is the global fallback for chrome that has no more
   specific recipe variable.
2. `shape.radius.window`, `.dock` and `.icon` tokens feed `--window-radius`,
   `--dock-radius` and `--dock-item-radius`.
3. Individual recipe overrides (`--window-radius`, `--menu-radius`,
   `--group-radius`, `--toolbar-radius`, `--widget-radius`, …) win over the
   matching foundation default.
4. Menu material is controlled by `--menu-background`, `--menu-border`,
   `--menu-shadow` and `--menu-backdrop`; the host keeps those declarations
   authoritative so a theme cannot half-apply a glass recipe.
5. Ground widgets are solid. `--widget-background`, `--widget-border`,
   `--widget-ink`, `--widget-muted` and `--widget-shadow` replace the
   wallpaper-derived adaptive ink, because that ink assumes a glass surface.
   A dark Ground widget must flip `--widget-ink` and `--widget-muted`.
6. The dock is reference glass with its own sheen. `--dock-background`,
   `--dock-border`, `--dock-shadow`, `--dock-surface`, `--dock-surface-border`,
   `--dock-surface-shadow` and `--dock-sheen` replace the host and glass-surface
   material. The fallbacks are the current Ground look, so a theme only sets what
   it changes; `--dock-sheen: none` removes the reference gloss.
7. A theme that paints an opaque surface behind a desktop label sets
   `--label-ink`; the wallpaper sampler keeps owning the default ink. Without
   the hook, an opaque label would keep the light-on-dark wallpaper ink and
   become unreadable. `--adaptive-color-duration` shortens or removes the
   wallpaper cross-fade for opaque themes.

A Ground theme therefore changes geometry by setting a variable or token, not
by redeclaring `border-radius` with `!important`. Direct CSS that redeclares a
protected chrome property needs the host's permission; the supported contract
is the variable. Iris content radius remains `--window-content-radius: 12px`;
Ground defaults it to `0px` and a theme may override it independently of the
window radius.

## Icon packs

A theme may ship artwork for the shell's system icons. Packs are plain data, not
HTML or SVG source:

```json
"icons": {
  "search": {
    "viewBox": "0 0 24 24",
    "filled": false,
    "shapes": [
      { "tag": "rect", "attrs": { "x": 3, "y": 3, "width": 13, "height": 13, "rx": 1.5 } },
      { "tag": "path", "attrs": { "d": "M16 16L21.5 21.5" } }
    ]
  }
}
```

- Names come from the fixed `ICON_NAMES` vocabulary (`search`, `settings`,
  `home`, `grid`, `store`, `window-close`, …). An unknown name is a warning and
  is ignored; valid names in the same pack still install.
- Shapes are limited to `path`, `circle`, `ellipse`, `rect`, `line`, `polyline`,
  `polygon` and `g`, with an allowlist of presentation attributes. Scripts,
  images, links, event handlers, external `url()` references, oversized paths
  and invalid viewBoxes block the install (`unsafe-icons`).
- Icons inherit `currentColor` and the shell's size/position. A pack may set
  `filled: true` for solid artwork; `viewBox` defaults to `0 0 24 24`.
- Packs reach every shell icon that goes through `IconBase` (top bar, dock,
  menus, window controls, Files/Store chrome). App artwork, app icons and
  third-party app content are app data and are not part of the pack.

## Reuse findings: the Retro Desk theme

Two bundled packages exercise the contract from different directions.

`meridian.json`/`com.example.meridian` is a production-shaped theme: dark ink,
warm ivory and brass roles, Manrope body with Playfair display headings, a
classic **taskbar** shell layout, compact window chrome and a thin-line icon
pack. It is not a built-in theme; the public demo installs it automatically as a
manual theme on a fresh browser profile, and the same JSON can be installed in
the developer server through the theme manager. The demo records which packages
it already offered, so a theme the visitor removes stays removed.

`retro.json`/`com.example.retro` was built as a deliberately foreign Ground
theme: square 1990s chrome, Courier body text, Instrument Serif section titles,
a beige/oxblood palette, an opaque patterned wallpaper, no glass, no motion, and
**no `!important`** in its stylesheet. It exercises the same shell the product
uses, not a Storybook-only component.

What the theme could do without shell changes:

- replace every scheme role, typography family/display family, radius token,
  wallpaper, icon size and motion duration through tokens;
- restyle windows, title bars, top bar islands, menus, widgets, dock items,
  desktop icons/labels, settings groups, Files and Store cards, buttons and
  inputs through unlayered theme CSS;
- drive dock, menu, widget and shape behaviour through the documented recipe
  variables;
- reach portalled menus by setting recipe variables on `:root`.

Gaps the theme exposed, and how they were closed:

| Gap | Effect | Fix |
| --- | --- | --- |
| Dock material belonged to the reference glass host | an opaque theme still got the floating glass surface | dock recipe variables in `base-ground.css` |
| Opaque desktop labels kept the wallpaper ink | labels invisible on the theme's own label surface | `--label-ink` recipe, sampler remains the fallback |
| Perpetual adaptive cross-fade | labels/widgets never settled because the sampler retriggered the transition | `--adaptive-color-duration`, consumed by the existing transition rules |
| The ported desktop palette kept a navy family (`--nd-*`) | inner window text stayed blue-black | Ground maps `--nd-*` onto semantic roles |
| The Ground base hardcoded Core blue for links, focus, selection and Settings navigation | red theme kept blue links, focus rings and selected rows | every interactive default now derives from accent/on-accent/surface/outline |
| Ground control recipes still fixed light greys (`control-raised`, `control-hover`, borders, icon tile ink) | a dark theme showed white raised controls and invisible tile glyphs | those defaults now derive from surface/surface-strong/outline/text roles |

Remaining known limits (intentional, not bugs):

- Theme CSS is unlayered and wins over the `reference` layer, but a host rule
  with the same specificity that appears later still wins. Themes raise
  specificity or use a recipe variable; they do not add `!important`.
- Important declarations in an earlier layer outrank important declarations in a
  later one. That is why shell chrome recipes live in `base-ground.css` and why
  an `!important` host guard cannot be overridden from theme CSS.
- The safety check treats any selector that begins with `.shell` as a critical
  region. A theme therefore cannot `display: none` a chrome descendant; it must
  replace the surface through a token or recipe instead of hiding it. This is
  deliberately conservative for a security-relevant guard.
- App icon artwork, app content and third-party app documents are data, not
  themeable chrome.
- A `!important` shell rule that is still hardcoded (none remain for the tested
  surfaces) would need a new recipe before a theme can own it.

## Token layers and ownership

The system uses four layers. A value may move down the list only when it has a
stable role; component-local optical values stay in component CSS.

| Layer | Examples | Owner | Notes |
| --- | --- | --- | --- |
| **Primitive** | accent seed, font stacks, `space.1…6`, `shape.radius.*`, `motion.*`, raw surfaces | Theme tokens | Implementation values. A theme may replace them, but they are not a required aesthetic. |
| **Semantic** | `color.text.primary`, `color.text.muted`, `color.surface.strong`, `color.outline`, `color.on.accent`, `color.success/warning/danger/info`, `color.on.wallpaper`, `color.shadow` | Theme tokens | Meaning stays stable across bases and components. |
| **Derived semantic** | `color.window.background`, `.background.solid`, `color.side`, `color.row`, `color.divider`, `color.accent.ink` | `materials.css` / `App.tsx` | Computed from the active tokens, scheme, material and contrast; themes should not set them directly unless they intentionally replace the material system. |
| **Component** | `--window-*`, `--menu-*`, `--dock-*`, `--group-*`, `--toolbar-*`, `--widget-*`, `--control-*`, `--type-*`, `--motion-*` | `recipes.css`, `base.css`, `base-ground.css` | The stable override surface. Geometry is read on `.shell`; portal material variables may also be set on `:root`. |

Resolution order is always:

1. selected theme tokens / component CSS
2. declared base defaults (`tokensForBase`)
3. the semantic or component fallback in the consuming rule
4. a safe system fallback

`applyTokens` projects tokens onto `<html>`, so every portal inherits the
colour, type and material roles. Component recipes are declared on
`:root, .shell`; base-specific recipes are declared on
`[data-theme-base="…"]`. A theme that needs a portalled menu or dialog to
differ from the shell sets the relevant recipe variable on `:root` (or on both
`:root` and `.shell` when the shell also needs it).

## Typography, spacing and motion roles

Typography roles in `recipes.css` reproduce the approved Iris scale while
remaining theme-overridable:

- `--type-chrome-size/weight`: menu bar and system chrome (12px/400).
- `--type-body-size/weight`: body and secondary copy (13px/400).
- `--type-label-size/weight`: labels and metadata (12px/600).
- `--type-compact-size/weight`: compact file/store copy (12.5px/520).
- `--type-title-size/weight`: page titles (30px/680).
- `--type-window-title-size/weight`: window titles (15px/540).

The 12px floor is binding. A `<small>` element may not shrink below it just
because the user agent says so; set the role size explicitly. Themes may define
a different type system as long as the floor, measure, focus and target
contracts hold. Global spacing tokens (`space.1…6`) are layout-level; optical
component spacing (`5px`, `7px`, `9px`, `15px`, …) is intentional and belongs to
the component recipe, not to a universal scale.

Motion roles classify gestures rather than force one style:

- `--motion-feedback-duration` / `--motion-surface-duration`
- `--motion-hover-duration`
- `--motion-easing-standard` / `--motion-easing-spring`
- `--motion-spring-bouncy` / `--motion-spring-soft` / `--motion-spring-snap`
- `--adaptive-color-duration`: wallpaper-sampled label and widget cross-fade
  (default `1.4s`, widgets `0.28s`). Opaque themes set `0ms`; the value feeds the
  same `!important` transition rules, so a continuous sampler cannot keep an
  opaque label mid-fade.

`kinetics.css` consumes the spring roles. `motion.css` remains the
reduced-motion and animations-off authority; disabling motion never removes
state feedback, progress or error communication.

## Theme safety and compatibility

`theme-safety.ts` validates what can be checked statically:

- Primary text: **4.5:1** error below the threshold.
- Muted text: **4.5:1** warning, **3:1** hard error. This keeps older packaged
  themes installable while surfacing the AA gap.
- Accent/focus against each surface: **3:1** error (non-text UI).
- Text on the accent: **4.5:1** warning, **3:1** hard error.
- Translucent `color.surface` is composited over `color.canvas.background`
  before its text contrast is checked.
- Critical chrome that would be hidden or disabled is an error. The check is
  conservative: any `.shell`-prefixed selector counts as critical, so hiding a
  chrome descendant is rejected even when the theme would replace it.
- Custom tokens and legacy `rumahl`/`clean` base names are warnings, not
  blockers. Unknown capabilities, unsafe code and external resources remain
  errors.

Adaptive wallpaper labels are checked at runtime, not statically: the shell
samples photos/videos per label and uses the average colour for CSS gradients,
then applies a worst-case-aware halo. Themes remain responsible for a readable
`color.on.wallpaper` fallback when no wallpaper can be sampled. High-contrast,
reduced-transparency and reduced-motion settings keep the same ink/halo logic.

The portable theme package format is schema **v1**. Packages may declare
`schemaVersion: 1`; an unknown future version is warned about and validated with
the v1 rules rather than rejected. The signed UI contract keeps its separate
`manifestVersion: 1` / `uiContractVersion: 1` and is not silently widened.
Additive token/role changes are compatible; removing or changing the meaning of
a token requires a documented migration. Existing packages remain valid and are
covered by the bundled-theme compatibility test.

## Migration notes

- Persisted themes with `base: "rumahl"` load as Iris.
- Persisted themes with `base: "clean"` load as Ground.
- Themes without `base` stay Iris. Their explicit tokens and CSS are unchanged;
  only tokens they omitted fall back to Iris as before.
- Ground packages that omitted type, shape or material now receive the neutral
  Ground defaults instead of inherited Iris values. This is intentional:
  `core.json` becomes system-font/square/solid, Terminal already declared its
  own values, and Dashboard's declared `18px` shape tokens now reach the
  window/dock/icon instead of being flattened to the old universal `0px`.
- A legacy `clean` theme that relied on inherited Iris radii or Inter must
  declare `shape.radius.*` / `typography.family` (or its own CSS) to keep that
  look. No silent Iris branding is reintroduced for it.
- The rename from `base-clean.css` to `base-ground.css` is internal; theme
  packages do not import shell CSS paths.
- New theme packages should use `iris` or `ground` directly.
- `reference.css` now lives in the `reference` layer. Existing theme CSS is
  unlayered and therefore still wins; no package change is required.
- Tests cover both legacy aliases, base-specific token resolution, Ground
  radius/material overrides, token-to-render consistency and the absence of a
  separate Aura theme/look.

## Review checklist

- [ ] The theme declares `base: "iris"` or `base: "ground"`.
- [ ] Shell invariants are intact in light, dark, reduced-motion and solid
      material modes.
- [ ] The theme does not present Ground as a theme.
- [ ] A Ground theme resolves to system type and a neutral accent unless it
      declares its own.
- [ ] Ground geometry/material changes use tokens or recipe variables; no
      `!important` is added by the theme for protected chrome.
- [ ] Focus, targets, status semantics and recovery paths survive the theme.
- [ ] Primary/muted/on-accent contrast passes the role thresholds in light and
      dark, including composited translucent surfaces.
- [ ] Widgets, menus and labels remain readable over light, dark, CSS-gradient
      and photographic wallpapers.
- [ ] Text stays at or above the 12px floor; `<small>` does not shrink through
      the user-agent default.
- [ ] Motion uses the named roles and collapses under reduced motion without
      losing state feedback.
- [ ] The default theme remains Iris; no second default identity is introduced.
