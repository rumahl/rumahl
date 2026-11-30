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

`POST /api/v1/shell/system-updates/install` applies a downloaded artifact:

- requires an administrator account,
- requires a fully downloaded artifact,
- calls the image updater shipped by the release image:

  ```
  /usr/lib/rumahl/system-update apply <artifact>
  ```

  The helper can be overridden with `RUMAHL_SYSTEM_UPDATE_HELPER` (path). The
  helper performs the A/B switch or equivalent and may reboot the device.
  **The helper is not part of the current development image.** A release image
  without it reports `unsupported` and hides every update control instead of
  offering an install that can only fail. The A/B slots and rollback policy are
  still open work; until they exist, a release must not advertise OTA updates.

## Development builds

Internal development builds never contact the repository:

- debug builds (`cfg!(debug_assertions)`, i.e. `cargo run` / the dev server) and
- builds started with `RUMAHL_OS_CHANNEL=dev`

report `disabled: "development"` and reject every update action with `501`.
The settings page explains this instead of showing controls.

## Version and channel of the running image

The image build sets `RUMAHL_OS_VERSION` (falls back to the crate version) and
optionally `RUMAHL_OS_CHANNEL`.
