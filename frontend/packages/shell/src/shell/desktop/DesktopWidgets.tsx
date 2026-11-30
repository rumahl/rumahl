import { useEffect, useLayoutEffect, useMemo, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import type { ExtensionContribution, ShellSystemStatus } from "@rumahl/contracts";
import { useI18n } from "../../i18n";
import { useClock } from "../clock";
import { useGlassHost } from "../../glass-engine/useGlassEngine";
import { GLASS_MATERIALS, glassColorTint, glassMaterialWithTint } from "@rumahl/ui/glass";
import { useTheme } from "@rumahl/ui";
import { resolveThemeScheme, useThemeTuning } from "../../preferences/theme-tuning";
import { useSystemMode } from "../system-scheme";
import { clampDesktopPosition, setDesktopPosition, useDesktopPositions } from "./desktop-positions";
import { useShell } from "../ShellContext";
import { WidgetFrame } from "../../components/WidgetFrame";

const WIDGET_GAP = 12;
const EDGE = 16;
/** Top inset so widgets clear the floating top bar. */
const TOP_EDGE = 60;

/**
 * Desktop widgets. They default to a column in the top-right corner but can be
 * dragged anywhere; the position is stored like a desktop icon's.
 */
export function DesktopWidgets({ systemStatus }: { systemStatus: ShellSystemStatus }) {
  const { t, locale } = useI18n();
  const { snapshot, live, open } = useShell();
  const { theme, tokens } = useTheme();
  const { tuning } = useThemeTuning();
  const systemMode = useSystemMode();
  const scheme = resolveThemeScheme(theme, tuning.mode, systemMode);
  const tint = glassColorTint(tuning.glassColor, tuning.glassTint, tokens["color.accent"] ?? "#28694c", scheme);
  const extensions = useMemo(
    () => snapshot.contributions.filter((item): item is Extract<ExtensionContribution, { kind: "widget" }> => item.kind === "widget" && item.slot === "dashboard_widgets"),
    [snapshot.contributions]
  );
  const now = useClock();
  const hostRef = useRef<HTMLDivElement>(null);
  const clockRef = useRef<HTMLElement>(null);
  const statusRef = useRef<HTMLElement>(null);
  const startRef = useRef<HTMLElement>(null);
  const extensionRefs = useRef(new Map<string, HTMLElement | null>());
  const positions = useDesktopPositions();
  const [defaults, setDefaults] = useState<Record<string, { x: number; y: number }>>({});
  const [dragged, setDragged] = useState<null | { id: string; x: number; y: number }>(null);
  // A brand-new device has no installed apps yet. The get-started card takes
  // the place of the status widget until the first app arrives or the card is
  // dismissed, so the desktop never opens with an alarming "review required".
  const [startHidden, setStartHidden] = useState<boolean | null>(null);
  useEffect(() => {
    try { setStartHidden(localStorage.getItem("rumahl.get-started.v1") === "hidden"); }
    catch { setStartHidden(false); }
  }, []);
  const showStart = startHidden === false && systemStatus.installedAppCount === 0;
  const dismissStart = () => {
    setStartHidden(true);
    try { localStorage.setItem("rumahl.get-started.v1", "hidden"); } catch { /* per session */ }
  };
  useGlassHost(clockRef, glassMaterialWithTint(GLASS_MATERIALS.widget, tint));
  useGlassHost(statusRef, glassMaterialWithTint(GLASS_MATERIALS.widget, tint));
  useGlassHost(startRef, glassMaterialWithTint(GLASS_MATERIALS.widget, tint));
  // The CSS fallback and the adaptive-contrast sampler must see the same
  // scheme-aware tint as the refraction engine.
  useLayoutEffect(() => {
    for (const element of [clockRef.current, statusRef.current, startRef.current, ...extensionRefs.current.values()]) {
      element?.style.setProperty("--glass-tint", tint);
    }
  }, [tint, extensions]);

  const bindExtension = (id: string) => (element: HTMLElement | null) => {
    if (element) extensionRefs.current.set(id, element);
    else extensionRefs.current.delete(id);
  };

  useEffect(() => {
    const host = hostRef.current;
    const clock = clockRef.current;
    if (!host || !clock) return;
    const measure = () => {
      const width = host.clientWidth;
      const clockWidth = clock.offsetWidth || 230;
      const clockHeight = clock.offsetHeight || 120;
      const statusWidth = startRef.current?.offsetWidth || statusRef.current?.offsetWidth || clockWidth;
      const next: Record<string, { x: number; y: number }> = {
        "widget:clock": { x: Math.max(EDGE, width - clockWidth - EDGE), y: TOP_EDGE },
        "widget:status": { x: Math.max(EDGE, width - statusWidth - EDGE), y: TOP_EDGE + clockHeight + WIDGET_GAP }
      };
      // Extension widgets form a second right-hand column, left of the clock
      // and status, so they are visible without overlapping the dock.
      let y = TOP_EDGE;
      for (const widget of extensions) {
        const element = extensionRefs.current.get(widget.id);
        const widgetWidth = element?.offsetWidth || clockWidth;
        const widgetHeight = element?.offsetHeight || 230;
        next[`widget:${widget.id}`] = {
          x: Math.max(EDGE, width - clockWidth - EDGE - widgetWidth - WIDGET_GAP),
          y
        };
        y += widgetHeight + WIDGET_GAP;
      }
      setDefaults(next);
    };
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    observer.observe(host);
    observer.observe(clock);
    if (statusRef.current) observer.observe(statusRef.current);
    if (startRef.current) observer.observe(startRef.current);
    for (const widget of extensions) {
      const element = extensionRefs.current.get(widget.id);
      if (element) observer.observe(element);
    }
    return () => observer.disconnect();
  }, [extensions, showStart]);

  const place = (id: string): { x: number; y: number } | undefined => dragged?.id === id ? dragged : positions[id] ?? defaults[id];
  // Apply positions with CSSOM: the shell's strict style-src CSP blocks an
  // inline `style` attribute, so a `style` prop would not take effect.
  useLayoutEffect(() => {
    const entries: [string, HTMLElement | null][] = [
      ["widget:clock", clockRef.current],
      ["widget:status", statusRef.current ?? startRef.current],
      ...extensions.map((widget) => [`widget:${widget.id}`, extensionRefs.current.get(widget.id) ?? null] as [string, HTMLElement | null])
    ];
    for (const [id, element] of entries) {
      const point = place(id);
      if (!element || !point) continue;
      element.style.position = "absolute";
      element.style.left = `${point.x}px`;
      element.style.top = `${point.y}px`;
    }
  }, [dragged, positions, defaults, extensions]);
  function begin(id: string, event: ReactPointerEvent<HTMLElement>) {
    if (event.button !== 0) return;
    const element = event.currentTarget;
    const current = positions[id] ?? defaults[id] ?? { x: element.offsetLeft, y: element.offsetTop };
    const startX = event.clientX, startY = event.clientY;
    let moved = false;
    setDragged({ id, x: current.x, y: current.y });
    element.classList.add("is-dragging");
    // Listen on the window: pointer capture can fail for synthetic pointers, so
    // the drag must not depend on the events reaching the widget again.
    const onMove = (move: Event) => {
      const { clientX, clientY } = move as unknown as { clientX: number; clientY: number };
      const dx = clientX - startX, dy = clientY - startY;
      if (Math.abs(dx) + Math.abs(dy) > 4) moved = true;
      if (moved) setDragged({ id, x: current.x + dx, y: current.y + dy });
    };
    const onUp = (up: Event) => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onUp);
      element.classList.remove("is-dragging");
      if (moved) {
        const host = hostRef.current;
        const bounds = { width: host?.clientWidth ?? 0, height: host?.clientHeight ?? 0 };
        const footprint = { width: element.offsetWidth, height: element.offsetHeight };
        const { clientX, clientY } = up as unknown as { clientX: number; clientY: number };
        const dx = clientX - startX, dy = clientY - startY;
        setDesktopPosition(id, clampDesktopPosition({ x: current.x + dx, y: current.y + dy }, bounds, footprint));
      }
      setDragged(null);
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onUp);
  }

  const protection = systemStatus.protection === "active" ? t("status.protection.value") : t("status.protection.attention");
  return <>
  <section ref={hostRef} className="desktop-widgets widgets" aria-label={t("desktop.widgets.label")}>
    <article ref={clockRef}
      onPointerDown={(event) => begin("widget:clock", event)}
      data-adaptive-text=""
      data-adaptive-glass="true"
      className="desktop-widget widget true-glass rumahl-glass-host desktop-widget--clock">
      <p className="desktop-widget__eyebrow">{t("desktop.widgets.clock")}</p>
      <strong className="desktop-widget__time">{now ? new Intl.DateTimeFormat(locale, { hour: "2-digit", minute: "2-digit" }).format(now) : "--:--"}</strong>
      <span>{now ? new Intl.DateTimeFormat(locale, { weekday: "long", day: "numeric", month: "long" }).format(now) : ""}</span>
    </article>
    {startHidden === null ? null : showStart ? <article ref={startRef}
      onPointerDown={(event) => begin("widget:status", event)}
      data-adaptive-text=""
      data-adaptive-glass="true"
      className="desktop-widget widget true-glass rumahl-glass-host desktop-widget--start">
      <button
        type="button"
        className="desktop-widget__dismiss"
        aria-label={t("start.dismiss")}
        title={t("start.dismiss")}
        onPointerDown={(event) => event.stopPropagation()}
        onClick={dismissStart}
      ><svg viewBox="0 0 16 16" width="12" height="12" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" aria-hidden="true"><path d="m4 4 8 8M12 4l-8 8"/></svg></button>
      <p className="desktop-widget__eyebrow">{t("start.eyebrow")}</p>
      <strong>{t("start.title")}</strong>
      <span>{t("start.lead")}</span>
      <div className="desktop-widget__links">
        <button type="button" onPointerDown={(event) => event.stopPropagation()} onClick={() => open("/app/store")}>{t("start.store")}</button>
        <button type="button" onPointerDown={(event) => event.stopPropagation()} onClick={() => open("/settings/display")}>{t("start.personalize")}</button>
        <button type="button" onPointerDown={(event) => event.stopPropagation()} onClick={() => open("/settings/system")}>{t("start.updates")}</button>
      </div>
    </article> : <article ref={statusRef}
      onPointerDown={(event) => begin("widget:status", event)}
      data-adaptive-text=""
      data-adaptive-glass="true"
      className="desktop-widget widget true-glass rumahl-glass-host desktop-widget--status">
      <p className="desktop-widget__eyebrow">{t("status.title")}</p>
      <strong>{protection}</strong>
      <span>{t("status.apps.value", { count: systemStatus.installedAppCount })}</span>
      {systemStatus.protection !== "active" ? <button
        type="button"
        className="desktop-widget__action"
        onPointerDown={(event) => event.stopPropagation()}
        onClick={() => open("/settings/system")}
      >{t("status.protection.open")}</button> : null}
    </article>}
    {extensions.map((widget) => <article key={widget.id}
      ref={bindExtension(widget.id)}
      onPointerDown={(event) => begin(`widget:${widget.id}`, event)}
      className="desktop-widget widget true-glass rumahl-glass-host desktop-widget--extension"
      data-glass-material="widget"
      data-size={widget.size ?? "medium"}
      data-adaptive-text=""
      data-adaptive-glass="true">
      <p className="desktop-widget__eyebrow">{widget.title}</p>
      <WidgetFrame widget={widget} request={live?.request} allowDevelopmentLoopback={live?.allowDevelopmentLoopback} demoFrameOrigin={live?.demo?.frameOrigin} />
    </article>)}
  </section>
  </>;
}
