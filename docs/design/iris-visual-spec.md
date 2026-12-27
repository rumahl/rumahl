# Iris visual specification

Status: normative reference for the approved native appearance. This describes
**Iris**, not a restriction on Ground or derived themes. Runtime values come from
`@rumahl/ui/tokens` and `@rumahl/ui/palette`; the theme architecture owns the
override rules.

## Identity

Iris is the default theme (`com.rumahl.default`), formerly Aura. Its identity is
a calm green seed, a glass window system, soft depth and a compact native-density
typography language. It is not a generic browser theme and must not be replaced
by a generic component-library look.

## Colour roles (Iris light)

| Role | Value |
| --- | --- |
| Accent | `#28694c` |
| Accent strong | `#4f8f78` |
| On accent | `#ffffff` |
| Canvas | `#c9c9ce` |
| Panel / titlebar | `#f5f5f7` |
| Surface | `#ffffffd9` |
| Surface strong | `#ffffff` |
| Text primary | `#1d1d1f` |
| Text muted | `#6e6e73` |
| Outline | `#0000001f` |
| Shadow | `#00000029` |

## Colour roles (Iris dark)

| Role | Value |
| --- | --- |
| Accent | `#28694c` |
| Accent strong | `#5db78e` |
| On accent | `#ffffff` |
| Canvas | `#181e24` |
| Panel / titlebar | `#262e36` |
| Surface | `#323c44db` |
| Surface strong | `#323c44` |
| Text primary | `#f5f7f6` |
| Text muted | `#9aa5a0` |
| Outline | `rgba(255, 255, 255, 0.14)` |
| Shadow | `rgba(0, 0, 0, 0.7)` |

Feedback roles are semantic and readable on both schemes: success
`#1e6b46`, warning `#7a4b00`, danger `#a3231c`, info `#1f5c91`, each with a
matching surface role. The runtime accent-ink role is contrast-checked against
the panel and is the focus/ink authority for accent controls.

## Typography

- Body/UI: Inter with the platform fallback stack.
- Display/launcher greeting: Space Grotesk Variable.
- 12px floor for functional text, labels and metadata.
- Window title: 15px / 540.
- Control label: 14px / 600 (where used); compact controls stay at 12px.
- Body: 13px / 400; secondary copy uses the muted role.
- Compact file/store copy: 12.5px / 520.
- Page title: 30px / 680; component headings may use 23–26px.
- Hero/display headlines may exceed the UI scale (launcher/empty states); they
  are decorative and follow the display family.
- Weights are optical: 400 regular, 520–600 medium, 650–680 emphasis, 700–750
  strong, 800 display/eyebrow. New one-off weights need a component reason.

## Shape and geometry

| Role | Value |
| --- | --- |
| Window | `23px` |
| Dock | `28px` |
| App icon | `18px` |
| Group | `15px` |
| Notice/toast | `18px`/`14px` |
| Menu | `12px` |
| Capsule controls | `999px` |
| Window content radius | `12px` |

Window radius is user-tunable `0–32px`, dock `0–40px`, icon `0–30px`. Iris uses
the approved values above; Ground-derived themes are not required to be square.

## Material and depth

- Window: translucent strong surface at ~82%, `blur(45px) saturate(1.65)`.
- Sidebar: ~55% strong surface, no second competing glass layer.
- Dock/top bar: restrained glass with a hairline and soft inset highlight.
- Menus/popovers: the window material with a lighter blur, 12px radius.
- Content: flat tonal surfaces or group rows; glass is chrome, not the default
  content material.
- Solid mode and reduced transparency replace glass with an opaque strong
  surface and remove blur/rim depth.
- One hairline per surface; do not stack border, rim and shadow to fake depth.

## Motion

- Feedback: 120–160ms.
- Surface/window: 180–240ms.
- Spring tokens: bouncy, soft and snap variants in `kinetics.css`; spring
  motion is for launcher/dock/window gestures, not for precision controls.
- Reduced motion and animations-off remove decorative motion while preserving
  state, progress and error communication.

## Component presentation

- **Window:** 23px radius, glass titlebar, native controls, 46–76px titlebar
  depending on chrome, content inset 12px at the bottom corners.
- **Dock:** 28px capsule, 17px dock items at default type scale, 58px targets,
  icon-led with a quiet active indicator.
- **Menubar/top bar:** capsule islands, 12.5px chrome text, hairline borders.
- **Menus:** 12px radius, 30px rows, hover tint, window material, portal-safe.
- **Settings:** side rail + scrolling content; 12px section labels, 13px
  navigation, 15px row labels, grouped rows rather than card grids.
- **Files:** locations rail, breadcrumb, toolbar, grid/list switch, 12.5px tile
  names, 13px rows, muted secondary copy.
- **Store:** 12.5–13.5px compact copy, 18–22px cover/product geometry, signed
  install surfaces, no second navigation language.
- **Widgets:** glass over the wallpaper in Iris; adaptive ink and a stable halo.
- **Dialogs:** native top layer, focus restoration, explicit cancel/confirm,
  destructive action not auto-focused.
- **Mobile:** shared OS tokens and 44px targets; mobile composition may differ
  but not the interaction semantics.

## Search and file-list refinement

The FLEX Theme search and table screenshots inform spacing and state precision,
not a replacement theme. Iris retains its own neutral palette, green accent,
Inter typography and native window composition.

- Search keeps its anchored panel and existing target preview. Results have
  category headings, neutral icon wells, title/secondary text and a fine accent
  selection contour. A footer exposes the existing arrow/Enter/Escape controls.
