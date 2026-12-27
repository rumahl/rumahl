import { useSyncExternalStore } from "react";

const KEY = "rumahl.accessibility";
const EVENT = "rumahl:accessibility";
const DEFAULTS = { strongFocus: false, underlineLinks: false, strongText: false };

type AccessibilityPreferences = typeof DEFAULTS;

let current = DEFAULTS;
let serialized: string | null | undefined;

function read(): AccessibilityPreferences {
  try {
    const next = localStorage.getItem(KEY);
    if (next === serialized) return current;
    serialized = next;
    const value = next ? JSON.parse(next) : null;
    current = {
      strongFocus: value?.strongFocus === true,
      underlineLinks: value?.underlineLinks === true,
      strongText: value?.strongText === true,
    };
  } catch {
    // Keep the in-memory settings if storage is unavailable or malformed.
  }
  return current;
}

function subscribe(callback: () => void): () => void {
  const onStorage = (event: StorageEvent) => { if (event.key === KEY || event.key === null) callback(); };
  window.addEventListener(EVENT, callback);
  window.addEventListener("storage", onStorage);
  return () => {
    window.removeEventListener(EVENT, callback);
    window.removeEventListener("storage", onStorage);
  };
}

export function setAccessibilityPreference(key: keyof AccessibilityPreferences, value: boolean): void {
  current = { ...read(), [key]: value };
  try {
    const next = JSON.stringify(current);
    localStorage.setItem(KEY, next);
    serialized = next;
  } catch { /* The preference still applies for this session. */ }
  window.dispatchEvent(new Event(EVENT));
}

export function useAccessibilityPreferences(): AccessibilityPreferences {
  return useSyncExternalStore(subscribe, read, () => DEFAULTS);
}
