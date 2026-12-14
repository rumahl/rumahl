import { describe, expect, test } from "vitest";
import type { ShellWindow } from "../shell-state";
import type { StreamWindowInfo } from "../stream-client";
import { extraGuestWindows } from "./AppWindowsMenu";

const guest = (id: string, display: number): StreamWindowInfo => ({
  id, title: id, appId: "com.google.chrome", csd: true,
  x: 0, y: 0, width: 960, height: 640, floating: false,
  dialog: false, display
});

const outer = (id: string, location: string, guestWindowId?: string): ShellWindow => ({
  id, title: "Chrome", subtitle: "", location, minimized: false,
  ...(guestWindowId ? { guestWindowId } : {})
});

describe("app window menu", () => {
  test("does not list guest windows that already have an OS window", () => {
    const windows = [
      outer("app:chrome", "/app/com.google.chrome"),
      outer("app:chrome#display2", "/app/com.google.chrome?display=2", "w2")
    ];
    const guests = [guest("w1", 0), guest("w2", 1)];
    expect(extraGuestWindows(windows, guests)).toEqual([]);
  });

  test("keeps unrepresented guest toplevels in the menu", () => {
    const windows = [outer("app:chrome", "/app/com.google.chrome")];
    const guests = [guest("w1", 0), guest("w2", 1), guest("w3", 2)];
    expect(extraGuestWindows(windows, guests).map((item) => item.id)).toEqual(["w2", "w3"]);
  });
});
