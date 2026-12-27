import { useEffect, useId, useState } from "react";
import { Button } from "../components/Button";
import { LoadingStatus } from "../components/LoadingStatus";
import { useI18n } from "../i18n";
import { useShell } from "../shell/ShellContext";
import {
  fetchAppEnvironment,
  formatAppActionError,
  updateAppEnvironment,
  type AppEnvironmentVariable,
  type InstalledApp,
} from "./client";

const ENV_NAME = /^[A-Za-z_][A-Za-z0-9_]{0,127}$/;

interface DraftRow extends AppEnvironmentVariable {
  key: number;
}

let nextRowKey = 1;
function toRow(entry: AppEnvironmentVariable): DraftRow {
  return { ...entry, key: nextRowKey++ };
}

/** Editable custom container environment for a single installation. Custom
 * entries are merged over the signed manifest environment (and over
 * app-defined variables) when the container is created. */
export function AppEnvironmentEditor({ app }: { app: InstalledApp }) {
  const { live } = useShell();
  const { t } = useI18n();
  const headingId = useId();
  const [rows, setRows] = useState<DraftRow[] | null>(null);
  const [failed, setFailed] = useState(false);
  const [saving, setSaving] = useState(false);
  const [message, setMessage] = useState<{ tone: "success" | "error"; text: string } | null>(null);

  useEffect(() => {
    if (!live) return;
    const controller = new AbortController();
    setRows(null);
    setFailed(false);
    setMessage(null);
    fetchAppEnvironment(live.request, app, controller.signal)
      .then((value) => {
        if (controller.signal.aborted) return;
        setRows(value.entries.map(toRow));
      })
      .catch(() => { if (!controller.signal.aborted) setFailed(true); });
    return () => controller.abort();
  }, [live, app.id, app.installationId, app.version]);

  if (app.runtime !== "container") return null;

  const updateRow = (key: number, field: "name" | "value", value: string) => {
    setMessage(null);
    setRows((current) => current?.map((row) => row.key === key ? { ...row, [field]: value } : row) ?? null);
  };

  const removeRow = (key: number) => {
    setMessage(null);
    setRows((current) => current?.filter((row) => row.key !== key) ?? null);
  };

  const addRow = () => {
    setMessage(null);
    setRows((current) => [...(current ?? []), toRow({ name: "", value: "" })]);
  };

  const save = async () => {
    if (!live || !rows || saving) return;
    const entries: AppEnvironmentVariable[] = [];
    const names = new Set<string>();
    for (const row of rows) {
      const name = row.name.trim();
      if (!name) {
        if (!row.value) continue;
        setMessage({ tone: "error", text: t("appEnvironment.nameRequired") });
        return;
      }
      if (!ENV_NAME.test(name)) {
        setMessage({ tone: "error", text: t("appEnvironment.invalidName", { name }) });
        return;
      }
      if (names.has(name)) {
        setMessage({ tone: "error", text: t("appEnvironment.duplicateName", { name }) });
        return;
      }
      // eslint-disable-next-line no-control-regex -- environment values cannot contain NUL or newlines
      if (row.value.length > 4096 || /[\u0000\r\n]/.test(row.value)) {
        setMessage({ tone: "error", text: t("appEnvironment.invalidValue", { name }) });
        return;
      }
      names.add(name);
      entries.push({ name, value: row.value });
    }
    setSaving(true);
    setMessage(null);
    try {
      const next = await updateAppEnvironment(live.request, app, entries, new AbortController().signal);
      setRows(next.entries.map(toRow));
      setMessage({
        tone: "success",
        text: next.restarted ? t("appEnvironment.savedRestarted") : t("appEnvironment.saved"),
      });
    } catch (failure) {
      setMessage({
        tone: "error",
        text: failure instanceof Error && "code" in failure
          ? formatAppActionError(t, failure)
          : t("appEnvironment.saveFailed"),
      });
    } finally {
      setSaving(false);
    }
  };

  return <section aria-labelledby={headingId} data-app-id={app.id}>
    <h3 id={headingId} className="section-title">{t("appEnvironment.title")}</h3>
    <p className="settings-section-help">{t("appEnvironment.help")}</p>
    <div className="settings-group app-env-list">
      {failed
        ? <div className="setting"><div className="copy"><p role="alert">{t("appEnvironment.unavailable")}</p></div></div>
        : !rows
          ? <div className="setting"><div className="copy"><LoadingStatus className="loading-status--inline" label={t("apps.loading")} /></div></div>
          : rows.length === 0
            ? <div className="setting">
                <div className="copy">
                  <strong>{t("appEnvironment.emptyTitle")}</strong>
                  <p>{t("appEnvironment.empty")}</p>
                </div>
                <div className="visual">
                  <Button size="sm" variant="secondary" type="button" disabled={saving} onClick={addRow}>
                    {t("appEnvironment.add")}
                  </Button>
                </div>
              </div>
            : rows.map((row, index) => {
                const inputBase = `${headingId}-env-${row.key}`;
                return <div className="setting app-env-row" key={row.key} data-env-row={index}>
                  <div className="copy app-env-row__fields">
                    <label htmlFor={`${inputBase}-name`}>
                      <span>{t("appEnvironment.name")}</span>
                      <input
                        id={`${inputBase}-name`}
                        type="text"
                        className="app-env-input app-env-input--name"
                        value={row.name}
                        placeholder="TS_AUTHKEY"
                        autoComplete="off"
                        autoCapitalize="off"
                        spellCheck={false}
                        onChange={(event) => updateRow(row.key, "name", event.target.value)}
                      />
                    </label>
                    <label htmlFor={`${inputBase}-value`}>
                      <span>{t("appEnvironment.value")}</span>
                      <input
                        id={`${inputBase}-value`}
                        type="text"
                        className="app-env-input"
                        value={row.value}
                        placeholder={t("appEnvironment.valuePlaceholder")}
                        autoComplete="off"
                        autoCapitalize="off"
                        spellCheck={false}
                        onChange={(event) => updateRow(row.key, "value", event.target.value)}
                      />
                    </label>
                  </div>
                  <div className="visual">
                    <Button
                      size="sm"
                      variant="ghost"
                      type="button"
                      aria-label={t("appEnvironment.remove", { name: row.name || t("appEnvironment.row", { index: index + 1 }) })}
                      onClick={() => removeRow(row.key)}
                    >{t("appEnvironment.removeAction")}</Button>
                  </div>
                </div>;
              })}
    </div>
    <p className="settings-footnote">{t("appEnvironment.priorityHint")}</p>
    <div className="app-settings__actions app-environment__actions">
      {rows && rows.length > 0
        ? <Button size="sm" variant="secondary" type="button" disabled={saving} onClick={addRow}>
            {t("appEnvironment.add")}
          </Button>
        : null}
      <Button size="sm" variant="primary" type="button" loading={saving} disabled={saving || !rows || failed} onClick={() => void save()}>
        {saving ? t("appSettings.saving") : t("appEnvironment.save")}
      </Button>
      {message ? <p className="app-config__status" data-tone={message.tone} role={message.tone === "error" ? "alert" : "status"}>{message.text}</p> : null}
    </div>
  </section>;
}
