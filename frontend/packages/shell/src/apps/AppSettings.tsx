import { useEffect, useId, useState } from "react";
import { useParams } from "react-router";
import { RumahlInput, RumahlSelect, RumahlSwitch } from "@rumahl/ui/components";
import { useI18n } from "../i18n";
import { useOsModePolicy } from "../preferences/OsMode";
import { useShell } from "../shell/ShellContext";
import { UnavailablePage } from "../pages/UnavailablePage";
import { LoadingStatus } from "../components/LoadingStatus";
import { Button } from "../components/Button";
import { useAppCatalog } from "./AppCatalog";
import { AppDataBrowser } from "./AppDataBrowser";
import { AppImageEnvironmentView } from "./AppImageEnvironmentView";
import { AppPermissions } from "./AppPermissions";
import { AppStorage } from "./AppStorage";
import { AppMemory } from "./AppMemory";
import { AppNetworkAccess } from "./AppNetworkAccess";
import { useShellServices } from "./useShellApps";
import { fetchAppSettings, updateAppSettings, type AppSetting, type AppSettings, type InstalledApp } from "./client";

function seedDraft(settings: AppSettings): Record<string, string | number | boolean> {
  const draft: Record<string, string | number | boolean> = { ...(settings.values ?? {}) };
  for (const setting of settings.manifest) {
    if (setting.type !== "secret" && draft[setting.key] === undefined && setting.default !== undefined) {
      draft[setting.key] = setting.default;
    }
  }
  return draft;
}

/**
 * Per-app settings declared by the signed manifest. Each option is a clean
 * row with its title and description on the left and a typed control on the
 * right: switches for booleans, inputs for text/number/secret and a listbox
 * for choices. Settings mapped to a container variable show that variable as
 * a small badge and are applied on the next container start.
 */
