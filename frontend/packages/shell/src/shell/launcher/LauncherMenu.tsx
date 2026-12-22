import { useEffect, useLayoutEffect, useRef, type ReactNode } from "react";
import { createPortal } from "react-dom";

export interface LauncherMenuItem {
  label: string;
  icon?: ReactNode;
  danger?: boolean;
  disabled?: boolean;
  onSelect: () => void;
}

/** A small context menu for launcher items (apps, folders, empty space). */
export function LauncherMenu({ x, y, items, onClose }: { x: number; y: number; items: LauncherMenuItem[]; onClose: () => void }) {
  useEffect(() => {
    const close = () => onClose();
    const onKey = (event: KeyboardEvent) => { if (event.key === "Escape") onClose(); };
    window.addEventListener("pointerdown", close);
    window.addEventListener("blur", close);
    window.addEventListener("resize", close);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("pointerdown", close);
      window.removeEventListener("blur", close);
      window.removeEventListener("resize", close);
      window.removeEventListener("keydown", onKey);
    };
  }, [onClose]);
  const ref = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const element = ref.current;
    if (!element) return;
    const margin = 8;
    element.style.left = "0px";
    element.style.top = "0px";
    const width = element.offsetWidth;
    const height = element.offsetHeight;
    element.style.left = `${Math.max(margin, Math.min(x, window.innerWidth - width - margin))}px`;
    element.style.top = `${Math.max(margin, Math.min(y, window.innerHeight - height - margin))}px`;
  }, [x, y]);
  if (typeof document === "undefined") return null;
  return createPortal(
    <div ref={ref} className="desktop-menu" role="menu"
      onPointerDown={(event) => event.stopPropagation()}>
      {items.map((item) => <button key={item.label} role="menuitem" type="button" className={item.danger ? "is-danger" : undefined} disabled={item.disabled}
        onClick={() => { item.onSelect(); onClose(); }}>{item.icon}{item.label}</button>)}
    </div>,
    document.body
  );
}
