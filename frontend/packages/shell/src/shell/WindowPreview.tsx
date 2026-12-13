import { useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { captureStreamStill, cloneWindowPreview, streamStillPreview } from "./window-preview";

/** Last decodable frame per window, so a brief stream hiccup keeps the still. */
const lastStreamStill = new Map<string, string>();

export function WindowPreview({ windowId, fallback }: { windowId: string; fallback: ReactNode }) {
  const host = useRef<HTMLDivElement>(null);
  const [available, setAvailable] = useState(false);
  useLayoutEffect(() => {
    const target = host.current;
    if (!target) return;
    let attempts = 0;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let copy: HTMLElement | null = null;
    let observer: ResizeObserver | null = null;
    let width = 400;
    let height = 640;
    const sourceFor = () => [...document.querySelectorAll<HTMLElement>(".window-layer [data-window-id]")]
      .find(element => element.dataset.windowId === windowId)?.querySelector<HTMLElement>(".shell-window__content") ?? null;
    const attach = () => {
      const source = sourceFor();
      if (!source) { if (attempts++ < 20) timer = setTimeout(attach, 100); return; }
      // Do not freeze the loading skeleton or a stream iframe before its first
      // frame. Retry briefly, then fall back to the app icon.
      if (!(source.textContent ?? "").trim() && !source.querySelector("iframe")) {
        if (attempts++ < 20) timer = setTimeout(attach, 100);
        return;
      }
      // Capture the app only once its first content pass has replaced the
      // loading placeholders; otherwise the still freezes the skeleton.
      if (source.querySelector(".store-skeleton, .stream-surface--loading, [aria-busy='true']")) {
        if (attempts++ < 200) timer = setTimeout(attach, 100);
        return;
      }
      const still = captureStreamStill(source);
      if (still) lastStreamStill.set(windowId, still);
      copy = cloneWindowPreview(source);
      if (!copy) {
        const cached = still ?? lastStreamStill.get(windowId);
        copy = cached ? streamStillPreview(cached) : null;
      }
      if (!copy) { if (attempts++ < 20) timer = setTimeout(attach, 100); return; }
      width = source.clientWidth || 400;
      height = source.clientHeight || 640;
      copy.style.width = `${width}px`;
      copy.style.height = `${height}px`;
      copy.style.overflow = "hidden";
      copy.style.pointerEvents = "none";
      copy.style.transformOrigin = "top left";
      target.append(copy);
      const resize = () => { if (copy) copy.style.transform = `scale(${target.clientWidth / width})`; };
      resize();
      observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(resize);
      observer?.observe(target);
      setAvailable(true);
    };
    attach();
    return () => {
      if (timer !== undefined) clearTimeout(timer);
      observer?.disconnect();
      copy?.remove();
    };
  }, [windowId]);
  return <div className="app-switcher__preview" aria-hidden="true" inert>
    <div ref={host} className="app-switcher__snapshot" />
    {!available ? <div className="app-switcher__fallback">{fallback}</div> : null}
  </div>;
}
