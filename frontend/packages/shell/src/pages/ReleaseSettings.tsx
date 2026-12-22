import { GroupContainer, GroupRow, RumahlSelect, RumahlSwitch } from "@rumahl/ui/components";
import { useId, useState } from "react";
import { saveSystemUpdateSettings, type SystemUpdateChannel } from "../apps/system-updates";
import { Button } from "../components/Button";
import { SettingsHeading } from "../components/SettingsHeading";
import { useI18n } from "../i18n";
import { ShellLink } from "../routing/ShellLink";
import { useShell } from "../shell/ShellContext";
import { systemUpdateInProgress, useSystemUpdateStatus } from "./system-update-status";

interface ReleasePreferences {
  channel: SystemUpdateChannel;
  autoDownload: boolean;
  sequential: boolean;
}

export function ReleaseSettings() {
  const { t } = useI18n();
  const { live } = useShell();
  const [saving, setSaving] = useState(false);
  const [result, setResult] = useState<"saved" | "saveFailed" | null>(null);
  const [draft, setDraft] = useState<ReleasePreferences | null>(null);
  const { status, failed, accept } = useSystemUpdateStatus(live?.request, saving);
  const id = useId();
  const draftValues = draft ?? status;
  const active = systemUpdateInProgress(status);
  const locked = !status || Boolean(status.disabled) || failed || active || saving;
  const dirty = Boolean(draft && status &&
    (draft.channel !== status.channel || draft.autoDownload !== status.autoDownload || draft.sequential !== status.sequential));

  const save = async () => {
    if (!live || !draft || locked || !dirty) return;
    setSaving(true);
    setResult(null);
    try {
      const value = await saveSystemUpdateSettings(live.request, draft, new AbortController().signal);
      if (!value) throw new Error("Missing release settings");
      accept(value);
      setDraft(null);
      setResult("saved");
    } catch {
      setResult("saveFailed");
    } finally {
      setSaving(false);
    }
  };

  return <section className="display-settings releases-settings">
    <SettingsHeading title={t("updates.releaseSettings")} help={t("updates.releaseSettingsHelp")} back="/settings/system" />
    {draftValues ? <GroupContainer>
      <GroupRow title={t("updates.systemChannel")} description={t("updates.systemChannelHelp")}>
        <RumahlSelect label={t("updates.systemChannel")} value={draftValues.channel} disabled={locked}
          options={[
            { value: "stable", label: t("updates.channelStable") },
            { value: "beta", label: t("updates.channelBeta") },
          ]}
          onChange={(value) => {
            if (value !== "stable" && value !== "beta") return;
            setDraft({ channel: value, autoDownload: draftValues.autoDownload, sequential: draftValues.sequential });
            setResult(null);
          }} />
      </GroupRow>
      <GroupRow title={t("updates.autoDownload")} description={t("updates.autoDownloadHelp")} controlId={`${id}-download`}>
        <RumahlSwitch id={`${id}-download`} checked={draftValues.autoDownload} disabled={locked || draftValues.channel === "beta"}
          onChange={(event) => {
            setDraft({ channel: draftValues.channel, autoDownload: event.currentTarget.checked, sequential: draftValues.sequential });
            setResult(null);
          }} />
      </GroupRow>
      <GroupRow title={t("updates.sequential")} description={t("updates.sequentialHelp")} controlId={`${id}-sequence`}>
        <RumahlSwitch id={`${id}-sequence`} checked={draftValues.sequential} disabled={locked}
          onChange={(event) => {
            setDraft({ channel: draftValues.channel, autoDownload: draftValues.autoDownload, sequential: event.currentTarget.checked });
            setResult(null);
          }} />
      </GroupRow>
    </GroupContainer> : null}
    <p className="settings-footnote" role="status">{failed ? t("updates.systemUnavailable")
      : status?.disabled === "development" ? t("updates.systemDevHelp")
      : status?.disabled ? t("updates.systemUnsupportedHelp")
      : active ? t("updates.releaseSettingsBusy")
      : !status ? t("updates.loading")
      : result === "saved" ? t("updates.settingsSaved") : ""}</p>
    {result === "saveFailed" ? <p className="settings-footnote" role="alert">{t("updates.systemError")}</p> : null}
    <div className="updates-section-actions">
      <Button size="sm" variant="primary" loading={saving} disabled={locked || !dirty} onClick={() => void save()}>{t("settings.system.apply")}</Button>
      <ShellLink className="btn btn--secondary btn--sm" to="/settings/updates">{t("settings.updates")}</ShellLink>
    </div>
  </section>;
}
