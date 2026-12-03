# Project status

**rumahl OS is bootable.** The current image reaches the web setup and the
shell. The open hardware items below are about the full install, update,
rollback and recovery flows, not about whether the image starts.

_Last updated: 2026-12-02._

## Works today

### System

- Buildroot image with A/B root slots, per-slot kernels, a GRUB switch and
  automatic rollback after two unsuccessful starts.
- Browser installer and a `flash.sh` media writer; GPT with ESP, A/B slots and
  a separate data partition.
- Default-deny inbound nftables firewall with per-app host ports and scoped
  container egress sets.
- Web setup for accounts, DHCP/static networking, Wi-Fi and NTP; lock, power
  actions and recovery.
- Settings → System storage page: system/account/app filesystems plus
  container-image, platform-state and update-directory sizes.
- Secure Boot signing exists as an opt-in build step; the default image is
  unsigned.

### Platform

- Local accounts and an OIDC provider, sessions, roles, policies and an audit
  log.
- App runtimes: static web, container (digest-pinned images) and policy-gated
  native.
- Per-installation data directories, storage quotas, field-encrypted personal
  files and consistent SQLite backups.
- Capability-gated bridge: notifications, window controls, theme, settings,
  brokered network (public/private/local scopes), weather warnings, personal
  files, capabilities, pets, clipboard, app list and own storage usage.
- Store trust on the device: signed catalog, root-signed trust metadata,
  publisher/catalog key rotation without an OS image, and unsigned packages
  only with explicit install consent.

### Store and ecosystem

- `store.rumahl.com` is live; `/api/health` reports a configured catalog and
  `/api/catalog` serves the signed catalog.
- `rumahl/apps` runs the submission bot, maintainer merge command, signed
  catalog build, curated CI signing, developer GitHub verification and store
  health checks.
- The `rumahl-catalog[bot]` GitHub App authors catalog commits and posts the
  bot reports.

## Not verified on hardware yet

- Full install and flash on a physical UEFI device.
- A/B update, rollback, power loss and a failed boot.
- Firewall and scoped container egress on a real network.
- Secure Boot signing and a boot with signature enforcement.
- Backup and restore, including data retention after reflash.

## Still missing for a public release

### P0

- **Signed system-update bundle:** the release workflow produces
  `*.tar.zst.unsigned`; a maintainer must sign it offline before publishing.
- **Data-disk encryption:** not implemented. Decide whether v1 accepts this and
  document the physical-security requirement.
- **Security review:** privileged paths (host-config network, recovery host
  actions, lock reauthentication, signing and key rotation).
- **Per-app update E2E:** signed newer version, store update and rollback on a
  failed update.
- **Legal and content:** Impressum/Datenschutz review for the store domain,
  store terms/submission/removal policy, app license/icon attribution, REUSE
  compliance.
- **Documentation:** user guide (flash, setup, network, store, updates,
  recovery, backup), admin guide (users, roles, policies, audit, updates) and
  release notes. The private security contact is in `SECURITY.md`; a support
  contact is still open.
- **Secure Boot:** default story and TPM PCR policy.

### P1 / P2

- Automatic data-partition growth on first boot.
- Language and timezone selection (the shell follows the account locale; the
  system timezone is UTC).
- Catalog rollback/restore and rate limits/quotas for downloads and image
  pulls.
- Accessibility and low-end hardware performance pass.
- Themes: authoring, packages, install and signing (the catalog currently has
  no shipped theme).
- Store update channels, app bundles and a publishing CLI.
- Model C: verified independent publishers and a publisher registry.
- Multi-architecture images/more boards, encrypted data disk with TPM unlock,
  opt-in diagnostics and remote management.

## Intentionally not planned

- `com.rumahl.os.background` and event-subscription permissions. Existing
  always-on apps and manifest event subscriptions would need a migration; the
  current lifecycle and event contract stays as it is.

## Evidence to keep with a release

Source commit, image SHA-256 and signature, shell build ID, catalog commit,
store deployment commit, real-hardware acceptance record, store health run,
app install record, and backup/restore and failed-update records.

See [`docs/release-checklist.md`](docs/release-checklist.md) for the detailed
checklist and [`docs/architecture/real-hardware-acceptance.md`](docs/architecture/real-hardware-acceptance.md)
for the hardware test procedure.
