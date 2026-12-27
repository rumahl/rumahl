import { useSyncExternalStore } from "react";

/** Per-app icon badge counters (the rumahl OS equivalent of an app badge). */
export interface AppBadgeState {
  /** Counters explicitly set by an app through the OS bridge. */
  explicit: Readonly<Record<string, number>>;
  /** Unread notifications currently shown for an app. */
  notifications: Readonly<Record<string, number>>;
}

const EMPTY: AppBadgeState = { explicit: {}, notifications: {} };
const STORAGE_KEY = "rumahl.app.badges";
const MAX_BADGE = 9999;
const listeners = new Set<() => void>();
let state: AppBadgeState = load();

function normalize(count: unknown): number {
  const value = typeof count === "number" && Number.isFinite(count) ? Math.floor(count) : 0;
  return Math.max(0, Math.min(MAX_BADGE, value));
}

function load(): AppBadgeState {
  if (typeof localStorage === "undefined") return EMPTY;
  try {
    const parsed: unknown = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? "{}");
    if (!parsed || typeof parsed !== "object") return EMPTY;
    const explicit: Record<string, number> = {};
    for (const [id, count] of Object.entries(parsed as Record<string, unknown>)) {
      const safe = normalize(count);
      if (id && safe > 0) explicit[id] = safe;
    }
    return { explicit, notifications: {} };
  } catch {
    return EMPTY;
  }
}

function persist(next: AppBadgeState): void {
  try {
    if (Object.keys(next.explicit).length > 0) localStorage.setItem(STORAGE_KEY, JSON.stringify(next.explicit));
    else localStorage.removeItem(STORAGE_KEY);
  } catch { /* private storage keeps the in-memory copy */ }
}

function publish(next: AppBadgeState, save = false): void {
  state = next;
  if (save) persist(next);
  for (const listener of listeners) listener();
}

export function setAppBadge(appId: string, count: number): number {
  if (!appId) return 0;
  const value = normalize(count);
  if (value === (state.explicit[appId] ?? 0)) return value;
  const explicit = { ...state.explicit };
  if (value > 0) explicit[appId] = value;
  else delete explicit[appId];
  publish({ ...state, explicit }, true);
  return value;
}

export function clearAppBadge(appId: string): void {
  setAppBadge(appId, 0);
}

/** Replaces the notification-derived counts; explicit app badges take priority. */
export function syncNotificationBadges(counts: Readonly<Record<string, number>>): void {
  const notifications: Record<string, number> = {};
  for (const [id, count] of Object.entries(counts)) {
    const value = normalize(count);
    if (id && value > 0) notifications[id] = value;
  }
  const keys = Object.keys(notifications);
  if (keys.length === Object.keys(state.notifications).length &&
      keys.every(id => state.notifications[id] === notifications[id])) return;
  publish({ ...state, notifications });
}

export function badgeForApp(badges: AppBadgeState, appId: string | undefined): number {
  if (!appId) return 0;
  return badges.explicit[appId] ?? badges.notifications[appId] ?? 0;
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

export function useAppBadges(): AppBadgeState {
  return useSyncExternalStore(subscribe, () => state, () => EMPTY);
}

/** Formats the visible icon counter (99+ above the two-digit range). */
export function badgeLabel(count: number): string {
  return count > 99 ? "99+" : String(count);
}
