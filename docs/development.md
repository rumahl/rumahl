# Developer server

The developer server runs the real Rust platform, SQLite login and sessions,
React SSR and Vite behind one local HTTPS origin. React components use Fast
Refresh; CSS updates in place. Rust changes trigger an incremental build and a
platform restart after a successful build. A failed compilation leaves the last
running platform available. Production builds, image services and databases
are independent of this environment.

## Start

Use Linux or WSL2 with the repository's Rust toolchain, Node 22.12+ (or Node
24), pnpm 11.19.0 and OpenSSL. Node needs ICU/`Intl`, including on rumahl OS.
No Docker, nginx, root access or global watch utility is needed.

```sh
pnpm --dir frontend install --frozen-lockfile
eee```

Open `https://localhost:8443`. On first start the server creates an isolated
`developer` account with a random password. Read it from
`.rumahl-dev/credentials.json` (owner-only permissions). Accounts and sessions
survive restarts. No default password is embedded in the sources or image.

The first Cargo build takes the usual time; subsequent builds reuse Cargo's
incremental cache. Frontend code is transformed on demand, without a production
bundle build. Ctrl+C stops the managed processes and removes their temporary
sockets. A state-directory lock prevents two servers sharing the same database.

### HTTPS trust

The server creates a 365-day localhost test certificate under `.rumahl-dev/tls`.
It renews the generated certificate automatically when it expires or enters its
last seven days; the renewal keeps the existing private key, but the changed
public certificate still has to be trusted in the development browser profile.
Alternatively supply your existing locally trusted localhost certificate:

```sh
pnpm --dir frontend dev --cert /absolute/path/localhost.pem --key /absolute/path/localhost-key.pem
```

The certificate must cover `localhost`. Certificate creation uses OpenSSL only
when no certificate/key pair is supplied. To rotate the generated certificate,
stop the developer server, remove only `.rumahl-dev/tls`, and start again.
Do not disable TLS verification or change the Secure/HttpOnly cookie posture.
A trusted certificate is also necessary for reliable WSS hot reload and Service
Worker registration. Merely continuing past the browser certificate warning may
load the login page while Chromium rejects the worker script with SecurityError.
Use a locally trusted certificate via `--cert` and `--key` for offline development.
Settings → System → Client shows registration errors, offline package version and cache status.

### Daily workflow

- Edit shell components or CSS: Vite delivers a hot update. React preserves
  component state where its Fast Refresh boundaries allow it.
- Edit shared contracts or non-component client modules: Vite may reload the
  page. Rust remains authoritative for snapshots and authorization.
- Edit SSR source: the next request loads the changed module and the browser
  receives a reload notification.
- Edit Rust files or Cargo manifests: the watcher debounces changes, rebuilds
  `rumahl-platform-service` and replaces the process only after compilation
  succeeds. The browser reloads when the new socket is ready. Requests during
  the short restart can return 503; sessions remain in SQLite.
- Edit the developer launcher or Vite configuration: restart the developer
  command so all process/configuration changes take effect together.

Use `--poll` for shared folders or unreliable filesystem notifications:

```sh
pnpm --dir frontend dev --poll --port 9443
```

Use `--no-watch` to disable automatic Rust builds while retaining frontend HMR.
`--port 0` selects an available port and prints the resulting origin. The
selected origin, certificate path and development build ID are recorded in
`.rumahl-dev/server.json` for tooling. A stable port is more convenient for a
browser bookmark.

The same per-run development build ID is supplied to Rust, SSR and the client.
It stays stable during hot updates and changes on a full developer-server
restart. Production continues to use content-derived build IDs and immutable
bundles. Do not use development IDs or source-module URLs for a release.

## rumahl OS / prebuilt service

The platform executable accepts exactly the production configuration and Unix
socket protocol. To develop against a target-compatible prebuilt binary:

```sh
pnpm --dir frontend dev \
  --binary /usr/bin/rumahl-platform-service \
  --state-dir /var/lib/rumahl-development \
  --cert /path/to/localhost.pem --key /path/to/localhost-key.pem
```

This starts a separate platform instance and does not stop or reconfigure the
installed OS services. Run as a normal development user who owns the state
folder (mode 0700). It never uses `/var/lib/rumahl` for data. The checkout and
frontend dependencies must be writable; frontend packages must be installed
for the target architecture. Node, the checkout and Vite dependencies are still
required, but Cargo and the Rust compiler are not required in `--binary` mode.
Restart the command after replacing that binary. A binary/schema mismatch must
be resolved by using matching sources and binary, not by bypassing validation.

The stock image intentionally does not install a compiler, pnpm, Vite or this
developer launcher. Provision these into a separate development environment
when needed. For working directly on a read-only OS root, use a writable
checkout on the data volume. Native full-stack development is Linux/WSL2;
macOS/Windows users can access a Linux development host through SSH:

```sh
ssh -L 8443:127.0.0.1:8443 developer@development-host
```

