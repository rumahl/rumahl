# Store trust metadata

The device must accept new publisher keys and revocations without a new OS
image. It does that with a small root of trust in the image and a root-signed
trust document fetched from the official store.

## Documents

| Document | Location | Signed by | Purpose |
| --- | --- | --- | --- |
| Root keys | `/etc/rumahl/store-root-keys.json` (image) and `trust/root-keys.json` (apps repo) | — | Offline root public keys |
| Trust metadata | `trust/store-trust.json`, served at `https://store.rumahl.com/api/trust` | Root key | Publisher keys, catalog keys, revocations, version, expiry |
| Signature | `trust/store-trust.sig.json`, served at `/api/trust-signature` | — | Ed25519 signature over the exact metadata bytes |

The metadata format:

```json
{
  "formatVersion": 1,
  "version": 2,
  "expires": "2027-12-31T23:59:59Z",
  "catalogKeys": [{ "keyId": "rumahl-catalog-2026-1", "publicKey": "…" }],
  "publisherKeys": [
    { "keyId": "rumahl-apps-2026-2", "publisherId": "com.rumahl", "publicKey": "…" }
  ],
  "revokedKeys": [],
  "revokedPublishers": []
}
```

The signature envelope names the root key and carries the Ed25519 signature over
the raw metadata bytes. `trust/trust-store.json` (used by CI and the catalog
validator) must stay identical to `publisherKeys`; `scripts/verify-store-trust.mjs`
enforces that.

## Device flow

`platform-web/src/store_trust.rs` runs after startup and every six hours:

1. fetch metadata and signature from the fixed official store endpoints
   (`RUMAHL_STORE_TRUST_URL` / `RUMAHL_STORE_TRUST_SIGNATURE_URL` override for
   tests);
2. send both documents to the root host-config broker;
3. the broker verifies the signature against a root key from
   `/etc/rumahl/store-root-keys.json`, rejects `formatVersion` other than 1, an
   unknown root key, an invalid signature, an expiry in the past, a **lower
   version** than the stored one, or a **reused version with different
   content**;
4. the broker merges the publisher keys with the built-in
   `/etc/rumahl/package-trust-store.json`, applies revocations and writes
   `/var/lib/rumahl/store-trust/package-trust-store.json` plus the accepted
   version in `state.json`.

The broker is the trust decision because it is root-owned; the unprivileged
platform can only trigger a refresh. A compromised platform cannot add a
publisher key to the runtime store.

Installation and preview use the runtime store when it exists and fall back to
the built-in store otherwise (`platform-service/src/install.rs`,
`effective_trust_store`). A device that never reaches the store keeps the last
verified runtime store or the built-in keys; it does not lose the ability to
install already trusted packages.

## What it fixes

- A new publisher key becomes installable without an OS image, typically within
  six hours (or at the next refresh after a reboot).
- A key or publisher revocation reaches devices the same way.
- A compromised storefront cannot add keys; it can only serve documents that
  already carry a root signature.

## What still needs an OS image

- A root key change or a root key compromise. Root keys are the trust anchor and
  are rotated with an image build.
- Devices that predate this mechanism.

## Unsigned packages

Apps do not have to be signed. The catalog marks a release as `signed: false`
when `package.sig.json` is absent. The store install preview then reports the
package as unsigned, shows a warning, and requires an explicit checkbox before
confirm; the confirm request carries `allowUnsigned: true`. The root broker does
not need to be involved because the package is not trusted as a publisher — the
user accepts the risk for this installation.

Signed packages keep the normal verification. OS-initiated updates stay
signature-only, so an unsigned package cannot be installed silently by the
update scheduler.

## Catalog signing

`catalogKeys` in the trust metadata authorizes the keys that sign `store.json`
(`store.sig.json`). The signature covers the exact bytes; the catalog carries a
monotonic `catalogVersion` and a 30-day `expires`.

The device verifies the official catalog in the fetch bridge (`fetch_remote`)
and in the scheduler: it fetches `/api/catalog-signature`, asks the root broker
to verify the signature, version and expiry, and rejects a rollback or an
expired catalog. The broker keeps the accepted `catalog-state.json` under
`/var/lib/rumahl/store-trust/`. Community sources are user-chosen and are not
verified.

## Operations

Sign the trust document on the offline signing machine:

```sh
node scripts/sign-store-trust.mjs \
  --key /run/secrets/rumahl-store-root-2026-1.pem \
  --key-id rumahl-store-root-2026-1
node scripts/verify-store-trust.mjs
```

Bump `version` for every change. Never lower it: devices reject a rollback.
Renew `expires` before it passes. CI verifies the signature on every pull
request; the root private key is never stored in GitHub.

Logs: the platform service prints
`store trust: version N (X publisher keys, Y catalog keys, expires …)` or the
rejection reason. The runtime store and the accepted version are under
`/var/lib/rumahl/store-trust/`.

## Verification

- `cargo test -p rumahl-platform-web store_trust` covers signature, expiry,
  rollback, version reuse, revocation and conflicting keys.
- `node --test scripts/*.test.mjs` and `node scripts/verify-store-trust.mjs` in
  `rumahl/apps` cover the same documents from the publishing side.
- Acceptance: after a new key is published, the device log shows a higher trust
  version, `/var/lib/rumahl/store-trust/package-trust-store.json` contains the
  key, and a package signed with it installs without an OS image change.
