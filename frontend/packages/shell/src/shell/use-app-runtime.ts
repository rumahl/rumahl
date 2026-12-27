import { useCallback, useEffect, useMemo, useState } from "react";
import { useAppCatalog } from "../apps/AppCatalog";
import { controlAppRuntime, formatAppActionError, type AppRuntime } from "../apps/client";
import { restartComponent } from "../apps/recovery-client";
import type { ShellApp } from "../apps/useShellApps";
import { useI18n } from "../i18n";
import { showToast } from "./toasts";
import { useAppStatusIndicators } from "../preferences/app-status-indicators";
import { windowBelongsToLink } from "./dock-model";
import { useShell } from "./ShellContext";

export type AppRuntimeStatus = "running" | "stopped" | "unknown";
export type AppRuntimeAction = "start" | "stop" | "restart";

/**
 * Live runtime status for app tiles, contexts and Activity Manager. The OS
 * tracks all installed runtimes and pushes `app_status_changed`; the catalog
 * context holds that authoritative list, so UI components share one source
 * instead of polling each app separately.
 */
export function useAppRuntimeStatuses(apps: readonly ShellApp[]) {
  const { live, state } = useShell();
  const { t } = useI18n();
  const statusIndicators = useAppStatusIndicators();
  const { statuses } = useAppCatalog();
  const [overrides, setOverrides] = useState<Record<string, AppRuntime["state"]>>({});

  const runtimeStates = useMemo(() => {
    const next: Record<string, AppRuntime["state"] | "unknown"> = {};
    for (const app of apps) {
      if (!app.installationId) continue;
      const status = statuses[app.installationId];
      if (status) next[app.id] = status.state === "ready" ? "running" : status.state;
    }
    for (const app of apps) {
      const override = overrides[app.id];
      if (override) next[app.id] = override;
    }
    return next;
  }, [apps, statuses, overrides]);

  useEffect(() => {
    setOverrides((previous) => {
      if (Object.keys(previous).length === 0) return previous;
      let changed = false;
      const next = { ...previous };
      for (const app of apps) {
        if (!app.installationId) continue;
        const status = statuses[app.installationId];
        if (!status) continue;
        const remote = status.state === "ready" ? "running" : status.state;
        if (remote === next[app.id]) {
          delete next[app.id];
          changed = true;
        }
      }
      return changed ? next : previous;
    });
  }, [apps, statuses]);

  const statusFor = useCallback((app: ShellApp): AppRuntimeStatus => {
    if (runtimeStates[app.id]) return runtimeStates[app.id] as AppRuntimeStatus;
    if (app.runtime === "container") return "unknown";
    const openWindow = state.windows.some((item) => !item.minimized && windowBelongsToLink(item, app.path));
    return openWindow ? "running" : "stopped";
  }, [runtimeStates, state.windows]);

  const runtimeAction = useCallback(async (app: ShellApp, action: AppRuntimeAction) => {
    if (!live || !app.installationId) return;
    const controller = new AbortController();
    try {
      if (action === "restart" && app.runtime === "container") {
        await controlAppRuntime(live.request, { id: app.id, installationId: app.installationId }, "stop", controller.signal, () => {
          setOverrides((previous) => ({ ...previous, [app.id]: "stopped" }));
        });
        const value = await controlAppRuntime(live.request, { id: app.id, installationId: app.installationId }, "start", controller.signal, () => {
          setOverrides((previous) => ({ ...previous, [app.id]: "running" }));
        });
        setOverrides((previous) => ({ ...previous, [app.id]: value.state }));
      } else if (action === "restart") {
        const response = await restartComponent(live.request, "app", { appId: app.id, installationId: app.installationId });
        if (!response.ok) throw new Error(`HTTP ${response.status}`);
        setOverrides((previous) => ({ ...previous, [app.id]: "running" }));
      } else {
        const value = await controlAppRuntime(live.request, { id: app.id, installationId: app.installationId }, action, controller.signal, (operation) => {
          if (operation.state === "running") {
            setOverrides((previous) => ({ ...previous, [app.id]: action === "start" ? "running" : "stopped" }));
          }
        });
        setOverrides((previous) => ({ ...previous, [app.id]: value.state }));
      }
    } catch (failure) {
      showToast({ title: app.title, message: formatAppActionError(t, failure), variant: "error" });
    }
  }, [live, t]);
  return { statusIndicators, runtimeStates, statusFor, runtimeAction };
}
