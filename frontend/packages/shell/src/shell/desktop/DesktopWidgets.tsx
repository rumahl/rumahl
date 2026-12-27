import { useLayoutEffect, useMemo, useRef } from "react";
import { ShieldIcon, WarningTriangleIcon } from "../../icons";
import type { ExtensionContribution, ShellSystemStatus } from "@rumahl/contracts";
import { useI18n } from "../../i18n";
import { useClock } from "../clock";
import { useGlassHost } from "../../glass-engine/useGlassEngine";
import { GLASS_MATERIALS, glassColorTint, glassMaterialWithTint } from "@rumahl/ui/glass";
import { useTheme } from "@rumahl/ui";
import { resolveThemeScheme, useThemeTuning } from "../../preferences/theme-tuning";
import { useSystemMode } from "../system-scheme";
import { useShell } from "../ShellContext";
import { WidgetFrame } from "../../components/WidgetFrame";
import type { GridSpan } from "./free-grid";

type ExtensionWidget = Extract<ExtensionContribution, { kind: "widget" }>;

/** One dashboard widget laid out in a desktop/launcher grid slot. */
export interface DashboardWidget {
  id: string;
  kind: "clock" | "status" | "extension";
  title: string;
  span: GridSpan;
  extension?: ExtensionWidget;
}

/** Built-in clock/status widgets plus installed dashboard widget extensions. */
export function useDashboardWidgets(): readonly DashboardWidget[] {
  const { t } = useI18n();
  const { snapshot } = useShell();
  const extensions = useMemo(
    () => snapshot.contributions.filter((item): item is ExtensionWidget => item.kind === "widget" && item.slot === "dashboard_widgets"),
    [snapshot.contributions]
  );
  return useMemo<DashboardWidget[]>(() => [
    { id: "widget:clock", kind: "clock", title: t("desktop.widgets.clock"), span: { cols: 2, rows: 2 } },
    { id: "widget:status", kind: "status", title: t("status.title"), span: { cols: 2, rows: 2 } },
    ...extensions.map((extension) => ({
      id: `widget:${extension.id}`,
      kind: "extension" as const,
      title: extension.title,
      span: extension.size === "large" ? { cols: 4, rows: 2 } : { cols: 2, rows: 2 },
      extension
    }))
  ], [t, extensions]);
}

export function WidgetCard({ widget, className = "" }: { widget: DashboardWidget; className?: string }) {
  const { t, locale } = useI18n();
  const { snapshot, live, open } = useShell();
  const { theme, tokens } = useTheme();
  const { tuning } = useThemeTuning();
  const systemMode = useSystemMode();
  const scheme = resolveThemeScheme(theme, tuning.mode, systemMode);
  const tint = glassColorTint(tuning.glassColor, tuning.glassTint, tokens["color.accent"] ?? "#28694c", scheme);
  const now = useClock();
  const cardRef = useRef<HTMLElement>(null);
  useGlassHost(cardRef, glassMaterialWithTint(GLASS_MATERIALS.widget, tint));
  useLayoutEffect(() => {
    cardRef.current?.style.setProperty("--glass-tint", tint);
  }, [tint]);

  const systemStatus: ShellSystemStatus = snapshot.systemStatus;
  const protection = systemStatus.protection === "active" ? t("status.protection.value") : t("status.protection.attention");

  if (widget.kind === "clock") {
    return <article ref={cardRef}
      data-widget-id={widget.id}
      data-adaptive-text=""
      data-adaptive-glass="true"
      className={`desktop-widget widget true-glass rumahl-glass-host desktop-widget--clock${className ? ` ${className}` : ""}`}>
      <p className="desktop-widget__eyebrow">{t("desktop.widgets.clock")}</p>
      <strong className="desktop-widget__time">{now ? new Intl.DateTimeFormat(locale, { hour: "2-digit", minute: "2-digit" }).format(now) : "--:--"}</strong>
      <span>{now ? new Intl.DateTimeFormat(locale, { weekday: "long", day: "numeric", month: "long" }).format(now) : ""}</span>
    </article>;
  }
  if (widget.kind === "status") {
    return <article ref={cardRef}
      data-widget-id={widget.id}
      data-adaptive-text=""
      data-adaptive-glass="true"
      className={`desktop-widget widget true-glass rumahl-glass-host desktop-widget--status${className ? ` ${className}` : ""}`}>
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
    </article>;
  }
  const extension = widget.extension!;
  return <article ref={cardRef}
    data-widget-id={widget.id}
    className={`desktop-widget widget true-glass rumahl-glass-host desktop-widget--extension${className ? ` ${className}` : ""}`}
    data-glass-material="widget"
    data-size={extension.size ?? "medium"}
    data-adaptive-text=""
    data-adaptive-glass="true">
    <p className="desktop-widget__eyebrow">{extension.title}</p>
    <WidgetFrame widget={extension} request={live?.request} allowDevelopmentLoopback={live?.allowDevelopmentLoopback} demoFrameOrigin={live?.demo?.frameOrigin} />
  </article>;
}
