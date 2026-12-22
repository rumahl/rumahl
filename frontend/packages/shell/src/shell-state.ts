import type { WindowRect, WindowPlacement } from "./shell/desktop/geometry";
export type ShellSection = "home" | "apps" | "activity" | "settings";

export interface ShellWindow {
  id: string;
  title: string;
  subtitle: string;
  streamId?: string;
  location?: string;
  /** Preferred initial size for a newly opened window. */
  preferredSize?: { width: number; height: number };
  minimized: boolean;
  rect?: WindowRect;
  placement?: WindowPlacement;
  fullscreen?: boolean;
  /** The streamed guest draws the titlebar; the Shell hides its own. */
  frameless?: boolean;
  /** Guest toplevel shown by a per-window stream companion. */
  guestWindowId?: string;
  runtimeSubappId?: string;
}

export interface ShellState {
  windows: readonly ShellWindow[];
  focusedWindowId: string | null;
  commandPaletteOpen: boolean;
  appSwitcherOpen: boolean;
}

export type ShellAction =
  | { type: "restore-workspace"; windows: ShellWindow[] }
  | { type: "open-window"; window: Omit<ShellWindow, "minimized"> }
  | { type: "close-window"; id: string }
  | { type: "toggle-minimize"; id: string }
  | { type: "focus-window"; id: string }
  | { type: "set-window-location"; id: string; location: string }
  | { type: "set-window-title"; id: string; title: string }
  | { type: "set-window-rect"; id: string; rect: WindowRect }
  | { type: "set-window-placement"; id: string; placement: WindowPlacement }
  | { type: "set-window-fullscreen"; id: string; fullscreen: boolean }
  | { type: "set-window-chrome"; id: string; frameless: boolean }
  | { type: "set-window-subapp"; id: string; subapp: string | null }
  | { type: "set-window-stream"; id: string; streamId: string }
  | { type: "minimize-all" }
  | { type: "toggle-command-palette" }
  | { type: "toggle-app-switcher" }
  | { type: "close-app-switcher" };

export const initialShellState: ShellState = {
  windows: [],
  focusedWindowId: null,
  commandPaletteOpen: false,
  appSwitcherOpen: false
};

/** Remove the companion display selector while preserving any other query. */
function primaryLocation(location: string | undefined): string | undefined {
  if (!location) return location;
  const hash = location.indexOf("#");
  const base = hash >= 0 ? location.slice(0, hash) : location;
  const queryAt = base.indexOf("?");
  if (queryAt < 0) return base;
  const path = base.slice(0, queryAt);
  const query = base.slice(queryAt + 1).split("&").filter(part => part && !part.startsWith("display="));
  return query.length ? `${path}?${query.join("&")}` : path;
}

/** A companion window (`#displayN`, `?display=N`) only exists while its primary stream is alive. */
function restoreWindows(windows: readonly ShellWindow[]): ShellWindow[] {
  const primaryIds = new Set(windows.filter(window => !window.id.includes("#display")).map(window => window.id));
  const promoted = new Set<string>();
  const restored: ShellWindow[] = [];
  for (const window of windows) {
    const cut = window.id.indexOf("#display");
    if (cut < 0) { restored.push(window); continue; }
    const baseId = window.id.slice(0, cut);
    // The primary is being restored; the companion is re-created by its stream.
    if (primaryIds.has(baseId)) continue;
    // A stale companion without a primary must not try to connect as a
    // secondary display. Reopen its app as the primary window instead.
    if (promoted.has(baseId)) continue;
    promoted.add(baseId);
    const location = primaryLocation(window.location);
    const next: ShellWindow = { ...window, id: baseId };
    if (location) next.location = location;
    else delete next.location;
    delete next.guestWindowId;
    delete next.frameless;
    delete next.streamId;
    restored.push(next);
  }
  return restored;
}

