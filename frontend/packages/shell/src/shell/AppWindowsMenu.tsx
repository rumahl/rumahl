import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
  type MouseEvent as ReactMouseEvent,
  type PointerEvent as ReactPointerEvent,
  type ReactNode
} from "react";
import { createPortal } from "react-dom";
import { Button } from "@rumahl/ui/components";
import { useI18n } from "../i18n";
import { WindowCloseIcon, WindowStackIcon } from "../icons";
import type { ShellWindow } from "../shell-state";
import { fetchStreamWindows, sendStreamWindowAction, type StreamWindowInfo } from "../stream-client";
import { useShell } from "./ShellContext";
import { WindowPreview } from "./WindowPreview";

/**
 * Interaction surface shared by the dock, the mobile dock, the launcher and
 * the Start menu. A running app exposes its windows on right click, on a touch
 * long press and (when `hoverPreview` is set) on pointer hover. Every window
 * can be brought forward or closed from the same card.
 */
export interface AppWindowsMenuHandlers {
  onContextMenu: (event: ReactMouseEvent<HTMLElement>) => void;
  onPointerDown: (event: ReactPointerEvent<HTMLElement>) => void;
  onPointerMove: (event: ReactPointerEvent<HTMLElement>) => void;
  onPointerUp: (event: ReactPointerEvent<HTMLElement>) => void;
  onPointerCancel: (event: ReactPointerEvent<HTMLElement>) => void;
  onPointerEnter: (event: ReactPointerEvent<HTMLElement>) => void;
  onPointerLeave: (event: ReactPointerEvent<HTMLElement>) => void;
  onClickCapture: (event: ReactMouseEvent<HTMLElement>) => void;
  onKeyDown: (event: ReactKeyboardEvent<HTMLElement>) => void;
}

const LONG_PRESS_MS = 460;
const HOVER_DELAY_MS = 340;
const CLOSE_DELAY_MS = 140;
const MOVE_TOLERANCE = 10;

interface OpenMenu {
  hover: boolean;
  anchor: HTMLElement;
  mouse: { x: number; y: number };
}

