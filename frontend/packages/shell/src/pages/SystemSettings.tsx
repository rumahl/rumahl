import { Button } from "../components/Button";
import { buildLabel, osName, sharedVersionLabel } from "../system-labels";
import { useState, type ReactNode } from "react";
import { SettingsHeading } from "../components/SettingsHeading";
import { useI18n } from "../i18n";
import { DesktopIcon, DocumentIcon, GridIcon, InfoIcon, PulseIcon, ShieldIcon } from "../icons";
import { AppIcon } from "../apps/AppTile";
import { ShellLink } from "../routing/ShellLink";
import { useShell } from "../shell/ShellContext";
import { useOptionalOsModePolicy } from "../preferences/OsMode";
import { PowerSystemError, powerSystem, useSystemInfo, type PowerSystemAction } from "../system-info";
import { isAdministrator } from "./AdminSettings";
import { RumahlModal } from "@rumahl/ui/components";
import { HardwareInfo } from "./HardwareInfo";
import { SystemInfo } from "./SystemInfo";
import { CopyDetails, ModeDetails, OverviewRows, formatBytes, formatUptime, primaryNetworkAdapter } from "./system-settings-parts";

function NavRow({ to, icon, title, subtitle, alert }: {
  to: string;
  icon: ReactNode;
  title: string;
  subtitle?: string;
  alert?: "warning" | "error" | undefined;
}) {
  const { t } = useI18n();
  return <ShellLink className="settings-nav__row rumahl-group__link" to={to} data-alert={alert}>
    <span className="settings-nav__icon rumahl-group__link-icon" aria-hidden="true">{icon}</span>
    <span className="settings-nav__text rumahl-group__link-text"><strong>{title}</strong>{subtitle ? <small>{subtitle}</small> : null}</span>
    {alert ? <span className="settings-nav__alert" data-level={alert} role="img" aria-label={t("storage.low.indicator")} title={t("storage.low.indicator")}>!</span> : null}
    <span className="settings-nav__chevron" aria-hidden="true">›</span>
  </ShellLink>;
}

