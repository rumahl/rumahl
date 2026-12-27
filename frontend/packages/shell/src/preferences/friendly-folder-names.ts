import { useEffect, useState } from "react";

/** Whether Files presents friendly folder names and links instead of raw OS names. */
const KEY = "rumahl.files.friendly-folder-names";
const EVENT = "rumahl:friendly-folder-names";

export function readFriendlyFolderNames(): boolean {
  try {
    return localStorage.getItem(KEY) !== "false";
  } catch {
    return true;
  }
}

export function writeFriendlyFolderNames(enabled: boolean): void {
  try {
    localStorage.setItem(KEY, enabled ? "true" : "false");
  } catch {
    /* private mode: the switch still works for this page through the event */
  }
  window.dispatchEvent(new Event(EVENT));
}

/** Device-local friendly folder names switch, with same-tab and cross-tab updates. */
export function useFriendlyFolderNames(): readonly [boolean, (enabled: boolean) => void] {
  const [enabled, setEnabled] = useState(readFriendlyFolderNames);
  useEffect(() => {
    const update = () => setEnabled(readFriendlyFolderNames());
    window.addEventListener(EVENT, update);
    window.addEventListener("storage", update);
    return () => {
      window.removeEventListener(EVENT, update);
      window.removeEventListener("storage", update);
    };
  }, []);
  return [enabled, writeFriendlyFolderNames] as const;
}
