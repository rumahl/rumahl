# Release checklist

Status of the rumahl OS + store release. `[x]` is done in the repository,
`[ ]` still needs work or evidence. A public release needs every P0 item.

## P0 — release blockers

### Repository and storefront

- [x] `rumahl/rumahl` (OS) is public and the release repository is reachable
      anonymously; system updates fetch it without credentials.
- [x] `rumahl/apps` and `rumahl/store.rumahl.com` are pushed to the `rumahl`
      organization.
- [x] The storefront is deployed behind `store.rumahl.com` and
      `GET /api/health` reports `catalogConfigured: true`.
- [x] `GET /api/catalog` serves the generated catalog and at least one signed
      app; the OS Store shows it without a local source.
- [x] The GitHub App (`rumahl-catalog[bot]`), organization secrets and the
      catalog/curated signing keys are configured; no personal PAT owns
      releases. `RELEASE_BOT_*` remains a fallback for the older App name.
- [x] The storefront and apps workflows exist (validation, updater, catalog
      bot, health, lint, stale, merge command).
- [ ] The app repositories use the release template in
      `apps/docs/app-release-workflow.yml` and the App is installed on them;
      branch rulesets are verified.

### OS image and updates

- [x] The image boots to the web setup and the shell. This is the bootability
      claim; the acceptance items below still cover install, update, rollback
      and recovery.
- [x] The official publisher keys are the default package trust store.
- [x] `RUMAHL_OS_VERSION` is written into the image from the build/tag.
- [x] A tag build produces `rumahl-os-<version>.img.zst`, `SHA256SUMS` and a
      GitHub release with install notes.
- [x] Release images without `/usr/lib/rumahl/system-update` report system
      updates as **unsupported** instead of offering a broken install.
- [x] **System update helper**: `/usr/lib/rumahl/system-update` is built and
      shipped; it verifies the bundle signature and writes the inactive slot.
- [x] A/B root slots, per-slot kernels, GRUB env switch and an automatic
      rollback after two unsuccessful starts. The platform reports the slot
      state and refuses installs when the broker sees no A/B layout.
- [x] Signed store trust metadata: root of trust in the image, root-signed
      publisher keys/revocations, runtime merge and anti-rollback on the device.
      A new publisher key no longer needs an OS image.
- [x] Unsigned packages: allowed with an explicit install consent and marked
      in the catalog; OS updates remain signature-only.
- [x] Catalog signing: `store.sig.json` over the exact bytes, monotonic
      `catalogVersion`, 30-day expiry, weekly renewal, verification in the
      fetch bridge and scheduler. Community sources stay unverified.
- [ ] The release workflow produces the bundle as `*.tar.zst.unsigned`; a
      maintainer must sign it offline with `scripts/sign-system-update.sh`
      before the asset is installable.
- [ ] A/B rollback has not been exercised on physical hardware. Run the
      acceptance items before advertising OTA.
- [ ] Boot chain: Secure Boot signing exists as an opt-in build step
      (`sign-secure-boot.sh`); the default image is unsigned and must boot with
      Secure Boot disabled. Kernel-signature enforcement is not enabled.

### Security

- [x] Default inbound firewall (nftables): default drop for new connections,
      with loopback, established/related, ICMP, DHCP, mDNS, HTTPS and the
      per-installation app host ports (set updated by `rumahl-host-config`).
      Container ports are published on `127.0.0.1` only; LAN access goes through
      the authenticated nginx app host. Re-verify on real hardware.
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
- [x] Private security contact: `SECURITY.md` and the disclosure path.
- [ ] Release notes and a support contact for the release.
- [x] Stale real-hardware and system-update docs updated for web setup,
      official trust store, NTP and the unsupported updater state.

## P1 — important, can follow shortly after

- [x] Wi-Fi setup in the web wizard and in Settings → System → Network
      (scan, join, disconnect; iwd profile written by the host broker).
- [ ] Automatic data-partition growth on first boot if the image was written
      without `flash.sh --grow`.
- [x] Browser installer that writes the running image to a disk (GPT with
      A/B slots, ESP, data partition) from the setup wizard. Media creation
      still uses `flash.sh`; the installer runs from that medium.
- [~] Secure Boot signing is an opt-in build step; the default image stays
      unsigned. TPM PCR policy is still open.
- [ ] Per-app update E2E: signed newer version, store update, rollback on
      failure.
- [x] Storage/usage page for `/var`, `/home`, `/apps` and container images
      (Settings → System; root-owned image/state sizes come from the broker).
- [ ] Language/timezone selection (the shell follows the account locale; the
      system timezone is UTC).
- [ ] Store catalog rollback/restore procedure (previous `store.json`).
- [ ] Rate limits/quotas for app image pulls and store downloads.
- [ ] Accessibility and low-end hardware performance pass.

## P2 — later

- [x] A/B OTA with signed bundles and automatic rollback (code and image
      layout; hardware acceptance pending).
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
