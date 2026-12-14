import { useCallback, useEffect, useMemo, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import {
  AppNavLayout,
  AppSidebar,
  Button,
  GroupContainer,
  GroupRow,
  IconButton,
  PageHeader,
  PageSection,
  SidenavItem,
  SidenavSection,
  Table,
  type MobileIslandNavItem,
  type TableColumn
} from "@rumahl/ui/components";
import { useI18n } from "../../i18n";
import { useShell } from "../../shell/ShellContext";
import { useShellApps, useShellServices, type ShellApp } from "../useShellApps";
import { useAppCatalog } from "../AppCatalog";
import { AppIcon } from "../AppTile";
import { appForWindow, windowBelongsToLink } from "../../shell/dock-model";
import { fetchAudit, fetchComponents, fetchSensors, restartComponent, type AuditEvent, type RecoveryComponent, type Sensors } from "../recovery-client";
import { fetchStreamSessions, type StreamSession } from "../../stream-client";
import { describeAuditEvent } from "../../shell/audit-copy";
import { useAppTopbarHost } from "../../components/ProtectedWindow";
import { GridIcon, PulseIcon, RefreshIcon, SettingsIcon, SlidersIcon, WindowStackIcon } from "../../icons";
import type { ShellWindow } from "../../shell-state";
import type { MessageKey } from "../../i18n/locales/en";
import "./activity-manager.css";

const COMPONENT_LABEL: Readonly<Record<string, MessageKey>> = {
  shell: "tasks.serviceShell",
  platform: "tasks.servicePlatform",
  renderer: "tasks.serviceRenderer",
  audit: "tasks.serviceAudit",
  apps: "tasks.serviceApps"
};

type Page = "overview" | "usage" | "programs" | "services";

interface Sample {
  at: number;
  cpu: number | null;
  memory: number | null;
  temperature: number | null;
}

const HISTORY_LIMIT = 45;
const POLL_MS = 3000;

function formatUptime(seconds: number): string {
  const days = Math.floor(seconds / 86_400);
  const hours = Math.floor((seconds % 86_400) / 3_600);
  const minutes = Math.floor((seconds % 3_600) / 60);
  return days > 0 ? `${days}d ${hours}h` : hours > 0 ? `${hours}h ${minutes}m` : `${minutes}m`;
}

function formatNumber(locale: string, value: number): string {
  return new Intl.NumberFormat(locale, { maximumFractionDigits: 1 }).format(value);
}

function numericValues(values: readonly (number | null)[]): number[] {
  const result: number[] = [];
  for (const entry of values) {
    if (typeof entry === "number" && Number.isFinite(entry)) result.push(entry);
  }
  return result;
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

function metricOf(sensors: Sensors | null, id: string): { value: number; unit: string; level: string; label: string } | null {
  const metric = sensors?.metrics.find((entry) => entry.id === id);
  return metric ? { value: metric.value, unit: metric.unit, level: metric.level, label: metric.label } : null;
}

function domainMaxFor(id: string, values: readonly number[]): number {
  const peak = values.length ? Math.max(...values) : 0;
  if (id === "memory") return 100;
  if (id === "cpu") return Math.max(100, Math.ceil(peak / 50) * 50);
  return Math.max(50, Math.ceil(peak / 10) * 10);
}

function Chart({ values, domainMax, label }: { values: readonly number[]; domainMax: number; label: string }) {
  const data = values.length === 1 ? [values[0]!, values[0]!] : values;
  const width = 320;
  const height = 120;
  const pad = 8;
  const step = data.length > 1 ? (width - pad * 2) / (data.length - 1) : 0;
  const points = data.map((value, index) => {
    const safe = Math.max(0, Math.min(domainMax, value));
    const x = data.length === 1 ? width / 2 : pad + index * step;
    const y = height - pad - (safe / domainMax) * (height - pad * 2);
    return `${x.toFixed(1)} ${y.toFixed(1)}`;
  });
  const line = points.length ? `M${points.join(" L")}` : "";
  const firstX = points.length ? points[0]!.split(" ")[0] : String(pad);
  const lastX = points.length ? points[points.length - 1]!.split(" ")[0] : String(width - pad);
  const area = points.length ? `${line} L ${lastX} ${height - pad} L ${firstX} ${height - pad} Z` : "";
  return <svg className="activity-manager__chartSvg" viewBox={`0 0 ${width} ${height}`} preserveAspectRatio="none" role="img" aria-label={label}>
    {[0, 0.25, 0.5, 0.75, 1].map((fraction) => {
      const y = pad + fraction * (height - pad * 2);
      return <line key={fraction} x1={pad} x2={width - pad} y1={y} y2={y} className="activity-manager__chartGrid" />;
    })}
    {area ? <path d={area} className="activity-manager__chartArea" /> : null}
    {line ? <path d={line} className="activity-manager__chartLine" vectorEffect="non-scaling-stroke" /> : null}
  </svg>;
}

function MetricCard({ id, label, value, unit, level, values, locale, compact = false }: {
  id: string;
  label: string;
  value: number | null;
  unit: string;
  level: string;
  values: readonly (number | null)[];
  locale: string;
  compact?: boolean;
}) {
  const numeric = numericValues(values);
  const max = domainMaxFor(id, numeric);
  return <article className={`activity-manager__metric is-${level}${compact ? " is-compact" : ""}`}>
    <div className="activity-manager__metricTop">
      <span>{label}</span>
      <strong>{value === null ? "—" : `${formatNumber(locale, value)}${unit}`}</strong>
    </div>
    <div className="activity-manager__chart">
      {numeric.length
        ? <Chart values={numeric} domainMax={max} label={label} />
        : <span className="activity-manager__chartEmpty">—</span>}
    </div>
    <div className="activity-manager__chartAxis" aria-hidden="true"><span>{formatNumber(locale, max)}{unit === "%" ? "%" : unit}</span><span>0</span></div>
  </article>;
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
  const { live, state, dispatch, open, closeWindow } = useShell();
  const topbarHost = useAppTopbarHost();
  const catalog = useAppCatalog();
  const managed = useShellApps({ includeDisabled: true });
  const services = useShellServices({ includeDisabled: true });
  const [page, setPage] = useState<Page>("overview");
  const [sensors, setSensors] = useState<Sensors | null>(null);
  const [sensorsError, setSensorsError] = useState(false);
  const [components, setComponents] = useState<readonly RecoveryComponent[] | null>(null);
  const [componentsError, setComponentsError] = useState(false);
  const [sessions, setSessions] = useState<readonly StreamSession[]>([]);
  const [problems, setProblems] = useState<readonly AuditEvent[]>([]);
  const [history, setHistory] = useState<readonly Sample[]>([]);
  const [updatedAt, setUpdatedAt] = useState<number | null>(null);
  const [revision, setRevision] = useState(0);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    const request = live?.request;
    if (!request) { setSensors(null); setComponents(null); return; }
    let stopped = false;
    const load = async () => {
      const [sensorResult, componentResult, sessionResult, auditResult] = await Promise.allSettled([
        fetchSensors(request),
        fetchComponents(request),
        fetchStreamSessions(request),
        fetchAudit(request, { outcome: "failure", limit: 6 })
      ]);
      if (stopped) return;
      if (sensorResult.status === "fulfilled") {
        const value = sensorResult.value;
        setSensors(value);
        setSensorsError(false);
        setHistory((previous) => [...previous, {
          at: Date.now(),
          cpu: value.metrics.find((entry) => entry.id === "cpu")?.value ?? null,
          memory: value.metrics.find((entry) => entry.id === "memory")?.value ?? null,
          temperature: value.metrics.find((entry) => entry.id === "temperature")?.value ?? null
        }].slice(-HISTORY_LIMIT));
      } else {
        setSensorsError(true);
      }
      if (componentResult.status === "fulfilled") { setComponents(componentResult.value.components); setComponentsError(false); }
      else setComponentsError(true);
      if (sessionResult.status === "fulfilled") setSessions(sessionResult.value);
      if (auditResult.status === "fulfilled") setProblems(auditResult.value.events);
      setUpdatedAt(Date.now());
    };
    void load();
    const timer = window.setInterval(() => {
      if (document.visibilityState === "visible") void load();
    }, POLL_MS);
    return () => { stopped = true; window.clearInterval(timer); };
  }, [live?.request, revision]);

  const windows = useMemo(() => [...state.windows].sort((left, right) => {
    if (left.id === state.focusedWindowId) return -1;
    if (right.id === state.focusedWindowId) return 1;
    return left.id.localeCompare(right.id);
  }), [state.windows, state.focusedWindowId]);
  const programs = useMemo(() => managed.filter((app) => !app.subapp), [managed]);
  const windowsForApp = useCallback((app: ShellApp) => state.windows.filter((window) => matchesApp(window, app)), [state.windows]);
  const sessionForApp = useCallback((app: ShellApp) => sessions.find((session) => session.title === app.title), [sessions]);
  const runningPrograms = useMemo(() => programs.filter((app) => windowsForApp(app).length > 0 || Boolean(sessionForApp(app))).length, [programs, windowsForApp, sessionForApp]);
  const activeServices = (components?.filter((component) => component.state === "running" || component.state === "unknown").length ?? 0) + services.length;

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

  const pages: { id: Page; label: string; icon: ReactNode }[] = [
    { id: "overview", label: t("tasks.page.overview"), icon: <GridIcon /> },
    { id: "usage", label: t("tasks.page.usage"), icon: <SlidersIcon /> },
    { id: "programs", label: t("tasks.page.programs"), icon: <WindowStackIcon /> },
    { id: "services", label: t("tasks.page.services"), icon: <SettingsIcon /> }
  ];
  const mobileNav: MobileIslandNavItem[] = pages.map((entry) => ({ id: entry.id, label: entry.label, icon: entry.icon }));
  const pageDescription = page === "overview" ? t("tasks.subtitle")
    : page === "usage" ? t("tasks.usage.help")
    : page === "programs" ? t("tasks.programsHelp")
    : t("tasks.backgroundServicesHelp");

  const topbar = <div className={`activity-manager-topbar${topbarHost ? "" : " activity-manager-topbar--inline"}`}>
    <div className="activity-manager-topbar__brand">
      <span className="activity-manager-topbar__mark" aria-hidden="true"><PulseIcon /></span>
      <strong>{t("tasks.title")}</strong>
    </div>
    <span className="activity-manager-topbar__spacer" />
    <span className="activity-manager-topbar__meta">{t("tasks.updated", { time: updateTime })}</span>
    <IconButton size="sm" variant="ghost" label={t("tasks.refresh")} title={t("tasks.refresh")} onClick={() => setRevision((value) => value + 1)}>
      <RefreshIcon />
    </IconButton>
  </div>;

  const windowColumns: TableColumn[] = [
    { key: "window", header: t("tasks.window"), render: (row) => {
      const window = row.window as ShellWindow;
      const app = appForWindow(window, managed);
      return <span className="activity-manager__identity">
        <span className="activity-manager__icon" aria-hidden="true">{app ? <AppIcon app={app} /> : <WindowStackIcon />}</span>
        <strong>{window.title}</strong>
      </span>;
    } },
    { key: "app", header: t("tasks.app"), render: (row) => appForWindow(row.window as ShellWindow, managed)?.title ?? "rumahl OS" },
    { key: "state", header: t("tasks.state"), render: (row) => {
      const window = row.window as ShellWindow;
      const active = !window.minimized && state.focusedWindowId === window.id;
      const label = window.minimized ? t("tasks.status.minimized") : active ? t("tasks.status.focused") : t("tasks.status.open");
      return <span className={`activity-manager__state${active ? " is-active" : ""}`}><i aria-hidden="true" />{label}</span>;
    } },
    { key: "actions", header: t("tasks.actions"), align: "end", render: (row) => {
      const window = row.window as ShellWindow;
      return <div className="activity-manager__rowActions">
        <Button size="xs" variant="ghost" onClick={() => {
          dispatch({ type: "focus-window", id: window.id });
          open(window.location ?? "/");
        }}>{t("tasks.action.show")}</Button>
        <Button size="xs" variant="ghost" onClick={() => {
          closeWindow(window.id);
          if (state.focusedWindowId === window.id) open("/");
        }}>{t("tasks.action.close")}</Button>
      </div>;
    } }
  ];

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
    { key: "status", header: t("tasks.column.status"), render: (row) => {
      const app = row.app as ShellApp;
      const running = windowsForApp(app).length > 0 || Boolean(sessionForApp(app));
      return <span className={`activity-manager__state${running ? " is-active" : ""}`}><i aria-hidden="true" />{running ? t("tasks.status.running") : t("tasks.status.idle")}</span>;
    } },
    { key: "actions", header: t("tasks.actions"), align: "end", render: (row) => {
      const app = row.app as ShellApp;
      const appWindows = windowsForApp(app);
      const session = sessionForApp(app);
      const running = appWindows.length > 0 || Boolean(session);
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
      if (row.kind === "app") return <span className="activity-manager__state is-active"><i aria-hidden="true" />{t("tasks.serviceActive")}</span>;
      const component = row.component as RecoveryComponent;
      return <span className={`activity-manager__state${component.state === "running" ? " is-active" : ""}`}><i aria-hidden="true" />{serviceStateText(t, component.state)}</span>;
    } },
    { key: "actions", header: t("tasks.actions"), align: "end", render: (row) => {
      if (row.kind !== "component") return null;
      const component = row.component as RecoveryComponent;
      return component.id === "shell" && component.restartable
        ? <div className="activity-manager__rowActions"><Button size="xs" variant="secondary" onClick={() => window.location.reload()}>{t("tasks.action.restart")}</Button></div>
        : null;
    } }
  ];

  const serviceRows = [
    ...services.map((service) => ({ key: service.id, kind: "app", service })),
    ...(components ?? []).map((component) => ({ key: component.id, kind: "component", component }))
  ];

  return <>
    {topbarHost ? createPortal(topbar, topbarHost) : null}
    <div className="activity-manager-app">
      {!topbarHost ? topbar : null}
      <AppNavLayout
        className="activity-manager-layout"
        contentClassName="activity-manager-content"
        sidebar={<AppSidebar className="activity-manager-sidebar">
          <SidenavSection>
            {pages.map((entry) => <SidenavItem key={entry.id} as="button" type="button"
              current={page === entry.id} onClick={() => setPage(entry.id)}
              icon={entry.icon}>{entry.label}</SidenavItem>)}
          </SidenavSection>
          <SidenavSection>
            <SidenavItem as="button" type="button" icon={<PulseIcon />} onClick={() => open("/activity")}>{t("tasks.overview.allActivity")}</SidenavItem>
            <SidenavItem as="button" type="button" icon={<SettingsIcon />} onClick={() => open("/settings/system")}>{t("tasks.openSystem")}</SidenavItem>
          </SidenavSection>
        </AppSidebar>}
        mobileNav={{ label: t("tasks.pagesLabel"), items: mobileNav, value: page, onChange: (id) => setPage(id as Page) }}
      >
        <section className="activity-manager__page" aria-label={t(`tasks.page.${page}`)}>
          <PageHeader eyebrow={t("tasks.title")} title={t(`tasks.page.${page}`)} description={pageDescription} />

          {error ? <p className="activity-manager__error" role="alert">{error}</p> : null}

          {page === "overview" ? <>
            <GroupContainer className="activity-manager__summary">
              <GroupRow title={t("tasks.overview.runningPrograms")} description={t("tasks.summary", { windows: windows.length, apps: programs.length })} value={runningPrograms} />
              <GroupRow title={t("tasks.overview.openWindows")} description={windows.length ? windows.slice(0, 2).map((window) => window.title).join(" · ") : t("tasks.noWindows")} value={windows.length} />
              <GroupRow title={t("tasks.overview.activeServices")} description={componentsError ? t("tasks.componentsUnavailable") : sensors?.host ?? "—"} value={activeServices} />
            </GroupContainer>

            <PageSection title={t("tasks.usage")}>
              <div className="activity-manager__sectionIntro">
                <p>{t("tasks.usageHelp")}</p>
                <Button size="xs" variant="ghost" onClick={() => setPage("usage")}>{t("tasks.page.usage")} →</Button>
              </div>
              {sensorsError && !sensors
                ? <p className="activity-manager__empty">{t("tasks.usageUnavailable")}</p>
                : <div className="activity-manager__metrics">
                    <MetricCard id="cpu" label={metricLabel(t, "cpu", "CPU")} value={cpuValue?.value ?? null} unit={cpuValue?.unit ?? "%"} level={cpuValue?.level ?? "information"} values={cpuHistory} locale={locale} compact />
                    <MetricCard id="memory" label={metricLabel(t, "memory", "Memory")} value={memoryValue?.value ?? null} unit={memoryValue?.unit ?? "%"} level={memoryValue?.level ?? "information"} values={memoryHistory} locale={locale} compact />
                    {temperatureValue ? <MetricCard id="temperature" label={metricLabel(t, "temperature", "Temperature")} value={temperatureValue.value} unit={temperatureValue.unit} level={temperatureValue.level} values={temperatureHistory} locale={locale} compact /> : null}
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
            </PageSection>

            <PageSection title={t("tasks.overview.latest")}>
              <div className="activity-manager__sectionIntro">
                <p>{t("tasks.overview.latestHelp")}</p>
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
            </PageSection>
          </> : null}

          {page === "usage" ? <>
            <PageSection title={t("tasks.usage.title")}>
              <div className="activity-manager__sectionIntro">
                <p>{t("tasks.usage.help")}</p>
                <span className="activity-manager__meta">{t("tasks.usage.samples", { seconds: Math.max(0, (history.length - 1) * (POLL_MS / 1000)) })}</span>
              </div>
              {sensorsError && !sensors
                ? <p className="activity-manager__empty">{t("tasks.usageUnavailable")}</p>
                : !history.length
                  ? <p className="activity-manager__empty">{t("tasks.usage.collecting")}</p>
                  : <div className="activity-manager__charts">
                      <UsageChart id="cpu" label={metricLabel(t, "cpu", "CPU")} unit={cpuValue?.unit ?? "%"} level={cpuValue?.level ?? "information"} values={cpuHistory} locale={locale} t={t} note={sensors ? t("tasks.usage.cpuNote", { value: cpuValue ? `${formatNumber(locale, cpuValue.value)}${cpuValue.unit}` : "—", count: sensors.cores }) : undefined} />
                      <UsageChart id="memory" label={metricLabel(t, "memory", "Memory")} unit={memoryValue?.unit ?? "%"} level={memoryValue?.level ?? "information"} values={memoryHistory} locale={locale} t={t} />
                      {temperatureValue ? <UsageChart id="temperature" label={metricLabel(t, "temperature", "Temperature")} unit={temperatureValue.unit} level={temperatureValue.level} values={temperatureHistory} locale={locale} t={t} /> : null}
                    </div>}
            </PageSection>
            <GroupContainer className="activity-manager__facts">
              <GroupRow title={t("tasks.usage.host")} value={sensors?.host ?? "—"} />
              <GroupRow title={t("tasks.usage.cores")} value={sensors?.cores ?? "—"} />
              <GroupRow title={t("tasks.usage.uptime")} value={sensors?.uptime != null ? formatUptime(sensors.uptime) : "—"} />
              <GroupRow title={t("tasks.overview.activeServices")} value={activeServices} />
            </GroupContainer>
          </> : null}

          {page === "programs" ? <>
            <PageSection title={t("tasks.openWindows")}>
              {windows.length === 0
                ? <p className="activity-manager__empty">{t("tasks.noWindows")}</p>
                : <Table
                    rows={windows.map((window) => ({ key: window.id, window }))}
                    columns={windowColumns}
                    getRowKey={(row) => String(row.key)}
                  />}
            </PageSection>
            <PageSection title={t("tasks.programsList")}>
              <Table
                rows={programs.map((app) => ({ key: app.id, app }))}
                columns={programColumns}
                getRowKey={(row) => String(row.key)}
              />
            </PageSection>
          </> : null}

          {page === "services" ? <>
            <PageSection title={t("tasks.backgroundServices")}>
              {componentsError && !components && !services.length
                ? <p className="activity-manager__empty">{t("tasks.componentsUnavailable")}</p>
                : <Table
                    rows={serviceRows}
                    columns={serviceColumns}
                    getRowKey={(row) => String(row.key)}
                  />}
              {components === null && !componentsError ? <p className="activity-manager__empty">{t("tasks.serviceChecking")}</p> : null}
            </PageSection>
          </> : null}
        </section>
      </AppNavLayout>
    </div>
  </>;
}

