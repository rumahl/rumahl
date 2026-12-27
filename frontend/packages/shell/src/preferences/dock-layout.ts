import { useSyncExternalStore } from "react";

export type OpenAppsDisplay = "grouped" | "inline" | "hidden";

/** Default dock: Activity Manager and Settings, with open apps in their own group. */
export const defaultDockApps: readonly string[] = Object.freeze(["tasks", "settings"]);
export const defaultOpenAppsDisplay: OpenAppsDisplay = "grouped";
const STORAGE_KEY = "rumahl.dock.v1";
const STORAGE_VERSION = 2;
const CHANGE_EVENT = "rumahl:dock-changed";
const APP_ID = /^[A-Za-z0-9._-]{1,255}$/;
const MAX_APPS = 32;

const DOCK_ITEM_DRAG = "application/x-rumahl-dock-item";
const DOCK_LIBRARY_DRAG = "application/x-rumahl-dock-library";

export type DockDragSource = "dock" | "library";
export interface DockDragPayload { appId: string; source: DockDragSource }

/** Keep only safe, unique app ids. */
export function normalizeDockApps(value: unknown): string[] {
  if (!Array.isArray(value)) return [...defaultDockApps];
  const seen = new Set<string>();
  const result: string[] = [];
  for (const entry of value) {
    if (typeof entry !== "string" || !APP_ID.test(entry) || seen.has(entry)) continue;
    seen.add(entry);
    result.push(entry);
    if (result.length >= MAX_APPS) break;
  }
  return result;
}

function normalizeOpenAppsDisplay(value: unknown): OpenAppsDisplay {
  return value === "inline" || value === "hidden" || value === "grouped"
    ? value
    : defaultOpenAppsDisplay;
}

export function insertDockApp(apps: readonly string[], appId: string, index?: number): string[] {
  if (!APP_ID.test(appId)) return normalizeDockApps(apps);
  const current = normalizeDockApps(apps);
  const existing = current.indexOf(appId);
  if (existing >= 0) return moveDockApp(current, appId, index ?? current.length);
  const wanted = index === undefined || !Number.isFinite(index) ? current.length : Math.trunc(index);
  const target = Math.max(0, Math.min(wanted, current.length));
  return [...current.slice(0, target), appId, ...current.slice(target)];
}

/**
 * Move an already pinned app. `index` is an insertion point in the current
 * list (0 = before the first item, length = after the last item).
 */
export function moveDockApp(apps: readonly string[], appId: string, index: number): string[] {
  if (!APP_ID.test(appId)) return normalizeDockApps(apps);
  const current = normalizeDockApps(apps);
  const source = current.indexOf(appId);
  if (source < 0) return insertDockApp(current, appId, index);
  const without = current.filter((id) => id !== appId);
  const wanted = Number.isFinite(index) ? Math.trunc(index) : without.length;
  const adjusted = wanted > source ? wanted - 1 : wanted;
  const target = Math.max(0, Math.min(adjusted, without.length));
  return [...without.slice(0, target), appId, ...without.slice(target)];
}

export function removeDockAppFrom(apps: readonly string[], appId: string): string[] {
  return normalizeDockApps(apps).filter((id) => id !== appId);
}

interface StoredDock {
  apps: readonly string[];
  openAppsDisplay: OpenAppsDisplay;
}

let memoryRaw: string | null = null;
let lastRaw: string | null | undefined;
let cachedApps: readonly string[] = defaultDockApps;
let cachedOpenAppsDisplay: OpenAppsDisplay = defaultOpenAppsDisplay;
let dockEditing = false;
let dockEditShowOpenApps = false;

function readRaw(): string | null {
  try {
    return localStorage.getItem(STORAGE_KEY);
  } catch {
    return memoryRaw;
  }
}

function parseStored(raw: string | null): StoredDock {
  if (raw === null) return { apps: defaultDockApps, openAppsDisplay: defaultOpenAppsDisplay };
  try {
    const parsed = JSON.parse(raw) as unknown;
    if (Array.isArray(parsed)) {
      const apps = normalizeDockApps(parsed);
      return { apps: apps.includes("settings") ? apps : [...apps, "settings"], openAppsDisplay: defaultOpenAppsDisplay };
    }
    if (parsed && typeof parsed === "object") {
      const record = parsed as { version?: unknown; apps?: unknown; openAppsDisplay?: unknown };
      const apps = normalizeDockApps(record.apps);
      // Version 1 stored only the editable apps and appended Settings separately.
      const migrated = record.version === 1 && !apps.includes("settings") ? [...apps, "settings"] : apps;
      return { apps: migrated, openAppsDisplay: normalizeOpenAppsDisplay(record.openAppsDisplay) };
    }
  } catch { /* Fall back to defaults below. */ }
  return { apps: defaultDockApps, openAppsDisplay: defaultOpenAppsDisplay };
}

function syncCache() {
  const raw = readRaw();
  if (raw === lastRaw) return;
  lastRaw = raw;
  const stored = parseStored(raw);
  cachedApps = Object.freeze([...stored.apps]);
  cachedOpenAppsDisplay = stored.openAppsDisplay;
}

function snapshot(): readonly string[] {
  syncCache();
  return cachedApps;
}

function openAppsSnapshot(): OpenAppsDisplay {
  syncCache();
  return cachedOpenAppsDisplay;
}

