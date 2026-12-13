import type { ShellApp } from "../apps/useShellApps";
import type { ShellWindow } from "../shell-state";

/** Match route boundaries, never substrings (e.g. /settings is not /settings-other). */
export function windowBelongsToLink(window: ShellWindow, target: string): boolean {
  const path = window.location?.split(/[?#]/)[0];
  return path === target || (target !== "/" && path?.startsWith(`${target}/`) === true);
}

export function appForWindow(item: ShellWindow, apps: readonly ShellApp[]) {
  return apps.find(app => item.id === `app:${app.id}` || item.id === app.path)
    ?? apps.find(app => windowBelongsToLink(item, app.path));
}
