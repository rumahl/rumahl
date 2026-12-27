import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import {
  AppNavLayout,
  AppSidebar,
  Button,
  GroupContainer,
  GroupRow,
  IconButton,
  RumahlButtonGroup,
  RumahlSearchField,
  RumahlSelect,
  SidenavItem,
  SidenavSection,
  Table,
  type MobileIslandNavItem,
  type TableColumn
} from "@rumahl/ui/components";
import { useI18n } from "../../i18n";
import { useShell } from "../../shell/ShellContext";
import { useShellApps, useShellServices, type ShellApp } from "../useShellApps";
import { fetchAppRuntime, operationStageLabel, type AppRuntime } from "../client";
import { useAppCatalog } from "../AppCatalog";
import { AppIcon } from "../AppTile";
import { windowBelongsToLink } from "../../shell/dock-model";
import { fetchAudit, fetchComponents, fetchProcesses, fetchSensors, processAction, restartComponent, type AuditEvent, type ProcessInfo, type RecoveryComponent, type Sensors } from "../recovery-client";
import { fetchStreamSessions, type StreamSession } from "../../stream-client";
import { fetchStorageDetail, type StorageDetail } from "../../system-info";
import { formatBytes } from "../../pages/system-settings-parts";
import { describeAuditEvent } from "../../shell/audit-copy";
import { useAppTopbarHost } from "../../components/ProtectedWindow";
import { useElementWidth } from "../../components/useElementWidth";
import { BoltIcon, DocumentIcon, ExternalLinkIcon, GridIcon, PulseIcon, RefreshIcon, SettingsIcon, ShieldIcon, SlidersIcon, SparkIcon, StoreIcon, TerminalIcon, WarningTriangleIcon, WindowStackIcon } from "../../icons";
import type { ShellWindow } from "../../shell-state";
import type { MessageKey } from "../../i18n/locales/en";
import { domainMaxFor, formatNumber, numericValues, ResourceMetricCard, ResourcePlot } from "../../components/ResourceCharts";
import "./activity-manager.css";

const COMPONENT_LABEL: Readonly<Record<string, MessageKey>> = {
  shell: "tasks.serviceShell",
  platform: "tasks.servicePlatform",
  renderer: "tasks.serviceRenderer",
  audit: "tasks.serviceAudit",
  apps: "tasks.serviceApps",
  monitor: "tasks.serviceMonitor",
  diagnostics: "tasks.serviceDiagnostics",
  accounts: "tasks.serviceAccounts",
  updates: "tasks.serviceUpdates"
};

type Page = "overview" | "usage" | "processes" | "programs" | "services";
type ProcessFilter = "all" | "active" | "services" | "core" | "suspended" | "mine";
type ProcessSortKey = "cpu" | "memory" | "threads" | "network";

interface UsageMetric {
  id: string;
  label: string;
  unit: string;
  level: string;
  values: readonly (number | null)[];
  format?: ((value: number) => string) | undefined;
  note?: string | undefined;
}

interface Sample {
  at: number;
  cpu: number | null;
  memory: number | null;
  temperature: number | null;
  networkRx: number | null;
  networkTx: number | null;
  diskRead: number | null;
  diskWrite: number | null;
  coreUsage: readonly number[];
}

const HISTORY_LIMIT = 60;
const POLL_MS = 3000;
const SENSOR_SAMPLE_MS = 1000;

function formatUptime(seconds: number): string {
  const days = Math.floor(seconds / 86_400);
  const hours = Math.floor((seconds % 86_400) / 3_600);
  const minutes = Math.floor((seconds % 3_600) / 60);
  return days > 0 ? `${days}d ${hours}h` : hours > 0 ? `${hours}h ${minutes}m` : `${minutes}m`;
}

function formatRate(locale: string, bytesPerSecond: number): string {
  const value = Math.max(0, bytesPerSecond);
  if (value >= 1024 ** 3) return `${formatNumber(locale, value / 1024 ** 3)} GiB/s`;
  if (value >= 1024 ** 2) return `${formatNumber(locale, value / 1024 ** 2)} MiB/s`;
  if (value >= 1024) return `${formatNumber(locale, value / 1024)} KiB/s`;
  return `${formatNumber(locale, value)} B/s`;
}

function matchesApp(window: ShellWindow, app: ShellApp): boolean {
  return window.id === `app:${app.id}`
    || window.id.startsWith(`app:${app.id}#`)
    || window.id === app.path
    || windowBelongsToLink(window, app.path);
}

function metricLabel(t: (key: MessageKey) => string, id: string, fallback: string): string {
  if (id === "cpu") return t("tasks.metric.cpu");
  if (id === "memory") return t("tasks.metric.memory");
  if (id === "temperature") return t("tasks.metric.temperature");
  return fallback;
}

function serviceStateText(t: (key: MessageKey) => string, state: string): string {
  if (state === "running") return t("tasks.serviceRunning");
  if (state === "unknown") return t("tasks.serviceUnknown");
  if (state === "disabled") return t("tasks.serviceUnavailable");
  return state;
}

function processStateText(t: (key: MessageKey) => string, state: string): string {
  switch (state) {
    case "R": return t("tasks.processState.running");
    case "S": return t("tasks.processState.sleeping");
    case "D": return t("tasks.processState.waiting");
    case "T": case "t": return t("tasks.processState.stopped");
    case "Z": return t("tasks.processState.zombie");
    case "I": return t("tasks.processState.idle");
    case "X": case "x": return t("tasks.processState.dead");
    default: return state || t("tasks.processState.other");
  }
}

