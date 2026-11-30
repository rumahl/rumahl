# `@rumahl/bridge-client`

Framework-agnostic client for the `rumahl.bridge.v1` protocol. An installed app
uses it to talk to the rumahl OS shell from its sandboxed iframe.

```sh
npm install @rumahl/bridge-client
```

```ts
import { connectRumahlBridge } from "@rumahl/bridge-client";

const rumahl = connectRumahlBridge();
await rumahl.ready();
await rumahl.notify({ message: "Synced", variant: "success" });
rumahl.window.minimize();
```

The client is safe outside rumahl OS: `available` is `false` and calls reject
instead of hanging. Methods are refused unless the signed app manifest
declares the matching capability; the shell enforces that independently.

It depends on `@rumahl/contracts` for the shared message types and runtime
parsers.

## Build

```sh
pnpm --filter @rumahl/bridge-client build
```

Requires Node.js 20 or newer.
