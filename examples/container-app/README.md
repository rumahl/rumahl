# Container app example

A complete, minimal external app: a BusyBox HTTP server in a Docker image,
published as a signed rumahl package with one HTTP endpoint.

## What it shows

- `Dockerfile` builds the image; `docker save` turns it into the OCI/Docker
  archive the importer accepts.
- `manifest.json` declares exactly one `container-artifact` and one `endpoint`
  (`protocol: http`, container port `8080`, UI path `/`, readiness `/health`).
- `build.sh` signs the package and verifies it offline before installation.

## Build

```bash
export RUMAHL_PACKAGE_CLI=/path/to/rumahl-package
export RUMAHL_PACKAGE_KEYSTORE="$HOME/.config/rumahl/example-key.json"
export RUMAHL_PACKAGE_TRUST_STORE=/etc/rumahl/package-trust-store.json
./build.sh
```

`build.sh` runs `docker build`, `docker save`, `rumahl-package sign` and
`rumahl-package verify`. The image is pulled from the registry **only during the
build**; installing the package never pulls anything.

## Install

The shell imports a signed package in **Advanced** mode (or through a store
envelope). The Store first calls the signed preview; for container/native
packages it shows the verified manifest facts and requires the one-time consent
token before import. The OS then:

1. verifies the Ed25519 signature and every payload digest against
   `/etc/rumahl/package-trust-store.json`;
2. loads the image into the local Docker daemon and records its immutable
   `sha256:` reference;
3. allocates the public app-host route through the root host-config broker;
4. creates a labelled per-installation network and a read-only,
   capability-dropped container as a non-root user with `/data`,
   `/run/rumahl/secrets` and (when configured) `/run/rumahl/channel`;
5. reads the container's private address and gives it to nginx; no host port is
   published;
6. waits for `/health` before reporting the app as running.

Launching the app starts the container on demand and opens
`https://<installation>.apps.<host>/`. The first request carries a 90-second
launch token; the platform exchanges it for an app-scoped `HttpOnly` cookie and
redirects to `/`. Every later request is checked by nginx against that cookie
before it reaches the container.

## Limits and trust

- Image archives are capped at 64 MiB; HTTP import bodies at 32 MiB and store
  package documents at 44 MiB. Larger packages must be installed locally.
- This example uses the embedded archive path. The catalog also supports
  digest-pinned registry services, including multi-service stacks; registry
  credentials are not supported and images carry no separate signature beyond
  their content digest. Always-on apps get Docker's `unless-stopped` restart
  policy; on-demand apps stay stopped after a crash until the next launch.
- The endpoint is cleartext HTTP inside the container network; TLS terminates at
  the app host. Only `protocol: "http"` is accepted today.
- The container gets its own data directory but no manifest settings or generic
  secrets yet.
- No host port is published. The supervisor reports the container's private
  bridge address and nginx proxies to it. Any local process on the device can
  still reach that bridge address without the launch cookie, so real apps must
  keep their own authentication.
- Each installation gets its own Docker network. This example does not declare
  `com.rumahl.os.network`, so its network is `--internal` and has no outbound
  route. Add that permission if the app needs internet/LAN egress:

  ```json
  "permissions": [
    { "id": "com.rumahl.os.network", "scope": "user-selected", "required": true }
  ]
  ```

  The install preview then shows the egress warning.
- Native host-process packages are rejected. Containerize the software instead;
  see `docs/architecture/app-hosting.md`, `docs/architecture/app-store.md`
  and the real-host checklist in `docs/architecture/container-acceptance.md`.
