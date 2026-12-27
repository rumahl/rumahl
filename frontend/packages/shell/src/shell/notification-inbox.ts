import { useEffect, useSyncExternalStore } from "react";

interface WebNotification {
  id: string;
  appId: string;
  source: string;
  title: string;
  body: string;
  createdAt: number;
}

const empty: readonly WebNotification[] = [];
const records = new Map<string, readonly WebNotification[]>();
const listeners = new Set<() => void>();
const storageKey = (owner: string) => `rumahl.notifications.${owner}`;
const emit = () => listeners.forEach(listener => listener());
function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}
function load(owner: string) {
  if (records.has(owner)) return;
  let entries: readonly WebNotification[] = empty;
  try {
    const raw: unknown = JSON.parse(localStorage.getItem(storageKey(owner)) ?? "[]");
    if (Array.isArray(raw)) entries = raw.filter((item): item is WebNotification => item &&
      typeof item.id === "string" && typeof item.appId === "string" && typeof item.source === "string" &&
      typeof item.title === "string" && typeof item.body === "string" && Number.isSafeInteger(item.createdAt));
  } catch { /* The inbox still works without local storage. */ }
  records.set(owner, entries);
  emit();
}
function save(owner: string, entries: readonly WebNotification[]) {
  records.set(owner, entries);
  try { localStorage.setItem(storageKey(owner), JSON.stringify(entries)); } catch { /* Keep the in-memory copy. */ }
  emit();
}
export function keepWebNotification(owner: string, entry: WebNotification) {
  load(owner);
  save(owner, [entry, ...(records.get(owner) ?? empty).filter(old => old.id !== entry.id)]);
}
export function dismissWebNotification(owner: string, id: string) {
  load(owner);
  save(owner, (records.get(owner) ?? empty).filter(entry => entry.id !== id));
}
export function useWebNotifications(owner: string | null) {
  useEffect(() => { if (owner) load(owner); }, [owner]);
  return useSyncExternalStore(subscribe, () => owner ? records.get(owner) ?? empty : empty, () => empty);
}
