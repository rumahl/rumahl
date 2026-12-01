import type { ShellRequest } from "../snapshot-client";

export interface WifiNetwork {
  ssid: string;
  security: string;
  signal: number;
  connected: boolean;
}

export interface WifiState {
  available: boolean;
  interfaces: string[];
  interface: string | null;
  state: string;
  connected: string | null;
  networks: WifiNetwork[];
  administrator: boolean;
}

/** Stable codes returned by the platform; the page owns the copy. */
export class WifiError extends Error {
  constructor(readonly code: string, readonly status: number) {
    super(code);
    this.name = "WifiError";
  }
}

function text(value: unknown): string | null {
  return typeof value === "string" ? value : null;
}

function network(value: unknown): WifiNetwork | null {
  if (!value || typeof value !== "object") return null;
  const raw = value as Record<string, unknown>;
  if (typeof raw.ssid !== "string" || !raw.ssid) return null;
  return {
    ssid: raw.ssid,
    security: typeof raw.security === "string" ? raw.security : "unknown",
    signal: typeof raw.signal === "number" ? raw.signal : 0,
    connected: raw.connected === true
  };
}

export function parseWifiState(value: unknown): WifiState {
  if (!value || typeof value !== "object") throw new Error("invalid wifi state");
  const raw = value as Record<string, unknown>;
  return {
    available: raw.available === true,
    interfaces: Array.isArray(raw.interfaces)
      ? raw.interfaces.filter((item): item is string => typeof item === "string")
      : [],
    interface: text(raw.interface),
    state: typeof raw.state === "string" ? raw.state : "unknown",
    connected: text(raw.connected),
    networks: Array.isArray(raw.networks)
      ? raw.networks.map(network).filter((item): item is WifiNetwork => item !== null)
      : [],
    administrator: raw.administrator === true
  };
}

async function read(response: Response): Promise<WifiState> {
  const body = await response.json().catch(() => null) as Record<string, unknown> | null;
  if (body && body.ok === true) return parseWifiState(body);
  const code = body && typeof body.error === "string" ? body.error : "unavailable";
  throw new WifiError(code, response.status);
}

export async function fetchWifi(
  request: ShellRequest,
  signal: AbortSignal,
  scan = false
): Promise<WifiState> {
  const response = await request("/api/v1/shell/network/wifi", {
    method: scan ? "POST" : "GET",
    cache: "no-store",
    credentials: "same-origin",
    headers: { Accept: "application/json" },
    ...(scan ? { body: "{}" } : {}),
    signal
  });
  return read(response);
}

export async function connectWifi(
  request: ShellRequest,
  ssid: string,
  passphrase: string,
  signal: AbortSignal
): Promise<WifiState> {
  const response = await request("/api/v1/shell/network/wifi/connect", {
    method: "POST",
    credentials: "same-origin",
    headers: { Accept: "application/json", "Content-Type": "application/json" },
    body: JSON.stringify({ ssid, passphrase }),
    signal
  });
  return read(response);
}

export async function disconnectWifi(
  request: ShellRequest,
  signal: AbortSignal
): Promise<WifiState> {
  const response = await request("/api/v1/shell/network/wifi/disconnect", {
    method: "POST",
    credentials: "same-origin",
    headers: { Accept: "application/json", "Content-Type": "application/json" },
    body: "{}",
    signal
  });
  return read(response);
}
