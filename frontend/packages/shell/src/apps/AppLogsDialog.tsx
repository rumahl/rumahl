import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import type { MessageKey } from "@rumahl/ui/i18n/locales/en";
import {
  Button,
  GroupContainer,
  RumahlButtonGroup,
  RumahlSearchField,
  RumahlSelect,
  RumahlSwitch,
} from "@rumahl/ui/components";
import { LoadingStatus } from "../components/LoadingStatus";
import { useI18n } from "../i18n";
import { useOsModePolicy } from "../preferences/OsMode";
import { useShell } from "../shell/ShellContext";
import { describeAuditEvent, type DescribedAuditEvent } from "../shell/audit-copy";
import { logLevelLabelKey, parseLogLine, type LogLevel } from "../shell/log-format";
import { useShellApps, type ShellApp } from "./useShellApps";
import { fetchAudit, type AuditEvent } from "./recovery-client";
import { fetchAppLogs, type AppLogLine, type InstalledApp } from "./client";

const PAGE_SIZE = 25;
const LIVE_TAIL = 500;
const HISTORY_TAIL = 500;
const MAX_LIVE_LINES = 1200;

type LevelFilter = "" | "information" | "warning" | "error";
type LogTab = "live" | "history" | "activity";
type StreamFilter = "" | "stdout" | "stderr";

const LEVELS: readonly { value: LevelFilter; key: MessageKey }[] = [
  { value: "", key: "settings.appLogsAll" },
  { value: "information", key: "recovery.level.information" },
  { value: "warning", key: "recovery.level.warning" },
  { value: "error", key: "recovery.level.error" },
];

const STREAMS: readonly { value: StreamFilter; key: MessageKey }[] = [
  { value: "", key: "settings.appLogsAll" },
  { value: "stdout", key: "settings.appLogsStreamOutput" },
  { value: "stderr", key: "settings.appLogsStreamErrors" },
];

interface LogRow {
  event: AuditEvent;
  copy: DescribedAuditEvent;
  when: string;
  iso: string;
  date: string;
  time: string;
}

function logLineKey(line: AppLogLine): string {
  return `${line.timestamp}\u0000${line.stream}\u0000${line.service}\u0000${line.message}`;
}

function downloadLogs(filename: string, content: string, type: string): void {
  const blob = new Blob([content], { type });
  const url = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = url;
  link.download = filename;
  link.click();
  URL.revokeObjectURL(url);
}