function UsageChart({ id, label, unit, level, values, locale, t, note }: {
  id: string;
  label: string;
  unit: string;
  level: string;
  values: readonly (number | null)[];
  locale: string;
  t: (key: MessageKey) => string;
  note?: string | undefined;
}) {
  const numeric = numericValues(values);
  const computed = stats(values);
  const max = domainMaxFor(id, numeric);
  const format = (value: number | null) => value === null ? "—" : `${formatNumber(locale, value)}${unit}`;
  return <article className={`activity-manager__usageCard is-${level}`}>
    <div className="activity-manager__usageHead">
      <div>
        <span>{label}</span>
        <strong>{format(computed.current)}</strong>
        {note ? <small>{note}</small> : null}
      </div>
      <div className="activity-manager__usageStats">
        <span>{t("tasks.usage.min")} <b>{format(computed.min)}</b></span>
        <span>{t("tasks.usage.avg")} <b>{format(computed.avg)}</b></span>
        <span>{t("tasks.usage.max")} <b>{format(computed.max)}</b></span>
      </div>
    </div>
    <div className="activity-manager__usagePlot">
      <Chart values={numeric} domainMax={max} label={label} />
    </div>
    <div className="activity-manager__chartAxis" aria-hidden="true"><span>{formatNumber(locale, max)}{unit === "%" ? "%" : unit}</span><span>0</span></div>
  </article>;
}
