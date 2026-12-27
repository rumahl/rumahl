import { GroupContainer, GroupRow, RumahlInput, RumahlSwitch } from "@rumahl/ui/components";
import { useEffect, useId, useState } from "react";
import { SettingsHeading } from "../components/SettingsHeading";
import { Button } from "../components/Button";
import { CheckIcon, ShieldIcon, SlidersIcon, TerminalIcon } from "../icons";
import { useI18n } from "../i18n";
import { useOsMode } from "../preferences/OsMode";
import { useFriendlyFolderNames } from "../preferences/friendly-folder-names";
import type { OsMode } from "../preferences/client";

const MODES: readonly OsMode[] = ["guided", "advanced", "developer"];
const MODE_ICONS: Record<OsMode, typeof ShieldIcon> = {
  guided: ShieldIcon,
  advanced: SlidersIcon,
  developer: TerminalIcon,
};

/** Guided/advanced/developer switch. Raising the mode asks for the password. */
export function OsModeSettings() {
  const { t } = useI18n();
  const { mode, deviceMode, keepTerminal, setKeepTerminal, change, saving, error, ready } = useOsMode();
  const [friendlyNames, setFriendlyNames] = useFriendlyFolderNames();
  const ids = useId();
  const [selected, setSelected] = useState<OsMode>(mode);
  const [password, setPassword] = useState("");
  const [terminalError, setTerminalError] = useState(false);
  const [terminalSaving, setTerminalSaving] = useState(false);
  const [deviceOverride, setDeviceOverride] = useState(false);
  const [saved, setSaved] = useState(false);
  useEffect(() => { setSelected(mode); }, [mode]);

  const requiresPassword = selected !== "guided";
  const useDeviceOverride = deviceOverride && (mode === "developer" || deviceMode !== null);
  const needsPassword = requiresPassword && (selected !== mode || useDeviceOverride);
  const apply = async () => {
    setSaved(false);
    const ok = await change(useDeviceOverride ? "device" : "user", selected, requiresPassword ? password : undefined);
    if (ok) { setPassword(""); setSaved(true); }
  };

  return <section className="display-settings os-mode-settings">
    <SettingsHeading title={t("osMode.title")} help={t("osMode.titleHelp")} back="/settings" />

    <h3 className="section-title">{t("osMode.current")}</h3>
    <div className="os-mode-cards" role="radiogroup" aria-label={t("osMode.current")}>
      {MODES.map((candidate) => {
        const Icon = MODE_ICONS[candidate];
        const selectedCard = selected === candidate;
        const active = mode === candidate;
        return <label key={candidate} className="os-mode-card" data-selected={selectedCard || undefined} data-current={active || undefined}>
          <input className="os-mode-card__input" type="radio" name={`${ids}-os-mode`} value={candidate}
            checked={selectedCard} onChange={() => setSelected(candidate)} aria-label={t(`osMode.${candidate}`)} />
          <span className="os-mode-card__top">
            <span className="os-mode-card__icon" aria-hidden="true"><Icon /></span>
            <span className="os-mode-card__badges">
              {active ? <span className="os-mode-card__badge">{t("osMode.active")}</span> : null}
              <span className="os-mode-card__radio" aria-hidden="true"><CheckIcon /></span>
            </span>
          </span>
          <strong className="os-mode-card__name">{t(`osMode.${candidate}`)}</strong>
          <p className="os-mode-card__desc">{t(`osMode.${candidate}Help`)}</p>
        </label>;
      })}
    </div>

    {needsPassword ? <div className="os-mode-unlock">
      <div className="os-mode-unlock__copy">
        <strong>{t("osMode.password")}</strong>
        <p>{t("osMode.passwordHelp")}</p>
      </div>
      <RumahlInput type="password" aria-label={t("osMode.password")} value={password} autoComplete="current-password"
        placeholder={t("osMode.password")} onChange={(event) => setPassword(event.target.value)} />
    </div> : null}

    <div className="os-mode-apply">
      <p className="os-mode-apply__status" role={error ? "alert" : "status"}
        data-tone={error ? "error" : saved ? "success" : undefined}>
        {saved ? t("osMode.saved") : error ? t(`osMode.error.${error}`) : t("osMode.applyHelp")}
      </p>
      <Button variant="primary" disabled={!ready || saving || (useDeviceOverride ? selected === deviceMode : selected === mode) || (requiresPassword && password.length === 0)}
        onClick={() => void apply()}>{t("osMode.apply")}</Button>
    </div>

    {mode === "developer" || deviceMode !== null || keepTerminal ? <>
      <h3 className="section-title">{t("terminal.settings")}</h3>
      <GroupContainer>
        {mode === "developer" || keepTerminal ? <GroupRow title={t("terminal.keep")} description={t("terminal.keepHelp")} controlId={`${ids}-keep-terminal`}>
          <RumahlSwitch id={`${ids}-keep-terminal`} aria-label={t("terminal.keep")} checked={keepTerminal} disabled={terminalSaving}
            onChange={async event => {
              const enabled = event.target.checked;
              setTerminalSaving(true);
              setTerminalError(!await setKeepTerminal(enabled));
              setTerminalSaving(false);
            }} />
        </GroupRow> : null}
        {mode === "developer" ? <GroupRow title={t("osMode.friendlyFolderNames")} description={t("osMode.friendlyFolderNamesHelp")} controlId={`${ids}-friendly-folders`}>
          <RumahlSwitch id={`${ids}-friendly-folders`} aria-label={t("osMode.friendlyFolderNames")} checked={friendlyNames}
            onChange={event => setFriendlyNames(event.target.checked)} />
        </GroupRow> : null}
        {mode === "developer" || deviceMode !== null ? <GroupRow title={t("terminal.override")} description={t("terminal.overrideHelp")} controlId={`${ids}-override`}>
          <RumahlSwitch id={`${ids}-override`} aria-label={t("terminal.override")} checked={useDeviceOverride}
            onChange={event => setDeviceOverride(event.target.checked)} />
        </GroupRow> : null}
        {deviceMode !== null ? <GroupRow title={t(`osMode.${deviceMode}`)} description={t("terminal.overrideActive")}>
          <Button disabled={saving} onClick={async () => {
            setSaved(await change("device", null));
            setDeviceOverride(false);
            setPassword("");
          }}>{t("terminal.overrideReset")}</Button>
        </GroupRow> : null}
      </GroupContainer>
      {terminalError ? <p className="os-mode-error" role="alert">{t("terminal.settingsError")}</p> : null}
    </> : null}
  </section>;
}
