import { useEffect, useState } from "react";
import { useI18n } from "../i18n";
import { browserProfile } from "../preferences/storage";
import { useShell } from "../shell/ShellContext";
import { LoadingStatus } from "../components/LoadingStatus";
import { Button } from "../components/Button";
import { fetchAppData, type AppData, type InstalledApp } from "./client";

function formatSize(bytes: number, locale: string): string {
  if (bytes < 1024) return `${new Intl.NumberFormat(locale).format(bytes)} B`;
  const units = ["KiB", "MiB", "GiB", "TiB"];
  let value = bytes;
  let unit = -1;
  do {
    value /= 1024;
    unit += 1;
  } while (value >= 1024 && unit < units.length - 1);
  return `${new Intl.NumberFormat(locale, { maximumFractionDigits: value >= 10 ? 0 : 1 }).format(value)} ${units[unit]}`;
}

/**
 * Read-only browser for an app's private data directory. Only rendered in
 * advanced mode or above; the server independently enforces that gate.
 */
export function AppDataBrowser({ app, heading = true }: { app: InstalledApp; heading?: boolean }) {
  const { live } = useShell();
  const { t, locale } = useI18n();
  const device = browserProfile().id;
  const [path, setPath] = useState("");
  const [data, setData] = useState<AppData | null>(null);
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    if (!live) return;
    const controller = new AbortController();
    setData(null);
    setFailed(false);
    fetchAppData(live.request, app, path, device, controller.signal)
      .then((value) => { if (!controller.signal.aborted) setData(value); })
      .catch(() => { if (!controller.signal.aborted) setFailed(true); });
    return () => controller.abort();
  }, [live, app.id, app.installationId, app.version, path, device]);
  const parent = path.includes("/") ? path.slice(0, path.lastIndexOf("/")) : "";
  return <section className="app-data" data-app-id={app.id}>
    {heading ? <h3 className="section-title">{t("appSettings.dataTitle")}</h3> : null}
    <div className="settings-group app-data__group">
      <div className="setting app-data__path-row">
        <div className="copy"><code className="app-data__path" title={path || "/"}>{path ? `/${path}` : "/"}</code></div>
        <div className="visual">
          {path ? <Button type="button" size="sm" variant="secondary" onClick={() => setPath(parent)}>{t("appSettings.dataUp")}</Button> : null}
        </div>
      </div>
      {failed
        ? <div className="setting"><div className="copy"><p role="alert">{t("appSettings.dataUnavailable")}</p></div></div>
        : !data
          ? <div className="setting"><div className="copy"><LoadingStatus className="loading-status--inline" label={t("apps.loading")} /></div></div>
          : data.kind === "directory"
            ? (data.entries.length === 0
                ? <div className="setting"><div className="copy"><p>{t("appSettings.dataEmpty")}</p></div></div>
                : data.entries.map((entry) =>
                    <button
                      type="button"
                      className="setting app-data__row"
                      key={entry.name}
                      onClick={() => setPath(path ? `${path}/${entry.name}` : entry.name)}
                    >
                      <span className="copy">
                        <strong>{entry.name}{entry.directory ? "/" : ""}</strong>
                      </span>
                      <span className="visual app-data__meta">
                        {entry.directory ? t("appSettings.dataFolder") : formatSize(entry.size, locale)}
                      </span>
                    </button>))
            : <div className="setting app-data__preview-row">
                <div className="copy">
                  <pre className="app-data-preview">{data.text ?? t("appSettings.dataBinary", { size: data.size })}</pre>
                </div>
              </div>}
    </div>
  </section>;
}
