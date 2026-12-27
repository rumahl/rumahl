# Practical UI Checklist — rumahl OS

Derived from Adham Dannaway’s *Practical UI* (2nd edition) and the rumahl OS audit of 2026-11-16. Use it as an acceptance checklist for shell, app and Store UI changes. Paraphrased for this product; the book remains the reference.

The binding OS contracts are in `docs/design/design-system-contracts.md`; this checklist is the review companion.

## How to use

- Review one surface at a time: desktop, launcher, Files, Settings, Store, login, mobile.
- Check both themes and at least two wallpapers; glass changes the effective background.
- Use `1440×900` for desktop and `390×664` for phone.
- Tab through the surface and use pointer/touch; do not rely only on the screenshot.
- Mark an item only when it was verified in the rendered UI.
- For contrast over glass or photos, measure the rendered pixels, not only the token pair.

## 1. Fundamentals

- [ ] Every element has a logical reason; remove decorative duplicates and repeated information.
- [ ] The primary task is obvious within five seconds and has one clear path.
- [ ] Interaction cost is low: no unnecessary dialog, confirmation or navigation step.
- [ ] Decisions show at most four clear options at once; group the rest.
- [ ] Related settings, actions and data are grouped together.
- [ ] The interface uses established OS patterns: windows, menus, dialogs, bottom navigation.
- [ ] New UI reuses an existing token/component instead of inventing a local style.
- [ ] Hover, focus, active, selected, disabled, loading, empty and error states are defined.
- [ ] The most frequent tasks get the strongest position and the least friction.
- [ ] Missing permissions and errors fail visibly, not silently.

## 2. Less is more

- [ ] No repeated title, label or status that the user can already see.
- [ ] No unnecessary border, shadow, gradient or glass layer beyond the documented material system.
- [ ] Advanced options are behind progressive disclosure, not mixed into the default view.
- [ ] Important content is visible, not hidden by truncation, overflow or a collapsed menu.
- [ ] The smallest screen is designed first, not squeezed afterwards.
- [ ] Long lists are chunked; choices are reduced, grouped or recommended.
- [ ] Empty states explain what is missing and what to do next.
- [ ] Decorative copy and marketing language are removed from operational screens.

## 3. Colour and contrast

- [ ] Normal text is at least **4.5:1** against its effective background.
- [ ] Large text (18.66px bold or 24px regular) is at least **3:1**.
- [ ] Meaningful icons, borders and focus indicators are at least **3:1**.
- [ ] Glass, wallpaper and photo surfaces are tested with rendered contrast, not estimated from tokens.
- [ ] Text on photos or glass has a scrim, adaptive ink or another reliable legibility layer.
- [ ] Colour is never the only carrier of meaning; status, selection and errors also have text or an icon.
- [ ] Success, warning, danger and info use the semantic `color.*` / `color.*.surface` tokens, not local hex values.
- [ ] Each semantic pair passes WCAG AA in light and dark themes.
- [ ] One brand hue drives interactive elements; no second decorative accent hue.
- [ ] Light and dark palettes both preserve hierarchy and semantic roles.
- [ ] Focus uses the same accent system as the rest of the product; no legacy or browser-default colour leaks in.
- [ ] Dark-mode icons remain visible on their actual tinted tiles.
- [ ] Transparent layers preserve sufficient foreground prominence on different backgrounds.

## 4. Layout and spacing

- [ ] Spacing follows the documented scale — `4 / 8 / 12 / 16 / 24 / 28px`.
- [ ] Related elements are closer than unrelated elements.
- [ ] Group rows and cards use one border/edge treatment, not stacked borders and shadows.
- [ ] Page title, section title, row title and metadata form a clear hierarchy.
- [ ] The surface survives the squint test: the primary action and current location remain obvious.
- [ ] Controls align on one axis; avoid mixing centered, left and right alignment without a reason.
- [ ] Main layouts align to the 12-column/grid structure of the shell.
- [ ] No horizontal overflow at `390`, `580`, `760`, `980` or `1440px`.
- [ ] Long strings, German text and 200% text scaling do not clip or break the layout.
- [ ] Primary mobile actions sit in the thumb zone.
- [ ] Floating controls do not cover the last row of content.

## 5. Typography

- [ ] UI text uses the product sans; Space Grotesk stays a display accent for the launcher.
- [ ] Font weights use the documented roles (`400` regular, `500` display, `600` medium, `650` semibold, `750` strong); no new intermediate values and no accidental weight soup.
- [ ] Sizes follow the type scale; no one-off sizes for convenience.
- [ ] Every visible text role starts at **12px**; functional text is **12–14px** and body copy is at least **13px**, preferring **14–16px**. Nothing is below the **12px** floor.
- [ ] Long body text has at least `1.5` line height and stays within `68ch` by default.
- [ ] Large headings use tighter line height than body copy.
- [ ] Long text stays around **40–80 characters** per line.
- [ ] Body copy is left-aligned.
- [ ] Letter spacing is reduced for large display text and kept readable for small labels.
- [ ] Similar items have similar label lengths; long labels truncate or wrap predictably and expose the full name.
- [ ] Duplicate app titles are disambiguated by source or installation.
- [ ] Text on glass or photos remains legible at the smallest supported size.

## 6. Copywriting

