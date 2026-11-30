# `@rumahl/contracts`

Checked-in TypeScript projections of the authoritative rumahl OS UI contracts.
The package is dependency-free ESM with generated declarations.

```sh
npm install @rumahl/contracts
```

```ts
import { parseShellEvent } from "@rumahl/contracts/events";
import { parseWidgetFrame } from "@rumahl/contracts/widget";
```

Exports:

- `@rumahl/contracts` — snapshot and contribution types (`v1`);
- `@rumahl/contracts/parse` — bounded snapshot parsers;
- `@rumahl/contracts/events` — shell event parser;
- `@rumahl/contracts/widget` — frame descriptor validation;
- `@rumahl/contracts/bridge` — the `rumahl.bridge.v1` message contract.

`src/v1.ts` is verified byte-for-byte by the `rumahl-ui-contracts` Rust test
suite. It must not gain shell implementation details or authorization logic.

`src/events.ts` is the bounded browser-side parser for the `ShellEvent` enum in
`ui-contracts/src/event.rs`. Events contain only a revision hint or session
revocation signal; the browser re-fetches the authoritative user-scoped
snapshot over the authenticated API.

`src/widget.ts` validates a per-contribution frame descriptor returned by the
trusted gateway. The gateway resolves the installed app to a distinct HTTPS
origin, authorizes that contribution for the current user and includes the
exact origin in SSR's CSP allowlist. A descriptor is never an authorization
token; widgets receive no shell cookie or privileged broker channel.

## Build

The published package is generated from TypeScript sources:

```sh
pnpm --filter @rumahl/contracts build
```

Requires Node.js 20 or newer.