Run the server on that host and open `https://localhost:8443` locally, trusting
that host's public development certificate. The listener deliberately binds
only `127.0.0.1`: a dev server serves source code and must not be exposed as the
public OS interface. No relaxed remote-host/CORS wildcard is enabled.

## Isolation and production compatibility

`.rumahl-dev/` is Git-ignored. A custom `--state-dir` must be an empty directory
or an existing rumahl development directory. Runtime sockets live in a fresh
private temporary directory. Credentials are never passed to Vite middleware
or the renderer. The edge preserves browser Host/Origin for Rust's existing
checks, gates WebSocket origins and rejects foreign hosts.

The renderer uses the same request bounds, snapshot validation, React render
function and response handling as production. Development adds Vite's client
and React preamble; its CSP allows nonce-bearing HMR styles. Production CSP and CSRF checks remain strict. Both paths use `same-origin`
referrer policy so native login/logout forms retain their Origin header. Module access is
limited to the frontend workspace; private state and TLS files are denied.
There is no unauthenticated development API that performs privileged actions.

The fixture-only demo remains available with
`pnpm --dir frontend dev:demo`. It includes sample apps, files and widgets and
persists state in the browser. It is not a substitute for the authenticated
full-stack developer server. Static builds for the public demo are produced
with `pnpm --dir frontend/packages/shell build:demo` and
`build:demo-widget`; see `frontend/packages/shell/src/demo/README.md`.

## Checks

```sh
pnpm --dir frontend typecheck
pnpm --dir frontend lint
pnpm --dir frontend test
pnpm --dir frontend build
pnpm --dir frontend --filter @rumahl/ssr test:smoke
cargo build --locked -p rumahl-platform-service
python3 tests/e2e/development/check.py
```

The developer integration check starts the real binary in prebuilt mode, uses
verified HTTPS, checks login/SSR, origin and file boundaries, a live HMR
WebSocket, changed SSR output, single-runner locking and persisted sessions. It
edits only a disposable frontend copy and does not change your checkout.
`RUMAHL_SERVICE_BIN` and `NODE_BIN` can select local test executables.

For the Chromium checks used by CI (browser download required only for tests):

```sh
pnpm --dir frontend exec playwright install chromium
python3 tests/e2e/development/check.py --browser
```

This also exercises native form login, hydration, React state preservation and
CSS hot updates. Chromium trusts only the generated test certificate's public
key. Linux may require Playwright's documented browser system dependencies.

The release/image checks remain separate: use the production HTTPS test and
Buildroot acceptance described in their READMEs before shipping an image.

## Shell routes and modes

Use `/app/files` for a direct first-party app route and
`/settings/display` for presentation preferences. The top bar changes the mode
for this browser profile; Settings can save it for the whole account or this
device. The URL stays unchanged. Browser reload and Back/Forward preserve the route; login
returns to a validated deep link. See [shell routing](architecture/shell-routing.md)
for the module layout, app registration boundary and remaining integration work.

## Installed web apps

Desktop and launcher share the authorized app catalog and `/app/:appId/*` host.
A backend installation, explicit launch grant and published web assets are
required; the shell does not import an app's React code. See
[app hosting](architecture/app-hosting.md) for the contract and current limits.

The developer certificate now covers both `localhost` and `*.apps.localhost`.
On the first start with an older or expired generated certificate, the runner
regenerates it. Trust the displayed certificate again; custom `--cert` certificates must
cover both names. The browser must resolve installation subdomains beneath
`apps.localhost` to loopback. Shell and apps use the same developer HTTPS port.

Install a real, signed app into the running developer state with:

```sh
pnpm --dir frontend dev:app
```

It builds and signs the built-in development app, installs it into
`.rumahl-dev/data` and grants launch access to the existing accounts, so it
appears in the launcher and Settings → Apps. This runs the same signed-package path as production,
unlike the integration fixture below (which is not an installer).

The integration fixture is only for disposable developer state; it refuses to
seed a platform that already has installations. It is not an installer:

```sh
cargo build -p rumahl-platform-service --bins --example app_host_fixture
# While the developer server is running (adjust the state directory as needed):
target/debug/examples/app_host_fixture seed "$HOME/.local/state/rumahl-dev/data" developer
# Open the launcher; "Isolated test app" is granted only to the developer account.
target/debug/examples/app_host_fixture revoke "$HOME/.local/state/rumahl-dev/data"
```

Both `tests/e2e/shell/check.py` and
`tests/e2e/development/check.py --browser` require this fixture executable.
They use temporary state and check real TLS, app hosting and grant revocation.

## Synchronized user and device preferences

In **Settings → Shell mode**, choose **My account · all devices** or
**This browser profile**. A device override takes priority; **Use account setting**
removes it. User preferences automatically follow the same account on other
browser profiles connected to this rumahl OS instance. Multiple tabs of the same
profile share its device preferences. Other users keep independent settings.

