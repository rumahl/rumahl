import { useEffect, useId, useState } from "react";
import { useTheme } from "@rumahl/ui";
import { GroupContainer, GroupRow, RumahlSwitch } from "@rumahl/ui/components";
import { Button } from "../components/Button";
import { SettingsHeading } from "../components/SettingsHeading";
import { SettingsReset } from "../components/SettingsReset";
import { useI18n } from "../i18n";
import { setAccessibilityPreference, useAccessibilityPreferences } from "../preferences/accessibility";
import { useThemeTuning } from "../preferences/theme-tuning";
import { usePrefersReducedMotion } from "../shell/use-reduced-motion";

export function AccessibilitySettings() {
  const { t, locale } = useI18n();
  const { tokens } = useTheme();
  const preferences = useAccessibilityPreferences();
  const systemReduced = usePrefersReducedMotion();
  const id = useId();
  const { tuning, setFontScale, setTransparency, setAnimations, setWallpaperMotion, resetGroup, ready, saving, error } = useThemeTuning();
  const performance = tuning.performanceMode === true || tuning.ultraPerformance === true;
  const reducedTransparency = performance || Number(tokens["material.opacity"]) >= 1 || Number(tokens["material.morphism"]) <= 0;
  const locked = !ready || saving;
  const percent = Math.round((Number(tokens["typography.scale"]) || 1) * 100);
  const [size, setSize] = useState(percent);
  useEffect(() => { setSize(percent); }, [percent]);
  const formatPercent = (amount: number) => new Intl.NumberFormat(locale, { style: "percent" }).format(amount / 100);
  const localOptions = ["strongFocus", "underlineLinks"] as const;

  return <section className="display-settings accessibility-settings">
    <SettingsHeading title={t("settings.accessibility")} help={t("settings.accessibilityHelp")} back="/settings" />
    <h2 className="section-title">{t("settings.accessibility.readability")}</h2>
    <GroupContainer>
      <GroupRow title={t("settings.accessibility.textSize")} description={t("settings.accessibility.textSizeHelp")} controlId={`${id}-size`}>
        <form className="accessibility-size" onSubmit={(event) => {
          event.preventDefault();
          if (!locked && size !== percent) setFontScale(size / 100);
        }}>
          <input id={`${id}-size`} type="range" min={75} max={200} step={1} value={size}
            aria-label={t("settings.accessibility.textSize")} aria-valuetext={formatPercent(size)}
            disabled={locked} onChange={(event) => setSize(event.currentTarget.valueAsNumber)} />
          <output htmlFor={`${id}-size`}>{formatPercent(size)}</output>
          <Button type="submit" size="sm" disabled={locked || size === percent}>{t("settings.system.apply")}</Button>
        </form>
      </GroupRow>
      <div className="accessibility-preview">
        <span>{t("settings.accessibility.preview")}</span>
        <p style={{ fontSize: `${size / 100}rem` }}>{t("settings.accessibility.previewSample")}</p>
      </div>
      <GroupRow title={t("settings.accessibility.strongText")} description={t("settings.accessibility.strongTextHelp")} controlId={`${id}-strongText`}>
        <RumahlSwitch id={`${id}-strongText`} checked={preferences.strongText}
          onChange={(event) => setAccessibilityPreference("strongText", event.currentTarget.checked)} />
      </GroupRow>
      <GroupRow title={t("settings.accessibility.reduceTransparency")} description={t("settings.accessibility.reduceTransparencyHelp")} controlId={`${id}-transparency`}>
        <RumahlSwitch id={`${id}-transparency`} checked={reducedTransparency} disabled={locked || performance}
          onChange={(event) => setTransparency(!event.currentTarget.checked)} />
      </GroupRow>
    </GroupContainer>

    <h2 className="section-title">{t("settings.accessibility.navigation")}</h2>
    <GroupContainer>
      {localOptions.map((option) => <GroupRow key={option} title={t(`settings.accessibility.${option}`)}
        description={t(`settings.accessibility.${option}Help`)} controlId={`${id}-${option}`}>
        <RumahlSwitch id={`${id}-${option}`} checked={preferences[option]}
          onChange={(event) => setAccessibilityPreference(option, event.currentTarget.checked)} />
      </GroupRow>)}
    </GroupContainer>
    <p className="settings-footnote">{t("settings.accessibility.browserOnly")}</p>

    <h2 className="section-title">{t("settings.motion")}</h2>
    <GroupContainer>
      <GroupRow title={t("settings.accessibility.reduceMotion")}
        description={t(systemReduced ? "settings.accessibility.systemMotion" : "settings.accessibility.reduceMotionHelp")}
        controlId={`${id}-motion`}>
        <RumahlSwitch id={`${id}-motion`} checked={systemReduced || performance || tuning.animations === false}
          disabled={locked || performance || systemReduced} onChange={(event) => setAnimations(!event.currentTarget.checked)} />
      </GroupRow>
      <GroupRow title={t("settings.accessibility.stillBackground")}
        description={t("settings.accessibility.stillBackgroundHelp")} controlId={`${id}-background`}>
        <RumahlSwitch id={`${id}-background`} checked={tuning.wallpaperMotion === false || systemReduced || performance}
          disabled={locked || performance || systemReduced} onChange={(event) => setWallpaperMotion(!event.currentTarget.checked)} />
      </GroupRow>
      <SettingsReset label={t("settings.resetGroup")} description={t("settings.resetGroupHelp")}
        disabled={locked || (tuning.animations !== false && tuning.wallpaperMotion !== false)} onReset={() => resetGroup("motion")} />
    </GroupContainer>
    {performance ? <p className="settings-footnote">{t("settings.accessibility.performance")}</p> : null}
    {error ? <p className="settings-footnote" role="alert">{t("admin.error.save")}</p> : null}
  </section>;
}
