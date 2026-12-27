import { useEffect, useId, useState } from "react";
import { RumahlInput } from "@rumahl/ui/components";
import { useI18n } from "../i18n";
import { useShell } from "../shell/ShellContext";
import { LoadingStatus } from "../components/LoadingStatus";
import { Button } from "../components/Button";
import {
  fetchAppServicePorts,
  formatAppActionError,
  updateAppServicePorts,
  type AppServicePort,
  type AppServicePortChange,
  type InstalledApp,
} from "./client";

/**
 * OS-assigned fixed host ports for the app's declared service ports. Each
 * mapping can be replaced manually (including ports below 1024) or reset to
 * its stable automatic port. Saving restarts a running container so Docker's
 * port translation and forwarding update immediately.
 */
export function AppPorts({ app }: { app: InstalledApp }) {
  const { live } = useShell();
  const { t } = useI18n();
  const headingId = useId();
  const [ports, setPorts] = useState<readonly AppServicePort[] | null>(null);
  const [failed, setFailed] = useState(false);
  const [draft, setDraft] = useState<Record<string, string>>({});
  const [reset, setReset] = useState<ReadonlySet<string>>(new Set());
  const [saving, setSaving] = useState(false);
  const [saved, setSaved] = useState(false);
  const [restarted, setRestarted] = useState(false);
  const [localError, setLocalError] = useState<string | null>(null);
  const [saveError, setSaveError] = useState<string | null>(null);

  const seed = (next: readonly AppServicePort[]) =>
    Object.fromEntries(next.map((port) => [port.key, String(port.hostPort)]));

  useEffect(() => {
    if (!live) return;
    const controller = new AbortController();
    setPorts(null);
    setFailed(false);
    setSaved(false);
    setRestarted(false);
    setLocalError(null);
    setSaveError(null);
    fetchAppServicePorts(live.request, app, controller.signal)
      .then((value) => {
        if (controller.signal.aborted) return;
        setPorts(value.ports);
        setDraft(seed(value.ports));
        setReset(new Set());
      })
      .catch(() => { if (!controller.signal.aborted) setFailed(true); });
    return () => controller.abort();
  }, [live, app.id, app.installationId, app.version]);

  const useAutomatic = (port: AppServicePort) => {
    setSaved(false);
    setLocalError(null);
    setDraft((current) => ({ ...current, [port.key]: String(port.automaticPort) }));
    setReset((current) => new Set(current).add(port.key));
  };

  const save = async () => {
    if (!live || !ports || saving) return;
    const changes: AppServicePortChange[] = [];
    for (const port of ports) {
      const raw = (draft[port.key] ?? String(port.hostPort)).trim();
      if (!/^\d+$/.test(raw)) {
        setSaved(false);
        setLocalError(t("settings.appPortInvalid"));
        return;
      }
      const value = Number(raw);
      if (!Number.isInteger(value) || value < 1 || value > 65535) {
        setSaved(false);
        setLocalError(t("settings.appPortInvalid"));
        return;
      }
      let next: number | null;
      if (reset.has(port.key)) next = null;
      else if (port.manual) next = value;
      else if (value === port.hostPort) next = null;
      else next = value;
      changes.push({ key: port.key, port: next });
    }
    setSaving(true);
    setSaved(false);
    setLocalError(null);
    setSaveError(null);
    try {
      const value = await updateAppServicePorts(live.request, app, changes, new AbortController().signal);
      setPorts(value.ports);
      setDraft(seed(value.ports));
      setReset(new Set());
      setRestarted(value.restarted === true);
      setSaved(true);
    } catch (failure) {
      setSaveError(formatAppActionError(t, failure));
    } finally {
      setSaving(false);
    }
  };

  if (failed) {
    return <div className="settings-group">
      <div className="setting"><div className="copy"><p role="alert">{t("settings.appPortUnavailable")}</p></div></div>
    </div>;
  }
  if (!ports) {
    return <div className="settings-group">
      <div className="setting"><div className="copy"><LoadingStatus className="loading-status--inline" label={t("settings.appPortLoading")} /></div></div>
    </div>;
  }
  if (ports.length === 0) {
    return <div className="settings-group">
      <div className="setting"><div className="copy"><p>{t("settings.appPortEmpty")}</p></div></div>
    </div>;
  }

  return <section aria-labelledby={headingId} data-app-id={app.id}>
    <h3 id={headingId} className="section-title app-management__section-title">{t("settings.appPorts")}</h3>
    <p className="settings-section-help">{t("settings.appPortsHelp")}</p>
    <div className="settings-group app-ports">
      {ports.map((port) => {
        const inputId = `app-port-${port.key.replace(/[^A-Za-z0-9_-]/g, "-")}`;
        const protocols = port.protocols.map((protocol) => protocol.toUpperCase()).join(" / ");
        const automatic = reset.has(port.key) || !port.manual && draft[port.key] === String(port.hostPort);
        return <div className="setting app-port-row" key={port.key}>
          <div className="copy">
            <strong><label htmlFor={inputId}>{t("settings.appPortRow", { port: port.containerPort, protocols })}</label></strong>
            <p>{t("settings.appPortService", { service: port.service })} · {automatic
              ? t("settings.appPortAutomaticHint", { port: port.automaticPort })
              : t("settings.appPortManualHint")}</p>
            {port.requestedPort !== null && port.requestedPort !== port.hostPort
              ? <p className="settings-footnote">{t("settings.appPortRequested", { port: port.requestedPort })}</p>
              : null}
          </div>
          <div className="visual app-config__control app-port-row__control">
            <RumahlInput
              id={inputId}
              size="sm"
              type="number"
              inputMode="numeric"
              min={1}
              max={65535}
              value={draft[port.key] ?? ""}
              aria-label={t("settings.appPortHostLabel", { port: port.containerPort, protocols })}
              onChange={(event) => {
                setSaved(false);
                setLocalError(null);
                setReset((current) => {
                  if (!current.has(port.key)) return current;
                  const next = new Set(current);
                  next.delete(port.key);
                  return next;
                });
                setDraft((current) => ({ ...current, [port.key]: event.target.value }));
              }}
            />
            <Button
              size="sm"
              variant="secondary"
              disabled={!port.manual && !reset.has(port.key) && draft[port.key] === String(port.hostPort)}
              onClick={() => useAutomatic(port)}
            >{t("settings.appPortUseAutomatic")}</Button>
          </div>
        </div>;
      })}
    </div>
    <div className="app-settings__actions">
      <Button size="sm" variant="primary" loading={saving} disabled={saving} onClick={() => void save()}>
        {saving ? t("settings.appPortSaving") : t("settings.appPortSave")}
      </Button>
      {saved ? <p className="app-config__status" data-tone="success" role="status">
        {t(restarted ? "settings.appPortSavedRestarted" : "settings.appPortSaved")}
      </p> : null}
      {localError || saveError ? <p className="app-config__status" data-tone="error" role="alert">
        {localError ?? saveError}
      </p> : null}
    </div>
  </section>;
}
