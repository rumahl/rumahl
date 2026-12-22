import { RumahlInput } from "@rumahl/ui/components";
import { useEffect, useState } from "react";
import { AdminRequestError, listAdminPolicies, setAdminPolicy, type AdminPolicies, type AdminPolicyDefinition, type AdminPolicyValue } from "../admin/api";
import { isByteQuota, isUnlimitedBytes, parsePolicyDraft, policyText, policyUnit, replaceAssignment } from "../admin/policy-editor";
import { Button } from "../components/Button";
import { SettingsHeading } from "../components/SettingsHeading";
import { useI18n } from "../i18n";
import type { MessageKey } from "../i18n/locales/en";
import { isAdministrator } from "./AdminSettings";
import { ShellLink } from "../routing/ShellLink";
import { useOptionalOsModePolicy } from "../preferences/OsMode";
import { useShell } from "../shell/ShellContext";
import { useStorageDetail, type DiskDevice } from "../system-info";
import { ModeDetails, UsageMeter, formatBytes, groupStorageDevices } from "./system-settings-parts";

const LIMIT_LABELS: Record<string, MessageKey> = {
  "rumahl.files.quota_bytes": "settings.system.personalLimit",
  "rumahl.apps.storage_quota_bytes": "settings.system.appLimit"
};

function limitAssignment(policies: AdminPolicies, key: string) {
  return policies.assignments.find((assignment) => assignment.subject === "device" && assignment.key === key);
}

function isLimitUnlimited(definition: AdminPolicyDefinition, value: AdminPolicyValue | null | undefined) {
  return !value || (isByteQuota(definition) && isUnlimitedBytes(value));
}

function StorageLimits({ admin }: { admin: boolean }) {
  const { t } = useI18n();
  const [policies, setPolicies] = useState<AdminPolicies | null>(null);
  const [drafts, setDrafts] = useState<Record<string, string>>({});
  const [failed, setFailed] = useState(false);
  const [busyKey, setBusyKey] = useState<string | null>(null);
  const [message, setMessage] = useState<{ tone: "success" | "error"; text: string } | null>(null);

  useEffect(() => {
    if (!admin) return;
    let disposed = false;
    listAdminPolicies().then((value) => {
      if (disposed) return;
      setPolicies(value);
      setFailed(false);
      const next: Record<string, string> = {};
      for (const definition of value.policies) {
        if (!LIMIT_LABELS[definition.key]) continue;
        const assigned = limitAssignment(value, definition.key);
        next[definition.key] = policyText(definition, assigned?.value ?? definition.default);
      }
      setDrafts(next);
    }).catch(() => {
      if (!disposed) setFailed(true);
    });
    return () => { disposed = true; };
  }, [admin]);

  if (!admin) return <p className="settings-footnote">{t("settings.system.storageLimitsHelp")}</p>;
  if (failed) return <div className="settings-group">
    <div className="setting">
      <div className="copy"><p role="alert">{t("settings.system.limitLoadFailed")}</p></div>
      <div className="visual"><ShellLink className="btn btn--secondary btn--sm" to="/settings/admin/policies">{t("settings.system.manageStorageLimits")}</ShellLink></div>
    </div>
  </div>;
  if (!policies) return <p className="settings-footnote">{t("admin.loading")}</p>;
  const definitions = policies.policies.filter((definition) => Boolean(LIMIT_LABELS[definition.key]));

  const save = async (definition: AdminPolicyDefinition, reset = false) => {
    if (busyKey) return;
    let value: AdminPolicyValue | null = null;
    if (!reset) {
      const parsed = parsePolicyDraft(definition, { mode: "custom", text: drafts[definition.key] ?? "" });
      if (!parsed.ok || parsed.value === null) {
        setMessage({ tone: "error", text: t("settings.system.limitSaveFailed") });
        return;
      }
      value = isByteQuota(definition) && isUnlimitedBytes(parsed.value) ? null : parsed.value;
    }
    setBusyKey(definition.key);
    setMessage(null);
    try {
      await setAdminPolicy("device", definition.key, value);
      setPolicies((previous) => previous ? {
        ...previous,
        assignments: replaceAssignment(previous.assignments, "device", definition.key, value)
      } : previous);
      setDrafts((previous) => ({
        ...previous,
        [definition.key]: value === null
          ? policyText(definition, definition.default)
          : policyText(definition, value)
      }));
      setMessage({ tone: "success", text: t("settings.system.limitSaved") });
    } catch (failure) {
      setMessage({
        tone: "error",
        text: t(failure instanceof AdminRequestError && failure.status === 403 ? "settings.network.adminRequired" : "settings.system.limitSaveFailed")
      });
    } finally {
      setBusyKey(null);
    }
  };

  return <>
    <div className="settings-group">
      {definitions.map((definition) => {
        const labelKey = LIMIT_LABELS[definition.key]!;
        const label = t(labelKey);
        const unit = policyUnit(definition);
        const assigned = limitAssignment(policies, definition.key);
        const effectiveValue = assigned?.value ?? definition.default;
        const current = policyText(definition, effectiveValue);
        const draft = drafts[definition.key] ?? current;
        const unlimited = isLimitUnlimited(definition, effectiveValue);
        const step = isByteQuota(definition) ? 0.1 : 1;
        return <div className="setting storage-limit-row" key={definition.key}>
          <div className="copy">
            <strong>{label}</strong>
            <p>{unlimited ? t("settings.system.unlimitedHelp") : t("settings.system.limitGbHelp")}</p>
          </div>
          <div className="visual storage-limit-control">
            <span className="storage-limit-input">
              <RumahlInput type="number" aria-label={label} value={draft}
                placeholder={t("settings.system.unlimited")}
                step={step}
                min={definition.minimum !== null ? definition.minimum / unit.factor : undefined}
                max={definition.maximum !== null ? definition.maximum / unit.factor : undefined}
                disabled={busyKey !== null}
                onChange={(event) => setDrafts((previous) => ({ ...previous, [definition.key]: event.target.value }))} />
              <span aria-hidden="true">{unit.label}</span>
            </span>
            <Button size="sm" variant="primary" loading={busyKey === definition.key}
              disabled={busyKey !== null || draft === current}
              onClick={() => void save(definition)}>{t("settings.system.apply")}</Button>
            {assigned ? <Button size="sm" variant="ghost" disabled={busyKey !== null} onClick={() => void save(definition, true)}>{t("settings.system.setUnlimited")}</Button> : null}
          </div>
        </div>;
      })}
    </div>
    {message ? <p className="network-config-status" data-tone={message.tone} role={message.tone === "error" ? "alert" : "status"}>{message.text}</p> : null}
    <p className="settings-footnote"><ShellLink to="/settings/admin/policies">{t("settings.system.manageStorageLimits")}</ShellLink></p>
  </>;
}