export function AppManifestSettings({ app }: { app: InstalledApp }) {
  const { live } = useShell();
  const { t } = useI18n();
  const headingId = useId();
  const [settings, setSettings] = useState<AppSettings | null>(null);
  const [failed, setFailed] = useState(false);
  const [draft, setDraft] = useState<Record<string, string | number | boolean>>({});
  const [secretDraft, setSecretDraft] = useState<Record<string, string>>({});
  const [clearedSecrets, setClearedSecrets] = useState<ReadonlySet<string>>(new Set());
  const [saving, setSaving] = useState(false);
  const [saveFailed, setSaveFailed] = useState(false);
  const [saved, setSaved] = useState(false);
  useEffect(() => {
    if (!live) return;
    const controller = new AbortController();
    setSettings(null);
    setFailed(false);
    fetchAppSettings(live.request, app, controller.signal)
      .then((value) => {
        if (controller.signal.aborted) return;
        setSettings(value);
        setDraft(seedDraft(value));
        setSecretDraft({});
        setClearedSecrets(new Set());
      })
      .catch(() => { if (!controller.signal.aborted) setFailed(true); });
    return () => controller.abort();
  }, [live, app.id, app.installationId, app.version]);

  const save = async () => {
    if (!live || !settings || saving) return;
    const values: Record<string, string | number | boolean | null> = {};
    for (const setting of settings.manifest) {
      if (setting.type === "secret") {
        const secret = secretDraft[setting.key] ?? "";
        if (clearedSecrets.has(setting.key)) values[setting.key] = null;
        else if (secret.length > 0) values[setting.key] = secret;
      } else {
        const value = draft[setting.key] ?? setting.default;
        if (value !== undefined) values[setting.key] = value;
      }
    }
    setSaving(true);
    setSaveFailed(false);
    setSaved(false);
    try {
      const next = await updateAppSettings(live.request, app, values, new AbortController().signal);
      setSettings(next);
      setDraft(seedDraft(next));
      setSecretDraft({});
      setClearedSecrets(new Set());
      setSaved(true);
    } catch {
      setSaveFailed(true);
    } finally {
      setSaving(false);
    }
  };

  if (failed) return <div className="settings-group"><div className="setting"><div className="copy"><p role="alert">{t("appSettings.unavailable")}</p></div></div></div>;
  if (!settings) return <div className="settings-group"><div className="setting"><div className="copy"><LoadingStatus className="loading-status--inline" label={t("appSettings.loading")} /></div></div></div>;
  const hasEnvironmentMapping = settings.manifest.some((setting) => setting.environment);
  return <section aria-labelledby={headingId} data-app-id={app.id}>
    <h3 id={headingId} className="section-title">{t("appSettings.manifestTitle")}</h3>
    <p className="settings-section-help">{hasEnvironmentMapping ? t("appSettings.manifestEnvironmentHelp") : t("appSettings.manifestHelp")}</p>
    {settings.manifest.length === 0
      ? <div className="settings-group">
          <div className="setting"><div className="copy"><p>{t("appSettings.manifestEmpty")}</p></div></div>
        </div>
      : <>
          <div className="settings-group app-config__list">
            {settings.manifest.map((setting) => <SettingRow
              key={setting.key}
              setting={setting}
              value={draft[setting.key]}
              secret={secretDraft[setting.key] ?? ""}
              configured={(settings.secrets ?? []).includes(setting.key)}
              cleared={clearedSecrets.has(setting.key)}
              onValue={(value) => {
                setSaved(false);
                setDraft((current) => ({ ...current, [setting.key]: value }));
              }}
              onSecret={(value) => {
                setSaved(false);
                setClearedSecrets((current) => {
                  if (!current.has(setting.key)) return current;
                  const next = new Set(current);
                  next.delete(setting.key);
                  return next;
                });
                setSecretDraft((current) => ({ ...current, [setting.key]: value }));
              }}
              onClearSecret={() => {
                setSaved(false);
                setSecretDraft((current) => ({ ...current, [setting.key]: "" }));
                setClearedSecrets((current) => new Set(current).add(setting.key));
              }}
            />)}
          </div>
          <div className="app-settings__actions">
            <Button size="sm" variant="primary" loading={saving} disabled={saving} onClick={() => void save()}>
              {saving ? t("appSettings.saving") : t("appSettings.save")}
            </Button>
            {saved ? <p className="app-config__status" data-tone="success" role="status">{t("appSettings.saved")}</p> : null}
            {saveFailed ? <p className="app-config__status" data-tone="error" role="alert">{t("appSettings.saveFailed")}</p> : null}
          </div>
        </>}
  </section>;
}

/**
 * Standalone per-app settings route. The app management page embeds the
 * manifest settings directly; this route remains for links into a single
 * app's configuration screen.
 */
export function InstalledAppSettings() {
  const { appId = "" } = useParams();
  const { apps, status } = useAppCatalog();
  const { t } = useI18n();
  if (status === "loading") return <LoadingStatus label={t("apps.loading")} />;
  const app = apps.find((item) => item.id === appId);
  if (!app) return <UnavailablePage app />;
  return <AppSettingsBody key={`${app.installationId}:${app.version}`} app={app} />;
}

