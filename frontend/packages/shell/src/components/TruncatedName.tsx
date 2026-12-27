import { useEffect, useRef, useState, type ComponentProps } from "react";
import { createPortal } from "react-dom";

interface TooltipState { kind: "hover" | "click"; rect: DOMRect }

/**
 * A single-line name label with ellipsis. When the text is actually clipped,
 * a slow hover shows the full name as a tooltip and a click pins it open.
 */
export function TruncatedName({ text, className, ...rest }: Omit<ComponentProps<"span">, "children" | "ref"> & { text: string }) {
  const labelRef = useRef<HTMLSpanElement>(null);
  const [tip, setTip] = useState<TooltipState | null>(null);

  useEffect(() => { setTip(null); }, [text]);

  useEffect(() => {
    const label = labelRef.current;
    if (!label) return;
    const item = label.closest<HTMLElement>(".desktop-icon, .app-tile, .launcher-row, .files-row, .files-tile") ?? label;
    let hoverTimer: number | undefined;
    let pressAt: { x: number; y: number } | null = null;
    const truncated = () => label.scrollWidth > label.clientWidth + 1;
    const rectOf = () => item.getBoundingClientRect();
    const enter = () => {
      if (!truncated()) return;
      window.clearTimeout(hoverTimer);
      hoverTimer = window.setTimeout(() => {
        if (label.isConnected && truncated()) setTip((current) => current?.kind === "click" ? current : { kind: "hover", rect: rectOf() });
      }, 420);
    };
    const leave = () => {
      window.clearTimeout(hoverTimer);
      setTip((current) => current?.kind === "hover" ? null : current);
    };
    const windowPointerDown = (event: PointerEvent) => {
      const target = event.target;
      if (!(target instanceof Node) || !item.contains(target)) {
        pressAt = null;
        setTip(null);
        return;
      }
      pressAt = { x: event.clientX, y: event.clientY };
    };
    const windowClick = (event: MouseEvent) => {
      const target = event.target;
      if (!(target instanceof Node) || !item.contains(target)) return;
      const press = pressAt;
      pressAt = null;
      if (!truncated()) return;
      if (press && Math.hypot(event.clientX - press.x, event.clientY - press.y) > 8) return;
      window.clearTimeout(hoverTimer);
      setTip({ kind: "click", rect: rectOf() });
    };
    item.addEventListener("pointerenter", enter);
    item.addEventListener("pointerleave", leave);
    window.addEventListener("pointerdown", windowPointerDown, true);
    window.addEventListener("click", windowClick, true);
    return () => {
      window.clearTimeout(hoverTimer);
      item.removeEventListener("pointerenter", enter);
      item.removeEventListener("pointerleave", leave);
      window.removeEventListener("pointerdown", windowPointerDown, true);
      window.removeEventListener("click", windowClick, true);
    };
  }, [text]);

  useEffect(() => {
    if (!tip) return;
    const onKey = (event: KeyboardEvent) => { if (event.key === "Escape") setTip(null); };
    const onResize = () => setTip(null);
    window.addEventListener("keydown", onKey);
    window.addEventListener("resize", onResize);
    window.addEventListener("scroll", onResize, true);
    return () => {
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("resize", onResize);
      window.removeEventListener("scroll", onResize, true);
    };
  }, [tip]);

  return <>
    <span ref={labelRef} className={className} {...rest}>{text}</span>
    {tip ? createPortal(
      <div className="name-tooltip" role="tooltip" data-kind={tip.kind}
        ref={(element) => {
          if (!element) return;
          const rect = tip.rect;
          const above = rect.top > 78;
          const half = Math.min((element.offsetWidth || 200) / 2, Math.max(0, window.innerWidth / 2 - 12));
          const center = rect.left + rect.width / 2;
          element.dataset.placement = above ? "above" : "below";
          element.style.left = `${Math.min(window.innerWidth - half - 12, Math.max(half + 12, center))}px`;
          element.style.top = above ? `${rect.top - 8}px` : `${rect.bottom + 8}px`;
        }}>{text}</div>,
      document.body
    ) : null}
  </>;
}
