# Installed web-app hosting

The shell resolves `/app/:appId/*` dynamically in desktop and launcher modes.
Trusted first-party apps register React routes. Installed apps receive an
isolated iframe; they never execute in the shell's JavaScript realm.

## Catalog and launch authority

`GET /api/v1/shell/apps` requires a live shell session and returns
`catalogVersion: 1` and bounded public entries (`id`, `installationId`, `title`,
`version`, `launchable`). Rust projects only installations authorized for the
current user by `rumahl.apps.launch`. Installation alone confers no access.
Explicit grants use namespace `rumahl.apps`, kind `installation`, and the
installation UUID as resource key. A system-scope grant permits all installations.
Grant issuance remains the trusted platform's responsibility; this slice adds
no browser API for issuing grants.

`POST /api/v1/shell/apps/:id/launch` requires the shell cookie, exact shell Origin
and JSON containing `installationId`, with optional `lease` for renewal. The
response (`launchVersion: 1`) binds app ID, installation ID, `frameUrl`, `lease`
and `renewAfterSeconds: 30`. Missing/unauthorized apps return 404; unavailable
storage/configuration returns 503. User data and leases are private and no-store.

Rust re-reads the live account, session, installation and grants for every
launch/renewal and asset access. An explicit grant for a removed installation
cannot authorize its replacement. The shell refreshes the catalog on snapshot
revisions and every 30 seconds, failing closed on errors. Open frames renew every
30 seconds; failure removes the frame and exposes Retry. Closing/minimizing a
window or leaving launcher content stops renewal. Already executing app code is
removed when the shell learns of revocation; revocation cannot erase content
already delivered to a browser.

## Isolation and asset transport

Each installation uses `<installation-uuid>.<RUMAHL_APP_HOST_SUFFIX>` on the
shell's HTTPS port. The default suffix is `apps.<shell-host>`. Asset paths are
`/launch/<256-bit-random-lease>/<manifest-entry-path>`. This narrow bearer
capability is bound to one session and installation, expires after 90 seconds
without renewal, and exists only in platform memory. Restart invalidates it;
the user can retry. Limits: 32 active leases per session, 1024 overall. A lease
never authorizes shell APIs or arbitrary files.

Static-web iframes use `sandbox="allow-scripts"` without `allow-same-origin`.
A response CSP also applies this sandbox on direct navigation. Both development
and nginx route web app hosts only to the asset handler and strip
cookies/Authorization. Rust never routes an app host into the shell API.
Referrers and access logs omit lease URLs. Apps receive no shell session token
or broad platform bearer credential.

Container app frames have a different contract: they need a real origin for
cookies, forms and the app's own router. The iframe uses
`allow-scripts allow-same-origin allow-forms allow-popups allow-downloads
allow-modals` on the dedicated `<installation>.apps.<host>` origin; shell
cookies remain host-only and the proxy strips shell identity headers. The app
host is never the shell origin.

CSP allows scripts/styles/images/fonts and connections only to the app's own
asset origin (plus inline scripts/styles and image data URLs), blocks child
frames, forms, objects and base URL changes, and limits ancestors to the shell.
Opaque-origin module requests receive `Access-Control-Allow-Origin: null`,
without credentials; a valid lease and fresh authorization are still required.
This is not a general platform API for `Origin: null`.

App deep paths and application query parameters become the entrypoint fragment
(`#/documents/42?view=detail`), with the shell's `mode` parameter removed. Assets
must use relative URLs. Navigation within the iframe does not yet synchronize
browser history back to the shell.

## Publication boundary and supported apps

A `RuntimeKind::Web` app is launchable when its manifest `main` web-asset
entrypoint is published and readable. A `RuntimeKind::Container` app is
launchable when its signed manifest declares a container HTTP endpoint and the
runtime supervisor is configured; both appear in the catalog with `runtime` and
`lifecycle` so the shell can present their different trust model.

Web assets must already be published under:

```text
$RUMAHL_STATE_DIR/app-assets/<installation-uuid>/<manifest-path>
```

