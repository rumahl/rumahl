import { useCallback, useEffect, useRef, useState } from "react";
import { fetchSystemUpdates, type SystemUpdateStatus } from "../apps/system-updates";
import type { ShellRequest } from "../snapshot-client";

export function systemUpdateInProgress(status: SystemUpdateStatus | null): boolean {
  return Boolean(status?.checking || status?.installing ||
    (!status?.error && (status?.chainTarget || (status?.download && !status.download.ready))));
}

function keepDownloadProgress(previous: SystemUpdateStatus | null, next: SystemUpdateStatus): SystemUpdateStatus {
  const before = previous?.download;
  const after = next.download;
  if (before && after && before.version === after.version && !before.ready && !after.ready &&
      !previous?.error && !next.error && before.bytes > after.bytes) {
    return { ...next, download: { ...after, bytes: before.bytes } };
  }
  return next;
}

export function useSystemUpdateStatus(request: ShellRequest | undefined, busy = false) {
  const [status, setStatus] = useState<SystemUpdateStatus | null>(null);
  const [failed, setFailed] = useState(false);
  const generation = useRef(0);

  const accept = useCallback((value: SystemUpdateStatus) => {
    generation.current += 1;
    setStatus((previous) => keepDownloadProgress(previous, value));
    setFailed(false);
  }, []);

  useEffect(() => {
    if (!request) return;
    const controller = new AbortController();
    let timer: number | undefined;
    const poll = async () => {
      const current = generation.current;
      let active = busy;
      try {
        const value = await fetchSystemUpdates(request, controller.signal);
        if (!value) throw new Error("Missing update status");
        active ||= systemUpdateInProgress(value);
        if (!controller.signal.aborted && current === generation.current) {
          setStatus((previous) => keepDownloadProgress(previous, value));
          setFailed(false);
        }
      } catch {
        if (!controller.signal.aborted && current === generation.current) setFailed(true);
      } finally {
        if (!controller.signal.aborted) timer = window.setTimeout(poll, active ? 1000 : 5000);
      }
    };
    void poll();
    return () => {
      controller.abort();
      window.clearTimeout(timer);
    };
  }, [busy, request]);

  return { status, failed: !request || failed, accept };
}
