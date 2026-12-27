import { useEffect, useState } from "react";
import { GroupContainer, GroupRow, RumahlModal } from "@rumahl/ui/components";
import { useI18n } from "../i18n";
import "./event-diagnosis.css";

export interface DiagnosticEntry {
  id: string;
  at: number | null;
  source: string;
  message: string;
}

export interface DiagnosisContext {
  entries: readonly DiagnosticEntry[];
  partial?: boolean;
}

export function EventDiagnosis({ onClose, event, reason, trigger, advice, facts, context, loadContext }: {
  onClose: () => void;
  event: DiagnosticEntry;
  reason?: string | null;
  trigger?: string | null;
  advice?: string | null;
  facts?: readonly { label: string; value: string }[];
  context?: DiagnosisContext;
  loadContext?: (signal: AbortSignal) => Promise<DiagnosisContext>;
}) {
  const { t, locale } = useI18n();
  const [remote, setRemote] = useState<DiagnosisContext | null>(null);
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    if (!loadContext) return;
    const controller = new AbortController();
    void loadContext(AbortSignal.any([controller.signal, AbortSignal.timeout(10_000)]))
      .then((result) => { if (!controller.signal.aborted) setRemote(result); })
      .catch(() => { if (!controller.signal.aborted) setFailed(true); });
    return () => controller.abort();
  }, [loadContext]);

  const formatTime = (at: number | null) => at === null ? "—" : new Intl.DateTimeFormat(locale, {
    dateStyle: "short", timeStyle: "medium",
  }).format(at);
  const related = remote ?? context;
  const entries = related?.entries.filter(({ id }) => id !== event.id) ?? [];
  const timeline = [...entries, event].sort((a, b) => (a.at ?? 0) - (b.at ?? 0));

  return <RumahlModal open application={t("nav.activity")} title={t("eventDiagnosis.title")} onClose={onClose} closeLabel={t("emergency.close")}>
    <div className="event-diagnosis">
      <GroupContainer>
        <GroupRow title={t("eventDiagnosis.happened")} description={event.message.split("\n", 1)[0] || t("activityLogs.omitted")} />
        <GroupRow title={t("eventDiagnosis.reason")} description={reason ?? t("eventDiagnosis.unknownReason")} />
        <GroupRow title={t("eventDiagnosis.trigger")} description={trigger ?? t("eventDiagnosis.unknownTrigger")} />
        {advice ? <GroupRow title={t("recovery.advice")} description={advice} /> : null}
      </GroupContainer>
      <section>
        <h3>{t("eventDiagnosis.timeline")}</h3>
        <p>{t("eventDiagnosis.contextHint")}</p>
        {loadContext && !remote && !failed ? <p role="status">{t("activityLogs.loading")}</p> : null}
        {failed ? <p role="status">{t("eventDiagnosis.contextUnavailable")}</p> : null}
        {related?.partial ? <p role="status">{t("activityLogs.partial")}</p> : null}
        {timeline.length > 1 ? <ol>{timeline.map((item) => <li key={item.id} aria-current={item.id === event.id ? "true" : undefined}>
          <div><time>{formatTime(item.at)}</time><strong>{item.source}</strong>{item.id === event.id ? <span>{t("eventDiagnosis.selected")}</span> : null}</div>
          <p>{item.message}</p>
        </li>)}</ol> : !loadContext || remote || failed ? <p>{t("eventDiagnosis.noContext")}</p> : null}
      </section>
      <details>
        <summary>{t("eventDiagnosis.raw")}</summary>
        <dl>
          <dt>{t("recovery.col.time")}</dt><dd>{formatTime(event.at)}</dd>
          <dt>{t("recovery.col.source")}</dt><dd>{event.source}</dd>
          {facts?.map(({ label, value }) => <div key={label}><dt>{label}</dt><dd>{value}</dd></div>)}
        </dl>
        <pre>{event.message}</pre>
      </details>
    </div>
  </RumahlModal>;
}
