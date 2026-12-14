import { useCallback, useEffect, useId, useRef, useState } from "react";
import { Button, GroupContainer, GroupRow, RumahlInput, RumahlSelect } from "@rumahl/ui/components";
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

  const levelOptions = [
    { value: "", label: t("recovery.filter.any") },
    { value: "success", label: t("recovery.level.information") },
    { value: "denied", label: t("recovery.level.warning") },
    { value: "failure", label: t("recovery.level.error") }
  ];
  const actionOptions = [
    { value: "", label: t("recovery.filter.any") },
    ...AUDIT_ACTIONS.map((value) => ({ value, label: auditActionLabel(t, value) }))
  ];

  return <div className="event-monitor">
    <form className="event-monitor__filters" onSubmit={(event) => { event.preventDefault(); load(0); }}>
      <div className="event-monitor__filter">
        <span className="event-monitor__filterLabel">{t("recovery.filter.level")}</span>
        <RumahlSelect label={t("recovery.filter.level")} size="sm" value={level} options={levelOptions} onChange={setLevel} />
      </div>
      <div className="event-monitor__filter">
        <span className="event-monitor__filterLabel">{t("recovery.filter.action")}</span>
        <RumahlSelect label={t("recovery.filter.action")} size="sm" value={action} options={actionOptions} onChange={setAction} />
      </div>
      <div className="event-monitor__filter">
        <span className="event-monitor__filterLabel">{t("recovery.filter.actor")}</span>
        <RumahlInput size="sm" list={appSources} value={actor} onChange={(event) => setActor(event.target.value)} placeholder={t("recovery.filter.actorHint")} aria-label={t("recovery.filter.actor")} />
        <datalist id={appSources}>
          {apps.filter(app => !app.subapp).map(app => <option key={app.id} value={`app:${app.id}`}>{app.title}</option>)}
        </datalist>
      </div>
      <div className="event-monitor__filter">
        <span className="event-monitor__filterLabel">{t("recovery.filter.target")}</span>
        <RumahlInput size="sm" value={target} onChange={(event) => setTarget(event.target.value)} placeholder={t("recovery.filter.targetHint")} aria-label={t("recovery.filter.target")} />
      </div>
      <Button type="submit" variant="primary" size="sm" className="event-monitor__apply">{t("recovery.filter.apply")}</Button>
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
                <td data-label={t("recovery.col.level")}><span className={`event-monitor__level is-${copy.level}`}>{t(`recovery.level.${copy.level}`)}</span></td>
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
        <div>
          <span className="event-monitor__detailsEyebrow">{t("recovery.details")}</span>
          <strong>{selectedCopy.title}</strong>
        </div>
        <Button type="button" size="sm" variant="secondary" onClick={() => setSelected(null)}>{t("emergency.close")}</Button>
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
    </div> : null}
    <div className="event-monitor__pager">
      <Button type="button" size="sm" variant="secondary" disabled={offset === 0 || loading} onClick={() => load(Math.max(0, offset - 100))}>{t("recovery.newer")}</Button>
      <Button type="button" size="sm" variant="secondary" disabled={next === null || loading} onClick={() => load(next ?? offset)}>{t("recovery.older")}</Button>
      <Button type="button" size="sm" variant="secondary" onClick={() => load(offset)} disabled={loading}>{t("recovery.refresh")}</Button>
      <Button type="button" size="sm" variant="secondary" disabled={events.length === 0} onClick={() => {
        const blob = new Blob([JSON.stringify(events, null, 2)], { type: "application/json" });
        const url = URL.createObjectURL(blob);
        const link = document.createElement("a");
        link.href = url;
        link.download = `rumahl-activity-${Date.now()}.json`;
        link.click();
        URL.revokeObjectURL(url);
      }}>{t("emergency.exportActivity")}</Button>
    </div>
  </div>;
}
