# Storage, updates and the system database

rumahl OS separates the system from durable user and system data so that an
update can replace the operating system without touching the data, and so the
system database stays private and consistent.

## Volumes

The product image uses dedicated volumes with independent lifecycles:

| Volume | Mount | Contents | Lifecycle |
| --- | --- | --- | --- |
| System slot A / B | `/` (read-only), `/system` | OS and rumahl services | replaced by an update (A/B) |
| `user` | `/user` | user data | persistent, backed up |
| `apps` | `/apps` | installed apps and assets | persistent, backed up |
| `state` | `/var/lib/rumahl` | databases and secrets | persistent, private, backed up |

`/system` lives on the read-only system volume, so it cannot change while the
system runs. `tmpfs` covers `/tmp`, `/run` and volatile logs.

The `user` and `apps` volumes are the primary backup and restore targets; the
`state` volume is also backed up (accounts, secrets) but is never exposed.

## The system database

The system databases (`accounts.sqlite`, `platform.sqlite`,
`preferences.sqlite`, `files.sqlite`) and the secret store live on the `state`
volume only.

**Not reachable.** The `state` volume is never mounted, symlinked or bind-mounted
into the user- or app-visible path namespace. Only the platform service mounts it,
owner-only (`0700`). The path/grant policy denies every access and apps never
receive a handle into it. Field- and process-level encryption protect the values.

Sensitive column values (personal file content) are additionally sealed per row
with AES-256-GCM under the OS key provider, bound to the owning row. A deployment
without a TPM key stores them as plaintext and logs that encryption is disabled;
the `encrypted` column lets sealed and legacy plaintext rows coexist.

**A/B safe.** Both slots share the same `state` volume. Every database records
its schema version in `PRAGMA user_version`; on startup the platform stamps a
fresh (or pre-versioning) database and refuses to run against one written by a
newer binary (`verify_schema`, `SCHEMA_VERSION`). A newer slot migrates in a
transaction and bumps the version; an older slot then refuses to start instead of
corrupting the database.

**Cleanly synchronised.** Only one platform service may write at a time. Before a
slot switch or update the service checkpoints WAL and `fsync`s. Backups use a
consistent snapshot (the SQLite online backup API, `backup_database`), never a
live file copy. `checkpoint_and_sync` flushes and `fsync`s a database in place;
`rumahl-platform-service backup DESTINATION` schema-checks every state database
and snapshots each one into an owner-only (`0700`) directory.

## Capacity and free-space checks

The UEFI image ships with a 20 GiB `rumahl-data` partition. At boot
`rumahl-grow-data.service` expands the last data partition and its ext4
filesystem automatically when the disk is larger than the image. Storage
settings and system warnings measure the real data volume (`/var`), and a
persistent shell warning appears at 75 % and 90 % usage. Before downloading or
installing system updates and before installing or updating apps, the OS
checks the available space on the data volume, keeps a safety reserve and
rejects the action with a translated `storage-full` error instead of failing
mid-write.

## Updates

Updates write the inactive system slot; the shared data volumes are untouched.
The bootloader selects the active slot. Because the data schema is versioned and
migrated explicitly, an older slot can detect an incompatible database and refuse
to run instead of corrupting it. Signed updates, boot verification and rollback
policy are separate milestones.

### Update execution boundary

Implemented now.

- The `state`, `user` and `apps` volumes are separate from the system slot, so an
  update can replace the OS without touching them.
- Every database records `PRAGMA user_version` (`SCHEMA_VERSION`); `verify_schema`
  stamps fresh databases and refuses one written by a newer binary. A newer slot
  migrates in a transaction and bumps the version; an older slot then refuses to
  start.
- `checkpoint_and_sync` and `backup_state` produce a consistent, durable snapshot
  and are the supported way to preserve data before a switch.
- The UEFI image has two read-only root slots (`root_a`, `root_b`), two kernel
  files on the boot partition (`bzImage-a`, `bzImage-b`) and a GRUB environment
  block (`pending`, `fallback`, `tries`) that implements boot counting and
  automatic fallback.
- `rumahl-system-update` verifies an Ed25519-signed `rumahl-update-*.tar.zst`
  bundle (manifest, payload sizes and SHA-256 digests, architecture, release
  version, minimum installed version and schema range), writes the inactive
  root slot and kernel, snapshots the state databases with
  `rumahl-platform-service backup-databases`, and arms the GRUB environment.
- A successful platform start confirms the slot and marks it good. If the new
  slot fails before confirmation, GRUB falls back after the boot attempts or the
  watchdog unit rolls back; the early boot service restores the pre-update
  database snapshot with `restore-databases` before the previous platform
  binary opens them. Manual rollback uses the same snapshot and slot pair.
- The update center offers the newest patch on the current minor line, the
  newest release on the current major line and the newest overall release, so
  current-version patches remain available after a new major release and the
  administrator chooses which line to install.
