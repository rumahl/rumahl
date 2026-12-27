import { useEffect, useState, type ReactNode } from "react";
import { useTheme } from "@rumahl/ui";
import { Button } from "../components/Button";
import { DesktopIcon } from "../icons";
import { CopyDetails, ModeDetails, OverviewRows } from "./system-settings-parts";
import { ShellLink } from "../routing/ShellLink";
import { SettingsHeading } from "../components/SettingsHeading";
import { useI18n } from "../i18n";
import { registerServiceWorker, serviceWorkerError, workerDetails } from "../service-worker";
import { installPwa, usePwaState } from "../pwa";
import { useOptionalOsModePolicy } from "../preferences/OsMode";
import { useShell } from "../shell/ShellContext";
import { sharedVersionLabel } from "../system-labels";
import { useSystemInfo } from "../system-info";

/** Settings → System → Client: display device, offline availability and version. */
export function ClientSettingsPage() {
  const { t } = useI18n();
  const { live } = useShell();
  const { data } = useSystemInfo(live?.request);
  return <section className="display-settings system-settings client-settings settings-system-redesign">
    <SettingsHeading title={t("settings.system.client")} help={t("settings.system.clientHelp")} back="/settings/system" />
    <ClientSettings version={data?.system.os.version ?? null} />
  </section>;
}

