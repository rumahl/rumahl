import { createContext, useCallback, useContext, useEffect, useRef, useState, type PropsWithChildren, type CSSProperties, type PointerEvent as ReactPointerEvent, type PointerEventHandler, type KeyboardEventHandler, type ReactNode } from "react";
import type { WindowChromeVariant } from "@rumahl/contracts";
import { useTheme } from "@rumahl/ui";
import { renderSlot, type SlotBindings, type SlotComponentProps } from "@rumahl/ui/slots";
import { useI18n } from "../i18n";
import { WindowCloseIcon, WindowExitFullscreenIcon, WindowFullscreenIcon, WindowMaximizeIcon, WindowMinimizeIcon, WindowRestoreIcon } from "../icons";
import { isResizeCorner, ResizeCorner } from "./ResizeCorner";
import { MenuDropdown } from "../shell/MenuDropdown";
import { useOptionalWorkspace } from "../preferences/Workspace";

export type WindowResizeEdges = "n" | "e" | "s" | "w" | "ne" | "nw" | "se" | "sw";
const RESIZE_EDGES: WindowResizeEdges[] = ["n", "e", "s", "w", "ne", "nw", "se", "sw"];
const AppTopbarHostContext = createContext<HTMLElement | null>(null);

/** DOM host inside a window titlebar for a first-party app's custom topbar. */
export function useAppTopbarHost(): HTMLElement | null {
  return useContext(AppTopbarHostContext);
}

interface ProtectedWindowProps extends PropsWithChildren {
  focused: boolean;
  /** Let the routed first-party app render its own topbar into this window. */
  customTopbar?: boolean;
  /** Keep the app's custom topbar visible in exclusive fullscreen. */
  fullscreenTopbar?: boolean;
  frameless?: boolean;
  /** Hosted iframe app: the content fills the window with no padding. */
  flush?: boolean;
  style?: CSSProperties | undefined;
  maximized?: boolean;
  fullscreen?: boolean;
  onSnap?: ((side: "left" | "right") => void) | undefined;
  onMaximize?: (() => void) | undefined;
  onRestore?: (() => void) | undefined;
  onFullscreen?: (() => void) | undefined;
  onTitlePointerDown?: PointerEventHandler<HTMLElement>;
  onTitleKeyDown?: KeyboardEventHandler<HTMLElement>;
  onResizePointerDown?: PointerEventHandler<HTMLButtonElement>;
  onResizeEdgePointerDown?: (edges: WindowResizeEdges, event: ReactPointerEvent<HTMLElement>) => void;
  onResizeKeyDown?: KeyboardEventHandler<HTMLButtonElement>;
  id: string;
  onClose: () => void;
  onFocus: () => void;
  onMinimize: () => void;
  subtitle: string;
  stream?: boolean;
  title: string;
  variant: WindowChromeVariant;
}

