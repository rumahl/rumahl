# Container app acceptance checklist

Use this on a booted Buildroot image (or a development host with Docker) to
validate the runtime path that unit tests cannot cover. The package example is
in `examples/container-app/`.

## Prerequisites

- Docker daemon running; `rumahl-runtime-supervisor` and
  `rumahl-host-config` active.
- The image includes `BR2_PACKAGE_NGINX_HTTP_AUTH_REQUEST_MODULE=y` and the
  current `rumahl.conf`.
- A signing key trusted by `/etc/rumahl/package-trust-store.json`.
- `docker network` and `docker image` commands work for the `rumahl-runtime`
  account (Docker group).

## Install and routing

1. Build and sign `examples/container-app/`; import it in Advanced mode.
2. Find the installation ID from the catalog and inspect Docker:

   ```sh
   docker network inspect "rumahl-apps-<installation>"
   docker inspect "rumahl-app-<installation>"
   docker port "rumahl-app-<installation>"
   ```

   Expect:

   - the network is labelled `com.rumahl.managed=true` and
     `com.rumahl.installation=<installation>`;
   - `Internal` is `true` for the example (no `com.rumahl.os.network`);
   - `com.docker.network.bridge.enable_icc` is `false`;
   - the container has **no published host port** (`docker port` is empty);
   - the container has a private IPv4 address on that network.
3. From the host, reach the endpoint directly:

   ```sh
   curl -fsS "http://<container-ip>:8080/health"
   ```

   This proves nginx's host-side route. If this fails, the Docker bridge or
   firewall is blocking host-to-container traffic; the proxy cannot work.
4. Read the generated route:

   ```sh
   grep -R "proxy_pass http://<container-ip>:8080" /run/nginx/rumahl-apps/
   ```

5. Launch the app from the shell. The first request must redirect to `/`,
   set `__Host-rumahl_app_<installation>`, and only then reach the container.
   A request without the cookie must return 403.

## Isolation and egress

1. Install a second container app and try to reach the first app's container
   IP from inside the second container. It must fail; the networks differ.
2. From the isolated example container, outbound internet must fail:

   ```sh
   docker exec "rumahl-app-<installation>" wget -qO- https://example.com
   ```

3. Add the signed permission `com.rumahl.os.network` to the manifest, reinstall
   or update, and verify the network is no longer `Internal`. The preview must
   show the full-reach warning. Outbound LAN and internet traffic works.
4. Reinstall with `com.rumahl.os.network.internet` instead. The preview must
   show the internet-only warning. `wget -qO- https://example.com` succeeds;
   reaching the router or another LAN host fails. Check the rule:

   ```sh
   nft list set inet rumahl egress_internet
   nft list set inet rumahl egress_local
   ```

5. Reinstall with `com.rumahl.os.network.local`. Public internet fails; LAN
   services and mDNS still work. The connection appears in `egress_local`.
6. Confirm that an app without the permission cannot reach the LAN even though
   the host can reach the container.
7. Stop the scoped app and confirm its subnet disappears from the set after
   the broker's next reconciliation. Reboot and confirm the running app is
   still scoped (start-up reconciliation).

## Lifecycle and cleanup

- `lifecycle: "always-on"` containers have `--restart unless-stopped`; a
  manual Stop stays stopped.
- On-demand containers are stopped after a manual Stop and are started by the
  next launch.
- Uninstall removes the container, its network, and its imported image when no
  other managed container uses that image. The generated nginx block disappears.
- After a reboot, an always-on app should still resolve. If Docker assigned a
  different container IP, the proxy is stale until the next activation; record
  this before considering the reboot path accepted.

## Native sandbox

This requires the target kernel with `CONFIG_USER_NS=y`, the image's
non-setuid `/usr/bin/bwrap`, and a test package whose ABI matches the board.

1. `rumahl-package verify` a package with a `native-artifact` entrypoint.
2. Preview the package. It returns `runtime: "native"`, `installable: true`,
   the artifact path/size/SHA-256/ABI and warnings `native-sandboxed`,
   `native-headless` and a network mode. A foreign ABI must preview as
   uninstallable.
3. With `rumahl.apps.native_enabled` off, install returns `NativeTrustDenied`
   and creates no process or staged executable.
4. Enable the policy but leave the publisher off the allowlist; install returns
   `NativePublisherNotAllowed`.
5. Allow the publisher and install from the Store after consent. Verify:
   - `/var/lib/rumahl-runtime-images/native/<installation>/` contains one
     content-addressed executable and owner-only metadata;
   - `/apps/<app-id>/native-data/` exists with group write for the runtime;
   - the app tile opens Settings and Start changes the runtime state to
     running;
   - `ps` shows `/usr/bin/bwrap` with `--unshare-all`, and the signed binary is
     bound read-only at `/app/bin`;
   - from inside the app, `/home`, `/apps`, `/run`, `/var/lib/rumahl` and
     `/var/run/docker.sock` are absent; `/data` is writable and `/tmp` is
     tmpfs;
   - without `com.rumahl.os.network`, outbound connections fail; with it, they
     work.
6. Stop the app; the supervisor returns to prepared and the process is gone.
   Restart the supervisor while the app runs; a stale PID must never be
   signalled and the next Start must recreate the sandbox.
7. Revoke the publisher in `trust-store.json` and restart the platform. The app
   stays visible but launch/start are denied; Stop and Uninstall remain
   available and the detail page shows “Publisher revoked”. Uninstall removes
   the staged executable and `native-data`.
8. Uninstall while active must be refused until the runtime is stopped.
