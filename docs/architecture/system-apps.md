# System apps and services

System apps and system services are a separate, opt-in class of signed packages.
They are installed once per device through the official Store, are not ordinary
per-user apps, and may use the native runtime instead of a container or web
runtime.

## Signed system declaration

A package opts in with a field inside the signed `app` object:

```json
{
  "appId": "com.rumahl.streaming",
  "publisherId": "com.rumahl",
  "runtime": {
    "kind": "native",
    "entrypoints": [
      { "id": "engine", "kind": "native-artifact", "path": "runtime/engine" }
    ]
  },
  "lifecycle": "always-on",
  "system": "service",
  "providedCapabilities": ["com.rumahl.streaming.v1"]
}
```

- `system` is `"app"` or `"service"`. A system app may open a normal window; a
  system service is background-only, must be `always-on`, and is hidden from the
  desktop, launcher and dock app grid.
- Only publishers under `com.rumahl` may declare a system kind.
- The reserved system capability `com.rumahl.streaming.v1` cannot be provided by
  an ordinary app. Reserved capabilities are listed in
  `core/src/apps/system.rs`.
- Ordinary packages remain web or container apps. A native runtime is rejected
  unless the package declares a system kind and carries a `native-artifact`
  entrypoint.

## Separate trust chain

System packages are verified against `system-trust.json`, never against the
normal app trust store. A normal app key cannot sign a system package even if it
is trusted for ordinary apps. Without a configured system trust store every
system package fails closed. The platform service reads it from
`RUMAHL_SYSTEM_TRUST_STORE`.

Native artifacts are published under the owner-only native root
(`RUMAHL_NATIVE_APP_ROOT`) with mode `0500`, after re-hashing the verified
payload. Symlinks and swapped files fail the publication.

## Store provenance

The authoring source is the separate `rumahl/system-apps` repository, not
`rumahl/apps`. The official store at `store.rumahl.com` aggregates its entries
into the official index; clients do not install from the repository directly.

- Store entries carry the same `system` value. Only the canonical official store
  host may show them. A copied or community index drops every system entry before
  rendering, so a third-party copy cannot advertise them at all.
- The one development exception is the local HTTPS example store at
  `https://127.0.0.1:<port>/site/store.json` while the shell runs a Vite dev
  build. Production builds never enable it.
- System entries require an explicit confirmation and install through the
  `system-store` origin. The gateway accepts that origin only for a signed system
  package, only while the signed manifest declares `system`, and only for an
  administrator or owner session. A normal package cannot use that origin.
- The system package still has to verify against `system-trust.json`; the origin
  flag alone installs nothing.
- If the catalog marks a system package as unsigned, both stores show a blocking
  warning before the install handoff: the package could not be proven to come
  from rumahl, and an unverified system app has full access to the device. The
  user must explicitly choose "Install anyway"; the gateway still enforces the
  system trust store.
- One installation is recorded in the device-level platform snapshot and is
  therefore global for all accounts on the device. It is not installed per user
  or per dependent app.

## Lifecycle and limits

- A system service must use `always-on`; a system app may be `on-demand`.
- The last installed provider of a required system capability cannot be removed
  while a dependent app remains installed.
- The app runtime records prepared/active state for native system packages. The
  actual process lifecycle and sandbox belong to the OS service supervisor, not
  to an app iframe or the normal container runtime.
- Updates for native packages are not yet enabled. Container and web updates keep
  their existing staged and rollback paths.

## Open work

1. A native process supervisor with fixed environment, user, capabilities and
   restart policy. It must not run a system binary in the shell or as the
   interactive user.
2. Native update and rollback under the versioned artifact root.
3. A server-side proof that a system package was fetched from the official
   system index, rather than relying on the authenticated administrator plus the
   separate trust chain.
4. Store UI for managing installed system services outside the normal app grid.
