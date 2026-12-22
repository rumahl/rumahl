import { describe, expect, test } from "vitest";
import { initialShellState, shellReducer, type ShellState } from "./shell-state";

function twoWindows(): ShellState {
  return shellReducer(
    shellReducer(initialShellState, { type: "open-window", window: { id: "app:a", title: "A", subtitle: "" } }),
    { type: "open-window", window: { id: "app:b", title: "B", subtitle: "" } }
  );
}

describe("shellReducer open-window", () => {
  test("keeps the window order stable when focusing an existing window", () => {
    const next = shellReducer(twoWindows(), {
      type: "open-window",
      window: { id: "app:a", title: "A", subtitle: "", location: "/app/a" }
    });
    expect(next.windows.map((window) => window.id)).toEqual(["app:a", "app:b"]);
    expect(next.focusedWindowId).toBe("app:a");
    expect(next.windows[0]).toMatchObject({ location: "/app/a", minimized: false });
  });

  test("appends a new window and refuses to reorder existing ones", () => {
    const next = shellReducer(twoWindows(), { type: "open-window", window: { id: "app:c", title: "C", subtitle: "" } });
    expect(next.windows.map((window) => window.id)).toEqual(["app:a", "app:b", "app:c"]);
    expect(next.focusedWindowId).toBe("app:c");
  });

  test("updates a window title without touching its order or location", () => {
    const next = shellReducer(twoWindows(), { type: "set-window-title", id: "app:a", title: "Visual Studio Code" });
    expect(next.windows.map((window) => window.id)).toEqual(["app:a", "app:b"]);
    expect(next.windows[0]).toMatchObject({ title: "Visual Studio Code" });
    expect(shellReducer(next, { type: "set-window-title", id: "app:a", title: "Visual Studio Code" })).toBe(next);
    expect(shellReducer(next, { type: "set-window-title", id: "app:a", title: "" })).toBe(next);
  });

  test("keeps a guest-chrome window frameless across a workspace restore", () => {
    let state = shellReducer(initialShellState, {
      type: "open-window",
      window: { id: "app:a", title: "A", subtitle: "", location: "/app/a" }
    });
    state = shellReducer(state, { type: "set-window-chrome", id: "app:a", frameless: true });
    state = shellReducer(state, {
      type: "restore-workspace",
      windows: [{ id: "app:a", title: "A", subtitle: "", location: "/app/a", minimized: false }]
    });
    expect(state.windows[0]?.frameless).toBe(true);
  });

  test("restores a stale stream companion as its primary app window", () => {
    const state = shellReducer(initialShellState, {
      type: "restore-workspace",
      windows: [{
        id: "app:com.google.chrome#display3", title: "Google Chrome", subtitle: "",
        location: "/app/com.google.chrome?display=3", minimized: false, guestWindowId: "w3", frameless: true
      }]
    });
    expect(state.windows).toHaveLength(1);
    expect(state.windows[0]).toMatchObject({ id: "app:com.google.chrome", location: "/app/com.google.chrome" });
    expect(state.windows[0]?.guestWindowId).toBeUndefined();
    expect(state.windows[0]?.frameless).toBeUndefined();
  });

  test("drops companions when the primary is restored", () => {
    const state = shellReducer(initialShellState, {
      type: "restore-workspace",
      windows: [
        { id: "app:com.google.chrome", title: "Google Chrome", subtitle: "", location: "/app/com.google.chrome", minimized: false },
        { id: "app:com.google.chrome#display3", title: "Google Chrome", subtitle: "", location: "/app/com.google.chrome?display=3", minimized: false }
      ]
    });
    expect(state.windows.map(window => window.id)).toEqual(["app:com.google.chrome"]);
  });

  test("a repeated chrome decision leaves the state untouched", () => {
    let state = shellReducer(initialShellState, {
      type: "open-window",
      window: { id: "app:a", title: "A", subtitle: "", location: "/app/a" }
    });
    state = shellReducer(state, { type: "set-window-chrome", id: "app:a", frameless: true });
    expect(shellReducer(state, { type: "set-window-chrome", id: "app:a", frameless: true })).toBe(state);
  });

  test("toggles an exclusive fullscreen window without losing its geometry", () => {
    let state = shellReducer(initialShellState, { type: "open-window", window: { id: "one", title: "One", subtitle: "", location: "/app/one" } });
    const rect = { x: 120, y: 90, width: 500, height: 350 };
    state = shellReducer(state, { type: "set-window-rect", id: "one", rect });
    state = shellReducer(state, { type: "set-window-fullscreen", id: "one", fullscreen: true });
    expect(state.windows[0]?.fullscreen).toBe(true);
    expect(state.windows[0]?.minimized).toBe(false);
    expect(state.focusedWindowId).toBe("one");
    state = shellReducer(state, { type: "set-window-fullscreen", id: "one", fullscreen: false });
    expect(state.windows[0]?.fullscreen).toBe(false);
    expect(state.windows[0]?.rect).toEqual(rect);
  });
});

describe("app switcher overlay", () => {
  test("toggles and closes independently of the window list", () => {
    let state = shellReducer(twoWindows(), { type: "toggle-app-switcher" });
    expect(state.appSwitcherOpen).toBe(true);
    expect(state.windows).toHaveLength(2);
    state = shellReducer(state, { type: "toggle-app-switcher" });
    expect(state.appSwitcherOpen).toBe(false);
    state = shellReducer(shellReducer(state, { type: "toggle-app-switcher" }), { type: "close-app-switcher" });
    expect(state.appSwitcherOpen).toBe(false);
  });
});

describe("stream companion windows", () => {
  function appWithCompanions(): ShellState {
    let state = shellReducer(initialShellState, {
      type: "open-window",
      window: { id: "app:stream", title: "Stream", subtitle: "", location: "/app/stream", streamId: "s1" }
    });
    for (const display of [2, 3]) {
      state = shellReducer(state, {
        type: "open-window",
        window: {
          id: `app:stream#display${display}`,
          title: `Guest ${display}`,
          subtitle: "",
          location: `/app/stream?display=${display}`,
          streamId: "s1",
          guestWindowId: `w${display}`
        }
      });
    }
    return state;
  }

  test("closing the primary closes all of its companions", () => {
    const next = shellReducer(appWithCompanions(), { type: "close-window", id: "app:stream" });
    expect(next.windows).toHaveLength(0);
    expect(next.focusedWindowId).toBeNull();
  });

  test("closing one companion leaves the primary and the other companion", () => {
    const next = shellReducer(appWithCompanions(), { type: "close-window", id: "app:stream#display2" });
    expect(next.windows.map((window) => window.id)).toEqual(["app:stream", "app:stream#display3"]);
    expect(next.focusedWindowId).toBe("app:stream#display3");
  });
});
