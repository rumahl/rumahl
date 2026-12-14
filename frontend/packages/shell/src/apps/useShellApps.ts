import { useMemo } from "react";
import { useI18n } from "../i18n";
import { appPath } from "../routing/paths";
import { useAppCatalog } from "./AppCatalog";
import { firstPartyApps } from "./registry";
import { useDisabledApps } from "../preferences/disabled-apps";
import { runtimeSubappPath, useRuntimeSubapps } from "./runtime-subapps";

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
  runtime?: "web" | "native" | "container" | "upstream";
  /** System-level app management inside Settings. */
  managePath?: string;
  /** The app's own settings page; only present when one is exposed. */
  settingsPath?: string;
  /** System service (hidden from the app grid, listed in Settings). */
  service?: boolean;
  desktopHidden?: boolean;
  subapp?: { parent: string; id: string };
}

/** Product names for shared runtime components. Older signed manifests still
 * carry the previous display name, so the shell presents the current one
 * without touching the installed manifest. */
const SYSTEM_APP_TITLES: Readonly<Record<string, string>> = {
  "com.rumahl.streaming": "rumahl Display Engine",
  "com.rumahl.linux-runtime": "rumahl Linux Runtime"
};

/**
 * Single source of truth for the app tiles shown by the desktop, launcher,
 * start menu and app catalogue. Installed apps stay untrusted descriptors
 * until the Rust-authorized catalog exposes them.
 */
/** Several installations can share one app id (side-by-side system versions).
 * The shell surfaces one entry per app; Settings manages the installation. */
function uniqueById<T extends { id: string }>(apps: readonly T[]) {
  const seen = new Set<string>();
  return apps.filter((app) => {
    if (seen.has(app.id)) return false;
    seen.add(app.id);
    return true;
  });
}

export function useShellApps(options: { includeDisabled?: boolean } = {}): readonly ShellApp[] {
  const { t } = useI18n();
  const catalog = useAppCatalog();
  const disabled = useDisabledApps();
  const { inventory } = useRuntimeSubapps();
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
      ...uniqueById(installed
        .filter((app) => app.system !== "service")
        .filter((app) => !firstPartyApps.some((system) => system.id === app.id)))
        .map((app): ShellApp => ({
          id: app.id, title: SYSTEM_APP_TITLES[app.id] ?? app.title, path: appPath(app.id), launchable: app.launchable, system: false, kind: "app",
          ...(app.installationId ? { installationId: app.installationId } : {}),
          ...(app.runtime ? { runtime: app.runtime } : {}),
          managePath: `/settings/apps/${encodeURIComponent(app.id)}`
        }))
    ].filter((app) => options.includeDisabled || !disabled.includes(app.id));
    for (const [parent, children] of Object.entries(inventory)) {
      if (!apps.some(app => app.id === parent && !app.system && app.launchable)) continue;
      for (const child of children) apps.push({
        id: `${parent}.subapp.${child.id}`, title: child.title, path: runtimeSubappPath(parent, child.id),
        launchable: true, system: false, kind: "app", desktopHidden: !child.pinned, subapp: { parent, id: child.id },
        ...(child.icon ? { icon: `data:image/png;base64,${child.icon}` } : {})
      });
    }
    // Two installed apps may legitimately share a title. A short origin suffix
    // keeps them distinguishable everywhere the shell renders app names.
    const counts = new Map<string, number>();
    for (const app of apps) counts.set(app.title, (counts.get(app.title) ?? 0) + 1);
    return apps.map((app) => {
      if ((counts.get(app.title) ?? 0) < 2 || app.system) return app;
      const origin = app.subapp ? apps.find(parent => parent.id === app.subapp?.parent)?.title ?? app.subapp.parent
        : app.id.split(".").slice(0, -1).at(-1) ?? app.id;
      return { ...app, title: `${app.title} · ${origin}` };
    });
  }, [t, installed, disabled, inventory, options.includeDisabled]);
}

/**
 * Installed system services (for example the Streaming Engine). They must not
 * appear in the desktop, launcher or Start menu, but Settings needs them as
 * first-class app entries with their own management page.
 */
export function useShellServices(options: { includeDisabled?: boolean } = {}): readonly ShellApp[] {
  const catalog = useAppCatalog();
  const disabled = useDisabledApps();
  const installed = catalog.status === "ready" ? catalog.apps : catalog.preview;
  return useMemo(() => uniqueById(installed
    .filter((app) => app.system === "service"))
    .map((app): ShellApp => ({
      id: app.id,
      title: SYSTEM_APP_TITLES[app.id] ?? app.title,
      path: appPath(app.id),
      launchable: false,
      system: true,
      kind: "app",
      service: true,
      managePath: `/settings/apps/${encodeURIComponent(app.id)}`,
      ...(app.installationId ? { installationId: app.installationId } : {}),
      ...(app.runtime ? { runtime: app.runtime } : {})
    }))
    .filter((app) => options.includeDisabled || !disabled.includes(app.id)),
  [installed, disabled, options.includeDisabled]);
}
