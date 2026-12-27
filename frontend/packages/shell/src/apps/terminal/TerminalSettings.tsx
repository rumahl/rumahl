import { useId } from "react";
import {
  GroupContainer,
  GroupRow,
  RumahlColorPicker,
  RumahlRange,
  RumahlSelect,
  RumahlSwitch,
} from "@rumahl/ui/components";
import { SettingsReset } from "../../components/SettingsReset";
import { ShieldIcon } from "../../icons";
import { useI18n } from "../../i18n";
import { ShellLink } from "../../routing/ShellLink";
import {
  saveTerminalPreferences,
  terminalDefaultPreferences,
  terminalThemePresets,
  useTerminalPreferences,
  type TerminalGlassBackend,
  type TerminalThemeId,
} from "./terminal-preferences";

export function TerminalSettings() {
  const { t } = useI18n();
  const preferences = useTerminalPreferences();
  const cursorId = useId();
  const glowId = useId();
  const glassId = useId();
  const defaults = terminalDefaultPreferences;
  const atDefaults =
    preferences.fontSize === defaults.fontSize &&
    preferences.cursorBlink === defaults.cursorBlink &&
    preferences.scrollback === defaults.scrollback &&
    preferences.theme === defaults.theme &&
    preferences.background === defaults.background &&
    preferences.foreground === defaults.foreground &&
    preferences.accent === defaults.accent &&
    preferences.backgroundGlow === defaults.backgroundGlow &&
    preferences.glass === defaults.glass &&
    preferences.glassBackend === defaults.glassBackend &&
    preferences.opacity === defaults.opacity &&
    preferences.blur === defaults.blur;
  const themeOptions = [
    ...terminalThemePresets.map(preset => ({ value: preset.id, label: t(`terminal.theme.${preset.id}`) })),
    { value: "custom", label: t("terminal.theme.custom") },
  ];

  function chooseTheme(value: string) {
    if (value === "custom") {
      saveTerminalPreferences({ theme: "custom" });
      return;
    }
    const preset = terminalThemePresets.find(item => item.id === value);
    if (!preset) return;
    saveTerminalPreferences({
      theme: preset.id as TerminalThemeId,
      background: preset.background,
      foreground: preset.foreground,
      accent: preset.accent,
    });
  }

  return <div className="terminal-settings">
    <h3 className="section-title">{t("terminal.appearance")}</h3>
    <GroupContainer>
      <GroupRow title={t("terminal.theme")} description={t("terminal.themeHelp")}>
        <RumahlSelect label={t("terminal.theme")} value={preferences.theme}
          onChange={chooseTheme} options={themeOptions} />
      </GroupRow>
      <GroupRow title={t("terminal.background")} description={t("terminal.backgroundHelp")}>
        <div className="terminal-color">
          <RumahlColorPicker label={t("terminal.background")} value={preferences.background}
            onChange={color => saveTerminalPreferences({ theme: "custom", background: color })} />
        </div>
      </GroupRow>
      <GroupRow title={t("terminal.foreground")} description={t("terminal.foregroundHelp")}>
        <div className="terminal-color">
          <RumahlColorPicker label={t("terminal.foreground")} value={preferences.foreground}
            onChange={color => saveTerminalPreferences({ theme: "custom", foreground: color })} />
        </div>
      </GroupRow>
      <GroupRow title={t("terminal.accent")} description={t("terminal.accentHelp")}>
        <div className="terminal-color">
          <RumahlColorPicker label={t("terminal.accent")} value={preferences.accent}
            onChange={color => saveTerminalPreferences({ theme: "custom", accent: color })} />
        </div>
      </GroupRow>
      <GroupRow title={t("terminal.backgroundGlow")} description={t("terminal.backgroundGlowHelp")} controlId={glowId}>
        <RumahlSwitch id={glowId} checked={preferences.backgroundGlow}
          onChange={event => saveTerminalPreferences({ backgroundGlow: event.target.checked })} />
      </GroupRow>
    </GroupContainer>

    <h3 className="section-title">{t("terminal.glass")}</h3>
    <GroupContainer>
      <GroupRow title={t("terminal.glass")} description={t("terminal.glassHelp")} controlId={glassId}>
        <RumahlSwitch id={glassId} checked={preferences.glass}
          onChange={event => saveTerminalPreferences({ glass: event.target.checked })} />
      </GroupRow>
      <GroupRow title={t("terminal.glassBackend")} description={t("terminal.glassBackendHelp")}>
        <RumahlSelect label={t("terminal.glassBackend")} value={preferences.glassBackend} disabled={!preferences.glass}
          onChange={value => {
            if (value === "os" || value === "webgl" || value === "svg" || value === "css") {
              saveTerminalPreferences({ glassBackend: value as TerminalGlassBackend });
            }
          }}
          options={(["os", "webgl", "svg", "css"] as const).map(value => ({
            value, label: t(`terminal.glassBackend.${value}`),
          }))} />
      </GroupRow>
      <GroupRow title={t("terminal.opacity")} description={t("terminal.opacityHelp")}>
        <RumahlRange className="terminal-range" label={t("terminal.opacity")}
          min={25} max={100} step={5} value={Math.round(preferences.opacity * 100)}
          disabled={!preferences.glass}
          onChange={event => saveTerminalPreferences({ opacity: Number(event.target.value) / 100 })} />
      </GroupRow>
      <GroupRow title={t("terminal.blur")} description={t("terminal.blurHelp")}>
        <RumahlRange className="terminal-range" label={t("terminal.blur")}
          min={0} max={40} step={2} value={preferences.blur}
          disabled={!preferences.glass}
          onChange={event => saveTerminalPreferences({ blur: Number(event.target.value) })} />
      </GroupRow>
    </GroupContainer>

    <h3 className="section-title">{t("terminal.text")}</h3>
    <GroupContainer>
      <GroupRow title={t("terminal.fontSize")}>
        <RumahlSelect label={t("terminal.fontSize")} value={String(preferences.fontSize)}
          onChange={value => saveTerminalPreferences({ fontSize: Number(value) })}
          options={[10, 12, 14, 16, 18, 20, 22, 24].map(size => ({ value: String(size), label: `${size} px` }))} />
      </GroupRow>
      <GroupRow title={t("terminal.cursorBlink")} controlId={cursorId}>
        <RumahlSwitch id={cursorId} checked={preferences.cursorBlink}
          onChange={event => saveTerminalPreferences({ cursorBlink: event.target.checked })} />
      </GroupRow>
      <GroupRow title={t("terminal.scrollback")}>
        <RumahlSelect label={t("terminal.scrollback")} value={String(preferences.scrollback)}
          onChange={value => saveTerminalPreferences({ scrollback: Number(value) })}
          options={[1000, 3000, 10000].map(lines => ({ value: String(lines), label: String(lines) }))} />
      </GroupRow>
      <SettingsReset label={t("terminal.resetAppearance")} description={t("terminal.resetAppearanceHelp")}
        disabled={atDefaults} onReset={() => saveTerminalPreferences({ ...terminalDefaultPreferences })} />
    </GroupContainer>

    <GroupContainer className="settings-group settings-nav terminal-settings__links">
      <ShellLink className="settings-nav__row rumahl-group__link" to="/settings/os">
        <span className="settings-nav__icon rumahl-group__link-icon" aria-hidden="true"><ShieldIcon /></span>
        <span className="settings-nav__text rumahl-group__link-text">
          <strong>{t("osMode.title")}</strong>
          <small>{t("terminal.settingsLinkHelp")}</small>
        </span>
        <span className="settings-nav__chevron" aria-hidden="true">›</span>
      </ShellLink>
    </GroupContainer>
  </div>;
}
