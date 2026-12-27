import { useId, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import { useI18n } from "../../i18n";
import { GridViewIcon, ListViewIcon } from "./icons";

type FileView = "grid" | "list";

/**
 * Segmented grid/list choice. Two native radios make the active view explicit
 * to assistive technology ("Grid view, selected") while the thumb keeps the
 * switch's slide ergonomics. Arrow keys move between the radios natively.
 */
export function ViewSwitch({ view, onView }: { view: FileView; onView: (view: FileView) => void }) {
  const { t } = useI18n();
  const name = useId();
  const groupRef = useRef<HTMLDivElement>(null);
  const drag = useRef<{ id: number; startX: number; moved: boolean } | null>(null);
  const suppressClick = useRef(false);
  const [dragging, setDragging] = useState(false);
  const [preview, setPreview] = useState<FileView | null>(null);

  // Pick by horizontal half of the switch: dragging stays reliable even when
  // the pointer drifts slightly above or below the compact pill.
  const optionAt = (x: number): FileView | null => {
    const group = groupRef.current;
    if (!group) return null;
    const rect = group.getBoundingClientRect();
    if (!rect.width) return null;
    return x < rect.left + rect.width / 2 ? "grid" : "list";
  };

  const finishDrag = (event: ReactPointerEvent<HTMLDivElement>, commit: boolean) => {
    const current = drag.current;
    if (!current || current.id !== event.pointerId) return;
    drag.current = null;
    if (event.currentTarget.hasPointerCapture?.(event.pointerId)) {
      event.currentTarget.releasePointerCapture(event.pointerId);
    }
    const target = optionAt(event.clientX);
    event.currentTarget.style.removeProperty("--files-view-thumb-x");
    setDragging(false);
    setPreview(null);
    if (!current.moved) return;
    suppressClick.current = true;
    if (!commit) return;
    if (target && target !== view) onView(target);
    groupRef.current?.querySelector<HTMLInputElement>(`input[value="${target ?? view}"]`)?.focus({ preventScroll: true });
  };

  return <div
    ref={groupRef}
    className="files-view-switch"
    role="radiogroup"
    aria-label={t("files.view")}
    title={`${t("files.gridView")} / ${t("files.listView")}`}
    data-dragging={dragging ? "true" : undefined}
    data-drag-preview={preview ?? undefined}
    onClickCapture={(event) => {
      if (suppressClick.current && event.detail !== 0) {
        suppressClick.current = false;
        event.preventDefault();
        event.stopPropagation();
      }
    }}
    onPointerDown={(event) => {
      suppressClick.current = false;
      if (event.button !== 0 || event.isPrimary === false) return;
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
      const optionWidth = Number.parseFloat(getComputedStyle(group).getPropertyValue("--files-view-option-width")) || 30;
      const left = Math.max(3, Math.min(3 + optionWidth, event.clientX - rect.left - optionWidth / 2));
      group.style.setProperty("--files-view-thumb-x", `${left - 3}px`);
      setPreview(optionAt(event.clientX));
    }}
    onPointerUp={(event) => finishDrag(event, true)}
    onPointerCancel={(event) => finishDrag(event, false)}
    onLostPointerCapture={(event) => finishDrag(event, false)}
  >
    <input
      id={`${name}-grid`}
      className="files-view-switch__radio"
      type="radio"
      name={name}
      value="grid"
      checked={view === "grid"}
      onChange={() => onView("grid")}
      aria-label={t("files.gridView")}
    />
    <label className="files-view-switch__icon files-view-switch__icon--grid" htmlFor={`${name}-grid`} title={t("files.gridView")}>
      <GridViewIcon />
    </label>
    <input
      id={`${name}-list`}
      className="files-view-switch__radio"
      type="radio"
      name={name}
      value="list"
      checked={view === "list"}
      onChange={() => onView("list")}
      aria-label={t("files.listView")}
    />
    <label className="files-view-switch__icon files-view-switch__icon--list" htmlFor={`${name}-list`} title={t("files.listView")}>
      <ListViewIcon />
    </label>
    <span className="files-view-switch__thumb" aria-hidden="true" />
  </div>;
}
