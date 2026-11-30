# File storage unification (design proposal)

Status: option A is implemented. Phases 0–3 are in the tree; the SQLite store is
kept read-only as rollback until a later release retires it. Working document —
not committed to the repo per the current documentation policy.

## Problem

rumahl has two user file spaces:

1. **Personal store** — `PersonalFiles` over SQLite (`files.sqlite`), content
   encrypted per file with a TPM-sealed key, addressed by opaque 32-hex ids.
   Backs the Files app's personal locations, the desktop, the editor and the
   files grants (`rumahl.files.*` resources are these ids).
2. **Home directory** — `/home/<user>` on the real filesystem, browsable and
   writable through the host-files API (advanced home area, editor save).

Both are correct in isolation, but an OS should not have two homes. Files in
the store are invisible to other tools; files in the home are invisible to the
store's features (desktop, grants, per-file encryption). Backups, quotas and
permissions would otherwise have to be built twice.

## Options

### A. Home backs the store (recommended)

The real filesystem becomes the source of truth for user documents; the
personal-files API becomes a *view* over the home.

- Files stay ordinary files: `ls`, editors, `rsync`, backup tools and other
  apps see them.
- Encryption moves to the home volume (full-disk or per-home encryption), which
  is the standard OS answer, instead of per-file DB encryption.
- Grants keep working: the resource key becomes a stable *path id* instead of a
  row id.
- Quotas become filesystem/home quotas instead of app-level bookkeeping.

Costs: `PersonalFiles` must be re-implemented over paths; the HTTP/AI clients
lose row ids (needs a stable id scheme); grants recorded against old ids need a
migration map; the SQLite store must be exported and then retired.

### B. Store backs the home

`/home/<user>` becomes a virtual view over the SQLite store (FUSE or a service
layer). Rejected: every external tool would need rumahl running, and the OS
would still not behave like an OS.

## Migration phases (option A)

**Phase 0 — stable ids.** Introduce a path-id scheme: id = first 16 bytes of
SHA-256 of the home-relative path, hex (32 chars, matches the current id shape).
Collisions are detected and refuse the write. The Store and the new backend
share this id for the same path.

**Phase 1 — home-backed `PersonalFiles`.** New implementation
(`HomePersonalFiles`) with the same trait, rooted at `/home/<user>`:

- `list/list_page` map a parent id to a directory; `"root"` is the home.
- `create/read/write/relocate/delete` validate names and never follow symlinks;
  deletion stays non-recursive.
- File contents are ordinary files (0600); no per-file encryption.
- Behavior tests mirror the SQLite implementation (same contract, same errors).

**Phase 2 — data migration.** Implemented as `rumahl-platform-service
migrate-files` (`platform-service/src/file_migration.rs`):

1. Read every store row of the account, decrypt with the existing key provider.
2. Write each file to `/home/<user>/<relative path>` (create parents, 0600),
   skipping existing entries and reporting them instead of overwriting. The
   standard folders created at provisioning (`Documents`, `Downloads`, …) are
   the normal merge target, not a conflict.
3. Record a `files-migrated` maintenance audit event and keep the store
   untouched, so it stays the rollback.
4. Re-point grants: file resources are mapped from old row ids to the home ids
   recorded during the copy. A resource that is neither a mapped store id nor a
   file that resolves in the issuing user's home drops the whole grant (fail
   closed), never widens it. Re-running keeps already-mapped grants.

The command prints accounts, skipped accounts (no home), files, created
folders, kept entries, remapped grants and dropped grants.

**Phase 3 — switch and retire.** Implemented: `serve` opens
`HomePersonalFiles` over `/home` (or `RUMAHL_HOME_ROOT`) with the id index at
`<state>/files-index.sqlite`, which is schema-checked at startup and part of
`backup`. Because the data volume is not assumed to be encrypted, content stays
sealed per file when a TPM key provider is configured. `backup` copies each
account's home into `<destination>/home`, symlink-safe and owner-only, so the
switch does not silently drop user files from backups. The SQLite store remains
in the backup set and read-only for one release; afterwards the store tables and
the per-file key material are removed by a schema migration.

## Invariants that must hold at every step

- Missing permission denies, exactly as today: the grant check is unchanged,
  only the resource key scheme maps.
- A migration never widens a grant: unresolved resources drop the grant.
- No data loss without a copy: export writes a sidecar report and never
  overwrites existing files.
- Backups: the existing SQLite backup/restore covers the store until phase 3;
  from phase 1 on, the home volume is part of the backup set (already true for
  the host-files feature).
- Rollback: phase 2 keeps the store intact and read-only; reverting means
  pointing the service back at it.

## Decisions taken

1. Encryption: the in-tree data volume is plain ext4, so home content stays
   sealed per file (AES-256-GCM, one context per account and id) while a key
   provider is configured. Plain files written by other tools stay readable.
2. Grants: old grants are mapped where the file migrated or already exists in
   the home; anything unresolvable is dropped (fail closed).
3. Ids survive renames through rumahl because the id index is updated on
   `relocate`; files created outside rumahl get their derived id on first list.
4. Backups now cover both the index database and the account homes; app data
   quotas stay app-level and are unaffected.
