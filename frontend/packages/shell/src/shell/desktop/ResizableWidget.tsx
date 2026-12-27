import { useEffect, useRef, useState, type PointerEvent } from "react";
import { ResizeCorner } from "../../components/ResizeCorner";
import { useI18n } from "../../i18n";
import { useShell } from "../ShellContext";
import { WidgetCard, type DashboardWidget } from "./DesktopWidgets";
import type { GridCell, GridSpan } from "./free-grid";

interface Props {
  widget: DashboardWidget;
  cell: GridCell | undefined;
  span: GridSpan;
  cells: Record<string, GridCell>;
  spans: Record<string, GridSpan>;
  cols: number;
  rows: number;
  stepX: number;
  stepY: number;
  gap: number;
  onResize: (span: GridSpan) => void;
  onActivate: () => void;
}

/** A widget owns its resize grip; the grid continues to own cell occupancy. */
export function ResizableWidget({ widget, cell, span, cells, spans, cols, rows, stepX, stepY, gap, onResize, onActivate }: Props) {
  const { t } = useI18n();
  const { glassActive } = useShell();
  const [active, setActive] = useState(false);
  const host = useRef<HTMLDivElement>(null);
  const press = useRef<{ timer: number; pointer: number; x: number; y: number } | null>(null);
  const resize = useRef<{
    pointer: number; x: number; y: number; next: GridSpan;
    slot: HTMLElement; width: string; height: string;
  } | null>(null);

  function cancelPress() {
    if (!press.current) return;
    window.clearTimeout(press.current.timer);
    press.current = null;
  }

  useEffect(() => {
    if (!active) return;
    const dismiss = (event: globalThis.PointerEvent) => {
      if (!host.current?.contains(event.target as Node)) setActive(false);
    };
    const escape = (event: KeyboardEvent) => { if (event.key === "Escape") setActive(false); };
    window.addEventListener("pointerdown", dismiss, true);
    window.addEventListener("keydown", escape);
    return () => {
      window.removeEventListener("pointerdown", dismiss, true);
      window.removeEventListener("keydown", escape);
    };
  }, [active]);
  useEffect(() => cancelPress, []);

  function activate() {
    onActivate();
    setActive(true);
  }

  const size = { cols: Math.min(cols, span.cols), rows: Math.min(rows, span.rows) };
  function allowed(next: GridSpan) {
    if (!cell || next.cols < 1 || next.rows < 1 || cell.col + next.cols > cols || cell.row % rows + next.rows > rows) return false;
    return Object.entries(cells).every(([id, other]) => {
      if (id === widget.id) return true;
      const footprint = spans[id] ?? { cols: 1, rows: 1 };
      return cell.col + next.cols <= other.col || other.col + Math.min(cols, footprint.cols) <= cell.col ||
        cell.row + next.rows <= other.row || other.row + Math.min(rows, footprint.rows) <= cell.row;
    });
  }

  function startResize(event: PointerEvent<HTMLButtonElement>) {
    if (event.button !== 0) return;
    event.preventDefault();
    event.stopPropagation();
    const slot = host.current?.parentElement;
    if (!slot) return;
    resize.current = {
      pointer: event.pointerId, x: event.clientX, y: event.clientY, next: size,
      slot, width: slot.style.width, height: slot.style.height
    };
    event.currentTarget.focus();
    event.currentTarget.setPointerCapture?.(event.pointerId);
  }
  function moveResize(event: PointerEvent<HTMLButtonElement>) {
    const current = resize.current;
    if (!current || current.pointer !== event.pointerId || !cell) return;
    event.stopPropagation();
    const next = {
      cols: Math.max(1, Math.min(cols - cell.col, size.cols + Math.round((event.clientX - current.x) / stepX))),
      rows: Math.max(1, Math.min(rows - cell.row % rows, size.rows + Math.round((event.clientY - current.y) / stepY)))
    };
    if (!allowed(next)) return;
    current.next = next;
    current.slot.style.width = `${next.cols * stepX - gap}px`;
    current.slot.style.height = `${next.rows * stepY - gap}px`;
  }
  function finishResize(event: PointerEvent<HTMLButtonElement>) {
    const current = resize.current;
    if (!current || current.pointer !== event.pointerId) return;
    event.stopPropagation();
    resize.current = null;
    current.slot.style.width = current.width;
    current.slot.style.height = current.height;
    if (event.type === "pointerup" && (current.next.cols !== size.cols || current.next.rows !== size.rows)) onResize(current.next);
  }

  return <div ref={host} className="workspace-widget" data-resizing={active || undefined}
    role="group" aria-label={widget.title} tabIndex={0}
    onKeyDown={event => {
      if (event.target !== event.currentTarget || (event.key !== "ContextMenu" && !(event.shiftKey && event.key === "F10"))) return;
      event.preventDefault();
      event.stopPropagation();
      activate();
    }}
    onContextMenu={event => {
      event.preventDefault();
      event.stopPropagation();
      activate();
    }}
    onPointerDown={event => {
      if (event.pointerType !== "touch" || (event.target as Element).closest("a, button, input, select, textarea")) return;
      cancelPress();
      press.current = {
        pointer: event.pointerId, x: event.clientX, y: event.clientY,
        timer: window.setTimeout(() => { press.current = null; activate(); }, 420)
      };
    }}
    onPointerMove={event => {
      const current = press.current;
      if (current?.pointer === event.pointerId && Math.hypot(event.clientX - current.x, event.clientY - current.y) > 8) cancelPress();
    }}
    onPointerUp={cancelPress} onPointerCancel={cancelPress}>
    <WidgetCard widget={widget} />
    {active ? <button className="workspace-widget__grip" type="button" aria-label={t("desktop.widgets.resize", { title: widget.title })}
      title={t("desktop.widgets.resize", { title: widget.title })}
      onPointerDown={startResize} onPointerMove={moveResize} onPointerUp={finishResize} onPointerCancel={finishResize} onLostPointerCapture={finishResize}
      onKeyDown={event => {
        const next = {
          cols: size.cols + Number(event.key === "ArrowRight") - Number(event.key === "ArrowLeft"),
          rows: size.rows + Number(event.key === "ArrowDown") - Number(event.key === "ArrowUp")
        };
        if (next.cols === size.cols && next.rows === size.rows) return;
        event.preventDefault();
        event.stopPropagation();
        if (allowed(next)) onResize(next);
      }}><ResizeCorner corner="se" className="resize-corner-stroke workspace-widget__corner" glass={glassActive ?? false} /></button> : null}
  </div>;
}
