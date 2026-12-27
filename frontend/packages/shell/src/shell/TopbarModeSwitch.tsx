import { useEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import { DesktopIcon, GridIcon } from "../icons";
import { useI18n } from "../i18n";

type ShellModeChoice = "desktop" | "launcher";

/** Top-bar Desktop / Launcher selection group with a draggable shared pill. */
export function TopbarModeSwitch({ mode, onSelect, disabled = false }: {
  mode: string;
  onSelect: (mode: ShellModeChoice) => void;
  disabled?: boolean;
}) {
  const { t } = useI18n();
  const groupRef = useRef<HTMLDivElement>(null);
  const drag = useRef<{ id: number; startX: number; moved: boolean } | null>(null);
  const suppressClick = useRef(false);
  const [dragging, setDragging] = useState(false);
  const [preview, setPreview] = useState<ShellModeChoice | null>(null);
  const selected = preview ?? (mode === "launcher" ? "launcher" : mode === "desktop" ? "desktop" : null);

  const optionAt = (x: number, y: number): ShellModeChoice | null => {
    const buttons = groupRef.current?.querySelectorAll<HTMLButtonElement>("button[data-mode]:not(:disabled)");
    if (!buttons) return null;
    for (const button of buttons) {
      const rect = button.getBoundingClientRect();
      if (x >= rect.left && x <= rect.right && y >= rect.top && y <= rect.bottom) {
        return button.dataset.mode as ShellModeChoice;
      }
    }
    return null;
  };

  useEffect(() => {
    const group = groupRef.current;
    if (!group) return;
    const measure = () => {
      const active = group.querySelector<HTMLButtonElement>('button[data-mode][aria-pressed="true"]');
      group.dataset.hasSelection = active ? "true" : "false";
      if (dragging || !active) return;
      group.style.setProperty("--selection-left", `${active.offsetLeft}px`);
      group.style.setProperty("--selection-width", `${active.offsetWidth}px`);
    };
    measure();
    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(measure);
    observer?.observe(group);
    group.querySelectorAll("button").forEach((button) => observer?.observe(button));
    window.addEventListener("resize", measure);
    return () => {
      observer?.disconnect();
      window.removeEventListener("resize", measure);
    };
  }, [mode, dragging]);

  const finishDrag = (event: ReactPointerEvent<HTMLDivElement>, commit: boolean) => {
    const current = drag.current;
    if (!current || current.id !== event.pointerId) return;
    drag.current = null;
    if (event.currentTarget.hasPointerCapture?.(event.pointerId)) {
      event.currentTarget.releasePointerCapture(event.pointerId);
    }
    const target = optionAt(event.clientX, event.clientY);
    setDragging(false);
    setPreview(null);
    if (!current.moved) return;
    suppressClick.current = true;
    if (!commit || !target) return;
    const button = event.currentTarget.querySelector<HTMLButtonElement>(`button[data-mode="${target}"]`);
    button?.focus({ preventScroll: true });
    if (target !== mode) onSelect(target);
  };

  const button = (value: ShellModeChoice, label: string, icon: React.ReactNode) => <button
    className="topbar__button"
    type="button"
    data-mode={value}
    aria-pressed={mode === value}
    aria-label={label}
    title={label}
    disabled={disabled}
    onClick={() => onSelect(value)}
  >{icon}</button>;

  return <div
    ref={groupRef}
    className="topbar__mode"
    role="group"
    aria-label={t("mode.label")}
    data-draggable="true"
    data-dragging={dragging ? "true" : undefined}
    data-drag-preview={preview ?? undefined}
    data-selection={selected ?? undefined}
    onClickCapture={(event) => {
      if (suppressClick.current && event.detail !== 0) {
        suppressClick.current = false;
        event.preventDefault();
        event.stopPropagation();
      }
    }}
    onPointerDown={(event) => {
      suppressClick.current = false;
      if (disabled || event.button !== 0 || event.isPrimary === false) return;
      const target = event.target instanceof Element ? event.target.closest("button") : null;
      if (target?.matches(":disabled")) return;
      drag.current = { id: event.pointerId, startX: event.clientX, moved: false };
    }}
    onPointerMove={(event) => {
      const current = drag.current;
      if (!current || current.id !== event.pointerId) return;
      current.moved ||= Math.abs(event.clientX - current.startX) > 4;
      if (!current.moved) return;
      const group = event.currentTarget;
      group.setPointerCapture?.(event.pointerId);
      setDragging(true);
      const rect = group.getBoundingClientRect();
      const hovered = optionAt(event.clientX, event.clientY);
      const button = hovered ? group.querySelector<HTMLButtonElement>(`button[data-mode="${hovered}"]`) : null;
      const fallback = group.querySelector<HTMLButtonElement>("button[data-mode]");
      const width = button?.offsetWidth ?? fallback?.offsetWidth ?? 30;
      const left = Math.max(0, Math.min(event.clientX - rect.left - width / 2, group.clientWidth - width));
      group.dataset.hasSelection = "true";
      group.style.setProperty("--selection-left", `${left}px`);
      group.style.setProperty("--selection-width", `${width}px`);
      setPreview(hovered);
    }}
    onPointerUp={(event) => finishDrag(event, true)}
    onPointerCancel={(event) => finishDrag(event, false)}
    onLostPointerCapture={(event) => finishDrag(event, false)}
  >
    {button("desktop", t("mode.desktop"), <DesktopIcon />)}
    {button("launcher", t("mode.launcher"), <GridIcon />)}
  </div>;
}