- All, Favorites and Recent are explicit search views. Favorite management is a
  real button beside the selected target's preview, never an interactive child
  of a listbox option. Phone controls retain 44px targets.
- Favorites and the 40 most recent unique targets store ids only, under the
  server-confirmed account id in this browser. No queries, titles, paths or
  credentials are cached. Arbitrary typed destinations and the design
  playground are not stored. Recent history can be cleared independently.
- Saved ids resolve against the current available and enabled entries; a saved
  shortcut never grants access. No previous account's shortcuts are shown while
  the current account is unresolved. Browser storage failure leaves in-memory
  shortcuts usable.
- The search surface stays near opaque for legibility over wallpaper. Solid
  mode and reduced transparency remove blur. Ground uses its radius baseline;
  themes can override `--command-palette-radius`, `--command-palette-item-radius`,
  `--command-palette-icon-radius` and `--command-palette-close-radius`.
- Iris file lists use sentence-case headers and a rounded full selection
  contour rather than a left stripe. Keyboard focus remains a separate state.

Implementation: `shell/CommandPalette.tsx`, `shell/command-palette.css`,
`shell/search-memory.ts` and `apps/files/files.css` in the shell package.

## Native groups and action feedback

- `GroupContainer` / `GroupRow` and Iris's legacy `.settings-group` / `.setting`
  share the group recipes. Labels use the 13px role at the active text scale,
  explanations use the 12px role with 1.5 line height. Inset dividers leave the
  outer rounded boundary quiet. Read-only rows do not acquire hover actions.
- `GroupRow.controlId` links the visible title to a native control. The row
  exposes its title and explanation as a named group. Text fields and selects
  share `--group-control-width`; narrow containers wrap controls below their
  copy, while switches remain inline. `--group-divider-inset`,
  `--group-title-size` and `--group-description-size` are theme recipe hooks.
- Iris controls inside a content group retain capsule geometry with lighter
  recessed depth. Floating groups and Ground-derived material are not replaced.
- A pending `Button` retains its accessible name and reserves the normal label
  and icon space; the spinner overlays that space rather than resizing it.
- Files reports the named operation in its status bar: pending first, completion
  only after the server accepts the write. Errors remain contextual alerts, not
  success toasts. A synchronous mutation lock blocks duplicate writes. Failed
  moves retain the move clipboard for retry. Refresh failures retain the listing
  and expose the failure instead of silently clearing or ignoring it.
- File views and menus use short, interruptible state transitions. Precision
  menu targets do not slide on hover. Reduced motion and animations-off retain
  text, selection and operation state without relying on movement.

Stories: `Components/Group/FieldGroups` and `NarrowFieldGroups`. Regression tests
cover native labels, pending button naming, mutation feedback, duplicate writes,
read-only host denial and refresh failure. These are the first shared native
  patterns, not a claim that every OS action has been audited.

## Scoped resets, native detail tables and window identity

- `GroupFooter` owns the scope note and secondary reset action directly below
  its rows. Text-size, surface, glass and performance resets remove only their
  displayed overrides, not the selected theme, wallpaper, window arrangement or
  permissions. Theme-option resets clear declared parameters only. Saving and
  failures reflect the workspace write, not an unrelated preference request.
- Window behavior separates top-bar/dock visibility from reserved window space.
  Each account-scoped reset preserves the other group and the current arrangement.
- Files remains a Finder/Explorer-style detail view: no administrative selection
  column or per-row open/edit action strip. Native click, modifier selection,
  double-click, inline rename, keyboard and overflow-menu actions remain. The
  tonal header surface frames the complete table; a flat inset body rounds its
  first row's top corners and last row's bottom corners. Missing personal-file
  timestamps are never invented. Narrow views reprioritize existing columns.
- Iris grouped navigation and segmented controls use the same physical down-press
  and inset shadow as Button. The shared segmented thumb owns its paint. Solid
  mode retains this feedback; reduced motion removes scaling, not state.
- A window's custom header is resolved from that window's app identity, never
  the globally active route. Focus changes may dim chrome, not swap its structure.

Regression coverage: `appearance-reset.test.ts`,
`FullscreenChromeSettings.test.tsx`, `window-topbar.test.tsx` and the Files tests.

## Review rule

### Iris control material choice

The original inherited control recipe is the default again: transparent fills,
recess gradients and the established light/dark inset shadows. `iris.controls`
defaults to `glass`; `soft` explicitly enables the newer opaque, quiet group
overrides. No replacement glass recipe is introduced. The selector is available
under Appearance → Iris presets → Controls and persists in appearance tokens.
Look presets preserve this independent choice. Solid app inputs, opaque shell
materials and reduced-transparency policies retain their existing priority.

### Editor and pressure follow-up

- The editor uses the native window header, shared segmented modes and grouped
  SVG format buttons. Its document remains the dominant surface; metadata is at
  least 12px. Reloading a dirty document requires confirmation; cancel keeps the
  draft. Host files disable formatting as well as editing and saving.
- Shared press feedback adds a 1px downward translation to the existing scale
  and inset shadow. Reduced motion and disabled animations suppress both spatial
  changes. Files navigation uses the same recipe without a second private shift.
- Files locations separate Personal from advanced-only Device roots, with the
  read-only constraint visible beside the latter heading.
- Detector exception: the existing Markdown blockquote rule is document syntax,
  not a decorative card accent; its conventional quotation marker is retained.

Any change to these values needs a rendered before/after, a reason, the affected
components/themes and a compatibility note. Iris is allowed to be distinctive;
the goal is not to make it generic.
