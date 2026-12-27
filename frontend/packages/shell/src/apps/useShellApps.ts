import { useTerminalAvailable } from "../preferences/OsMode";
import { useMemo } from "react";
import { useI18n } from "../i18n";
import { appPath } from "../routing/paths";
import { storeAppIconSrc, useAppCatalog, useStoreAppIcons } from "./AppCatalog";
import { firstPartyApps } from "./registry";
import { useDisabledApps } from "../preferences/disabled-apps";
import { runtimeSubappPath, runtimeSubappSettingsPath, useRuntimeSubapps } from "./runtime-subapps";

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
  /** The device has an installation or update running for this app. */
  installing?: boolean;
  /** The current device-reported operation stage. */
  installStage?: string;
  /** The running catalog action (install or update). */
  installAction?: string;
  /** Live backend progress detail (for example the current image layer). */
  installDetail?: string;
  /** Runtime kind exposed by the catalog, when known. */
  runtime?: "web" | "native" | "container" | "upstream";
  /** System-level app management inside Settings. */
  managePath?: string;
  /** The app's own settings page; only present when one is exposed. */
  settingsPath?: string;
  /** System service (hidden from the app grid, listed in Settings). */
  service?: boolean;
  /** Runs in the background without an app window (for example a VPN). */
  background?: boolean;
  desktopHidden?: boolean;
  subapp?: { parent: string; id: string };
}

/** A container app without a window is managed as a background app: it never
 * appears on the desktop, launcher or dock, but stays controllable in Apps. */
export function isBackgroundApp(app: Pick<ShellApp, "runtime" | "launchable" | "system" | "kind" | "background">): boolean {
  return app.kind === "app" && app.system !== true &&
    (app.background === true || (app.runtime === "container" && !app.launchable));
}

/** Product names for shared runtime components. Older signed manifests still
 * carry the previous display name, so the shell presents the current one
 * without touching the installed manifest. */
const SYSTEM_APP_TITLES: Readonly<Record<string, string>> = {
  "com.rumahl.streaming": "rumahl Display Engine",
  "com.rumahl.linux-runtime": "rumahl Linux Runtime (RLR)"
};

/** Current product name for a shared rumahl component (falls back to manifest title). */
export function shellAppTitle(id: string, fallback: string): string {
  return SYSTEM_APP_TITLES[id] ?? fallback;
}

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

