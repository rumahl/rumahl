import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useLocation } from "react-router";
import { createPortal } from "react-dom";
import { OPEN_MOBILE_CONTROLS } from "./MobileAppNav";
import { RumahlMark } from "../components/RumahlMark";
import { SearchIcon, SlidersIcon } from "../icons";
import { useI18n } from "../i18n";
import { useShellPreferences } from "../preferences/ShellPreferences";
import { useWorkspace } from "../preferences/Workspace";
import { useShell } from "./ShellContext";
import { useTopbarActions, type TopbarQuickAction } from "./TopbarActions";
import { useDeviceViewport } from "./device";
import { useClock } from "./clock";
import { ControlCenter } from "./ControlCenter";
import { openMobileTour } from "./MobileTutorial";
import { MenuDropdown } from "./MenuDropdown";
import { featureReady, useFeatures } from "../features/ShellFeatures";
import { AccountMenu } from "./AccountMenu";
import { NotificationCenter } from "./NotificationCenter";
import { WeatherWarnings } from "./WeatherWarnings";
import { TopbarModeSwitch } from "./TopbarModeSwitch";

type MenuId = "system" | "account" | "control" | "notifications" | `app:${string}`;

function ControlSheet({ children, close }: { children: ReactNode; close: () => void }) {
  const { t } = useI18n();
  const sheet = useRef<HTMLDialogElement>(null);
  const start = useRef<number | null>(null);
  useEffect(() => {
    const dialog = sheet.current!;
    dialog.showModal();
    return () => dialog.close();
  }, []);
  return createPortal(<dialog ref={sheet} className="phone-sheet" aria-label={t("controlCenter.label")}
    onCancel={close} onClick={event => {
      if (event.target !== event.currentTarget) return;
      const box = event.currentTarget.getBoundingClientRect();
      if (event.clientY < box.top || event.clientY > box.bottom || event.clientX < box.left || event.clientX > box.right) close();
    }}>
    <button className="phone-sheet__handle" type="button" aria-label={t("emergency.close")} onClick={close}
      onPointerDown={event => {
        start.current = event.clientY;
        event.currentTarget.setPointerCapture?.(event.pointerId);
      }}
      onPointerCancel={() => { start.current = null; }}
      onPointerUp={event => {
        if (start.current !== null && event.clientY - start.current >= 36) close();
        start.current = null;
      }} />
    {children}
  </dialog>, document.body);
}