Only the entrypoint's directory and descendants are served. This tree must
contain **public assets only**, never package secrets; an entrypoint at its root
makes the entire tree public. The publisher must stage immutable, verified assets
and activate them atomically. Directory/file reads use `openat` and `O_NOFOLLOW`,
reject nonregular files and traversal, allowlist MIME types, and limit individual
files to 2 MiB. Unpublished apps appear as not launchable in the authorized catalog.

Package verification, import and publication are implemented. `rumahl-app-packages`
verifies a signed directory package (detached Ed25519 signature over the exact
manifest bytes, plus SHA-256 per payload file) and `PackageImporter` publishes the
verified web assets under the installation root or stages the container image
reference through the runtime supervisor. The `rumahl-package` CLI generates
signing keys, signs packages and verifies them offline. Non-web installs require
a verified preview and a one-time consent token bound to the signed manifest
digest; see `app-store.md`. `app_host_fixture` is only a disposable integration
helper; it is not packaged into OS images. Container web
proxies are described below. OIDC app login, a generic action/message bridge and
install-time consent previews still need separate contracts; this host does not
silently grant them access.

## Container apps and the app-host proxy

A container package declares one `container-artifact` and may declare one HTTP
endpoint in the signed manifest:

```json
{
  "kind": "container",
  "entrypoints": [
    { "id": "service", "kind": "container-artifact", "path": "runtime/server.oci" },
    { "id": "main", "kind": "endpoint", "endpoint": "web",
      "protocol": "http", "port": 8096, "path": "/", "health": "/health" }
  ]
}
```

`protocol` is currently `http` only: TLS terminates at the app host and the
container network is private. `port` is the port inside the container, never a
host port; it must be at least 1024 because app containers have no
`CAP_NET_BIND_SERVICE`. `path` is the app's UI root; `health` is an optional
readiness path on the same port. Paths are normalized ASCII, must start with
`/`, and may not contain `%`, dot segments or empty segments. The paths
`/launch/*` and `/_rumahl/authorize` are reserved by the app host proxy. An endpoint without a port stays an identity-only declaration
(for example an OIDC callback) and does not make the app launchable. The
validator rejects more than one container artifact or more than one HTTP
endpoint.

Every installation gets its **own** Docker network,
`<network-prefix>-<installation-uuid>`. A container app that declares the
signed `com.rumahl.os.network` permission gets a normal bridge with LAN and
internet egress; `com.rumahl.os.network.internet` or
`com.rumahl.os.network.local` get a bridge whose destinations the host
firewall narrows; an app without a network permission gets an `--internal`
network with no default route.
Either way, containers on different installations are on different bridges and
cannot reach each other's internal ports. The network is labelled as managed by
the supervisor and belongs to exactly one installation; the target refuses to
attach to a look-alike network with the wrong owner or egress mode.

The container is **never published on a host port**. After activation the
supervisor reads the container's private IPv4 address from Docker and returns
`ip:port` over the authenticated control socket. The platform passes that
address to the root host-config broker, which writes the installation's nginx
upstream. nginx proxies to `http://<container-ip>:<container-port>`; the host can
reach container addresses on the Docker bridge directly. The address is
refreshed on every activation, so a container restart with a new address
updates nginx. The platform service still never opens a TCP socket; the
supervisor may open private-range TCP only for readiness probes and already
holds the Docker socket.

Activation waits for the endpoint: a TCP connect when no health path is
declared, or a non-error HTTP status on the health path. The probe sends
`Host: localhost` from the host; an app that rejects that Host should omit
`health` and rely on the TCP connect. A container that never becomes ready is
stopped again instead of being left unreachable.

The host can reach the container's private bridge address, so a local process
can still bypass nginx and reach the app without the launch cookie. The app's
own authentication therefore still matters. The OS auth gate protects the
network path; local isolation would need a socket/sidecar design.

nginx generates one exact `server_name <installation>.apps.<host>` block per
container app (plus its public IP/port block). Requests to `/launch/<token>/…`
go to the platform, which validates the 90-second lease and answers with a 303
to the declared app path plus an app-scoped, `HttpOnly`, `Secure`,
`SameSite=Lax` cookie. Every subsequent request, including absolute paths and
non-GET methods, passes an `auth_request` to the platform before nginx proxies
to the container address. The cookie is the launch token; it stops authorizing
as soon as the lease expires or the platform restarts. The platform service
itself never opens a TCP socket; its systemd unit keeps
`RestrictAddressFamilies=AF_UNIX`.

