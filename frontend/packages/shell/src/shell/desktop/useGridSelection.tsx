import { useRef, useState, type PointerEvent } from "react";
import { rectsIntersect, type SelectionRect } from "./geometry";

export function useGridSelection() {
  const [selected, setSelected] = useState<ReadonlySet<string>>(new Set());
  const [rect, setRect] = useState<SelectionRect | null>(null);
  const start = useRef<{ pointer: number; x: number; y: number; base: ReadonlySet<string> } | null>(null);

  function toggleSelected(id: string, additive: boolean) {
    setSelected(previous => {
      if (!additive) return new Set([id]);
      const next = new Set(previous);
      if (next.has(id)) next.delete(id); else next.add(id);
      return next;
    });
  }

  function begin(event: PointerEvent<HTMLElement>) {
    if (event.button !== 0 || (event.target as Element).closest("[data-grid-id], button, input, select, textarea, a")) return;
    const base = event.metaKey || event.ctrlKey || event.shiftKey ? selected : new Set<string>();
    setSelected(base);
    if (event.pointerType === "touch") return;
    start.current = { pointer: event.pointerId, x: event.clientX, y: event.clientY, base };
    event.currentTarget.setPointerCapture?.(event.pointerId);
  }
  function move(event: PointerEvent<HTMLElement>) {
    const origin = start.current;
    if (!origin || origin.pointer !== event.pointerId) return;
    if ((event.buttons & 1) === 0) { end(); return; }
    const host = event.currentTarget;
    // Keep the marquee in viewport coordinates: it lives in the desktop layer,
    // behind all windows and beneath the top bar and dock, and is not clipped
    // by the shortcut scrollport.
    const x = Math.min(origin.x, event.clientX), y = Math.min(origin.y, event.clientY);
    const width = Math.abs(event.clientX - origin.x), height = Math.abs(event.clientY - origin.y);
    if (!rect && width + height < 6) return;
    setRect({ x, y, width, height });
    const next = new Set(origin.base);
    for (const tile of host.querySelectorAll<HTMLElement>("[data-grid-id]")) {
      const area = tile.getBoundingClientRect();
      if (rectsIntersect({ x, y, width, height }, { x: area.left, y: area.top, width: area.width, height: area.height })) {
        next.add(tile.dataset.gridId!);
      }
    }
    setSelected(next);
  }
  function end() { start.current = null; setRect(null); }

  const marquee = rect && <span className="desktop-marquee" aria-hidden="true" ref={element => {
    if (element) Object.assign(element.style, { left: rect.x + "px", top: rect.y + "px", width: rect.width + "px", height: rect.height + "px" });
  }} />;
  return { selected, setSelected, toggleSelected, begin, move, end, marquee };
}
