import { Button } from "@rumahl/ui/components";
import { useEffect, useState } from "react";
import { SettingsHeading } from "../components/SettingsHeading";
import { StoreIcon } from "../icons";
import { useI18n } from "../i18n";
import { useShell } from "../shell/ShellContext";
import { fetchStoreIndex, useStoreSources } from "../store/sources";
import { useAppCatalog } from "../apps/AppCatalog";

export function StoreSettings() {
  const { t } = useI18n();
  const { open, live } = useShell();
  const { sources, add, remove, setEnabled } = useStoreSources();
  const catalog = useAppCatalog();
  const [autoUpdates, setAutoUpdates] = useState(false);
  const [policyApps, setPolicyApps] = useState<Record<string, boolean>>({});
  const [policyState, setPolicyState] = useState<"loading" | "ready" | "saving" | "error">("loading");
  const [security, setSecurity] = useState<{
    state: "idle" | "running" | "ready" | "error";
    findings: Array<{id: string; title: string; version: string; advisories: string[]; fixed?: string}>;
  }>({state: "idle", findings: []});

  useEffect(() => {
    if (!live) return;
    const controller = new AbortController();
    live.request("/api/v1/shell/store/updates", {
      cache: "no-store",
      credentials: "same-origin",
      headers: {Accept: "application/json"},
      signal: controller.signal,
    }).then(async (response) => {
      if (!response.ok) throw new Error("update policy unavailable");
      const value = await response.json() as {all?: unknown; apps?: unknown};
      setAutoUpdates(value.all === true);
      if (value.apps && typeof value.apps === "object" && !Array.isArray(value.apps)) {
        const apps: Record<string, boolean> = {};
        for (const [id, enabled] of Object.entries(value.apps)) {
          if (typeof enabled === "boolean") apps[id] = enabled;
        }
        setPolicyApps(apps);
      }
      setPolicyState("ready");
    }).catch(() => {
      if (!controller.signal.aborted) setPolicyState("error");
    });
    return () => controller.abort();
  }, [live]);

  const saveAutoUpdates = async (next: boolean) => {
    if (!live) return;
    setAutoUpdates(next);
    setPolicyState("saving");
    try {
      const response = await live.request("/api/v1/shell/store/updates", {
        method: "PUT",
        cache: "no-store",
        credentials: "same-origin",
        headers: {Accept: "application/json", "Content-Type": "application/json"},
        body: JSON.stringify({all: next, apps: policyApps}),
      });
      if (!response.ok) throw new Error("update policy unavailable");
      setPolicyState("ready");
    } catch {
      setAutoUpdates(!next);
      setPolicyState("error");
    }
  };

  const runSecurityCheck = async () => {
    if (!live) return;
    setSecurity({state: "running", findings: []});
    const controller = new AbortController();
    try {
      const enabled = sources.filter((source) => source.enabled);
      const indexes = await Promise.all(enabled.map((source) => fetchStoreIndex(live.request, source, controller.signal)));
      const entries = new Map(indexes.flatMap((index) => index.apps).map((entry) => [entry.id, entry]));
      const findings = catalog.apps.flatMap((app) => {
        const release = entries.get(app.id)?.versionHistory.find((entry) => entry.version === app.version);
        if (!release?.vulnerable) return [];
        const advisories = release.advisories ?? [];
        return [{
          id: app.id,
          title: app.title,
          version: app.version,
          advisories: advisories.map((advisory) => advisory.id),
          ...(advisories.find((advisory) => advisory.fixed)?.fixed
            ? {fixed: advisories.find((advisory) => advisory.fixed)!.fixed}
            : {}),
        }];
      });
      setSecurity({state: "ready", findings});
    } catch {
      setSecurity({state: "error", findings: []});
    }
  };
  const [name, setName] = useState("");
  const [url, setUrl] = useState("");
  const [error, setError] = useState<string | null>(null);
  const addSource = () => {
    setError(null);
    try {
      add(name, url);
      setName("");
      setUrl("");
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : t("storeSources.invalid"));
    }
  };
  return <section className="display-settings store-settings">
    <SettingsHeading title={t("storeSources.title")} help={t("storeSources.help")} back="/settings" />
    <div className="store-source-note"><StoreIcon aria-hidden="true" /><p>{t("storeSources.trust")}</p></div>
    <h3 className="section-title">{t("storeSources.sources")}</h3>
    <div className="settings-group">
      {sources.length === 0 ? <div className="setting"><div className="copy"><strong>{t("storeSources.empty")}</strong><p>{t("storeSources.emptyHelp")}</p></div></div> : null}
      {sources.map((source) => <div className="setting store-source-row" key={source.id}>
        <div className="copy"><strong>{source.name}</strong><p>{source.kind === "github" ? "GitHub · " : ""}{source.url}</p></div>
        <div className="visual store-source-actions">
          <input type="checkbox" role="switch" aria-label={t("storeSources.enabled", { name: source.name })} checked={source.enabled} onChange={(event) => setEnabled(source.id, event.target.checked)} />
          <Button onClick={() => remove(source.id)}>{t("storeSources.remove")}</Button>
        </div>
      </div>)}
    </div>
    <h3 className="section-title">{t("storeSources.addTitle")}</h3>
    <div className="settings-group">
      <div className="setting store-source-form">
        <div className="copy"><strong>{t("storeSources.name")}</strong><p>{t("storeSources.nameHelp")}</p></div>
        <div className="visual"><input type="text" value={name} onChange={(event) => setName(event.target.value)} placeholder={t("storeSources.namePlaceholder")} aria-label={t("storeSources.name")} /></div>
      </div>
      <div className="setting store-source-form">
        <div className="copy"><strong>{t("storeSources.url")}</strong><p>{t("storeSources.urlHelp")}</p></div>
        <div className="visual"><input type="text" value={url} onChange={(event) => setUrl(event.target.value)} placeholder={t("storeSources.urlPlaceholder")} aria-label={t("storeSources.url")} /></div>
      </div>
      {error ? <p className="store-source-error" role="alert">{error}</p> : null}
      <div className="setting"><div className="copy" /><div className="visual"><Button variant="primary" onClick={addSource} disabled={!url.trim()}>{t("storeSources.add")}</Button></div></div>
    </div>
    <h3 className="section-title">{t("storeSources.updates")}</h3>
    <div className="settings-group">
      <div className="setting">
        <div className="copy"><strong>{t("storeSources.autoUpdates")}</strong><p>{t("storeSources.autoUpdatesHelp")}</p>{policyState === "error" ? <p className="store-source-error">{t("storeSources.policyError")}</p> : null}</div>
        <div className="visual"><input type="checkbox" role="switch" aria-label={t("storeSources.autoUpdates")} checked={autoUpdates} disabled={policyState === "loading" || policyState === "saving"} onChange={(event) => void saveAutoUpdates(event.target.checked)} /></div>
      </div>
    </div>
    <h3 className="section-title">{t("storeSources.security")}</h3>
    <div className="settings-group">
      <div className="setting">
        <div className="copy"><strong>{t("storeSources.security")}</strong><p>{t("storeSources.securityHelp")}</p>{security.state === "error" ? <p className="store-source-error">{t("storeSources.securityError")}</p> : null}</div>
        <div className="visual"><Button onClick={() => void runSecurityCheck()} disabled={security.state === "running"}>{security.state === "running" ? t("storeSources.securityRunning") : t("storeSources.securityCheck")}</Button></div>
      </div>
      {security.state === "ready" && security.findings.length === 0 ? <div className="setting"><div className="copy"><strong>{t("storeSources.securityClean")}</strong></div></div> : null}
      {security.findings.map((finding) => <div className="setting" key={finding.id}>
        <div className="copy"><strong>{finding.title} v{finding.version}</strong><p>{finding.advisories.join(", ")}{finding.fixed ? ` · ${t("storeSources.securityUpdate", {version: finding.fixed})}` : ""}</p></div>
        <div className="visual"><Button onClick={() => open("/app/store")}>{t("storeSources.openAction")}</Button></div>
      </div>)}
    </div>
    <div className="settings-group">
      <div className="setting"><div className="copy"><strong>{t("storeSources.open")}</strong><p>{t("storeSources.openHelp")}</p></div><div className="visual"><Button onClick={() => open("/app/store")}>{t("storeSources.openAction")}</Button></div></div>
    </div>
  </section>;
}