The proxy forwards the app's own `Cookie` and `Authorization` headers, strips
`X-User-Id`, `X-Session-Id` and `X-Forwarded-User`, and supports WebSocket
upgrades. It does not inject OS secrets or settings: a container receives its
private `/data` directory, the OIDC secret directory and the app channel mount
exactly as before. `proxy_cookie_domain` rewrites response cookie domains to the
current app host, but JavaScript in a container app can still set a cookie for
the shared `apps.<host>` parent domain. Container apps therefore have separate
origins but not complete cookie isolation from sibling apps; use a dedicated
suffix/registrable domain if that matters for a deployment. OS cookies remain
host-only and `__Host-`-scoped.

The network manifest permissions are the egress decision for a container:
without one the network is internal, and the install preview names the declared
reach. Scoped reach is reconciled by the broker into nftables sets; see
`app-network.md`. An internal bridge still lets the app reach host services on the
bridge gateway; it blocks the LAN/internet, not the Docker host itself. The brokered-network consent still applies only to static web
apps. Embedded image archives are imported from the package; registry services
are pulled by digest at install time. Registry images carry no independent
signature beyond the content-addressed digest. Always-on containers get Docker's
`unless-stopped` restart policy; on-demand containers stay stopped after a
crash until the next launch. Uninstall removes the container, its per-app
network and its imported image when no other managed container uses that image,
and removes the generated nginx block. On-demand containers are started by
`POST /api/v1/shell/apps/:id/launch` and are not stopped automatically when a
window closes; always-on containers start at install. A container HTTP endpoint
remains the supported path for software that exposes a network service. Signed
native executables run headless in a bubblewrap sandbox under a default-deny
publisher policy; see [native runtime](native-runtime.md).

## App <-> OS bridge, runtime control and channels

Installed apps are opaque-origin iframes and reach the shell only through
`window.postMessage`. The versioned `rumahl.bridge.v1` protocol (contract in
`@rumahl/contracts/bridge`) binds the channel to the frame's `contentWindow`
(`event.origin` is always `"null"` for a sandboxed app) and exposes capability
gated methods (`os.info`, `os.theme.get`, `os.notification`,
`os.window.{close,minimize,focus}`, `os.capabilities.invoke`). The app's declared
manifest permissions are projected into the catalog and a method is refused
unless its capability is declared; the app side uses `@rumahl/bridge-client`.
The optional pets surface (`pets.state`, `pets.interact`,
`pets.action.register`/`unregister`) requires `com.rumahl.pets.interact` and is
never part of a legacy capability list. `os.apps.list`, `os.storage.usage` and
`os.clipboard.read`/`write` require `com.rumahl.os.apps`,
`com.rumahl.os.storage` and `com.rumahl.os.clipboard`: the app list contains
only launch metadata for apps the user may already launch, storage is the
caller's own usage, and clipboard is plain text with the browser's own prompt.
Files, settings, weather warnings, notifications and brokered network requests
have their own permissions in `app-network.md` and the store permission
catalog.
`os.capabilities.invoke` calls another installed app's capability on the user's
behalf through the authenticated `POST /api/v1/shell/capabilities/invoke` route;
the capability registries are derived from the installed apps and every existing
account is granted each provided capability at install. A capability provided by
a running **web** app has no live channel, so the route authorizes the call and
returns a browser-delivery instruction (provider app id); the shell then delivers
the invocation to that app's iframe (`provider.invoke` request) and returns the
app's result. Delivery waits for the app's bridge handshake first, so it does not
race provider registration. The provider app registers handlers with
`rumahl.provide(capability, handler)`.

The OS also pushes `os.theme.changed` (carrying a semantic palette) whenever the
shell appearance changes, so an app follows the OS theme instead of rendering a
static surface. `@rumahl/bridge-client` ships `rumahl.watchTheme(applyRumahlTheme)`
(and `applyRumahlTheme`), which projects the palette onto an element as
`--rumahl-*` CSS variables plus `color-scheme`/`data-rumahl-theme`.

