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
  | { type: "set-window-rect"; id: string; rect: WindowRect }
  | { type: "set-window-placement"; id: string; placement: WindowPlacement }
  | { type: "set-window-fullscreen"; id: string; fullscreen: boolean }
  | { type: "set-window-chrome"; id: string; frameless: boolean }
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

export function shellReducer(state: ShellState, action: ShellAction): ShellState {
  switch (action.type) {
    case "restore-workspace": {
      // Workspace and snapshot restores recreate window descriptors. Keep a
      // guest-owned frameless flag for a window that is already on screen.
      const existing = new Map(state.windows.map((window) => [window.id, window]));
      const windows = action.windows.map((window) => {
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