function processVisual(process: ProcessInfo): { icon: ReactNode; tone: string } {
  const text = `${process.displayName} ${process.name} ${process.command}`.toLowerCase();
  if (text.includes("platform service") || process.command.toLowerCase().includes("rumahl-platform-service")) return { icon: <SettingsIcon />, tone: "service" };
  if (text.includes("display service") || text.includes("frontend/packages/ssr/server.js")) return { icon: <WindowStackIcon />, tone: "display" };
  if (text.includes("app supervisor") || text.includes("rumahl-runtime-supervisor")) return { icon: <GridIcon />, tone: "apps" };
  if (text.includes("host service") || text.includes("rumahl-host-config")) return { icon: <SlidersIcon />, tone: "system" };
  if (text.includes("recovery") || process.name.toLowerCase().startsWith("rumahl-recover")) return { icon: <ShieldIcon />, tone: "recovery" };
  if (text.includes("terminal") || text.includes("rumahl-cli") || text.includes("command line")) return { icon: <TerminalIcon />, tone: "terminal" };
  if (text.includes("update service") || text.includes("rumahl-update")) return { icon: <RefreshIcon />, tone: "service" };
  if (text.includes("linux runtime") || text.includes("com.rumahl.linux-runtime")) return { icon: <SparkIcon />, tone: "runtime" };
  if (/(^|\s)(chrome|chromium|firefox|edge|brave|electron)(\s|$)/.test(text)) return { icon: <WindowStackIcon />, tone: "browser" };
  if (/(sshd|ssh|nginx|apache|httpd|caddy|traefik|tailscale|wireguard|networkmanager|iwd|dhcp|avahi)/.test(text)) return { icon: <ExternalLinkIcon />, tone: "network" };
  if (/(docker|containerd|runc|podman)/.test(text)) return { icon: <GridIcon />, tone: "container" };
  if (/(postgres|mysql|mariadb|redis|mongo|sqlite)/.test(text)) return { icon: <StoreIcon />, tone: "database" };
  if (/(disk|storage|mount|fsck|lvm|mdadm|blockdev)/.test(text)) return { icon: <DocumentIcon />, tone: "storage" };
  if (/(bash|zsh|fish|node|deno|bun|python|perl|ruby|java|tmux|screen)/.test(process.name.toLowerCase()) || /^(sh|bash|zsh|fish)$/.test(process.command.toLowerCase())) return { icon: <TerminalIcon />, tone: "terminal" };
  if (/(kernel|kthread|rcu_|migration|watchdog)/.test(process.name.toLowerCase())) return { icon: <BoltIcon />, tone: "system" };
  if (/(systemd|udev|init|dbus|login|agetty|journald|polkit)/.test(text)) return { icon: <SettingsIcon />, tone: "system" };
  const initial = (process.displayName || process.name || "?").trim().charAt(0).toUpperCase() || "?";
  return { icon: <span className="activity-manager__processInitial">{initial}</span>, tone: "default" };
}

function metricOf(sensors: Sensors | null, id: string): { value: number; unit: string; level: string; label: string } | null {
  const metric = sensors?.metrics.find((entry) => entry.id === id);
  return metric ? { value: metric.value, unit: metric.unit, level: metric.level, label: metric.label } : null;
}

function stats(values: readonly (number | null)[]): { current: number | null; min: number | null; max: number | null; avg: number | null } {
  const numeric = numericValues(values);
  if (!numeric.length) return { current: null, min: null, max: null, avg: null };
  return {
    current: numeric[numeric.length - 1] ?? null,
    min: Math.min(...numeric),
    max: Math.max(...numeric),
    avg: numeric.reduce((sum, entry) => sum + entry, 0) / numeric.length
  };
}

