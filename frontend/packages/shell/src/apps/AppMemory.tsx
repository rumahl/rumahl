import { useEffect, useState } from "react";
import { RumahlInput } from "@rumahl/ui/components";
import { Button } from "../components/Button";
import { useI18n } from "../i18n";
import { isAdministrator } from "../pages/AdminSettings";
import { useShell } from "../shell/ShellContext";
import { AppActionError, fetchAppMemory, formatAppActionError, updateAppMemory, type AppMemory as MemoryInfo, type InstalledApp } from "./client";

const MIB = 1024 * 1024;

function formatMemory(bytes: number, locale: string, digits = 1): string {
  if (bytes >= 1024 * MIB) {
    return `${new Intl.NumberFormat(locale, { maximumFractionDigits: digits }).format(bytes / (1024 * MIB))} GiB`;
  }
  return `${new Intl.NumberFormat(locale, { maximumFractionDigits: 0 }).format(bytes / MIB)} MiB`;
}

/** Live cgroup v2 memory budget of a container app. */
export function AppMemory({ app }: { app: InstalledApp }) {
  const { live, snapshot } = useShell();
  const { t, locale } = useI18n();
  const admin = isAdministrator(snapshot.user.role);
  const [memory, setMemory] = useState<MemoryInfo | null>(null);
  const [draft, setDraft] = useState("");
  const [loading, setLoading] = useState(true);
  const [failed, setFailed] = useState(false);
  const [saving, setSaving] = useState(false);
  const [message, setMessage] = useState<{ tone: "success" | "error"; text: string } | null>(null);

  useEffect(() => {
    if (!live) return;
    const controller = new AbortController();
    setLoading(true);
    setFailed(false);
    setMemory(null);
    setMessage(null);
    fetchAppMemory(live.request, app, controller.signal)
      .then((value) => {
        if (controller.signal.aborted) return;
        setMemory(value);
        setDraft(String(Math.round(value.limitBytes / MIB)));
        setLoading(false);
      })
      .catch(() => {
        if (controller.signal.aborted) return;
        setFailed(true);
        setLoading(false);
      });
    return () => controller.abort();
  }, [live, app.id, app.installationId, app.version]);

  const apply = async (limitBytes: number | null) => {
    if (!live || !memory || saving || !admin) return;
    setSaving(true);
    setMessage(null);
    try {
      const next = await updateAppMemory(live.request, app, limitBytes, new AbortController().signal);
      setMemory(next);
      setDraft(String(Math.round(next.limitBytes / MIB)));
      setMessage({ tone: "success", text: t("appSettings.memorySaved") });
    } catch (failure) {
      setMessage({
        tone: "error",
        text: failure instanceof AppActionError
          ? formatAppActionError(t, failure)
          : t("appSettings.memoryFailed"),
      });
    } finally {
      setSaving(false);
    }
  };

  const submit = () => {
    if (!memory) return;
    const mib = Number(draft);
    const minimum = Math.ceil(memory.minimumBytes / MIB);
    const maximum = Math.floor(memory.maximumBytes / MIB);
    if (!Number.isFinite(mib) || !Number.isInteger(mib) || mib < minimum || mib > maximum) {
      setMessage({ tone: "error", text: t("appSettings.memoryInvalid", { min: minimum, max: maximum }) });
      return;
    }
    void apply(mib * MIB);
  };

  return <section className="app-memory" aria-labelledby="app-memory-title" data-app-id={app.id}>
    <h3 id="app-memory-title" className="section-title">{t("appSettings.memoryTitle")}</h3>
    <p className="settings-section-help">{t("appSettings.memoryHelp")}</p>
    <div className="settings-group">
      {failed
        ? <div className="setting"><div className="copy"><p role="alert">{t("appSettings.memoryUnavailable")}</p></div></div>
        : loading || !memory
          ? <div className="setting"><div className="copy"><p role="status">{t("appSettings.memoryLoading")}</p></div></div>
          : <>
              <div className="setting">
                <div className="copy">
                  <strong>{t("appSettings.memoryTitle")}</strong>
                  <p className="app-memory__usage">
                    {t("appSettings.memoryUsage", {
                      used: memory.usedBytes === null ? "—" : formatMemory(memory.usedBytes, locale),
                      limit: formatMemory(memory.limitBytes, locale),
                    })}
                  </p>
                  {memory.reservedBytes > 0
                    ? <p className="app-memory__reserve">{t("appSettings.memorySystemReserve", { reserve: formatMemory(memory.reservedBytes, locale) })}</p>
                    : null}
                </div>
                <div className="visual">
                  <span className="app-management__value">
                    {memory.configuredBytes === null
                      ? t("appSettings.memoryAutomatic")
                      : formatMemory(memory.configuredBytes, locale)}
                  </span>
                </div>
              </div>
              <div className="setting">
                <div className="copy">
                  <strong><label htmlFor="app-memory-limit">{t("appSettings.memoryLimitLabel")}</label></strong>
                  <p>{memory.configuredBytes === null
                    ? t("appSettings.memoryAutomaticHelp", { limit: formatMemory(memory.automaticBytes, locale) })
                    : `${formatMemory(memory.configuredBytes, locale)} (${t("appSettings.memoryCustom")})`}</p>
                  {!admin ? <p className="app-memory__note">{t("appSettings.memoryAdmin")}</p> : null}
                </div>
                <div className="visual app-memory__controls">
                  <RumahlInput id="app-memory-limit" type="number" inputMode="numeric"
                    min={Math.ceil(memory.minimumBytes / MIB)}
                    max={Math.floor(memory.maximumBytes / MIB)}
                    value={draft} disabled={!admin || saving}
                    onChange={(event) => { setDraft(event.target.value); setMessage(null); }} />
                  <Button size="sm" variant="primary" loading={saving} disabled={!admin || saving}
                    onClick={submit}>{t("appSettings.memoryApply")}</Button>
                  {memory.configuredBytes !== null
                    ? <Button size="sm" variant="secondary" disabled={!admin || saving}
                        onClick={() => void apply(null)}>{t("appSettings.memoryAutomatic")}</Button>
                    : null}
                </div>
              </div>
            </>}
    </div>
    {message ? <p className="app-memory__message settings-footnote" data-tone={message.tone} role={message.tone === "error" ? "alert" : "status"}>{message.text}</p> : null}
  </section>;
}
