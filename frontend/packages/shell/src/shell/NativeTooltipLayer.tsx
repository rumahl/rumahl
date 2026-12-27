import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";

interface TooltipState {
  text: string;
  rect: DOMRect;
}

const SKIP_TAGS = new Set(["IFRAME", "TITLE", "SCRIPT", "STYLE", "TEMPLATE"]);
const HOVER_DELAY = 350;
const TITLE_ATTR = "title";
const DATA_TITLE = "data-rumahl-title";
const migrating = new WeakSet<Element>();

function migrateTitle(element: Element) {
  if (SKIP_TAGS.has(element.tagName.toUpperCase())) return;
  const raw = element.getAttribute(TITLE_ATTR);
  if (raw === null || !raw.trim()) return;
  if (element.getAttribute(DATA_TITLE) !== raw) element.setAttribute(DATA_TITLE, raw);
  // The browser only draws its native tooltip for a non-empty title attribute,
  // so store the text on our own attribute and leave no native title behind.
  migrating.add(element);
  element.removeAttribute(TITLE_ATTR);
}

function scanTitles(root: ParentNode) {
  if (root instanceof Element) migrateTitle(root);
  root.querySelectorAll?.("[title]").forEach(migrateTitle);
}

function titleHost(target: EventTarget | null): Element | null {
  if (!(target instanceof Element)) return null;
  const host = target.closest(`[${DATA_TITLE}], [${TITLE_ATTR}]`);
  if (!host || SKIP_TAGS.has(host.tagName.toUpperCase())) return null;
  if (host.closest("[data-rumahl-tooltip-ignore]")) return null;
  const text = host.getAttribute(DATA_TITLE)?.trim() || host.getAttribute(TITLE_ATTR)?.trim();
  return text ? host : null;
}

/**
 * Presents title attributes with the rumahl OS tooltip surface. Native titles
 * are migrated to `data-rumahl-title` so the browser never paints its own
 * tooltip, including for dynamically added or already hovered elements.
 */
export function NativeTooltipLayer() {
  const [tip, setTip] = useState<TooltipState | null>(null);
  const popupRef = useRef<HTMLDivElement>(null);
  const timer = useRef<number | null>(null);
  const active = useRef<{ element: Element; source: "hover" | "focus" } | null>(null);

  const clearTimer = () => {
    if (timer.current !== null) {
      window.clearTimeout(timer.current);
      timer.current = null;
    }
  };

  const hide = () => {
    clearTimer();
    active.current = null;
    setTip(null);
  };

  useEffect(() => {
    const show = (element: Element, source: "hover" | "focus") => {
      migrateTitle(element);
      const text = element.getAttribute(DATA_TITLE)?.trim();
      if (!text) return;
      clearTimer();
      if (active.current?.element !== element) setTip(null);
      active.current = { element, source };
      if (source === "focus") {
        setTip({ text, rect: element.getBoundingClientRect() });
        return;
      }
      timer.current = window.setTimeout(() => {
        if (active.current?.element === element && element.isConnected) {
          setTip({ text, rect: element.getBoundingClientRect() });
        }
      }, HOVER_DELAY);
    };

    const insideActive = (target: EventTarget | null) => {
      const current = active.current;
      return !!current && target instanceof Node && current.element.contains(target);
    };

    const onPointerOver = (event: PointerEvent) => {
      if (event.pointerType === "touch") return;
      const host = titleHost(event.target);
      if (!host) {
        if (insideActive(event.target)) return;
        if (active.current?.source === "hover") hide();
        return;
      }
      if (active.current?.element === host) return;
      if (active.current?.source === "focus" && insideActive(event.target)) return;
      show(host, "hover");
    };

    const onPointerOut = (event: PointerEvent) => {
      const current = active.current;
      if (!current || current.source !== "hover") return;
      if (event.relatedTarget instanceof Node && current.element.contains(event.relatedTarget)) return;
      hide();
    };

    const onFocusIn = (event: FocusEvent) => {
      const host = titleHost(event.target);
      if (!host || active.current?.element === host) return;
      // Pointer-focused controls have :focus without :focus-visible; only
      // keyboard focus should force the tooltip open immediately.
      try {
        if (!host.matches(":focus-visible")) return;
      } catch { /* older engines fall back to showing the hint */ }
      show(host, "focus");
    };

    const onFocusOut = (event: FocusEvent) => {
      const current = active.current;
      if (!current || current.source !== "focus") return;
      if (event.relatedTarget instanceof Node && current.element.contains(event.relatedTarget)) return;
      hide();
    };

    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") hide();
    };
    const onPointerDown = () => hide();

    const observer = typeof MutationObserver === "undefined" ? null : new MutationObserver((records) => {
      for (const record of records) {
        if (record.type === "attributes") {
          const element = record.target;
          if (!(element instanceof Element) || record.attributeName !== TITLE_ATTR) continue;
          if (element.hasAttribute(TITLE_ATTR)) {
            migrateTitle(element);
          } else if (migrating.has(element)) {
            migrating.delete(element);
          } else {
            // React removed the title prop entirely: drop the stale hint too.
            element.removeAttribute(DATA_TITLE);
            if (active.current?.element === element) hide();
          }
        } else if (record.type === "childList") {
          for (const node of record.addedNodes) {
            if (node instanceof Element) scanTitles(node);
          }
        }
      }
    });
    observer?.observe(document.body, {
      childList: true,
      subtree: true,
      attributes: true,
      attributeFilter: [TITLE_ATTR]
    });
    scanTitles(document.body);

    document.addEventListener("pointerover", onPointerOver, true);
    document.addEventListener("pointerout", onPointerOut, true);
    document.addEventListener("focusin", onFocusIn, true);
    document.addEventListener("focusout", onFocusOut, true);
    document.addEventListener("pointerdown", onPointerDown, true);
    window.addEventListener("keydown", onKey);
    window.addEventListener("resize", hide);
    window.addEventListener("scroll", hide, true);
    return () => {
      document.removeEventListener("pointerover", onPointerOver, true);
      document.removeEventListener("pointerout", onPointerOut, true);
      document.removeEventListener("focusin", onFocusIn, true);
      document.removeEventListener("focusout", onFocusOut, true);
      document.removeEventListener("pointerdown", onPointerDown, true);
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("resize", hide);
      window.removeEventListener("scroll", hide, true);
      observer?.disconnect();
      clearTimer();
      active.current = null;
    };
  }, []);

  useLayoutEffect(() => {
    const popup = popupRef.current;
    if (!tip || !popup) return;
    const margin = 12;
    const gap = 8;
    const width = popup.offsetWidth;
    const height = popup.offsetHeight;
    const above = tip.rect.top >= height + gap + margin;
    const left = Math.max(margin, Math.min(tip.rect.left + tip.rect.width / 2 - width / 2, window.innerWidth - width - margin));
    const top = above ? tip.rect.top - gap - height : tip.rect.bottom + gap;
    popup.style.left = `${left}px`;
    popup.style.top = `${top}px`;
    popup.dataset.placement = above ? "above" : "below";
  }, [tip]);

  if (!tip || typeof document === "undefined") return null;
  const container = document.querySelector(".shell") ?? document.body;
  return createPortal(
    <div ref={popupRef} className="rumahl-tooltip rumahl-tooltip-layer" role="tooltip" style={{ position: "fixed", inset: "auto", zIndex: 1200 }}>
      {tip.text}
    </div>,
    container,
  );
}
