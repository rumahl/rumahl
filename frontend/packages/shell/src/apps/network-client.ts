import type { ShellRequest } from "../snapshot-client";

export type NetworkMode = "dhcp" | "static";
export type ObservedMode = "automatic" | "self-assigned" | "none";

export interface NetworkConfig {
  interface: string;
  mode: NetworkMode;
  address: string | null;
  gateway: string | null;
  dns: string[];
}

export interface NetworkObserved {
  addresses: string[];
  gateway: string | null;
  dns: string[];
  mode: ObservedMode;
}

export interface NetworkState {
  version: number;
  available: boolean;
  config: NetworkConfig | null;
  interfaces: string[];
  observed: NetworkObserved;
  administrator: boolean;
  applying: boolean;
}

export interface NetworkDraft {
  interface: string;
  mode: NetworkMode;
  address?: string;
  gateway?: string;
  dns?: string[];
}

/** Stable codes returned by the platform; the page maps them to copy. */
export class NetworkError extends Error {
  constructor(readonly code: string, readonly status: number) {
    super(code);
    this.name = "NetworkError";
  }
}

function list(value: unknown): string[] {
  return Array.isArray(value) ? value.filter((item): item is string => typeof item === "string") : [];
}

function config(value: unknown): NetworkConfig | null {
  if (!value || typeof value !== "object") return null;
  const raw = value as Record<string, unknown>;
  if (typeof raw.interface !== "string") return null;
  if (raw.mode !== "dhcp" && raw.mode !== "static") return null;
  return {
    interface: raw.interface,
    mode: raw.mode,
    address: typeof raw.address === "string" ? raw.address : null,
    gateway: typeof raw.gateway === "string" ? raw.gateway : null,
    dns: list(raw.dns)
  };
}

function observedMode(value: unknown): ObservedMode {
  return value === "automatic" || value === "self-assigned" ? value : "none";
}

export function parseNetworkState(value: unknown): NetworkState {
  if (!value || typeof value !== "object") throw new Error("invalid network state");
  const raw = value as Record<string, unknown>;
  const observed = raw.observed && typeof raw.observed === "object" ? raw.observed as Record<string, unknown> : {};
  return {
    version: typeof raw.networkVersion === "number" ? raw.networkVersion : 1,
    available: raw.available === true,
    config: config(raw.config),
    interfaces: list(raw.interfaces),
    observed: {
      addresses: list(observed.addresses),
      gateway: typeof observed.gateway === "string" ? observed.gateway : null,
      dns: list(observed.dns),
      mode: observedMode(observed.mode)
    },
    administrator: raw.administrator === true,
    applying: raw.applying === true
  };
}

async function read(response: Response): Promise<NetworkState> {
  if (response.ok) return parseNetworkState(await response.json());
  let code = "unavailable";
  try {
    const body = await response.json() as { error?: unknown };
    if (typeof body.error === "string") code = body.error;
  } catch { /* no JSON body */ }
  throw new NetworkError(code, response.status);
}

export async function fetchNetwork(request: ShellRequest, signal: AbortSignal): Promise<NetworkState> {
  const response = await request("/api/v1/shell/network", {
    cache: "no-store",
    credentials: "same-origin",
    headers: { Accept: "application/json" },
    signal
  });
  return read(response);
}

export async function saveNetwork(
  request: ShellRequest,
  draft: NetworkDraft,
  signal: AbortSignal
): Promise<NetworkState> {
  const response = await request("/api/v1/shell/network", {
    method: "PUT",
    credentials: "same-origin",
    headers: { Accept: "application/json", "Content-Type": "application/json" },
    body: JSON.stringify(draft),
    signal
  });
  return read(response);
}

/** Client-side pre-check so the user sees a field error without a round trip. */
export function validateDraft(draft: NetworkDraft): string | null {
  if (draft.mode === "dhcp") return null;
  const match = /^(\d{1,3}(?:\.\d{1,3}){3})\/(\d{1,2})$/.exec((draft.address ?? "").trim());
  if (!match) return "invalid-address";
  const octets = match[1]!.split(".").map(Number);
  if (octets.some((octet) => octet > 255)) return "invalid-address";
  const prefix = Number(match[2]);
  if (prefix < 1 || prefix > 32) return "invalid-address";
  const address = octets.reduce((value, octet) => (value * 256) + octet, 0);
  if (address === 0 || (address >>> 24) === 127 || (address >>> 24) === 169 && (address >>> 16) === 0xa9fe) return "invalid-address";
  const gateway = (draft.gateway ?? "").trim();
  if (gateway) {
    const parsed = /^(\d{1,3}(?:\.\d{1,3}){3})$/.exec(gateway);
    if (!parsed) return "invalid-gateway";
    const parts = parsed[1]!.split(".").map(Number);
    if (parts.some((octet) => octet > 255)) return "invalid-gateway";
    const value = parts.reduce((accumulator, octet) => (accumulator * 256) + octet, 0);
    const mask = prefix === 0 ? 0 : (0xffffffff << (32 - prefix)) >>> 0;
    if ((address & mask) !== (value & mask) || value === address) return "gateway-outside-subnet";
  }
  for (const server of draft.dns ?? []) {
    if (!/^[0-9a-fA-F:.]+$/.test(server.trim())) return "invalid-dns";
  }
  return null;
}
