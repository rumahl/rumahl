import type { ShellApp } from "../apps/useShellApps";
import type { ShellWindow } from "../shell-state";

/** Match route boundaries, never substrings (e.g. /settings is not /settings-other). */
export function windowBelongsToLink(window: ShellWindow, target: string): boolean {
  const path = window.location?.split(/[?#]/)[0];
  return path === target || (target !== "/" && path?.startsWith(`${target}/`) === true);
}

export function appForWindow(
  item: ShellWindow,
  apps: readonly ShellApp[],
  activityTitle = "Activity",
): ShellApp | undefined {
  const parent = apps.find(app => !app.subapp &&
    (item.id.split("#")[0] === `app:${app.id}` || item.id === app.path || windowBelongsToLink(item, app.path)));
  if (parent && item.runtimeSubappId) {
    const subapp = apps.find(app => app.subapp?.parent === parent.id && app.subapp.id === item.runtimeSubappId);
    if (subapp) return subapp;
  }
  const matched = parent ?? apps.find(app => item.id === `app:${app.id}` || item.id === app.path)
    ?? apps.find(app => windowBelongsToLink(item, app.path));
  if (matched) return matched;
  // The Activity log is a shell page, not an installed app. Give its dock,
  // taskbar and switcher entries the real Activity artwork instead of the
  // generic fallback glyph.
  if (windowBelongsToLink(item, "/activity")) {
    return { id: "activity", title: activityTitle, path: "/activity", launchable: true, system: true, kind: "app" };
  }
  return undefined;
}
