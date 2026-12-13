#!/bin/sh
set -eu

# The argument is only used by isolated tests; the systemd unit passes the
# fixed Docker binary. Never replace an existing network with live containers.
docker=${1:-/usr/bin/docker}
network=rumahl-apps
if ! "$docker" network inspect "$network" >/dev/null 2>&1; then
    "$docker" network create --driver bridge --internal \
        --opt com.docker.network.bridge.enable_icc=false "$network" >/dev/null
fi

properties=$("$docker" network inspect --format \
    '{{.Driver}}|{{.Internal}}|{{index .Options "com.docker.network.bridge.enable_icc"}}' \
    "$network")
if [ "$properties" != 'bridge|true|false' ]; then
    echo "rumahl app network is not isolated; remove or migrate it before starting apps" >&2
    exit 1
fi
