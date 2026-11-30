import { useEffect, useState, type ReactNode } from "react";
import { useTheme } from "@rumahl/ui";
import { ArrowLeftIcon, BoltIcon, LockIcon, MoonIcon, PowerIcon, PulseIcon, RefreshIcon, SettingsIcon, SparkIcon, WindowStackIcon } from "../icons";
import { useI18n } from "../i18n";
import type { MessageKey } from "../i18n/locales/en";
import { resolveThemeScheme, useThemeTuning } from "../preferences/theme-tuning";
import { useSystemMode } from "./system-scheme";

/** Quick settings popover (dark mode, transparency, motion, performance). */
export function ControlCenter({ protection, state, error, userName, windowCount, administrator = false, demo = false, onOpenSettings, onOpenSwitcher, onOpenTour, onLock, onSignOut, onPower, onClose }: {
  protection: string;
  state: string;
  error?: string | null | undefined;
  userName: string;
  windowCount: number;
  administrator?: boolean;
  demo?: boolean;
  onOpenSettings: () => void;
  onOpenSwitcher?: (() => void) | undefined;
  onOpenTour?: (() => void) | undefined;
  onLock?: (() => void) | undefined;
  onSignOut?: (() => void) | undefined;
  onPower?: ((action: "reboot" | "poweroff") => Promise<boolean>) | undefined;
  onClose: () => void;
}) {
  const { t } = useI18n();
  const [online, setOnline] = useState(true);
  const [confirm, setConfirm] = useState<null | "reboot" | "poweroff">(null);
  const [busy, setBusy] = useState(false);
  const [powerError, setPowerError] = useState(false);

  const power = async (action: "reboot" | "poweroff") => {
    if (!onPower) return;
    setBusy(true);
    setPowerError(false);
    const ok = await onPower(action);
    if (!ok) { setBusy(false); setPowerError(true); return; }
    setConfirm(null);
    setBusy(false);
    onClose();
  };
  useEffect(() => {
    const sync = () => setOnline(typeof navigator === "undefined" ? true : navigator.onLine);
    sync();
    window.addEventListener("online", sync);
    window.addEventListener("offline", sync);
    return () => {
      window.removeEventListener("online", sync);
      window.removeEventListener("offline", sync);
    };
  }, []);
  const { theme, tokens } = useTheme();
  const tuning = useThemeTuning();
  const systemMode = useSystemMode();
  // The toggle must describe the scheme the shell actually renders. With mode
  // "auto" (null) the shell follows the browser, so a system-dark desktop has
  // to show the toggle as on even though no explicit dark mode was saved.
  const dark = resolveThemeScheme(theme, tuning.tuning.mode, systemMode) === "dark";
  const supportsDark = (theme.modes ?? []).includes("dark");
  const supportsLight = (theme.modes ?? []).includes("light");
  // Transparency is a theme capability, not a property of the current tokens.
  // A user who turns it off must be able to turn it back on from here.
  const supportsTransparency = theme.material !== "solid" && theme.locked !== true;
  const animations = tuning.tuning.animations !== false;
  const performance = tuning.tuning.performanceMode === true;
  const ultra = tuning.tuning.ultraPerformance === true;
  const transparency = !performance && !ultra &&
    Number(tokens["material.opacity"]) < 1 && Number(tokens["material.morphism"]) > 0;

  const tile = (active: boolean, onClick: () => void, icon: ReactNode, label: string, disabled = false) =>
    <button type="button" className={`control-center__tile${active ? " is-on" : ""}`} aria-pressed={active}
      disabled={disabled} aria-disabled={disabled || undefined} onClick={onClick}>
      {icon}<span>{label}</span>
    </button>;

  return <div className="control-center" role="dialog" aria-label={t("controlCenter.label")}>
    <div className="control-center__profile">
      <span className="control-center__avatar" aria-hidden="true">{userName.slice(0, 1).toUpperCase()}</span>
      <div className="control-center__identity">
        <strong>{userName}</strong>
        <small data-online={online ? "true" : "false"}>{t(online ? "controlCenter.online" : "controlCenter.offline")}</small>
      </div>
      {onLock && !demo ? <button type="button" className="control-center__lock" aria-label={t("lock.action")} title={t("lock.action")} onClick={() => { onLock(); onClose(); }}><LockIcon /></button> : null}
    </div>
    {onOpenSwitcher ? <button type="button" className="control-center__windows" onClick={() => { onOpenSwitcher(); onClose(); }}>
      <WindowStackIcon aria-hidden="true" /><span>{t("controlCenter.windows")}</span><b>{windowCount}</b>
    </button> : null}
    <div className="control-center__grid">
      {tile(dark, () => tuning.setMode(dark && supportsLight ? "light" : "dark"), <MoonIcon />, t("controlCenter.darkMode"), !supportsDark || !supportsLight)}
      {tile(transparency, () => tuning.setTransparency(!transparency), <SparkIcon />, t("controlCenter.transparency"), !supportsTransparency)}
      {tile(animations, () => tuning.setAnimations(!animations), <PulseIcon />, t("controlCenter.animations"))}
      {tile(performance, () => tuning.setPerformanceMode(!performance), <SettingsIcon />, t("controlCenter.performance"))}
      {tile(ultra, () => tuning.setUltraPerformance(!ultra), <BoltIcon />, t("controlCenter.ultra"))}
    </div>
    <div className="control-center__status" data-state={state}>
      <span className="menubar__dot" aria-hidden="true" />{protection}
    </div>
    {error ? <p className="control-center__error" role="status">{t(`preferences.${error}` as MessageKey)}</p> : null}
    <div className="control-center__links">
      <button type="button" className="control-center__settings" onClick={() => { onOpenSettings(); onClose(); }}>{t("nav.settings")}</button>
      {onOpenTour ? <button type="button" className="control-center__settings" onClick={() => { onOpenTour(); onClose(); }}>{t("tour.replay")}</button> : null}
    </div>
    {(onSignOut || (administrator && onPower && !demo)) ? <div className="control-center__power">
      {onSignOut ? <button type="button" className="control-center__power-row" onClick={() => { onSignOut(); onClose(); }}><ArrowLeftIcon /><span>{t("session.signOut")}</span></button> : null}
      {administrator && onPower && !demo ? confirm ? <div className="control-center__confirm" role="alertdialog" aria-label={confirm === "reboot" ? t("power.confirmRestart") : t("power.confirmShutdown")}>
        <p>{confirm === "reboot" ? t("power.confirmRestart") : t("power.confirmShutdown")}</p>
        <div>
          <button type="button" onClick={() => setConfirm(null)} disabled={busy}>{t("power.cancel")}</button>
          <button type="button" className="is-danger" disabled={busy} onClick={() => void power(confirm)}>{busy ? t("power.working") : t("power.confirm")}</button>
        </div>
      </div> : <>
        <button type="button" className="control-center__power-row" onClick={() => { setConfirm("reboot"); setPowerError(false); }}><RefreshIcon /><span>{t("power.restart")}</span></button>
        <button type="button" className="control-center__power-row is-danger" onClick={() => { setConfirm("poweroff"); setPowerError(false); }}><PowerIcon /><span>{t("power.shutdown")}</span></button>
      </> : null}
      {powerError ? <p className="control-center__error" role="alert">{t("power.failed")}</p> : null}
    </div> : null}
  </div>;
}
