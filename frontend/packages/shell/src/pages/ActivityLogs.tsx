import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Button, GroupContainer, GroupRow, RumahlSelect } from "@rumahl/ui/components";
import { useAppCatalog } from "../apps/AppCatalog";
import { AppActionError, appActionErrorKey, appOperationActionLabel, fetchAppLogs, formatAppActionError, operationStageLabel } from "../apps/client";
import { EventDiagnosis, type DiagnosticEntry, type DiagnosisContext } from "../components/EventDiagnosis";
import { useI18n } from "../i18n";
import type { ShellRequest } from "../snapshot-client";
import { logLevelLabelKey, parseLogLine, type LogLevel, type ParsedLogLine } from "../shell/log-format";

export type LogChannel = "system" | "containers" | "apps" | "operations";
interface Line {
  id: string;
  at: number | null;
  source: string;
  message: string | null;
  diagnostics?: Record<string, string>;
  level?: LogLevel;
  stream?: "stdout" | "stderr";
}
interface Page {
  lines: Line[];
  next: string | null;
  partial?: boolean;
}
interface DisplayRow {
  line: Line;
  parsed: ParsedLogLine;
  level: LogLevel;
  sourceLabel: string;
}

async function fetchJournal(request: ShellRequest, channel: "system" | "containers", level: string, cursor: string | null, signal: AbortSignal, around?: number): Promise<Page> {
  const params = new URLSearchParams({ channel });
  if (level) params.set("level", level);
  if (cursor) params.set("cursor", cursor);
  if (around !== undefined) params.set("around", String(around));
  const response = await request(`/api/v1/shell/activity/journal?${params}`, { credentials: "same-origin", cache: "no-store", signal });
  if (!response.ok) throw new Error("journal unavailable");
  const data = await response.json() as { journalVersion: number; entries: { cursor: string; at: number; source: string; message: string | null; priority: number | null; diagnostics?: Record<string, string> }[]; nextCursor: string | null };
  if (data.journalVersion !== 1 || !Array.isArray(data.entries) || data.entries.length > 100) throw new Error("invalid journal page");
  return { next: data.nextCursor, lines: data.entries.map(({ cursor: id, at, source, message, priority, diagnostics }) => ({
    id, at, source, message,
    ...(diagnostics ? { diagnostics } : {}),
    ...(typeof priority === "number" ? { level: priority <= 3 ? "error" : priority === 4 ? "warning" : "information" } : {}),
  })) };
}

function beforeTimestamp(timestamp: string): string | null {
  const match = /^(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2})(?:\.(\d{1,9}))?Z$/.exec(timestamp);
  if (!match?.[1]) return null;
  const nanos = Number((match[2] ?? "").padEnd(9, "0"));
  if (nanos > 0) return `${match[1]}.${String(nanos - 1).padStart(9, "0")}Z`;
  const start = Date.parse(`${match[1]}Z`);
  if (!Number.isFinite(start)) return null;
  return `${new Date(start - 1000).toISOString().slice(0, 19)}.999999999Z`;
}

const APP_PAGE_SIZE = 300;

async function fetchContainerPage(
  request: ShellRequest, id: string, installationId: string, cursor: string | null, signal: AbortSignal,
): Promise<Page> {
  const { lines, truncated } = await fetchAppLogs(request, { id, installationId }, {
    tail: APP_PAGE_SIZE, ...(cursor ? { until: cursor } : {}),
  }, signal);
  // A runtime can return its tail per service. Use the same newest window for
  // all services so an older line from a quiet service cannot skip a busy one.
  const window = lines.slice(-APP_PAGE_SIZE);
  return {
    next: lines.length >= APP_PAGE_SIZE || truncated ? beforeTimestamp(window[0]?.timestamp ?? "") : null,
    partial: truncated,
    lines: window.map((line, index) => {
      const at = Date.parse(line.timestamp);
      return {
        id: `${line.timestamp}:${index}`, at: Number.isFinite(at) ? at : null,
        source: line.service, stream: line.stream, message: line.message,
      };
    }).reverse(),
  };
}

