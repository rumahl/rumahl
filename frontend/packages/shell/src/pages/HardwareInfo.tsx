import type { MessageKey } from "../i18n/locales/en";
import { useI18n } from "../i18n";
import type { SystemInfoData } from "../system-info";
import { InfoRow, ModeDetails, UsageMeter, formatBytes } from "./system-settings-parts";

const METRIC_LABELS: Record<string, MessageKey> = {
  cpu: "settings.system.cpuLoad",
  memory: "settings.system.memory",
  temperature: "settings.system.temperature"
};

function deviceKindKey(kind: string): MessageKey {
  if (kind === "part") return "settings.system.deviceType.partition";
  if (kind === "disk") return "settings.system.deviceType.disk";
  return "settings.system.deviceType.device";
}

export function HardwareInfo({ info, error = false }: { info: SystemInfoData | null; error?: boolean }) {
  const { t, locale } = useI18n();
  const unavailable = t("settings.system.unavailable");
  const missing = !info;
  const hardware = info?.hardware;
  const sensors = hardware?.sensors;
  const formatNumber = (value: number) => new Intl.NumberFormat(locale, { maximumFractionDigits: 1 }).format(value);

  return <div className="system-panel system-hardware">
    <h3 className="section-title">{t("settings.system.resources")}</h3>
    <div className="settings-group">
      <InfoRow label={t("settings.system.memory")} value={
        hardware?.memoryTotal
          ? `${formatBytes(locale, hardware.memoryUsed)} / ${formatBytes(locale, hardware.memoryTotal)}`
          : unavailable
      } />
      {hardware?.swapTotal
        ? <InfoRow label={t("settings.system.swap")} value={`${formatBytes(locale, hardware.swapUsed ?? 0)} / ${formatBytes(locale, hardware.swapTotal)}`} />
        : null}
      {sensors?.metrics.map((metric) => {
        const label = METRIC_LABELS[metric.id] ? t(METRIC_LABELS[metric.id]!) : metric.label;
        return <div className="setting setting--value system-metric" data-level={metric.level} key={metric.id}>
          <div className="copy"><strong>{label}</strong></div>
          <div className="visual">
            {metric.unit === "%"
              ? <UsageMeter percent={metric.value} level={metric.level} label={label} />
              : <span>{`${formatNumber(metric.value)} ${metric.unit}`.trim()}</span>}
          </div>
        </div>;
      })}
      {error && !sensors ? <InfoRow label={t("settings.system.sensors")} value={unavailable} /> : null}
    </div>
    <ModeDetails label={t("settings.system.attachedDevices")}>
      <div className="settings-group">
        {!hardware || hardware.disks.length === 0 ? <div className="setting setting--value">
          <div className="copy"><strong>{t("settings.system.attachedDevices")}</strong></div>
          <div className="visual"><span>{missing || error ? unavailable : t("settings.system.noDevices")}</span></div>
        </div> : hardware.disks.map((disk, index) => {
          const alert = disk.level === "error" ? "error" : disk.level === "warning" ? "warning" : null;
          return <div className="setting system-device-row" key={`${disk.name}-${index}`} data-level={alert ?? "information"}>
          <div className="copy">
            <strong>{disk.model || `/dev/${disk.name}`}{alert ? <span className="storage-alert-mark" data-level={alert} role="img" aria-label={t("storage.low.indicator")} title={t(alert === "error" ? "storage.low.errorTitle" : "storage.low.warningTitle")}>!</span> : null}</strong>
            <p>{disk.model ? `/dev/${disk.name} · ` : ""}{t(deviceKindKey(disk.kind))}</p>
            {alert ? <p className="storage-volume__warning" data-level={alert}>{t(alert === "error" ? "storage.low.errorTitle" : "storage.low.warningTitle")} · {t("storage.low.volumeHint")}</p> : null}
            {typeof disk.percent === "number" && Number.isFinite(disk.percent)
              ? <UsageMeter percent={disk.percent} level={disk.level} label={`${t("settings.system.usage")} ${disk.model || disk.name}`} />
              : null}
          </div>
          <div className="visual system-device-row__facts">
            <span><small>{t("settings.system.capacity")}</small>{formatBytes(locale, disk.size)}</span>
            <span><small>{t("settings.system.storageLocation")}</small>{disk.mount || t("settings.system.notMounted")}</span>
            <span><small>{t("settings.system.filesystem")}</small>{disk.fstype || unavailable}</span>
          </div>
        </div>;
        })}
      </div>
    </ModeDetails>
  </div>;
}
