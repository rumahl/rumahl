import { ToggleTile } from "@rumahl/ui/components";
import { ProfileImage } from "../preferences/AccountProfile";
import { useCallback, useEffect, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { useTheme } from "@rumahl/ui";
import { BoltIcon, MoonIcon, PulseIcon, SettingsIcon, SparkIcon, WindowStackIcon } from "../icons";
import { useI18n } from "../i18n";
import type { MessageKey } from "../i18n/locales/en";
import { resolveThemeScheme, useThemeTuning } from "../preferences/theme-tuning";
import { useOptionalShell } from "./ShellContext";
import { MenuDropdown } from "./MenuDropdown";
import { useSystemMode } from "./system-scheme";

function ChevronDownIcon() {
  return <svg viewBox="0 0 24 24" aria-hidden="true"><path d="m7 10 5 5 5-5" /></svg>;
}

function GlassModeIcon() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <path d="M5 6.5 17.5 4l1.5 13.5L6.5 20z" />
      <path d="M8 9.5 15 8" />
    </svg>
  );
}

function PlainTransparencyIcon() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <rect x="4" y="4" width="11" height="11" rx="2.5" />
      <rect x="9" y="9" width="11" height="11" rx="2.5" />
    </svg>
  );
}

/** Quick settings popover (dark mode, transparency, motion, performance). */
export function ControlCenter({ protection, state, error, userName, windowCount, onOpenAccount, onOpenSettings, onOpenSwitcher, onOpenTour, onClose, inSheet = false }: {
  inSheet?: boolean;
  protection: string;
  state: string;
  error?: string | null | undefined;
  userName: string;
  windowCount: number;
  onOpenAccount: () => void;
  onOpenSettings: () => void;
  onOpenSwitcher?: (() => void) | undefined;
  onOpenTour?: (() => void) | undefined;
  onClose: () => void;
}) {
  const { t } = useI18n();
  const shell = useOptionalShell();
  const [online, setOnline] = useState(true);
  const [transparencyMenuOpen, setTransparencyMenuOpen] = useState(false);
  const transparencyTrigger = useRef<HTMLButtonElement>(null);
  const transparencyMenu = useRef<HTMLDivElement>(null);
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
  const effectiveGlass = shell?.glassActive ??
    (transparency && tuning.tuning.glassEnabled !== false && tuning.tuning.glassReduced !== true);
  const glassUnavailable = supportsTransparency && transparency &&
    tuning.tuning.glassEnabled !== false && !effectiveGlass;
  const glassSelected = transparency && effectiveGlass;
  const plainSelected = transparency && !effectiveGlass;

  const attachTransparencyMenu = useCallback((element: HTMLDivElement | null) => {
    transparencyMenu.current = element;
    element?.querySelector<HTMLButtonElement>('[role="menuitemradio"]')
      ?.focus({ preventScroll: true });
  }, []);

  useEffect(() => {
    if (!transparencyMenuOpen) return;
    const outside = (event: Event) => {
      const target = event.target as Node;
      if (transparencyTrigger.current?.contains(target) || transparencyMenu.current?.contains(target)) return;
      setTransparencyMenuOpen(false);
    };
    const escape = (event: globalThis.KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      event.stopPropagation();
      setTransparencyMenuOpen(false);
      transparencyTrigger.current?.focus();
    };
    document.addEventListener("pointerdown", outside, true);
    document.addEventListener("focusin", outside, true);
    window.addEventListener("keydown", escape, true);
    return () => {
      document.removeEventListener("pointerdown", outside, true);
      document.removeEventListener("focusin", outside, true);
      window.removeEventListener("keydown", escape, true);
    };
  }, [transparencyMenuOpen]);

  const navigateTransparencyMenu = (event: KeyboardEvent<HTMLDivElement>) => {
    const items = Array.from(event.currentTarget.querySelectorAll<HTMLButtonElement>('[role="menuitemradio"]:not(:disabled)'));
    if (items.length === 0) return;
    const current = items.indexOf(document.activeElement as HTMLButtonElement);
    const next = event.key === "ArrowDown" ? current + 1
      : event.key === "ArrowUp" ? current - 1
        : event.key === "Home" ? 0
          : event.key === "End" ? items.length - 1
            : undefined;
    if (next === undefined) return;
    event.preventDefault();
    items[(next + items.length) % items.length]?.focus();
  };

  const chooseTransparencyStyle = (style: "glass" | "translucent") => {
    tuning.setTransparencyStyle(style);
    setTransparencyMenuOpen(false);
    transparencyTrigger.current?.focus();
  };

  const tile = (active: boolean, onClick: () => void, icon: ReactNode, label: string, disabled = false) =>
    <ToggleTile label={label} icon={icon} active={active} disabled={disabled} onClick={onClick} />;

  return <div className="control-center" role={inSheet ? undefined : "dialog"} aria-label={inSheet ? undefined : t("controlCenter.label")}>
    <button className="control-center__profile" type="button" onClick={onOpenAccount} aria-label={t("profile.open")} aria-haspopup={inSheet ? undefined : "menu"}>
      <span className="control-center__avatar" aria-hidden="true"><ProfileImage /></span>
      <span className="control-center__identity">
        <strong>{userName}</strong>
        <small data-online={online ? "true" : "false"}>{t(online ? "controlCenter.online" : "controlCenter.offline")}</small>
      </span>
      <svg viewBox="0 0 24 24" aria-hidden="true"><path d="m9 6 6 6-6 6" /></svg>
    </button>
    {onOpenSwitcher ? <button type="button" className="control-center__windows" onClick={() => { onOpenSwitcher(); onClose(); }}>
      <WindowStackIcon aria-hidden="true" /><span>{t("controlCenter.windows")}</span><b>{windowCount}</b>
    </button> : null}
    <div className="control-center__grid">
      {tile(dark, () => tuning.setMode(dark && supportsLight ? "light" : "dark"), <MoonIcon />, t("controlCenter.darkMode"), !supportsDark || !supportsLight)}
      <div className="control-center__split" data-active={transparency ? "true" : undefined}>
        {tile(transparency, () => {
          setTransparencyMenuOpen(false);
          tuning.setTransparency(!transparency);
        }, <SparkIcon />, t("controlCenter.transparency"), !supportsTransparency)}
        {supportsTransparency ? <button
          ref={transparencyTrigger}
          type="button"
          className="control-center__split-more"
          aria-label={t("controlCenter.transparencyOptions")}
          title={t("controlCenter.transparencyOptions")}
          aria-haspopup="menu"
          aria-expanded={transparencyMenuOpen}
          onClick={() => setTransparencyMenuOpen(open => !open)}
          onKeyDown={event => {
            if (event.key !== "ArrowDown") return;
            event.preventDefault();
            setTransparencyMenuOpen(true);
          }}
        ><ChevronDownIcon /></button> : null}
        <MenuDropdown anchor={transparencyTrigger} open={transparencyMenuOpen} align="right" role="presentation"
          className="menubar__dropdown control-center__transparency-menu">
          <div ref={attachTransparencyMenu} className="transparency-menu" role="menu"
            aria-label={t("controlCenter.transparencyStyle")} onKeyDown={navigateTransparencyMenu}>
            <p className="transparency-menu__title">{t("controlCenter.transparencyStyle")}</p>
            <button type="button" role="menuitemradio" aria-checked={glassSelected}
              className="transparency-menu__item" onClick={() => chooseTransparencyStyle("glass")}>
              <span className="transparency-menu__icon" aria-hidden="true"><GlassModeIcon /></span>
              <span className="transparency-menu__copy">
                <span className="transparency-menu__label">{t("controlCenter.transparency.glass")}</span>
                <small>{t(glassUnavailable ? "controlCenter.transparency.glassOverride" : "controlCenter.transparency.glassHelp")}</small>
              </span>
            </button>
            <button type="button" role="menuitemradio" aria-checked={plainSelected}
              className="transparency-menu__item" onClick={() => chooseTransparencyStyle("translucent")}>
              <span className="transparency-menu__icon" aria-hidden="true"><PlainTransparencyIcon /></span>
              <span className="transparency-menu__copy">
                <span className="transparency-menu__label">{t("controlCenter.transparency.plain")}</span>
                <small>{t("controlCenter.transparency.plainHelp")}</small>
              </span>
            </button>
            {glassUnavailable ? <p className="transparency-menu__notice" role="status">{t("controlCenter.transparency.unavailable")}</p> : null}
          </div>
        </MenuDropdown>
      </div>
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
  </div>;
}
