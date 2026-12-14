import { useEffect, useSyncExternalStore } from "react";

/** Browser-installable rumahl OS (PWA) capabilities: install prompt, display
 * mode, Badging API counts and launch environment. */
export type PwaDisplayMode = "browser" | "minimal-ui" | "standalone" | "fullscreen" | "window-controls-overlay";

export interface PwaState {
  /** The OS is running as an installed app or was accepted by the browser. */
  installed: boolean;
  /** A browser install prompt is available right now. */
  canInstall: boolean;
  displayMode: PwaDisplayMode;
  badgeSupported: boolean;
  badgeCount: number;
  /** Window Controls Overlay is active for this installed app window. */
  controlsOverlay: boolean;
}

interface InstallPromptEvent extends Event {
  prompt(): Promise<void>;
  userChoice: Promise<{ outcome: "accepted" | "dismissed" }>;
}

type BadgingNavigator = Navigator & {
  setAppBadge?: (count?: number) => Promise<void>;
  clearAppBadge?: () => Promise<void>;
};

const SERVER_STATE: PwaState = {
  installed: false, canInstall: false, displayMode: "browser",
  badgeSupported: false, badgeCount: 0, controlsOverlay: false
};

let initialized = false;
let installPrompt: InstallPromptEvent | null = null;
let state: PwaState = SERVER_STATE;
const listeners = new Set<() => void>();
const emit = () => listeners.forEach(listener => listener());

function queryMedia(query: string): MediaQueryList | null {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") return null;
  try { return window.matchMedia(query); } catch { return null; }
}

function currentDisplayMode(): PwaDisplayMode {
  if (typeof window === "undefined") return "browser";
  if (queryMedia("(display-mode: window-controls-overlay)")?.matches) return "window-controls-overlay";
  if (typeof document !== "undefined" && document.fullscreenElement) return "fullscreen";
  if (queryMedia("(display-mode: fullscreen)")?.matches) return "fullscreen";
  if (queryMedia("(display-mode: standalone)")?.matches) return "standalone";
  if (queryMedia("(display-mode: minimal-ui)")?.matches) return "minimal-ui";
  return "browser";
}

function badgeNavigator(): BadgingNavigator | null {
  if (typeof navigator === "undefined") return null;
  const candidate = navigator as BadgingNavigator;
  return typeof candidate.setAppBadge === "function" || typeof candidate.clearAppBadge === "function" ? candidate : null;
}

function storedInstalled(): boolean {
  try { return localStorage.getItem("rumahl.pwa.installed") === "1"; } catch { return false; }
}

function snapshot(): PwaState {
  return state;
}

function refresh(): void {
  if (typeof window === "undefined") return;
  const displayMode = currentDisplayMode();
  const standalone = displayMode === "standalone" || displayMode === "minimal-ui" || displayMode === "window-controls-overlay";
  const installed = standalone || storedInstalled();
  const next: PwaState = {
    ...state,
    installed,
    canInstall: !installed && installPrompt !== null,
    displayMode,
    controlsOverlay: displayMode === "window-controls-overlay",
    badgeSupported: badgeNavigator() !== null
  };
  if (next.installed === state.installed && next.canInstall === state.canInstall &&
      next.displayMode === state.displayMode && next.badgeSupported === state.badgeSupported &&
      next.controlsOverlay === state.controlsOverlay) return;
  state = next;
  emit();
}

/** Installs PWA listeners once; safe to call during app startup and SSR. */
export function initPwaSupport(): void {
  if (initialized || typeof window === "undefined") return;
  initialized = true;
  state = {
    ...SERVER_STATE,
    installed: storedInstalled(),
    displayMode: currentDisplayMode(),
    badgeSupported: badgeNavigator() !== null
  };
  try {
    const launchQueue = (window as Window & { launchQueue?: { setConsumer?: (consumer: (params: { targetURL?: string }) => void) => void } }).launchQueue;
    launchQueue?.setConsumer?.(() => undefined);
  } catch { /* Launch Handler API is optional. */ }
  window.addEventListener("beforeinstallprompt", (event) => {
    event.preventDefault();
    installPrompt = event as InstallPromptEvent;
    refresh();
  });
  window.addEventListener("appinstalled", () => {
    installPrompt = null;
    try { localStorage.setItem("rumahl.pwa.installed", "1"); } catch { /* private storage */ }
    refresh();
  });
  window.addEventListener("pageshow", refresh);
  document.addEventListener("fullscreenchange", refresh);
  const queries = [
    "(display-mode: standalone)", "(display-mode: minimal-ui)",
    "(display-mode: fullscreen)", "(display-mode: window-controls-overlay)"
  ];
  for (const query of queries) {
    const list = queryMedia(query);
    if (!list) continue;
    if (typeof list.addEventListener === "function") list.addEventListener("change", refresh);
    else list.addListener?.(refresh);
  }
  refresh();
}

/** Shows the browser's install prompt. The browser decides whether it appears. */
export async function installPwa(): Promise<"accepted" | "dismissed" | "unavailable"> {
  initPwaSupport();
  const prompt = installPrompt;
  if (!prompt) return "unavailable";
  try {
    await prompt.prompt();
    const choice = await prompt.userChoice;
    installPrompt = null;
    if (choice.outcome === "accepted") {
      try { localStorage.setItem("rumahl.pwa.installed", "1"); } catch { /* private storage */ }
    }
    refresh();
    return choice.outcome;
  } catch {
    return "unavailable";
  }
}

/** Sets the installed PWA icon/taskbar badge to the unread counter. */
export async function setPwaBadge(count: number): Promise<void> {
  initPwaSupport();
  const next = Math.max(0, Math.min(9999, Math.floor(Number.isFinite(count) ? count : 0)));
  state = { ...state, badgeCount: next, badgeSupported: badgeNavigator() !== null };
  emit();
  const target = badgeNavigator();
  if (target) {
    try {
      if (next > 0) await target.setAppBadge?.(next);
      else await target.clearAppBadge?.();
    } catch { /* Badging permission can be refused by the browser. */ }
  }
  try {
    navigator.serviceWorker?.controller?.postMessage(
      next > 0 ? { type: "RUMAHL_SET_BADGE", count: next } : { type: "RUMAHL_CLEAR_BADGE" }
    );
  } catch { /* Service Worker is optional. */ }
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

export function usePwaState(): PwaState {
  useEffect(() => { initPwaSupport(); }, []);
  return useSyncExternalStore(subscribe, snapshot, () => SERVER_STATE);
}

// Capture the install prompt early; the guarded init is a no-op during SSR.
initPwaSupport();