/** Settings → System: operating system overview and links to its areas. */
export function SystemSettings() {
  const { t, locale } = useI18n();
  const { live, snapshot } = useShell();
  const { data } = useSystemInfo(live?.request);
  const { advancedSettings } = useOptionalOsModePolicy();
  const admin = isAdministrator(snapshot.user.role);
  const demo = Boolean(live?.demo);
  const [powerPrompt, setPowerPrompt] = useState<PowerSystemAction | null>(null);
  const [powerBusy, setPowerBusy] = useState(false);
  const [powerResult, setPowerResult] = useState<PowerSystemAction | null>(null);
  const [powerError, setPowerError] = useState<string | null>(null);
  const hardware = data?.hardware;
  const network = data?.system.network;
  const storage = data?.system.storage;
  const activeAdapter = primaryNetworkAdapter(network?.interfaces ?? []);
  const hardwareSummary = hardware
    ? t("settings.system.hardwareSummary", { cores: hardware.sensors.cores, disks: hardware.disks.filter((device) => device.kind === "disk").length })
    : t("settings.system.hardwareHelp");
  const networkSummary = activeAdapter
    ? advancedSettings
      ? (activeAdapter.addresses[0]
        ? t("settings.system.networkSummary", { name: activeAdapter.name, address: activeAdapter.addresses[0] })
        : activeAdapter.name)
      : t("settings.system.networkConnected")
    : t("settings.system.networkHelp");
  const storageSummary = typeof storage?.percent === "number" && Number.isFinite(storage.percent)
    ? t("settings.system.storageSummary", { percent: Math.round(storage.percent), available: formatBytes(locale, storage.available) })
    : t("settings.system.storageHelp");
  const storageAlert = storage?.level === "error" ? "error" as const : storage?.level === "warning" ? "warning" as const : undefined;
  const areas = [
    { to: "/settings/system/hardware", icon: <ShieldIcon />, title: t("settings.system.hardware"), subtitle: hardwareSummary },
    { to: "/settings/system/network", icon: <PulseIcon />, title: t("settings.system.network"), subtitle: networkSummary },
    { to: "/settings/system/storage", icon: <GridIcon />, title: t("settings.system.storage"), subtitle: storageSummary, ...(storageAlert ? { alert: storageAlert } : {}) },
    { to: "/settings/system/client", icon: <DesktopIcon />, title: t("settings.system.client"), subtitle: t("settings.system.clientHelp") }
  ];
  const sections = [
    { to: "/settings/system/releases", icon: <InfoIcon />, title: t("updates.releaseSettings"), subtitle: t("updates.releaseSettingsHelp") },
    { to: "/settings/os", icon: <ShieldIcon />, title: t("settings.osMode"), subtitle: t("settings.osModeHelp") },
    { to: "/settings/system/about", icon: <InfoIcon />, title: t("settings.system.about"), subtitle: t("settings.system.aboutHelp") },
    { to: "/app/tasks", icon: <span className="settings-nav__app" data-app-icon aria-hidden="true"><AppIcon app={{ id: "tasks", title: t("tasks.title"), system: true }} /></span>, title: t("tasks.title"), subtitle: t("settings.tasksHelp") },
    { to: "/activity", icon: <span className="settings-nav__app" data-app-icon aria-hidden="true"><AppIcon app={{ id: "activity", title: t("nav.activity"), system: true }} /></span>, title: t("nav.activity"), subtitle: t("settings.system.activityHelp") },
    { to: "/settings/system/licenses", icon: <DocumentIcon />, title: t("settings.system.licenses"), subtitle: t("settings.system.licensesHelp") }
  ];
  const facts = [
    { label: t("settings.system.version"), value: sharedVersionLabel(data?.system.os.version, demo) },
    { label: t("settings.system.build"), value: buildLabel(snapshot.shellBuildId, demo) }
  ];
  const confirmPower = async () => {
    if (!live?.request || !powerPrompt || powerBusy || demo) return;
    const action = powerPrompt;
    setPowerBusy(true);
    setPowerError(null);
    setPowerResult(action);
    setPowerPrompt(null);
    const controller = new AbortController();
    const timeout = window.setTimeout(() => controller.abort(), 4000);
    try {
      await powerSystem(live.request, action, controller.signal);
    } catch (failure) {
      if (failure instanceof PowerSystemError) {
        window.clearTimeout(timeout);
        setPowerResult(null);
        setPowerBusy(false);
        setPowerError(failure.code === "forbidden"
          ? t("settings.system.powerDenied")
          : t("settings.system.powerUnavailable"));
        return;
      }
      // A dropped connection or timeout usually means the broker already
      // started the reboot and systemd closed the gateway. Keep the immediate
      // restart/shutdown screen instead of leaving the user waiting.
    }
    window.clearTimeout(timeout);
    try {
      localStorage.setItem("rumahl.lifecycle", JSON.stringify({
        state: action === "shutdown" ? "shutting-down" : "restarting",
        at: Date.now(),
      }));
    } catch { /* Ignore storage failures; the screen still shows the requested action. */ }
    window.location.assign(`/recovery?reason=${action === "shutdown" ? "poweroff" : "restart"}`);
  };
  return <section className="display-settings system-settings settings-system-redesign">
    <SettingsHeading title={t("settings.system")} help={t("settings.systemHelp")} back="/settings" />
    <OverviewRows icon={<ShieldIcon />} label={t("settings.system.os")} value={osName(demo)} facts={advancedSettings ? facts : facts.slice(0, 1)}
      actions={<CopyDetails details={[
        { label: t("settings.system.os"), value: osName(demo) }, ...facts,
        { label: t("settings.system.kernel"), value: data?.system.os.kernel || t("settings.system.unavailable") }
      ]} />} />
    <h3 className="section-title">{t("settings.system.areas")}</h3>
    <div className="settings-group settings-nav settings-system-shortcuts">
      {areas.map((row) => <NavRow key={row.to} {...row} />)}
    </div>
    <ModeDetails label={t("settings.system.info")}><SystemInfo info={data} showIdentity={false} /></ModeDetails>
    <h3 className="section-title">{t("settings.system.sections")}</h3>
    <div className="settings-group settings-nav">
      {sections.map((row) => <NavRow key={row.to} {...row} />)}
    </div>
    {admin ? <>
      <h3 className="section-title">{t("settings.system.power")}</h3>
      <div className="settings-group settings-system-power">
        <div className="setting">
          <div className="copy">
            <strong>{t("settings.system.powerTitle")}</strong>
            <p>{t("settings.system.powerHelp")}</p>
          </div>
          <div className="visual settings-system-power__actions">
            <Button size="sm" variant="secondary" disabled={powerBusy || demo || powerResult !== null}
              onClick={() => { setPowerError(null); setPowerPrompt("restart"); }}>{t("settings.system.restart")}</Button>
            <Button size="sm" variant="danger" disabled={powerBusy || demo || powerResult !== null}
              onClick={() => { setPowerError(null); setPowerPrompt("shutdown"); }}>{t("settings.system.shutdown")}</Button>
          </div>
        </div>
        {powerResult ? <p className="settings-system-power__status" role="status">{t(powerResult === "restart" ? "settings.system.restarting" : "settings.system.shuttingDown")}</p> : null}
        {powerError ? <p className="settings-system-power__error" role="alert">{powerError}</p> : null}
        {demo ? <p className="settings-footnote">{t("settings.system.powerDemo")}</p> : null}
      </div>
    </> : null}
    {powerResult ? <div className="settings-power-overlay" role="status" aria-live="assertive">
      <span className="settings-power-overlay__spinner" aria-hidden="true" />
      <strong>{t(powerResult === "restart" ? "settings.system.restarting" : "settings.system.shuttingDown")}</strong>
      <p>{t(powerResult === "restart" ? "settings.system.powerOverlayRestart" : "settings.system.powerOverlayShutdown")}</p>
      <small>{t("settings.system.powerOverlayWaiting")}</small>
    </div> : null}
    {powerPrompt ? <RumahlModal
      open
      kind="alert"
      onClose={() => { if (!powerBusy) { setPowerPrompt(null); setPowerError(null); } }}
      title={t(powerPrompt === "restart" ? "settings.system.restartConfirmTitle" : "settings.system.shutdownConfirmTitle")}
      description={t(powerPrompt === "restart" ? "settings.system.restartConfirmDescription" : "settings.system.shutdownConfirmDescription")}
      application={t("settings.system")}
      closeLabel={t("settings.system.powerCancel")}
      actions={<>
        <Button data-autofocus disabled={powerBusy} onClick={() => { setPowerPrompt(null); setPowerError(null); }}>{t("settings.system.powerCancel")}</Button>
        <Button variant={powerPrompt === "shutdown" ? "danger" : "primary"} loading={powerBusy} onClick={() => void confirmPower()}>
          {t(powerPrompt === "shutdown" ? "settings.system.shutdownConfirm" : "settings.system.restartConfirm")}
        </Button>
      </>}
    >
      <span className="rumahl-dialog__symbol rumahl-dialog__symbol--danger" aria-hidden="true">!</span>
      {powerError ? <p className="settings-system-power__error" role="alert">{powerError}</p> : null}
    </RumahlModal> : null}
  </section>;
}

