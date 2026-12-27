import { Button, RumahlSwitchInput } from "@rumahl/ui/components";
import { useState } from "react";
import { SettingsHeading } from "../components/SettingsHeading";
import { AppIcon } from "../apps/AppTile";
import { useI18n } from "../i18n";
import { useShell } from "../shell/ShellContext";
import { fetchStoreAppDetail, fetchStoreIndex, OFFICIAL_STORE_INDEX_URL, storeSourceKind, useStoreSources, type StoreAppEntry, type StoreSource } from "../store/sources";
import { useAppCatalog } from "../apps/AppCatalog";
import { setAutoUpdateAll, useStoreUpdateSettings } from "../preferences/store-updates";
import { SourceKindTag } from "../store/SourceKindTag";

export function StoreSettings() {
  const { t } = useI18n();
  const { open, live } = useShell();
  const { sources, add, remove, setEnabled } = useStoreSources();
  const catalog = useAppCatalog();
  const updates = useStoreUpdateSettings();
  const [security, setSecurity] = useState<{
    state: "idle" | "running" | "ready" | "error";
    findings: Array<{id: string; title: string; version: string; advisories: string[]; fixed?: string}>;
  }>({state: "idle", findings: []});
  const runSecurityCheck = async () => {
    if (!live) return;
    setSecurity({state: "running", findings: []});
    const controller = new AbortController();
    try {
      const enabled = sources.filter((source) => source.enabled);
      const targets: StoreSource[] = enabled.length
        ? enabled
        : [{id: OFFICIAL_STORE_INDEX_URL, name: "rumahl Store", url: OFFICIAL_STORE_INDEX_URL, enabled: true, official: true}];
      const indexes = await Promise.all(targets.map(async (source) => ({
        source,
        index: await fetchStoreIndex(live.request, source, controller.signal),
      })));
      const entries = new Map<string, {entry: StoreAppEntry; source: StoreSource}>();
      for (const {source, index} of indexes) {
        for (const entry of index.apps) entries.set(entry.id, {entry, source});
      }
      const findings = (await Promise.all(catalog.apps.map(async (app) => {
        const found = entries.get(app.id);
        if (!found) return [];
        // The index carries only listing fields; load the app's advisory detail.
        const entry = await fetchStoreAppDetail(live.request, found.source, found.entry, controller.signal);
        const release = entry.versionHistory.find((candidate) => candidate.version === app.version);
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
      }))).flat();
      setSecurity({state: "ready", findings});
    } catch {
      setSecurity({state: "error", findings: []});
    }
  };
  const [name, setName] = useState("");
  const [url, setUrl] = useState("");
  const [error, setError] = useState<string | null>(null);
  const officialAdded = sources.some((source) => storeSourceKind(source) === "official");
  const addOfficial = () => {
    setError(null);
    try {
      add(t("storeSources.officialName"), OFFICIAL_STORE_INDEX_URL);
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : t("storeSources.invalid"));
    }
  };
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
    <div className="store-source-note"><span className="store-source-note__logo" aria-hidden="true"><AppIcon app={{ id: "store", title: t("store.title"), system: true }} /></span><p>{t("storeSources.trust")}</p></div>
    <div className="settings-group">
      <div className="setting">
        <div className="copy"><strong>{t("updates.autoUpdateApps")}</strong><p>{t("updates.autoUpdateAppsHelp")}</p></div>
        <div className="visual"><RumahlSwitchInput aria-label={t("updates.autoUpdateApps")} checked={updates.all}
          onChange={(event) => setAutoUpdateAll(event.currentTarget.checked)} /></div>
      </div>
    </div>
    <h3 className="section-title">{t("storeSources.sources")}</h3>
    <div className="settings-group">
      {sources.length === 0 ? <div className="setting"><div className="copy"><strong>{t("storeSources.empty")}</strong><p>{t("storeSources.emptyHelp")}</p></div></div> : null}
      {sources.map((source) => <div className="setting store-source-row" key={source.id}>
        <div className="copy"><strong>{source.name} <SourceKindTag kind={storeSourceKind(source)} /></strong><p>{source.url}</p></div>
        <div className="visual store-source-actions">
          <RumahlSwitchInput aria-label={t("storeSources.enabled", { name: source.name })} checked={source.enabled} onChange={(event) => setEnabled(source.id, event.target.checked)} />
          {storeSourceKind(source) === "official" ? null : <Button onClick={() => remove(source.id)}>{t("storeSources.remove")}</Button>}
        </div>
      </div>)}
    </div>
    <h3 className="section-title">{t("storeSources.addTitle")}</h3>
    <div className="settings-group">
      {officialAdded ? null : <div className="setting store-source-official">
        <div className="copy"><strong>{t("storeSources.officialTitle")}</strong><p>{t("storeSources.officialHelp")}</p></div>
        <div className="visual"><Button variant="primary" onClick={addOfficial}>{t("storeSources.addOfficial")}</Button></div>
      </div>}
      <div className="setting store-source-form">
        <div className="copy"><strong>{t("storeSources.name")}</strong><p>{t("storeSources.nameHelp")}</p></div>
        <div className="visual"><input type="text" value={name} onChange={(event) => setName(event.target.value)} placeholder={t("storeSources.namePlaceholder")} aria-label={t("storeSources.name")} /></div>
      </div>
      <div className="setting store-source-form">
        <div className="copy"><strong>{t("storeSources.url")}</strong><p>{t("storeSources.urlHelp")}</p></div>
        <div className="visual"><input type="url" value={url} onChange={(event) => setUrl(event.target.value)} placeholder="https://store.example/index.json" aria-label={t("storeSources.url")} /></div>
      </div>
      {error ? <p className="store-source-error" role="alert">{error}</p> : null}
      <div className="setting"><div className="copy" /><div className="visual"><Button variant="primary" onClick={addSource} disabled={!url.trim()}>{t("storeSources.add")}</Button></div></div>
    </div>
    <h3 className="section-title">{t("storeSources.security")}</h3>
    <div className="settings-group">
      <div className="setting">
        <div className="copy"><strong>{t("storeSources.security")}</strong><p>{t("storeSources.securityHelp")}</p>{security.state === "error" ? <p className="store-source-error" role="status">{t("storeSources.securityError")}</p> : null}</div>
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
