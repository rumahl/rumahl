// The streaming transport follows the network the page is on, not a fixed
// address list. The engine reports which transports it serves; this device
// remembers what worked for it in this tab, and a failed WebRTC media path
// falls back to WebSockets without touching any other device.

export type StreamTransport = "webrtc" | "websockets";

/** Session storage key: a fallback applies to this tab, not the whole device. */
export const TRANSPORT_STORAGE_KEY = "rumahl.streaming.transport";

interface EngineStatus {
  available_modes?: unknown;
  concurrent?: unknown;
}

/**
 * The engine client keeps its transport in localStorage under `origin +
 * pathname`, sanitized the same way. Writing that key before the iframe loads
 * makes the client start on the chosen transport.
 */
export function streamModeStorageKey(frameUrl: string): string {
  const url = new URL(frameUrl, window.location.origin);
  const appName = (url.origin + url.pathname).replace(/[^a-zA-Z0-9._-]/g, "_");
  return `${appName}_stream_mode`;
}

/** The fallback this tab already settled on, if any. */
export function readDeviceTransport(): StreamTransport | null {
  try {
    const value = sessionStorage.getItem(TRANSPORT_STORAGE_KEY);
    return value === "webrtc" || value === "websockets" ? value : null;
  } catch {
    return null;
  }
}

/** Remember a transport for this tab; a new tab tries the automatic choice again. */
export function writeDeviceTransport(mode: StreamTransport): void {
  try {
    sessionStorage.setItem(TRANSPORT_STORAGE_KEY, mode);
  } catch {
    // Private storage stays automatic for this load.
  }
}

/** Point the engine client at `mode` before its iframe mounts. */
export function applyStreamTransport(frameUrl: string, mode: StreamTransport): void {
  try {
    localStorage.setItem(streamModeStorageKey(frameUrl), mode);
  } catch {
    // The engine falls back to its own stored choice.
  }
}

/**
 * Ask the engine through the gateway what it currently serves. `null` means
 * the engine did not answer or the session has no status route, which keeps
 * the page on WebSockets.
 */
export async function probeStreamTransport(frameUrl: string): Promise<EngineStatus | null> {
  if (typeof RTCPeerConnection !== "function") return null;
  const statusUrl = new URL("api/status", new URL(frameUrl, window.location.origin));
  try {
    const response = await fetch(statusUrl, {
      credentials: "same-origin",
      cache: "no-store",
    });
    if (!response.ok) return null;
    const body = (await response.json()) as EngineStatus;
    return body && typeof body === "object" ? body : null;
  } catch {
    return null;
  }
}

/**
 * The transport this page should start on: the tab's remembered fallback,
 * else WebRTC when the engine serves both transports side by side and this
 * browser can decode a peer connection. Everything else stays on the proven
 * WebSockets path.
 */
export async function chooseStreamTransport(frameUrl: string): Promise<StreamTransport> {
  const saved = readDeviceTransport();
  if (saved) return saved;
  const status = await probeStreamTransport(frameUrl);
  const available = Array.isArray(status?.available_modes)
    ? status.available_modes.filter((value): value is string => typeof value === "string")
    : [];
  if (status?.concurrent === true && available.includes("webrtc")) return "webrtc";
  return "websockets";
}