export function AppLogsPanel({ app, details, onClose, inline = false }: {
  app: ShellApp;
  details: InstalledApp;
  onClose?: () => void;
  inline?: boolean;
}) {
  const { t, locale } = useI18n();
  const { live } = useShell();
  const policy = useOsModePolicy();
  const managedApps = useShellApps({ includeDisabled: true, includeBackground: true });
  const isContainer = details.runtime === "container" || app.runtime === "container";
  const target = useMemo(() => ({ id: details.id, installationId: details.installationId }), [details.id, details.installationId]);
  const [tab, setTab] = useState<LogTab>(isContainer ? "live" : "activity");

  // Activity log state.
  const [events, setEvents] = useState<readonly AuditEvent[] | null>(null);
  const [failed, setFailed] = useState(false);
  const [loading, setLoading] = useState(false);
  const [query, setQuery] = useState("");
  const [level, setLevel] = useState<LevelFilter>("");
  const [liveMode, setLiveMode] = useState(true);
  const [page, setPage] = useState(0);
  const [expanded, setExpanded] = useState<number | null>(null);

  // Container output state.
  const [containerQuery, setContainerQuery] = useState("");
  const [streamFilter, setStreamFilter] = useState<StreamFilter>("");
  const [serviceFilter, setServiceFilter] = useState("");
  const [lineLevel, setLineLevel] = useState<"" | LogLevel>("");
  const [hideNoise, setHideNoise] = useState(true);
  const [expandedLine, setExpandedLine] = useState<string | null>(null);
  const [liveLines, setLiveLines] = useState<readonly AppLogLine[] | null>(null);
  const [liveFailed, setLiveFailed] = useState(false);
  const [liveLoading, setLiveLoading] = useState(false);
  const [livePaused, setLivePaused] = useState(false);
  const livePausedRef = useRef(false);
  const [historyLines, setHistoryLines] = useState<readonly AppLogLine[] | null>(null);
  const [historyTruncated, setHistoryTruncated] = useState(false);
  const [historyFailed, setHistoryFailed] = useState(false);
  const [historyLoading, setHistoryLoading] = useState(false);
  const [historyOlderBusy, setHistoryOlderBusy] = useState(false);
  const [historyOlderDone, setHistoryOlderDone] = useState(false);
  const [historyRevision, setHistoryRevision] = useState(0);
  const bodyRef = useRef<HTMLDivElement>(null);
  const followOutput = useRef(true);

  useEffect(() => { livePausedRef.current = livePaused; }, [livePaused]);
  useEffect(() => {
    if (!isContainer) setTab("activity");
  }, [isContainer]);

  const load = useCallback(async (initial = false) => {
    if (!live) return;
    if (initial) { setLoading(true); setFailed(false); }
    try {
      const [byActor, byTarget] = await Promise.all([
        fetchAudit(live.request, { actor: `app:${details.id}`, limit: 200, offset: 0 }),
        fetchAudit(live.request, { target: details.id, limit: 200, offset: 0 })
      ]);
      const merged = new Map<number, AuditEvent>();
      for (const event of [...byActor.events, ...byTarget.events]) merged.set(event.sequence, event);
      setEvents([...merged.values()].sort((left, right) => right.sequence - left.sequence));
      setFailed(false);
    } catch {
      setFailed(true);
    } finally {
      if (initial) setLoading(false);
    }
  }, [details.id, live]);

  useEffect(() => {
    if (tab !== "activity") return;
    void load(true);
  }, [load, tab]);

  useEffect(() => {
    if (tab !== "activity" || !live || !liveMode) return;
    const timer = window.setInterval(() => {
      if (document.visibilityState === "visible") void load(false);
    }, 5000);
    return () => window.clearInterval(timer);
  }, [tab, live, liveMode, load]);

  useEffect(() => {
    if (!isContainer || tab !== "live" || !live) return;
    const request = live.request;
    const controller = new AbortController();
    let active = true;
    let timer: number | undefined;
    const seen = new Map<string, number>();
    let cursor: string | undefined;
    setLiveLoading(true);
    setLiveFailed(false);
    setLiveLines(null);
    followOutput.current = true;

    const poll = async () => {
      if (!active) return;
      if (!livePausedRef.current && document.visibilityState === "visible") {
        try {
          const result = await fetchAppLogs(
            request,
            target,
            { tail: LIVE_TAIL, ...(cursor ? { since: cursor } : {}) },
            controller.signal
          );
          if (!active) return;
          const additions: AppLogLine[] = [];
          const pageCounts = new Map<string, number>();
          for (const line of result.lines) {
            const key = logLineKey(line);
            const count = (pageCounts.get(key) ?? 0) + 1;
            pageCounts.set(key, count);
            if (count > (seen.get(key) ?? 0)) additions.push(line);
          }
          for (const [key, count] of pageCounts) {
            seen.set(key, Math.max(seen.get(key) ?? 0, count));
          }
          for (let index = result.lines.length - 1; index >= 0; index -= 1) {
            const timestamp = result.lines[index]?.timestamp;
            if (timestamp && (!cursor || timestamp > cursor)) {
              cursor = timestamp;
              break;
            }
          }
          setLiveLines((current) => {
            if (additions.length === 0) return current ?? [];
            const next = [...(current ?? []), ...additions];
            return next.length > MAX_LIVE_LINES ? next.slice(next.length - MAX_LIVE_LINES) : next;
          });
          setLiveLoading(false);
          setLiveFailed(false);
        } catch {
          if (!controller.signal.aborted) {
            setLiveLoading(false);
            setLiveFailed(true);
          }
        }
      }
      if (active) timer = window.setTimeout(() => { void poll(); }, 1000);
    };
    void poll();
    return () => {
      active = false;
      controller.abort();
      if (timer !== undefined) window.clearTimeout(timer);
    };
  }, [isContainer, tab, live, target]);

  useEffect(() => {
    if (!isContainer || tab !== "history" || !live) return;
    const request = live.request;
    const controller = new AbortController();
    let active = true;
    setHistoryLoading(true);
    setHistoryFailed(false);
    setHistoryOlderBusy(false);
    setHistoryOlderDone(false);
    fetchAppLogs(request, target, { tail: HISTORY_TAIL }, controller.signal)
      .then((result) => {
        if (!active) return;
        setHistoryLines(result.lines);
        setHistoryTruncated(result.truncated);
        setHistoryOlderDone(result.lines.length < HISTORY_TAIL);
        setHistoryLoading(false);
      })
      .catch(() => {
        if (!active) return;
        setHistoryLoading(false);
        setHistoryFailed(true);
      });
    return () => { active = false; controller.abort(); };
  }, [isContainer, tab, live, target, historyRevision]);

  useEffect(() => {
    if (!live) return;
    if (tab === "live" && followOutput.current && bodyRef.current) {
      bodyRef.current.scrollTop = bodyRef.current.scrollHeight;
    }
  }, [tab, live, liveLines]);

  useEffect(() => {
    if (!onClose || inline) return;
    const onKey = (event: KeyboardEvent) => { if (event.key === "Escape") onClose(); };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [inline, onClose]);

  useEffect(() => { setPage(0); setExpanded(null); }, [query, level, tab]);
  useEffect(() => { setExpandedLine(null); }, [containerQuery, streamFilter, serviceFilter, lineLevel, hideNoise, tab]);
  useEffect(() => {
    followOutput.current = true;
    setServiceFilter("");
  }, [tab, target]);

  const rows = useMemo<LogRow[]>(() => {
    const dateFormatter = new Intl.DateTimeFormat(locale, { dateStyle: "medium" });
    const timeFormatter = new Intl.DateTimeFormat(locale, { timeStyle: "medium" });
    const fullFormatter = new Intl.DateTimeFormat(locale, { dateStyle: "medium", timeStyle: "medium" });
    const needle = query.trim().toLocaleLowerCase(locale);
    const result: LogRow[] = [];
    for (const event of events ?? []) {
      const copy = describeAuditEvent(t, event, managedApps);
      if (level && copy.level !== level) continue;
      if (needle) {
        const haystack = [
          copy.title, copy.description ?? "", copy.advice ?? "", copy.source, copy.target,
          event.action, event.actor, event.target ?? ""
        ].join(" ").toLocaleLowerCase(locale);
        if (!haystack.includes(needle)) continue;
      }
      const date = new Date(event.at * 1000);
      result.push({
        event, copy,
        when: fullFormatter.format(date),
        iso: date.toISOString(),
        date: dateFormatter.format(date),
        time: timeFormatter.format(date),
      });
    }
    return result;
  }, [events, locale, level, managedApps, query, t]);

  const pageCount = Math.max(1, Math.ceil(rows.length / PAGE_SIZE));
  const safePage = Math.min(page, pageCount - 1);
  const visible = rows.slice(safePage * PAGE_SIZE, (safePage + 1) * PAGE_SIZE);

  const activeLogLines = tab === "history" ? historyLines : liveLines;
  const services = useMemo(() => {
    const found = new Set<string>();
    for (const line of [...(liveLines ?? []), ...(historyLines ?? [])]) found.add(line.service);
    return [...found].sort((left, right) => left.localeCompare(right));
  }, [liveLines, historyLines]);
  const logTimeFormatter = useMemo(() => new Intl.DateTimeFormat(locale, { hour: "2-digit", minute: "2-digit", second: "2-digit" }), [locale]);
  const logFullFormatter = useMemo(() => new Intl.DateTimeFormat(locale, { dateStyle: "medium", timeStyle: "medium" }), [locale]);
  const parsedLogLines = useMemo(() => (activeLogLines ?? []).map((line, index) => {
    const parsed = parseLogLine(line.message, { stream: line.stream });
    return { line, index, parsed, level: parsed.level };
  }), [activeLogLines]);
  const baseFilteredLogLines = useMemo(() => {
    const needle = containerQuery.trim().toLocaleLowerCase(locale);
    return parsedLogLines.filter(({ line, parsed, level: rowLevel }) => {
      if (streamFilter && line.stream !== streamFilter) return false;
      if (serviceFilter && line.service !== serviceFilter) return false;
      if (lineLevel && rowLevel !== lineLevel) return false;
      if (!needle) return true;
      return `${parsed.text} ${parsed.context ?? ""} ${line.service} ${line.stream} ${rowLevel} ${line.timestamp}`.toLocaleLowerCase(locale).includes(needle);
    });
  }, [parsedLogLines, containerQuery, locale, serviceFilter, streamFilter, lineLevel]);
  const hiddenNoiseCount = useMemo(() => baseFilteredLogLines.filter(({ parsed }) => parsed.noise).length, [baseFilteredLogLines]);
  const filteredLogLines = useMemo(() => hideNoise
    ? baseFilteredLogLines.filter(({ parsed }) => !parsed.noise)
    : baseFilteredLogLines, [baseFilteredLogLines, hideNoise]);

  const exportLogs = () => {
    const payload = rows.map(({ event, copy }) => ({
      sequence: event.sequence,
      at: new Date(event.at * 1000).toISOString(),
      level: copy.level,
      title: copy.title,
      description: copy.description,
      advice: copy.advice,
      source: copy.source,
      target: copy.target,
      action: event.action,
      actor: event.actor,
      rawTarget: event.target,
      outcome: event.outcome,
    }));
    downloadLogs(`rumahl-${details.id}-logs-${Date.now()}.json`, JSON.stringify(payload, null, 2), "application/json");
  };

  const exportContainerLogs = () => {
    const text = filteredLogLines.map(({ line, parsed, level: rowLevel }) => (
      `${line.timestamp || "—"} [${rowLevel}] [${line.service}]${line.stream === "stderr" ? " [stderr]" : ""}${parsed.context ? ` [${parsed.context}]` : ""} ${parsed.text.replace(/\n/g, " ")}`
    )).join("\n");
    downloadLogs(`rumahl-${details.id}-${tab}-${Date.now()}.log`, `${text}\n`, "text/plain;charset=utf-8");
  };

  const loadOlderHistory = async () => {
    if (!live || historyLoading || historyOlderBusy || historyOlderDone) return;
    const oldest = historyLines?.find((line) => line.timestamp);
    if (!oldest) {
      setHistoryOlderDone(true);
      return;
    }
    setHistoryOlderBusy(true);
    try {
      const controller = new AbortController();
      const result = await fetchAppLogs(live.request, target, { tail: HISTORY_TAIL, until: oldest.timestamp }, controller.signal);
      const known = new Map<string, number>();
      for (const line of historyLines ?? []) {
        const key = logLineKey(line);
        known.set(key, (known.get(key) ?? 0) + 1);
      }
      const older: AppLogLine[] = [];
      const pageCounts = new Map<string, number>();
      for (const line of result.lines) {
        const key = logLineKey(line);
        const count = (pageCounts.get(key) ?? 0) + 1;
        pageCounts.set(key, count);
        if (count > (known.get(key) ?? 0)) older.push(line);
      }
      if (older.length === 0) {
        setHistoryOlderDone(true);
      } else {
        setHistoryLines((current) => [...older, ...(current ?? [])]);
        setHistoryTruncated((current) => current || result.truncated);
      }
    } catch {
      setHistoryFailed(true);
    } finally {
      setHistoryOlderBusy(false);
    }
  };

  const renderLogLines = () => {
    const loadingNow = tab === "history" ? historyLoading : liveLoading;
    const failedNow = tab === "history" ? historyFailed : liveFailed;
    if (loadingNow && activeLogLines === null) {
      return <div className="app-logs__state"><LoadingStatus className="loading-status--inline" label={t("settings.appLogsLoading")} /></div>;
    }
    if (failedNow && activeLogLines === null) {
      return <div className="app-logs__state" role="alert">{t("settings.appLogsContainerUnavailable")}</div>;
    }
    if (!activeLogLines || activeLogLines.length === 0) {
      return <div className="app-logs__state">{t("settings.appLogsContainerEmpty")}</div>;
    }
    if (filteredLogLines.length === 0) {
      return <div className="app-logs__state">{hiddenNoiseCount > 0 ? t("activityLogs.onlyNoise") : t("settings.appLogsContainerNoMatches")}</div>;
    }
    const multiService = services.length > 1;
    return <>
      {hiddenNoiseCount > 0 ? <div className="app-logs__noise" role="status">
        <span>{t("settings.appLogsNoiseHidden", { count: hiddenNoiseCount })}</span>
        <Button size="sm" variant="secondary" onClick={() => setHideNoise(false)}>{t("activityLogs.showNoise")}</Button>
      </div> : null}
      <div className="app-log-lines">
        {filteredLogLines.map(({ line, index, parsed, level: rowLevel }) => {
          const parsedDate = line.timestamp ? new Date(line.timestamp) : null;
          const valid = parsedDate !== null && !Number.isNaN(parsedDate.getTime());
          const time = valid ? logTimeFormatter.format(parsedDate) : line.timestamp || "—";
          const full = valid ? logFullFormatter.format(parsedDate) : line.timestamp || "—";
          const key = `${line.timestamp}-${line.service}-${line.stream}-${index}`;
          const extraLines = parsed.lines.slice(1).filter((entry) => entry.trim().length > 0);
          const expanded = expandedLine === key;
          return <div className={`app-log-line${multiService ? "" : " app-log-line--single"}`} data-stream={line.stream} data-level={rowLevel} key={key}>
            <time className="app-log-line__time" dateTime={line.timestamp || undefined} title={full}>{time}</time>
            {multiService ? <span className="app-log-line__service">{line.service}</span> : null}
            <span className="app-log-line__message">
              <span className={`app-log-line__level is-${rowLevel}`}>{t(logLevelLabelKey(rowLevel))}</span>
              {parsed.context ? <span className="app-log-line__context">{parsed.context}</span> : null}
              <span>{parsed.summary || t("activityLogs.omitted")}</span>
              {extraLines.length > 0 ? <button type="button" className="app-log-line__expand" aria-expanded={expanded}
                onClick={() => setExpandedLine(expanded ? null : key)}>
                {expanded ? t("activityLogs.showLess") : t("settings.appLogsMoreLines", { count: extraLines.length })}
              </button> : null}
              {expanded ? <span className="app-log-line__extra">{extraLines.join("\n")}</span> : null}
            </span>
          </div>;
        })}
      </div>
    </>;
  };

  const surface = <div className="app-logs__surface">
        {!inline ? <header className="app-logs__head">
          <div className="app-logs__title">
            <p className="app-management-modal__eyebrow">{app.title}</p>
            <h2 id="app-logs-title">{t("settings.appLogs")}</h2>
          </div>
          {onClose ? <button type="button" className="app-management-modal__close" aria-label={t("settings.appClose")} onClick={onClose}>×</button> : null}
        </header> : null}

        {isContainer ? <div className="app-logs__tabs">
          <RumahlButtonGroup<"live" | "history" | "activity">
            label={t("settings.appLogs")}
            size="sm"
            value={tab}
            onChange={(value) => setTab(value)}
            options={[
              { value: "live", label: t("settings.appLogsTabLive") },
              { value: "history", label: t("settings.appLogsTabHistory") },
              { value: "activity", label: t("settings.appLogsTabActivity") },
            ]}
          />
        </div> : null}

        <GroupContainer className="app-logs__toolbar">
          <div className="app-logs__toolbar-inner">
            {tab === "activity" ? <>
              <RumahlSearchField
                className="app-logs__search"
                aria-label={t("settings.appLogsSearch")}
                placeholder={t("settings.appLogsSearchPlaceholder")}
                clearLabel={t("settings.clearSearch")}
                value={query}
                onValueChange={setQuery}
              />
              <RumahlButtonGroup<LevelFilter>
                label={t("settings.appLogsFilter")}
                size="sm"
                value={level}
                onChange={setLevel}
                options={LEVELS.map((entry) => ({ value: entry.value, label: t(entry.key) }))}
              />
              <Button
                size="sm"
                variant={liveMode ? "secondary" : "primary"}
                aria-pressed={liveMode}
                onClick={() => setLiveMode((value) => !value)}
              >{liveMode ? t("settings.appLogsPaused") : t("settings.appLogsLive")}</Button>
            </> : <>
              <RumahlSearchField
                className="app-logs__search"
                aria-label={t("settings.appLogsSearch")}
                placeholder={t("settings.appLogsSearchOutputPlaceholder")}
                clearLabel={t("settings.clearSearch")}
                value={containerQuery}
                onValueChange={setContainerQuery}
              />
              <RumahlButtonGroup<StreamFilter>
                label={t("settings.appLogsFilter")}
                size="sm"
                value={streamFilter}
                onChange={setStreamFilter}
                options={STREAMS.map((entry) => ({ value: entry.value, label: t(entry.key) }))}
              />
              {services.length > 1 ? <div className="app-logs__select">
                <RumahlSelect
                  label={t("activityLogs.source")}
                  size="sm"
                  value={serviceFilter}
                  onChange={setServiceFilter}
                  options={[
                    { value: "", label: t("activityLogs.allSources") },
                    ...services.map((service) => ({ value: service, label: service })),
                  ]}
                />
              </div> : null}
              <div className="app-logs__select">
                <RumahlSelect
                  label={t("settings.appLogsLevel")}
                  size="sm"
                  value={lineLevel}
                  onChange={(value) => setLineLevel(value as "" | LogLevel)}
                  options={[
                    { value: "", label: t("activity.filterLevel") },
                    ...(["error", "warning", "information", "debug"] as const).map((value) => ({
                      value,
                      label: t(logLevelLabelKey(value)),
                    })),
                  ]}
                />
              </div>
              <RumahlSwitch
                label={t("settings.appLogsHideNoise")}
                checked={hideNoise}
                onChange={(event) => setHideNoise(event.target.checked)}
              />
              {tab === "live" ? <Button
                size="sm"
                variant={livePaused ? "primary" : "secondary"}
                aria-pressed={!livePaused}
                onClick={() => setLivePaused((value) => !value)}
              >{livePaused ? t("settings.appLogsPaused") : t("settings.appLogsLive")}</Button> : null}
            </>}
          </div>
        </GroupContainer>

        <GroupContainer className="app-logs__list">
          <div
            ref={bodyRef}
            className={`app-logs__body${tab === "activity" ? "" : " app-logs__body--logs"}`}
            role="log"
            aria-live="polite"
            onScroll={(event) => {
              const element = event.currentTarget;
              followOutput.current = element.scrollHeight - element.scrollTop - element.clientHeight < 60;
            }}
          >
          {tab === "activity" ? (
            loading && events === null
              ? <div className="app-logs__state"><LoadingStatus className="loading-status--inline" label={t("settings.appLogsLoading")} /></div>
              : failed && events === null
                ? <div className="app-logs__state" role="alert">{t("settings.appLogsUnavailable")}</div>
                : rows.length === 0
                  ? <div className="app-logs__state">{events?.length ? t("settings.appLogsNoMatches") : t("settings.appLogsEmpty")}</div>
                  : visible.map(({ event, copy, when, iso, date, time }) => {
                    const open = expanded === event.sequence;
                    return <article className="app-logs__entry" data-level={copy.level} key={event.sequence}>
                      <button
                        type="button"
                        className="app-logs__summary"
                        aria-expanded={open}
                        aria-label={`${copy.title} — ${when}`}
                        onClick={() => setExpanded(open ? null : event.sequence)}
                      >
                        <span className="app-logs__marker" aria-hidden="true" />
                        <time className="app-logs__time" dateTime={iso}>
                          <strong>{time}</strong>
                          <span>{date}</span>
                        </time>
                        <span className="app-logs__content">
                          <span className="app-logs__title-row">
                            <strong>{copy.title}</strong>
                            <span className="app-logs__level">{t(`recovery.level.${copy.level}`)}</span>
                          </span>
                          {copy.description ? <span className="app-logs__description">{copy.description}</span> : null}
                          <span className="app-logs__meta">
                            <span>{copy.source}</span>
                            {copy.target !== "—" ? <><i aria-hidden="true">·</i><span>{copy.target}</span></> : null}
                          </span>
                        </span>
                        <span className="app-logs__chevron" aria-hidden="true" data-open={open ? "true" : undefined}>⌄</span>
                      </button>
                      {open ? <div className="app-logs__details">
                        {copy.advice ? <div className="app-logs__advice">
                          <span>{t("recovery.advice")}</span>
                          <p>{copy.advice}</p>
                        </div> : null}
                        {copy.description ? <div className="app-logs__advice">
                          <span>{t("recovery.explanation")}</span>
                          <p>{copy.description}</p>
                        </div> : null}
                        <dl className="app-logs__grid">
                          <div><dt>{t("settings.appLogsTime")}</dt><dd>{when}</dd></div>
                          <div><dt>{t("recovery.col.source")}</dt><dd>{copy.source}</dd></div>
                          <div><dt>{t("settings.appLogsTarget")}</dt><dd>{copy.target}</dd></div>
                          {policy.terminal ? <>
                            <div><dt>{t("settings.appLogsSequence")}</dt><dd>{event.sequence}</dd></div>
                            <div><dt>{t("settings.appLogsActor")}</dt><dd><code>{event.actor}</code></dd></div>
                            <div><dt>{t("recovery.technical")}</dt><dd><code>{copy.technical.action}{copy.technical.target ? ` · ${copy.technical.target}` : ""}</code></dd></div>
                          </> : null}
                        </dl>
                        {!policy.terminal ? <p className="app-logs__hint">{t("recovery.technicalHint")}</p> : null}
                      </div> : null}
                    </article>;
                  })
          ) : <>
            {tab === "history" && historyTruncated ? <p className="app-logs__notice">{t("settings.appLogsContainerTruncated")}</p> : null}
            {renderLogLines()}
          </>}
          </div>
        </GroupContainer>

        <footer className="app-logs__foot">
          {tab === "activity" ? <>
            <div className="app-logs__pager">
              <Button size="sm" disabled={safePage === 0} onClick={() => setPage(Math.max(0, safePage - 1))}>{t("settings.appLogsNewer")}</Button>
              <span>{t("settings.appLogsPage", { page: safePage + 1 })}</span>
              <Button size="sm" disabled={safePage >= pageCount - 1} onClick={() => setPage(Math.min(pageCount - 1, safePage + 1))}>{t("settings.appLogsOlder")}</Button>
            </div>
            <span className="app-logs__count">
              {rows.length > 0 ? t("settings.appLogsResultCount", {
                from: safePage * PAGE_SIZE + 1,
                to: Math.min(rows.length, (safePage + 1) * PAGE_SIZE),
                total: rows.length,
              }) : ""}
            </span>
            <div className="app-logs__actions">
              <Button size="sm" onClick={() => void load(false)}>{t("settings.appLogsRefresh")}</Button>
              <Button size="sm" disabled={rows.length === 0} onClick={exportLogs}>{t("settings.appLogsExport")}</Button>
              {onClose && !inline ? <Button size="sm" onClick={onClose}>{t("settings.appClose")}</Button> : null}
            </div>
          </> : <>
            <div className="app-logs__pager">
              {tab === "history" ? <Button
                size="sm"
                disabled={historyLoading || historyOlderBusy || historyOlderDone}
                onClick={() => void loadOlderHistory()}
              >{historyOlderBusy
                  ? t("settings.appLogsOlderLoading")
                  : historyOlderDone
                    ? t("settings.appLogsOlderEnd")
                    : t("settings.appLogsLoadOlder")}</Button> : null}
            </div>
            <span className="app-logs__count">{t("settings.appLogsLineCount", { count: filteredLogLines.length })}</span>
            <div className="app-logs__actions">
              {tab === "history" ? <Button size="sm" disabled={historyLoading || historyOlderBusy} onClick={() => setHistoryRevision((value) => value + 1)}>{t("settings.appLogsRefresh")}</Button> : null}
              <Button size="sm" disabled={filteredLogLines.length === 0} onClick={exportContainerLogs}>{t("settings.appLogsExport")}</Button>
              {onClose && !inline ? <Button size="sm" onClick={onClose}>{t("settings.appClose")}</Button> : null}
            </div>
          </>}
        </footer>
      </div>;
  if (inline) return <section className="app-logs-page" aria-label={t("settings.appLogs")}>
    <h3 className="section-title">{t("settings.appLogs")}</h3>
    <p className="settings-section-help">{t("settings.appLogsHelp")}</p>
    {surface}
  </section>;
  return createPortal(
    <div className="app-management-modal app-logs" role="dialog" aria-modal="true" aria-labelledby="app-logs-title"
      onClick={(event) => { if (event.target === event.currentTarget) onClose?.(); }}>
      {surface}
    </div>,
    document.querySelector(".shell") ?? document.body
  );
}

export function AppLogsDialog({ app, details, onClose }: {
  app: ShellApp;
  details: InstalledApp;
  onClose: () => void;
}) {
  return <AppLogsPanel app={app} details={details} onClose={onClose} />;
}
