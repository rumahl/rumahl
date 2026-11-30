# Native runtime (bubblewrap sandbox)

Native apps run as a signed executable inside an unprivileged bubblewrap
sandbox. Execution stays default-deny: an administrator must enable
`rumahl.apps.native_enabled` and list the publisher in
`rumahl.apps.native_publishers`. A package that fails either gate is rejected
before any app state changes.

## Contract

- A signed `native-artifact` entrypoint: package-relative path plus a target ABI
  such as `x86_64-unknown-linux-gnu`. Exactly one artifact is allowed.
- The ABI must match the host architecture and Linux; a foreign target is
  reported as uninstallable.
- Device policies `rumahl.apps.native_enabled` (default `false`) and
  `rumahl.apps.native_publishers` (default empty, meaning none).
- Non-web installs require the one-time consent token bound to user, session,
  runtime and manifest digest. Nothing starts before that consent is consumed.
- The validator accepts native packages; surfaces, connectors, streaming, app
  databases and OIDC clients remain unsupported for native apps and fail
  closed.

## Installation and staging

The platform service verifies the package signature and the exact file digest
in the signed file list. It cannot write the supervisor's runtime tree, so the
verified executable bytes cross the authenticated `native.sock` channel
(`NPA1`). The supervisor:

1. verifies the SHA-256 again and enforces the 256 MiB limit;
2. writes a content-addressed executable under
   `/var/lib/rumahl-runtime-images/native/<installation>/`;
3. records path, ABI, size and digest in owner-only metadata.

The runtime target reads only that metadata and refuses missing, symlinked or
size-mismatched artifacts. Package updates replace the artifact atomically;
uninstall removes it.

## Sandbox

The supervisor spawns `/usr/bin/bwrap` with:

- `--unshare-all` (user, mount, PID, IPC, UTS, cgroup and network namespaces),
  `--new-session`, `--die-with-parent` and `--clearenv`;
- no capabilities (`--cap-drop ALL`) and the supervisor's own
  `NoNewPrivileges=true`;
- a read-only host system (`/usr`, existing `/lib*`, `/bin`, `/sbin`), private
  `/proc`, `/dev`, `/tmp` and `/run`, and no `/home`, `/sys`, platform state,
  Docker socket or supervisor sockets;
- the signed executable read-only at `/app/bin`;
- a private writable `/data` directory created below the app's normal data
  directory (`/apps/<app-id>/native-data`), mode `0770` with the app-storage
  group; the app runs as the supervisor UID inside the user namespace;
- a minimal environment (`HOME`, `TMPDIR`, `PATH`, `LANG`, app and installation
  IDs only).

Network is isolated unless the manifest requests `com.rumahl.os.network`.
There is no app database, OIDC client, channel descriptor, secret mount or
brokered network path for native apps. Native runtime code has no direct host
access beyond the read-only system and its own data directory.

The supervisor tracks the bwrap process by PID and `/proc` start time, so a
reused PID is never signalled. A supervisor restart kills sandbox children
(`--die-with-parent`); the next activation recreates the instance. Stop sends
SIGTERM, waits, then escalates to SIGKILL.

## Lifecycle

Native apps are headless. There is no shell window or iframe. The launcher and
app settings expose Start, Stop and Restart through the normal runtime API.
Install activates the app once through the operation journal; replaying an
interrupted install is idempotent. Uninstall deactivates, removes the staged
artifact and then deletes the private data directory through the normal
uninstall path.

## Trust revocation

The package trust store accepts optional `revokedPublishers` and `revokedKeys`
arrays. Revoked packages cannot be installed, updated or previewed as
installable. On service start the platform loads revoked publishers; matching
installed apps stay visible for inspection and uninstall. They cannot launch or
start a runtime, but status is readable and an already-running process can
still be stopped. Changing the trust store requires a platform restart, and a
malformed configured trust store stops startup instead of dropping
revocations.

## Still required before a production native app program

- Real hardware acceptance of the bwrap sandbox and its kernel/namespace
  configuration (see `container-acceptance.md`).
- A seccomp profile or an equivalent syscall policy in addition to the
  namespace and filesystem boundary.
- Brokered file, network, database, OIDC and channel contracts for native apps.
- Crash restart, resource accounting, quarantine of already-running processes
  when a publisher is revoked, and update/rollback UX.
- A public native distribution and review program with a support promise.