function levelFor(percent: number): "information" | "warning" | "error" {
  return percent >= 95 ? "error" : percent >= 90 ? "warning" : "information";
}

function StorageAlertMark({ level, label, title }: { level: string; label: string; title?: string | undefined }) {
  if (level !== "error" && level !== "warning") return null;
  return <span className="storage-alert-mark" data-level={level} role="img" aria-label={label} title={title ?? label}>!</span>;
}

function StorageDeviceList({ devices }: { devices: readonly DiskDevice[] }) {
  const { t, locale } = useI18n();
  const { advancedSettings, terminal: developer } = useOptionalOsModePolicy();
  const { drives, other } = groupStorageDevices(devices);
  const volume = (disk: DiskDevice, index: number) => {
    const title = disk.mount === "/" ? t("settings.system.systemVolume")
      : disk.model || t("settings.system.volumeNumber", { number: index + 1 });
    const alert = disk.level === "error" ? "error" : disk.level === "warning" ? "warning" : null;
    return <li className="storage-volume" key={disk.name} data-level={alert ?? "information"}>
      <div className="storage-volume__line">
        <strong>{title}<StorageAlertMark level={disk.level} label={t("storage.low.indicator")} title={t(alert === "error" ? "storage.low.errorTitle" : "storage.low.warningTitle")} /></strong>
        <span>{formatBytes(locale, disk.size)}</span>
      </div>
      {disk.mount === null ? <small>{t("settings.system.notMounted")}</small> : null}
      {advancedSettings ? <small>{[disk.mount, disk.fstype, developer ? `/dev/${disk.name}` : null].filter(Boolean).join(" · ")}</small> : null}
      {alert ? <small className="storage-volume__warning" data-level={alert}>{t(alert === "error" ? "storage.low.errorTitle" : "storage.low.warningTitle")} · {t("storage.low.volumeHint")}</small> : null}
      {typeof disk.percent === "number" && Number.isFinite(disk.percent)
        ? <UsageMeter percent={disk.percent} level={disk.level} label={title} /> : null}
    </li>;
  };
  return <div className="storage-drive-list">
    {drives.map(({ device, partitions }, index) => {
      const title = device.model || t("settings.system.driveNumber", { number: index + 1 });
      return <article className="settings-group storage-drive" key={device.name}>
        <header className="storage-volume__line">
          <div className="storage-drive__identity">
            <span className="storage-drive__icon" aria-hidden="true" />
            <div><h4>{title}</h4>{developer ? <code>/dev/{device.name}</code> : null}</div>
          </div>
          <strong>{formatBytes(locale, device.size)}</strong>
        </header>
        {partitions.length > 0 ? <ul aria-label={t("settings.system.partitionsOf", { name: title })}>{partitions.map(volume)}</ul>
          : device.mount ? <ul>{[device].map(volume)}</ul>
          : <p>{t("settings.system.noPartitions")}</p>}
      </article>;
    })}
    {other.length > 0 ? <section className="settings-group storage-drive">
      <h4>{t("settings.system.otherVolumes")}</h4>
      <ul>{other.map(volume)}</ul>
    </section> : null}
  </div>;
}

