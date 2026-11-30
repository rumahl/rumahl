import { useMemo } from "react";
import { useI18n } from "../i18n";
import { appPath } from "../routing/paths";
import { useAppCatalog } from "./AppCatalog";
import { firstPartyApps } from "./registry";
import { useDisabledApps } from "../preferences/disabled-apps";
import { useInstallJobs, type InstallPhase } from "./install-queue";

export interface ShellApp {
  id: string;
  title: string;
  path: string;
  launchable: boolean;
  system: boolean;
  kind: "settings" | "app";
  /** Optional app-provided icon image (URL); falls back to a built-in glyph. */
  icon?: string;
  /** Installation identifier for installed apps. */
  installationId?: string;
  /** Runtime kind exposed by the catalog, when known. */
  runtime?: "web" | "native" | "container";
  /** Publisher or signing key was revoked. */
  revoked?: boolean;
  /** System-level app management inside Settings. */
  managePath?: string;
  /** The app's own settings page; only present when one is exposed. */
  settingsPath?: string;
  /** An OS install job is running: show the tile dimmed with its progress. */
  pending?: { percent: number; phase: InstallPhase };
}

/**
 * Single source of truth for the app tiles shown by the desktop, launcher,
 * start menu and app catalogue. Installed apps stay untrusted descriptors
 * until the Rust-authorized catalog exposes them.
 */
export function useShellApps(options: { includeDisabled?: boolean; includePending?: boolean } = {}): readonly ShellApp[] {
  const { t } = useI18n();
  const catalog = useAppCatalog();
  const disabled = useDisabledApps();
  const jobs = useInstallJobs();
  // Until the authorized catalog is fetched, render the server snapshot's apps
  // so the desktop/launcher are complete on the first paint.
  const installed = catalog.status === "ready" ? catalog.apps : catalog.preview;
  return useMemo(() => {
    const apps: ShellApp[] = [
      ...firstPartyApps.map((app): ShellApp => ({
        id: app.id, title: t(app.title), path: appPath(app.id), launchable: true, system: true, kind: "app",
        ...(app.settingsPath ? { settingsPath: app.settingsPath } : {})
      })),
      { id: "settings", title: t("nav.settings"), path: "/settings", launchable: true, system: true, kind: "settings" as const },
      ...installed
        .filter((app) => !firstPartyApps.some((system) => system.id === app.id))
        .map((app): ShellApp => {
          const managePath = `/settings/apps/${encodeURIComponent(app.id)}`;
          return {
            id: app.id, title: app.title,
            // Headless runtimes have no app window. Their tile opens the
            // management page, where the runtime can be started and stopped.
            path: app.launchable ? appPath(app.id) : managePath,
            launchable: app.launchable, system: false, kind: "app",
            ...(app.installationId ? { installationId: app.installationId } : {}),
            ...(app.runtime ? { runtime: app.runtime } : {}),
            ...(app.revoked ? { revoked: true } : {}),
            managePath
          };
        })
    ].filter((app) => options.includeDisabled || !disabled.includes(app.id));
    if (options.includePending) {
      // A running OS install appears immediately on the desktop and launcher,
      // dimmed with its progress, and turns into the real app once it finishes.
      const known = new Set(apps.map((app) => app.id));
      for (const job of jobs) {
        if (!job.appId || known.has(job.appId)) continue;
        if (job.phase !== "preparing" && job.phase !== "needs-consent" && job.phase !== "installing") continue;
        known.add(job.appId);
        apps.push({
          id: job.appId,
          title: job.title || job.appId,
          path: "",
          launchable: false,
          system: false,
          kind: "app",
          pending: { percent: job.percent, phase: job.phase }
        });
      }
    }
    // Two installed apps may legitimately share a title. A short origin suffix
    // keeps them distinguishable everywhere the shell renders app names.
    const counts = new Map<string, number>();
    for (const app of apps) counts.set(app.title, (counts.get(app.title) ?? 0) + 1);
    return apps.map((app) => {
      if ((counts.get(app.title) ?? 0) < 2 || app.system) return app;
      const origin = app.id.split(".").slice(0, -1).at(-1) ?? app.id;
      return { ...app, title: `${app.title} · ${origin}` };
    });
  }, [t, installed, disabled, options.includeDisabled, options.includePending, jobs]);
}