/** Activity Manager: RUI pages for live usage charts, programs, restarts and background services. */
export function ActivityManagerApp() {
  const { t, locale } = useI18n();
  const { live, state, dispatch, open, snapshot, mode } = useShell();
  const mobile = mode === "mobile";
  const topbarHost = useAppTopbarHost();
  const catalog = useAppCatalog();
  const managed = useShellApps({ includeDisabled: true, includeBackground: true });
  const services = useShellServices({ includeDisabled: true });
  const [page, setPage] = useState<Page>("overview");
  const [usageMetric, setUsageMetric] = useState("cpu");
  const [appRuntimes, setAppRuntimes] = useState<ReadonlyMap<string, AppRuntime>>(() => new Map());
  const [searches, setSearches] = useState({ processes: "", programs: "", services: "" });
  const [sensors, setSensors] = useState<Sensors | null>(null);
  const [sensorsError, setSensorsError] = useState(false);
  const [storage, setStorage] = useState<StorageDetail | null>(null);
  const [processes, setProcesses] = useState<readonly ProcessInfo[]>([]);
  const [processesError, setProcessesError] = useState(false);
  const [processFilter, setProcessFilter] = useState<ProcessFilter>("all");
  const [processSort, setProcessSort] = useState<{ key: ProcessSortKey; direction: "asc" | "desc" }>({ key: "cpu", direction: "desc" });
  const [selectedPids, setSelectedPids] = useState<ReadonlySet<number>>(() => new Set());
  const [processBusy, setProcessBusy] = useState<string | null>(null);
  const lastSelectedPid = useRef<number | null>(null);
  const [components, setComponents] = useState<readonly RecoveryComponent[] | null>(null);
  const [componentsError, setComponentsError] = useState(false);
  const [sessions, setSessions] = useState<readonly StreamSession[]>([]);
  const [problems, setProblems] = useState<readonly AuditEvent[]>([]);
  const [history, setHistory] = useState<readonly Sample[]>([]);
  const [updatedAt, setUpdatedAt] = useState<number | null>(null);
  const [revision, setRevision] = useState(0);
  const [sidebarCollapsed, setSidebarCollapsed] = useState(() => {
    try { return localStorage.getItem("rumahl.tasks.sidebarCollapsed") === "1"; } catch { return false; }
  });
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    const request = live?.request;
    if (!request) { setSensors(null); setComponents(null); return; }
    let stopped = false;
    let sampling = false;
    const sampleSensors = async () => {
      if (sampling) return;
      sampling = true;
      try {
        const value = await fetchSensors(request);
        if (stopped) return;
        setSensors(value);
        setSensorsError(false);
        setHistory((previous) => [...previous, {
          at: Date.now(),
          cpu: value.metrics.find((entry) => entry.id === "cpu")?.value ?? null,
          memory: value.metrics.find((entry) => entry.id === "memory")?.value ?? null,
          temperature: value.metrics.find((entry) => entry.id === "temperature")?.value ?? null,
          networkRx: value.network?.rxBytesPerSec ?? null,
          networkTx: value.network?.txBytesPerSec ?? null,
          diskRead: value.disk?.readBytesPerSec ?? null,
          diskWrite: value.disk?.writeBytesPerSec ?? null,
          coreUsage: value.coreUsage ?? []
        }].slice(-HISTORY_LIMIT));
        setUpdatedAt(Date.now());
      } catch {
        if (!stopped) setSensorsError(true);
      } finally {
        sampling = false;
      }
    };
    const load = async () => {
      const [componentResult, sessionResult, auditResult, processResult] = await Promise.allSettled([
        fetchComponents(request),
        fetchStreamSessions(request),
        fetchAudit(request, { outcome: "failure", limit: 6 }),
        fetchProcesses(request)
      ]);
      if (stopped) return;
      if (componentResult.status === "fulfilled") { setComponents(componentResult.value.components); setComponentsError(false); }
      else setComponentsError(true);
      if (sessionResult.status === "fulfilled") setSessions(sessionResult.value);
      if (auditResult.status === "fulfilled") setProblems(auditResult.value.events);
      if (processResult.status === "fulfilled") { setProcesses(processResult.value.processes); setProcessesError(false); }
      else setProcessesError(true);
      setUpdatedAt(Date.now());
    };
    void sampleSensors();
    void load();
    const sensorTimer = window.setInterval(() => {
      if (document.visibilityState === "visible") void sampleSensors();
    }, SENSOR_SAMPLE_MS);
    const timer = window.setInterval(() => {
      if (document.visibilityState === "visible") void load();
    }, POLL_MS);
    return () => { stopped = true; window.clearInterval(sensorTimer); window.clearInterval(timer); };
  }, [live?.request, revision]);

  useEffect(() => {
    const request = live?.request;
    if (!request) { setStorage(null); return; }
    let stopped = false;
    const loadStorage = async () => {
      try {
        const value = await fetchStorageDetail(request);
        if (!stopped) setStorage(value);
      } catch { /* storage banner simply stays absent */ }
    };
    void loadStorage();
    const timer = window.setInterval(() => {
      if (document.visibilityState === "visible") void loadStorage();
    }, 15_000);
    return () => { stopped = true; window.clearInterval(timer); };
  }, [live?.request, revision]);

  const containerApps = useMemo(() => catalog.apps.filter((app) => app.runtime === "container"), [catalog.apps]);
  useEffect(() => {
    const request = live?.request;
    if (!request || !containerApps.length) { setAppRuntimes(new Map()); return; }
    const controller = new AbortController();
    let timer: number | undefined;
    const poll = async () => {
      const current = new Map<string, AppRuntime>();
      for (let offset = 0; offset < containerApps.length && !controller.signal.aborted; offset += 4) {
        const batch = await Promise.allSettled(containerApps.slice(offset, offset + 4).map((app) => {
          const includeUsage = (page === "programs" && app.system !== "service") || (page === "services" && app.system === "service");
          return fetchAppRuntime(request, app, controller.signal, includeUsage);
        }));
        for (const result of batch) {
          if (result.status === "fulfilled") current.set(result.value.installationId, result.value);
        }
      }
      if (!controller.signal.aborted) {
        setAppRuntimes(current);
        schedule();
      }
    };
    function schedule() {
      timer = window.setTimeout(() => {
        if (document.visibilityState === "visible") void poll();
        else schedule();
      }, 8000);
    }
    void poll();
    return () => { controller.abort(); window.clearTimeout(timer); };
  }, [containerApps, live?.request, page, revision]);

  const windows = useMemo(() => [...state.windows].sort((left, right) => {
    if (left.id === state.focusedWindowId) return -1;
    if (right.id === state.focusedWindowId) return 1;
    return left.id.localeCompare(right.id);
  }), [state.windows, state.focusedWindowId]);
  const programs = useMemo(() => managed.filter((app) => !app.subapp), [managed]);
  const windowsForApp = useCallback((app: ShellApp) => state.windows.filter((window) => matchesApp(window, app)), [state.windows]);
  const sessionForApp = useCallback((app: ShellApp) => sessions.find((session) => session.title === app.title), [sessions]);
  const runtimeForApp = (app: ShellApp) => app.installationId ? appRuntimes.get(app.installationId) : undefined;
  const liveStatusForApp = (app: ShellApp) => app.installationId ? catalog.statuses[app.installationId] : undefined;
  const runningForApp = (app: ShellApp) => {
    const status = liveStatusForApp(app);
    if (status) return status.state === "running" || status.state === "ready";
    if (app.runtime === "container") return false;
    return windowsForApp(app).length > 0 || Boolean(sessionForApp(app));
  };
  const runningPrograms = programs.filter(runningForApp).length;
  const activeServices = (components?.filter((component) => component.state === "running").length ?? 0)
    + services.filter(runningForApp).length;

  function statusForApp(app: ShellApp) {
    const running = runningForApp(app);
    const status = liveStatusForApp(app);
    const unknown = status ? status.state === "unknown" : app.runtime === "container" || Boolean(app.service && !running);
    return <span className={`activity-manager__state${running ? " is-active" : ""}`}>
      <i aria-hidden="true" />{t(running ? "tasks.status.running" : unknown ? "tasks.serviceUnknown" : "tasks.status.idle")}
    </span>;
  }

  const usageColumns = (usageForRow: (row: Parameters<NonNullable<TableColumn["render"]>>[0]) => { cpuPercent?: number | null; memoryBytes?: number | null } | undefined): TableColumn[] => [
    { key: "cpu", header: t("tasks.metric.cpu"), align: "end", render: (row) => {
      const cpu = usageForRow(row)?.cpuPercent;
      return cpu == null ? "—" : `${formatNumber(locale, cpu)} %`;
    } },
    { key: "memory", header: t("tasks.metric.memory"), align: "end", render: (row) => {
      const memory = usageForRow(row)?.memoryBytes;
      return memory == null ? "—" : `${formatNumber(locale, memory / 1024 ** 2)} MiB`;
    } },
  ];

  async function restartProgram(app: ShellApp) {
    if (busy || !app.launchable) return;
    setBusy(app.id);
    setError(null);
    const details = catalog.apps.find((entry) => entry.id === app.id);
    const request = live?.request;
    const appWindows = windowsForApp(app);
    const needsRuntimeRestart = Boolean(
      details && request && (
        details.runtime === "container"
        || details.runtime === "upstream"
        || details.systemCapabilities?.includes("com.rumahl.streaming.v1")
      )
    );
    try {
      if (needsRuntimeRestart && details && request) {
        const response = await restartComponent(request, "app", {
          appId: details.id,
          installationId: details.installationId
        });
        if (!response.ok) throw new Error("restart failed");
      }
      for (const window of appWindows) dispatch({ type: "close-window", id: window.id });
      await new Promise((resolve) => setTimeout(resolve, 180));
      open(app.path);
      setRevision((value) => value + 1);
    } catch {
      setError(t("tasks.restartFailed", { name: app.title }));
    } finally {
      setBusy(null);
    }
  }

  const updateTime = updatedAt
    ? new Intl.DateTimeFormat(locale, { timeStyle: "medium" }).format(new Date(updatedAt))
    : "—";
  const cpuValue = metricOf(sensors, "cpu");
  const memoryValue = metricOf(sensors, "memory");
  const temperatureValue = metricOf(sensors, "temperature");
  const cpuHistory = history.map((sample) => sample.cpu);
  const memoryHistory = history.map((sample) => sample.memory);
  const temperatureHistory = history.map((sample) => sample.temperature);
  const networkHistory = history.map((sample) =>
    sample.networkRx !== null && sample.networkTx !== null ? sample.networkRx + sample.networkTx : null);
  const storageAlertVolume = storage
    ? [storage.root, ...storage.disks.filter((disk) => disk.mount !== null)]
        .filter((volume) => volume.level === "error" || volume.level === "warning")
        .sort((left, right) => Number(right.level === "error") - Number(left.level === "error"))[0]
    : undefined;
  const storageAlert = storageAlertVolume ? (storageAlertVolume.level === "error" ? "error" as const : "warning" as const) : null;
  const storageAlertAvailable = storageAlertVolume && "available" in storageAlertVolume ? storageAlertVolume.available : null;

  const diskHistory = history.map((sample) =>
    sample.diskRead !== null && sample.diskWrite !== null ? sample.diskRead + sample.diskWrite : null);
  const latestNetwork = sensors?.network ?? null;
  const latestDisk = sensors?.disk ?? null;
  const coreUsage = sensors?.coreUsage ?? history.at(-1)?.coreUsage ?? [];
  const usageMetrics: UsageMetric[] = [
    { id: "cpu", label: metricLabel(t, "cpu", "CPU"), unit: cpuValue?.unit ?? "%", level: cpuValue?.level ?? "information", values: cpuHistory },
    { id: "memory", label: metricLabel(t, "memory", "Memory"), unit: memoryValue?.unit ?? "%", level: memoryValue?.level ?? "information", values: memoryHistory },
    ...(temperatureValue ? [{ id: "temperature", label: metricLabel(t, "temperature", "Temperature"), unit: temperatureValue.unit, level: temperatureValue.level, values: temperatureHistory }] : []),
    { id: "network", label: t("tasks.metric.network"), unit: "B/s", level: "information", values: networkHistory, format: (entry) => formatRate(locale, entry),
      note: latestNetwork ? `${t("tasks.usage.receive")} ${formatRate(locale, latestNetwork.rxBytesPerSec)} · ${t("tasks.usage.send")} ${formatRate(locale, latestNetwork.txBytesPerSec)}` : undefined },
    { id: "disk", label: t("tasks.metric.disk"), unit: "B/s", level: "information", values: diskHistory, format: (entry) => formatRate(locale, entry),
      note: latestDisk ? `${t("tasks.usage.read")} ${formatRate(locale, latestDisk.readBytesPerSec)} · ${t("tasks.usage.write")} ${formatRate(locale, latestDisk.writeBytesPerSec)}${latestDisk.activePercent !== null ? ` · ${t("tasks.usage.active")} ${formatNumber(locale, latestDisk.activePercent)}%` : ""}` : undefined },
  ];
  const selectedMetric = usageMetrics.find(({ id }) => id === usageMetric) ?? usageMetrics[0]!;

  const pages: { id: Page; label: string; icon: ReactNode }[] = [
    { id: "overview", label: t("tasks.page.overview"), icon: <GridIcon /> },
    { id: "usage", label: t("tasks.page.usage"), icon: <SlidersIcon /> },
    { id: "processes", label: t("tasks.page.processes"), icon: <PulseIcon /> },
    { id: "programs", label: t("tasks.page.programs"), icon: <WindowStackIcon /> },
    { id: "services", label: t("tasks.page.services"), icon: <SettingsIcon /> }
  ];
  const mobileNav: MobileIslandNavItem[] = pages.map((entry) => ({
    id: entry.id,
    label: entry.id === "services" ? t("tasks.page.servicesShort") : entry.label,
    icon: entry.icon
  }));

  const searchPage = page === "processes" || page === "programs" || page === "services" ? page : null;
  const toggleSidebar = () => setSidebarCollapsed((previous) => {
    const next = !previous;
    try { localStorage.setItem("rumahl.tasks.sidebarCollapsed", next ? "1" : "0"); } catch { /* storage can be disabled */ }
    return next;
  });
  const topbarWidth = useElementWidth(topbarHost);
  const searchBelow = searchPage !== null && (mobile || (topbarHost !== null && topbarWidth > 0 && topbarWidth < 640));
  const searchField = searchPage ? <RumahlSearchField
    aria-label={t("tasks.search")}
    placeholder={t("tasks.search")}
    clearLabel={t("settings.clearSearch")}
    value={searches[searchPage]}
    onValueChange={(value) => setSearches((previous) => ({ ...previous, [searchPage]: value }))}
  /> : null;
  const topbar = <div className={`activity-manager-topbar${topbarHost ? "" : " activity-manager-topbar--inline"}`}>
    <IconButton className="activity-manager-topbar__menu" size="sm" variant="ghost"
      label={t(sidebarCollapsed ? "tasks.sidebarFull" : "tasks.sidebarIcons")}
      title={t(sidebarCollapsed ? "tasks.sidebarFull" : "tasks.sidebarIcons")}
      aria-pressed={sidebarCollapsed} onClick={toggleSidebar}>
      <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" aria-hidden="true"><path d="M4 7h16M4 12h16M4 17h16" /></svg>
    </IconButton>
    <div className="activity-manager-topbar__brand">
      <span className="activity-manager-topbar__mark" aria-hidden="true"><AppIcon app={{ id: "tasks", title: t("tasks.title"), system: true }} /></span>
      <strong>{t("tasks.title")}</strong>
    </div>
    {searchPage && !searchBelow ? <div className="activity-manager-topbar__search">{searchField}</div> : <span className="activity-manager-topbar__spacer" />}
    <span className="activity-manager-topbar__meta">{t("tasks.updated", { time: updateTime })}</span>
    <IconButton size="sm" variant="ghost" label={t("tasks.refresh")} title={t("tasks.refresh")} onClick={() => setRevision((value) => value + 1)}>
      <RefreshIcon />
    </IconButton>
  </div>;

  const programColumns: TableColumn[] = [
    { key: "program", header: t("tasks.column.program"), render: (row) => {
      const app = row.app as ShellApp;
      const appWindows = windowsForApp(app);
      const session = sessionForApp(app);
      return <span className="activity-manager__identity">
        <span className="activity-manager__icon" aria-hidden="true"><AppIcon app={app} /></span>
        <span>
          <strong>{app.title}</strong>
          {appWindows.length > 0
            ? <small>{t("tasks.windowCount", { count: appWindows.length })}</small>
            : session ? <small>{t("tasks.sessionRunning")}</small> : null}
        </span>
      </span>;
    } },
    { key: "status", header: t("tasks.column.status"), render: (row) => statusForApp(row.app as ShellApp) },
    ...usageColumns((row) => runtimeForApp(row.app as ShellApp)?.usage),
    { key: "actions", header: t("tasks.actions"), align: "end", render: (row) => {
      const app = row.app as ShellApp;
      const appWindows = windowsForApp(app);
      const running = runningForApp(app);
      const restarting = busy === app.id;
      return <div className="activity-manager__rowActions">
        {appWindows.length > 0 ? <Button size="xs" variant="ghost" onClick={() => {
          const target = appWindows.find((window) => window.id === state.focusedWindowId) ?? appWindows[0]!;
          if (target.minimized) dispatch({ type: "toggle-minimize", id: target.id });
          dispatch({ type: "focus-window", id: target.id });
          open(target.location ?? app.path);
        }}>{t("tasks.action.show")}</Button> : null}
        {app.launchable && (running
          ? <Button size="xs" variant="secondary" loading={restarting} onClick={() => void restartProgram(app)}>
              {restarting ? t("tasks.action.restarting") : t("tasks.action.restart")}
            </Button>
          : <Button size="xs" variant="primary" onClick={() => open(app.path)}>{t("tasks.action.open")}</Button>)}
        {running && app.launchable && appWindows.length === 0
          ? <Button size="xs" variant="ghost" onClick={() => open(app.path)}>{t("tasks.action.open")}</Button>
          : null}
      </div>;
    } }
  ];

  const sortColumn = (key: ProcessSortKey) => ({
    sort: processSort.key === key
      ? processSort.direction === "asc" ? "ascending" as const : "descending" as const
      : "none" as const,
    onSort: () => setProcessSort((previous) => previous.key === key
      ? { key, direction: previous.direction === "desc" ? "asc" : "desc" }
      : { key, direction: "desc" })
  });
  const processColumns: TableColumn[] = [
    { key: "process", header: t("tasks.column.process"), render: (row) => {
      const process = row.process as ProcessInfo;
      const visual = processVisual(process);
      return <span className="activity-manager__identity">
        <span className={`activity-manager__icon activity-manager__processIcon is-${visual.tone}`} aria-hidden="true">{visual.icon}</span>
        <span>
          <strong>{process.displayName || process.name}</strong>
          <small className="activity-manager__process-command" title={process.command}>{process.command}</small>
        </span>
      </span>;
    } },
    { key: "pid", header: t("tasks.column.pid"), align: "end", render: (row) => String((row.process as ProcessInfo).pid) },
    { key: "user", header: t("tasks.column.user"), render: (row) => (row.process as ProcessInfo).user },
    { key: "state", header: t("tasks.column.state"), render: (row) => processStateText(t, (row.process as ProcessInfo).state) },
    { key: "cpu", header: t("tasks.metric.cpu"), align: "end", ...sortColumn("cpu"), render: (row) => {
      const cpu = (row.process as ProcessInfo).cpuPercent;
      return cpu == null ? "—" : `${formatNumber(locale, cpu)} %`;
    } },
    { key: "memory", header: t("tasks.metric.memory"), align: "end", ...sortColumn("memory"), render: (row) => {
      const memory = (row.process as ProcessInfo).memoryBytes;
      return `${formatNumber(locale, memory / 1024 ** 2)} MiB`;
    } },
    { key: "threads", header: t("tasks.column.threads"), align: "end", ...sortColumn("threads"), render: (row) => String((row.process as ProcessInfo).threads) },
    { key: "network", header: t("tasks.metric.network"), align: "end", ...sortColumn("network"), render: (row) => {
      const network = (row.process as ProcessInfo).networkBytesPerSec;
      return network == null ? "—" : formatRate(locale, network);
    } },
  ];

  const serviceColumns: TableColumn[] = [
    { key: "service", header: t("tasks.column.service"), render: (row) => {
      if (row.kind === "app") {
        const service = row.service as ShellApp;
        return <span className="activity-manager__identity">
          <span className="activity-manager__icon" aria-hidden="true"><AppIcon app={service} /></span>
          <strong>{service.title}</strong>
        </span>;
      }
      const component = row.component as RecoveryComponent;
      return <span className="activity-manager__identity">
        <span className="activity-manager__icon" aria-hidden="true"><SettingsIcon /></span>
        <strong>{t(COMPONENT_LABEL[component.id] ?? "tasks.servicePlatform")}</strong>
      </span>;
    } },
    { key: "status", header: t("tasks.column.status"), render: (row) => {
      if (row.kind === "app") return statusForApp(row.service as ShellApp);
      const component = row.component as RecoveryComponent;
      return <span className={`activity-manager__state${component.state === "running" ? " is-active" : ""}`}><i aria-hidden="true" />{serviceStateText(t, component.state)}</span>;
    } },
    ...usageColumns((row) => row.kind === "app" ? runtimeForApp(row.service as ShellApp)?.usage : (row.component as RecoveryComponent).usage),
    { key: "actions", header: t("tasks.actions"), align: "end", render: () => null }
  ];

  const serviceRows = [
    ...services.map((service) => ({ key: service.id, kind: "app", service })),
    ...(components ?? []).map((component) => ({ key: component.id, kind: "component", component }))
  ];

  const query = page === "processes" || page === "programs" || page === "services" ? searches[page].trim().toLocaleLowerCase(locale) : "";
  const matches = (label: string) => label.toLocaleLowerCase(locale).includes(query);
  const filteredPrograms = programs.filter(({ title, id }) => matches(title) || matches(id));
  const currentUsername = snapshot?.user?.username?.toLocaleLowerCase(locale) ?? "";
  const filterOptions: { value: ProcessFilter; label: string }[] = [
    { value: "all", label: t("tasks.filter.all") },
    { value: "active", label: t("tasks.filter.active") },
    { value: "services", label: t("tasks.filter.services") },
    { value: "core", label: t("tasks.filter.core") },
    { value: "suspended", label: t("tasks.filter.suspended") },
    ...(currentUsername ? [{ value: "mine" as const, label: t("tasks.filter.mine") }] : [])
  ];
  const filterMatches = (process: ProcessInfo) => {
    switch (processFilter) {
      case "active": return process.state === "R" || (process.cpuPercent ?? 0) >= 0.1;
      case "services": return process.protected || process.displayName !== process.name || process.user === "root";
      case "core": return process.protected;
      case "suspended": return process.state === "T" || process.state === "t";
      case "mine": return process.user.toLocaleLowerCase(locale) === currentUsername;
      default: return true;
    }
  };
  const filteredProcesses = processes.filter((process) =>
    filterMatches(process) && (
      !query || matches(process.displayName || process.name) || matches(process.name) || matches(process.command)
      || matches(process.user) || String(process.pid).includes(query) || matches(processStateText(t, process.state))
    )
  );
  const processSortValue = (process: ProcessInfo, key: ProcessSortKey): number => {
    const value = key === "cpu" ? process.cpuPercent
      : key === "memory" ? process.memoryBytes
        : key === "threads" ? process.threads
          : process.networkBytesPerSec;
    return value ?? -1;
  };
  const sortedProcesses = [...filteredProcesses].sort((left, right) => {
    const difference = processSortValue(left, processSort.key) - processSortValue(right, processSort.key);
    if (difference !== 0) return processSort.direction === "desc" ? -difference : difference;
    const cpuDifference = (right.cpuPercent ?? -1) - (left.cpuPercent ?? -1);
    if (cpuDifference !== 0) return cpuDifference;
    return left.pid - right.pid;
  });
  const selectedProcesses = processes.filter((process) => selectedPids.has(process.pid));
  const selectionHasProtected = selectedProcesses.some((process) => process.protected);
  function selectProcess(pid: number, event: { ctrlKey: boolean; metaKey: boolean; shiftKey: boolean }) {
    setSelectedPids((previous) => {
      const next = new Set(previous);
      if (event.shiftKey && lastSelectedPid.current !== null) {
        const from = sortedProcesses.findIndex((process) => process.pid === lastSelectedPid.current);
        const to = sortedProcesses.findIndex((process) => process.pid === pid);
        if (from >= 0 && to >= 0) {
          for (const process of sortedProcesses.slice(Math.min(from, to), Math.max(from, to) + 1)) next.add(process.pid);
          return next;
        }
      }
      if (event.metaKey || event.ctrlKey) {
        if (next.has(pid)) next.delete(pid); else next.add(pid);
      } else {
        next.clear();
        next.add(pid);
      }
      return next;
    });
    lastSelectedPid.current = pid;
  }
  async function runProcessAction(action: "terminate" | "kill" | "suspend" | "resume") {
    const request = live?.request;
    if (!request || !selectedProcesses.length || processBusy) return;
    if (selectionHasProtected) {
      setError(t("tasks.processCoreSelected"));
      return;
    }
    const actionLabel = t(action === "terminate" ? "tasks.action.endTask" : action === "kill" ? "tasks.action.forceEnd" : action === "suspend" ? "tasks.action.suspend" : "tasks.action.resume");
    if (!window.confirm(t("tasks.processConfirm", { action: actionLabel, count: selectedProcesses.length }))) return;
    setProcessBusy(action);
    setError(null);
    try {
      const results = await processAction(request, action, selectedProcesses.map((process) => process.pid), new AbortController().signal);
      const failed = results.filter((result) => !result.ok).length;
      if (failed) setError(t("tasks.processActionFailed", { count: failed }));
      setSelectedPids(new Set());
      setRevision((value) => value + 1);
    } catch {
      setError(t("tasks.processActionUnavailable"));
    } finally {
      setProcessBusy(null);
    }
  }
  const filteredServices = serviceRows.filter((row) =>
    "service" in row ? matches(row.service.title) || matches(row.service.id)
      : matches(t(COMPONENT_LABEL[row.component.id] ?? "tasks.servicePlatform")) || matches(row.component.id)
  );

  return <>
    {topbarHost ? createPortal(topbar, topbarHost) : null}
    <div className="activity-manager-app">
      {!topbarHost ? topbar : null}
      <AppNavLayout
        className={`activity-manager-layout${sidebarCollapsed ? " is-sidebar-collapsed" : ""}`}
        contentClassName="activity-manager-content"
        sidebar={<AppSidebar className={`activity-manager-sidebar${sidebarCollapsed ? " is-collapsed" : ""}`}>
          <SidenavSection>
            {pages.map((entry) => <SidenavItem key={entry.id} as="button" type="button"
              current={page === entry.id} onClick={() => setPage(entry.id)}
              title={sidebarCollapsed ? entry.label : undefined}
              icon={entry.icon}>{entry.label}</SidenavItem>)}
          </SidenavSection>
          <SidenavSection>
            <SidenavItem as="button" type="button" icon={<AppIcon app={{ id: "activity", title: t("nav.activity"), system: true }} />} title={sidebarCollapsed ? t("tasks.overview.allActivity") : undefined} onClick={() => open("/activity")}>{t("tasks.overview.allActivity")}</SidenavItem>
            <SidenavItem as="button" type="button" icon={<SettingsIcon />} title={sidebarCollapsed ? t("tasks.openSystem") : undefined} onClick={() => open("/settings/system")}>{t("tasks.openSystem")}</SidenavItem>
          </SidenavSection>
        </AppSidebar>}
        mobileNav={{ label: t("tasks.pagesLabel"), items: mobileNav, value: page, onChange: (id) => setPage(id as Page) }}
      >
        <section className={`activity-manager__page activity-manager__page--${page}`} aria-label={t(`tasks.page.${page}`)}>
          {error ? <p className="activity-manager__error" role="alert">{error}</p> : null}

          {page === "overview" ? <div className="activity-manager__scrollArea activity-manager__overview">
            {storageAlert ? <button type="button" className="activity-manager__storageBanner" data-level={storageAlert}
              onClick={() => open("/settings/system/storage")}>
              <span className="activity-manager__storageBannerIcon" aria-hidden="true"><WarningTriangleIcon /></span>
              <span className="activity-manager__storageBannerCopy">
                <strong>{t(storageAlert === "error" ? "storage.low.errorTitle" : "storage.low.warningTitle")}</strong>
                <small>{t(storageAlert === "error" ? "storage.low.errorMessage" : "storage.low.warningMessage", {
                  percent: Math.round(storageAlertVolume?.percent ?? 0),
                  available: formatBytes(locale, storageAlertAvailable),
                })}</small>
              </span>
              <span className="activity-manager__storageBannerAction">{t("storage.low.manage")}</span>
            </button> : null}
            <div className="activity-manager__summary">
              {([
                { label: "tasks.overview.runningPrograms", value: runningPrograms, icon: <GridIcon />, target: "programs" },
                { label: "tasks.overview.openWindows", value: windows.length, icon: <WindowStackIcon />, target: "programs" },
                { label: "tasks.overview.activeServices", value: componentsError && !services.length ? "—" : activeServices, icon: <SettingsIcon />, target: "services" },
                { label: "tasks.overview.processes", value: processesError && !processes.length ? "—" : processes.length, icon: <PulseIcon />, target: "processes" },
              ] as const).map(({ label, value, icon, target }) =>
                <button key={label} type="button" className="activity-manager__summary-card" onClick={() => setPage(target)}>
                  <span>{icon}{t(label)}</span>
                  <strong>{value}</strong>
                </button>
              )}
            </div>

            {catalog.operations.length > 0 ? <section className="activity-manager__overviewSection">
              <div className="activity-manager__overviewHead">
                <h2>{t("tasks.operations")}</h2>
              </div>
              <GroupContainer className="activity-manager__operations">
                {catalog.operations.map((operation) => {
                  const app = managed.find((candidate) => candidate.id === operation.appId);
                  const title = operation.title ?? app?.title ?? operation.appId ?? t("tasks.operations");
                  return <GroupRow key={operation.operationId}
                    title={title}
                    description={operation.detail ?? undefined}
                    value={operationStageLabel(t, operation.stage)} />;
                })}
              </GroupContainer>
            </section> : null}

            <section className="activity-manager__overviewSection">
              <div className="activity-manager__overviewHead">
                <h2>{t("tasks.usage")}</h2>
                <Button size="xs" variant="secondary" onClick={() => setPage("usage")}>{t("tasks.page.usage")} →</Button>
              </div>
              {sensorsError && !sensors
                ? <p className="activity-manager__empty">{t("tasks.usageUnavailable")}</p>
                : <div className="activity-manager__metrics">
                    <ResourceMetricCard id="cpu" label={metricLabel(t, "cpu", "CPU")} value={cpuValue?.value ?? null} unit={cpuValue?.unit ?? "%"} level={cpuValue?.level ?? "information"} values={cpuHistory} locale={locale} compact windowSize={HISTORY_LIMIT} />
                    <ResourceMetricCard id="memory" label={metricLabel(t, "memory", "Memory")} value={memoryValue?.value ?? null} unit={memoryValue?.unit ?? "%"} level={memoryValue?.level ?? "information"} values={memoryHistory} locale={locale} compact windowSize={HISTORY_LIMIT} />
                    {temperatureValue ? <ResourceMetricCard id="temperature" label={metricLabel(t, "temperature", "Temperature")} value={temperatureValue.value} unit={temperatureValue.unit} level={temperatureValue.level} values={temperatureHistory} locale={locale} compact windowSize={HISTORY_LIMIT} /> : null}
                    {latestNetwork ? <ResourceMetricCard id="network" label={t("tasks.metric.network")} value={latestNetwork.rxBytesPerSec + latestNetwork.txBytesPerSec} unit="B/s" level="information" values={networkHistory} locale={locale} compact windowSize={HISTORY_LIMIT} format={(entry) => formatRate(locale, entry)} /> : null}
                    {latestDisk ? <ResourceMetricCard id="disk" label={t("tasks.metric.disk")} value={latestDisk.readBytesPerSec + latestDisk.writeBytesPerSec} unit="B/s" level="information" values={diskHistory} locale={locale} compact windowSize={HISTORY_LIMIT} format={(entry) => formatRate(locale, entry)} /> : null}
                    {sensors?.uptime !== null && sensors?.uptime !== undefined
                      ? <article className="activity-manager__metric activity-manager__metric--uptime is-compact">
                          <div className="activity-manager__metricTop">
                            <span>{t("tasks.uptime")}</span>
                            <strong>{formatUptime(sensors.uptime)}</strong>
                          </div>
                          <small className="activity-manager__metricHint">{sensors.cores ? t("tasks.cores", { count: sensors.cores }) : ""}</small>
                        </article>
                      : null}
                  </div>}
            </section>

            <section className="activity-manager__overviewSection">
              <div className="activity-manager__overviewHead">
                <h2>{t("tasks.overview.latest")}</h2>
                <Button size="xs" variant="secondary" onClick={() => open("/activity")}>{t("tasks.overview.allActivity")}</Button>
              </div>
              {problems.length === 0
                ? <p className="activity-manager__empty">{t("tasks.overview.noProblems")}</p>
                : <GroupContainer className="activity-manager__problems">
                    {problems.slice(0, 4).map((event) => {
                      const copy = describeAuditEvent(t, event, managed);
                      const when = new Intl.DateTimeFormat(locale, { dateStyle: "medium", timeStyle: "short" }).format(new Date(event.at * 1000));
                      return <GroupRow key={event.sequence}
                        title={<span className="activity-manager__problemTitle"><i className={`activity-manager__problemDot is-${copy.level}`} aria-hidden="true" />{copy.title}</span>}
                        description={copy.description ?? undefined}
                        value={`${copy.source} · ${when}`} />;
                    })}
                  </GroupContainer>}
            </section>
          </div> : null}

          {page === "usage" ? <div className="activity-manager__scrollArea">
            <div className="activity-manager__compactSection">
              <span className="activity-manager__meta">{t("tasks.usage.samples", { seconds: Math.max(0, (history.length - 1) * (SENSOR_SAMPLE_MS / 1000)) })}</span>
              {sensorsError && !sensors
                ? <p className="activity-manager__empty">{t("tasks.usageUnavailable")}</p>
                : !history.length
                  ? <p className="activity-manager__empty">{t("tasks.usage.collecting")}</p>
                  : <div className="activity-manager__performance">
                      <div className="activity-manager__performance-metrics" role="group" aria-label={t("tasks.usage")}>
                        {usageMetrics.map((metric) => {
                          const values = numericValues(metric.values);
                          const current = values.at(-1);
                          return <button key={metric.id} type="button" aria-pressed={metric.id === selectedMetric.id} onClick={() => setUsageMetric(metric.id)}>
                            <span className="activity-manager__performance-preview" data-metric={metric.id} data-level={metric.level} aria-hidden="true">
                              <ResourcePlot label={metric.label} values={values} domainMax={domainMaxFor(metric.id, values)} tooltip={false} windowSize={HISTORY_LIMIT} />
                            </span>
                            <span><strong>{metric.label}</strong><small>{current === undefined ? "—" : metric.format ? metric.format(current) : `${formatNumber(locale, current)}${metric.unit}`}</small></span>
                          </button>;
                        })}
                      </div>
                      <UsageChart id={selectedMetric.id} label={selectedMetric.label} unit={selectedMetric.unit} level={selectedMetric.level}
                        values={selectedMetric.values} format={selectedMetric.format} locale={locale} t={t}
                        note={selectedMetric.note ?? (selectedMetric.id === "cpu" && sensors ? t("tasks.cores", { count: sensors.cores }) : undefined)} />
                    </div>}
              {selectedMetric.id === "cpu" && coreUsage.length > 0 ? <div className="activity-manager__cores">
                <div className="activity-manager__coresHead">
                  <strong>{t("tasks.usage.perCore")}</strong>
                  <span>{t("tasks.cores", { count: coreUsage.length })}</span>
                </div>
                <div className="activity-manager__coresGrid">
                  {coreUsage.map((usage, index) => {
                    const values = numericValues(history.map((sample) => sample.coreUsage[index] ?? null));
                    return <article key={index} className="activity-manager__coreCard">
                      <div className="activity-manager__coreTop">
                        <span>{t("tasks.usage.core", { index: index + 1 })}</span>
                        <strong>{formatNumber(locale, usage)}%</strong>
                      </div>
                      <div className="activity-manager__chart activity-manager__coreChart" data-metric="cpu">
                        {values.length
                          ? <ResourcePlot values={values} domainMax={100} label={t("tasks.usage.core", { index: index + 1 })} unit="%" locale={locale} windowSize={HISTORY_LIMIT} />
                          : <span className="activity-manager__chartEmpty">—</span>}
                      </div>
                    </article>;
                  })}
                </div>
              </div> : null}
            </div>
            <GroupContainer className="activity-manager__facts">
              <GroupRow title={t("tasks.usage.host")} value={sensors?.host ?? "—"} />
              <GroupRow title={t("tasks.usage.cores")} value={sensors?.cores ?? "—"} />
              <GroupRow title={t("tasks.usage.uptime")} value={sensors?.uptime != null ? formatUptime(sensors.uptime) : "—"} />
              <GroupRow title={t("tasks.overview.activeServices")} value={activeServices} />
            </GroupContainer>
          </div> : null}

          {page === "processes" ? <div className="activity-manager__toolbar">
            {searchBelow ? <div className="activity-manager__toolbarSearch">{searchField}</div> : null}
            {mobile ? <div className="activity-manager__mobileFilters">
              <RumahlSelect
                label={t("tasks.filter")}
                value={processFilter}
                onChange={(value) => setProcessFilter(value as ProcessFilter)}
                options={filterOptions}
              />
              <RumahlSelect
                label={t("tasks.sort")}
                value={`${processSort.key}-${processSort.direction}`}
                onChange={(value) => {
                  const separator = value.lastIndexOf("-");
                  const key = value.slice(0, separator) as ProcessSortKey;
                  const direction = value.slice(separator + 1) as "asc" | "desc";
                  setProcessSort({ key, direction });
                }}
                options={([
                  ["cpu", t("tasks.metric.cpu")],
                  ["memory", t("tasks.metric.memory")],
                  ["threads", t("tasks.column.threads")],
                  ["network", t("tasks.metric.network")],
                ] as const).flatMap(([key, label]) => [
                  { value: `${key}-desc`, label: `${label} ↓` },
                  { value: `${key}-asc`, label: `${label} ↑` },
                ])}
              />
            </div> : <RumahlButtonGroup<ProcessFilter>
              label={t("tasks.filter")}
              size="xs"
              value={processFilter}
              onChange={setProcessFilter}
              options={filterOptions}
            />}
            <div className="activity-manager__rowActions">
              <Button size="xs" variant="secondary" disabled={!selectedPids.size || selectionHasProtected || processBusy !== null}
                title={selectionHasProtected ? t("tasks.processCoreSelected") : undefined}
                onClick={() => void runProcessAction("terminate")}>{t("tasks.action.endTask")}</Button>
              <Button size="xs" variant="danger" disabled={!selectedPids.size || selectionHasProtected || processBusy !== null}
                title={selectionHasProtected ? t("tasks.processCoreSelected") : undefined}
                onClick={() => void runProcessAction("kill")}>{t("tasks.action.forceEnd")}</Button>
              <Button size="xs" variant="secondary" disabled={!selectedPids.size || selectionHasProtected || processBusy !== null}
                onClick={() => void runProcessAction("suspend")}>{t("tasks.action.suspend")}</Button>
              <Button size="xs" variant="secondary" disabled={!selectedPids.size || selectionHasProtected || processBusy !== null}
                onClick={() => void runProcessAction("resume")}>{t("tasks.action.resume")}</Button>
              <span className="activity-manager__meta">{t("tasks.processCount", { count: sortedProcesses.length })}</span>
            </div>
          </div> : null}
          {page === "processes" ? <div className="activity-manager__scrollArea">
            {processesError && !processes.length
              ? <p className="activity-manager__empty">{t("tasks.processesUnavailable")}</p>
              : sortedProcesses.length === 0
                ? <p className="activity-manager__empty">{t(query || processFilter !== "all" ? "tasks.noMatches" : "tasks.noProcesses")}</p>
                : <Table
                    className="activity-manager__processTable"
                    rows={sortedProcesses.map((process) => ({ key: String(process.pid), process }))}
                    columns={processColumns}
                    getRowKey={(row) => String(row.key)}
                    selectedKeys={new Set(selectedProcesses.map((process) => String(process.pid)))}
                    onRowClick={(key, event) => selectProcess(Number(key), event)}
                  />}
          </div> : null}
          {page === "programs" ? <>
            <div className="activity-manager__toolbar">
              {searchBelow ? <div className="activity-manager__toolbarSearch">{searchField}</div> : null}
              <div className="activity-manager__rowActions">
                <span className="activity-manager__meta">{t("tasks.processCount", { count: filteredPrograms.length })}</span>
              </div>
            </div>
            <div className="activity-manager__scrollArea">
              {filteredPrograms.length === 0 && query
                ? <p className="activity-manager__empty">{t("tasks.noMatches")}</p>
                : <Table
                  className="activity-manager__processTable"
                  rows={filteredPrograms.map((app) => ({ key: app.id, app }))}
                  columns={programColumns}
                  getRowKey={(row) => String(row.key)}
                />}
            </div>
          </> : null}

          {page === "services" ? <>
            <div className="activity-manager__toolbar">
              {searchBelow ? <div className="activity-manager__toolbarSearch">{searchField}</div> : null}
              <div className="activity-manager__rowActions">
                <span className="activity-manager__meta">{t("tasks.processCount", { count: filteredServices.length })}</span>
              </div>
            </div>
            <div className="activity-manager__scrollArea">
              {componentsError && !components && !services.length
                ? <p className="activity-manager__empty">{t("tasks.componentsUnavailable")}</p>
                : filteredServices.length === 0 && query
                  ? <p className="activity-manager__empty">{t("tasks.noMatches")}</p>
                  : <Table
                    className="activity-manager__processTable"
                    rows={filteredServices}
                    columns={serviceColumns}
                    getRowKey={(row) => String(row.key)}
                  />}
              {components === null && !componentsError ? <p className="activity-manager__empty">{t("tasks.serviceChecking")}</p> : null}
            </div>
          </> : null}
        </section>
      </AppNavLayout>
    </div>
  </>;
}

