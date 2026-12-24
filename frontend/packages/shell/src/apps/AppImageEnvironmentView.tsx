import { useEffect, useState } from "react";
import { useI18n } from "../i18n";
import { browserProfile } from "../preferences/storage";
import { useShell } from "../shell/ShellContext";
import { LoadingStatus } from "../components/LoadingStatus";
import { fetchAppImageEnvironment, type AppImageEnvironment, type InstalledApp } from "./client";

/**
 * The recorded environment of a container app's image, captured at import
 * time. Only rendered in advanced mode or above; the server independently
 * enforces that gate, and names that could carry a credential never reach
 * this component at all.
 */
export function AppImageEnvironmentView({ app }: { app: InstalledApp }) {
  const { live } = useShell();
  const { t } = useI18n();
  const [environment, setEnvironment] = useState<AppImageEnvironment | null>(null);
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    if (!live) return;
    const controller = new AbortController();
    setEnvironment(null);
    setFailed(false);
    fetchAppImageEnvironment(live.request, app, browserProfile().id, controller.signal)
      .then((value) => { if (!controller.signal.aborted) setEnvironment(value); })
      .catch(() => { if (!controller.signal.aborted) setFailed(true); });
    return () => controller.abort();
  }, [live, app.id, app.installationId, app.version]);
  return <section className="app-image" data-app-id={app.id}>
    <h3 className="section-title">{t("appSettings.imageTitle")}</h3>
    <div className="settings-group">
      {failed
        ? <div className="setting"><div className="copy"><p role="alert">{t("appSettings.imageUnavailable")}</p></div></div>
        : !environment
          ? <div className="setting"><div className="copy"><LoadingStatus className="loading-status--inline" label={t("apps.loading")} /></div></div>
          : <>
              <div className="setting setting--value">
                <div className="copy"><strong>{t("appSettings.imageTitle")}</strong></div>
                <div className="visual"><code>{environment.image ?? t("appSettings.imageNone")}</code></div>
              </div>
              {environment.entries.length === 0
                ? <div className="setting"><div className="copy"><p>{t("appSettings.imageEmpty")}</p></div></div>
                : environment.entries.map((entry) =>
                    <div className="setting setting--value" data-image-variable={entry.name} key={entry.name}>
                      <div className="copy"><strong><code>{entry.name}</code></strong></div>
                      <div className="visual"><code>{entry.value}</code></div>
                    </div>)}
            </>}
    </div>
  </section>;
}
