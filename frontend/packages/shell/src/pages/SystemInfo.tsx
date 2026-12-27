import { useI18n } from "../i18n";
import { useShell } from "../shell/ShellContext";
import { buildLabel, osName, sharedVersionLabel } from "../system-labels";
import type { SystemInfoData } from "../system-info";
import { InfoRow, formatSystemTime, osReleaseLabel } from "./system-settings-parts";

/** System overview: operating system, version and OS status. */
export function SystemInfo({ info = null, showIdentity = true }: { info?: SystemInfoData | null; showIdentity?: boolean }) {
  const { t, locale } = useI18n();
  const { snapshot, live } = useShell();
  const demo = Boolean(live?.demo);
  const unavailable = t("settings.system.unavailable");
  const protection = snapshot.systemStatus.protection === "active" ? t("status.protection.value") : t("status.protection.attention");
  const lastActivity = snapshot.systemStatus.lastActivityAtUnixMs ?? null;
  const os = info?.system.os ?? null;
  const release = osReleaseLabel(os?.osRelease);

  return <div className="system-panel system-overview">
    <h3 className="section-title">{t("settings.system.info")}</h3>
    <div className="settings-group">
      {showIdentity ? <InfoRow label={t("settings.system.os")} value={osName(demo)} /> : null}
      <InfoRow label={t("settings.system.osRelease")} value={release ?? unavailable} />
      <InfoRow label={t("settings.system.kernel")} value={os?.kernel || unavailable} mono />
      {showIdentity ? <InfoRow label={t("settings.system.version")} value={sharedVersionLabel(os?.version, demo)} mono /> : null}
      {showIdentity ? <InfoRow label={t("settings.system.build")} value={buildLabel(snapshot.shellBuildId, demo)} mono /> : null}
      <InfoRow label={t("settings.system.revision")} value={snapshot.revision || unavailable} mono />
    </div>

    <h3 className="section-title">{t("settings.system.status")}</h3>
    <div className="settings-group">
      <InfoRow label={t("settings.system.protection")} value={protection} />
      <InfoRow label={t("settings.system.installedApps")} value={String(snapshot.systemStatus.installedAppCount)} />
      <InfoRow label={t("settings.system.observed")} value={formatSystemTime(locale, snapshot.systemStatus.observedAtUnixMs, unavailable)} />
      <InfoRow label={t("settings.system.lastActivity")} value={formatSystemTime(locale, lastActivity, unavailable)} />
    </div>
  </div>;
}