export function shellReducer(state: ShellState, action: ShellAction): ShellState {
  switch (action.type) {
    case "restore-workspace": {
      // Workspace and snapshot restores recreate window descriptors. Keep a
      // guest-owned frameless flag for a window that is already on screen.
      const existing = new Map(state.windows.map((window) => [window.id, window]));
      const windows = restoreWindows(action.windows).map((window) => {
        const previous = existing.get(window.id);
        return window.frameless === undefined && previous?.frameless !== undefined
          ? { ...window, frameless: previous.frameless }
          : window;
      });
      return { ...state, windows, focusedWindowId: windows.filter(w => !w.minimized).at(-1)?.id ?? null };
    }
    case "open-window": {
      const existing = state.windows.find((window) => window.id === action.window.id);
      // Keep the array order stable so opening or focusing an existing window
      // never reorders the DOM (and thus never replays the window entry
      // animation); stacking uses the z-index map.
      const windows = existing
        ? state.windows.map((window) =>
            window.id === action.window.id ? { ...window, ...action.window, minimized: false } : window
          )
        : [...state.windows, { placement: "floating" as const, ...action.window, minimized: false }];
      return { ...state, windows, focusedWindowId: action.window.id };
    }
    case "close-window": {
      // A streamed app's extra outputs are companions of its primary window.
      // Closing the app closes the whole group; closing one companion leaves
      // the primary and the other windows alone.
      const companions = `${action.id}#display`;
      const windows = state.windows.filter((window) =>
        window.id !== action.id && !window.id.startsWith(companions));
      const focused = state.focusedWindowId;
      return {
        ...state,
        windows,
        focusedWindowId:
          focused === action.id || (focused?.startsWith(companions) ?? false)
            ? (windows.at(-1)?.id ?? null)
            : focused
      };
    }
    case "toggle-minimize": {
      const windows = state.windows.map((window) =>
        window.id === action.id ? { ...window, minimized: !window.minimized } : window
      );
      const minimized = windows.find((window) => window.id === action.id)?.minimized ?? false;
      return {
        ...state,
        windows,
        focusedWindowId: minimized ? null : action.id
      };
    }
    case "focus-window": {
      const window = state.windows.find((item) => item.id === action.id);
      if (!window) return state;
      // Keep the array order stable so focusing never reorders the DOM (and thus
      // never replays the window entry animation); stacking uses the z-index map.
      return { ...state, windows: state.windows.map((item) => item.id === action.id ? { ...item, minimized: false } : item), focusedWindowId: action.id };
    }
    case "set-window-location":
      return { ...state, windows: state.windows.map(item => item.id === action.id ? { ...item, location: action.location } : item) };
    case "set-window-title": {
      const current = state.windows.find(item => item.id === action.id);
      if (!current || current.title === action.title || !action.title.trim()) return state;
      return { ...state, windows: state.windows.map(item => item.id === action.id ? { ...item, title: action.title } : item) };
    }
    case "set-window-rect":
      if (Object.values(action.rect).some((value) => !Number.isFinite(value))) return state;
      return { ...state, windows: state.windows.map((item) => item.id === action.id ? { ...item, rect: action.rect } : item) };
    case "set-window-placement":
      return { ...state, windows: state.windows.map((item) => item.id === action.id ? { ...item, placement: action.placement } : item) };
    case "set-window-fullscreen":
      return {
        ...state,
        focusedWindowId: action.fullscreen ? action.id : state.focusedWindowId,
        windows: state.windows.map((item) => item.id === action.id
          ? { ...item, fullscreen: action.fullscreen, minimized: action.fullscreen ? false : item.minimized }
          : item)
      };
    case "set-window-subapp": {
      const current = state.windows.find(item => item.id === action.id);
      if (!current || (current.runtimeSubappId ?? null) === action.subapp) return state;
      const window = { ...current };
      if (action.subapp) window.runtimeSubappId = action.subapp;
      else delete window.runtimeSubappId;
      return { ...state, windows: state.windows.map(item => item.id === action.id ? window : item) };
    }
    case "set-window-chrome": {
      const target = state.windows.find((item) => item.id === action.id);
      if (!target || target.frameless === action.frameless) return state;
      return {
        ...state,
        windows: state.windows.map((item) => item.id === action.id
          ? { ...item, frameless: action.frameless }
          : item)
      };
    }
    case "set-window-stream":
      return {
        ...state,
        windows: state.windows.map((item) => item.id === action.id
          ? { ...item, streamId: action.streamId }
          : item)
      };
    case "minimize-all":
      return { ...state, windows: state.windows.map((item) => ({ ...item, minimized: true })), focusedWindowId: null };
    case "toggle-command-palette":
      return { ...state, commandPaletteOpen: !state.commandPaletteOpen };
    case "toggle-app-switcher":
      return { ...state, appSwitcherOpen: !state.appSwitcherOpen };
    case "close-app-switcher":
      return { ...state, appSwitcherOpen: false };
  }
}
