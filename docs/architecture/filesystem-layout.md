# Filesystem layout

rumahl OS uses real host paths and defines a small, protected top-level layout
instead of an abstract path namespace.

| Path | Purpose | Protection |
| --- | --- | --- |
| `/system` | Protected system tree: rumahl system services and the admin home. | Mode `0755`, read-only at runtime. |
| `/system/root` | Admin home; replaces the classic `/root`. | Mode `0700`. |
| `/apps/<appId>` | Installed application storage, one directory per app id. | Separated per app. |
| `/user/<user>` | User home with the standard subdirectories (`desktop`, `Documents`, …). | Owner-only. |

`/root` deliberately does not exist; `/system/root` takes its place.

Every account gets these standard subdirectories under its home:

`desktop`, `Documents`, `Downloads`, `Music`, `Pictures`, `Shared`, `Templates`,
`Videos`. The desktop is the real `/user/<user>/Desktop` folder. `Shared` is a
symlink to the OS-wide `/user/shared/` directory, replacing the old `Public`
folder. The Files UI presents `desktop` as Desktop, `Downloads` as Download and
`Shared` as Shared.

The canonical roots are defined once in Rust (`FilesystemLayout` in
`rumahl-platform-buildroot`), so services and, later, the shell and apps agree on
the same names.

## Read-only system, writable data

The system disk is read-only, so `/system` (including `/system/root`) cannot
change while the system is running. Persistent, writable state lives on the
separate data disk mounted at `/var`. `/user` and `/apps` are stable global
names for writable storage and are backed by the data disk.

## Customization

The roots are fixed for the first milestone. Buildroot will expose them as
configuration so an image can relocate `/system`, `/apps` and `/user`.

## Status

- The image (`platform-buildroot/image/board/qemu/post-build.sh`) removes `/root`
  and creates `/system` with mode `0755` and `/system/root` with mode `0700`.
  Files → System exposes read-only views of `/etc` and `/usr` in addition to
  the protected tree; `/system/root` stays hidden.
- The platform service gives every installed app its own directory under the
  apps root (`RUMAHL_APPS_ROOT`, default `/apps`; dev/test override) and creates
  it owner-only (`0700`) on install. `GET /api/v1/shell/apps/{id}/data` exposes a
  read-only listing and file view of that directory.
- The data disk stores the user tree under `/var/user` and binds it to `/user`;
  `rumahl-data-dirs.service` prepares the data directories before those mounts
  and moves an older `/var/home` tree into `/var/user`. `/var/user` is mode
  `2771` (group-writable for the platform service, world-traversable) so Linux
  console-login users can enter their home directories. Homes are owned by the
  Linux account and carry POSIX ACLs granting the platform service equal access
  (with default ACLs on every home directory; the kernel enables
  `CONFIG_EXT4_FS_POSIX_ACL` for the ext4 data volume), so both the browser Files app
  and console Linux login can edit the same files without exposing them to
  other accounts. `/apps` stays group-only. The
  platform service provisions every account's `/user/<username>` home and its
  standard directories, including the real lowercase `desktop` folder.
  Renaming an account in the web administration moves its home directory to
  the new name.
- Linux console login credentials live on the data disk as well:
  `/var/lib/rumahl/linux-auth/{passwd,shadow,group}` are initialized from the
  read-only image at boot, updated from `/var/lib/rumahl/linux-login.tsv`
  (SHA-512 crypt verifier for the account created during setup) and bind-mounted
  over `/etc/passwd`, `/etc/shadow` and `/etc/group` before `getty` starts.
  `/etc` itself stays read-only.
- Managed wired network profiles live on the data disk under
  `/var/lib/rumahl-host/network/10-rumahl-*.network`; `rumahl-network-config.service`
  copies them into `/run/systemd/network/` before `systemd-networkd` starts and
  `rumahl-host-config` mirrors each change there immediately. `/etc/systemd/network`
  remains read-only with the image defaults.

## App data access

An app's data directory is addressed as `<appsRoot>/<appId>`. Reading it is
owner-scoped and requires advanced mode or above (`can_browse_system_files`);
the path walk rejects `..`, absolute paths, symlinks and escapes with `openat`
plus `O_NOFOLLOW`, and caps listings and file previews. Apps receive their own
directory on install; how a running app writes there (container volume or
runtime sandbox) is a separate milestone.

## Data volume size and growth

The UEFI image ships with a 20 GiB persistent `rumahl-data` partition for app
images, app data and user homes. At every boot `rumahl-grow-data.service` runs
before `/var` is mounted, expands the last `rumahl-data` partition to the end
of its disk when the device is larger, and grows the ext4 filesystem online
before use. Reflashing the image onto a larger disk therefore needs no manual
partitioning step.