function UsageChart({ id, label, unit, level, values, locale, t, note, format }: {
  id: string;
  label: string;
  unit: string;
  level: string;
  values: readonly (number | null)[];
  locale: string;
  t: (key: MessageKey) => string;
  note?: string | undefined;
  format?: ((value: number) => string) | undefined;
}) {
  const numeric = numericValues(values);
  const computed = stats(values);
  const max = domainMaxFor(id, numeric);
  const display = (value: number) => format ? format(value) : `${formatNumber(locale, value)}${unit}`;
  const displayValue = (value: number | null) => value === null ? "—" : display(value);
  return <article className={`activity-manager__usageCard is-${level}`} data-metric={id}>
    <div className="activity-manager__usageHead">
      <div>
        <span>{label}</span>
        <strong>{displayValue(computed.current)}</strong>
        {note ? <small>{note}</small> : null}
      </div>
      <div className="activity-manager__usageStats">
        <span>{t("tasks.usage.min")} <b>{displayValue(computed.min)}</b></span>
        <span>{t("tasks.usage.avg")} <b>{displayValue(computed.avg)}</b></span>
        <span>{t("tasks.usage.max")} <b>{displayValue(computed.max)}</b></span>
      </div>
    </div>
    <div className="activity-manager__usageChart">
      <div className="activity-manager__chartAxis activity-manager__chartAxis--vertical" aria-hidden="true">
        <span>{display(max)}</span>
        <span>{display(0)}</span>
      </div>
      <div className="activity-manager__usagePlot">
        <ResourcePlot values={numeric} domainMax={max} label={label} unit={unit} locale={locale} format={format} windowSize={HISTORY_LIMIT} />
      </div>
    </div>
  </article>;
}
