import { useSyncExternalStore } from "react";
import type { ShellRequest } from "../snapshot-client";
import { browserProfile } from "../preferences/storage";
import type { StoreAppEntry, StoreSource } from "../store/sources";
import type { InstalledApp } from "./client";

export interface StoreUpdate {
  appId: string;
  entry: StoreAppEntry;
  installedVersion: string;
  version: string;
}

export interface StoreUpdateState {
  checking: boolean;
  checkedAt: number;
  updates: readonly StoreUpdate[];
  failed: boolean;
}

const EMPTY: StoreUpdateState = { checking: false, checkedAt: 0, updates: [], failed: false };
let state: StoreUpdateState = EMPTY;
const listeners = new Set<() => void>();
let inFlight: Promise<readonly StoreUpdate[]> | null = null;

function publish(next: StoreUpdateState): void {
  state = next;
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function useStoreUpdates(): StoreUpdateState {
  return useSyncExternalStore(subscribe, () => state, () => EMPTY);
}

/** Current result without a React render (used after an awaited check). */
export function getStoreUpdateState(): StoreUpdateState {
  return state;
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

/**
 * Matches installed apps against store entries and returns the ones with a
 * newer version. When several sources publish the same app, the highest
 * version wins.
 */
export function findUpdates(installed: readonly InstalledApp[], entries: readonly StoreAppEntry[]): StoreUpdate[] {
  const latest = new Map<string, StoreAppEntry>();
  for (const entry of entries) {
    const current = latest.get(entry.id);
    if (!current || compareVersions(entry.version, current.version) > 0) latest.set(entry.id, entry);
  }
  const updates: StoreUpdate[] = [];
  for (const app of installed) {
    if (app.revoked) continue;
    const entry = latest.get(app.id);
    if (!entry) continue;
    if (compareVersions(entry.version, app.version) <= 0) continue;
    updates.push({ appId: app.id, entry, installedVersion: app.version, version: entry.version });
  }
  return updates.sort((left, right) => left.entry.title.localeCompare(right.entry.title));
}

interface ServerUpdate {
  appId: string;
  title: string;
  sourceId: string;
  sourceName: string;
  version: string;
  installedVersion: string;
  packageUrl: string;
}

function updateEntry(update: ServerUpdate): StoreAppEntry {
  return {
    sourceId: update.sourceId,
    sourceName: update.sourceName,
    id: update.appId,
    title: update.title,
    version: update.version,
    summary: "",
    publisher: "",
    developer: "",
    signed: false,
    packageUrl: update.packageUrl,
    sourceUrl: null,
    categories: [],
    iconUrl: null,
    screenshots: [],
    rating: null,
    downloads: null,
    featured: false,
    permissions: [],
    fullAccess: false,
    lifecycle: "on-demand"
  };
}

function parseServerUpdates(value: unknown): StoreUpdate[] {
  if (!Array.isArray(value)) return [];
  const updates: StoreUpdate[] = [];
  for (const item of value) {
    if (!item || typeof item !== "object") continue;
    const raw = item as Record<string, unknown>;
    if (typeof raw.appId !== "string" || typeof raw.title !== "string" || typeof raw.sourceId !== "string"
      || typeof raw.sourceName !== "string" || typeof raw.version !== "string"
      || typeof raw.installedVersion !== "string" || typeof raw.packageUrl !== "string") continue;
    updates.push({
      appId: raw.appId,
      version: raw.version,
      installedVersion: raw.installedVersion,
      entry: updateEntry({
        appId: raw.appId,
        title: raw.title,
        sourceId: raw.sourceId,
        sourceName: raw.sourceName,
        version: raw.version,
        installedVersion: raw.installedVersion,
        packageUrl: raw.packageUrl
      })
    });
  }
  return updates;
}

/** Refreshes the cached OS update state (the scheduler owns the checks). */
export async function refreshStoreUpdates(request: ShellRequest): Promise<void> {
  try {
    const response = await request("/api/v1/shell/store/updates/state", {
      cache: "no-store", credentials: "same-origin", headers: { Accept: "application/json" }
    });
    if (!response.ok) return;
    const body = await response.json() as { updates?: unknown; failed?: unknown; checkedAt?: unknown };
    const updates = parseServerUpdates(body.updates);
    const failed = Array.isArray(body.failed) && body.failed.length > 0;
    const checkedAt = typeof body.checkedAt === "number" && body.checkedAt > 0 ? body.checkedAt * 1000 : Date.now();
    publish({ checking: false, checkedAt, updates, failed });
  } catch {
    // Keep the last known state; the next poll retries.
  }
}

/**
 * Asks the OS for available updates. The platform owns the store sources, so
 * the indexes are fetched and compared server-side; the shell only displays
 * the result.
 */
export async function checkStoreUpdates(
  request: ShellRequest,
  _sources?: readonly StoreSource[],
  _installed?: readonly InstalledApp[],
  options: { force?: boolean } = {}
): Promise<readonly StoreUpdate[]> {
  if (inFlight) return inFlight;
  if (!options.force && state.checkedAt && Date.now() - state.checkedAt < 60_000) return state.updates;
  publish({ ...state, checking: true });
  inFlight = (async () => {
    try {
      const response = await request(`/api/v1/shell/store/updates/check?device=${encodeURIComponent(browserProfile().id)}`, {
        method: "POST",
        cache: "no-store",
        credentials: "same-origin",
        headers: { Accept: "application/json", "Content-Type": "application/json" },
        body: "{}"
      });
      if (!response.ok) throw new Error("store updates unavailable");
      const body = await response.json() as { updates?: unknown; failed?: unknown };
      const updates = parseServerUpdates(body.updates);
      const failed = Array.isArray(body.failed) && body.failed.length > 0;
      publish({ checking: false, checkedAt: Date.now(), updates, failed });
      return updates;
    } catch {
      publish({ checking: false, checkedAt: Date.now(), updates: [], failed: true });
      return [] as const;
    } finally {
      inFlight = null;
    }
  })();
  return inFlight;
}

/** Clears the cached result (e.g. after an install) so the next check refetches. */
export function invalidateStoreUpdates(): void {
  publish({ ...state, checkedAt: 0 });
}
