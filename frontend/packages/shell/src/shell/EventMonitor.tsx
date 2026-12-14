import { useCallback, useEffect, useId, useRef, useState } from "react";
import { useShellApps } from "../apps/useShellApps";
import { useI18n } from "../i18n";
import type { ShellRequest } from "../snapshot-client";
import { AUDIT_ACTIONS, fetchAudit, type AuditEvent } from "../apps/recovery-client";
import { useOptionalOsModePolicy } from "../preferences/OsMode";
import { auditActionLabel, describeAuditEvent } from "./audit-copy";

function formatTime(seconds: number): string {
  const date = new Date(seconds * 1000);
  return Number.isNaN(date.getTime()) ? "—" : date.toLocaleString();
}

/** The event monitor: the central activity log in plain language. */
export function EventMonitor({ request }: { request: ShellRequest }) {
  const { t } = useI18n();
  const apps = useShellApps({ includeDisabled: true });
  const policy = useOptionalOsModePolicy();
  const technical = policy.terminal;
  const appSources = useId();
  const sequence = useRef(0);
  const [level, setLevel] = useState("");
  const [action, setAction] = useState("");
  const [actor, setActor] = useState("");
  const [target, setTarget] = useState("");
  const [events, setEvents] = useState<AuditEvent[]>([]);
  const [offset, setOffset] = useState(0);
  const [next, setNext] = useState<number | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState(false);
  const [selected, setSelected] = useState<AuditEvent | null>(null);

  const load = useCallback((nextOffset: number, background = false) => {
    const generation = ++sequence.current;
    if (!background) { setLoading(true); setError(false); }
    void fetchAudit(request, {
      action: action || undefined,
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
  }, [request, level, action, actor, target]);

  useEffect(() => { load(0); return () => { sequence.current++; }; }, [load]);
  useEffect(() => {
    if (offset !== 0 || loading || selected) return;
    const timer = window.setInterval(() => {
      if (document.visibilityState === "visible") load(0, true);
    }, 10_000);
    return () => window.clearInterval(timer);
  }, [load, loading, offset, selected]);

  const selectedCopy = selected ? describeAuditEvent(t, selected, apps) : null;
  const selectedLevel = selectedCopy?.level ?? "information";

  return <div className="event-monitor">
    <form className="event-monitor__filters" onSubmit={(event) => { event.preventDefault(); load(0); }}>
      <label>{t("recovery.filter.level")}
        <select value={level} onChange={(event) => setLevel(event.target.value)}>
          <option value="">{t("recovery.filter.any")}</option>
          <option value="success">{t("recovery.level.information")}</option>
          <option value="denied">{t("recovery.level.warning")}</option>
          <option value="failure">{t("recovery.level.error")}</option>
        </select>
      </label>
      <label>{t("recovery.filter.action")}
        <select value={action} onChange={(event) => setAction(event.target.value)}>
          <option value="">{t("recovery.filter.any")}</option>
          {AUDIT_ACTIONS.map((value) => <option key={value} value={value}>{auditActionLabel(t, value)}</option>)}
        </select>
      </label>
      <label>{t("recovery.filter.actor")}
        <input list={appSources} value={actor} onChange={(event) => setActor(event.target.value)} placeholder={t("recovery.filter.actorHint")} />
        <datalist id={appSources}>
          {apps.filter(app => !app.subapp).map(app => <option key={app.id} value={`app:${app.id}`}>{app.title}</option>)}
        </datalist>
      </label>
      <label>{t("recovery.filter.target")}
        <input value={target} onChange={(event) => setTarget(event.target.value)} placeholder={t("recovery.filter.targetHint")} />
      </label>
      <button type="submit" className="btn btn--primary">{t("recovery.filter.apply")}</button>
    </form>
    {error ? <p role="alert" className="event-monitor__empty">{t("recovery.unavailable")}</p>
      : events.length === 0 && !loading ? <p className="event-monitor__empty">{t("recovery.noEvents")}</p>
      : <div className="event-monitor__scroll">
        <table className="event-monitor__table">
          <thead><tr>
            <th>{t("recovery.col.level")}</th><th>{t("recovery.col.time")}</th><th>{t("recovery.col.source")}</th>
            <th>{t("recovery.col.event")}</th><th>{t("recovery.col.target")}</th>
          </tr></thead>
          <tbody>
            {events.map((event) => {
              const copy = describeAuditEvent(t, event, apps);
              return <tr key={event.sequence} data-level={copy.level} className={selected?.sequence === event.sequence ? "is-selected" : ""} onClick={() => setSelected(event)}>
                <td data-label={t("recovery.col.level")} className={`event-monitor__level is-${copy.level}`}>{t(`recovery.level.${copy.level}`)}</td>
                <td data-label={t("recovery.col.time")} className="event-monitor__time">{formatTime(event.at)}</td>
                <td data-label={t("recovery.col.source")} className="event-monitor__source">{copy.source}</td>
                <td data-label={t("recovery.col.event")} className="event-monitor__action">
                  <span>{copy.title}</span>
                  {copy.description ? <small className="event-monitor__summary">{copy.description}</small> : null}
                </td>
                <td data-label={t("recovery.col.target")} className="event-monitor__target">{copy.target}</td>
              </tr>;
            })}
          </tbody>
        </table>
      </div>}
    {selected && selectedCopy ? <div className="event-monitor__details">
      <div className="event-monitor__detailsHead">
        <strong>{selectedCopy.title}</strong>
        <button type="button" className="btn" onClick={() => setSelected(null)}>{t("emergency.close")}</button>
      </div>
      {selectedCopy.description ? <div className="event-monitor__explain">
        <span>{t("recovery.explanation")}</span>
        <p>{selectedCopy.description}</p>
      </div> : null}
      {selectedCopy.advice ? <div className="event-monitor__explain">
        <span>{t("recovery.advice")}</span>
        <p>{selectedCopy.advice}</p>
      </div> : null}
      <dl>
        <dt>{t("recovery.col.time")}</dt><dd>{formatTime(selected.at)}</dd>
        <dt>{t("recovery.col.level")}</dt><dd className={`is-${selectedLevel}`}>{t(`recovery.level.${selectedLevel}`)}</dd>
        <dt>{t("recovery.col.source")}</dt><dd>{selectedCopy.source}</dd>
        <dt>{t("recovery.col.target")}</dt><dd>{selectedCopy.target}</dd>
        {technical ? <>
          <dt>#</dt><dd>{selected.sequence}</dd>
          <dt>{t("recovery.filter.actor")}</dt><dd><code>{selectedCopy.technical.actor}</code></dd>
          <dt>{t("recovery.technical")}</dt><dd><code>{selectedCopy.technical.action}{selectedCopy.technical.target ? ` · ${selectedCopy.technical.target}` : ""}</code></dd>
        </> : null}
      </dl>
      {!technical ? <p className="event-monitor__hint">{t("recovery.technicalHint")}</p> : null}
    </div> : null}
    <div className="event-monitor__pager">
      <button type="button" className="btn" disabled={offset === 0 || loading} onClick={() => load(Math.max(0, offset - 100))}>{t("recovery.newer")}</button>
      <button type="button" className="btn" disabled={next === null || loading} onClick={() => load(next ?? offset)}>{t("recovery.older")}</button>
      <button type="button" className="btn" onClick={() => load(offset)} disabled={loading}>{t("recovery.refresh")}</button>
      <button type="button" className="btn" disabled={events.length === 0} onClick={() => {
        const blob = new Blob([JSON.stringify(events, null, 2)], { type: "application/json" });
        const url = URL.createObjectURL(blob);
        const link = document.createElement("a");
        link.href = url;
        link.download = `rumahl-activity-${Date.now()}.json`;
        link.click();
        URL.revokeObjectURL(url);
      }}>{t("emergency.exportActivity")}</button>
    </div>
  </div>;
}
