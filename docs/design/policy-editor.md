# Policy workspace

Mode: Operate. Route: `/settings/admin/policies`.

The policy editor uses the complete Settings content area. The ordinary Settings
navigation is replaced on this route only by a target list: Device, Groups,
Accounts. A compact Back link returns to Settings. Narrow windows use a single
target selector rather than two squeezed navigation columns.

Rules are compact, flat rows with their value and source visible. Opening a row
reveals its description, current value, preview, system default and editor. Only
one rule is open at once. The rule list scrolls independently; target navigation,
search and the pending-change actions stay usable without covering the inputs.
The existing Iris control materials and press behavior remain the control system.

## Draft and save behavior

- Editing, blurring and filtering never write. Apply validates all drafts,
  including hidden search results, before making any writes. Discard is local.
- Explicit `false`, inheritance (`null`) and an explicitly empty publisher list
  (`[]`) are different states. Zero is valid when the catalog permits it. Unit
  conversions preserve exact integer bytes/seconds; input is never rounded.
- The existing API writes individual assignments, **not an atomic batch**.
  Stop on failure, remove only confirmed writes from the draft and retain the
  failed and unattempted changes. Explain partial success; retry only the rest.
- Refresh catalog, membership and account data after saving. A refresh failure
  must not be presented as a failed write or a verified up-to-date view.
- Switching targets and the workspace Back link ask before discarding changes.
  Browser unload is guarded while edits or writes are pending. This does not add
  a global guard for every OS window-close or shell-navigation action.

## Resolution is display-only

`admin/policy-editor.ts` mirrors `core::resolve_policy`: user assignment, then
matching groups in Rust name order, then device, then catalog default. Group
views are baselines, not a promise that every member has that effective value;
the inheritance explanation explicitly describes higher-priority overrides.

Password rules and the two device-wide app rules use device/default only,
matching `LocalPolicyEngine`; they cannot be edited for a group or user here.
No client-side result grants access. The existing authenticated administration
API and enforcement points remain authoritative; backend permissions and policy
semantics are unchanged.

Tests: `admin/policy-editor.test.ts`, `pages/AdminPolicies.test.tsx`. Browser QA
covers light/dark desktop and phone, source resolution, explicit denial, staged
editing, validation, discard, target/back guards and partial-save retries using
isolated API fixtures in an authenticated shell (no real account rules changed).
