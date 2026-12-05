# Pet zoo and open pet interfaces

The Pets app is a first-party shell surface, not an iframe. The shell owns the
companion, its rendering and its storage. Other programs can extend it through
two deliberately separate paths.

## Zoo model

Each account has a device-local zoo:

```ts
interface PetZoo {
  version: 2;
  activeId: string;
  pets: readonly { id: string; config: PetConfig }[];
}
```

- Up to eight pets; the active one is shown on the desktop/launcher.
- Each pet keeps its own appearance, placement, 2D/3D style, temperament and
  quiet setting.
- Every pet also has persistent needs (energy, hunger, bond) and a lasting mood
  in `rumahl.pets.life.v1:<owner>:<petId>`. Needs advance with real time and
  survive reloads; the short reaction after an interaction is only the visible
  response, not the pet's whole state.
- Positions are stored per pet (`rumahl.pets.position.v1:<owner>:<petId>`), with
  a fallback to the pre-zoo shared position.
- Existing single pets in `rumahl.pets.v1:<owner>` migrate to a zoo on first
  read. Nothing from storage is executed; every field is parsed against an
  allowlist.

## Appearance and 3D

A pet can render as the flat SVG companion or as a layered CSS-3D scene. The 3D
mode tilts toward the pointer and keeps the same palette, body and eyes; it does
not add WebGL or app-controlled rendering. Finishes are `solid`, `glass` and
`plush`; plush adds a stitched seam, woven texture, paws, a fabric tag and
button-eye options. Hairy plush pets can use tufts, fringes, curls, a mane,
long hair or a fluffy fur silhouette in the accent colour. Breathing, blinking, gaze and micro-behaviours
are shell animations, so every finish stays alive without storing animation
code.

Each pet also has a local daily routine (`sleepStart`/`sleepEnd` minutes). During
that window it goes to sleep by itself, restores energy and shows the sleeping
mood; interactions still wake it briefly.

## Shell-realm extensions

Trusted shell modules can register extra pet menu actions:

```ts
import { registerPetAction } from "./pet-extensions";

const unregister = registerPetAction({
  id: "com.example.radio.dance",
  label: "Radio dance",
  icon: "music",
  appId: "com.example.radio",
  invoke: () => playRadioDance()
});
```

The registry bounds ids, labels, icons and the action count. Throwing handlers
never break the pet menu. This API is intentionally not reachable from an
installed app's sandboxed iframe.

## Installed apps (bridge)

Installed apps declare the pet capability in their signed package manifest:

```json
{
  "permissions": [
    {
      "id": "com.rumahl.pets.interact",
      "required": false,
      "reason": "React to the desktop companion"
    }
  ]
}
```

With that capability the app can use these bridge methods:

| Method | Params | Result |
| --- | --- | --- |
| `pets.state` | none | `{ active: { id, name, quiet, render, temperament, mood, vitality, hunger, bond, sleeping } \| null }` |
| `pets.interact` | `{ action }` | `{ action }` |
| `pets.action.register` | `{ id, label, icon? }` | `{ registered: true, id }` |
| `pets.action.unregister` | `{ id }` | `{ unregistered: true, id }` |

`pets.interact` accepts the built-in ids (`pet`, `play`, `feed`, `nap`, `dance`,
`talk`, `bath`, `boop`, `spin`, `stretch`, `sing`, `peek`, `meditate`). Unknown
ids fail closed.

`pets.action.register` adds a metadata-only menu entry. When the user clicks it
the shell sends a `pets.action.triggered` bridge event with `{ id }` back to the
app; the app remains the owner of the actual behaviour. Registrations disappear
when the app window closes, reloads or loses its bridge. The shell never accepts
markup, CSS, SVG or callbacks from the app for this menu.

Apps with the pet capability also receive a `pets.interaction` event whenever
the companion reacts:

```ts
{ action: string, petId: string, source?: string }
```

That lets an app add its own reactions (sound, logging, a game response) without
gaining access to the pet's appearance or the shell realm. The `mood`, `vitality`,
`hunger`, `bond` and `sleeping` fields in `pets.state` come from the same
persistent life model, so an app can show a health bar or react to a hungry pet.

## Security invariants

- The bridge re-checks the declared capability for every call.
- Ids, labels, icons, action counts and event payloads are bounded and validated.
- Registered actions are dropped with their app window; a restart or a broken
  session never grants extra menu entries.
- Only the shell can style or place the pet. Apps never supply executable code
  for the shell surface.
- Quiet mode and reduced-motion preferences remain under the user's control.
