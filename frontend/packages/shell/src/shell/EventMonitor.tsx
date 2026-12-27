import { useCallback, useEffect, useId, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Button, GroupContainer, GroupRow, RumahlButtonGroup, RumahlInput, RumahlSearchField, RumahlSelect, RumahlSwitch } from "@rumahl/ui/components";
import { EventDiagnosis } from "../components/EventDiagnosis";
import { useShellApps } from "../apps/useShellApps";
import { useI18n } from "../i18n";
import type { ShellRequest } from "../snapshot-client";
import { AUDIT_ACTIONS, fetchAudit, type AuditEvent } from "../apps/recovery-client";
import { useOptionalOsModePolicy } from "../preferences/OsMode";
import { auditActionLabel, describeAuditEvent } from "./audit-copy";

type ActivityLevel = "" | "success" | "denied" | "failure";

function formatTime(seconds: number): string {
  const date = new Date(seconds * 1000);
  return Number.isNaN(date.getTime()) ? "—" : date.toLocaleString();
}

/** The event monitor: the central activity log in plain language. */
export function EventMonitor({ request, query, onQueryChange, titlebarHost, systemActions = false }: {
  request: ShellRequest;
  query?: string | undefined;
  onQueryChange?: ((value: string) => void) | undefined;
  titlebarHost?: HTMLElement | null | undefined;
  systemActions?: boolean;
}) {
  const { t, locale } = useI18n();
  const apps = useShellApps({ includeDisabled: true });
  const policy = useOptionalOsModePolicy();
  const technical = policy.terminal;
  const appSources = useId();
  const sequence = useRef(0);
  const [internalQuery, setInternalQuery] = useState("");
  const searchText = query ?? internalQuery;
  const updateSearch = onQueryChange ?? setInternalQuery;
  const [level, setLevel] = useState<ActivityLevel>("");
  const [action, setAction] = useState("");
  const [includeApi, setIncludeApi] = useState(false);
  const [draftIncludeApi, setDraftIncludeApi] = useState(false);
  const [actor, setActor] = useState("");
  const [target, setTarget] = useState("");
  const [draftAction, setDraftAction] = useState("");
  const [draftActor, setDraftActor] = useState("");
  const [draftTarget, setDraftTarget] = useState("");
  const [showFilters, setShowFilters] = useState(false);
  const [events, setEvents] = useState<AuditEvent[]>([]);
  const [offset, setOffset] = useState(0);
  const [next, setNext] = useState<number | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState(false);
  const [diagnosing, setDiagnosing] = useState(false);
  const [selected, setSelected] = useState<AuditEvent | null>(null);

  const load = useCallback((nextOffset: number, background = false) => {
    const generation = ++sequence.current;
    if (!background) { setLoading(true); setError(false); }
    void fetchAudit(request, {
      action: action || undefined,
      includeApi: systemActions && includeApi,
      outcome: level || undefined,
      actor: actor.trim() || undefined,
      target: target.trim() || undefined,
      limit: 100,
      offset: nextOffset
    })
      .then((page) => {
        if (sequence.current !== generation) return;
        setEvents(page.events); setNext(page.nextOffset); setOffset(nextOffset); setError(false);
      })
      .catch(() => { if (!background && sequence.current === generation) setError(true); })
      .finally(() => { if (sequence.current === generation) setLoading(false); });
  }, [request, level, action, actor, target, systemActions, includeApi]);

  useEffect(() => { load(0); return () => { sequence.current++; }; }, [load]);
  useEffect(() => {
    if (offset !== 0 || selected) return;
    const refresh = () => {
      if (document.visibilityState === "visible") load(0, true);
    };
    window.addEventListener("rumahl:state-changed", refresh);
    window.addEventListener("rumahl:app-catalog-changed", refresh);
    window.addEventListener("rumahl:app-status-changed", refresh);
    window.addEventListener("rumahl:live-connected", refresh);
    const timer = window.setInterval(refresh, 10_000);
    return () => {
      window.removeEventListener("rumahl:state-changed", refresh);
      window.removeEventListener("rumahl:app-catalog-changed", refresh);
      window.removeEventListener("rumahl:app-status-changed", refresh);
      window.removeEventListener("rumahl:live-connected", refresh);
      window.clearInterval(timer);
    };
  }, [load, offset, selected]);

  const rows = useMemo(() => events.map((event) => ({ event, copy: describeAuditEvent(t, event, apps) })), [events, t, apps]);
  const needle = searchText.trim().toLocaleLowerCase(locale);
  const visibleRows = useMemo(() => needle ? rows.filter(({ copy }) => [
    copy.title, copy.description, copy.advice, copy.source, copy.target,
    copy.technical.action, copy.technical.actor, copy.technical.target
  ].some((value) => value?.toLocaleLowerCase(locale).includes(needle))) : rows, [rows, needle, locale]);
  const visibleEvents = visibleRows.map(({ event }) => event);
  const selectedRow = selected ? rows.find(({ event }) => event.sequence === selected.sequence) : undefined;
  const selectedCopy = selectedRow?.copy ?? null;
  const selectedLevel = selectedCopy?.level ?? "information";

  useEffect(() => {
    if (!selected) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented || diagnosing) return;
      if (document.querySelector("dialog[open]")) return;
      const target = event.target as HTMLElement | null;
      if (target?.closest("input, textarea, select, [contenteditable='true']")) return;
      event.preventDefault();
      event.stopPropagation();
      setSelected(null);
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [selected, diagnosing]);

  const contextualize = (candidates: readonly AuditEvent[], current: AuditEvent) => candidates
    .filter((event) => event.sequence !== current.sequence && Math.abs(event.at - current.at) <= 120 &&
      ((current.target && event.target === current.target) ||
        (current.actor !== "system" && current.actor !== "os" && event.actor === current.actor)))
    .sort((a, b) => Math.abs(a.at - current.at) - Math.abs(b.at - current.at))
    .slice(0, 12).map((event) => {
      const copy = describeAuditEvent(t, event, apps);
      return { id: String(event.sequence), at: event.at * 1000, source: copy.source, message: copy.description ?? copy.title };
    });
  const fetchContext = useCallback(async (signal: AbortSignal) => {
    if (!selected) return { entries: [] };
    const nearby = await fetchAudit(request, {
      ...(selected.target ? { target: selected.target } : { actor: selected.actor }),
      since: Math.max(1, selected.at - 120), limit: 100, includeApi: systemActions && includeApi,
    }, signal);
    const candidates = new Map([...events, ...nearby.events].map((event) => [event.sequence, event]));
    return { entries: contextualize([...candidates.values()], selected), partial: nearby.nextOffset !== null };
  }, [selected, request, systemActions, includeApi, events, t, apps]);

  const levelOptions: { value: ActivityLevel; label: string }[] = [
    { value: "", label: t("activity.allLevels") },
    { value: "success", label: t("recovery.level.information") },
    { value: "denied", label: t("recovery.level.warning") },
    { value: "failure", label: t("recovery.level.error") }
  ];
  const actionOptions = [
    { value: "", label: t("recovery.filter.any") },
    ...AUDIT_ACTIONS.map((value) => ({ value, label: auditActionLabel(t, value) }))
  ];
  const activeFilterCount = Number(Boolean(action)) + Number(Boolean(actor.trim())) + Number(Boolean(target.trim())) + Number(includeApi);

  const applyFilters = () => {
    const nextActor = draftActor.trim();
    const nextTarget = draftTarget.trim();
    if (draftAction === action && nextActor === actor && nextTarget === target && draftIncludeApi === includeApi) {
      load(0);
    } else {
      setAction(draftAction);
      setActor(nextActor);
      setTarget(nextTarget);
      setIncludeApi(draftIncludeApi);
    }
    setShowFilters(false);
  };
  const clearFilters = () => {
    setDraftAction(""); setDraftActor(""); setDraftTarget(""); setDraftIncludeApi(false);
    if (action || actor || target || includeApi) {
      setAction(""); setActor(""); setTarget(""); setIncludeApi(false);
    } else {
      load(0);
    }
  };
  const exportEvents = () => {
    const blob = new Blob([JSON.stringify(visibleEvents, null, 2)], { type: "application/json" });
    const url = URL.createObjectURL(blob);
    const link = document.createElement("a");
    link.href = url;
    link.download = `rumahl-activity-${Date.now()}.json`;
    link.click();
    URL.revokeObjectURL(url);
  };

  const filterControls = <>
    <RumahlButtonGroup<ActivityLevel>
      label={t("activity.filterLevel")}
      size="xs"
      value={level}
      onChange={setLevel}
      options={levelOptions}
    />
    <div className="event-monitor__tools">
      <Button type="button" size="sm" variant="secondary" aria-expanded={showFilters} onClick={() => setShowFilters((open) => !open)}>
        {t("activity.filters")}{activeFilterCount > 0 ? ` · ${activeFilterCount}` : ""}
      </Button>
      <Button type="button" size="sm" variant="secondary" disabled={loading} onClick={() => load(offset)}>{t("recovery.refresh")}</Button>
      <Button type="button" size="sm" variant="secondary" disabled={visibleEvents.length === 0} onClick={exportEvents}>{t("emergency.exportActivity")}</Button>
    </div>
  </>;
  const searchField = <RumahlSearchField
    aria-label={t("activity.search")}
    placeholder={t("activity.search")}
    clearLabel={t("settings.clearSearch")}
    value={searchText}
    onValueChange={updateSearch}
  />;

  return <div className="event-monitor">
    {titlebarHost ? createPortal(filterControls, titlebarHost) : <div className="event-monitor__toolbar">
      <div className={onQueryChange ? "event-monitor__mobileSearch" : "event-monitor__search"}>{searchField}</div>
      {filterControls}
    </div>}
    {showFilters ? <form className="event-monitor__filters" onSubmit={(event) => { event.preventDefault(); applyFilters(); }}>
      <div className="event-monitor__filter">
        <span className="event-monitor__filterLabel">{t("recovery.filter.action")}</span>
        <RumahlSelect label={t("recovery.filter.action")} size="sm" value={draftAction} options={actionOptions} onChange={setDraftAction} />
      </div>
      <div className="event-monitor__filter">
        <span className="event-monitor__filterLabel">{t("recovery.filter.actor")}</span>
        <RumahlInput size="sm" list={appSources} value={draftActor} onChange={(event) => setDraftActor(event.target.value)} placeholder={t("recovery.filter.actorHint")} aria-label={t("recovery.filter.actor")} />
        <datalist id={appSources}>
          {apps.filter(app => !app.subapp).map(app => <option key={app.id} value={`app:${app.id}`}>{app.title}</option>)}
        </datalist>
      </div>
      <div className="event-monitor__filter">
        <span className="event-monitor__filterLabel">{t("recovery.filter.target")}</span>
        <RumahlInput size="sm" value={draftTarget} onChange={(event) => setDraftTarget(event.target.value)} placeholder={t("recovery.filter.targetHint")} aria-label={t("recovery.filter.target")} />
      </div>
      {systemActions ? <div className="event-monitor__filter">
        <span className="event-monitor__filterLabel">{t("activityLogs.includeApi")}</span>
        <RumahlSwitch aria-label={t("activityLogs.includeApi")} checked={draftIncludeApi}
          onChange={(event) => setDraftIncludeApi(event.target.checked)} />
      </div> : null}
      <div className="event-monitor__filterActions">
        <Button type="submit" variant="primary" size="sm" className="event-monitor__apply">{t("recovery.filter.apply")}</Button>
        {activeFilterCount > 0 ? <Button type="button" variant="secondary" size="sm" onClick={clearFilters}>{t("activity.clearFilters")}</Button> : null}
      </div>
    </form> : null}
    <div className="event-monitor__body">
      <div className="event-monitor__results">
        {error ? <p role="alert" className="event-monitor__empty">{t("recovery.unavailable")}</p>
          : visibleRows.length === 0 && !loading ? <p className="event-monitor__empty">{t("recovery.noEvents")}</p>
          : <div className="event-monitor__scroll">
            <table className="event-monitor__table">
              <thead><tr>
                <th>{t("recovery.col.level")}</th><th>{t("recovery.col.time")}</th><th>{t("recovery.col.source")}</th>
                <th>{t("recovery.col.event")}</th><th>{t("recovery.col.target")}</th>
              </tr></thead>
              <tbody>
                {visibleRows.map(({ event, copy }) =>
                  <tr key={event.sequence} data-level={copy.level} className={selected?.sequence === event.sequence ? "is-selected" : ""} onClick={() => setSelected(event)}>
                    <td data-label={t("recovery.col.level")}><span className={`event-monitor__level is-${copy.level}`}>{t(`recovery.level.${copy.level}`)}</span></td>
                    <td data-label={t("recovery.col.time")} className="event-monitor__time">{formatTime(event.at)}</td>
                    <td data-label={t("recovery.col.source")} className="event-monitor__source">{copy.source}</td>
                    <td data-label={t("recovery.col.event")} className="event-monitor__action">
                      <button type="button" className="activity-logs__message" onClick={() => setSelected(event)}>{copy.title}</button>
                      {copy.description ? <small className="event-monitor__summary">{copy.description}</small> : null}
                    </td>
                    <td data-label={t("recovery.col.target")} className="event-monitor__target">{copy.target}</td>
                  </tr>
                )}
              </tbody>
            </table>
          </div>}
      </div>
      {selected && selectedCopy ? <aside className="event-monitor__details" aria-label={t("recovery.details")}>
        <div className="event-monitor__detailsHead">
          <div>
            <span className="event-monitor__detailsEyebrow">{t("recovery.details")}</span>
            <strong>{selectedCopy.title}</strong>
          </div>
          <div className="event-diagnosis-buttons">
            <Button type="button" size="sm" variant="primary" onClick={() => setDiagnosing(true)}>{t("eventDiagnosis.open")}</Button>
            <Button type="button" size="sm" variant="secondary" onClick={() => { setSelected(null); setDiagnosing(false); }}>{t("emergency.close")}</Button>
          </div>
        </div>
        {selectedCopy.description ? <div className="event-monitor__explain">
          <span>{t("recovery.explanation")}</span>
          <p>{selectedCopy.description}</p>
        </div> : null}
        {selectedCopy.advice ? <div className="event-monitor__explain">
          <span>{t("recovery.advice")}</span>
          <p>{selectedCopy.advice}</p>
        </div> : null}
        <GroupContainer className="event-monitor__facts">
          <GroupRow title={t("recovery.col.time")} value={formatTime(selected.at)} />
          <GroupRow title={t("recovery.col.level")} value={<span className={`event-monitor__detailsLevel is-${selectedLevel}`}>{t(`recovery.level.${selectedLevel}`)}</span>} />
          <GroupRow title={t("recovery.col.source")} value={selectedCopy.source} />
          <GroupRow title={t("recovery.col.target")} value={selectedCopy.target} />
          {technical ? <>
            <GroupRow title="#" value={selected.sequence} />
            <GroupRow title={t("recovery.filter.actor")} value={<code>{selectedCopy.technical.actor}</code>} />
            <GroupRow title={t("recovery.technical")} value={<code>{selectedCopy.technical.action}{selectedCopy.technical.target ? ` · ${selectedCopy.technical.target}` : ""}</code>} />
          </> : null}
        </GroupContainer>
        {!technical ? <p className="event-monitor__hint">{t("recovery.technicalHint")}</p> : null}
        {diagnosing ? <EventDiagnosis key={selected.sequence}
          onClose={() => setDiagnosing(false)}
          event={{ id: String(selected.sequence), at: selected.at * 1000, source: selectedCopy.source, message: [selectedCopy.title, selectedCopy.description].filter(Boolean).join("\n") }}
          reason={selected.outcome === "denied"
            ? t("eventDiagnosis.denied")
            : selectedCopy.description ?? (selected.outcome === "failure" ? t("eventDiagnosis.unknownReason") : null)}
          trigger={selected.action === "activity" && selected.target && /^(POST|PUT|PATCH|DELETE) \/api\//.test(selected.target)
            ? t("eventDiagnosis.observedAction", { action: selected.target, actor: selected.actor }) : null}
          advice={selectedCopy.advice}
          facts={[
            { label: t("eventDiagnosis.reference"), value: String(selected.sequence) },
            { label: t("recovery.filter.action"), value: selected.action },
            { label: t("recovery.filter.actor"), value: selected.actor },
            ...(selected.target ? [{ label: t("recovery.col.target"), value: selected.target }] : []),
          ]}
          context={{ entries: contextualize(events, selected) }}
          {...(selected.target || (selected.actor !== "system" && selected.actor !== "os") ? { loadContext: fetchContext } : {})} /> : null}
      </aside> : null}
    </div>
    <div className="event-monitor__pager">
      <span className="event-monitor__count">{t("activity.count", { count: visibleEvents.length })}</span>
      <Button type="button" size="sm" variant="secondary" disabled={offset === 0 || loading} onClick={() => load(Math.max(0, offset - 100))}>{t("recovery.newer")}</Button>
      <Button type="button" size="sm" variant="secondary" disabled={next === null || loading} onClick={() => load(next ?? offset)}>{t("recovery.older")}</Button>
    </div>
  </div>;
}
