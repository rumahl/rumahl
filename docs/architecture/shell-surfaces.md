# Shell surfaces and app window types

A shell surface is a layer the shell renders outside an app window: a desktop
companion, an ambient HUD, a launcher badge, or a custom window type. The Pets
app is the reference implementation.

## First-party surfaces

Trusted first-party apps register surfaces in
`frontend/packages/shell/src/apps/shell-surfaces.ts`:

```ts
export const shellSurfaces: readonly ShellSurface[] = [
  { id: "pets.companion", appId: "pets", Component: PetOverlay }
];
```

`ShellLayout` renders every registered surface inside `.workspace-surfaces`,
above the desktop/launcher and below the window layer. The surface owns its
placement, pointer targets and persistence. No `ShellLayout` change is needed
for another first-party app to add one.

This is deliberately a **build-time trusted registry**. A first-party surface is
React code in the shell realm and has the same privileges as the shell.

## Installed apps

Installed apps run on an isolated origin in an iframe with a bridge. They cannot
register React or arbitrary window types in the shell realm: that would erase
the sandbox boundary and let app code read shell state, cookies and every
window.

Their equivalent is a **signed, declarative surface contribution** carried by
the app manifest, not code. The shell owns layout, chrome, z-order and
lifecycle. Two tiers are possible:

### Tier A — shell-rendered surface (safe, no app JS)

The signed package manifest declares enums and bounded strings only:

```json
{
  "surfaces": [
    {
      "id": "com.example.clock.desktop",
      "slot": "both",
      "kind": "companion",
      "size": "medium",
      "placement": "bottom-right",
      "tone": "accent",
      "icon": "pulse"
    }
  ]
}
```

The app title comes from the installed catalog; the shell renders the card with
its own components and an allowlisted icon/tone set. Clicking it opens the
installed app's normal isolated window. Safe mode, disabled apps and uninstalled
apps hide their surfaces. Stored data cannot inject markup, CSS or behaviour.

### Tier B — isolated surface frame (app-authored pixels)

If the app needs to draw its own surface, the contribution names a **web
entrypoint**, not a URL or path:

```json
{
  "id": "com.example.weather.overlay",
  "slot": "desktop",
  "kind": "panel",
  "size": "medium",
  "placement": "top-right",
  "tone": "cool",
  "icon": "pulse",
  "entrypoint": "overlay"
}
```

The shell renders it in a `sandbox="allow-scripts"` iframe, resolved by the
server to a per-surface lease on the app's isolated origin. It reuses the
widget-frame URL rules (HTTPS, isolated host, no credentials/query/fragment)
and gets no bridge unless a dedicated, consented capability is granted. Window
actions, if any, must be scoped to the surface, never the app's main window.

## Implemented layers for Tier B

1. `ui-contracts`: a `surface` contribution kind + slots + strict parsing.
2. `core`: a `Surface` contribution in `AppManifest` with entrypoint and
   placement enums; validate the entrypoint and limit the count.
3. `app-packages`: accept the declaration in the signed package manifest and
   include it in the signature.
4. `persistence-sqlite`: round-trip the declaration.
5. `platform-service`: project authorized surfaces into the shell snapshot and
   include them in the snapshot revision.
6. `platform-web`: resolve `entrypoint` to a per-surface lease/frame URL and
   extend CSP frame origins.
7. `platform-service`: resolve the declaration's entrypoint only from the
   authorized app snapshot and only inside the app's published web root.
8. `frontend`: a shell-owned surface host with an isolated frame; no bridge by
   default; hide in safe mode, login, recovery and when the app is disabled;
   fall back to the Tier A card when the frame cannot be resolved.

## Status

- **Shipped:** first-party shell surfaces via `shellSurfaces` (Pets companion).
- **Shipped (Tier A):** installed apps declare declarative `surfaces` in the
  signed package manifest. Core, package signing, SQLite wire round-trip, the
  shell snapshot contribution and the shell-rendered `InstalledSurfaces` host
  all handle them.
- **Shipped (Tier B):** a surface may add an `entrypoint`. The shell snapshot
  carries it, `POST /api/v1/shell/surfaces/{id}/frame` resolves it to a
  per-surface lease on the app origin, and the shell renders it in a
  `sandbox="allow-scripts"` iframe. Surface frames have no bridge, no
  same-origin access and no shell cookies. Safe mode, disabled apps, mobile and
  unresolvable frames fall back to the Tier A card or disappear.

## Security invariants

- Declaration is not consent. A surface that needs capabilities requires a
  server-side grant; installation alone is not enough.
- Never execute app-supplied React, modules or CSS in the shell realm.
- Surface frames stay on the app origin, `sandbox="allow-scripts"`, without
  shell cookies or shell APIs.
- The shell owns placement, z-order and lifecycle; apps cannot move or cover
  windows.
- Safe mode, recovery, login and disabled apps never render surfaces.
