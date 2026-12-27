import { GroupContainer, GroupRow } from "@rumahl/ui/components";
import { InstallProgress } from "../components/InstallProgress";
import { PackageInstallProgress } from "../apps/PackageInstallProgress";
import { useCallback, useMemo, useRef, useState } from "react";
import { Button } from "../components/Button";
import { LoadingStatus } from "../components/LoadingStatus";
import { RumahlButtonGroup } from "../components/RumahlButtonGroup";
import { DesktopIcon, RefreshIcon } from "../icons";
import { SettingsHeading } from "../components/SettingsHeading";
import { ShellLink } from "../routing/ShellLink";
import { useI18n } from "../i18n";
import { useShell } from "../shell/ShellContext";
import { CATALOG_REFRESH_EVENT, useAppCatalog } from "../apps/AppCatalog";
import { shellAppTitle } from "../apps/useShellApps";
import { AppIcon } from "../apps/AppTile";
import {
  checkAppUpdates,
  installAppUpdate,
  installThemeUpdate,
  type AppUpdate,
  type ThemeUpdate,
} from "../apps/updates";
import { formatAppActionError, type InstalledApp } from "../apps/client";
import { PowerSystemError, powerSystem } from "../system-info";
import type { PackageInstallStatus } from "../apps/install-status";
import {
  checkSystemUpdates,
  discardSystemUpdate,
  downloadSystemUpdate,
  installSystemUpdate,
  rollbackSystemUpdate,
  selectSystemUpdate,
  type SystemUpdateStatus,
} from "../apps/system-updates";
import {
  applyFrontendUpdate,
  checkFrontendUpdateNow,
  useFrontendUpdate,
} from "../frontend-updates";
import { isAdministrator } from "./AdminSettings";
import { systemUpdateInProgress, useSystemUpdateStatus } from "./system-update-status";
import { formatBytes } from "./system-settings-parts";
import { isInstalledTheme, useThemeRegistry } from "../preferences/installed-themes";
import { useStoreSources } from "../store/sources";
import { showToast } from "../shell/toasts";
import { buildLabel, versionLabel } from "../system-labels";

function formatWhen(locale: string, value: number | null): string {
  if (!value) return "";
  return new Intl.DateTimeFormat(locale, { timeStyle: "short", dateStyle: "medium" }).format(new Date(value));
}

type UpdateView = "all" | "system" | "apps" | "themes";
type SystemAction = "check" | "download" | "discard" | "install" | "select" | "rollback" | "restart";

const SYSTEM_INSTALL_STEPS = {
  verifying: { label: "install.verifyingSystem", step: 1 },
  "backing-up": { label: "install.backingUpSystem", step: 2 },
  writing: { label: "install.writingSystem", step: 3 },
  finalizing: { label: "install.finalizingSystem", step: 4 },
} as const;

function UpdateProgress({ title, ...progress }: Parameters<typeof InstallProgress>[0]) {
  return <GroupRow className="shell-install-progress-row">
    <InstallProgress title={title} {...progress} />
  </GroupRow>;
}

const SYSTEM_ERROR_MESSAGES = {
  "bundle-corrupt": "updates.systemError.bundle",
  "decompressor-unavailable": "updates.systemError.bundle",
  "invalid-artifact": "updates.systemError.bundle",
  "artifact-unavailable": "updates.systemError.bundle",
  "checksum": "updates.systemError.bundle",
  "signature-invalid": "updates.systemError.verify",
  "trust-invalid": "updates.systemError.verify",
  "trust-unavailable": "updates.systemError.verify",
  "unsupported-bundle": "updates.systemError.compatibility",
  "invalid-version": "updates.systemError.compatibility",
  "wrong-architecture": "updates.systemError.compatibility",
  "version-not-newer": "updates.systemError.notNewer",
  "intermediate-update-required": "updates.systemError.intermediate",
  "schema-downgrade": "updates.systemError.migration",
  "migration-unsupported": "updates.systemError.migration",
  "payload-too-large": "updates.systemError.tooLarge",
  "kernel-too-large": "updates.systemError.tooLarge",
  "slot-unavailable": "updates.systemError.slot",
  "boot-config-failed": "updates.systemError.slot",
  "backup-failed": "updates.systemError.backup",
  "write-failed": "updates.systemError.write",
  "io": "updates.systemError.write",
  "storage-full": "updates.systemStorageFull",
  "helper-failed": "updates.systemError.helper",
  "apply-failed": "updates.systemError.helper",
  "platform-command-failed": "updates.systemError.helper",
  "invalid-helper-response": "updates.systemError.helper",
  "unavailable": "updates.systemError.helper",
  "install-failed": "updates.systemError.helper",
  "chain-unavailable": "updates.systemError.intermediate",
} as const;

