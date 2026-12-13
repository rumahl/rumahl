import { afterEach, describe, expect, test, vi } from "vitest";
import {
  applyStreamTransport,
  chooseStreamTransport,
  probeStreamTransport,
  readDeviceTransport,
  streamModeStorageKey,
  TRANSPORT_STORAGE_KEY,
  writeDeviceTransport,
} from "./stream-transport";

const frame = "/api/v1/shell/streams/2f1c4ba2-4b26-4f6b-9f2a-5f6f1b7c8d90/";

describe("stream transport negotiation", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    localStorage.clear();
    sessionStorage.clear();
  });

  test("writes the engine's own storage key for the session path", () => {
    const appName = (window.location.origin + frame).replace(/[^a-zA-Z0-9._-]/g, "_");
    expect(streamModeStorageKey(frame)).toBe(`${appName}_stream_mode`);
    applyStreamTransport(frame, "webrtc");
    expect(localStorage.getItem(`${appName}_stream_mode`)).toBe("webrtc");
  });

  test("keeps a remembered fallback in this tab", () => {
    expect(readDeviceTransport()).toBeNull();
    writeDeviceTransport("websockets");
    expect(sessionStorage.getItem(TRANSPORT_STORAGE_KEY)).toBe("websockets");
    expect(readDeviceTransport()).toBe("websockets");
  });

  test("chooses WebRTC only when the engine serves it alongside WebSockets", async () => {
    vi.stubGlobal("RTCPeerConnection", class {});
    const fetchMock = vi.fn().mockImplementation(async () =>
      new Response(JSON.stringify({
        available_modes: ["websockets", "webrtc"],
        concurrent: true,
        transport_ready: { websockets: true, webrtc: true },
      }), {
        status: 200,
        headers: { "content-type": "application/json" },
      })
    );
    vi.stubGlobal("fetch", fetchMock);
    expect(await probeStreamTransport(frame)).toMatchObject({ concurrent: true });
    expect(await chooseStreamTransport(frame)).toBe("webrtc");
    expect(String(fetchMock.mock.calls[0]?.[0])).toContain(`${frame}api/status`);
  });

  test("stays on WebSockets without a status answer or a peer connection", async () => {
    vi.stubGlobal("RTCPeerConnection", class {});
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(new Response("", { status: 404 })));
    expect(await chooseStreamTransport(frame)).toBe("websockets");

    vi.stubGlobal("RTCPeerConnection", undefined);
    expect(await chooseStreamTransport(frame)).toBe("websockets");
  });

  test("a saved fallback wins over a probe", async () => {
    writeDeviceTransport("websockets");
    const fetchMock = vi.fn();
    vi.stubGlobal("fetch", fetchMock);
    expect(await chooseStreamTransport(frame)).toBe("websockets");
    expect(fetchMock).not.toHaveBeenCalled();
  });
});