- Applying a system update never reboots the device on its own. The update
  center shows an explicit "Restart rumahl OS" action once the inactive slot is
  armed; the frontend hands over to the restart screen, polls until the OS is
  healthy again, and then returns. Setup likewise completes without an
  automatic reboot and offers a separate restart button.
- Bundle extraction streams `zstd -dc` into `tar` instead of writing an
  uncompressed intermediate archive, validates the signed manifest and
  signature files before trusting payloads, and checks free storage up front so
  a full data volume is reported as `storage-full` rather than as a corrupt
  bundle. Update failures carry a code and detail through the host broker to
  the update center, where they are shown with a readable explanation.
- Sequential updates are persisted across reboots in
  `/var/lib/rumahl/system-updates-chain.json`. With the setting enabled, the
  platform installs the lowest newer release on the channel up to the selected
  target one reboot at a time, so devices that are several versions behind
  pass through every required intermediate bundle, schema migration and boot
  confirmation automatically. Changing channel, disabling the setting, manual
  rollback or an apply failure clears the chain.
- Tag releases are automated in `.github/workflows/image-build.yml`: a `v*` tag
  builds the UEFI image with the `RUMAHL_UPDATE_SIGNING_KEY` secret, bakes the
  derived public trust store, generates the signed
  `rumahl-update-<version>.tar.zst`, compresses the disk image as
  `rumahl-os-<version>-x86_64.img.zst`, and publishes a GitHub Release. The
  release body (annotated tag message, `RELEASE_NOTES.md` fallback, then commit
  message) is what the update center displays as release notes. `build.sh
  --update-key` can produce the same signed bundle locally or on a build server.

### Development update server

Development images may be built with one fixed private update source:

```sh
platform-buildroot/image/build.sh --update-server http://192.168.2.8:3400 ...
```

`stage.py` accepts only `http`/`https` URLs with a literal private IP address
(RFC1918, loopback, link-local or IPv6 ULA) and rejects hostnames, public IPs,
credentials, paths, queries and fragments. The normalized URL is baked into the
read-only `/etc/rumahl/update-server` file; it is never configurable from the
UI or an environment variable. An image built with this file keeps system
updates enabled even when its channel is `dev` or the binary is a debug build;
without the file, development images remain disabled.

The update client then queries `<server>/releases.json` using the same
release-shaped document as the stable index and resolves every asset URL
against the server. Asset URLs must stay on the same baked private origin; a
release pointing at another host or a public address is rejected before any
download starts. `scripts/rumahl-dev-update-server.py --directory updates
--port 3400` serves `releases.json` and `/bundles/<name>` directly from a
directory, rescans on every request, and includes each bundle's SHA-256 digest.
New signed `rumahl-update-*.tar.zst` bundles appear immediately without a
server restart or device reflash. The bundle signature is still verified by
`/usr/lib/rumahl/system-update` against the baked update trust store.

### Install and storage reliability

- App storage measurement uses the privileged `app-storage-usage` host-broker
  operation for `/apps`: it walks metadata without opening files, does not
  follow symlinks and has bounded depth/inode limits, so container-owned
  `0700`/`0600` trees are measurable without granting the platform service
  broad file access.
- Device identity is persisted in `/var/lib/rumahl/linux-auth/etc/machine-id`
  and `/var/lib/rumahl-host/machine-id` before the `/etc` overlay is mounted.
  Network profiles pin a persisted DHCPv4 client identifier
  (`/var/lib/rumahl-host/dhcp-client-id`) and request the previous IPv4 lease;
  physical NIC MAC addresses are left untouched.
- Package import validates upload structure up front and decodes/stages package
  bytes on the background operation thread, so the HTTP operation snapshot is
  returned promptly.
- `AppIcon` resolves the real Store artwork from the persistent icon cache for
  every surface (updates, activity log, activity manager, settings and app
  lists), and AppCatalog hydrates missing installed-app icons from all enabled
  store sources. Store operations and update checks also refresh that cache,
  so no fake initial-letter icon is shown for installed apps.

Still hardening work (separate from this execution path): Secure Boot signing
of the kernel/bootloader, TPM PCR binding of update keys and policy, and
power-loss fault injection across every filesystem snapshot step.

The contract remains narrow: update execution must (1) never touch the data
volumes while writing a slot, (2) take a database snapshot before the first
schema migration in a new slot, and (3) treat a `verify_schema` refusal as a
failed update to roll back, never as corruption to force through.

## Development image (approximation)

The QEMU development image has a single read-only system disk and a single
persistent data disk. It approximates dedicated volumes with bind mounts:
`/var/user` to `/user` and `/var/apps` to `/apps`, while `/var/lib/rumahl` holds
the state. The product image splits these into dedicated volumes.

## Related

- [Filesystem layout](filesystem-layout.md)
- [App databases](app-databases.md)
- [Secret store](secret-store.md)
