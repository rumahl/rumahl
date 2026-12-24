import { useEffect, useState } from "react";
import { Button } from "../components/Button";
import { LoadingStatus } from "../components/LoadingStatus";
import { useI18n } from "../i18n";
import { useShell } from "../shell/ShellContext";
import { fetchNetworkOrigins, revokeNetworkOrigin, type AppNetworkOrigin, type InstalledApp } from "./client";

/** Approved server origins in the Settings detail layout. */
export function AppServerNetwork({ app }: { app: InstalledApp }) {
  const { live } = useShell();
  const { t, locale } = useI18n();
  const [origins, setOrigins] = useState<readonly AppNetworkOrigin[] | null>(null);
  const [failed, setFailed] = useState(false);
  const [revoking, setRevoking] = useState<string | null>(null);

  useEffect(() => {
    if (!live) return;
    const controller = new AbortController();
    setOrigins(null);
    setFailed(false);
    fetchNetworkOrigins(live.request, app, controller.signal)
      .then((value) => { if (!controller.signal.aborted) setOrigins(value); })
      .catch(() => { if (!controller.signal.aborted) setFailed(true); });
    return () => controller.abort();
  }, [live, app.id, app.installationId, app.version]);

  const revoke = async (origin: string) => {
    if (!live || revoking !== null) return;
    setRevoking(origin);
    try {
      await revokeNetworkOrigin(live.request, app, origin, new AbortController().signal);
      const next = await fetchNetworkOrigins(live.request, app, new AbortController().signal);
      setOrigins(next);
      setFailed(false);
    } catch {
      setFailed(true);
    } finally {
      setRevoking(null);
    }
  };

  return <div className="settings-group app-server-network">
    {failed
      ? <div className="setting setting--value"><div className="copy"><p role="alert">{t("appNetwork.unavailable")}</p></div></div>
      : origins === null
        ? <div className="setting setting--value"><div className="copy"><LoadingStatus className="loading-status--inline" label={t("apps.loading")} /></div></div>
        : origins.length === 0
          ? <div className="setting"><div className="copy"><p>{t("appNetwork.empty")}</p></div></div>
          : origins.map((origin) => <div className="setting settings-server-origin" key={origin.origin}>
              <div className="copy">
                <strong><code>{origin.origin}</code></strong>
                <p>{t(origin.validity === "session" ? "appNetwork.session" : "appNetwork.durable")} · {t(origin.allowPrivate ? "appNetwork.private" : "appNetwork.public")}{origin.expiresAt !== null
                  ? ` · ${t("appNetwork.expires", { date: new Intl.DateTimeFormat(locale).format(new Date(origin.expiresAt * 1000)) })}`
                  : ""}</p>
              </div>
              <div className="visual">
                <Button size="sm" variant="ghost" disabled={revoking !== null} onClick={() => void revoke(origin.origin)}>
                  {t("appNetwork.revoke")}
                </Button>
              </div>
            </div>)}
  </div>;
}
