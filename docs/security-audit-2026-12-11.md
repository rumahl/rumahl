# Security review, 2026-12-11

## Scope and trust boundaries

Reviewed the repository's Rust crates, frontend message and rendering paths,
systemd image configuration, deployment scripts, and existing security tests.
The focused paths were browser session and OIDC authentication, permission and
policy resolution, package verification, host file access, app channels, and
the Docker runtime supervisor. This is a source review, not a claim that every
possible vulnerability or third-party dependency issue has been excluded.

## Confirmed findings and patches

### High: app containers bypassed brokered network access

`rumahl-app-network.service` created a normal user-defined Docker bridge.
Docker's defaults permit traffic between its containers and external networks.
That contradicted the platform's brokered HTTP(S) consent model and its rule
that apps do not communicate directly with each other. A malicious container
could attempt direct LAN or peer requests without going through the grant check.

The new provisioning helper creates an internal bridge with
`com.docker.network.bridge.enable_icc=false`. It refuses an existing insecure
network. The runtime supervisor independently checks the network properties
before it accepts app operations, so a failed provisioning unit cannot silently
leave the old network usable. `none` remains valid for isolated test runtimes.
Containers also receive a loopback-only custom DNS upstream to prevent the
older Moby internal-network DNS forwarding flaw described in
[GHSA-mq39-4gv4-mvpx](https://github.com/moby/moby/security/advisories/GHSA-mq39-4gv4-mvpx).

An existing `rumahl-apps` network must be migrated during maintenance after
its containers have stopped. The helper deliberately does not remove a live
Docker network or its containers.

### High: policy read failures restored administrative permissions

`LocalPolicyEngine` previously returned catalog defaults after any SQLite
policy read error. Several defaults are `true`, including advanced mode,
package installation, app uninstall, full-access themes and durable app
grants. A database failure after startup could therefore override an
administrator's explicit `false` assignment. The empty default publisher list
also means all trusted publishers.

The engine now distinguishes an unassigned policy (the SQLite resolver still
returns the catalog default) from a failed read. Failed reads return restrictive
values for every catalog entry. Password service construction fails while the
credential policy is unreadable, quotas fall to zero, and the publisher list
contains an impossible empty identifier. A catalog-coverage test detects new
policy keys without a typed failure value.

### Medium: incomplete app storage scans passed the startup quota check

The app data walker silently skipped read errors and stopped at its depth or
inode bound while returning the partial byte count. The runtime provider also
accepted any measurement error. A deep or unreadable app tree could therefore
look smaller than the configured startup quota.

The walker now reports an error for incomplete scans, and the provider refuses
to start an app whose usage it cannot measure. A zero quota also blocks a new
app directory, which matters when the live policy store has failed. Regression
tests cover a deep tree and the startup decision.

## Reliability follow-up, 2026-12-12

The gateway now coalesces crash and unresponsive reports for each installation.
It allows up to four simultaneous automatic repairs and tracks up to 128
installations. A 60-second cooldown begins when a repair finishes. A denied
stop does not start a cooldown. The gateway checks safe mode, quarantine and
the repair preference again before restarting. Manual recovery remains
available. Restarting the gateway clears this in-memory history.

The gateway and host broker persist recovery settings by syncing a temporary
file, replacing the destination and syncing its directory. The broker stops
the gateway before changing boot mode. Boot mode changes and snapshot restores
retain quarantined apps. The settings page only changes automatic repair.
A full quarantine rejects new entries without evicting earlier ones.

A missing file on first use retains the normal defaults. Malformed or oversized
settings put the gateway into safe mode and suspend automatic recovery. The
gateway refuses edits until the file is repaired. An operator can still request
a protected reboot with malformed JSON. Preserve the damaged file for review
and restore a verified copy of `/var/lib/rumahl/recovery-settings.json` with
the platform account as owner and mode 0600 before returning to normal boot.
The host broker releases its maintenance lock on status write and worker
startup failures. It disables malformed backup schedules until corrected.

Store downloads stop at 32 MiB for catalogs and 8 MiB for images, including
streams of unknown length. The gateway reserves up to 64 MiB in total for
response payloads. Protocol buffers, allocator overhead and other gateway
work use additional memory. Saturated requests return HTTP 503. Certificate
probes reuse the address selected for the request. Store requests ignore
environment proxies. The deployed platform unit restricts sockets to AF_UNIX,
so the local TLS tests do not establish external Store connectivity on an image.

Browser sign-in, reauthentication, account creation and password reset now
share the two password worker slots configured by the service. Busy workers
return HTTP 429. Cancelling an HTTP request keeps the slot reserved until
the blocking work finishes.

## Validation

- An isolated, temporary SQLite database reproduced the failed lookup after
  removing `policy_assignment`; the pre-patch fallback would have returned
  `true` for the restrictive policies above.
- A local catalog comparison confirmed that failure values cover all 15
  currently defined policy keys.
- Three offline tests ran against a fake Docker CLI: secure network creation,
  reuse of a secure network, and rejection of an existing open network.
- On 2026-12-12 Ubuntu 24.04 under WSL passed 179 library tests across the
  three platform crates and 32 platform-service integration tests, including
  the earlier policy, storage and supervisor regressions. Cargo used a
  separate temporary build directory and locked dependencies.
- All 18 Python tests passed, including the three network tests above and
  15 recovery tests using temporary data. The tests simulated failed writes,
  failure to launch a maintenance worker and interrupted replacement.
  No live services were restarted. No Docker daemon was available.
- `cargo metadata --locked --no-deps`, Python syntax checks and `git diff
  --check` completed locally.

Repeat the focused checks on Linux with the locked dependencies cached.

```sh
cargo test --offline --locked -p rumahl-platform-service -p rumahl-platform-web \
  -p rumahl-platform-buildroot --lib --test os_mode --test policies \
  --test browser_flow --test administration --test app_grants --test app_runtime \
  --test app_host --test audit --test backup --test file_migration \
  --test host_files --test preferences --test platform_config
python3 -B -m unittest platform-buildroot/recovery/test_host.py platform-buildroot/tests/test_app_network.py
node --check platform-web/src/recovery.js
```

Before a production rollout, run the existing ignored container end-to-end
test and verify packet-level egress and peer denial with the image's actual
Docker version. An internal bridge still permits access to appropriate host
gateway services; those services need their own authentication checks. The app
storage quota remains a pre-start check, not an operating-system enforced cap
while a container is running; a filesystem quota or isolated storage volume is
needed before treating it as a hard disk-usage limit.

Docker network behavior references:
[bridge driver](https://docs.docker.com/engine/network/drivers/bridge/),
[internal networks](https://docs.docker.com/reference/cli/docker/network/create/).