- [ ] Copy is concise: no filler, no repeated explanation, no marketing voice in the OS.
- [ ] Sentence case is the default; uppercase is reserved for short eyebrows.
- [ ] Plain language replaces jargon, acronyms and internal platform terms where possible.
- [ ] Important information is front-loaded.
- [ ] Long content is split by descriptive headings and short paragraphs.
- [ ] Vocabulary is consistent: app, window, workspace, source, account, permission.
- [ ] Links describe their destination; buttons use verb + object.
- [ ] Error messages say what happened, why, and what to do next.
- [ ] Error messages appear next to the affected field and preserve the user’s input.
- [ ] Empty states name the missing thing and the next action.
- [ ] Status text is actionable: “Needs attention” becomes a concrete cause.

## 7. Buttons and actions

- [ ] Each view has one primary action; secondary and tertiary actions are visually quieter.
- [ ] Button labels are specific enough to stand alone out of context.
- [ ] Icon-only buttons have an accessible name and a visible tooltip on desktop.
- [ ] Primary, secondary and tertiary actions are distinguishable by more than colour.
- [ ] Touch targets are at least **44×44** (target **48×48** where the layout allows), with **8px** separation.
- [ ] Disabled buttons are avoided; validate on submit or explain why the action is unavailable.
- [ ] Destructive actions have friction: danger styling, confirmation and a clear outcome.
- [ ] Destructive dialogs identify the object and offer a cancel path.
- [ ] Press feedback uses scale/inset without shifting layout.
- [ ] Focus is visible and uses the product accent on every interactive control.

## 8. Forms

- [ ] Forms use a single column and a consistent downward flow.
- [ ] Every field has a persistent visible label; placeholder is not the only label.
- [ ] Labels sit close to their field; hints appear before the field where possible.
- [ ] Required and optional fields are marked explicitly.
- [ ] Field width matches the expected input.
- [ ] Input types, `autocomplete` and sensible defaults reduce typing.
- [ ] Long dropdowns are replaced by radio buttons, autocomplete or steppers where appropriate.
- [ ] Validation is inline, in plain language, and focuses the first invalid field.
- [ ] Errors do not clear the form.
- [ ] Mobile inputs and submit actions meet the 44px target.
- [ ] Long forms are split into steps or grouped under headings.
- [ ] Login and account forms keep a calm, focused single-task layout.

## 9. rumahl OS specifics

- [ ] The theme declares `base: "iris"` or `base: "ground"`; Ground is a foundation, not a theme card or store identity.
- [ ] Iris remains the default theme; no separate Aura identity or second default look exists.
- [ ] A derived theme may change appearance but keeps the shell invariants: windows, navigation, focus, targets, permissions, recovery, light/dark, reduced motion/transparency and performance fallbacks.
- [ ] An intentional theme deviation (for example glass content cards, custom weight roles or component breakpoints) is documented and still passes contrast, focus, target and performance checks.
- [ ] Desktop widgets resolve readable ink against the composited glass on dark and light wallpapers.
- [ ] Desktop app labels are fully distinguishable; no unexplained truncation or duplicate titles.
- [ ] Window titlebar, drag, resize and controls behave like one native system.
- [ ] The dock and top bar use the current accent for focus and selection.
- [ ] The Settings rail resizer is visible and keyboard-operable on desktop.
- [ ] The Settings resizer is hidden and removed from the tab order in the single-pane mobile layout.
- [ ] Files row menus and tile menus have a 44px effective touch target on mobile.
- [ ] The mobile bottom navigation keeps 44px+ targets and safe-area spacing.
- [ ] The mobile SVG glass switch has a 44px effective row/target.
- [ ] Glass surfaces respect reduced-motion, reduced-transparency and performance modes.
- [ ] The Store speaks in household language, not protocol language.
- [ ] The audit log, permissions and destructive admin actions keep explicit confirmation and recovery paths.

## 10. Verification gate

- [ ] `pnpm --dir frontend design-system:audit` is green (requires the dev server and `.rumahl-dev/credentials.json`); visible text below `12px` fails.
- [ ] axe-core reports **0 critical/serious** issues on the surface.
- [ ] Keyboard tab order is logical; no invisible stops, traps or orphaned focus.
- [ ] Rendered contrast was checked for text, icons and focus indicators.
- [ ] Touch targets were measured from bounding boxes at 390px.
- [ ] 200% zoom and long German copy do not clip or overflow.
- [ ] Screenshots reviewed at `390`, `580`, `760`, `980` and `1440px`.
- [ ] Light and dark themes reviewed.
- [ ] Empty, loading, error and destructive states reviewed.
- [ ] No console errors or broken asset requests in the checked flow.
- [ ] The change is documented in `DESIGN.md` when it changes a system rule.

## Current audit backlog

These items were found in the 2026-11-16 audit and were fixed in the remediation pass:

- [x] **P1** Desktop widget text contrast on the default wallpaper.
- [x] **P1** Mobile Settings resizer: hide in single-pane, remove tab stop, fix `aria-valuenow`.
- [x] **P1** Replace invalid `aria-pressed` on desktop app links.
- [x] **P2** Raise dark-mode Settings icon contrast.
- [x] **P2** Remove 9–10px functional text.
- [x] **P2** Enlarge mobile Files row/tile action targets.
- [x] **P2** Enlarge the mobile SVG switch’s effective target.
- [x] **P2** Replace the legacy lavender focus ring with the green focus token.
- [x] **P2** Add a persistent visible password label and 44px login targets.
- [x] **P2** Disambiguate duplicate/truncated app labels.
- [x] **P2** Make “Needs attention” state actionable.
- [x] **P3** Replace “HTTPS store index” with household language.
- [x] **P3** Raise the mobile Files context eyebrow to 11px.

Verification for this pass: axe-core clean on the tested shell surfaces, Impeccable detector clean except the intentional Inter `overused-font` advisory, 373 shell tests, 16 UI test files, full Rust workspace tests, TypeScript and ESLint.
