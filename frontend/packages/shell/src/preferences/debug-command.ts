import { useEffect, useState } from "react";

/** Where the developer-mode streaming diagnostics are enabled for this device. */
const KEY = "rumahl.streaming.debug-command";
const EVENT = "rumahl:streaming-debug-command";

/** Whether the diagnostics shortcut is enabled on this device. */
export function readDebugCommand(): boolean {
  try {
    return localStorage.getItem(KEY) === "true";
  } catch {
    return false;
  }
}

/** Persist the diagnostics shortcut switch and wake every mounted stream. */
export function writeDebugCommand(enabled: boolean): void {
  try {
    localStorage.setItem(KEY, enabled ? "true" : "false");
  } catch {
    /* private mode: the switch still works for this page through the event */
  }
  window.dispatchEvent(new Event(EVENT));
}

/** The device-local switch, with same-tab and cross-tab updates. */
export function useDebugCommand(): readonly [boolean, (enabled: boolean) => void] {
  const [enabled, setEnabled] = useState(readDebugCommand);
  useEffect(() => {
    const update = () => setEnabled(readDebugCommand());
    window.addEventListener(EVENT, update);
    window.addEventListener("storage", update);
    return () => {
      window.removeEventListener(EVENT, update);
      window.removeEventListener("storage", update);
    };
  }, []);
  return [enabled, writeDebugCommand] as const;
}
