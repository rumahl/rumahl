import { useEffect } from "react";
import { useShell } from "../shell/ShellContext";
import { CATALOG_REFRESH_EVENT } from "./AppCatalog";
import { refreshStoreUpdates } from "./updates";

/**
 * Displays the OS update state. The platform scheduler performs the checks and
 * automatic installs; the shell only refreshes the cached result.
 */
export function StoreUpdater() {
  const { live } = useShell();
  useEffect(() => {
    if (!live) return;
    let disposed = false;
    const refresh = () => {
      if (!disposed) void refreshStoreUpdates(live.request);
    };
    refresh();
    const timer = window.setInterval(refresh, 60_000);
    window.addEventListener(CATALOG_REFRESH_EVENT, refresh);
    return () => {
      disposed = true;
      window.clearInterval(timer);
      window.removeEventListener(CATALOG_REFRESH_EVENT, refresh);
    };
  }, [live]);
  return null;
}
