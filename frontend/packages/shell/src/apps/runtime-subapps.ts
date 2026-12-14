import { useEffect, useSyncExternalStore } from "react";
import { useOptionalWorkspace } from "../preferences/Workspace";

export interface RuntimeSubapp {
  id: string;
  title: string;
  pinned: boolean;
  icon?: string;
}

type Inventory = Readonly<Record<string, readonly RuntimeSubapp[]>>;
const EMPTY: Inventory = {};
const cache = new Map<string, Inventory>();
const listeners = new Set<() => void>();
const PREFIX = "rumahl.runtime.subapps.";
export const SUBAPP_ID = /^[a-f0-9]{32}$/;
const APP_ID = /^[A-Za-z0-9._-]{1,255}$/;
// SHA-256 prefixes of the two Selkies desktop launcher filenames. Older
// runtimes reported them without a filename, including in the cached catalog.
const BUILTIN_LAUNCHERS = new Set(["09b2c5b243d1958d6eb05b7c5d013266", "515387b9820f4cf54afb2f999f55e0fe"]);

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

export function parseRuntimeSubapps(value: unknown): RuntimeSubapp[] {
  if (!Array.isArray(value)) return [];
  return value.slice(0, 64).flatMap((record: unknown) => {
    if (!record || typeof record !== "object" || !("id" in record) || typeof record.id !== "string" ||
      !SUBAPP_ID.test(record.id) || BUILTIN_LAUNCHERS.has(record.id) || !("title" in record) || typeof record.title !== "string" ||
      !record.title.trim() || record.title.length > 128) return [];
    const icon = "icon" in record && typeof record.icon === "string" &&
      record.icon.length <= 24_576 && /^iVBORw0KGgo[A-Za-z0-9+/]+={0,2}$/.test(record.icon) ? record.icon : undefined;
    return [{ id: record.id, title: record.title, pinned: "pinned" in record && record.pinned === true, ...(icon ? { icon } : {}) }];
  });
}

function load(owner: string) {
  if (cache.has(owner)) return;
  let inventory: Inventory = EMPTY;
  try {
    const raw: unknown = JSON.parse(localStorage.getItem(PREFIX + owner) ?? "{}");
    if (raw && typeof raw === "object" && !Array.isArray(raw)) {
      inventory = Object.fromEntries(Object.entries(raw).filter(([id]) => APP_ID.test(id))
        .map(([id, entries]) => [id, parseRuntimeSubapps(entries)]));
    }
  } catch { /* The inventory will refill from the runtime. */ }
  cache.set(owner, inventory);
  listeners.forEach(listener => listener());
}

function save(owner: string, appId: string, entries: readonly RuntimeSubapp[]) {
  const previous = cache.get(owner) ?? EMPTY;
  if (JSON.stringify(previous[appId] ?? []) === JSON.stringify(entries)) return;
  const next = { ...previous, [appId]: entries };
  cache.set(owner, next);
  try { localStorage.setItem(PREFIX + owner, JSON.stringify(next)); } catch { /* Keep this session usable. */ }
  listeners.forEach(listener => listener());
}

export function publishRuntimeSubapps(owner: string, appId: string, value: unknown) {
  if (!Array.isArray(value)) return;
  load(owner);
  const old = cache.get(owner)?.[appId] ?? [];
  const entries = parseRuntimeSubapps(value).map(app => ({ ...app, pinned: old.some(item => item.id === app.id && item.pinned) }));
  save(owner, appId, entries);
}

export function pinRuntimeSubapp(owner: string, appId: string, id: string, pinned: boolean) {
  load(owner);
  const entries = cache.get(owner)?.[appId] ?? [];
  save(owner, appId, entries.map(app => app.id === id ? { ...app, pinned } : app));
}

export function runtimeSubappPath(appId: string, subapp: string) {
  const query = new URLSearchParams({ subapp });
  return `/app/${encodeURIComponent(appId)}?${query}`;
}

export function useRuntimeSubapps() {
  const record = useOptionalWorkspace()?.record;
  const owner = record?.ownerId && record.ownerId !== "snapshot" ? record.ownerId : null;
  useEffect(() => { if (owner) load(owner); }, [owner]);
  const inventory = useSyncExternalStore(subscribe, () => owner ? cache.get(owner) ?? EMPTY : EMPTY, () => EMPTY);
  return { owner, inventory };
}
