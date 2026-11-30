const KEY = "rumahl.locked.v1";
export const LOCK_EVENT = "rumahl:lock";
export const UNLOCK_EVENT = "rumahl:unlock";

/** Shared by all tabs and browser restarts: a new tab cannot bypass the lock. */
export function isSessionLocked(): boolean {
  try { return localStorage.getItem(KEY) === "1"; } catch { return false; }
}

export function setSessionLocked(locked: boolean): void {
  try {
    if (locked) localStorage.setItem(KEY, "1");
    else localStorage.removeItem(KEY);
  } catch { /* private mode */ }
}

export function lockSession(): void {
  setSessionLocked(true);
  if (typeof window !== "undefined") window.dispatchEvent(new Event(LOCK_EVENT));
}

export function unlockSession(): void {
  setSessionLocked(false);
  if (typeof window !== "undefined") window.dispatchEvent(new Event(UNLOCK_EVENT));
}
