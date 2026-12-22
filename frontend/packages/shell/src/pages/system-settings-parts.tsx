import { useState, type ReactNode } from "react";
import { Button } from "../components/Button";
import { useI18n } from "../i18n";
import { useOptionalOsModePolicy } from "../preferences/OsMode";
import type { DiskDevice, NetworkInterface } from "../system-info";

export function primaryNetworkAdapter(adapters: readonly NetworkInterface[]) {
  const active = adapters.filter((adapter) =>
    adapter.state.toLowerCase() === "up" && adapter.kind !== "virtual" && adapter.name !== "lo");
  return active.find((adapter) => adapter.addresses.length > 0) ?? active[0];
}

export function OverviewRows({ icon, label, value, facts, actions }: {
  icon: ReactNode;
  label: string;
  value: string;
  facts: readonly { label: string; value: ReactNode }[];
  actions?: ReactNode;
}) {
  return <div className="settings-device-overview">
    <div className="settings-device-overview__identity">
      <span className="settings-device-overview__icon" aria-hidden="true">{icon}</span>
      <div><span>{label}</span><strong>{value}</strong></div>
    </div>
    {facts.length > 0 ? <dl>{facts.map((fact) => <div key={fact.label}><dt>{fact.label}</dt><dd>{fact.value}</dd></div>)}</dl> : null}
    {actions ? <div className="settings-device-overview__actions">{actions}</div> : null}
  </div>;
}

export function ModeDetails({ label, children }: { label: string; children: ReactNode }) {
  const { advancedSettings } = useOptionalOsModePolicy();
  return <details key={String(advancedSettings)} className="settings-mode-details" open={advancedSettings}>
    <summary>{label}</summary>
    <div className="settings-mode-details__content">{children}</div>
  </details>;
}

export function groupStorageDevices(devices: readonly DiskDevice[]) {
  const drives = new Map(devices.filter((device) => device.kind === "disk")
    .map((device) => [device.name, { device, partitions: [] as DiskDevice[] }]));
  const other: DiskDevice[] = [];
  for (const device of devices) {
    if (device.kind === "disk") continue;
    // Older servers omit topology. Match only a complete Linux partition suffix.
    const legacy = device.name.match(/^(.*\d)p\d+$/)?.[1] ?? device.name.match(/^([^\d]+)\d+$/)?.[1];
    const parent = device.parent === undefined ? legacy : device.parent;
    const drive = device.kind === "part" && parent ? drives.get(parent) : undefined;
    if (drive) drive.partitions.push(device);
    else other.push(device);
  }
  return { drives: [...drives.values()], other };
}

export function CopyDetails({ details }: { details: readonly { label: string; value: string }[] }) {
  const { t } = useI18n();
  const [status, setStatus] = useState<"copied" | "copyFailed" | null>(null);
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(details.map(({ label, value }) => `${label}: ${value}`).join("\n"));
      setStatus("copied");
    } catch {
      setStatus("copyFailed");
    }
  };
  return <>
    <Button size="sm" onClick={() => void copy()}>{t("settings.system.copyDetails")}</Button>
    <span className="settings-device-overview__feedback" role="status">{status ? t(`settings.system.${status}`) : ""}</span>
  </>;
}

export function InfoRow({ label, value, mono, help }: { label: string; value: ReactNode; mono?: boolean; help?: string }) {
  return <div className="setting setting--value">
    <div className="copy"><strong>{label}</strong>{help ? <p>{help}</p> : null}</div>
    <div className="visual">{mono ? <code>{value}</code> : <span>{value}</span>}</div>
  </div>;
}

export function UsageMeter({ percent, level = "information", label }: { percent: number; level?: string; label: string }) {
  const clamped = Math.max(0, Math.min(100, percent));
  const rounded = Math.round(clamped);
  return <div className="system-usage" data-level={level}>
    <progress className="system-usage__bar" max={100} value={clamped} aria-label={label}
      aria-valuemin={0} aria-valuemax={100} aria-valuenow={rounded} />
    <span className="system-usage__value">{rounded} %</span>
  </div>;
}

export function formatBytes(locale: string, value: number | null | undefined): string {
  if (typeof value !== "number" || !Number.isFinite(value) || value < 0) return "—";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let amount = value;
  let unit = 0;
  while (amount >= 1024 && unit < units.length - 1) {
    amount /= 1024;
    unit += 1;
  }
  const digits = unit === 0 ? 0 : amount >= 100 ? 0 : 1;
  return `${new Intl.NumberFormat(locale, { maximumFractionDigits: digits }).format(amount)} ${units[unit]}`;
}

export function formatUptime(seconds: number | null | undefined): string {
  if (typeof seconds !== "number" || !Number.isFinite(seconds) || seconds < 0) return "—";
  const total = Math.floor(seconds);
  const days = Math.floor(total / 86_400);
  const hours = Math.floor((total % 86_400) / 3_600);
  const minutes = Math.floor((total % 3_600) / 60);
  return days > 0 ? `${days}d ${hours}h ${minutes}m` : hours > 0 ? `${hours}h ${minutes}m` : `${minutes}m`;
}

export function formatSystemTime(locale: string, value: number | null | undefined, unavailable: string): string {
  if (!value) return unavailable;
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? unavailable : new Intl.DateTimeFormat(locale, { dateStyle: "medium", timeStyle: "short" }).format(date);
}

export function osReleaseLabel(release: Record<string, string> | undefined): string | null {
  const pretty = release?.PRETTY_NAME?.trim();
  if (pretty) return pretty;
  const name = release?.NAME?.trim();
  if (!name) return null;
  const version = release?.VERSION?.trim() || release?.VERSION_ID?.trim();
  return version ? `${name} ${version}` : name;
}