function AppSettingsBody({ app }: { app: InstalledApp }) {
  const { open } = useShell();
  const { t } = useI18n();
  const services = useShellServices();
  const streamingEngine = services.find((service) => service.id === "com.rumahl.streaming");
  const usesStreamingEngine = app.systemCapabilities?.includes("com.rumahl.streaming.v1") === true;
  const policy = useOsModePolicy();
  if (app.installationId === undefined) return <UnavailablePage app />;
  return <main className="app-settings" data-advanced={policy.advancedSettings ? "true" : "false"}>
    <h1>{app.title}</h1>
    {usesStreamingEngine ? <section className="app-settings__system" aria-labelledby="app-settings-streaming">
      <h2 id="app-settings-streaming">{t("settings.appStreamingEngine")}</h2>
      <p>{t("settings.appStreamingEngineHelp")}</p>
      <p className="app-management__status app-management__status--running">
        <i aria-hidden="true" />{t("settings.appStreamingEngineInUse")}
      </p>
      {streamingEngine ? <button type="button" className="app-settings__save" onClick={() => open(streamingEngine.managePath ?? streamingEngine.path)}>
        {t("settings.appStreamingEngineOpen")}
      </button> : null}
    </section> : null}
    <AppPermissions app={app} />
    <AppNetworkAccess app={app} />
    {app.runtime === "container" ? <AppMemory app={app} /> : null}
    <AppManifestSettings app={app} />
    {policy.advancedSettings
      ? <>
          <section aria-labelledby="app-settings-extended">
            <h2 id="app-settings-extended">{t("appSettings.extendedTitle")}</h2>
            <p>{t("appSettings.extendedEmpty")}</p>
          </section>
          {app.runtime === "container" ? <AppImageEnvironmentView app={app} /> : null}
          <AppStorage app={app} />
          <AppDataBrowser app={app} />
        </>
      : null}
  </main>;
}

function SettingRow({ setting, value, secret, configured, cleared, onValue, onSecret, onClearSecret }: {
  setting: AppSetting;
  value: string | number | boolean | undefined;
  secret: string;
  configured: boolean;
  cleared: boolean;
  onValue: (value: string | number | boolean) => void;
  onSecret: (value: string) => void;
  onClearSecret: () => void;
}) {
  const { t } = useI18n();
  const inputId = `app-setting-${setting.key}`;
  let control;
  if (setting.type === "boolean") {
    const enabled = value === true;
    control = <RumahlSwitch
      id={inputId}
      aria-label={setting.title}
      checked={enabled}
      onChange={(event) => onValue(event.target.checked)}
    />;
  } else if (setting.type === "select") {
    control = <div className="app-config__select">
      <RumahlSelect
        label={setting.title}
        value={typeof value === "string" ? value : ""}
        options={[
          { value: "", label: t("appSettings.choose") },
          ...setting.options.map((option) => ({ value: option.value, label: option.label })),
        ]}
        onChange={onValue}
      />
    </div>;
  } else if (setting.type === "secret") {
    control = <div className="app-config__secret">
      <RumahlInput
        id={inputId}
        type="password"
        autoComplete="new-password"
        title={configured && !cleared ? t("appSettings.secretConfigured") : undefined}
        placeholder={configured && !cleared ? "••••••••••••" : t("appSettings.secretEmpty")}
        value={secret}
        onChange={(event) => onSecret(event.target.value)}
      />
      {configured && !cleared
        ? <Button type="button" size="sm" variant="ghost" onClick={onClearSecret}>
            {t("appSettings.clearSecret")}
          </Button>
        : null}
    </div>;
  } else if (setting.type === "number") {
    control = <RumahlInput
      id={inputId}
      type="number"
      value={typeof value === "number" ? String(value) : ""}
      onChange={(event) => onValue(Number(event.target.value))}
    />;
  } else {
    control = <RumahlInput
      id={inputId}
      type="text"
      autoComplete="off"
      spellCheck={false}
      value={typeof value === "string" ? value : ""}
      onChange={(event) => onValue(event.target.value)}
    />;
  }
  return <div className="setting app-config__row" data-setting-key={setting.key} data-setting-type={setting.type}>
    <div className="copy">
      <strong>
        <label htmlFor={inputId}>{setting.title}</label>
        {setting.required ? <span className="app-setting__required">{t("appSettings.required")}</span> : null}
      </strong>
      {setting.description ? <p>{setting.description}</p> : null}
      <p className="app-config__meta">
        <span className="app-config__type">{t(`appSettings.type.${setting.type}`)}</span>
        {setting.environment ? <code className="app-config__env" title={t("appSettings.environmentVariable")}>{setting.environment}</code> : null}
      </p>
    </div>
    <div className="visual app-config__control">{control}</div>
  </div>;
}