/** Settings → System → Hardware: attached server devices and resources. */
export function HardwareSettings() {
  const { t, locale } = useI18n();
  const { live } = useShell();
  const { data, error, loading, refresh } = useSystemInfo(live?.request);
  const hardware = data?.hardware;
  const { advancedSettings, terminal: developer } = useOptionalOsModePolicy();
  const unavailable = t("settings.system.unavailable");
  return <section className="display-settings system-settings hardware-settings settings-system-redesign">
    <SettingsHeading title={t("settings.system.hardware")} help={t("settings.system.hardwareHelp")} back="/settings/system" />
    <OverviewRows icon={<GridIcon />} label={t("settings.system.processor")}
      value={hardware?.cpuModel || (loading ? t("admin.loading") : unavailable)}
      facts={[
        { label: t("settings.system.cpuCores"), value: hardware?.sensors.cores ?? unavailable },
        { label: t("settings.system.memory"), value: formatBytes(locale, hardware?.memoryTotal) },
        ...(advancedSettings ? [{ label: t("settings.system.uptime"), value: formatUptime(hardware?.sensors.uptime) }] : [])
      ]}
      actions={<Button size="sm" onClick={refresh} loading={loading} disabled={!live?.request || loading}>{t("settings.system.refresh")}</Button>} />
    {error ? <p className="settings-footnote" role="status">{t("settings.system.refreshFailed")}</p> : null}
    <HardwareInfo info={data} error={error} />
    {developer && hardware ? <div className="settings-device-overview__actions">
      <CopyDetails details={hardware.sensors.metrics.map((metric) => ({
        label: metric.label, value: `${metric.value} ${metric.unit}`.trim()
      }))} />
    </div> : null}
  </section>;
}
