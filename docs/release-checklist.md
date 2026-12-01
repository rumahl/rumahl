# Release checklist

Status of the rumahl OS + store release. `[x]` is done in the repository,
`[ ]` still needs work or evidence. A public release needs every P0 item.

## P0 — release blockers

### Repository and storefront

- [ ] `rumahl/rumahl` (OS) is public and the release repository is reachable
      anonymously; system updates fetch it without credentials.
- [ ] `rumahl/apps` and `rumahl/store.rumahl.com` are pushed to the `rumahl`
      organization.
- [ ] The storefront is deployed behind `store.rumahl.com` and
      `GET /api/health` reports `catalogConfigured: true`.
- [ ] `GET /api/catalog` serves the generated catalog and at least one signed
      app; the OS Store shows it without a local source.
- [ ] The GitHub App (`rumahlos[bot]`), deploy keys, organization secrets and
      branch rulesets are configured; no personal PAT owns releases.
- [x] The storefront and apps workflows exist (validation, updater, catalog
      bot, health, lint, stale, merge command).
- [ ] The `rumahlos` GitHub App is created and installed; the app repositories
      use the release template in `apps/docs/app-release-workflow.yml`.

### OS image and updates

- [x] The official publisher keys are the default package trust store.
- [x] `RUMAHL_OS_VERSION` is written into the image from the build/tag.
- [x] A tag build produces `rumahl-os-<version>.img.zst`, `SHA256SUMS` and a
      GitHub release with install notes.
- [x] Release images without `/usr/lib/rumahl/system-update` report system
      updates as **unsupported** instead of offering a broken install.
- [ ] **System update helper**: `/usr/lib/rumahl/system-update` is not shipped.
      Either implement the privileged updater (A/B or safe reflash with
      rollback) or declare this release **reflash-only** and keep updates
      disabled.
- [ ] A/B root slots, bootloader switch and rollback are not implemented. A
      failed update must never brick the device; do not advertise OTA before
      this exists.
- [ ] Release image is signed (detached signature/minisign) and the updater
      verifies it before applying. GitHub TLS + SHA-256 alone trusts GitHub,
      not rumahl.
- [ ] Boot chain: Secure Boot is disabled; GRUB/kernel are unsigned. Document
      this and decide whether v1 accepts it.

### Security

- [ ] **Default inbound firewall** (nftables) is missing. The device exposes
      HTTPS, app ports, mDNS and DHCP; Docker publishes ports outside a naive
      userland firewall. Define the policy before connecting it to an untrusted
      network.
- [ ] Data disk is not encrypted at rest. Decide whether v1 accepts this and
      document the physical-security requirement.
- [ ] Package signing, the trust store, admin gates, audit log and the
      network-config broker are in place; run a focused security review of the
      new privileged paths (host-config network, recovery host actions, lock
      reauthentication).
- [ ] No private signing key in CI, Actions, the bot account or the store
      image; verify the signing machine and rotation procedure.
- [ ] Container images are digest-pinned and verified through the signed
      manifest; record the review/SBOM policy for store apps.

### Acceptance and data safety

- [ ] Run the updated
      [`real-hardware-acceptance.md`](architecture/real-hardware-acceptance.md)
      on a physical UEFI mini-PC: web setup, DHCP fallback, static IP, NTP,
      store install, lock/power, reboot and power loss.
- [ ] Test **backup and restore** through `/recovery`; verify account and app
      data after a restore.
- [ ] Verify a flash with `platform-buildroot/image/flash.sh --grow` uses the
      full data disk.
- [ ] Test a **failed update / failed boot** recovery path (reflash and data
      disk retention).

### Legal and content

- [ ] Store website: **Impressum** and **Datenschutzerklärung** for the public
      domain and hosting/CDN logs are linked in the footer (added); review that
      the policy covers the store subdomain, Cloudflare logs and the saved
      install target.
- [ ] App listings: add and review `license`, source and trademark/icon
      attribution; confirm the right to use icons/screenshots.
- [ ] Store terms, submission policy, removal/security policy and liability
      note for third-party apps.
- [ ] Re-run REUSE/third-party license compliance for the image, store and app
      catalog.

### Documentation

- [ ] User guide: flash/install, setup, network, store, updates (reflash-only
      note), lock/power, recovery, backup.
- [ ] Admin guide: users, roles, policies, audit, network changes, updates.
- [ ] Release notes and support/security contact for the release.
- [x] Stale real-hardware and system-update docs updated for web setup,
      official trust store, NTP and the unsupported updater state.

## P1 — important, can follow shortly after

- [ ] Wi-Fi setup in the web wizard (currently first-boot env or `iwctl`).
- [ ] Automatic data-partition growth on first boot if the image was written
      without `flash.sh --grow`.
- [ ] Installer media / recovery USB instead of raw `dd`.
- [ ] Secure Boot signing and TPM PCR policy.
- [ ] Per-app update E2E: signed newer version, store update, rollback on
      failure.
- [ ] Storage/usage page for `/var`, `/home`, `/apps` and container images.
- [ ] Language/timezone selection (the shell follows the account locale; the
      system timezone is UTC).
- [ ] Store catalog rollback/restore procedure (previous `store.json`).
- [ ] Rate limits/quotas for app image pulls and store downloads.
- [ ] Accessibility and low-end hardware performance pass.

## P2 — later

- [ ] A/B OTA with signed bundles and automatic rollback.
- [ ] Encrypted data disk with TPM unlock.
- [ ] Multi-architecture images and more boards.
- [ ] Telemetry-free crash reporting/opt-in diagnostics.
- [ ] Remote management (explicitly opt-in).

## Evidence to archive with the release

- Source commit, image SHA-256 and signature, shell build ID, catalog commit,
  store deployment commit (Vercel).
- Real-hardware acceptance record (device, UEFI version, TPM present).
- Store health run and app install record.
- Backup/restore and failed-update test record.