export function MenuBar({ warningsRevision = 0 }: { warningsRevision?: number }) {
  const { snapshot, state, dispatch, open, mode, setMode, live } = useShell();
  const location = useLocation();
  const viewport = useDeviceViewport();
  const features = useFeatures();
  const preferences = useShellPreferences();
  const workspace = useWorkspace();
  const { t, locale } = useI18n();
  const now = useClock(1000);
  const [openMenu, setOpenMenu] = useState<MenuId | null>(null);
  const controlOpen = openMenu === "control";
  const toggleNotifications = useCallback((value: boolean) => setOpenMenu(value ? "notifications" : null), []);
  const phone = mode === "mobile";
  useEffect(() => {
    if (!phone) return;
    const show = () => setOpenMenu("control");
    window.addEventListener(OPEN_MOBILE_CONTROLS, show);
    return () => window.removeEventListener(OPEN_MOBILE_CONTROLS, show);
  }, [phone]);
  const [topRevealed, setTopRevealed] = useState(false);
  const hideTop = useRef<number | undefined>(undefined);
  const [timeZone, setTimeZone] = useState("UTC");
  const bar = useRef<HTMLElement>(null);
  const anchors = useRef<{ [key: string]: HTMLElement | null }>({});
  useEffect(() => {
    document.documentElement.lang = locale;
    setTimeZone(Intl.DateTimeFormat().resolvedOptions().timeZone);
  }, [locale]);
  const atHome = location.pathname === "/";
  // "An app is fullscreen": a launcher app is open, or a window is maximized.
  // The island tucks upward so the window can use the space; a slim sliver
  // remains at the top edge and reveals the full bar on approach.
  const appFullscreen = !state.appSwitcherOpen && (mode === "launcher" || mode === "mobile"
    ? !atHome && state.windows.some((item) => !item.minimized)
    : state.windows.some((item) => !item.minimized && (item.fullscreen || item.placement === "maximized")));
  const hideTopbar = (workspace.userWorkspace?.fullscreenChrome ?? workspace.effective.fullscreenChrome).hideTopbar;
  const autoHide = appFullscreen && hideTopbar;
  useEffect(() => {
    if (!autoHide) { setTopRevealed(false); return; }
    const reveal = () => { if (hideTop.current) window.clearTimeout(hideTop.current); setTopRevealed(true); };
    const scheduleHide = () => {
      if (hideTop.current) window.clearTimeout(hideTop.current);
      hideTop.current = window.setTimeout(() => setTopRevealed(false), 320);
    };
    const onMove = (event: PointerEvent) => {
      if (event.pointerType === "touch") return;
      if (event.clientY <= 26) {
        reveal();
        return;
      }
      // The top bar reveals from a thin strip at the very edge. Once the
      // pointer moves below the bar, the intent is the maximized window's
      // titlebar, not the bar; tuck the bar away again. This keeps the titlebar
      // reachable without changing what a click on the bar does.
      const barHeight = bar.current?.offsetHeight ?? 54;
      if (event.clientY > Math.max(54, barHeight) + 6) scheduleHide();
    };
    let startY: number | null = null;
    const onTouchStart = (event: TouchEvent) => {
      startY = event.touches[0]?.clientY ?? null;
      if (startY !== null && startY <= 26) reveal();
      else setTopRevealed(false);
    };
    const onTouchMove = (event: TouchEvent) => {
      const y = event.touches[0]?.clientY ?? 0;
      if (startY !== null && startY <= 26 && y - startY > 18) reveal();
    };
    window.addEventListener("pointermove", onMove, { passive: true });
    window.addEventListener("pointerleave", scheduleHide);
    window.addEventListener("touchstart", onTouchStart, { passive: true });
    window.addEventListener("touchmove", onTouchMove, { passive: true });
    return () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerleave", scheduleHide);
      window.removeEventListener("touchstart", onTouchStart);
      window.removeEventListener("touchmove", onTouchMove);
      if (hideTop.current) window.clearTimeout(hideTop.current);
    };
  }, [autoHide]);
  useEffect(() => {
    if (!openMenu || (phone && controlOpen)) return;
    // Every top-bar menu closes when interaction moves anywhere outside its
    // own panel: the wallpaper, another window, another top-bar control, an
    // embedded app frame (window blur) or the browser chrome. Triggers still
    // receive their click and toggle/open their own menu afterwards.
    const menuSurface = ".menubar__dropdown, .notification-dropdown, .weather-warning-panel, .phone-sheet";
    const insidePanel = (target: EventTarget | null) => {
      const element = target instanceof Element ? target : target instanceof Node ? target.parentElement : null;
      return !!element?.closest(menuSurface);
    };
    const currentTrigger = () => {
      if (openMenu === "notifications") return bar.current?.querySelector(".notification-trigger") ?? null;
      return anchors.current[openMenu] ?? null;
    };
    const isTrigger = (target: EventTarget | null) => {
      if (!(target instanceof Node)) return false;
      return !!currentTrigger()?.contains(target);
    };
    const onPointerDown = (event: PointerEvent) => {
      if (insidePanel(event.target) || isTrigger(event.target)) return;
      setOpenMenu(null);
    };
    const onFocusIn = (event: FocusEvent) => {
      if (insidePanel(event.target) || isTrigger(event.target)) return;
      setOpenMenu(null);
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      setOpenMenu(null);
      anchors.current[openMenu]?.querySelector("button")?.focus();
    };
    const onBlur = () => setOpenMenu(null);
    const onVisibility = () => { if (document.hidden) setOpenMenu(null); };
    document.addEventListener("pointerdown", onPointerDown, true);
    document.addEventListener("focusin", onFocusIn, true);
    document.addEventListener("visibilitychange", onVisibility);
    window.addEventListener("blur", onBlur);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown, true);
      document.removeEventListener("focusin", onFocusIn, true);
      document.removeEventListener("visibilitychange", onVisibility);
      window.removeEventListener("blur", onBlur);
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [openMenu, phone, controlOpen]);
  const formatter = useMemo(() => new Intl.DateTimeFormat(locale, {
    weekday: "short", hour: "2-digit", minute: "2-digit", timeZone
  }), [locale, timeZone]);
  const close = () => setOpenMenu(null);
  const act = (run: () => void) => () => { close(); run(); };
  const windows = [...state.windows].sort((left, right) => left.id.localeCompare(right.id));
  // macOS-style: the focused app contributes its quick actions next to the
  // logo. An app without actions, an installed (iframe) app or no focused
  // window leaves the logo alone in its round island.
  const quickActions = useTopbarActions(phone && (atHome || state.appSwitcherOpen) ? null : state.focusedWindowId);
  const appMenus = new Map<string, { label: string; actions: TopbarQuickAction[] }>();
  const directActions = quickActions.filter(action => {
    if (!action.menu) return true;
    const group = appMenus.get(action.menu.id) ?? { label: action.menu.label, actions: [] };
    group.actions.push(action);
    appMenus.set(action.menu.id, group);
    return false;
  });
  useEffect(() => {
    setOpenMenu(current => current?.startsWith("app:") ? null : current);
  }, [state.focusedWindowId]);
  const protection = snapshot.systemStatus.protection === "active" ? t("status.protection.value") : t("status.protection.attention");
  // Live clock after mount; falls back to the snapshot time for the first paint.
  const time = now ?? new Date(snapshot.systemStatus.observedAtUnixMs);

  const topRevealedNow = topRevealed || openMenu !== null;

  function menu(id: MenuId, label: ReactNode, entries: ReactNode) {
    const expanded = openMenu === id;
    const appMenu = id.startsWith("app:");
    const itemsId = `menubar-items-${id}`;
    const focusItem = (last = false) => requestAnimationFrame(() => {
      const buttons = document.getElementById(itemsId)?.querySelectorAll<HTMLButtonElement>("button:not(:disabled)");
      if (buttons?.length) buttons[last ? buttons.length - 1 : 0]?.focus();
    });
    return <div className="menubar__menu" key={id} ref={(element) => { anchors.current[id] = element; }}>
      <button className={id === "system" ? "menubar__item menubar__system-trigger" : "menubar__item"}
        aria-label={id === "system" ? "rumahl OS" : undefined}
        type="button" aria-haspopup="menu" aria-expanded={expanded}
        onKeyDown={event => {
          if (!appMenu || (event.key !== "ArrowDown" && event.key !== "ArrowUp")) return;
          event.preventDefault();
          setOpenMenu(id);
          focusItem(event.key === "ArrowUp");
        }}
        onClick={event => {
          setOpenMenu(expanded ? null : id);
          if (!expanded && appMenu && event.detail === 0) focusItem();
        }}>{label}</button>
      <MenuDropdown anchor={{ current: anchors.current[id] ?? null }} open={expanded}
        className={appMenu ? "menubar__dropdown menubar__dropdown--app" : "menubar__dropdown"}>
        {appMenu ? <div id={itemsId} role="presentation" onKeyDown={event => {
          if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) return;
          const buttons = Array.from(event.currentTarget.querySelectorAll<HTMLButtonElement>("button:not(:disabled)"));
          if (!buttons.length) return;
          event.preventDefault();
          const current = buttons.findIndex(button => button === event.target);
          const next = event.key === "Home" ? 0 : event.key === "End" ? buttons.length - 1 :
            (current + (event.key === "ArrowDown" ? 1 : -1) + buttons.length) % buttons.length;
          buttons[next]?.focus();
        }}>{entries}</div> : entries}
      </MenuDropdown>
    </div>;
  }

  function appMenuItems(actions: readonly TopbarQuickAction[]) {
    return actions.map(action => <button key={action.id} type="button"
      role={action.selection?.role ?? "menuitem"} aria-checked={action.selection?.checked}
      disabled={action.disabled} title={action.title} onClick={() => {
        anchors.current[openMenu ?? ""]?.querySelector("button")?.focus();
        close();
        action.onSelect();
      }}><span className="menubar__action">{action.icon}{action.label}</span></button>);
  }

  const controls = <ControlCenter protection={protection} state={snapshot.systemStatus.protection} error={preferences.error}
    userName={snapshot.user.displayName} windowCount={state.windows.length} inSheet={phone}
    onOpenAccount={phone ? act(() => open("/settings/account")) : () => setOpenMenu("account")}
    onOpenSettings={() => open("/settings")}
    onOpenSwitcher={() => dispatch({ type: "toggle-app-switcher" })}
    onOpenTour={(mode === "launcher" || phone) && viewport.phone ? openMobileTour : undefined}
    onClose={close} />;
  return <header ref={bar} className={`menubar topbar${autoHide ? " is-auto-hide" : ""}${autoHide && topRevealedNow ? " is-revealed" : ""}`}>
    <div className="topbar__island topbar__island--left" data-quick={quickActions.length > 0 ? "" : undefined}>
      <nav className="menubar__menus" aria-label={t("menubar.label")}>
        {menu("system", <RumahlMark aria-hidden="true" />, <>
          <p className="menubar__about">{t("menubar.about")}<small>{snapshot.shellBuildId.slice(0, 8)}</small></p>
          <div className="menubar__separator" role="separator" />
          <button role="menuitem" type="button" onClick={act(() => open("/settings"))}>{t("nav.settings")}</button>
          {appMenus.size > 0 ? <div className="menubar__compact-app-actions">
            {[...appMenus].map(([id, group]) => <div key={id} role="group" aria-label={group.label}>
              <div className="menubar__separator" role="separator" />
              <p className="menubar__section">{group.label}</p>
              {appMenuItems(group.actions)}
            </div>)}
          </div> : null}
          <div className="menubar__separator" role="separator" />
          <p className="menubar__section">{t("menubar.go")}</p>
          <button role="menuitem" type="button" onClick={act(() => open("/"))}>{t("nav.home")}</button>
          <button role="menuitem" type="button" disabled={!featureReady(features.activity)} title={!featureReady(features.activity) ? t("features.demoUnavailable") : undefined} onClick={act(() => open("/activity"))}>{t("nav.activity")}</button>
          <div className="menubar__separator" role="separator" />
          <p className="menubar__section">{t("menubar.view")}</p>
          <button role="menuitemradio" aria-checked={mode === "desktop"} type="button" onClick={act(() => setMode("desktop"))}>{t("mode.desktop")}</button>
          <button role="menuitemradio" aria-checked={mode === "launcher"} type="button" onClick={act(() => setMode("launcher"))}>{t("mode.launcher")}</button>
          <button role="menuitem" type="button" onClick={act(() => dispatch({ type: "toggle-command-palette" }))}>{t("menubar.spotlight")}</button>
          <button role="menuitem" type="button" onClick={act(() => { dispatch({ type: "minimize-all" }); open("/"); })}>{t("desktop.menu.show")}</button>
          <div className="menubar__separator" role="separator" />
          <p className="menubar__section">{t("menubar.window")}</p>
          <button role="menuitem" type="button" disabled={windows.length === 0} onClick={act(() => dispatch({ type: "minimize-all" }))}>{t("menubar.minimizeAll")}</button>
          {windows.map((item) => <button role="menuitem" type="button" key={item.id}
              onClick={act(() => { dispatch({ type: "focus-window", id: item.id }); open(item.location ?? "/"); })}>{item.title}</button>)}
          <div className="menubar__separator" role="separator" />
          <button role="menuitem" type="submit" form="rumahl-sign-out" disabled={!featureReady(features["session.signOut"])} title={!featureReady(features["session.signOut"]) ? t("features.demoUnavailable") : undefined}>{t("session.signOut")}</button>
        </>)}
        {[...appMenus].map(([id, group]) => menu(`app:${id}`, group.label, appMenuItems(group.actions)))}
        {directActions.map((action) => (
          <button
            key={action.id}
            className="menubar__item menubar__quick"
            type="button"
            disabled={action.disabled === true}
            title={action.title}
            onClick={action.onSelect}
          >{action.label}</button>
        ))}
      </nav>
    </div>

    <div className="topbar__island topbar__island--right">
      <WeatherWarnings live={live} revision={warningsRevision} />
      <NotificationCenter expanded={openMenu === "notifications"} onExpandedChange={toggleNotifications} />
      <button className="topbar__button menubar__spotlight" type="button" aria-label={t("search.system")} title={t("menubar.spotlight")}
        aria-expanded={state.commandPaletteOpen} onClick={() => dispatch({ type: "toggle-command-palette" })}><SearchIcon /></button>
      <div className="topbar__anchor" ref={(element) => { anchors.current.control = element; }}>
        <button className="topbar__button" type="button" aria-haspopup="dialog" aria-expanded={controlOpen}
          aria-label={t("controlCenter.label")} title={t("controlCenter.label")} onClick={() => setOpenMenu(controlOpen ? null : "control")}><SlidersIcon /></button>
        {phone ? controlOpen && <ControlSheet close={close}>{controls}</ControlSheet> :
          <MenuDropdown anchor={{ current: anchors.current.control ?? null }} open={controlOpen} role="presentation" align="right" className="menubar__dropdown menubar__dropdown--control">
            {controls}
          </MenuDropdown>}
      </div>
      <TopbarModeSwitch mode={mode} onSelect={setMode}
        disabled={!preferences.ready || preferences.saving} />
      <time className="menubar__clock" dateTime={time.toISOString()}>{formatter.format(time)}</time>
      <div className="menubar__menu" ref={(element) => { anchors.current.account = element; }}>
        <AccountMenu className="menubar__item menubar__user" expanded={openMenu === "account"}
          onChange={value => setOpenMenu(value ? "account" : null)} />
      </div>
    </div>
  </header>;
}
