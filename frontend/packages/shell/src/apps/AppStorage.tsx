import { useEffect, useState } from "react";
import { useI18n } from "../i18n";
import { browserProfile } from "../preferences/storage";
import { useShell } from "../shell/ShellContext";
import { LoadingStatus } from "../components/LoadingStatus";
import { fetchAppStorage, type AppStorage as Storage, type InstalledApp } from "./client";

/**
 * Measured storage of an app's private data directory against its configured
 * quota. Advanced-mode diagnostics, like the data browser it belongs to; the
 * server enforces the same gate.
 */
export function AppStorage({ app }: { app: InstalledApp }) {
  const { live } = useShell();
  const { t, locale } = useI18n();
  const [storage, setStorage] = useState<Storage | null>(null);
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    if (!live) return;
    const controller = new AbortController();
    setStorage(null);
    setFailed(false);
    fetchAppStorage(live.request, app, browserProfile().id, controller.signal)
      .then((value) => { if (!controller.signal.aborted) setStorage(value); })
      .catch(() => { if (!controller.signal.aborted) setFailed(true); });
    return () => controller.abort();
  }, [live, app.id, app.installationId, app.version]);
  const format = (bytes: number) => new Intl.NumberFormat(locale, { maximumFractionDigits: 1 }).format(bytes / (1024 * 1024));
  return <section className="app-storage" data-app-id={app.id}>
    <h3 className="section-title">{t("appSettings.storageTitle")}</h3>
    <div className="settings-group">
      {failed
        ? <div className="setting"><div className="copy"><p role="alert">{t("appSettings.storageUnavailable")}</p></div></div>
        : !storage
          ? <div className="setting"><div className="copy"><LoadingStatus className="loading-status--inline" label={t("appSettings.storageLoading")} /></div></div>
          : <div className="setting">
              <div className="copy">
                <p>{t("appSettings.storageUsage", { used: format(storage.usedBytes), quota: format(storage.quotaBytes) })}</p>
                {storage.dynamic ? <p className="app-storage__dynamic">{t("appSettings.storageDynamic")}</p> : null}
              </div>
              <div className="visual app-storage__visual">
                <progress
                  max={storage.quotaBytes}
                  value={Math.min(storage.usedBytes, storage.quotaBytes)}
                  aria-label={t("appSettings.storageTitle")}
                />
              </div>
            </div>}
    </div>
  </section>;
}