export function ActivityLogs({ request, channel, query }: { request: ShellRequest; channel: LogChannel; query: string }) {
  const { t, locale } = useI18n();
  const catalog = useAppCatalog();
  const apps = useMemo(() => catalog.apps.filter((app) => app.runtime === "container"), [catalog.apps]);
  const [appKey, setAppKey] = useState("");
  const app = apps.find((item) => item.installationId === appKey) ?? apps[0];
  const [level, setLevel] = useState("");
  const [stream, setStream] = useState("");
  const [sourceFilter, setSourceFilter] = useState("");
  const [hideNoise, setHideNoise] = useState(true);
  const [cursor, setCursor] = useState<string | null>(null);
  const [refresh, setRefresh] = useState(0);
  const [paused, setPaused] = useState(false);
  const [state, setState] = useState<{ page: Page | null; unavailable: boolean }>({ page: null, unavailable: false });
  const [diagnosing, setDiagnosing] = useState(false);
  const [selected, setSelected] = useState<Line | null>(null);
  const selectedRef = useRef(false);
  const pausedRef = useRef(false);
  const installation = app?.installationId;
  const appId = app?.id;
  const journalLevel = channel === "apps" || channel === "operations" ? "" : level;

  useEffect(() => {
    if (channel === "operations" || (channel === "apps" && (!appId || !installation))) return;
    const controller = new AbortController();
    let timer: number | undefined;
    const poll = () => {
      if (pausedRef.current) timer = window.setTimeout(poll, 5000);
      else void load();
    };
    const load = async () => {
      try {
        if (document.visibilityState === "hidden" || (selectedRef.current && !cursor)) return;
        const signal = AbortSignal.any([controller.signal, AbortSignal.timeout(10_000)]);
        const page = channel === "apps"
          ? await fetchContainerPage(request, appId!, installation!, cursor, signal)
          : await fetchJournal(request, channel, journalLevel, cursor, signal);
        if (!controller.signal.aborted) setState({ page, unavailable: false });
      } catch {
        if (!controller.signal.aborted) setState((previous) => ({ ...previous, unavailable: true }));
      } finally {
        if (!cursor && !controller.signal.aborted) timer = window.setTimeout(poll, 5000);
      }
    };
    void load();
    return () => { controller.abort(); window.clearTimeout(timer); };
  }, [request, channel, journalLevel, cursor, refresh, appId, installation]);

  const operations: Line[] = channel === "operations" ? catalog.history.map((operation): Line => ({
    id: operation.operationId,
    at: (operation.finishedAt ?? operation.startedAt) * 1000,
    source: operation.title ?? operation.appId ?? t("activityLogs.operations"),
    level: operation.state === "failed" ? "error" : "information",
    message: [
      `${appOperationActionLabel(t, operation.action)} · ${operationStageLabel(t, operation.stage)}`,
      operation.error?.code,
      operation.error?.detail,
      ...operation.log.map((step) => `${new Date(step.at * 1000).toLocaleTimeString(locale)} · ${operationStageLabel(t, step.stage)}${step.detail ? ` · ${step.detail}` : ""}`),
    ].filter(Boolean).join("\n"),
  })).sort((a, b) => (b.at ?? 0) - (a.at ?? 0)) : [];
  const unavailable = channel === "operations"
    ? catalog.historyStatus === "stale" || catalog.historyStatus === "unavailable"
    : state.unavailable;
  const stale = channel === "operations" ? catalog.historyStatus === "stale" : Boolean(state.page);
  const loaded = channel === "operations" ? catalog.historyStatus === "ready" : Boolean(state.page);
  const lines = channel === "operations" ? operations : state.page?.lines ?? [];

  const sourceLabelFor = useCallback((source: string) => {
    if (channel === "containers" || channel === "apps") {
      const matchedApp = apps.find((candidate) => source.includes(candidate.installationId));
      if (matchedApp) return matchedApp.title;
    }
    if (channel === "system") return source.replace(/\.service$/, "");
    return source;
  }, [apps, channel]);

  const parsedRows = useMemo<DisplayRow[]>(() => lines.map((line) => {
    const parsed = parseLogLine(line.message ?? "", {
      ...(line.stream ? { stream: line.stream } : {}),
    });
    const effectiveLevel: LogLevel = channel === "system" || channel === "operations"
      ? line.level ?? parsed.level
      : parsed.levelExplicit ? parsed.level : line.level ?? parsed.level;
    return { line, parsed, level: effectiveLevel, sourceLabel: sourceLabelFor(line.source) };
  }), [lines, sourceLabelFor, channel]);

  const sourceOptions = useMemo(() => {
    const found = new Map<string, string>();
    for (const row of parsedRows) found.set(row.line.source, row.sourceLabel);
    return [...found.entries()]
      .map(([value, label]) => ({ value, label }))
      .sort((left, right) => left.label.localeCompare(right.label, locale));
  }, [parsedRows, locale]);

  const needle = query.trim().toLocaleLowerCase(locale);
  const baseRows = useMemo(() => parsedRows.filter(({ line, parsed, level: rowLevel, sourceLabel }) => {
    if (sourceFilter && line.source !== sourceFilter) return false;
    if (channel === "apps" && stream && line.stream !== stream) return false;
    if (level && level !== rowLevel) return false;
    if (!needle) return true;
    const haystack = [
      parsed.summary, parsed.text, parsed.context ?? "",
      line.source, sourceLabel, line.stream ?? "", rowLevel,
    ].join(" ").toLocaleLowerCase(locale);
    return haystack.includes(needle);
  }), [parsedRows, sourceFilter, channel, stream, level, needle, locale]);
  const hiddenNoiseCount = useMemo(() => baseRows.filter((row) => row.parsed.noise).length, [baseRows]);
  const rows = useMemo(() => hideNoise ? baseRows.filter((row) => !row.parsed.noise) : baseRows, [baseRows, hideNoise]);

  const when = (at: number | null) => at === null ? "—" : new Date(at).toLocaleString(locale);
  const levelOptions = channel === "apps"
    ? [{ value: "", label: t("activity.allLevels") }, ...(["error", "warning", "information", "debug"] as const).map((value) => ({ value, label: t(logLevelLabelKey(value)) }))]
    : [{ value: "", label: t("activity.allLevels") }, ...(["information", "warning", "error"] as const).map((value) => ({ value, label: t(logLevelLabelKey(value)) }))];
  const streamOptions = [
    { value: "", label: t("activityLogs.allStreams") },
    { value: "stdout", label: t("activityLogs.stdout") },
    { value: "stderr", label: t("activityLogs.stderr") },
  ];
  const operation = channel === "operations" ? catalog.history.find((item) => item.operationId === selected?.id) : undefined;
  const selectedRow = selected ? parsedRows.find((row) => row.line.id === selected.id) : undefined;
  const toEntry = (line: Line): DiagnosticEntry => {
    const parsed = parseLogLine(line.message ?? "", {
      ...(line.stream ? { stream: line.stream } : {}),
    });
    return { id: line.id, at: line.at, source: sourceLabelFor(line.source), message: parsed.text || t("activityLogs.omitted") };
  };
  const nearby = (candidates: readonly Line[], current: Line) => {
    const at = current.at;
    const invocation = current.diagnostics?._SYSTEMD_INVOCATION_ID;
    return candidates.filter((line) => line.id !== current.id &&
      (invocation ? line.diagnostics?._SYSTEMD_INVOCATION_ID === invocation : line.source === current.source) &&
      at !== null && line.at !== null && Math.abs(line.at - at) <= 120_000)
      .sort((a, b) => Math.abs((a.at ?? 0) - (at ?? 0)) - Math.abs((b.at ?? 0) - (at ?? 0))).slice(0, 12);
  };
  const fetchContext = useCallback(async (signal: AbortSignal): Promise<DiagnosisContext> => {
    if (!selected || selected.at === null) return { entries: [] };
    const at = selected.at;
    if (channel === "system" || channel === "containers") {
      const result = await fetchJournal(request, channel, "", null, signal, at);
      return { entries: nearby(result.lines, selected).map(toEntry), partial: result.next !== null };
    }
    if (channel === "apps" && appId && installation) {
      const result = await fetchAppLogs(request, { id: appId, installationId: installation }, {
        tail: 150, since: new Date(Math.max(0, at - 120_000)).toISOString(), until: new Date(at + 120_000).toISOString(),
      }, signal);
      const candidates = result.lines.filter((line) => line.service === selected.source &&
        !(Date.parse(line.timestamp) === at && line.message === selected.message && line.stream === selected.stream));
      return { partial: result.truncated, entries: candidates.slice(-12).map((line, index) => ({
        id: `context:${index}`, at: Date.parse(line.timestamp) || null, source: line.service, message: parseLogLine(line.message, { stream: line.stream }).text,
      })) };
    }
    return { entries: [] };
  }, [selected, channel, appId, installation, request, t]);
  const recorded = selected?.diagnostics;
  const result = recorded?.RESULT ?? recorded?.JOB_RESULT;
  const errorKey = operation?.error ? appActionErrorKey(operation.error.code) : null;
  const journalCause = result === "oom-kill" ? t("eventDiagnosis.oom")
    : result === "timeout" ? t("eventDiagnosis.timeout")
    : result === "watchdog" ? t("eventDiagnosis.watchdog")
    : result === "start-limit-hit" ? t("eventDiagnosis.startLimit")
    : null;
  const journalStatus = [
    result ? t("eventDiagnosis.result", { value: result }) : null,
    recorded?.EXIT_STATUS ? t("eventDiagnosis.exit", { value: recorded.EXIT_STATUS }) : null,
    recorded?.ERRNO ? t("eventDiagnosis.errno", { value: recorded.ERRNO }) : null,
  ].filter(Boolean);
  const reason = operation?.error
    ? [
        errorKey !== "apps.error.generic" ? formatAppActionError(t, new AppActionError(operation.error.code, null, operation.error.retryable)) : operation.error.code,
        operation.error.detail,
      ].filter(Boolean).join(" · ")
    : journalStatus.length ? [journalCause ?? t("eventDiagnosis.unknownReason"), ...journalStatus].join(" · ") : null;
  const trigger = recorded?.TRIGGER_UNIT ?? (operation
    ? t("eventDiagnosis.operationRequested", { action: appOperationActionLabel(t, operation.action) }) : null);
  const operationSteps = operation?.log.map((step, index): DiagnosticEntry => ({
    id: `step:${index}`, at: step.at * 1000, source: operationStageLabel(t, step.stage),
    message: step.detail ?? operationStageLabel(t, step.stage),
  }));
  const dismiss = () => { selectedRef.current = false; setDiagnosing(false); setSelected(null); };
  const reset = () => { dismiss(); setState({ page: null, unavailable: false }); };
  const exportRows = () => {
    const payload = rows.map(({ line, parsed, level: rowLevel, sourceLabel }) => ({
      id: line.id,
      at: line.at,
      time: line.at === null ? null : new Date(line.at).toISOString(),
      source: sourceLabel,
      level: rowLevel,
      stream: line.stream ?? null,
      context: parsed.context,
      message: parsed.text,
    }));
    const url = URL.createObjectURL(new Blob([JSON.stringify(payload, null, 2)], { type: "application/json" }));
    const anchor = document.createElement("a");
    anchor.href = url;
    anchor.download = `rumahl-${channel}-${Date.now()}.json`;
    anchor.click();
    window.setTimeout(() => URL.revokeObjectURL(url), 1000);
  };

  useEffect(() => {
    if (!selected) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented || diagnosing) return;
      if (document.querySelector("dialog[open]")) return;
      const target = event.target as HTMLElement | null;
      if (target?.closest("input, textarea, select, [contenteditable='true']")) return;
      event.preventDefault();
      event.stopPropagation();
      dismiss();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [selected, diagnosing]);

  if (channel === "apps" && !app) return <p className="event-monitor__empty">
    {t(catalog.status === "loading" ? "activityLogs.loading" : "activityLogs.noApps")}
  </p>;
  return <section className="activity-logs" aria-label={t(`activityLogs.${channel}`)}>
    <div className="activity-logs__tools">
      {channel === "apps" && app ? <RumahlSelect label={t("activityLogs.app")} value={app.installationId}
        options={apps.map((item) => ({ value: item.installationId, label: item.title }))}
        onChange={(value) => { reset(); setCursor(null); setSourceFilter(""); setAppKey(value); }} /> : null}
      {sourceOptions.length > 1 ? <RumahlSelect label={t("activityLogs.source")} value={sourceFilter}
        options={[{ value: "", label: t("activityLogs.allSources") }, ...sourceOptions]}
        onChange={(value) => { dismiss(); setSourceFilter(value); }} /> : null}
      {channel === "apps" ? <RumahlSelect label={t("activityLogs.stream")} value={stream}
        options={streamOptions}
        onChange={(value) => { dismiss(); setStream(value); }} /> : null}
      <RumahlSelect label={t("activity.filterLevel")} value={level}
        options={levelOptions}
        onChange={(value) => { dismiss(); if (channel !== "apps" && channel !== "operations") { reset(); setCursor(null); } setLevel(value); }} />
      {channel !== "operations" ? <>
        <Button size="sm" aria-pressed={hideNoise} onClick={() => setHideNoise((value) => !value)}>{t("activityLogs.hideNoise")}</Button>
        <Button size="sm" aria-pressed={paused} onClick={() => { pausedRef.current = !paused; setPaused(!paused); }}>{t(paused ? "activityLogs.resume" : "activityLogs.pause")}</Button>
        <Button size="sm" onClick={() => { dismiss(); setRefresh((value) => value + 1); }}>{t("recovery.refresh")}</Button>
      </> : null}
      <Button size="sm" onClick={exportRows} disabled={!rows.length}>{t("emergency.exportActivity")}</Button>
    </div>
    {unavailable ? <p role="status">{t(stale ? "activityLogs.stale" : "recovery.unavailable")}</p> : null}
    {state.page?.partial ? <p role="status">{t("activityLogs.partial")}</p> : null}
    {hiddenNoiseCount > 0 ? <div className="activity-logs__noise" role="status">
      <span>{t("activityLogs.noiseHidden", { count: hiddenNoiseCount })}</span>
      <Button size="sm" variant="secondary" onClick={() => setHideNoise(false)}>{t("activityLogs.showNoise")}</Button>
    </div> : null}
    {selected ? <GroupContainer className="activity-logs__details">
      <GroupRow title={[selectedRow?.sourceLabel ?? selected.source, selectedRow?.parsed.context].filter(Boolean).join(" · ")} description={when(selected.at)}>
        <Button size="sm" variant="primary" onClick={() => setDiagnosing(true)}>{t("eventDiagnosis.open")}</Button>
        <Button size="sm" onClick={dismiss}>{t("emergency.close")}</Button>
      </GroupRow>
      <div className="activity-logs__detailMeta">
        <span className={`event-monitor__level is-${selectedRow?.level ?? "information"}`}>{t(logLevelLabelKey(selectedRow?.level ?? "information"))}</span>
        {selected.stream ? <span className="activity-logs__tag">{t(`activityLogs.${selected.stream}`)}</span> : null}
        {selectedRow?.parsed.context ? <span className="activity-logs__tag">{selectedRow.parsed.context}</span> : null}
      </div>
      <pre>{selectedRow?.parsed.text || selected.message || t("activityLogs.omitted")}</pre>
    </GroupContainer> : null}
    {selected && diagnosing ? <EventDiagnosis key={selected.id} event={toEntry(selected)}
      onClose={() => setDiagnosing(false)} reason={reason} trigger={trigger}
      facts={[
        ...Object.entries(recorded ?? {}).map(([label, value]) => ({ label, value })),
        ...(operation?.error ? [{ label: t("eventDiagnosis.errorCode"), value: operation.error.code }] : []),
        ...(operation ? [{ label: t("eventDiagnosis.reference"), value: operation.operationId }] : []),
      ]}
      context={{ entries: operationSteps ?? nearby(lines, selected).map(toEntry), partial: state.page?.partial ?? false }}
      {...(channel !== "operations" && selected.at !== null ? { loadContext: fetchContext } : {})} /> : null}
    <GroupContainer>
      <div className="activity-logs__table">
        <table className="event-monitor__table">
          <thead><tr><th>{t("recovery.col.time")}</th><th>{t("recovery.col.level")}</th><th>{t("recovery.col.source")}</th><th>{t("recovery.col.event")}</th></tr></thead>
          <tbody>{rows.map(({ line, parsed, level: rowLevel, sourceLabel }) => <tr key={line.id} data-level={rowLevel} className={selected?.id === line.id ? "is-selected" : ""}>
            <td data-label={t("recovery.col.time")}>{when(line.at)}</td>
            <td data-label={t("recovery.col.level")}><span className={`event-monitor__level is-${rowLevel}`}>{t(logLevelLabelKey(rowLevel))}</span></td>
            <td data-label={t("recovery.col.source")}>{sourceLabel}{parsed.context ? <small>{parsed.context}</small> : null}
              {line.stream ? <small>{t(`activityLogs.${line.stream}`)}</small> : null}</td>
            <td data-label={t("recovery.col.event")} className="event-monitor__action"><button className="activity-logs__message" type="button" aria-expanded={selected?.id === line.id}
              onClick={() => { selectedRef.current = true; setSelected(line); }}>
              {parsed.summary || t("activityLogs.omitted")}
            </button>{parsed.lines.length > 1 ? <small className="activity-logs__more">{t("activityLogs.moreLines", { count: parsed.lines.length - 1 })}</small> : null}</td>
          </tr>)}</tbody>
        </table>
      </div>
      {!rows.length && !unavailable ? <p className="event-monitor__empty">
        {t(loaded ? (hiddenNoiseCount > 0 ? "activityLogs.onlyNoise" : "recovery.noEvents") : "activityLogs.loading")}
      </p> : null}
    </GroupContainer>
    <div className="activity-logs__tools">
      <span className="activity-logs__count">{t("activityLogs.filteredCount", { visible: rows.length, total: parsedRows.length })}</span>
      {cursor ? <Button size="sm" onClick={() => { reset(); setCursor(null); }}>{t("activityLogs.latest")}</Button> : null}
      {state.page?.next ? <Button size="sm" onClick={() => { reset(); setCursor(state.page!.next); }}>{t("activityLogs.older")}</Button> : null}
    </div>
  </section>;
}