function systemErrorMessage(t: ReturnType<typeof useI18n>["t"], code: string | null, detail: string | null): string {
  if (!code) return "";
  const key = SYSTEM_ERROR_MESSAGES[code as keyof typeof SYSTEM_ERROR_MESSAGES];
  const base = key ? t(key) : code;
  return detail ? `${base} (${detail})` : base;
}

export function UpdatesSettings() {
  const { t, locale } = useI18n();
  const { snapshot, live } = useShell();
  const demo = Boolean(live?.demo);
  const catalog = useAppCatalog();
  const { sources } = useStoreSources();
  const frontendUpdate = useFrontendUpdate();
  const themes = useThemeRegistry();
  const customThemes = useMemo(() => themes.filter((theme) => isInstalledTheme(theme.id)), [themes]);

  const [appUpdates, setAppUpdates] = useState<AppUpdate[]>([]);
  const [themeUpdates, setThemeUpdates] = useState<ThemeUpdate[]>([]);
  const [failedSources, setFailedSources] = useState<string[]>([]);
  const [appsCheckedAt, setAppsCheckedAt] = useState<number | null>(null);
  const [frontendCheckedAt, setFrontendCheckedAt] = useState<number | null>(null);
  const [frontendResult, setFrontendResult] = useState<Awaited<ReturnType<typeof checkFrontendUpdateNow>> | null>(null);
  const [view, setView] = useState<UpdateView>("all");
  const [checkingAll, setCheckingAll] = useState(false);
  const [checkingApps, setCheckingApps] = useState(false);
  const [packageStatus, setPackageStatus] = useState<PackageInstallStatus | null>(null);
  const [installBusy, setInstallBusy] = useState<string | null>(null);
  const [batch, setBatch] = useState<{ done: number; total: number } | null>(null);
  const installingAll = batch !== null;
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const [systemBusy, setSystemBusy] = useState<SystemAction | null>(null);
  const systemRequest = useRef(false);
  const [systemError, setSystemError] = useState<string | null>(null);
  const { status: systemState, failed: systemFailed, accept: acceptSystemState } = useSystemUpdateStatus(live?.request, Boolean(systemBusy));
  const systemUnavailable = systemFailed && !systemState;

  const apps = catalog.apps;
  const updateKey = (app: Pick<InstalledApp, "id" | "installationId">) => `${app.id}:${app.installationId}`;
  const updatesById = useMemo(() => new Map(appUpdates.map((update) => [updateKey(update.app), update])), [appUpdates]);
  const themeUpdatesById = useMemo(() => new Map(themeUpdates.map((update) => [update.theme.id, update])), [themeUpdates]);

  const runAppCheck = useCallback(async (): Promise<void> => {
    if (!live) return;
    setCheckingApps(true);
    setError(null);
    try {
      const result = await checkAppUpdates(live.request, sources, apps, new AbortController().signal, customThemes);
      setAppUpdates(result.updates);
      setThemeUpdates(result.themeUpdates);
      setFailedSources(result.failedSources);
      setAppsCheckedAt(result.checkedAt);
    } catch {
      setError(t("updates.checkFailed"));
    } finally {
      setCheckingApps(false);
    }
  }, [apps, customThemes, live, sources, t]);

  const checkApps = () => {
    if (!live || checkingApps || checkingAll || installBusy || installingAll) return;
    void runAppCheck();
  };

  const runSystem = async (kind: SystemAction, action: () => Promise<SystemUpdateStatus | null>) => {
    if (!live || systemRequest.current) return;
    systemRequest.current = true;
    setSystemBusy(kind);
    setSystemError(null);
    try {
      const value = await action();
      if (!value) throw new Error("Missing update status");
      acceptSystemState(value);
    } catch (failure) {
      const message = failure instanceof Error ? failure.message : "";
      setSystemError(message.endsWith("403") ? t("updates.systemInstallAdmin") : message.endsWith("501") ? t("updates.systemUnsupportedHelp") : t("updates.systemError"));
    } finally {
      systemRequest.current = false;
      setSystemBusy(null);
    }
  };

  const checkSystem = () => live ? runSystem("check", () => checkSystemUpdates(live.request, new AbortController().signal)) : undefined;

  const restartSystem = async () => {
    if (!live || systemBusy || demo) return;
    setSystemBusy("restart");
    setSystemError(null);
    const controller = new AbortController();
    const timeout = window.setTimeout(() => controller.abort(), 4000);
    try {
      await powerSystem(live.request, "restart", controller.signal);
    } catch (failure) {
      if (failure instanceof PowerSystemError) {
        window.clearTimeout(timeout);
        setSystemBusy(null);
        setSystemError(failure.code === "forbidden"
          ? t("settings.system.powerDenied")
          : t("settings.system.powerUnavailable"));
        return;
      }
      // A dropped connection or timeout means the reboot already started.
    }
    window.clearTimeout(timeout);
    try {
      localStorage.setItem("rumahl.lifecycle", JSON.stringify({ state: "restarting", at: Date.now() }));
    } catch { /* ignore */ }
    window.location.assign("/recovery?reason=restart");
  };

  const checkAll = async () => {
    if (!live || checkingAll || checkingApps || installBusy || installingAll) return;
    setCheckingAll(true);
    setFrontendResult(null);
    setNotice(null);
    setError(null);
    const frontend = checkFrontendUpdateNow().then((outcome) => {
      setFrontendResult(outcome);
      if (outcome === "checked") setFrontendCheckedAt(Date.now());
    });
    try {
      await Promise.allSettled([
        frontend,
        systemState && !systemState.disabled && !systemUpdateInProgress(systemState) ? checkSystem() : undefined,
        runAppCheck(),
      ]);
    } finally {
      setCheckingAll(false);
    }
  };

  const installOne = async (update: AppUpdate): Promise<boolean> => {
    if (!live) return false;
    if (demo) { setNotice(t("updates.demoOnly")); return false; }
    setInstallBusy(updateKey(update.app));
    setError(null);
    try {
      await installAppUpdate(live.request, update, new AbortController().signal, setPackageStatus);
      window.dispatchEvent(new Event(CATALOG_REFRESH_EVENT));
      setAppUpdates((previous) => previous.filter((entry) => updateKey(entry.app) !== updateKey(update.app)));
      showToast({ title: update.entry.title, message: t("store.updated"), variant: "success" });
      return true;
    } catch (failure) {
      const message = failure instanceof Error ? failure.message : "";
      setError(message.includes("certificate")
        ? t("updates.certificate")
        : `${t("updates.installFailed", { title: update.entry.title })} ${formatAppActionError(t, failure)}`);
      return false;
    } finally {
      setInstallBusy(null);
      setPackageStatus(null);
    }
  };

  const installThemeOne = async (update: ThemeUpdate): Promise<boolean> => {
    if (!live) return false;
    if (demo) { setNotice(t("updates.demoOnly")); return false; }
    setInstallBusy(`theme:${update.theme.id}`);
    setError(null);
    try {
      await installThemeUpdate(live.request, update, new AbortController().signal, setPackageStatus);
      setThemeUpdates((previous) => previous.filter((entry) => entry.theme.id !== update.theme.id));
      showToast({ title: update.entry.title, message: t("store.updated"), variant: "success" });
      return true;
    } catch (failure) {
      const message = failure instanceof Error ? failure.message : "";
      setError(message.includes("certificate")
        ? t("updates.certificate")
        : `${t("updates.installFailed", { title: update.entry.title })} ${formatAppActionError(t, failure)}`);
      return false;
    } finally {
      setInstallBusy(null);
      setPackageStatus(null);
    }
  };

  const updateCount = appUpdates.length + themeUpdates.length + (systemUpdateCount(systemState)) + (frontendUpdate.phase === "ready" ? 1 : 0);
  const installableThemes = themeUpdates.filter(({ entry }) => Boolean(entry.packageUrl));
  const installableCount = appUpdates.length + installableThemes.length;

  const installAll = async () => {
    if (!live || installingAll || installableCount === 0) return;
    setBatch({ done: 0, total: installableCount });
    setError(null);
    let done = 0;
    try {
      for (const update of appUpdates) {
        if (!await installOne(update)) return;
        setBatch({ done: ++done, total: installableCount });
      }
      for (const update of installableThemes) {
        if (!await installThemeOne(update)) return;
        setBatch({ done: ++done, total: installableCount });
      }
      setNotice(t("updates.batchDone", { count: done }));
    } finally {
      setBatch(null);
    }
  };

  const systemDisabled = systemState?.disabled ?? (systemState?.system && !systemState.system.ok ? "unsupported" : null);
  const systemUpdate = systemState?.update ?? null;
  const systemUpdates = systemState?.updates ?? (systemUpdate ? [systemUpdate] : []);
  const systemDownload = systemState?.download ?? null;
  const systemReady = systemDownload?.ready === true && systemDownload.version === systemUpdate?.version;
  const systemDownloading = systemDownload !== null && !systemDownload.ready && !systemState?.error;
  const systemSequentialReady = systemState?.sequential === true && systemUpdate !== null;
  const administrator = isAdministrator(snapshot.user.role);
  const systemCanInstall = systemState?.system?.ok === true && administrator;
  const systemRestarting = Boolean(systemState?.system?.nextSlot && systemState.system.rollbackArmed);
  const systemLocked = Boolean(systemBusy || systemFailed || systemRestarting || systemUpdateInProgress(systemState));
  const lastChecked = [appsCheckedAt, frontendCheckedAt, systemState?.checkedAt ? systemState.checkedAt * 1000 : null].filter((value): value is number => typeof value === "number").sort((a, b) => b - a)[0] ?? null;
  const orderedApps = [...catalog.apps].sort((a, b) =>
    Number(updatesById.has(updateKey(b))) - Number(updatesById.has(updateKey(a)))
  );
  const orderedThemes = [...customThemes].sort((a, b) =>
    Number(themeUpdatesById.has(b.id)) - Number(themeUpdatesById.has(a.id))
  );
  const appTitle = (app: InstalledApp) => shellAppTitle(app.id, app.title);

  const systemInstalling = systemBusy === "install" || systemState?.installing;
  const installProgress = systemInstalling ? systemState?.system?.installProgress : null;
  const installStep = installProgress ? SYSTEM_INSTALL_STEPS[installProgress.phase] : undefined;
  const written = installProgress?.phase === "writing" && installProgress.total > 0 ? installProgress : null;
  const systemTitle = systemError || systemState?.error ? t("updates.systemActionFailed")
    : systemBusy === "rollback" ? t("updates.rollingBack")
    : systemBusy === "discard" ? t("updates.deletingDownload")
    : systemRestarting ? t("updates.restartRequired")
    : systemBusy === "restart" ? t("updates.restarting")
    : systemInstalling ? t(installStep?.label ?? "updates.installing")
    : systemDownloading && systemDownload.finalizing ? t("updates.finishingDownload")
    : systemDownloading || systemBusy === "download" ? t("updates.systemDownloading")
    : systemState?.chainTarget ? t("updates.chainActive", { version: systemState.chainTarget })
    : systemReady && systemUpdate ? t("updates.systemReady", { version: systemUpdate.version })
    : systemBusy === "select" ? t("updates.loading")
    : systemBusy === "check" || systemState?.checking ? t("updates.checking")
    : null;
  const trackedDownload = systemDownloading && !systemError && systemDownload.total > 0 ? systemDownload : null;
  const downloadValue = trackedDownload ? Math.min(trackedDownload.total, Math.max(0, trackedDownload.bytes)) : 0;
  const progressDetail = trackedDownload ? t("store.installDownloadAmount", {
    received: formatBytes(locale, downloadValue), total: formatBytes(locale, trackedDownload.total),
  }) : systemDownloading && systemDownload.bytes > 0 ? t("updates.downloadReceived", { received: formatBytes(locale, systemDownload.bytes) }) : undefined;
  const activeApp = appUpdates.find(({ app }) => updateKey(app) === installBusy);
  const activeTitle = installBusy
    ? activeApp?.entry.title ??
      themeUpdates.find(({ theme }) => `theme:${theme.id}` === installBusy)?.entry.title
    : undefined;
  const externalAppUpdates = catalog.operations.filter((operation) => operation.action === "update" &&
    !appUpdates.some(({ app }) => operation.appId === app.id && installBusy === updateKey(app)));
  const hasOperations = Boolean(externalAppUpdates.length || systemTitle || checkingAll || checkingApps || frontendUpdate.phase === "downloading" || batch || installBusy);
  const heading = checkingAll ? t("updates.checking") : updateCount > 0
    ? updateCount === 1 ? t("updates.summaryOne") : t("updates.summary", { count: updateCount })
    : lastChecked ? t("updates.noUpdatesReported") : t("updates.neverChecked");

  return <section className="display-settings updates-settings">
    <SettingsHeading title={t("settings.updates")} help={t("settings.updatesHelp")} back="/settings" />

    <div className="updates-summary" data-available={updateCount > 0}>
      <span className="updates-summary__icon" aria-hidden="true"><RefreshIcon /></span>
      <div className="updates-summary__copy" aria-live="polite">
        <strong>{heading}</strong>
        <span>{lastChecked ? t("updates.lastChecked", { time: formatWhen(locale, lastChecked) }) : t("updates.checkAllHelp")}</span>
      </div>
      <Button variant="primary" loading={checkingAll} disabled={!live || checkingAll || checkingApps || installingAll || Boolean(installBusy)} onClick={() => void checkAll()}>{t("updates.checkAll")}</Button>
    </div>

    {hasOperations ? <section className="updates-operations" aria-label={t("updates.progressTitle")}>
      <h2>{t("updates.progressTitle")}</h2>
      <GroupContainer>
      {systemTitle ? systemError || systemState?.error || (systemReady && !systemInstalling && systemBusy !== "rollback" && systemBusy !== "discard") || systemRestarting
        ? <GroupRow title={<span role="status">{systemTitle}</span>} />
        : <UpdateProgress title={systemTitle}
            {...(written ? { value: written.written, max: written.total,
              detail: t("store.installDownloadAmount", { received: formatBytes(locale, written.written), total: formatBytes(locale, written.total) }) }
              : trackedDownload ? { value: downloadValue, max: trackedDownload.total, detail: progressDetail } : { detail: progressDetail })}
            {...(installStep ? { step: installStep.step, steps: 4 } : {})} /> : null}
      {checkingApps ? <UpdateProgress title={t("updates.checkingApps")} /> : null}
      {checkingAll && !checkingApps && !frontendResult ? <UpdateProgress title={t("updates.checking")} /> : null}
      {frontendUpdate.phase === "downloading" ? <UpdateProgress title={t("updates.frontendDownloading")} /> : null}
      {externalAppUpdates.map((operation) => <GroupRow key={operation.operationId} className="shell-install-progress-row"
        title={operation.title ?? operation.appId ?? t("updates.apps")}>
        <PackageInstallProgress appId={operation.appId}
          status={{ stage: "operation", operationStage: operation.stage, operationDetail: operation.detail }} />
      </GroupRow>)}
      {batch ? <UpdateProgress title={t("updates.batchProgress", { done: batch.done, total: batch.total })} value={batch.done} max={batch.total} /> : null}
      {installBusy ? <GroupRow className="shell-install-progress-row" title={activeTitle ?? t("updates.installing")}>
        <PackageInstallProgress status={packageStatus ?? { stage: "fetching" }}
          {...(activeApp ? { appId: activeApp.app.id } : {})} />
      </GroupRow> : null}
      </GroupContainer>
      {systemFailed && systemState ? <p className="updates-notice" role="status">{t("updates.statusInterrupted")}</p> : null}
    </section> : systemFailed && systemState ? <p className="updates-notice" role="status">{t("updates.statusInterrupted")}</p> : null}
    {notice ? <p className="updates-notice" role="status">{notice}</p> : null}
    {error ? <p className="updates-error" role="alert">{error}</p> : null}

    <div className="updates-navigation">
      <RumahlButtonGroup<UpdateView> label={t("updates.view")} value={view} onChange={setView}
        options={[
          { value: "all", label: t("updates.viewAll") },
          { value: "system", label: t("updates.os") },
          { value: "apps", label: t("updates.apps") },
          { value: "themes", label: t("updates.themes") },
        ]} />
    </div>

    {view === "all" || view === "system" ? <section className="updates-category">
      <div className="updates-section-head">
        <h2 className="section-title">{t("updates.os")}</h2>
        <ShellLink className="btn btn--secondary btn--sm" to="/settings/system/releases">{t("updates.releaseSettings")}</ShellLink>
      </div>
      <div className="settings-group updates-system-group">
        <div className="setting updates-system-row">
          <span className="updates-app-icon" aria-hidden="true"><DesktopIcon /></span>
          <div className="copy">
            <strong>{t("updates.frontend")}</strong>
            <p>{t("settings.system.version")}: {versionLabel(demo)} · {t("settings.system.build")}: {buildLabel(snapshot.shellBuildId, demo)}</p>
          </div>
          <div className="visual">
            {frontendUpdate.phase === "ready" ? <Button size="sm" variant="primary" disabled={Boolean(systemBusy || systemUpdateInProgress(systemState) || installBusy || installingAll)} onClick={applyFrontendUpdate}>{t("reload.now")}</Button>
              : <span className="updates-pill" data-tone={frontendResult === "checked" ? "ok" : "muted"}>
                {frontendUpdate.phase === "downloading" ? t("updates.frontendDownloading")
                  : frontendResult === "checked" ? t("updates.upToDateShort")
                  : frontendResult === "failed" ? t("updates.checkFailed")
                  : frontendResult === "unavailable" ? t("updates.frontendUnavailable") : t("updates.notChecked")}
              </span>}
          </div>
        </div>
        <div className="setting updates-system-row">
          <span className="updates-app-icon" aria-hidden="true"><RefreshIcon /></span>
          <div className="copy">
            <strong>{t("updates.systemImage")}</strong>
            <p>{systemDisabled === "development" ? t("updates.systemDevHelp")
              : systemDisabled === "unsupported" ? t("updates.systemUnsupportedHelp")
              : systemUnavailable ? t("updates.systemUnavailable")
              : systemState ? t("updates.installedImage", { version: systemState.installedVersion || t("settings.system.unavailable") })
              : t("updates.loading")}</p>
            {systemState?.checkedAt ? <p>{t("updates.lastChecked", { time: formatWhen(locale, systemState.checkedAt * 1000) })}</p> : null}
          </div>
          <div className="visual">
            {systemState && !systemDisabled && !systemUnavailable
              ? <Button size="sm" loading={systemBusy === "check" || systemState.checking} disabled={systemLocked || checkingAll}
                  onClick={() => void checkSystem()}>{t("updates.checkSystem")}</Button> : null}
          </div>
        </div>
        {systemRestarting ? <div className="setting updates-system-row" data-restart-required="true">
          <span className="updates-app-icon" aria-hidden="true"><RefreshIcon /></span>
          <div className="copy">
            <strong>{t("updates.restartRequired")}</strong>
            <p>{t("updates.restartRequiredHelp")}</p>
          </div>
          <div className="visual">
            <Button size="sm" variant="primary" loading={systemBusy === "restart"} disabled={Boolean(systemBusy) || demo}
              onClick={() => void restartSystem()}>{t("updates.restartNow")}</Button>
          </div>
        </div> : null}
      </div>
      {systemState && !systemDisabled && !systemUnavailable &&
        (systemUpdate || systemState.checkedAt || systemError || systemState.error || systemState.system?.rollbackAvailable) ? <div className="settings-group updates-release">
        {systemError || systemState.error ? <p className="updates-error" role="alert">
          {systemError || systemErrorMessage(t, systemState.error, systemState.errorDetail)}
        </p> : null}
        {systemUpdates.length > 1 ? <div>
          <strong>{t("updates.chooseVersion")}</strong>
          <div className="updates-version-choices" role="group" aria-label={t("updates.chooseVersion")}>
          {systemUpdates.map((release) => <Button key={release.version} size="sm"
            aria-pressed={systemState.selectedVersion === release.version}
            variant={systemState.selectedVersion === release.version ? "primary" : "secondary"}
            disabled={systemLocked} onClick={() => {
              if (live) void runSystem("select", () => selectSystemUpdate(live.request, release.version, new AbortController().signal));
            }}>{release.version} · {t(`updates.kind.${release.kind}`)}</Button>)}
          </div>
        </div> : null}
        {systemUpdate ? <>
          <div className="updates-release__heading">
            <div className="copy">
              <strong>{systemReady ? t("updates.systemReady", { version: systemUpdate.version }) : t("updates.systemAvailable", { version: systemUpdate.version })}</strong>
              {systemUpdate.size > 0 ? <p>{formatBytes(locale, systemUpdate.size)}</p> : null}
            </div>
            <div className="updates-actions">
              {systemRestarting && administrator ? <Button size="sm" variant="primary" loading={systemBusy === "restart"} disabled={Boolean(systemBusy) || demo}
                onClick={() => void restartSystem()}>{t("updates.restartNow")}</Button> : null}
              {!systemRestarting && !systemReady ? <Button size="sm" variant={systemSequentialReady ? "secondary" : "primary"} disabled={systemLocked} onClick={() => {
                if (live) void runSystem("download", () => downloadSystemUpdate(live.request, new AbortController().signal));
              }}>{t("updates.download")}</Button> : null}
              {!systemRestarting && systemDownload?.ready ? <Button size="sm" variant="secondary" loading={systemBusy === "discard"} disabled={systemLocked} onClick={() => {
                if (live) void runSystem("discard", () => discardSystemUpdate(live.request, new AbortController().signal));
              }}>{t("updates.deleteDownload")}</Button> : null}
              {!systemRestarting && (systemReady || systemSequentialReady) ? <Button size="sm" variant="primary" disabled={!systemCanInstall || systemLocked} onClick={() => {
                if (live) void runSystem("install", () => installSystemUpdate(live.request, new AbortController().signal));
              }}>{t("updates.install")}</Button> : null}
            </div>
          </div>
          {systemUpdate.notes ? <details className="updates-release-details">
            <summary>{t("updates.releaseNotes")}</summary><p className="updates-release-notes">{systemUpdate.notes}</p>
          </details> : null}
          {systemState.chainTarget ? <p className="settings-footnote">{t("updates.chainActiveHelp", { version: systemState.chainTarget })}</p> : null}
          {!administrator && (systemReady || systemSequentialReady) ? <p className="settings-footnote">{t("updates.systemInstallAdmin")}</p> : null}
        </> : !systemState.checking && systemState.checkedAt > 0 && !systemState.error && !systemError ? <strong>{t("updates.systemUpToDate")}</strong> : null}
        {systemState.system?.ok && systemState.system.rollbackAvailable && administrator ? <details className="updates-release-details">
          <summary>{t("updates.rollbackTitle")}</summary>
          <p>{t("updates.rollbackHelp")}</p>
          <Button size="sm" loading={systemBusy === "rollback"} disabled={systemLocked} onClick={() => {
            if (live) void runSystem("rollback", () => rollbackSystemUpdate(live.request, new AbortController().signal));
          }}>{t("updates.rollback")}</Button>
        </details> : null}
      </div> : null}
    </section> : null}

    {view === "all" || view === "apps" ? <section className="updates-category">
      <div className="updates-section-head">
        <div>
          <h2 className="section-title">{t("updates.apps")}</h2>
          <p className="settings-section-help">{t("updates.appsHelp")}</p>
        </div>
        <div className="updates-section-actions">
          <ShellLink className="btn btn--secondary btn--sm" to="/settings/store">{t("updates.storeSettings")}</ShellLink>
          <Button size="sm" loading={checkingApps} disabled={!live || checkingApps || checkingAll || installingAll || Boolean(installBusy)} onClick={() => void checkApps()}>{t("updates.checkApps")}</Button>
          {installableCount > 1 ? <Button size="sm" variant="primary" loading={installingAll} disabled={Boolean(installBusy) || demo || installingAll || checkingApps} onClick={() => void installAll()}>{t("updates.installAll")}</Button> : null}
        </div>
      </div>
      {catalog.status === "loading" || catalog.apps.length === 0 ? <div className="settings-group">
        {catalog.status === "loading" ? <div className="setting"><div className="copy"><LoadingStatus className="loading-status--inline" label={t("updates.loading")} /></div></div> : null}
        {catalog.status !== "loading" && catalog.apps.length === 0 ? <div className="setting"><div className="copy"><strong>{t("updates.noApps")}</strong></div></div> : null}
      </div> : null}
      {catalog.status !== "loading" && catalog.apps.length > 0 ? <div className="settings-group">
        {orderedApps.map((app) => {
          const key = updateKey(app);
          const update = updatesById.get(key);
          const busy = installBusy === key;
          return <div className="setting updates-app-row" data-available={Boolean(update)} key={key}>
            <span className="updates-app-icon" aria-hidden="true"><AppIcon app={{ id: app.id, title: appTitle(app), system: Boolean(app.system) }} /></span>
            <div className="copy">
              <strong>{appTitle(app)}</strong>
              <p>{update ? t("updates.appUpdateAvailable", { current: update.installedVersion, next: update.version }) : t("updates.appVersion", { version: app.version })}</p>
            </div>
            <div className="visual">
              {update ? <Button size="sm" variant="primary" loading={busy} disabled={demo || installingAll || checkingApps || Boolean(installBusy)} onClick={() => void installOne(update)}>{t("updates.update")}</Button>
                : appsCheckedAt && failedSources.length === 0 ? <span className="updates-pill" data-tone="ok">{t("updates.upToDateShort")}</span>
                : <span className="updates-pill" data-tone="muted">{t("updates.notChecked")}</span>}
            </div>
          </div>;
        })}
      </div> : null}
      {failedSources.length > 0 ? <p className="updates-notice" role="status">{t("updates.failedSources", { sources: failedSources.join(", ") })}</p> : null}

    </section> : null}
    {view === "all" || view === "themes" ? <section className="updates-category">
      <div className="updates-section-head">
        <div>
          <h2 className="section-title">{t("updates.themes")}</h2>
          <p className="settings-section-help">{t("updates.themesHelp")}</p>
        </div>
        <div className="updates-section-actions">
          <Button size="sm" loading={checkingApps} disabled={!live || checkingApps || checkingAll || installingAll || Boolean(installBusy)} onClick={() => void checkApps()}>{t("updates.checkThemes")}</Button>
        <ShellLink className="btn btn--secondary btn--sm" to="/settings/display/themes">{t("updates.manageThemes")}</ShellLink>
        </div>
      </div>
      <div className="settings-group">
        {customThemes.length === 0 ? <div className="setting"><div className="copy"><strong>{t("updates.noThemes")}</strong></div></div> : null}
        {orderedThemes.map((theme) => {
          const update = themeUpdatesById.get(theme.id);
          const busy = installBusy === `theme:${theme.id}`;
          const origin = theme.origin === "store" ? t("themes.fromStore") : t("themes.manual");
          return <div className="setting updates-app-row" data-available={Boolean(update)} key={`theme:${theme.id}`}>
            <span className="updates-app-icon updates-theme-icon" aria-hidden="true">◈</span>
            <div className="copy">
              <strong>{theme.name}</strong>
              <p>{update
                ? t("updates.appUpdateAvailable", { current: update.installedVersion, next: update.version })
                : `${origin}${theme.version ? ` · ${theme.version}` : ""}`} · <code>{theme.id}</code></p>
            </div>
            <div className="visual">
              {update ? <Button size="sm" variant="primary" loading={busy} disabled={demo || installingAll || checkingApps || Boolean(installBusy) || !update.entry.packageUrl} onClick={() => void installThemeOne(update)}>{t("updates.update")}</Button>
                : appsCheckedAt && failedSources.length === 0 ? <span className="updates-pill" data-tone="ok">{t("updates.upToDateShort")}</span>
                : <span className="updates-pill" data-tone="muted">{t("updates.notChecked")}</span>}
            </div>
          </div>;
        })}
      </div>
    </section> : null}
  </section>;
}

function systemUpdateCount(status: SystemUpdateStatus | null): number {
  if (!status || status.disabled) return 0;
  return status.updates.length > 0 || status.update ? 1 : 0;
}