export function ProtectedWindow({
  children, customTopbar = false, fullscreenTopbar = false, style, frameless, flush = false, maximized, fullscreen, onMaximize, onRestore, onFullscreen, onSnap, onTitlePointerDown, onTitleKeyDown, onResizePointerDown, onResizeKeyDown, onResizeEdgePointerDown,
  focused,
  id,
  onClose,
  onFocus,
  onMinimize,
  subtitle,
  stream = false,
  title,
  variant
}: ProtectedWindowProps) {
  const { t } = useI18n();
  const { theme } = useTheme();
  const workspace = useOptionalWorkspace();
  const buttonBehavior = workspace?.effective.fullscreenChrome.streamWindowButton ?? "menu";
  const [topbarHost, setTopbarHost] = useState<HTMLElement | null>(null);
  const [topbarReady, setTopbarReady] = useState(false);
  const [stateMenu, setStateMenu] = useState(false);
  const stateButton = useRef<HTMLButtonElement>(null);
  const titlebar = useRef<HTMLElement>(null);
  const controls = useRef<HTMLDivElement>(null);
  const stateGroup = useRef<HTMLDivElement>(null);
  const canMoveFromTitlebar = useCallback((event: Pick<MouseEvent, "target" | "clientX" | "defaultPrevented">) => {
    if (event.defaultPrevented || !(event.target instanceof Element) ||
      event.target.closest(".shell-window__controls, button, input, select, textarea, a, label, [role='button'], [contenteditable='true']")) return false;
    const buttons = controls.current?.getBoundingClientRect();
    return !buttons?.width || event.clientX < buttons.left;
  }, []);
  useEffect(() => {
    if (!customTopbar || !topbarHost) {
      setTopbarReady(false);
      return;
    }
    const update = () => setTopbarReady(topbarHost.childElementCount > 0);
    update();
    const observer = new MutationObserver(update);
    observer.observe(topbarHost, { childList: true });
    return () => observer.disconnect();
  }, [customTopbar, topbarHost]);
  useEffect(() => {
    if (!focused || buttonBehavior !== "menu") setStateMenu(false);
  }, [focused, buttonBehavior]);
  useEffect(() => {
    const dismiss = () => setStateMenu(false);
    window.addEventListener("rumahl:dismiss-window-menus", dismiss);
    return () => window.removeEventListener("rumahl:dismiss-window-menus", dismiss);
  }, []);
  useEffect(() => {
    if (!stateMenu) return;
    const down = (event: globalThis.PointerEvent) => {
      if (stateGroup.current?.contains(event.target as Node)) return;
      if ((event.target as Element | null)?.closest(".window-state-menu")) return;
      setStateMenu(false);
    };
    const key = (event: KeyboardEvent) => {
      if (event.key === "Escape") setStateMenu(false);
    };
    window.addEventListener("pointerdown", down, true);
    window.addEventListener("keydown", key);
    return () => {
      window.removeEventListener("pointerdown", down, true);
      window.removeEventListener("keydown", key);
    };
  }, [stateMenu]);

  useEffect(() => {
    const bar = titlebar.current;
    const group = controls.current;
    if (!bar || !group) return;
    const update = () => {
      const width = getComputedStyle(group).display === "none" ? 0 : Math.ceil(group.getBoundingClientRect().width);
      bar.style.setProperty("--window-controls-safe", `${width + 24}px`);
    };
    update();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(update);
    observer.observe(group);
    if (topbarHost) observer.observe(topbarHost);
    return () => observer.disconnect();
  }, [topbarHost, fullscreen, fullscreenTopbar]);
  // Portal content sits in the app's React tree, so React's synthetic bubble
  // from the header never sees it. Bind window dragging directly to the host.
  useEffect(() => {
    if (!customTopbar || !topbarHost) return;
    const down = (event: globalThis.PointerEvent) => {
      if (canMoveFromTitlebar(event)) onTitlePointerDown?.(event as unknown as ReactPointerEvent<HTMLElement>);
    };
    const double = (event: MouseEvent) => {
      if (!canMoveFromTitlebar(event)) return;
      if (maximized) onRestore?.();
      else onMaximize?.();
    };
    topbarHost.addEventListener("pointerdown", down);
    topbarHost.addEventListener("dblclick", double);
    return () => {
      topbarHost.removeEventListener("pointerdown", down);
      topbarHost.removeEventListener("dblclick", double);
    };
  }, [customTopbar, topbarHost, canMoveFromTitlebar, onTitlePointerDown, onMaximize, onRestore, maximized]);
  const controlButton = (variantName: string, label: string, action: () => void, icon: ReactNode, extra?: string) => (
    <button className={`window-control window-control--${variantName}${extra ? ` ${extra}` : ""}`} aria-label={label} onClick={action} type="button">{icon}</button>
  );
  const titleBlock = <div className="titlebar-titles">
    <h2 className="titlebar-title">{title}</h2>
    {subtitle ? <p className="titlebar-subtitle">{subtitle}</p> : null}
  </div>;
  const stateAvailable = onMaximize !== undefined || onFullscreen !== undefined;
  const stateLabel = !fullscreen && buttonBehavior === "fullscreen" ? t("window.menuFullscreen") : fullscreen
    ? t("window.exitFullscreen")
    : maximized
      ? t("window.restore", { title })
      : t("window.maximize", { title });
  const stateIcon = !fullscreen && buttonBehavior === "fullscreen" ? <WindowFullscreenIcon aria-hidden="true" /> : fullscreen
    ? <WindowExitFullscreenIcon aria-hidden="true" />
    : maximized
      ? <WindowRestoreIcon aria-hidden="true" />
      : <WindowMaximizeIcon aria-hidden="true" />;
  // Two context actions as icons, side by side: what the window can become
  // from here, without a text menu that repeats the button it came from.
  const menuItem = (label: string, icon: ReactNode, action?: () => void) => action
    ? <button type="button" role="menuitem" aria-label={label} title={label}
        onClick={() => { setStateMenu(false); action(); }}>{icon}</button>
    : null;
  const activateStateButton = () => {
    if (buttonBehavior === "maximize") {
      if (fullscreen) onFullscreen?.();
      if (maximized || fullscreen) onRestore?.(); else onMaximize?.();
    } else if (buttonBehavior === "fullscreen") {
      onFullscreen?.();
    } else setStateMenu((open) => !open);
  };
  const stateControl = stateAvailable ? <div className="window-state-group" ref={stateGroup}>
    <button
      ref={stateButton}
      className="window-control window-control--maximize"
      aria-label={stateLabel}
      aria-haspopup={buttonBehavior === "menu" ? "menu" : undefined}
      aria-expanded={buttonBehavior === "menu" ? stateMenu : undefined}
      title={stateLabel}
      // Open on the pointer press, before any drag/focus handling or the
      // outside-press listener can consume the click. Keyboard activation
      // arrives as a click with detail 0.
      onPointerDown={(event) => {
        if (event.button !== 0) return;
        event.preventDefault();
        event.stopPropagation();
        activateStateButton();
      }}
      onClick={(event) => {
        if (event.detail === 0) activateStateButton();
      }}
      type="button"
    >{stateIcon}</button>
    <MenuDropdown anchor={stateButton} open={buttonBehavior === "menu" && stateMenu} align="right" className="window-state-menu">
      {fullscreen ? <>
        {menuItem(t("window.menuRestore"), <WindowRestoreIcon aria-hidden="true" />,
          onRestore || onFullscreen
            ? () => { onFullscreen?.(); onRestore?.(); }
            : undefined)}
        {menuItem(t("window.exitFullscreen"), <WindowExitFullscreenIcon aria-hidden="true" />, onFullscreen)}
      </> : maximized ? <>
        {menuItem(t("window.menuRestore"), <WindowRestoreIcon aria-hidden="true" />, onRestore)}
        {menuItem(t("window.menuFullscreen"), <WindowFullscreenIcon aria-hidden="true" />, onFullscreen)}
      </> : <>
        {menuItem(t("window.menuMaximize"), <WindowMaximizeIcon aria-hidden="true" />, onMaximize)}
        {menuItem(t("window.menuFullscreen"), <WindowFullscreenIcon aria-hidden="true" />, onFullscreen)}
      </>}
    </MenuDropdown>
  </div> : null;
  const controlsBlock = <div ref={controls} role="group" aria-label={t("window.controls")} className="winbuttons shell-window__controls">
    {controlButton("minimize", t("window.minimize", { title }), onMinimize, <WindowMinimizeIcon aria-hidden="true" />)}
    {stateControl}
    {controlButton("close", t("window.close", { title }), onClose, <WindowCloseIcon aria-hidden="true" />)}
  </div>;
  const windowSlot = theme.slots?.window;
  const bindings: SlotBindings = {
    data: { title, subtitle, focused, maximized: maximized === true, frameless: frameless === true },
    actions: {
      close: onClose,
      minimize: onMinimize,
      maximize: () => onMaximize?.(),
      restore: () => onRestore?.(),
      fullscreen: () => onFullscreen?.(),
      "snap-left": () => onSnap?.("left"),
      "snap-right": () => onSnap?.("right")
    },
    components: {
      title: (props: SlotComponentProps) => <h2 className={(props.className as string | undefined) ?? "titlebar-title"}>{title}</h2>,
      subtitle: (props: SlotComponentProps) => <p className={(props.className as string | undefined) ?? "titlebar-subtitle"}>{subtitle}</p>,
      controls: () => controlsBlock
    }
  };
  return (
    <AppTopbarHostContext value={topbarHost}>
    <section
      aria-label={title}
      className={`window shell-window shell-window--${variant}${stream ? " shell-window--stream" : ""}${flush ? " shell-window--flush" : ""}${focused ? " is-focused" : ""}`}
      data-window-id={id}
      ref={(element) => {
        // CSSOM property assignment works with the shell's strict style-src CSP;
        // an SSR style attribute would be blocked before hydration.
        if (element && style) for (const property of ["left", "top", "width", "height"] as const) {
          const value = style[property];
          element.style[property] = typeof value === "number" ? `${value}px` : value ?? "";
        }
      }}
      onPointerDown={onFocus}
      onFocusCapture={onFocus}
    >
      <header ref={titlebar} hidden={frameless} className="titlebar shell-window__titlebar" data-custom={customTopbar ? "" : undefined} data-fullscreen-topbar={fullscreenTopbar && fullscreen ? "" : undefined} tabIndex={onTitleKeyDown ? 0 : undefined}
        aria-label={onTitleKeyDown ? t("window.move", { title }) : undefined}
        onPointerDown={event => { if (canMoveFromTitlebar(event)) onTitlePointerDown?.(event); }} onKeyDown={onTitleKeyDown}
        onDoubleClick={(event) => {
          if (!canMoveFromTitlebar(event)) return;
          if (maximized) onRestore?.();
          else onMaximize?.();
        }}>
        {customTopbar ? <>
          {topbarReady ? null : <div className="shell-window__topbar-fallback">{titleBlock}</div>}
          <div className="shell-window__app-topbar" ref={setTopbarHost} />
          {fullscreenTopbar && fullscreen ? null : controlsBlock}
        </> : windowSlot ? renderSlot(windowSlot, bindings) : <>{titleBlock}{controlsBlock}</>}
      </header>
      <div className="shell-window__content">{children}</div>
      {!maximized && onResizeEdgePointerDown ? <div className="window-resize-edges" aria-hidden="true">
        {RESIZE_EDGES.map((edges) => <span
          key={edges}
          className={`window-resize-edge window-resize-edge--${edges}`}
          data-corner={edges.length === 2 ? "" : undefined}
          onPointerDown={(event) => onResizeEdgePointerDown(edges, event)}
        >{isResizeCorner(edges) ? <ResizeCorner corner={edges} className="resize-corner-stroke window-resize-corner" /> : null}</span>)}
      </div> : null}
      {onResizePointerDown ? <button hidden={frameless || maximized} className="window-resize" aria-label={t("window.resize", { title })} onPointerDown={onResizePointerDown} onKeyDown={onResizeKeyDown} type="button" /> : null}
    </section>
    </AppTopbarHostContext>
  );
}