Modes and preference caches use Local Storage, with Session Storage fallback.
Rust persists authoritative values in `data/preferences.sqlite` beneath the
developer state directory (production: `$RUMAHL_STATE_DIR/preferences.sqlite`).
Active pages refresh every two seconds, hidden pages every ten seconds, and
focus/local storage notifications trigger an immediate refresh. Concurrent stale
writes return a visible conflict instead of overwriting a newer change.

A “device” currently means a browser profile on this origin, not hardware
fingerprinting. Clearing storage creates a new profile; browsers on the same
physical device remain separate. This is local OS synchronization, not cloud
synchronization between separate rumahl servers. See
[shell preferences](architecture/shell-preferences.md) for the versioned API and
extension rules. `shell.mode` is the first supported preference.

### RRE — rumahl Recovery Environment (`/recovery`)

The recovery surface is served directly by the Rust gateway. It needs neither the
React desktop nor the SSR renderer. The HTML and controller live in
`platform-web/src/recovery.html` and `platform-web/src/recovery.js` and are embedded
at Rust build time, so a backend rebuild is required after changes. Its CSS uses
the same rumahl OS tokens and materials as the shell, implemented locally so no
shell bundles are loaded.

**Independent recovery password.** RRE authentication is separate from rumahl OS
accounts, `accounts.sqlite` roles and normal browser sessions. On a fresh device
the browser setup panel asks for a separate recovery password (at least 15
characters); completing setup stores only an Argon2id verifier and session secret
in `/var/lib/rumahl/recovery-auth.json` on the persistent data volume (owned by
`rumahl-platform`, mode 0640, group `rumahl-web`). The plaintext is never written
to a log and is not stored in the account database. Unattended development images
may provide `FIRST_BOOT_RRE_PASSWORD` in `/etc/rumahl/first-boot.env`; otherwise
the unattended first-boot path generates one strong grouped password once. Existing
devices upgraded without this file receive one generated password on the next boot
through `rumahl-recovery-password.service` and its setup-console message; the
verifier file is created once and never regenerated silently. The developer server
writes the dev password to `.rumahl-dev/recovery-password` and prints that path.

`GET /api/v1/recovery/auth` reports whether the password is configured and whether
the browser holds a valid recovery session. `POST /api/v1/recovery/auth` verifies
the password, rate-limits repeated failures and sets an HttpOnly, Secure,
SameSite=Strict browser cookie (`__Host-rumahl_rre`, 12 hours, HMAC-signed with the
recovery secret). `POST /api/v1/recovery/lock` clears it. Every recovery API checks
this cookie; a normal OS session alone does not open RRE. Recovery app control uses
`/api/v1/recovery/apps` and `/api/v1/recovery/apps/{id}/runtime`, which list and
control installed apps through a recovery-scoped provider without requiring an
active account session. An administrator can reset the password on a device with
`RUMAHL_RECOVERY_AUTH_FILE=/var/lib/rumahl/recovery-auth.json
/usr/bin/rumahl-platform-service generate-recovery-password` (or
`set-recovery-password --password-stdin`), then restore owner `rumahl-platform`
(group `rumahl-web`) and mode 0640.

Opening the environment runs read-only checks for components, app services,
resources, storage, network, logs, recent app crashes and boot errors. Checks that
cannot run are reported as incomplete. A JSON report exports readings, findings and
the last repair result; it contains no recovery cookie, session tokens or activity
log.

**Recovery actions.** The overview shows findings with direct actions and a
Recovery actions group: restart all rumahl services, restart the desktop service,
app supervisor or network services, restart into safe mode, and open backups.
The Apps & services page shows system services (host-reported states when the host
broker is available) with restart actions, plus installed applications with
start/stop/restart. Repair still starts only authorized stopped `always-on` apps;
running services and ordinary on-demand apps are not restarted automatically.
Crashed apps can be quarantined and released. The storage page offers a read-only
filesystem check (`fsck -n`) of unmounted devices and an explicit danger-confirmed
in-place repair (`fsck -y`); mounted filesystems are reported as needing a
maintenance reboot. The network page can restart network services after a
confirmation. The system page shows build/version information, recovery behaviour,
a lock-session action and, through the host broker, device restart, safe mode,
backup restore, factory reset/reinstall and power-off.

Safe mode blocks launch, start and recovery-restart requests as well as automatic
app repair through the gateway. Already running processes are not stopped
automatically. The setting does not replace host boot isolation.

RRE is a standalone mini desktop: wallpaper, floating top bar, and a dock with
visible tool names. Overview, Apps, Storage, Network, Logs, Boot, Activity, Backups
and System open in separate windows. Several tools can stay visible at once.
Windows can be moved by their title bar (also with the arrow keys when focused),
resized, maximised, minimised and closed. On narrow screens the active window fills
the workspace and the dock scrolls horizontally. The surface needs no shell assets;
individual desktop themes are not applied.

