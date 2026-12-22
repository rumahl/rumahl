import { useEffect, useLayoutEffect, useRef, useState, type ReactNode, type RefObject } from "react";
import { createPortal } from "react-dom";

/**
 * Portals a menu dropdown to `document.body` and positions it under its anchor.
 * Living outside the (backdrop-filtered) top bar lets its own backdrop filter
 * blur the page content behind it.
 */
export function MenuDropdown({ anchor, open, align = "left", role = "menu", className, onClose, children }: {
  anchor: RefObject<HTMLElement | null>;
  open: boolean;
  role?: "menu" | "presentation";
  align?: "left" | "right";
  className?: string;
  onClose?: () => void;
  children: ReactNode;
}) {
  const popup = useRef<HTMLDivElement>(null);
  const [position, setPosition] = useState({ top: 0, left: 0 });
  useLayoutEffect(() => {
    if (!open) return;
    const place = () => {
      const element = anchor.current;
      const menu = popup.current;
      if (!element || !menu) return;
      const rect = element.getBoundingClientRect();
      const left = align === "right" ? rect.right - menu.offsetWidth : rect.left;
      const below = rect.bottom + 5;
      const above = rect.top - menu.offsetHeight - 5;
      const maxTop = window.innerHeight - menu.offsetHeight - 8;
      setPosition({
        left: Math.max(8, Math.min(left, window.innerWidth - menu.offsetWidth - 8)),
        top: Math.max(8, below <= maxTop ? below : above >= 8 ? above : maxTop)
      });
    };
    place();
    window.addEventListener("resize", place);
    window.addEventListener("scroll", place, true);
    return () => { window.removeEventListener("resize", place); window.removeEventListener("scroll", place, true); };
  }, [open, align, anchor]);
  useEffect(() => {
    if (!open || !onClose) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !event.defaultPrevented) { event.preventDefault(); onClose(); }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [open, onClose]);
  if (!open || typeof document === "undefined") return null;
  return createPortal(
    <div ref={popup} className={className} role={role} data-align={align} style={{ position: "fixed", ...position, right: "auto", width: "max-content", maxWidth: "calc(100vw - 16px)", zIndex: 120 }}>{children}</div>,
    document.body
  );
}
