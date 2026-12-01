# System updates

rumahl OS updates itself from the fixed repository
[`github.com/rumahl/rumahl`](https://github.com/rumahl/rumahl). The release
source is compiled in; there is no configurable URL.

## Channels

Releases are classified from the GitHub release metadata:

| Channel | Selection                                   |
| ------- | ------------------------------------------- |
| stable  | not a pre-release (and no `-beta`/`-rc` tag) |
| beta    | pre-releases and `-beta` / `-rc` tags       |

The channel is a device setting (`stable` by default). `ruc`-style tags are
treated as beta so every pre-release stays opt-in.

## Check and download

- `GET /api/v1/shell/system-updates` returns the installed version, channel,
  the selected update, and the download state. A stale check (older than one
  hour) is started in the background.
- The platform fetches the release list itself (fixed origin, bounded size) and
  picks the newest release of the channel that is newer than the installed
  version.
- With **automatic downloads** enabled, stable releases are downloaded in the
  background to `<state>/system-updates/`. A release `digest` (`sha256:…`) is
  verified after the download; artifacts without a digest are still downloaded
  but not treated as verified by the installer.
- Without automatic downloads, or for beta releases, the shell only shows a
  notification that opens **Settings → System**.

## Installing

`POST /api/v1/shell/system-updates/install` applies a downloaded bundle:

- requires an administrator account,
- requires a fully downloaded bundle,
- asks the root host-config broker to run
  `/usr/lib/rumahl/system-update apply <bundle>`; the platform never writes a
  partition itself and the broker only accepts a `.tar.zst` path inside the
  platform's download directory.

### Bundle

The release asset is `rumahl-update-<version>.tar.zst`, a zstd-compressed tar
with exactly three members:

```
manifest.json   format version, version, key id, payload sizes and SHA-256
rootfs.ext4     the slot filesystem
bzImage         the matching kernel
```

Only this bundle is an in-place update. The full disk image
(`rumahl-os-<version>.img.zst`) is a reflash artifact; a release without the
bundle offers no update.

### Signature

The manifest carries an Ed25519 signature over the canonical string

```
rumahl-update-v1
<version>
<rootfs sha256>
<kernel sha256>
<key id>
```

and is verified against `/etc/rumahl/system-update-keys.json`. An unsigned,
unknown-key or tampered bundle is rejected before any write. The private key
never reaches CI: the release workflow builds the bundle as
`rumahl-update-<version>.tar.zst.unsigned`, and a maintainer signs it offline
with `scripts/sign-system-update.sh` before attaching it to the release.

### A/B slots

The GPT image has two 1536 MiB root slots and one kernel per slot on the ESP:

```
1  ESP       512 MiB, fixed partition UUID, contains GRUB, grubenv, bzImage-a/b
2  root A    1536 MiB
3  root B    1536 MiB
4  data      rest, ext4 label rumahl-data
```

The updater writes the new rootfs and kernel into the inactive slot, sets
`next_entry` in the GRUB environment block, and clears `boot_ok`. GRUB boots the
new slot once and, if `rumahl-boot-ok.service` has not marked the boot as
successful by the second start, switches `next_entry` back to the previous slot.
The running slot is never modified; a failed write or a boot loop only damages
the new slot.

`GET /api/v1/shell/system-updates` includes a `system` object with the active
and next slot, the boot marker and the rollback state. The settings page
disables install when the broker reports no A/B layout.

### Limits

- The update writes the whole root filesystem; it is not a delta update.
- The data partition, accounts and app data are untouched.
- The signature covers the boot payloads, not the GitHub TLS session. The
  artifact digest from the release API is still checked after download.
- Hardware rollback has not been exercised in this workspace. Run the A/B items
  in [`real-hardware-acceptance.md`](real-hardware-acceptance.md) before
  treating OTA as production-ready.

## Development builds

Internal development builds never contact the repository:

- debug builds (`cfg!(debug_assertions)`, i.e. `cargo run` / the dev server) and
- builds started with `RUMAHL_OS_CHANNEL=dev`

report `disabled: "development"` and reject every update action with `501`.
The settings page explains this instead of showing controls.

## Version and channel of the running image

The image build sets `RUMAHL_OS_VERSION` (falls back to the crate version) and
optionally `RUMAHL_OS_CHANNEL`.
