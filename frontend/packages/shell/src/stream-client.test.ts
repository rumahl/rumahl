import { describe, expect, test, vi } from "vitest";
import {
  fetchStreamIntents,
  fetchStreamSessions,
  fetchStreamWindowEvents,
  fetchStreamWindows,
  grantStreamSession,
  StreamSessionGoneError,
  streamFramePath,
  streamIntentPath
} from "./stream-client";

const id = "4485f47e-a1cd-4b7b-a7c2-203086be13f5";

describe("stream gateway client", () => {
  test("accepts only validated session descriptors", async () => {
    const request = vi.fn(async () => Response.json({ sessions: [{ id, title: "Firefox" }] }));
    expect(await fetchStreamSessions(request)).toEqual([{ id, title: "Firefox" }]);
    expect(request).toHaveBeenCalledWith("/api/v1/shell/streams", expect.objectContaining({
      credentials: "same-origin",
      cache: "no-store"
    }));
    await expect(fetchStreamSessions(async () => Response.json({ sessions: [{ id, title: "" }] })))
      .rejects.toThrow("invalid stream session");
  });

  test("keeps grants in cookies and never accepts a tokened frame URL", async () => {
    const framePath = streamFramePath(id);
    const request = vi.fn(async () => Response.json({ frameUrl: framePath }));
    expect(await grantStreamSession(request, id)).toBe(framePath);
    expect(request).toHaveBeenCalledWith(`${framePath}grant`, expect.objectContaining({
      method: "POST",
      credentials: "same-origin"
    }));
    await expect(grantStreamSession(async () => Response.json({
      frameUrl: `${framePath}?token=leak`
    }), id)).rejects.toThrow("invalid stream frame URL");
    expect(() => streamFramePath("../../other")).toThrow("invalid stream session ID");
  });

  test("marks a missing stream session so the app can launch a fresh one", async () => {
    await expect(grantStreamSession(async () => new Response("", { status: 404 }), id))
      .rejects.toBeInstanceOf(StreamSessionGoneError);
    await expect(grantStreamSession(async () => new Response("", { status: 503 }), id))
      .rejects.not.toBeInstanceOf(StreamSessionGoneError);
  });

  test("drains validated guest intents and maps them to native apps", async () => {
    const request = vi.fn(async () => Response.json({
      intents: [{ app: "files" }, { app: "settings", page: "display" }]
    }));
    expect(await fetchStreamIntents(request, id)).toEqual([
      { app: "files" },
      { app: "settings", page: "display" }
    ]);
    expect(request).toHaveBeenCalledWith(`${streamFramePath(id)}intents`, expect.objectContaining({
      credentials: "same-origin",
      cache: "no-store"
    }));
    expect(streamIntentPath({ app: "files" })).toBe("/app/files");
    expect(streamIntentPath({ app: "store" })).toBe("/app/store");
    expect(streamIntentPath({ app: "settings", page: "display" })).toBe("/settings/display");
    expect(streamIntentPath({ app: "unknown" })).toBeNull();
    await expect(fetchStreamIntents(async () => Response.json({
      intents: [{ app: "" }]
    }), id)).rejects.toThrow("invalid stream intent");
    await expect(fetchStreamIntents(async () => Response.json({
      intents: [{ app: "files", path: "x".repeat(3000) }]
    }), id)).rejects.toThrow("invalid stream intent field");
  });

  test("reads the guest window inventory with the CSD flag", async () => {
    const request = vi.fn(async () => Response.json({
      windows: [{
        id: "w1", title: "Chrome", appId: "google-chrome", csd: true,
        x: 0, y: 0, width: 1280, height: 800, floating: true, dialog: true, display: 0
      }]
    }));
    expect(await fetchStreamWindows(request, id)).toEqual([{
      id: "w1", title: "Chrome", appId: "google-chrome", csd: true,
      x: 0, y: 0, width: 1280, height: 800, floating: true, dialog: true, display: 0
    }]);
    expect(request).toHaveBeenCalledWith(`${streamFramePath(id)}windows`, expect.objectContaining({
      credentials: "same-origin",
      cache: "no-store"
    }));
    await expect(fetchStreamWindows(async () => Response.json({
      windows: [{ id: "w1", title: "Chrome", appId: "google-chrome" }]
    }), id)).rejects.toThrow("invalid stream window");
  });

  test("accepts only validated window gestures", async () => {
    const request = vi.fn(async () => Response.json({
      events: [
        { kind: "move_started", id: "w1", axis: "both" },
        { kind: "minimize", id: "w1", value: true },
        { kind: "window_closed", id: "w1" }
      ]
    }));
    expect(await fetchStreamWindowEvents(request, id)).toEqual([
      { kind: "move_started", id: "w1", axis: "both" },
      { kind: "minimize", id: "w1", value: true },
      { kind: "window_closed", id: "w1" }
    ]);
    expect(request).toHaveBeenCalledWith(`${streamFramePath(id)}window-events?display=0`, expect.objectContaining({
      credentials: "same-origin",
      cache: "no-store"
    }));
    await expect(fetchStreamWindowEvents(async () => Response.json({
      events: [{ kind: "bogus", id: "w1" }]
    }), id)).rejects.toThrow("invalid window event");
    await expect(fetchStreamWindowEvents(async () => Response.json({
      events: [{ kind: "move_started", id: "../x" }]
    }), id)).rejects.toThrow("invalid window event");
    await expect(fetchStreamWindowEvents(async () => Response.json({
      events: [{ kind: "minimize", id: "w1" }]
    }), id)).rejects.toThrow("invalid window event state");
  });

  test("places the native window menu at the reported guest control", async () => {
    const request = vi.fn(async () => Response.json({
      events: [{ kind: "window_menu", id: "w1", x: 0.94, y: 0.03 }]
    }));
    expect(await fetchStreamWindowEvents(request, id)).toEqual([
      { kind: "window_menu", id: "w1", x: 0.94, y: 0.03 }
    ]);
    await expect(fetchStreamWindowEvents(async () => Response.json({
      events: [{ kind: "window_menu", id: "w1" }]
    }), id)).rejects.toThrow("invalid window event position");
    await expect(fetchStreamWindowEvents(async () => Response.json({
      events: [{ kind: "window_menu", id: "w1", x: 1.4, y: 0.03 }]
    }), id)).rejects.toThrow("invalid window event position");
  });
});
