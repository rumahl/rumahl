import { useEffect } from "react";
import { useShell } from "../shell/ShellContext";
import { resumeStoreInstalls } from "./install-queue";

/**
 * Re-attaches to OS-owned install jobs after a reload: the platform kept
 * installing, the shell only needs the progress again.
 */
export function InstallBridge() {
  const { live } = useShell();
  useEffect(() => {
    if (!live) return;
    resumeStoreInstalls(live.request);
  }, [live]);
  return null;
}