export function ClientSettings({ version = null }: { version?: string | null }) {
  const { t } = useI18n();
  const { snapshot, mode, live } = useShell();
  const { theme } = useTheme();
  const { terminal: developer } = useOptionalOsModePolicy();
  const demo = Boolean(live?.demo);
  const pwa = usePwaState();
  const [installing, setInstalling] = useState(false);
  const [registration, setRegistration] = useState<ServiceWorkerRegistration>();
  const [details, setDetails] = useState<Awaited<ReturnType<typeof workerDetails>>>();
  const [error, setError] = useState(serviceWorkerError);
  const [busy, setBusy] = useState(false);
  const [revision, refresh] = useState(0);
  const [browser, setBrowser] = useState({ agent: "—", language: "—", screen: "—", online: null as boolean | null, secure: false, supported: false });
  useEffect(() => {
    let disposed = false;
    const cleanups: (() => void)[] = [];
    const update = () => {
      setBrowser({ agent: navigator.userAgent, language: navigator.language,
        screen: `${window.innerWidth} × ${window.innerHeight} · ${window.devicePixelRatio}×`,
        online: navigator.onLine, secure: window.isSecureContext, supported: "serviceWorker" in navigator });
    };
    update();
    const registrationChanged = () => { setError(serviceWorkerError); refresh(value => value + 1); };
    window.addEventListener("rumahl:service-worker", registrationChanged);
    cleanups.push(() => window.removeEventListener("rumahl:service-worker", registrationChanged));
    for (const name of ["online", "offline", "resize"]) {
      window.addEventListener(name, update);
      cleanups.push(() => window.removeEventListener(name, update));
    }
    if ("serviceWorker" in navigator) {
      const changed = () => { if (!disposed) refresh(value => value + 1); };
      navigator.serviceWorker.addEventListener("controllerchange", changed);
      cleanups.push(() => navigator.serviceWorker.removeEventListener("controllerchange", changed));
      void navigator.serviceWorker.getRegistration("/").then(async found => {
        if (disposed) return;
        // Do not offer controls for another application's registration.
        const worker = found?.active ?? found?.waiting ?? found?.installing;
        if (!found || !worker || worker.scriptURL !== new URL("/service-worker.js", location.origin).href) { setRegistration(undefined); setDetails(undefined); return; }
        setRegistration(found);
        found.addEventListener("updatefound", changed);
        cleanups.push(() => found.removeEventListener("updatefound", changed));
        for (const candidate of [found.active, found.waiting, found.installing]) {
          candidate?.addEventListener("statechange", changed);
          cleanups.push(() => candidate?.removeEventListener("statechange", changed));
        }
        if (found.active) {
          try { const info = await workerDetails(found.active); if (!disposed) setDetails(info); }
          catch (failure) { if (!disposed) setError(String(failure)); }
        }
      }).catch(failure => { if (!disposed) setError(String(failure)); });
    }
    return () => { disposed = true; cleanups.forEach(cleanup => cleanup()); };
  }, [revision]);

  const check = async () => {
    setBusy(true); setError("");
    try {
      const found = await registerServiceWorker();
      setRegistration(found);
      await found.update();
    } catch (failure) { setError(failure instanceof Error ? failure.message : String(failure)); }
    finally { setBusy(false); refresh(value => value + 1); }
  };
  const install = async () => {
    if (installing) return;
    setInstalling(true);
    try { await installPwa(); } finally { setInstalling(false); refresh(value => value + 1); }
  };
  const row = (label: string, value: ReactNode, help?: string) => <div className="setting setting--value">
    <div className="copy"><strong>{label}</strong>{help ? <p>{help}</p> : null}</div>
    <div className="visual"><span style={{ overflowWrap: "anywhere", whiteSpace: "normal" }}>{value}</span></div>
  </div>;
  const supported = browser.supported;
  const secure = browser.secure;
  const controlled = supported && Boolean(registration?.active) && navigator.serviceWorker.controller?.scriptURL === registration?.active?.scriptURL;
  const status = !secure ? "insecure" : !supported ? "unsupported" : registration?.installing ? "installing" : registration?.waiting ? "waiting" : controlled ? "active" : registration?.active ? "uncontrolled" : "missing";
  const displayMode = t(`device.${pwa.displayMode === "window-controls-overlay" ? "controlsOverlay" : pwa.displayMode === "minimal-ui" ? "minimalUi" : pwa.displayMode}`);
  const connection = browser.online === null ? "—" : t(browser.online ? "device.online" : "device.offline");
  const versionLabel = sharedVersionLabel(version, demo);
  const facts = [
    { label: t("device.mode"), value: displayMode },
    { label: t("device.screen"), value: browser.screen },
    { label: t("settings.system.version"), value: versionLabel }
  ];
  return <div className="system-panel system-client">
    <OverviewRows icon={<DesktopIcon />} label={t("device.connection")} value={connection} facts={facts}
      actions={<CopyDetails details={[
        ...facts, { label: t("device.browser"), value: browser.agent },
        { label: t("device.language"), value: browser.language }, { label: t("device.status"), value: t(`device.${status}`) }
      ]} />} />
    <h3 className="section-title">{t("device.pwa")}</h3>
    <div className="settings-group">
      {row(t("device.installState"), t(pwa.installed ? "device.installed" : "device.notInstalled"))}
      {row(t("device.appBadges"), !pwa.badgeSupported ? t("device.unsupported") : pwa.badgeCount > 0 ? t("device.badgeCount", { count: pwa.badgeCount }) : t("device.badgeNone"))}
      <div className="setting">
        <div className="copy"><strong>{t("device.installApp")}</strong><p>{t(pwa.installed ? "device.installAppInstalledHelp" : pwa.canInstall ? "device.installAppHelp" : "device.installAppUnavailableHelp")}</p></div>
        <div className="visual"><Button size="sm" disabled={installing || !pwa.canInstall} onClick={() => void install()}>{t(installing ? "device.installingApp" : pwa.installed ? "device.appInstalled" : pwa.canInstall ? "device.installNow" : "device.installUnavailable")}</Button></div>
      </div>
    </div>
    <p className="settings-footnote">{t("device.pwaHelp")}</p>
    <p className="settings-footnote">{t("device.kioskHelp")}</p>
    <h3 className="section-title">{t("device.offlineTitle")}</h3>
    <div className="settings-group">
      {row(t("device.status"), <span role="status">{t(`device.${status}`)}</span>)}
      {row(t("device.workerVersion"), details?.version ?? "—")}
      {row(t("device.offlineKit"), details ? `${details.cached} / ${details.total}` : "—")}
      {developer ? row(t("device.scope"), registration?.scope ?? "—") : null}
      <div className="setting"><div className="copy"><strong>{t("device.updates")}</strong><p>{t("device.updateHelp")}</p></div><div className="visual"><Button size="sm" disabled={busy || !secure || !supported} onClick={() => void check()}>{t(busy ? "device.checking" : registration ? "device.check" : "device.register")}</Button></div></div>
    </div>
    {error && <div role="alert"><p>{t("device.errorHelp")}</p><p style={{ overflowWrap: "anywhere" }}>{error}</p></div>}
    <p className="settings-footnote">{t("device.offlineHelp")}</p>
    <ModeDetails label={t("settings.system.clientDevice")}>
      <p className="settings-section-help">{t("device.help")}</p>
      <div className="settings-group">
        {developer ? row(t("device.browser"), browser.agent) : null}
        {row(t("device.language"), browser.language)}
        {row(t("settings.system.mode"), t(`mode.${mode}`))}
        {row(t("settings.system.theme"), theme.name)}
        {row(t("settings.system.language"), snapshot.user.locale || "—")}
      </div>
      <p className="settings-footnote"><ShellLink to="/settings/display">{t("settings.personalization")}</ShellLink></p>
    </ModeDetails>
  </div>;
}
