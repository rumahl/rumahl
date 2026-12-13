import { useRef, useState } from "react";
import { MobileIslandNav, type MobileNavModel } from "@rumahl/ui/components";
import { GLASS_MATERIALS, glassMaterialWithTint } from "@rumahl/ui/glass";
import { SlidersIcon, WindowStackIcon } from "../icons";
import { useI18n } from "../i18n";
import { useGlassElementHost } from "../glass-engine/useGlassEngine";
import { useThemeTuning } from "../preferences/theme-tuning";

export const OPEN_MOBILE_CONTROLS = "rumahl:mobile-controls";

export function MobileAppNav({ model, onSwitcher, onHome, onStep }: {
  model: MobileNavModel | null;
  onSwitcher: () => void;
  onHome: () => void;
  onStep: (direction: 1 | -1) => void;
}) {
  const { t } = useI18n();
  const { tuning } = useThemeTuning();
  const hasItems = Boolean(model?.items.length);
  const svgGlass = tuning.mobileNavSvgGlass === true;
  const start = useRef<{ id: number; x: number; y: number } | null>(null);
  const dragged = useRef(false);
  const [host, setHost] = useState<HTMLElement | null>(null);
  // Keep the bar legible over light app content: the widget tint is too
  // saturated for a chrome shelf, so the CSS blends it into the panel colour.
  const material = glassMaterialWithTint(
    { ...GLASS_MATERIALS.widget, radius: 30, bevel: 16, refraction: 28, chroma: 0.14, blur: 2.2 },
    "var(--mobile-nav-glass-tint, rgba(30, 37, 66, 0.1))"
  );
  useGlassElementHost(host, material, svgGlass, "svg");
  return <>
    {model && hasItems ? <div ref={setHost} className="mobile-app-nav" data-engine-glass={svgGlass ? "true" : undefined}>
      <MobileIslandNav
        className="mobile-app-nav__island"
        items={model.items}
        value={model.value}
        onChange={model.onChange}
        label={model.label}
        variant="tabbar"
      />
    </div> : null}
    <nav className="phone-controls" aria-label={t("nav.main")}>
      <button type="button" aria-label={t("controlCenter.label")} aria-haspopup="dialog"
        onClick={() => window.dispatchEvent(new Event(OPEN_MOBILE_CONTROLS))}><SlidersIcon /></button>
      <button type="button" className="phone-home" aria-label={t("nav.home")}
        onPointerDown={event => {
          if (!event.isPrimary || event.button !== 0) return;
          dragged.current = false;
          start.current = { id: event.pointerId, x: event.clientX, y: event.clientY };
          event.currentTarget.setPointerCapture?.(event.pointerId);
        }}
        onPointerCancel={() => { start.current = null; }}
        onPointerUp={event => {
          const point = start.current;
          if (!point || event.pointerId !== point.id) return;
          start.current = null;
          const dx = event.clientX - point.x, dy = event.clientY - point.y;
          dragged.current = Math.hypot(dx, dy) > 10;
          if (Math.abs(dx) > Math.abs(dy)) {
            if (Math.abs(dx) >= 38) onStep(dx < 0 ? 1 : -1);
          } else if (dy <= -32) onHome();
        }}
        onClick={event => { if (!dragged.current || event.detail === 0) onHome(); }}
      />
      <button type="button" className="phone-switcher" aria-label={t("switcher.title")} onClick={onSwitcher}>
        <WindowStackIcon aria-hidden="true" />
      </button>
    </nav>
  </>;
}
