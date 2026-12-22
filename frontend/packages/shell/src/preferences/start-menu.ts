import { useSyncExternalStore } from "react";

export interface StartMenuPreferences {
  /** Show recently used apps above the app grid. */
  showRecent: boolean;
  /** Show workspace app folders alongside the app grid. */
  showFolders: boolean;
}

export const defaultStartMenuPreferences: StartMenuPreferences = Object.freeze({
  showRecent: true,
  showFolders: true
});

const STORAGE_KEY = "rumahl.start-menu.v1";
const CHANGE_EVENT = "rumahl:start-menu-changed";

function normalize(value: unknown): StartMenuPreferences {
  if (!value || typeof value !== "object" || Array.isArray(value)) return defaultStartMenuPreferences;
  const record = value as { showRecent?: unknown; showFolders?: unknown };
  return {
    showRecent: typeof record.showRecent === "boolean" ? record.showRecent : true,
    showFolders: typeof record.showFolders === "boolean" ? record.showFolders : true
  };
}

let memoryRaw: string | null = null;
let lastRaw: string | null | undefined;
let cached: StartMenuPreferences = defaultStartMenuPreferences;

function readRaw(): string | null {
  try {
    return localStorage.getItem(STORAGE_KEY);
  } catch {
    return memoryRaw;
  }
}

function parseStored(raw: string | null): StartMenuPreferences {
  if (raw === null) return defaultStartMenuPreferences;
  try {
    return normalize(JSON.parse(raw));
  } catch {
    return defaultStartMenuPreferences;
  }
}

function snapshot(): StartMenuPreferences {
  const raw = readRaw();
  if (raw === lastRaw) return cached;
  lastRaw = raw;
  cached = parseStored(raw);
  return cached;
}

function emit() {
  if (typeof window !== "undefined") window.dispatchEvent(new Event(CHANGE_EVENT));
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

export function setStartMenuPreferences(patch: Partial<StartMenuPreferences>) {
  const next = normalize({ ...snapshot(), ...patch });
  const raw = JSON.stringify({ version: 1, ...next });
  memoryRaw = raw;
  try { localStorage.setItem(STORAGE_KEY, raw); } catch { /* Storage remains in memory. */ }
  lastRaw = readRaw();
  cached = next;
  emit();
}

export function resetStartMenuPreferences() {
  setStartMenuPreferences(defaultStartMenuPreferences);
}

export function useStartMenuPreferences() {
  const preferences = useSyncExternalStore(subscribe, snapshot, () => defaultStartMenuPreferences);
  return {
    preferences,
    isDefault: preferences.showRecent === defaultStartMenuPreferences.showRecent &&
      preferences.showFolders === defaultStartMenuPreferences.showFolders,
    setShowRecent: (showRecent: boolean) => setStartMenuPreferences({ showRecent }),
    setShowFolders: (showFolders: boolean) => setStartMenuPreferences({ showFolders }),
    reset: resetStartMenuPreferences
  };
}
