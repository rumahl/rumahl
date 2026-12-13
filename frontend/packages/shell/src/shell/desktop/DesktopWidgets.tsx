import { useLayoutEffect, useMemo, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import { ShieldIcon, WarningTriangleIcon } from "../../icons";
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

/**
 * Widgets use the right-hand grid by default. When the grid fits, each widget
 * can be moved independently and remembers its position across sessions.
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
  const extensionRefs = useRef(new Map<string, HTMLElement | null>());
  const positions = useDesktopPositions();
  const [dragged, setDragged] = useState<null | { id: string; x: number; y: number }>(null);
  useGlassHost(clockRef, glassMaterialWithTint(GLASS_MATERIALS.widget, tint));
  useGlassHost(statusRef, glassMaterialWithTint(GLASS_MATERIALS.widget, tint));
  // The CSS fallback and the adaptive-contrast sampler must see the same
  // scheme-aware tint as the refraction engine.
  useLayoutEffect(() => {
    for (const element of [clockRef.current, statusRef.current, ...extensionRefs.current.values()]) {
      element?.style.setProperty("--glass-tint", tint);
    }
  }, [tint, extensions]);

  const bindExtension = (id: string) => (element: HTMLElement | null) => {
    if (element) extensionRefs.current.set(id, element);
    else extensionRefs.current.delete(id);
  };

  // CSS packs the default grid. Keep its cells reserved when moving widgets,
  // so dragging one never makes its neighbours jump. On short screens the
  // grid scrolls instead, without changing the saved desktop positions.
  useLayoutEffect(() => {
    const host = hostRef.current;
    const desktop = host?.parentElement;
    if (!host || !desktop) return;
    const entries: [string, HTMLElement | null][] = [
      ["widget:clock", clockRef.current],
      ["widget:status", statusRef.current],
      ...extensions.map((widget) => [`widget:${widget.id}`, extensionRefs.current.get(widget.id) ?? null] as [string, HTMLElement | null])
    ];
    const layout = () => {
      const overflowing = entries.some(([, el]) => el && el.offsetTop + el.offsetHeight > host.clientHeight);
      host.toggleAttribute("data-overflow", overflowing);
      for (const [id, element] of entries) {
        if (!element) continue;
        const point = dragged?.id === id ? dragged : positions[id];
        if (!point || overflowing) {
          element.style.removeProperty("translate");
          continue;
        }
        const target = clampDesktopPosition(point, {
          width: desktop.clientWidth, height: desktop.clientHeight
        }, { width: element.offsetWidth, height: element.offsetHeight });
        const x = target.x - host.offsetLeft - element.offsetLeft;
        const y = Math.max(host.offsetTop, target.y) - host.offsetTop - element.offsetTop;
        element.style.translate = `${x}px ${y}px`;
      }
    };
    layout();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(layout);
    observer.observe(desktop);
    observer.observe(host);
    for (const [, element] of entries) if (element) observer.observe(element);
    return () => observer.disconnect();
  }, [dragged, positions, extensions]);

  function begin(id: string, event: ReactPointerEvent<HTMLElement>) {
    const host = hostRef.current;
    const desktop = host?.parentElement;
    if (event.button !== 0 || !host || !desktop || host.hasAttribute("data-overflow")) return;
    const element = event.currentTarget;
    const rect = element.getBoundingClientRect();
    const parent = desktop.getBoundingClientRect();
    const current = { x: rect.left - parent.left, y: rect.top - parent.top };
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
        const bounds = { width: desktop.clientWidth, height: desktop.clientHeight };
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
    <article ref={statusRef}
      onPointerDown={(event) => begin("widget:status", event)}
      data-adaptive-text=""
      data-adaptive-glass="true"
      className="desktop-widget widget true-glass rumahl-glass-host desktop-widget--status">
      <p className="desktop-widget__eyebrow">
        {systemStatus.protection === "active" ? <ShieldIcon aria-hidden="true" /> : <WarningTriangleIcon aria-hidden="true" />}
        {t("status.title")}
      </p>
      <strong>{protection}</strong>
      <span>{t("status.apps.value", { count: systemStatus.installedAppCount })}</span>
      {systemStatus.protection !== "active" ? <button
        type="button"
        className="desktop-widget__action"
        onPointerDown={(event) => event.stopPropagation()}
        onClick={() => open("/settings/system")}
      >{t("status.protection.open")}</button> : null}
    </article>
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
