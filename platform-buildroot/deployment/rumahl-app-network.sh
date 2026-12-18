#!/bin/sh
set -eu

# The argument is only used by isolated tests; the systemd unit passes the
# fixed Docker binary.
docker=${1:-/usr/bin/docker}
network=rumahl-apps
format='{{.Driver}}|{{.Internal}}|{{index .Options "com.docker.network.bridge.enable_icc"}}'

create_network() {
    "$docker" network create --driver bridge --internal \
        --opt com.docker.network.bridge.enable_icc=false "$network" >/dev/null
}

if ! "$docker" network inspect "$network" >/dev/null 2>&1; then
    create_network
fi

properties=$("$docker" network inspect --format "$format" "$network")
if [ "$properties" != 'bridge|true|false' ]; then
    # Older releases created rumahl-apps as a normal bridge with peer traffic.
    # Migrate it automatically when the only attached containers are managed
    # app containers (which are stopped first). Never remove a network with an
    # unknown live container; fail closed in that case.
    containers=$("$docker" network inspect --format '{{range .Containers}}{{.Name}} {{end}}' "$network" 2>/dev/null || true)
    for name in $containers; do
        [ -n "$name" ] || continue
        managed=$("$docker" inspect --format '{{index .Config.Labels "com.rumahl.managed"}}' "$name" 2>/dev/null || true)
        if [ "$managed" != 'true' ]; then
            echo "rumahl app network has an unmanaged live container ($name); refusing migration" >&2
            exit 1
        fi
        if ! "$docker" stop --time 20 "$name" >/dev/null 2>&1; then
            echo "could not stop managed container $name before network migration" >&2
            exit 1
        fi
        "$docker" network disconnect "$network" "$name" >/dev/null 2>&1 || true
    done
    if ! "$docker" network rm "$network" >/dev/null 2>&1; then
        echo "rumahl app network could not be removed for migration" >&2
        exit 1
    fi
    create_network
fi

properties=$("$docker" network inspect --format "$format" "$network")
if [ "$properties" != 'bridge|true|false' ]; then
    echo "rumahl app network is not isolated; remove or migrate it before starting apps" >&2
    exit 1
fi
