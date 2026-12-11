import { useEffect, useSyncExternalStore } from "react";
import type { ShellRequest } from "../snapshot-client";
import { useShell } from "../shell/ShellContext";

const KEY = "rumahl.store.updates.v1";

export interface StoreUpdateSettings {
  /** Install available updates without asking. */
  all: boolean;
  /** Per-app override; missing means "follow the global switch". */
  apps: Readonly<Record<string, boolean>>;
}

const OFF: StoreUpdateSettings = { all: false, apps: {} };
let cached: StoreUpdateSettings | null = null;
/** Set by the hook so the setters can persist to the OS. */
let remote: ShellRequest | null = null;
const listeners = new Set<() => void>();

function parse(value: string | null): StoreUpdateSettings {
  if (!value) return OFF;
  try {
    const raw = JSON.parse(value) as { all?: unknown; apps?: unknown };
    const apps: Record<string, boolean> = {};
    if (raw.apps && typeof raw.apps === "object" && !Array.isArray(raw.apps)) {
      for (const [id, enabled] of Object.entries(raw.apps as Record<string, unknown>)) {
        if (typeof enabled === "boolean" && /^[A-Za-z0-9._-]{1,255}$/.test(id)) apps[id] = enabled;
      }
    }
    return { all: raw.all === true, apps };
  } catch {
    return OFF;
  }
}

function notify(): void {
  for (const listener of listeners) listener();
}

function read(): StoreUpdateSettings {
  if (cached === null) {
    try { cached = parse(localStorage.getItem(KEY)); } catch { cached = OFF; }
  }
  return cached;
}

function write(value: StoreUpdateSettings): void {
  cached = value;
  try { localStorage.setItem(KEY, JSON.stringify(value)); } catch { /* keep session state */ }
  notify();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  const onStorage = (event: StorageEvent) => {
    if (event.key !== KEY) return;
    cached = null;
    notify();
  };
  window.addEventListener("storage", onStorage);
  return () => {
    listeners.delete(listener);
    window.removeEventListener("storage", onStorage);
  };
}

/** Global update policy plus per-app overrides, stored on this device. */
function parseRemote(value: unknown): StoreUpdateSettings | null {
  if (!value || typeof value !== "object") return null;
  const raw = value as { all?: unknown; apps?: unknown };
  if (typeof raw.all !== "boolean" || !raw.apps || typeof raw.apps !== "object" || Array.isArray(raw.apps)) return null;
  const apps: Record<string, boolean> = {};
  for (const [id, enabled] of Object.entries(raw.apps as Record<string, unknown>)) {
    if (typeof enabled === "boolean" && /^[A-Za-z0-9._-]{1,255}$/.test(id)) apps[id] = enabled;
  }
  return { all: raw.all, apps };
}

async function loadRemotePolicy(request: ShellRequest): Promise<StoreUpdateSettings | null> {
  const response = await request("/api/v1/shell/store/updates", {
    cache: "no-store", credentials: "same-origin", headers: { Accept: "application/json" }
  });
  if (!response.ok) return null;
  return parseRemote(await response.json());
}

async function saveRemotePolicy(request: ShellRequest, value: StoreUpdateSettings): Promise<void> {
  await request("/api/v1/shell/store/updates", {
    method: "PUT", cache: "no-store", credentials: "same-origin",
    headers: { Accept: "application/json", "Content-Type": "application/json" },
    body: JSON.stringify({ all: value.all, apps: value.apps })
  });
}

/**
 * Global update policy plus per-app overrides. The OS owns the policy; the
 * local cache is the first paint and an offline fallback. The OS scheduler
 * applies automatic updates.
 */
export function useStoreUpdateSettings(): StoreUpdateSettings {
  const { live } = useShell();
  useEffect(() => {
    remote = live?.request ?? null;
    if (!live) return;
    let cancelled = false;
    void (async () => {
      const fetched = await loadRemotePolicy(live.request).catch(() => null);
      if (!fetched || cancelled) return;
      const local = read();
      const localHas = local.all || Object.keys(local.apps).length > 0;
      const remoteHas = fetched.all || Object.keys(fetched.apps).length > 0;
      if (!remoteHas && localHas) {
        await saveRemotePolicy(live.request, local).catch(() => {});
        return;
      }
      cached = fetched;
      notify();
    })();
    return () => { cancelled = true; };
  }, [live]);
  return useSyncExternalStore(subscribe, read, () => OFF);
}

/** Non-React access (background update checks, tests). */
export function getStoreUpdateSettings(): StoreUpdateSettings {
  return read();
}

function persist(next: StoreUpdateSettings): void {
  write(next);
  if (remote) void saveRemotePolicy(remote, next).catch(() => { /* cache keeps it */ });
}

export function setAutoUpdateAll(enabled: boolean): void {
  const current = read();
  persist({ all: enabled, apps: current.apps });
}

/** `null` removes the override so the app follows the global switch again. */
export function setAppAutoUpdate(id: string, enabled: boolean | null): void {
  const current = read();
  const apps = { ...current.apps };
  if (enabled === null) delete apps[id]; else apps[id] = enabled;
  persist({ all: current.all, apps });
}

export function autoUpdateEnabledFor(settings: StoreUpdateSettings, id: string): boolean {
  return settings.apps[id] ?? settings.all;
}

export function hasAutoUpdateOverride(settings: StoreUpdateSettings, id: string): boolean {
  return settings.apps[id] !== undefined;
}
