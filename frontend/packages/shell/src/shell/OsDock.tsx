import { appForWindow, windowBelongsToLink } from "./dock-model";
import { AppIcon } from "../apps/AppTile";
import { isLaunching, useLaunching } from "../apps/launching";
import { RumahlMark } from "../components/RumahlMark";
import { useShellApps, type ShellApp } from "../apps/useShellApps";
import { useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type DragEvent as ReactDragEvent } from "react";
import { useLocation } from "react-router";
import { GridIcon, WindowStackIcon } from "../icons";
import { ShellLink } from "../routing/ShellLink";
import { describeRoute } from "../routing/routes";
import { useI18n } from "../i18n";
import { useShell } from "./ShellContext";
import { StartMenu } from "./launcher/StartMenu";
import { AppWindowsMenu } from "./AppWindowsMenu";
import { useGlassHost } from "../glass-engine/useGlassEngine";
import { GLASS_MATERIALS, glassColorTint, glassMaterialWithTint } from "@rumahl/ui/glass";
import { useTheme } from "@rumahl/ui";
import { resolveThemeScheme, useThemeTuning } from "../preferences/theme-tuning";
import { useSystemMode } from "./system-scheme";
import { badgeForApp, badgeLabel, useAppBadges } from "../app-badges";
import {
  hasDockDrag,
  isDockItemDrag,
  readDockDrag,
  useDockEditShowOpenApps,
  useDockEditing,
  useDockLayout,
  writeDockDrag
} from "../preferences/dock-layout";