Standalone services (Nextcloud, Plesk, …) that the OS embeds as streams are
themed the same way without any app-specific code. The stream proxy serves them
same-origin under `/api/v1/shell/streams/{id}/`, so the shell projects the OS
palette into the app's document: it sets `data-rumahl-theme`, `color-scheme` and
the `--rumahl-*` variables, exposes `window.rumahlTheme`, and dispatches a
`rumahl:theme` document event on every change. Streamed apps opt in by reading
any of those; the OS never depends on a particular app honouring them.

Runtime control reaches the supervisor: `RuntimeController` and
`ProviderRuntimeAdapter` route `status`/`start`/`stop` over the
`AppRuntimeProvider` boundary, exposed as
`GET/POST /api/v1/shell/apps/{id}/runtime`. The catalog carries each app's
`lifecycle` (`always-on` | `on-demand`); on-demand container apps are prepared
but not activated at install.

Always-on services receive OS events without an open window over the persistent
`rumahl.channel.v1` channel: the app connects to a loopback endpoint, a
`hello`/token handshake authenticates the installation, and a live
`RuntimeChannel` is registered until it disconnects. Capability invocations are
delivered as `capability` frames carrying an `id`; the provider answers with a
`capabilityResult` frame for that `id`, whose payload the OS returns to the
caller. The bridge and the channel share the same method/event surface.

Connectors let an app ship a bundle for an external service (for example
Nextcloud or Plex): the manifest declares a connector target plus a
container-artifact entrypoint, and the OS installs the bundle and registers the
app as an OIDC relying party for it.

Integration apps that need a LAN service use the generic app resources
documented in [`app-network.md`](app-network.md): persisted manifest settings
(with write-only encrypted secrets) and a brokered HTTP(S) request that is
limited to origins the user approved for that installation. The app never gets
a socket, a cookie jar or the secret plaintext, and the platform re-checks the
live installation, account and consent on every call.

## Deployment and checks

Development uses `*.apps.localhost`, the developer HTTPS port, and a certificate
covering the wildcard and `localhost`. Older generated certificates are replaced
and need to be trusted again; custom certificates must cover both names.
Production nginx uses `*.apps.rumahl.home.arpa`. Local DNS must resolve those
hosts to the device, and trusted TLS must cover the wildcard and shell hostname.
Custom suffixes require matching nginx, DNS and TLS configuration; the
host-config broker currently generates container `server_name` blocks only for
`<installation>.apps.<shell-host>`, so a custom `RUMAHL_APP_HOST_SUFFIX` must
keep that shape for container launch and OIDC callbacks. SSR receives
only the configured wildcard frame source, never leases or user credentials.

Tests cover catalog/launch authentication and CSRF, user filtering, expired
leases, logout, grant revocation, reinstall identity, symlink/traversal and size
denial. Chromium loads a module fixture through the Developer Server and checks
isolation, deep routes and revocation. The staged production HTTPS test exercises
the shipped nginx configuration, wildcard TLS and persistent sessions. A booted
Buildroot VM/device test is still required; process-level checks do not establish
image acceptance.

## Planned hosting modes

The current implementation binds every installation to a subdomain. The agreed
direction is to make hostnames optional and treat path-based routing as the
default:

```text
https://<app-gateway>/<installation-uuid>/<lease>/<asset-path>
```

- **Default: path.** One app-gateway origin, no DNS or certificate per app. The
  gateway validates the installation and lease, forwards only published assets
  and strips shell cookies/Authorization.
- **Optional: subdomain.** Deployments with wildcard DNS/TLS may keep
  `<installation-uuid>.apps.<host>` for a stronger origin boundary.
- **Optional: IP and port.** Development and small self-hosted installations may
  use an address such as `127.0.0.1:<port>` with an explicit loopback allowance.

The shell should select the mode from configuration (frame origin/pattern) plus
the launch descriptor instead of assuming an installation subdomain. Static-web
iframes must keep `sandbox="allow-scripts"` without `allow-same-origin`; container
apps need the isolated app host and its own origin for cookies and forms. Paths
are not an isolation boundary on their own. Production should prefer a dedicated
app-gateway origin over serving app documents under the shell origin.