export function AppWindowsMenu({ windows, title, hoverPreview = false, streamId, children }: {
  windows: readonly ShellWindow[];
  title: string;
  hoverPreview?: boolean;
  streamId?: string;
  children: (handlers: AppWindowsMenuHandlers) => ReactNode;
}) {
  const [menu, setMenu] = useState<OpenMenu | null>(null);
  const hoverTimer = useRef<number | undefined>(undefined);
  const closeTimer = useRef<number | undefined>(undefined);
  const press = useRef<{ timer: number; pointer: number; x: number; y: number } | null>(null);
  const suppressClick = useRef(false);
  const running = windows.length > 0;

  const open = useCallback((anchor: HTMLElement, hover: boolean, mouse: { x: number; y: number }) => {
    if (hoverTimer.current !== undefined) {
      window.clearTimeout(hoverTimer.current);
      hoverTimer.current = undefined;
    }
    if (closeTimer.current !== undefined) {
      window.clearTimeout(closeTimer.current);
      closeTimer.current = undefined;
    }
    setMenu({ hover, anchor, mouse });
  }, []);

  const close = useCallback(() => {
    if (closeTimer.current !== undefined) window.clearTimeout(closeTimer.current);
    closeTimer.current = undefined;
    setMenu(null);
  }, []);

  const scheduleClose = useCallback(() => {
    if (closeTimer.current !== undefined) window.clearTimeout(closeTimer.current);
    closeTimer.current = window.setTimeout(() => setMenu(null), CLOSE_DELAY_MS);
  }, []);

  const keepOpen = useCallback(() => {
    if (closeTimer.current !== undefined) {
      window.clearTimeout(closeTimer.current);
      closeTimer.current = undefined;
    }
  }, []);

  useEffect(() => () => {
    if (hoverTimer.current !== undefined) window.clearTimeout(hoverTimer.current);
    if (closeTimer.current !== undefined) window.clearTimeout(closeTimer.current);
    if (press.current) window.clearTimeout(press.current.timer);
  }, []);

  const handlers: AppWindowsMenuHandlers = {
    onContextMenu: (event) => {
      // Dock-like surfaces never show the browser's context menu, with or
      // without a running window.
      event.preventDefault();
      if (!running) return;
      event.stopPropagation();
      open(event.currentTarget, false, { x: event.clientX, y: event.clientY });
    },
    onPointerDown: (event) => {
      if (!running || event.pointerType !== "touch" || event.button !== 0) return;
      // The dock/launcher owns this touch; do not let a container long press
      // open the launcher's edit mode at the same time.
      event.stopPropagation();
      if (press.current) window.clearTimeout(press.current.timer);
      const target = event.currentTarget;
      const mouse = { x: event.clientX, y: event.clientY };
      press.current = {
        pointer: event.pointerId,
        x: event.clientX,
        y: event.clientY,
        timer: window.setTimeout(() => {
          press.current = null;
          suppressClick.current = true;
          open(target, false, mouse);
        }, LONG_PRESS_MS)
      };
    },
    onPointerMove: (event) => {
      const active = press.current;
      if (!active || active.pointer !== event.pointerId) return;
      if (Math.abs(event.clientX - active.x) + Math.abs(event.clientY - active.y) > MOVE_TOLERANCE) {
        window.clearTimeout(active.timer);
        press.current = null;
      }
    },
    onPointerUp: (event) => {
      const active = press.current;
      if (!active || active.pointer !== event.pointerId) return;
      window.clearTimeout(active.timer);
      press.current = null;
    },
    onPointerCancel: (event) => {
      const active = press.current;
      if (!active || active.pointer !== event.pointerId) return;
      window.clearTimeout(active.timer);
      press.current = null;
    },
    onPointerEnter: (event) => {
      if (!hoverPreview || !running || menu?.hover || event.pointerType === "touch") return;
      const target = event.currentTarget;
      const mouse = { x: event.clientX, y: event.clientY };
      if (hoverTimer.current !== undefined) window.clearTimeout(hoverTimer.current);
      hoverTimer.current = window.setTimeout(() => open(target, true, mouse), HOVER_DELAY_MS);
    },
    onPointerLeave: (event) => {
      if (event.pointerType === "touch") return;
      if (hoverTimer.current !== undefined) {
        window.clearTimeout(hoverTimer.current);
        hoverTimer.current = undefined;
      }
      if (menu?.hover) scheduleClose();
    },
    onClickCapture: (event) => {
      if (suppressClick.current) {
        suppressClick.current = false;
        event.preventDefault();
        event.stopPropagation();
      }
    },
    onKeyDown: (event) => {
      if (!running) return;
      if (event.key === "ContextMenu" || (event.shiftKey && event.key === "F10")) {
        event.preventDefault();
        open(event.currentTarget, false, {
          x: event.currentTarget.getBoundingClientRect().left + 12,
          y: event.currentTarget.getBoundingClientRect().top
        });
      }
    }
  };

  const portalTarget = menu ? (menu.anchor.closest<HTMLElement>(".shell") ?? document.body) : null;

  return <>
    {children(handlers)}
    {menu && portalTarget ? createPortal(
      <WindowMenuCard
        windows={windows}
        title={title}
        hover={menu.hover}
        anchor={menu.anchor}
        mouse={menu.mouse}
        {...(streamId ? { streamId } : {})}
        onClose={close}
        onKeepOpen={keepOpen}
        onScheduleClose={scheduleClose}
      />,
      portalTarget
    ) : null}
  </>;
}

