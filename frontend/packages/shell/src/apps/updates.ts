import type { Theme } from "@rumahl/ui/themes";
import type { ShellRequest } from "../snapshot-client";
import { installTheme } from "../preferences/installed-themes";
import {
  fetchStoreDocument,
  fetchStoreIndex,
  type StoreAppEntry,
  type StoreSource,
  type StoreThemeEntry,
} from "../store/sources";
import type { InstalledApp } from "./client";
import { installStorePackage, type PackageInstallStatus } from "./install-status";
import { rememberStoreAppIcon } from "./AppCatalog";

export interface AppUpdate {
  app: InstalledApp;
  entry: StoreAppEntry;
  installedVersion: string;
  version: string;
}

export interface ThemeUpdate {
  theme: Theme;
  entry: StoreThemeEntry;
  installedVersion: string;
  version: string;
}

export interface AppUpdateCheck {
  updates: AppUpdate[];
  themeUpdates: ThemeUpdate[];
  failedSources: string[];
  checkedAt: number;
}

function versionParts(value: string): number[] {
  const clean = value.trim().replace(/^v/i, "").split(/[-+]/)[0] ?? "";
  return clean.split(".").map((part) => {
    const number = Number.parseInt(part.replace(/[^0-9].*$/, ""), 10);
    return Number.isFinite(number) ? number : 0;
  });
}

/** Numeric version comparison; pre-release suffixes are ignored. */
export function compareVersions(left: string, right: string): number {
  const a = versionParts(left);
  const b = versionParts(right);
  const length = Math.max(a.length, b.length);
  for (let index = 0; index < length; index += 1) {
    const one = a[index] ?? 0;
    const two = b[index] ?? 0;
    if (one !== two) return one > two ? 1 : -1;
  }
  return 0;
}

export function isNewerVersion(next: string, current: string): boolean {
  return compareVersions(next, current) > 0;
}

/**
 * Matches installed apps, system components and themes against every enabled
 * store source. The highest published version wins when several sources carry
 * the same id.
 */
export async function checkAppUpdates(
  request: ShellRequest,
  sources: readonly StoreSource[],
  installed: readonly InstalledApp[],
  signal: AbortSignal,
  themes: readonly Theme[] = [],
): Promise<AppUpdateCheck> {
  const latest = new Map<string, StoreAppEntry>();
  const latestThemes = new Map<string, StoreThemeEntry>();
  const failedSources: string[] = [];
  for (const source of sources.filter((candidate) => candidate.enabled)) {
    try {
      const index = await fetchStoreIndex(request, source, signal);
      for (const entry of index.apps) {
        const current = latest.get(entry.id);
        if (!current || compareVersions(entry.version, current.version) > 0) latest.set(entry.id, entry);
      }
      for (const entry of index.themes) {
        if (!entry.version) continue;
        const current = latestThemes.get(entry.id);
        if (!current?.version || compareVersions(entry.version, current.version) > 0) latestThemes.set(entry.id, entry);
      }
    } catch {
      failedSources.push(source.name || source.url);
    }
  }
  const updates: AppUpdate[] = [];
  for (const app of installed) {
    const entry = latest.get(app.id);
    if (!entry) continue;
    if (entry.iconUrl) rememberStoreAppIcon(app.id, entry.iconUrl);
    if (!isNewerVersion(entry.version, app.version)) continue;
    updates.push({ app, entry, installedVersion: app.version, version: entry.version });
  }
  updates.sort((left, right) => left.entry.title.localeCompare(right.entry.title));
  const themeUpdates: ThemeUpdate[] = [];
  for (const theme of themes) {
    const entry = latestThemes.get(theme.id);
    if (!entry?.version || !entry.packageUrl) continue;
    const installedVersion = theme.version ?? "0.0.0";
    if (!isNewerVersion(entry.version, installedVersion)) continue;
    themeUpdates.push({ theme, entry, installedVersion, version: entry.version });
  }
  themeUpdates.sort((left, right) => left.entry.title.localeCompare(right.entry.title));
  return { updates, themeUpdates, failedSources, checkedAt: Date.now() };
}

/** Installs the newer package for an installed app through the OS import path. */
export async function installAppUpdate(
  request: ShellRequest,
  update: AppUpdate,
  signal: AbortSignal,
  onStatus?: (status: PackageInstallStatus) => void,
): Promise<void> {
  await installStorePackage(request, update.entry, signal, "update", onStatus);
}

/** Installs a newer theme package from a trusted store source. */
export async function installThemeUpdate(
  request: ShellRequest,
  update: ThemeUpdate,
  signal: AbortSignal,
  onStatus?: (status: PackageInstallStatus) => void,
): Promise<void> {
  if (!update.entry.packageUrl) throw new Error("theme package unavailable");
  onStatus?.({ stage: "fetching" });
  const data = await fetchStoreDocument(request, update.entry.packageUrl, signal, 4 * 1024 * 1024,
    onStatus ? (download) => onStatus({ stage: "download", download }) : undefined);
  onStatus?.({ stage: "operation", operationStage: "verifying" });
  installTheme(data, "store");
}