Manual verification after a build: open `/recovery` without an OS session, enter
the setup recovery password, run diagnostics with the runtime supervisor
unavailable, stop/start an app, enable safe mode and attempt another start, restart
a service through host maintenance, and check with a failed SSR and a narrow browser
window. Rust regression checks:
`cargo fmt --all -- --check`,
`cargo clippy --workspace --all-targets --locked -- -D warnings`,
`cargo test --workspace --locked`.

### Settings → System: Hardware, Network, Storage, System, Client

The System group in the Settings sidebar links to dedicated pages: **Hardware**
(attached server disks and CPU/resources), **Network** (adapters, IP/DNS
details, connectivity checks and real wired/Wi-Fi configuration), **Storage**
(volumes, usage breakdown, personal files, app data and administrator storage
limits), **System** (OS release, kernel, version/build and status) and
**Client** (display device, offline availability and the shared rumahl OS
version, which is always the backend version). Platform configuration is not
exposed in the shell.

Network changes require the privileged `rumahl-host-config` broker and an
administrator account; the unprivileged dev server has no broker, so the page
reports network changes as unavailable there. Wired requests use strict JSON
(`interface`, `mode` `auto`/`static`, IPv4 `address` and `prefix`, optional
`gateway`, up to three `dns` servers) and are written persistently to
`/var/lib/rumahl-host/network/10-rumahl-<interface>.network` on the data volume,
then published into `/run/systemd/network/` before `systemd-networkd` starts and
after every change. Wi-Fi requests (`ssid`,
`security` `psk`/`open`, optional `password` and `hidden`) are written as mode
`0600` iwd profiles under `/var/lib/iwd/`; stored Wi-Fi passwords are never
returned. The broker restarts `systemd-networkd`/`systemd-resolved` or `iwd`
after applying changes. Routes: `GET /api/v1/shell/system`,
`GET /api/v1/shell/system/storage`,
`GET /api/v1/shell/system/network-settings`,
`POST /api/v1/shell/system/network/wired`,
`POST /api/v1/shell/system/network/wifi`,
`POST /api/v1/shell/system/network/wifi/forget` and
`POST /api/v1/shell/system/network-test`.

### RRE: host restart, power-off, service recovery and full state backup

Host actions require `rumahl-recovery.service`. The Rust gateway talks only to its
Unix socket and verifies the peer UID. The broker authorizes either a valid signed
RRE password-session token (forwarded from the recovery cookie) or an explicit
operator decision in the root-owned file `/etc/rumahl/recovery.json`. The shipped
`operators` list is **empty**: in that case the legacy path authorises the device's
active `owner` and `administrator` account roles from the root-owned account store.
A non-empty `operators` list restricts that legacy path to those explicit account
UUIDs. The configured operator file must be owned by root and must not be writable
by others. The normal frontend dev server has no host broker, so RRE shows those
actions as unavailable there.

The broker accepts only `status`, `restart-service`, `restart-services`, `reboot`,
`poweroff`, `backup`, `restore`, `fsck`, `fsck-repair`, `reset`, `reinstall`,
`rollback` and `schedule`. Paths and shell commands cannot be passed from the
browser. `restart-service` accepts only `renderer` (rumahl-shell), `apps`
(rumahl-runtime-supervisor), `docker` (docker.socket/service), `network`
(systemd-networkd/iwd) or `platform`. `restart-services` stops the core writers and
app containers, then starts the previously active units again without rebooting.
`fsck-repair` is asynchronous and reports through the stored job. The interface
first confirms the **acceptance** of an operation. While writers are stopped the
connection is interrupted; reopen RRE afterwards and check the stored operation
status. An HTTP 200 check is not treated as a successful boot.

A restart or power-off is signalled by the server, never guessed by the client. The
broker writes a lifecycle intent before stopping writers; on a clean stop the
platform service broadcasts a `system_lifecycle` WebSocket event to every connected
client, which then shows "restarting" or "shut down". Without that signal the
offline screen only distinguishes "this device is offline" from "rumahl OS is
unreachable" (via a service worker connectivity probe) and polls patiently. A plain
`systemctl stop/restart` defaults to "restarting"; a crash sends no signal and is
reported as unreachable.