/** Maps an OS stream window to the guest output it displays (0 = primary). */
function outerWindowDisplay(item: ShellWindow): number {
  const hash = /#display(\d+)$/.exec(item.id);
  const displayNumber = hash
    ? Number(hash[1])
    : Number(new URLSearchParams(item.location?.split("?")[1]?.split("#")[0] ?? "").get("display") ?? "0");
  return Number.isInteger(displayNumber) && displayNumber >= 2 ? displayNumber - 1 : 0;
}

/** Guest toplevels that do not already have an OS window of their own. */
export function extraGuestWindows(
  windows: readonly ShellWindow[],
  guests: readonly StreamWindowInfo[]
): readonly StreamWindowInfo[] {
  if (windows.length === 0 || guests.length === 0) return guests;
  const represented = new Set(windows.map(outerWindowDisplay));
  return guests.filter((guest) => !represented.has(guest.display));
}

function WindowMenuCard({ windows, title, hover, anchor, mouse, streamId, onClose, onKeepOpen, onScheduleClose }: {
  windows: readonly ShellWindow[];
  title: string;
  hover: boolean;
  anchor: HTMLElement;
  mouse: { x: number; y: number };
  streamId?: string;
  onClose: () => void;
  onKeepOpen: () => void;
  onScheduleClose: () => void;
}) {
  const { t } = useI18n();
  const { state, dispatch, open, live, closeWindow: closeShellWindow } = useShell();
  const [guests, setGuests] = useState<readonly StreamWindowInfo[]>([]);

  useEffect(() => {
    if (!streamId || !live) { setGuests([]); return; }
    let cancelled = false;
    const controller = new AbortController();
    fetchStreamWindows(live.request, streamId)
      .then((list) => { if (!cancelled) setGuests(list); })
      .catch(() => { if (!cancelled) setGuests([]); });
    return () => { cancelled = true; controller.abort(); };
  }, [streamId, live]);
  const root = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState<{ left: number; top: number } | null>(null);

  useLayoutEffect(() => {
    const element = root.current;
    if (!element) return;
    const box = element.getBoundingClientRect();
    const rect = anchor.getBoundingClientRect();
    const margin = 8;
    const gap = 10;
    let left = anchor.isConnected
      ? rect.left + rect.width / 2 - box.width / 2
      : mouse.x - box.width / 2;
    let top = anchor.isConnected ? rect.top - box.height - gap : mouse.y - box.height - gap;
    if (top < margin) top = (anchor.isConnected ? rect.bottom : mouse.y) + gap;
    left = Math.min(Math.max(left, margin), Math.max(margin, window.innerWidth - box.width - margin));
    top = Math.min(Math.max(top, margin), Math.max(margin, window.innerHeight - box.height - margin));
    setPos({ left, top });
  }, [anchor, mouse.x, mouse.y, windows.length, guests.length]);

  useEffect(() => {
    if (!hover) root.current?.querySelector<HTMLButtonElement>(".window-menu__main")?.focus({ preventScroll: true });
    return () => { if (anchor.isConnected) anchor.focus({ preventScroll: true }); };
  }, [anchor, hover]);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => { if (event.key === "Escape") onClose(); };
    const onDown = (event: PointerEvent) => {
      const target = event.target as Node | null;
      if (target && root.current?.contains(target)) return;
      if (target && anchor.contains(target)) return;
      onClose();
    };
    window.addEventListener("keydown", onKey);
    window.addEventListener("pointerdown", onDown, true);
    window.addEventListener("resize", onClose);
    window.addEventListener("blur", onClose);
    return () => {
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("pointerdown", onDown, true);
      window.removeEventListener("resize", onClose);
      window.removeEventListener("blur", onClose);
    };
  }, [anchor, onClose]);

  const show = (item: ShellWindow) => {
    dispatch({ type: "focus-window", id: item.id });
    open(item.location ?? "/");
    onClose();
  };

  const closeWindow = (item: ShellWindow) => {
    if (closeShellWindow(item.id) === false) { onClose(); return; }
    if (state.focusedWindowId === item.id) open("/");
    if (windows.length <= 1) onClose();
  };

  const closeAll = () => {
    const closed = windows.map(item => closeShellWindow(item.id));
    if (closed.every(value => value !== false)) open("/");
    onClose();
  };

  const showGuest = (guest: StreamWindowInfo) => {
    const outer = windows.find((window) => outerWindowDisplay(window) === guest.display) ?? windows[0];
    if (outer) {
      dispatch({ type: "focus-window", id: outer.id });
      if (outer.location && !outer.id.includes("#")) open(outer.location);
    }
    if (live && streamId) {
      void sendStreamWindowAction(live.request, streamId, "focus", guest.id).catch(() => undefined);
    }
    onClose();
  };

  const closeGuest = (guest: StreamWindowInfo) => {
    if (!live || !streamId) return;
    void sendStreamWindowAction(live.request, streamId, "close", guest.id)
      .then(() => setGuests((current) => current.filter((item) => item.id !== guest.id)))
      .catch(() => undefined);
  };

  const guestWindows = streamId ? extraGuestWindows(windows, guests) : [];

  return <div
    ref={root}
    className={`window-menu${windows.length === 1 ? " window-menu--single" : ""}${guestWindows.length > 0 ? " window-menu--has-guests" : ""}${hover ? " window-menu--hover" : ""}`}
    role="dialog"
    aria-label={title}
    style={pos ? { left: `${pos.left}px`, top: `${pos.top}px`, position: "fixed" } : { left: "-10000px", top: "-10000px", position: "fixed" }}
    onPointerEnter={onKeepOpen}
    onPointerLeave={(event) => { if (hover && event.pointerType !== "touch") onScheduleClose(); }}
    onContextMenu={(event) => event.preventDefault()}
  >
    {windows.length > 1 ? <header className="window-menu__head">
      <strong>{title}</strong>
      <span>{t("dock.windowCount", { count: windows.length })}</span>
    </header> : null}
    <div className="window-menu__list">
      {windows.map((item) => <div className="window-menu__row" key={item.id}>
        <button type="button" className="window-menu__main" onClick={() => show(item)} aria-label={t("dock.showWindow", { title: item.title })}>
          <span className="window-menu__thumb"><WindowPreview windowId={item.id} fallback={<WindowStackIcon />} /></span>
          <span className="window-menu__meta">
            <strong>{item.title}</strong>
            {item.subtitle ? <small>{item.subtitle}</small> : null}
          </span>
        </button>
        <button type="button" className="window-menu__close" aria-label={t("window.close", { title: item.title })} onClick={() => closeWindow(item)}>
          <WindowCloseIcon />
        </button>
      </div>)}
    </div>
    {guestWindows.length > 0 ? <div className="window-menu__guests">
      <p className="window-menu__subhead">{t("dock.appWindows")}</p>
      {guestWindows.slice(0, 8).map((guest) => <div className="window-menu__row" key={guest.id}>
        <button type="button" className="window-menu__main window-menu__main--guest" onClick={() => showGuest(guest)} aria-label={t("dock.showWindow", { title: guest.title || guest.id })}>
          <span className="window-menu__thumb window-menu__thumb--icon"><WindowStackIcon /></span>
          <span className="window-menu__meta"><strong>{guest.title || guest.appId || guest.id}</strong></span>
        </button>
        <button type="button" className="window-menu__close" aria-label={t("window.close", { title: guest.title || guest.id })} onClick={() => closeGuest(guest)}>
          <WindowCloseIcon />
        </button>
      </div>)}
    </div> : null}
    {windows.length > 1 ? <footer className="window-menu__foot">
      <Button variant="danger" size="sm" className="window-menu__close-all" leftIcon={<WindowCloseIcon aria-hidden="true" />} onClick={closeAll}>
        {t("dock.closeAll")}
      </Button>
    </footer> : null}
  </div>;
}
