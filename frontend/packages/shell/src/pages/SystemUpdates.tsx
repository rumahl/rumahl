import { useEffect, useState } from "react";
import { Button } from "@rumahl/ui/components";
import { useI18n } from "../i18n";
import { useShell } from "../shell/ShellContext";
import {
  checkSystemUpdates,
  downloadSystemUpdate,
  fetchSystemUpdates,
  installSystemUpdate,
  saveSystemUpdateSettings,
  type SystemUpdateChannel,
  type SystemUpdateStatus
} from "../apps/system-updates";

function percent(download: SystemUpdateStatus["download"]): number {
  if (!download || download.total <= 0) return 0;
  return Math.max(0, Math.min(100, Math.round((download.bytes / download.total) * 100)));
}

/**
 * System updates from the fixed release repository. Development builds report
 * `disabled` and show no controls; installing requires an administrator and
 * the image updater shipped by the release.
 */
export function SystemUpdatesPanel() {
  const { t } = useI18n();
  const { live } = useShell();
  const [state, setState] = useState<SystemUpdateStatus | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [mounted, setMounted] = useState(false);

  useEffect(() => setMounted(true), []);
  useEffect(() => {
    if (!live) return;
    let cancelled = false;
    const controller = new AbortController();
    const load = () => {
      fetchSystemUpdates(live.request, controller.signal)
        .then((value) => { if (!cancelled) setState(value); })
        .catch(() => { /* keep the last state */ });
    };
    load();
    const timer = window.setInterval(load, 5000);
    return () => {
      cancelled = true;
      controller.abort();
      window.clearInterval(timer);
    };
  }, [live]);

  if (!mounted || !live) return null;

  const run = async (action: () => Promise<SystemUpdateStatus | null>, onError?: string) => {
    setBusy(true);
    setError(null);
    try {
      const value = await action();
      if (value) setState(value);
    } catch (failure) {
      const message = failure instanceof Error ? failure.message : "";
      setError(message.endsWith("403") ? (onError ?? t("settings.system.installAdmin")) : t("settings.system.updateError"));
    } finally {
      setBusy(false);
    }
  };

  const disabled = state?.disabled ?? null;
  const update = state?.update ?? null;
  const download = state?.download ?? null;
  const ready = download?.ready === true && download.version === update?.version;
  // Applying an update needs the privileged A/B helper; downloads still work,
  // but an image without slots must not offer an install that cannot succeed.
  const slots = state?.system ?? null;
  const canInstall = slots?.ok === true;
  const downloading = download !== null && !download.ready && download.bytes >= 0;

  return <>
    <h3 className="section-title">{t("settings.system.updates")}</h3>
    <div className="settings-group">
      {disabled ? <div className="setting">
        <div className="copy">
          <strong>{t("settings.system.updatesDisabled")}</strong>
          <p>{t(disabled === "unsupported" ? "settings.system.updatesUnsupported" : "settings.system.updatesDisabledHelp")}</p>
        </div>
      </div> : <>
        <div className="setting setting--value">
          <div className="copy"><strong>{t("settings.system.installedSystem")}</strong><p>{state ? state.repository : t("settings.system.unavailable")}</p></div>
          <div className="visual"><code>{state?.installedVersion || t("settings.system.unavailable")}</code></div>
        </div>
        <div className="setting">
          <div className="copy"><strong>{t("settings.system.channel")}</strong><p>{t("settings.system.channelHelp")}</p></div>
          <div className="visual">
            <select
              aria-label={t("settings.system.channel")}
              value={state?.channel ?? "stable"}
              disabled={busy || !state}
              onChange={(event) => {
                const channel = event.target.value as SystemUpdateChannel;
                void run(() => saveSystemUpdateSettings(live.request, { channel, autoDownload: state?.autoDownload ?? false }, new AbortController().signal));
              }}
            >
              <option value="stable">{t("settings.system.channelStable")}</option>
              <option value="beta">{t("settings.system.channelBeta")}</option>
            </select>
          </div>
        </div>
        <div className="setting">
          <div className="copy"><strong>{t("settings.system.autoDownload")}</strong><p>{t("settings.system.autoDownloadHelp")}</p></div>
          <div className="visual">
            <input
              type="checkbox"
              role="switch"
              aria-label={t("settings.system.autoDownload")}
              checked={state?.autoDownload ?? false}
              disabled={busy || !state}
              onChange={(event) => {
                const autoDownload = event.target.checked;
                void run(() => saveSystemUpdateSettings(live.request, { channel: state?.channel ?? "stable", autoDownload }, new AbortController().signal));
              }}
            />
          </div>
        </div>
        <div className="setting">
          <div className="copy">
            <strong>{t("settings.system.checkUpdates")}</strong>
            <p>{state?.checking ? t("settings.system.checking") : state?.checkedAt ? t("settings.system.lastChecked", { time: new Date(state.checkedAt * 1000).toLocaleString() }) : t("settings.system.updatesHelp")}</p>
          </div>
          <div className="visual">
            <Button loading={Boolean(busy || state?.checking)} onClick={() => void run(() => checkSystemUpdates(live.request, new AbortController().signal))}>
              {t("settings.system.checkAction")}
            </Button>
          </div>
        </div>
        {error ? <div className="setting"><div className="copy"><p className="settings-footnote" role="alert">{error}</p></div></div> : null}
        {state?.error && !error ? <div className="setting"><div className="copy"><p className="settings-footnote" role="alert">{state.error}</p></div></div> : null}
        {update ? <div className="setting">
          <div className="copy">
            <strong>{ready ? t("settings.system.updateReady", { version: update.version }) : t("settings.system.updateAvailable", { version: update.version })}</strong>
            <p>{downloading ? t("settings.system.downloading", { percent: percent(download) }) : update.notes ? update.notes.slice(0, 280) : t("settings.system.updateNotes")}</p>
          </div>
          <div className="visual store-source-actions">
            {!ready ? <Button
              loading={Boolean(busy || downloading)}
              disabled={Boolean(state?.installing)}
              onClick={() => void run(() => downloadSystemUpdate(live.request, new AbortController().signal))}
            >{downloading ? `${percent(download)}%` : t("settings.system.downloadUpdate")}</Button> : null}
            <Button
              variant="primary"
              loading={Boolean(busy || state?.installing)}
              disabled={!ready || !canInstall}
              onClick={() => void run(() => installSystemUpdate(live.request, new AbortController().signal))}
            >{t("settings.system.installUpdate")}</Button>
          </div>
        </div> : state && !state.checking && state.checkedAt ? <div className="setting">
          <div className="copy"><strong>{t("settings.system.upToDate")}</strong></div>
        </div> : null}
      </>}
    </div>
  </>;
}
