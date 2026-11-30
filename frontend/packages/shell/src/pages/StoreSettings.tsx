import { Button } from "@rumahl/ui/components";
import { useState } from "react";
import { SettingsHeading } from "../components/SettingsHeading";
import { StoreIcon } from "../icons";
import { useI18n } from "../i18n";
import { useShell } from "../shell/ShellContext";
import { insecureSourceUrl, useStoreSources } from "../store/sources";
import { useAppCatalog } from "../apps/AppCatalog";
import { checkStoreUpdates, getStoreUpdateState, useStoreUpdates } from "../apps/updates";
import { setAutoUpdateAll, useStoreUpdateSettings } from "../preferences/store-updates";

export function StoreSettings() {
  const { t } = useI18n();
  const { open, live } = useShell();
  const catalog = useAppCatalog();
  const updateSettings = useStoreUpdateSettings();
  const updateState = useStoreUpdates();
  const { sources, add, remove, setEnabled } = useStoreSources();
  const [name, setName] = useState("");
  const [url, setUrl] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [checkResult, setCheckResult] = useState<string | null>(null);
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
        <div className="copy"><strong>{source.name}{insecureSourceUrl(source.url) ? <span className="store-insecure-tag">{t("store.insecure")}</span> : null}</strong><p>{source.kind === "github" ? "GitHub · " : ""}{source.url}</p></div>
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
        <div className="copy"><strong>{t("storeSources.url")}</strong><p>{t("storeSources.urlHelp")}</p>{insecureSourceUrl(url.trim()) ? <p className="store-source-warning" role="status">{t("storeSources.httpWarning")}</p> : null}</div>
        <div className="visual"><input type="text" value={url} onChange={(event) => setUrl(event.target.value)} placeholder={t("storeSources.urlPlaceholder")} aria-label={t("storeSources.url")} /></div>
      </div>
      {error ? <p className="store-source-error" role="alert">{error}</p> : null}
      <div className="setting"><div className="copy" /><div className="visual"><Button variant="primary" onClick={addSource} disabled={!url.trim()}>{t("storeSources.add")}</Button></div></div>
    </div>
    <h3 className="section-title">{t("storeSources.updates")}</h3>
    <div className="settings-group">
      <div className="setting">
        <div className="copy"><strong>{t("storeSources.autoUpdate")}</strong><p>{t("storeSources.autoUpdateHelp")}</p></div>
        <div className="visual"><input type="checkbox" role="switch" aria-label={t("storeSources.autoUpdate")} checked={updateSettings.all} onChange={(event) => setAutoUpdateAll(event.target.checked)} /></div>
      </div>
      <div className="setting">
        <div className="copy"><strong>{t("storeSources.checkNow")}</strong><p>{t("storeSources.checkNowHelp")}</p>{checkResult ? <p role="status">{checkResult}</p> : null}</div>
        <div className="visual"><Button
          loading={updateState.checking}
          disabled={!live}
          onClick={() => {
            if (!live) return;
            setCheckResult(null);
            void checkStoreUpdates(live.request, sources, catalog.apps, { force: true }).then((updates) => {
              const result = getStoreUpdateState();
              setCheckResult(result.failed && updates.length === 0
                ? t("storeSources.checkFailed")
                : updates.length ? t("storeSources.checkDone", { count: updates.length }) : t("storeSources.checkNone"));
            }).catch(() => setCheckResult(t("storeSources.checkFailed")));
          }}
        >{t("storeSources.checkNowAction")}</Button></div>
      </div>
    </div>
    <div className="settings-group">
      <div className="setting"><div className="copy"><strong>{t("storeSources.open")}</strong><p>{t("storeSources.openHelp")}</p></div><div className="visual"><Button onClick={() => open("/app/store")}>{t("storeSources.openAction")}</Button></div></div>
    </div>
  </section>;
}
