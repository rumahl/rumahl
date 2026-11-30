import { useEffect, useRef } from "react";
import { dismissToast, showToast } from "../shell/toasts";
import { useI18n } from "../i18n";
import { useShell } from "../shell/ShellContext";
import { fetchSystemUpdates } from "./system-updates";

const ANNOUNCED_KEY = "rumahl.system-update.announced";

function announced(): string {
  try { return localStorage.getItem(ANNOUNCED_KEY) ?? ""; } catch { return ""; }
}

function remember(key: string): void {
  try { localStorage.setItem(ANNOUNCED_KEY, key); } catch { /* session only */ }
}

/**
 * Announces OS updates without blocking the shell. The OS decides whether an
 * update exists; this notice only surfaces it and links to System settings.
 */
export function SystemUpdateNotice() {
  const { t } = useI18n();
  const { live, open } = useShell();
  const seen = useRef(announced());

  useEffect(() => {
    if (!live) return;
    let cancelled = false;
    const controller = new AbortController();
    const poll = async () => {
      try {
        const state = await fetchSystemUpdates(live.request, controller.signal);
        if (cancelled || !state || state.disabled || !state.update) return;
        const ready = state.download?.ready === true && state.download.version === state.update.version;
        const key = `${state.update.version}:${ready ? "ready" : "available"}`;
        if (seen.current === key) return;
        seen.current = key;
        remember(key);
        showToast({
          id: "system-update",
          title: t(ready ? "update.systemReadyTitle" : "update.systemAvailableTitle", { version: state.update.version }),
          message: t(ready ? "update.systemReadyBody" : "update.systemAvailableBody"),
          variant: "info",
          duration: null,
          buttons: [
            { label: t("update.openSettings"), variant: "primary", onClick: () => { dismissToast("system-update"); open("/settings/system"); } },
            { label: t("update.later"), onClick: () => dismissToast("system-update") }
          ]
        });
      } catch {
        /* the next poll retries */
      }
    };
    void poll();
    const timer = window.setInterval(() => void poll(), 15 * 60_000);
    return () => {
      cancelled = true;
      controller.abort();
      window.clearInterval(timer);
    };
  }, [live, open, t]);

  return null;
}