A full state backup covers `/var/lib/rumahl`, `/user`, `/apps`, `/var/lib/docker`
and `/var/lib/rumahl-runtime-images`. All five directories must be present. Before
the backup the rumahl services and all containers of this appliance host are stopped.
The backup preserves owners, ACLs, extended attributes and Docker whiteouts.
Additional mounts inside the volumes are rejected instead of silently producing
incomplete backups. GNU tar with ACL/xattr support and Python with SQLite are added
to the image (see
[Buildroot tar configuration](https://github.com/buildroot/buildroot/blob/master/package/tar/tar.mk)).

Backups are stored root-private in `/var/lib/rumahl-recovery/backups`. They are
local restore points, not protection against loss of the disk. The OS image, TLS
provisioning and host configuration are not replaced. Restoration is bound to the
same device, platform build, platform configuration and, where present, the same TPM
key object. Moving a device or importing foreign archives is not offered.

Restore first checks the manifest, scope, SHA-256 and archive paths. After writers
are stopped an additional backup of the current state is created. All volumes are
extracted onto their target filesystem before replacement; state databases are
checked for integrity. Session tokens and OIDC login transactions are discarded.
After a successful restore the device reboots into safe mode, where Docker and the
app supervisor stay stopped by systemd conditions until a normal device restart is
requested.

**Interrupted restore:** `/var/lib/rumahl-recovery/restore-pending.json` locks all
affected services even after a power failure. The gateway also stays stopped; this
needs local maintenance access. The previous state is noted as `safetyBackupId` in
`/var/lib/rumahl-recovery/job.json`. After review, with the broker stopped, root can
re-apply a verified restore point with
`python3 /usr/libexec/rumahl-recovery.py --restore-offline BACKUP_ID`. The command
leaves services stopped; reboot afterwards. Do not simply delete the lock marker. A
restore needs room for the current state, the extra backup and the extracted data;
lack of space leads to rejection or the locked maintenance state.

Offline tests that leave the host untouched:
`python3 -m unittest discover -s platform-buildroot/recovery -p 'test_*.py' -v`.
Device restart, mount behaviour and the systemd flow must additionally be verified in
a disposable QEMU instance before activating the broker on a device with important
data.

## Local streamed app without Docker

The developer server can run one native streamed system app through the real
Selkies engine. This is a local integration path, not the production isolation
story; ordinary container apps still need the container runtime.

The [Display Engine](https://github.com/rumahl/streaming-engine) and the
[rumahl Linux Runtime Engine](https://github.com/rumahl/linux-runtime) are
maintained in their own repositories. This repository contains only the OS-side
integration: the stream supervisor, gateway, Shell stream surface and the window
protocol under `docs/architecture/`. Engine sources, guest compositor sources and
their build patches do not live here.

```sh
# 1. Fetch the pinned upstream Selkies wheel into the ignored developer state.
scripts/fetch-stream-engine.sh

# 2. Start the developer server. Use another port if 8443 is occupied.
node frontend/packages/ssr/dev/start.js --port 8450
```

Set `RUMAHL_STREAM_ENGINE` to a binary built from the Display Engine repository
when you want to test your own engine build; without it the developer server
uses the fetched Selkies wheel in `.rumahl-dev/streaming-engine/`. Launcher
entries, the Linux Runtime and Display Engine system services, and
[example data](https://github.com/rumahl/example) come from their separate
repositories and the configured Store sources.

Installing an upstream vendor package (for example Google Chrome from a signed
Store listing) runs
`scripts/upstream-rootfs.sh` on the platform host: apt adds Google's repository
with the pinned signing key, downloads `google-chrome-stable`, verifies the
repository metadata and extracts the package under
`.rumahl-dev/streaming-state/<installation>/app/rootfs`. The host needs
`apt-get`, `gpg`, `curl` (or `wget`) and `dpkg-deb`. The developer server passes
the helper path through `RUMAHL_UPSTREAM_INSTALLER`; the VM adapter mirrors the
rootfs into the engine container on first launch, so keep a disk-backed
`TMPDIR` (the default `/tmp` tmpfs is too small for a browser package).

The developer server starts `selkies-desktop` inside the session by default.
Override the target command without editing the repository:

```sh
RUMAHL_STREAM_SESSION_COMMAND='/absolute/path/to/wayland-app' \
  node frontend/packages/ssr/dev/start.js --port 8450
```

The stream supervisor keeps runtime sockets under a short temporary directory,
starts each engine in its own process group, registers the gateway endpoint,
and stops the whole group when the session or platform service exits. System
services use the separate system trust store; removing a provider is refused
while an installed app still depends on it.

### Local streamed app inside a Docker VM

`scripts/rumahl-vm-engine.sh` runs the target app and the engine inside a Docker
container on a separate Linux VM and forwards only the engine's private Unix
socket back over SSH. It implements the same command-line contract as the native
engine, so the platform supervisor is unchanged.

The VM needs Docker and an SSH account that can use it. The workstation needs
the matching private key; the SSH user must be able to read the forwarded
socket, and `--shm-size=2g` keeps Chromium stable.

The engine image is built and maintained in the Display Engine and Linux Runtime
Engine repositories and published as `rumahl/streaming-engine:dev` (with the
compatibility tag `rumahl/guest-compositor:dev`). It contains Selkies, the guest
compositor and the window bridge; this repository only provides the development
adapter and OS integration.

```sh
# Run the developer server with the container adapter.
RUMAHL_STREAM_ENGINE="$PWD/scripts/rumahl-vm-engine.sh" \
RUMAHL_VM_SSH=kaimdt@100.123.35.1 \
RUMAHL_VM_KEY="$HOME/.ssh/rumahl-vm" \
RUMAHL_VM_IMAGE=rumahl/streaming-engine:dev \
  node frontend/packages/ssr/dev/start.js --port 8450
```

For the validated local VM setup used for the browser runtime, run
`scripts/dev-vm.sh` (defaults to port 8443). It pins the configuration that was
verified on 2026-12-12:

- `RUMAHL_VM_NETWORK=host` and `RUMAHL_STREAM_TURN=adapter`
- `RUMAHL_STREAM_HOST_DISPLAY=wayland-2` for guest-compositor capture
- The adapter launches each installed upstream browser through its own
  `app-run.sh`. Set `RUMAHL_VM_SESSION_COMMAND` to override the session command.

With this setup the guest compositor runs the app alone (no Ubuntu desktop
panel), Chrome keeps its native tab strip and address bar, and each guest
toplevel (for example DevTools) appears as its own Shell window. The developer
server also selects `wayland-2` and the adapter TURN relay automatically when
`RUMAHL_VM_SSH` or `.rumahl-dev/vm-ssh` names a VM; the supervisor locks the
engine to the application alone (`--desktop=false|locked`) so a profile that
previously saved the desktop cannot reopen it.

For day-to-day work, write the SSH target once to `.rumahl-dev/vm-ssh`;
`pnpm dev` then selects the VM adapter automatically, enables host networking
for WebRTC, and mirrors the VM home. `RUMAHL_VM_SSH` still overrides the file.
Without a VM the local engine only streams a desktop and cannot run an
installed upstream browser.

Upstream browsers launch on the session compositor's Wayland socket when it is
available, so Chromium draws its native window controls instead of the Shell
titlebar. The vendor browser wrapper supplies the podman-safe sandbox and
password-store flags; when no Wayland socket exists the browser falls back to
the session's XWayland display.

The adapter reads the same variables the supervisor passes (`--runtime-dir`,
`--unix-socket`, display settings), creates a uniquely named container, waits for
its socket, and removes the container and remote runtime directory when the
session stops. The container runs as the image's unprivileged user; the app sees
no host display, filesystem or credentials.

Set `RUMAHL_VM_NETWORK=host` when testing WebRTC. On Docker's bridge the engine
would advertise the container's unreachable address as its ICE candidate; on
the host network it enumerates the VM's own LAN and Tailscale addresses, so no
candidate address is configured by hand. The adapter defaults to `bridge` so a
plain development session keeps its isolated network.

On the host network the adapter also starts the image's coTURN on port 3478 and
points the engine at the interface a client reaches (Tailscale first, then the
default route). The gateway proxies `/api/turn` like `/api/status`, so the page
gets those short-lived credentials and never falls back to a public third-party
relay. Set `RUMAHL_VM_TURN=0` to omit the local relay when debugging host
candidates alone. The developer server sets `RUMAHL_STREAM_TURN=adapter` so the
platform supervisor leaves the relay to this adapter; a production native
engine starts its own coTURN or uses the `RUMAHL_STREAM_TURN_*` endpoint
variables instead.

`RUMAHL_STREAM_STATE_DIR` is a per-installation directory that survives the
session. The adapter mirrors it on the VM and mounts it at the app user's
`~/.config` and `~/.local/share`, so the browser profile, history, logins,
bookmarks and the last session survive a restart. Mount the directories, not a
single profile file: Docker creates a missing parent of a bind-mounted file as
root, and the app then cannot write its own config. The container is stopped
with `SIGTERM` before it is removed, which gives the browser time to persist its
open tabs. Use `--restore-last-session` (as above) to reopen them; without it
Chrome keeps the profile but starts on a fresh page. The developer server places
the state under `.rumahl-dev/streaming-state/<installation>`.

The Shell owns the window: the container session runs app-only (`--desktop=false`)
with the engine's window manager explicitly enabled (`--wm`). App-only mode has
no window policy without it, and the compositor then shows an empty background
instead of the application. The Shell's minimize, maximize, fullscreen and close
controls act on the rumahl OS window. The engine follows the OS window size
(`SELKIES_ENABLE_RESIZE`), so the remote compositor and the app reflow when the
OS window changes. The engine keeps ownership of its canvas transform; the Shell
must not override the canvas size, or pointer coordinates drift inside the
streamed app. Fullscreen resizes the OS window; it does not hand window authority
to the container.

A streamed app pauses its video while its iframe document is hidden. Automated
browser tabs are often backgrounded, so an agent-driven page can show the native
"connecting" state even though the container is healthy; bring the tab to the
foreground before judging stream stability.

### Guest compositor (guest-owned window chrome)

The guest compositor is a patched sway with the rumahl window bridge; it is
maintained in the Linux Runtime Engine repository, while the Display Engine
repository holds the Selkies capture fork. The engine image contains sway, the
compositor bridge and the test clients; the application runs on sway and Selkies
only captures its output. The wire protocol shared with this repository is
documented in [`docs/architecture/guest-window-protocol.md`](architecture/guest-window-protocol.md).

```sh
# Run the OS with an external engine image that includes the guest compositor.
RUMAHL_STREAM_ENGINE="$PWD/scripts/rumahl-vm-engine.sh" \
RUMAHL_VM_SSH=kaimdt@100.123.35.1 \
RUMAHL_VM_IMAGE=rumahl/streaming-engine:dev \
RUMAHL_STREAM_HOST_DISPLAY=wayland-2 \
RUMAHL_VM_SESSION_COMMAND='/opt/rumahl-compositor/run.sh -- /usr/bin/google-chrome --disable-dev-shm-usage --start-maximized --restore-last-session' \
  node frontend/packages/ssr/dev/start.js --port 8450
```

`run.sh` starts sway on the first free `wayland-*` name and exports it to the
application. The session wrapper already owns `wayland-1`, so sway usually takes
`wayland-2`; confirm it in `/tmp/rumahl-s-<id>/` before changing
`RUMAHL_STREAM_HOST_DISPLAY`. With a host display configured, the launch
response carries `windowBridge: true`; the Shell reads `/windows` and picks the
chrome per app: an app that draws its own controls (`csd: true`, Chrome) keeps
its topbar and the Shell hides its own; an app without client-side decorations
keeps the guest's own window bar. The Shell hides its titlebar for a
guest-chrome stream; Chrome's tab strip stays the drag handle. The guest
compositor sends `move_delta` cursor deltas through the bridge and the host
applies them to the OS window, so the guest bar moves the rumahl window without
a second titlebar or an invisible grab strip. Minimize, maximize/fullscreen and
close from the guest map to the same OS actions.

Each extra guest toplevel gets its own rumahl OS window. The guest compositor
pre-creates a pool of headless outputs at startup (`RUMAHL_DISPLAY_COUNT`,
default 9, capped at 32) and `layout.py` keeps one app window per output,
disabling idle ones. The pool must exist before the engine connects: Selkies
enumerates the host's outputs once and creates one capture per output, so an
output added later would exist but never stream. The Shell opens one stream page
per guest output as `<primary-window-id>#displayN`, using `?display=N` and
`#displayN`; all of them stay grouped under the app icon in the dock, and the
window menu lists every guest window. The Selkies fork accepts `display2` through
`displayN`, captures each output separately, and adds a display without stopping
or reconfiguring the captures already running. Input events are tagged with the
guest display and only applied to the matching window. Use
`RUMAHL_DISPLAY_COUNT=1` for a single-window engine, or raise it when the host
has more outputs to spare.

The compositor bridge connects to `RUMAHL_BRIDGE_SOCKET`; the supervisor owns the
listener and forwards it into the container with a remote SSH forward. The
socket lives in `/tmp/rumahl-b-<id>`, outside the engine runtime directory that
`selkies session` empties, and is mounted into the container separately. The
guest launcher helper `rumahl-open` and the window events use the same socket.

### Default topbar

Apps without a client-side topbar use the guest `rumahl-topbar`, which draws the
rumahl-styled default bar above the app. A signed manifest chooses the stream
entrypoint `default`; the VM adapter maps that entrypoint to
`/opt/rumahl-compositor/default-demo.sh` in the engine image. That script starts
the app and the guest topbar. The topbar follows the guest GTK theme (light or
dark) and is 44 px high. It has three symbolic controls (minimize, a
window-state button with a two-icon menu, close) and reports a click as
`window_menu` with the control's normalized position; the Shell opens its native
menu there, so the streamed button is what the user clicks while the menu is
host chrome. Dragging the bar moves the OS window and double-clicking it toggles
maximize/restore. The topbar is infrastructure and is excluded from the host
window inventory.

The Files app has a **Home** area for this sequence: it browses the host home
through the read-only host-files API. `RUMAHL_HOME_ROOT` names the root
(production: the account home). The dev server sets it to
`.rumahl-dev/home` and starts `scripts/dev-stream-home-sync.sh`
when `RUMAHL_VM_SSH` is set, which mirrors the VM's stream home into that
directory every couple of seconds. The area stays available in guided mode
because it is personal data, while `/apps` and `/system` still require
advanced mode.

Per-app **Downloads folder** is in Settings › Apps › &lt;app&gt; for browser apps
(Chrome, Chromium, Firefox, Brave, Edge, the browser demo): a free home-relative
path such as `Downloads` or `Projects/Downloads`, typed into the input or picked
by opening the Files app as a modal picker (same sidebar, address row and grid)
with a `Select Folder` bar; the picker component also supports a `Select File`
mode for file-valued settings. It is stored per installation, passed to the
supervisor as `RUMAHL_STREAM_DOWNLOADS_DIR` and bind-mounted at
`/home/rumahl/Downloads` (the adapter creates the folder if needed); saving
stops the running session so the next start uses the new folder. Chrome's
managed policy keeps its download path at that mount. The same app settings
page is the rumahl-managed settings surface for the app; more Chrome policies
can be added there without sending the user into Chrome's own settings.

The container also presents the rumahl OS identity: the account and home are
`rumahl`/`/home/rumahl`, `/etc/os-release` and the hostname say rumahl OS, and
the standard home directories are bind-mounted from the host. The VM adapter
uses `~/rumahl-vm/home` on the container host unless
`RUMAHL_STREAM_HOST_HOME` names another home, so a browser download is written
outside the container and survives a restart.

The engine follows the browser size, so the streamed display and the OS window
are the same size and the stream is never letterboxed inside the window. A
hidden tab pauses the engine's video pipeline by design; the Shell does not
treat that as a lost session and rebuilds the client when the tab or the OS
window becomes active again, so a minimized or backgrounded window comes back
without a click.
The guest layout helper in the runtime image keeps the guest layout in step: it
fills the output with the app (below the topbar when one is running), so a
resize, maximize or fullscreen re-lays out the guest instead of leaving the old
geometry in a corner. The engine falls back to a fixed 1280x800 display when
`RUMAHL_STREAM_FIXED_DISPLAY=1` is set for an engine or compositor that cannot
follow a client resize.

Native rumahl OS windows use the same three-control pattern: the maximize and
fullscreen actions moved into one window-state button with a small menu. Apps
with a client-side topbar (for example Chrome) keep it, because a compositor
cannot remove controls that the client draws itself.

### rumahl OS CLI (`rumahl` / `rml`)

The appliance ships the rumahl OS command line globally as `/usr/bin/rumahl`
with `rml` and `rsh` symlinks, so it is available in the web terminal, SSH and
the local console. `rml install APP` resolves the app in the rumahl Store
(`RUMAHL_STORE_INDEX_URL`, default `https://store.rumahl.com/store.json`) and
installs it through the OS app pipeline; local package folders/ZIPs work with
`rml install --file PATH [--allow-unsigned]`. Further commands are `rml list`,
`rml search QUERY`, `rml remove APP`, `rml start APP`, `rml stop APP` and
`rml update [APP]`. The CLI talks to `/run/rumahl-cli/control.sock`; the
platform service authenticates the local Linux UID via `SO_PEERCRED` and maps
it to the active rumahl OS account. There is intentionally no apt/dpkg layer:
rumahl OS has its own layout and commands.

### Terminal

Set `RUMAHL_TERMINAL_IMAGE` on the platform service to a locally available Docker
image with `/usr/bin/python3`. Bash is used when present; otherwise the terminal
starts the built-in Rumahl Shell. The service must be able to reach its Docker
daemon, for example through a configured Docker context. The VM development
launcher sets the image and the SSH Docker adapter automatically. The terminal
container has no networking or host mounts and runs as an unprivileged user.
Its home is discarded when the session ends.

The Bash prompt shows the signed-in rumahl OS account and the machine name as
`<account>@<machine>:<path>$`. Every session also gets the `rumahl` CLI (alias
`rml`) and the Rumahl Shell `rsh` in its `PATH`. Native rumahl OS programs use
the `.rux` extension (Rumahl Unified eXecutable); `rumahl run FILE.rux` runs
one. The commands live in a temporary per-session directory and do not modify
the host or container filesystem.

Rumahl Shell is built into rumahl OS: common commands such as `ls`, `cat`,
`grep`, `cp`, `mv`, `rm`, `mkdir`, `wc` and redirection are implemented inside
the CLI instead of calling system utilities, so they also work on minimal
Buildroot images without coreutils. External programs run when installed.
When Bash is absent, the terminal starts Rumahl Shell directly. The terminal
emits truecolor (`COLORTERM=truecolor`) with a 256-colour palette. Colours,
background and glow, glass opacity and blur, font size, cursor and scrollback
are configured under Settings → Apps → Terminal. Terminal glass uses the same
rumahl UI Iris glass engine as the dock and widgets: the shared glass engine
(WebGL), SVG backdrop refraction or the CSS blur fallback, either following
rumahl OS or chosen explicitly for the terminal.

To offer native host access on a Linux development instance, set
`RUMAHL_TERMINAL_HOST=1` on the non-root platform service. `scripts/dev-vm.sh`
does this by default for the developer instance. The appliance image additionally
sets `RUMAHL_TERMINAL_ACCOUNT_SHELL=1`: the root `rumahl-host-config` broker then
starts the PTY helper as the signed-in Linux account (same `/user/<name>`, login
`/bin/sh`, home directory and permissions as SSH or the local console). Without
that flag the terminal runs Bash (or the built-in Rumahl Shell on minimal images)
with the permissions of the platform service account; the working directory
falls back to `/tmp` when the service home does not exist. The web API also
requires Developer mode, an Owner or Administrator account, and password
reauthentication for each connection.