function emit() {
  if (typeof window !== "undefined") window.dispatchEvent(new Event(CHANGE_EVENT));
}

function commit(nextApps: readonly string[], nextOpenAppsDisplay: OpenAppsDisplay = cachedOpenAppsDisplay) {
  syncCache();
  const apps = normalizeDockApps(nextApps);
  const openAppsDisplay = normalizeOpenAppsDisplay(nextOpenAppsDisplay);
  const raw = JSON.stringify({ version: STORAGE_VERSION, apps, openAppsDisplay });
  memoryRaw = raw;
  try { localStorage.setItem(STORAGE_KEY, raw); } catch { /* Storage remains in memory. */ }
  lastRaw = readRaw();
  cachedApps = Object.freeze([...apps]);
  cachedOpenAppsDisplay = openAppsDisplay;
  emit();
}

function subscribe(listener: () => void) {
  if (typeof window === "undefined") return () => undefined;
  const onCustom = () => listener();
  const onStorage = (event: StorageEvent) => {
    if (event.key === STORAGE_KEY || event.key === null) listener();
  };
  window.addEventListener(CHANGE_EVENT, onCustom);
  window.addEventListener("storage", onStorage);
  return () => {
    window.removeEventListener(CHANGE_EVENT, onCustom);
    window.removeEventListener("storage", onStorage);
  };
}

export function getDockUserApps(): string[] {
  return [...snapshot()];
}

export function setDockUserApps(apps: readonly string[]) {
  commit(apps, openAppsSnapshot());
}

export function addDockApp(appId: string, index?: number) {
  commit(insertDockApp(snapshot(), appId, index), openAppsSnapshot());
}

export function moveDockAppTo(appId: string, index: number) {
  commit(moveDockApp(snapshot(), appId, index), openAppsSnapshot());
}

export function removeDockApp(appId: string) {
  commit(removeDockAppFrom(snapshot(), appId), openAppsSnapshot());
}

export function resetDockApps() {
  commit(defaultDockApps, defaultOpenAppsDisplay);
}

export function setOpenAppsDisplay(display: OpenAppsDisplay) {
  commit(snapshot(), display);
}

/** Dock customization is an explicit mode started from the settings page. */
export function isDockEditing(): boolean {
  return dockEditing;
}

export function setDockEditing(editing: boolean) {
  if (dockEditing === editing) return;
  dockEditing = editing;
  if (!editing) dockEditShowOpenApps = false;
  emit();
}

export function useDockEditing(): boolean {
  return useSyncExternalStore(subscribe, isDockEditing, () => false);
}

export function isDockEditShowOpenApps(): boolean {
  return dockEditShowOpenApps;
}

export function setDockEditShowOpenApps(show: boolean) {
  if (dockEditShowOpenApps === show) return;
  dockEditShowOpenApps = show;
  emit();
}

export function useDockEditShowOpenApps(): boolean {
  return useSyncExternalStore(subscribe, isDockEditShowOpenApps, () => false);
}

export function useDockLayout() {
  const apps = useSyncExternalStore(subscribe, snapshot, () => defaultDockApps);
  const openAppsDisplay = useSyncExternalStore(subscribe, openAppsSnapshot, () => defaultOpenAppsDisplay);
  return {
    apps,
    userApps: apps,
    openAppsDisplay,
    setOpenAppsDisplay,
    add: addDockApp,
    move: moveDockAppTo,
    remove: removeDockApp,
    reset: resetDockApps
  };
}

function transferTypes(transfer: DataTransfer | null | undefined): string[] {
  if (!transfer) return [];
  try { return Array.from(transfer.types ?? []); } catch { return []; }
}

export function hasDockDrag(transfer: DataTransfer | null | undefined): boolean {
  const types = transferTypes(transfer);
  return types.includes(DOCK_ITEM_DRAG) || types.includes(DOCK_LIBRARY_DRAG);
}

export function isDockItemDrag(transfer: DataTransfer | null | undefined): boolean {
  return transferTypes(transfer).includes(DOCK_ITEM_DRAG);
}

export function writeDockDrag(transfer: DataTransfer, appId: string, source: DockDragSource) {
  if (!APP_ID.test(appId)) return;
  transfer.effectAllowed = source === "dock" ? "move" : "copy";
  const payload = JSON.stringify({ appId });
  try {
    transfer.setData(source === "dock" ? DOCK_ITEM_DRAG : DOCK_LIBRARY_DRAG, payload);
    transfer.setData("text/plain", appId);
  } catch { /* Ignore restricted drag data. */ }
}

export function readDockDrag(transfer: DataTransfer): DockDragPayload | null {
  const types = transferTypes(transfer);
  const type = types.includes(DOCK_ITEM_DRAG)
    ? DOCK_ITEM_DRAG
    : types.includes(DOCK_LIBRARY_DRAG)
      ? DOCK_LIBRARY_DRAG
      : null;
  if (!type) return null;
  try {
    const raw = transfer.getData(type);
    if (!raw || raw.length > 512) return null;
    const parsed = JSON.parse(raw) as { appId?: unknown };
    if (typeof parsed.appId !== "string" || !APP_ID.test(parsed.appId)) return null;
    return { appId: parsed.appId, source: type === DOCK_ITEM_DRAG ? "dock" : "library" };
  } catch {
    return null;
  }
}
