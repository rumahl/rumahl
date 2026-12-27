#!/bin/sh
# Runs as ExecStop of rumahl-shutdown.service before systemd stops the
# platform, nginx, the runtime supervisor and Docker. External reboot/poweroff
# requests (systemctl, reboot, Ctrl+Alt+Del, ACPI power button via logind) use
# the same browser handover and graceful app shutdown as the OS buttons.
intent=shutting-down
if /usr/bin/systemctl list-jobs --no-legend --plain 2>/dev/null | grep -qE '(^|[[:space:]])reboot\.target[[:space:]]+start'; then
    intent=restarting
fi
state=/var/lib/rumahl
mkdir -p "$state" 2>/dev/null || true
tmp="$state/.lifecycle.$$"
if printf '%s\n' "$intent" > "$tmp" 2>/dev/null; then
    chmod 0644 "$tmp" 2>/dev/null || true
    mv -f "$tmp" "$state/lifecycle" 2>/dev/null || true
fi
if mkdir -p /run/nginx 2>/dev/null; then
    tmp_run="/run/nginx/.lifecycle.$$"
    if printf '{"state":"%s"}\n' "$intent" > "$tmp_run" 2>/dev/null; then
        chmod 0644 "$tmp_run" 2>/dev/null || true
        mv -f "$tmp_run" /run/nginx/rumahl-lifecycle.json 2>/dev/null || true
    fi
fi
# Tell the gateway to broadcast system_lifecycle while nginx still serves the
# recovery handover page (it stays alive for 800 ms after SIGTERM).
pid="$(/usr/bin/systemctl show -p MainPID --value rumahl-platform.service 2>/dev/null || true)"
case "$pid" in
    ""|0|*[!0-9]*) ;;
    *) kill -TERM "$pid" 2>/dev/null || true ;;
esac
sleep 1
# Stop managed app containers with their normal grace period.
containers="$(/usr/bin/docker ps -q --filter label=com.rumahl.managed 2>/dev/null || true)"
if [ -n "$containers" ]; then
    # shellcheck disable=SC2086
    /usr/bin/docker stop --time 20 $containers >/dev/null 2>&1 || true
fi
sync 2>/dev/null || true
# Keep the shutdown handover visible for a moment before systemd finishes.
sleep 1.5
exit 0