export function useShellApps(options: { includeDisabled?: boolean; includeSystemComponents?: boolean; includeBackground?: boolean } = {}): readonly ShellApp[] {
  const { t } = useI18n();
  const catalog = useAppCatalog();
  const storeIcons = useStoreAppIcons();
  const terminalAvailable = useTerminalAvailable();
  const disabled = useDisabledApps();
  const { inventory } = useRuntimeSubapps();
  // Until the authorized catalog is fetched, render the server snapshot's apps
  // so the desktop/launcher are complete on the first paint.
  const installed = catalog.status === "ready" ? catalog.apps : catalog.preview;
  const operations = catalog.operations ?? [];
  return useMemo(() => {
    const apps: ShellApp[] = [
      ...firstPartyApps.filter(app => app.id !== "terminal" || terminalAvailable).map((app): ShellApp => ({
        id: app.id, title: t(app.title), path: appPath(app.id), launchable: true, system: true, kind: "app",
        settingsPath: `/settings/apps/system/${encodeURIComponent(app.id)}`
      })),
      { id: "settings", title: t("nav.settings"), path: "/settings", launchable: true, system: true, kind: "settings" as const },
      ...uniqueById(installed
        .filter((app) => app.system !== "service")
        .filter((app) => options.includeSystemComponents === true || !(app.system === "app" && !app.launchable))
        .filter((app) => options.includeBackground === true || !(app.background === true || (app.runtime === "container" && !app.launchable && app.background !== false)))
        .filter((app) => !firstPartyApps.some((system) => system.id === app.id)))
        .map((app): ShellApp => {
          const icon = storeAppIconSrc(storeIcons, app.id);
          const active = operations.find((operation) =>
            operation.appId === app.id && (operation.action === "install" || operation.action === "update"));
          return {
            id: app.id, title: shellAppTitle(app.id, app.title), path: appPath(app.id), launchable: app.launchable, system: false, kind: "app",
            ...(app.background === true || (app.runtime === "container" && !app.launchable && app.background !== false) ? { background: true } : {}),
            ...(icon ? { icon } : {}),
            ...(app.installationId ? { installationId: app.installationId } : {}),
            ...(app.runtime ? { runtime: app.runtime } : {}),
            ...(active ? {
              installing: true,
              installStage: active.stage,
              installAction: active.action,
              ...(active.detail ? { installDetail: active.detail } : {}),
            } : {}),
            managePath: `/settings/apps/${encodeURIComponent(app.id)}`
          };
        })
    ].filter((app) => options.includeDisabled || !disabled.includes(app.id))
      .map(app => disabled.includes(app.id) ? { ...app, launchable: false } : app);
    const listed = new Set(apps.map((app) => app.id));
    const pendingOperations = [...operations]
      .filter((operation) => operation.state === "running")
      .sort((left, right) => left.operationId.localeCompare(right.operationId));
    for (const operation of pendingOperations) {
      if (!operation.appId || (operation.action !== "install" && operation.action !== "update")) continue;
      if (listed.has(operation.appId)) continue;
      if (!options.includeDisabled && disabled.includes(operation.appId)) continue;
      listed.add(operation.appId);
      const icon = storeAppIconSrc(storeIcons, operation.appId);
      apps.push({
        id: operation.appId,
        title: shellAppTitle(operation.appId, operation.title?.trim() || operation.appId),
        path: appPath(operation.appId),
        launchable: false,
        system: false,
        kind: "app",
        ...(icon ? { icon } : {}),
        installing: true,
        installStage: operation.stage,
        installAction: operation.action,
        ...(operation.detail ? { installDetail: operation.detail } : {}),
      });
    }
    for (const [parent, children] of Object.entries(inventory)) {
      const owner = apps.find(app => app.id === parent && !app.system);
      if (!owner || (!owner.launchable && !options.includeDisabled)) continue;
      for (const child of children) apps.push({
        id: `${parent}.subapp.${child.id}`, title: child.title, path: runtimeSubappPath(parent, child.id),
        managePath: runtimeSubappSettingsPath(parent, child.id),
        launchable: owner.launchable, system: false, kind: "app", desktopHidden: !child.pinned, subapp: { parent, id: child.id },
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
  }, [terminalAvailable, t, installed, operations, storeIcons, disabled, inventory, options.includeDisabled, options.includeSystemComponents, options.includeBackground]);
}

/**
 * Installed system services (for example the rumahl Display Engine). They must not
 * appear in the desktop, launcher or Start menu, but Settings needs them as
 * first-class app entries with their own management page.
 */
export function useShellServices(options: { includeDisabled?: boolean } = {}): readonly ShellApp[] {
  const catalog = useAppCatalog();
  const storeIcons = useStoreAppIcons();
  const disabled = useDisabledApps();
  const installed = catalog.status === "ready" ? catalog.apps : catalog.preview;
  return useMemo(() => uniqueById(installed
    .filter((app) => app.system === "service"))
    .map((app): ShellApp => {
      const icon = storeAppIconSrc(storeIcons, app.id);
      return {
        id: app.id,
        title: shellAppTitle(app.id, app.title),
        path: appPath(app.id),
        launchable: false,
        system: true,
        kind: "app",
        service: true,
        managePath: `/settings/apps/${encodeURIComponent(app.id)}`,
        ...(icon ? { icon } : {}),
        ...(app.installationId ? { installationId: app.installationId } : {}),
        ...(app.runtime ? { runtime: app.runtime } : {})
      };
    })
    .filter((app) => options.includeDisabled || !disabled.includes(app.id)),
  [installed, storeIcons, disabled, options.includeDisabled]);
}