export function OsDock({ autoHide = false }: { autoHide?: boolean | undefined }) {
  const dockRef = useRef<HTMLElement>(null);
  const { theme, tokens } = useTheme();
  const { tuning } = useThemeTuning();
  const systemMode = useSystemMode();
  const scheme = resolveThemeScheme(theme, tuning.mode, systemMode);
  const tint = glassColorTint(tuning.glassColor, tuning.glassTint, tokens["color.accent"] ?? "#28694c", scheme);
  useGlassHost(dockRef, glassMaterialWithTint(GLASS_MATERIALS.dock, tint));
  // Keep the CSS glass layer and the adaptive-contrast sampler on the same
  // tint as the refraction engine.
  useLayoutEffect(() => {
    dockRef.current?.style.setProperty("--glass-tint", tint);
  }, [tint]);
  const { t } = useI18n();
  const apps = useShellApps();
  const badges = useAppBadges();
  const dock = useDockLayout();
  const { state, dispatch, open, mode } = useShell();
  useLaunching();
  const location = useLocation();
  const active = describeRoute(location.pathname + location.search + location.hash).id;
  const dockEditing = useDockEditing();
  const editShowOpenApps = useDockEditShowOpenApps();
  const [launcher, setLauncher] = useState(false);
  const [hover, setHover] = useState<string | null>(null);
  const [fit, setFit] = useState(1);
  const [revealed, setRevealed] = useState(false);
  const [hoverDock, setHoverDock] = useState(false);
  const [draggingDockApp, setDraggingDockApp] = useState<string | null>(null);
  const [dockDropIndex, setDockDropIndex] = useState<number | null>(null);
  useEffect(() => {
    if (dockEditing) return;
    setDraggingDockApp(null);
    setDockDropIndex(null);
  }, [dockEditing]);
  useEffect(() => {
    if (!autoHide || !revealed || hoverDock) return;
    const timer = window.setTimeout(() => setRevealed(false), 1800);
    return () => window.clearTimeout(timer);
  }, [autoHide, revealed, hoverDock]);
  useEffect(() => {
    if (!autoHide) { setRevealed(false); return; }
    const reveal = () => setRevealed(true);
    const hide = () => setRevealed(false);
    const onMove = (event: PointerEvent) => {
      if (event.pointerType === "touch") return;
      if (event.clientY >= window.innerHeight - 24) reveal();
      else if (event.clientY < window.innerHeight - 96) hide();
    };
    let startY: number | null = null;
    const onTouchStart = (event: TouchEvent) => {
      startY = event.touches[0]?.clientY ?? null;
      if (startY !== null && startY >= window.innerHeight - 28) reveal();
      else hide();
    };
    const onTouchMove = (event: TouchEvent) => {
      const y = event.touches[0]?.clientY ?? 0;
      if (startY !== null && startY >= window.innerHeight - 28 && startY - y > 18) reveal();
    };
    window.addEventListener("pointermove", onMove, { passive: true });
    window.addEventListener("touchstart", onTouchStart, { passive: true });
    window.addEventListener("touchmove", onTouchMove, { passive: true });
    return () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("touchstart", onTouchStart);
      window.removeEventListener("touchmove", onTouchMove);
    };
  }, [autoHide]);
  const windows = [...state.windows].sort((a, b) => a.id.localeCompare(b.id));
  // The dock stays on screen at every window width and font preset. Shrink it
  // only when its natural width would exceed the available viewport.
  useLayoutEffect(() => {
    const element = dockRef.current;
    if (!element) return;
    const update = () => {
      const available = Math.max(1, window.innerWidth - 24);
      const current = Number.parseFloat(element.style.getPropertyValue("--dock-fit")) || 1;
      const natural = Math.max(1, element.scrollWidth / current);
      setFit(Math.max(0.3, Math.min(1, available / natural)));
    };
    update();
    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(update);
    observer?.observe(element);
    window.addEventListener("resize", update);
    return () => { observer?.disconnect(); window.removeEventListener("resize", update); };
  }, [windows.length, apps.length, mode, dock.apps.join("|"), dock.openAppsDisplay, dockEditing, editShowOpenApps]);
  const allPinnedApps = dock.apps
    .map((id) => apps.find((app) => app.id === id))
    .filter((app): app is ShellApp => Boolean(app));
  const appMatchesWindow = (app: ShellApp, item: (typeof windows)[number]) =>
    appForWindow(item, apps, t("nav.activity"))?.id === app.id || windowBelongsToLink(item, app.path);
  const windowsForApp = (app: ShellApp) => windows.filter((item) => appMatchesWindow(app, item));
  // Pinned apps always stay visible. Every unpinned open app, Settings
  // included, follows the open-app display preference.
  const pinnedApps = allPinnedApps;
  const openDisplay = dockEditing
    ? editShowOpenApps
      ? (dock.openAppsDisplay === "hidden" ? "grouped" : dock.openAppsDisplay)
      : "hidden"
    : dock.openAppsDisplay;
  const extraWindows = openDisplay === "hidden"
    ? []
    : windows.filter((item) => !allPinnedApps.some((app) => appMatchesWindow(app, item)));
  const groups = new Map<string, { app: ReturnType<typeof appForWindow>; windows: typeof extraWindows }>();
  for (const window of extraWindows) {
    const app = appForWindow(window, apps, t("nav.activity"));
    const key = app?.subapp ? app.id : window.id.split("#")[0] ?? window.id;
    const group = groups.get(key);
    if (group) group.windows.push(window);
    else groups.set(key, { app, windows: [window] });
  }
  const pinnedKey = (id: string) => `pin:${id}`;
  const order = ["start", ...pinnedApps.map((app) => pinnedKey(app.id)), ...groups.keys()];
  const activate = (item: (typeof windows)[number]) => {
    if (!item.minimized && state.focusedWindowId === item.id && mode === "desktop") {
      dispatch({ type: "toggle-minimize", id: item.id }); open("/");
    } else { dispatch({ type: "focus-window", id: item.id }); open(item.location ?? "/"); }
  };
  const magnify = (id: string) => {
    if (hover === id) return " is-hovered";
    if (hover && Math.abs(order.indexOf(hover) - order.indexOf(id)) === 1) return " is-neighbor";
    return "";
  };
  const dockDropIndexAt = (clientX: number): number => {
    const nodes = Array.from(dockRef.current?.querySelectorAll<HTMLElement>("[data-dock-pinned]") ?? []);
    for (let index = 0; index < nodes.length; index += 1) {
      const rect = nodes[index]!.getBoundingClientRect();
      if (clientX < rect.left + rect.width / 2) return index;
    }
    return nodes.length;
  };
  const beginDockDrag = (event: ReactDragEvent<HTMLElement>, app: ShellApp) => {
    if (!dockEditing) {
      event.preventDefault();
      return;
    }
    writeDockDrag(event.dataTransfer, app.id, "dock");
    setDraggingDockApp(app.id);
  };
  const endDockDrag = () => {
    setDraggingDockApp(null);
    setDockDropIndex(null);
  };
  const onDockDragOver = (event: ReactDragEvent<HTMLElement>) => {
    if (!dockEditing || !hasDockDrag(event.dataTransfer)) return;
    event.preventDefault();
    event.dataTransfer.dropEffect = isDockItemDrag(event.dataTransfer) ? "move" : "copy";
    setDockDropIndex(dockDropIndexAt(event.clientX));
  };
  const onDockDragLeave = (event: ReactDragEvent<HTMLElement>) => {
    if (!event.currentTarget.contains(event.relatedTarget as Node | null)) setDockDropIndex(null);
  };
  const onDockDrop = (event: ReactDragEvent<HTMLElement>) => {
    if (!dockEditing) return;
    const payload = readDockDrag(event.dataTransfer);
    if (!payload) return;
    event.preventDefault();
    const index = dockDropIndexAt(event.clientX);
    if (payload.source === "dock") dock.move(payload.appId, index);
    else dock.add(payload.appId, index);
    endDockDrag();
  };
  const extraGroups = [...groups.entries()].map(([key, { app, windows: items }]) => {
    const first = items[0]!;
    const appId = app?.id;
    const focusedItem = items.find((item) => !item.minimized && state.focusedWindowId === item.id);
    const target = focusedItem ?? items.find((item) => !item.minimized) ?? first;
    const bouncing = appId !== undefined && isLaunching(appId);
    const streamId = items.find((item) => item.streamId)?.streamId;
    const badge = badgeForApp(badges, appId ?? key.replace(/^app:/, ""));
    return <AppWindowsMenu key={key} windows={items} title={app?.title ?? first.title} hoverPreview={!dockEditing} {...(streamId && !extraWindows.some(other => other.streamId === streamId && !items.includes(other)) ? { streamId } : {})}>
      {(handlers) => <button type="button" aria-label={app?.title ?? first.title} data-dock-app={appId} data-dock-open="true"
        data-open="true" data-focused={focusedItem ? true : undefined} aria-pressed={focusedItem ? true : undefined}
        className={`dock-item dock-icon${magnify(key)}${items.every((item) => item.minimized) ? " is-minimized" : " is-running"}${bouncing ? " is-launching" : ""}`}
        onContextMenu={handlers.onContextMenu} onPointerDown={handlers.onPointerDown}
        onPointerMove={handlers.onPointerMove} onPointerUp={handlers.onPointerUp}
        onPointerCancel={handlers.onPointerCancel} onClickCapture={handlers.onClickCapture}
        onKeyDown={handlers.onKeyDown}
        onPointerLeave={handlers.onPointerLeave}
        onPointerEnter={(event) => { setHover(key); handlers.onPointerEnter(event); }}
        onClick={() => activate(target)}>
        <span aria-hidden="true">{app ? <AppIcon app={app}/> : <GridIcon/>}</span>
        <i className={`dock-dot${items.every((item) => item.minimized) ? " is-minimized" : ""}`} aria-hidden="true" />
        {items.length > 1 ? <em className="dock-count" aria-hidden="true">{items.length}</em> : null}
        {badge > 0 ? <span className="dock-badge" aria-hidden="true">{badgeLabel(badge)}</span> : null}
      </button>}
    </AppWindowsMenu>;
  });
  return <>
    <nav
      ref={dockRef}
      className={`dock os-dock rumahl-glass-host os-dock--${mode}${autoHide ? " is-auto-hide" : ""}${autoHide && revealed ? " is-revealed" : ""}`}
      data-dock-editing={dockEditing ? "true" : undefined}
      style={{ "--dock-fit": String(fit) } as CSSProperties}
      aria-label={t("nav.main")}
      onPointerEnter={() => { setHoverDock(true); if (autoHide) setRevealed(true); }}
      onFocusCapture={() => { setHoverDock(true); if (autoHide) setRevealed(true); }}
      onBlurCapture={(event) => { if (!event.currentTarget.contains(event.relatedTarget as Node | null)) setHoverDock(false); }}
      onPointerLeave={() => { setHoverDock(false); setHover(null); }}
      onDragOver={onDockDragOver}
      onDragLeave={onDockDragLeave}
      onDrop={onDockDrop}
    >
      {mode === "desktop" ? <button className={`dock-item dock-icon dock-start${magnify("start")}`} type="button" aria-label={t("launcher.open")} aria-expanded={launcher}
        onPointerEnter={() => setHover("start")}
        onClick={() => setLauncher((value) => !value)}><RumahlMark /></button> : null}
      {pinnedApps.map((app, gapIndex) => {
        const items = windowsForApp(app);
        const item = items[0];
        const focusedItem = items.find((window) => !window.minimized && state.focusedWindowId === window.id);
        const target = focusedItem ?? items.find((window) => !window.minimized) ?? item;
        const focused = target ? !target.minimized && state.focusedWindowId === target.id : active === describeRoute(app.path).id;
        const running = items.length > 0;
        const streamId = items.find((window) => window.streamId)?.streamId;
        const badge = badgeForApp(badges, app.id);
        const key = pinnedKey(app.id);
        const dropBefore = dockEditing && dockDropIndex !== null && gapIndex === dockDropIndex;
        return <AppWindowsMenu key={app.id} windows={items} title={app.title} hoverPreview={!dockEditing} {...(streamId ? { streamId } : {})}>
          {(handlers) => <ShellLink className={`dock-item dock-icon${magnify(key)}${running ? " is-running" : ""}${items.length > 0 && items.every(window => window.minimized) ? " is-minimized" : ""}${dropBefore ? " is-drop-before" : ""}${draggingDockApp === app.id ? " is-dock-dragging" : ""}`}
            to={target?.location ?? app.path}
            aria-label={app.title}
            {...(running ? {} : { "data-dock-label": app.title })}
            data-dock-app={app.id}
            data-dock-pinned={app.id}
            draggable={dockEditing}
            onDragStart={dockEditing ? (event) => beginDockDrag(event, app) : undefined}
            onDragEnd={endDockDrag}
            data-open={running || undefined} data-focused={focused || undefined} aria-current={focused ? "page" : undefined}
            onContextMenu={handlers.onContextMenu} onPointerDown={handlers.onPointerDown}
            onPointerMove={handlers.onPointerMove} onPointerUp={handlers.onPointerUp}
            onPointerCancel={handlers.onPointerCancel} onClickCapture={handlers.onClickCapture}
            onKeyDown={handlers.onKeyDown}
            onPointerLeave={handlers.onPointerLeave}
            onPointerEnter={(event) => { setHover(key); handlers.onPointerEnter(event); }}
            onClick={event => { if (target && !event.ctrlKey && !event.metaKey && !event.shiftKey && event.button === 0) { event.preventDefault(); activate(target); } }}>
            <AppIcon app={app} />
            {running ? <i className="dock-dot" aria-hidden="true" /> : null}
            {items.length > 1 ? <em className="dock-count" aria-hidden="true">{items.length}</em> : null}
            {badge > 0 ? <span className="dock-badge" aria-hidden="true">{badgeLabel(badge)}</span> : null}
          </ShellLink>}
        </AppWindowsMenu>;
      })}
      {mode === "mobile" && windows.length > 0 && !dockEditing ? <button type="button" className="dock-item dock-icon phone-recent"
        aria-label={t("switcher.title")} onClick={() => dispatch({ type: "toggle-app-switcher" })}><WindowStackIcon /></button> : null}
      {openDisplay === "inline" && extraWindows.length > 0 ? extraGroups : null}
      {openDisplay === "grouped" && extraWindows.length > 0 ? <span className="dock-separator" aria-hidden="true" /> : null}
      {openDisplay === "grouped" && extraWindows.length > 0 ? <div className="dock-windows" aria-label={t("desktop.running")}>
        {extraGroups}
      </div> : null}
    </nav>
    {launcher ? <StartMenu onClose={() => setLauncher(false)} /> : null}
  </>;
}