/** Settings → System → Storage: volumes, breakdown, personal files and app data. */
export function StorageSettings() {
  const { t, locale } = useI18n();
  const { snapshot, live } = useShell();
  const { data, error, loading, refresh } = useStorageDetail(live?.request, 5_000);
  const admin = isAdministrator(snapshot.user.role);
  const { advancedSettings } = useOptionalOsModePolicy();
  const unavailable = t("settings.system.unavailable");
  const root = data?.root ?? null;
  const disks = data?.disks ?? [];
  const personal = data?.personal ?? null;
  const apps = [...(data?.apps ?? [])].sort((a, b) => (b.usedBytes ?? -1) - (a.usedBytes ?? -1));
  const [appQuery, setAppQuery] = useState("");
  const query = appQuery.trim().toLocaleLowerCase(locale);
  const visibleApps = apps.filter((app) => `${app.title} ${app.id}`.toLocaleLowerCase(locale).includes(query));
  const hasRoot = typeof root?.percent === "number" && Number.isFinite(root.percent);
  const hasBreakdown = Boolean(data && (hasRoot || typeof personal?.usedBytes === "number" || apps.some((app) => typeof app.usedBytes === "number")));
  const appsUsed = apps.reduce((sum, app) => sum + (typeof app.usedBytes === "number" ? app.usedBytes : 0), 0);
  const personalUsed = typeof personal?.usedBytes === "number" ? personal.usedBytes : 0;
  const rootUsed = typeof root?.used === "number" ? root.used : 0;
  const systemUsed = Math.max(0, rootUsed - appsUsed - personalUsed);
  const breakdownBase = Math.max(1, appsUsed + personalUsed + systemUsed);
  const bytes = (value: number | null | undefined) => typeof value === "number" ? formatBytes(locale, value) : unavailable;
  const limitText = (value: number | null | undefined) => typeof value === "number" && value > 0 && !isUnlimitedBytes(value) ? formatBytes(locale, value) : t("settings.system.unlimited");
  const categories = [
    { key: "apps", label: t("settings.system.categoryApps"), bytes: appsUsed, help: null as string | null },
    { key: "personal", label: t("settings.system.categoryPersonal"), bytes: personalUsed, help: null as string | null },
    { key: "system", label: t("settings.system.categorySystem"), bytes: systemUsed, help: t("settings.system.categorySystemHelp") }
  ];
  const personalPercent = personal && personal.quotaBytes > 0 && !isUnlimitedBytes(personal.quotaBytes) && typeof personal.usedBytes === "number"
    ? personal.usedBytes / personal.quotaBytes * 100
    : null;

  return <section className="display-settings system-settings storage-settings settings-system-redesign">
    <SettingsHeading title={t("settings.system.storage")} help={t("settings.system.storageHelp")} back="/settings/system" />

    <div className="storage-drive-toolbar">
      <h3 className="section-title">{t("settings.system.drives")}</h3>
      <Button size="sm" onClick={refresh} loading={loading} disabled={!live?.request || loading}>{t("settings.system.refresh")}</Button>
    </div>
    {error ? <p className="settings-footnote" role="status">{t("settings.system.refreshFailed")}</p> : null}
    {disks.length > 0 ? <StorageDeviceList devices={disks} /> : <p className="settings-section-help">
      {loading ? t("admin.loading") : !data ? unavailable : t("settings.system.noDevices")}
    </p>}

    <h3 className="section-title">{t("settings.system.storageOverview")}</h3>
    <div className="settings-group">
      <div className="setting storage-root-row" data-level={root?.level ?? "information"}>
        <div className="copy">
          <strong>{t("settings.system.systemVolume")}<StorageAlertMark level={root?.level ?? "information"} label={t("storage.low.indicator")} title={t(root?.level === "error" ? "storage.low.errorTitle" : "storage.low.warningTitle")} /></strong>
          {advancedSettings && root?.mount ? <code>{root.mount}</code> : null}
          {root && (root.level === "error" || root.level === "warning")
            ? <p className="storage-root-row__warning" data-level={root.level} role="status">
                {t(root.level === "error" ? "storage.low.errorTitle" : "storage.low.warningTitle")} · {t("storage.low.volumeMessage", {
                  percent: Math.round(typeof root.percent === "number" ? root.percent : 0),
                  available: bytes(root.available),
                })}
              </p>
            : null}
        </div>
        <div className="visual storage-root-row__usage">
          <span><small>{t("settings.system.used")}</small>{loading && !root ? "…" : bytes(root?.used)}</span>
          <span><small>{t("settings.system.available")}</small>{loading && !root ? "…" : bytes(root?.available)}</span>
        </div>
      </div>
    </div>

    <h3 className="section-title">{t("settings.system.personalStorage")}</h3>
    <div className="settings-group">
      <div className="setting storage-owner-row">
        <div className="copy">
          <strong>{t("settings.system.personalStorage")}</strong>
          <p>{t("settings.system.personalStorageHelp")}</p>
          {personalPercent !== null ? <UsageMeter percent={personalPercent} level={levelFor(personalPercent)} label={t("settings.system.personalStorage")} /> : null}
        </div>
        <div className="visual storage-facts">
          <span><small>{t("settings.system.used")}</small>{bytes(personal?.usedBytes)}</span>
          <span><small>{t("settings.system.storageLimit")}</small>{limitText(personal?.quotaBytes)}</span>
          <ShellLink className="btn btn--secondary btn--sm" to="/app/files">{t("settings.system.openFiles")}</ShellLink>
        </div>
      </div>
    </div>

    <h3 className="section-title">{t("settings.system.storageBreakdown")}</h3>
    {hasBreakdown && categories.some((category) => category.bytes > 0) ? <div className="settings-storage-breakdown" aria-hidden="true">
      {categories.filter((category) => category.bytes > 0).map((category) =>
        <span key={category.key} data-category={category.key} style={{ flexGrow: category.bytes / breakdownBase }} />)}
    </div> : null}
    <div className="settings-group">
      {!hasBreakdown ? <div className="setting setting--value">
        <div className="copy"><strong>{t("settings.system.storageBreakdown")}</strong></div>
        <div className="visual"><span>{unavailable}</span></div>
      </div> : categories.map((category) => <div className="setting storage-category" data-category={category.key} key={category.key}>
        <div className="copy">
          <strong>{category.label}</strong>
          {category.help ? <p>{category.help}</p> : null}
        </div>
        <div className="visual storage-category__value">
          <span>{formatBytes(locale, category.bytes)}</span>
          <UsageMeter percent={category.bytes / breakdownBase * 100} level="information" label={category.label} />
        </div>
      </div>)}
    </div>

    <h3 className="section-title">{t("settings.system.appStorage")}</h3>
    <p className="settings-section-help">{t("settings.system.appStorageHelp")}</p>
    {apps.length > 0 ? <div className="settings-storage-search">
      <RumahlInput type="search" aria-label={t("settings.system.filterApps")} placeholder={t("settings.system.filterApps")}
        value={appQuery} onChange={(event) => setAppQuery(event.target.value)} />
    </div> : null}
    <div className="settings-group">
      {apps.length === 0 ? <div className="setting setting--value">
        <div className="copy"><strong>{t("settings.system.appStorage")}</strong></div>
        <div className="visual"><span>{error && !data ? unavailable : t("settings.system.noAppsStorage")}</span></div>
      </div> : visibleApps.length === 0 ? <div className="setting">
        <p role="status">{t("settings.system.noMatchingApps")}</p>
      </div> : visibleApps.map((app) => {
        const percent = typeof app.usedBytes === "number" && app.quotaBytes > 0 ? app.usedBytes / app.quotaBytes * 100 : null;
        return <div className="setting storage-owner-row" key={`${app.id}:${app.installationId}`}>
          <div className="copy">
            <strong>{app.title}</strong>
            <p><code>{app.id}</code></p>
            {percent !== null ? <UsageMeter percent={percent} level={levelFor(percent)} label={app.title} /> : null}
          </div>
          <div className="visual storage-facts">
            <span><small>{t("settings.system.used")}</small>{bytes(app.usedBytes)}</span>
            <span><small>{t("settings.system.storageLimit")}</small>{limitText(app.quotaBytes)}</span>
            <ShellLink className="btn btn--secondary btn--sm" to={`/settings/apps/${encodeURIComponent(app.id)}`}>{t("settings.appManage")}</ShellLink>
          </div>
        </div>;
      })}
    </div>
    {admin ? <ModeDetails label={t("settings.system.storageLimits")}><StorageLimits admin={admin} /></ModeDetails> : null}
  </section>;
}
