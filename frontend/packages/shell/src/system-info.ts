import { useEffect, useState } from "react";
import type { ShellRequest } from "./snapshot-client";

export type SystemLevel = "information" | "warning" | "error";

export interface SensorMetric {
  id: string;
  label: string;
  value: number;
  unit: string;
  level: SystemLevel;
}

export interface SystemSensors {
  sensorsVersion: number;
  host: string | null;
  uptime: number | null;
  cores: number;
  level: SystemLevel;
  at: number;
  metrics: SensorMetric[];
  coreUsage?: number[];
  network?: { rxBytesPerSec: number; txBytesPerSec: number; rxBytesTotal: number; txBytesTotal: number } | null;
  disk?: { readBytesPerSec: number; writeBytesPerSec: number; activePercent: number | null } | null;
}

export interface DiskDevice {
  name: string;
  parent?: string | null;
  kind: string;
  size: number;
  mount: string | null;
  fstype: string | null;
  model: string | null;
  percent: number | null;
  level: SystemLevel;
}

export interface NetworkInterface {
  name: string;
  state: string;
  mac: string | null;
  addresses: string[];
  kind?: string;
  mtu?: number | null;
  speedMbps?: number | null;
  rxBytes?: number | null;
  txBytes?: number | null;
}

export interface SystemNetwork {
  hostname: string | null;
  interfaces: NetworkInterface[];
  gateway: string | null;
  dns: string[];
  dnsSearch?: string[];
  level: SystemLevel;
}

export interface SystemStorage {
  mount: string | null;
  total: number | null;
  used: number | null;
  available: number | null;
  percent: number | null;
  level: SystemLevel;
}

export interface SystemOs {
  version: string | null;
  osRelease: Record<string, string>;
  build: string | null;
  kernel: string | null;
}

export interface SystemInfoData {
  systemInfoVersion: number;
  at: number;
  hardware: {
    sensors: SystemSensors;
    cpuModel: string | null;
    memoryTotal: number | null;
    memoryUsed: number | null;
    swapTotal?: number | null;
    swapUsed?: number | null;
    disks: DiskDevice[];
  };
  system: {
    network: SystemNetwork;
    storage: SystemStorage;
    os: SystemOs;
  };
}

export interface NetworkCheck {
  id: string;
  target: string | null;
  ok: boolean;
}

export interface NetworkTestResult {
  ok: boolean;
  at: number;
  checks: NetworkCheck[];
}

export interface StorageAppUsage {
  id: string;
  installationId: string;
  title: string;
  usedBytes: number | null;
  quotaBytes: number;
  system: string | null;
}

export interface StorageDetail {
  storageInfoVersion: number;
  at: number;
  root: SystemStorage;
  disks: DiskDevice[];
  personal: { usedBytes: number | null; quotaBytes: number };
  apps: StorageAppUsage[];
  appQuotaBytes: number;
}

async function getJson<T>(request: ShellRequest, path: string, signal?: AbortSignal): Promise<T> {
  const response = await request(path, {
    credentials: "same-origin",
    cache: "no-store",
    headers: { Accept: "application/json" },
    ...(signal ? { signal } : {})
  });
  if (!response.ok) throw new Error(`system info request failed: ${response.status}`);
  return (await response.json()) as T;
}

/** OS-owned read-only hardware and system information for Settings. */
export function fetchSystemInfo(request: ShellRequest, signal?: AbortSignal): Promise<SystemInfoData> {
  return getJson<SystemInfoData>(request, "/api/v1/shell/system", signal);
}

/** Detailed storage breakdown: volumes, personal files and app data usage. */
export function fetchStorageDetail(request: ShellRequest, signal?: AbortSignal): Promise<StorageDetail> {
  return getJson<StorageDetail>(request, "/api/v1/shell/system/storage", signal);
}

export type PowerSystemAction = "restart" | "shutdown";
export type PowerSystemErrorCode = "forbidden" | "unavailable" | "failed";

export class PowerSystemError extends Error {
  readonly code: PowerSystemErrorCode;
  constructor(code: PowerSystemErrorCode) {
    super(code);
    this.name = "PowerSystemError";
    this.code = code;
  }
}

/** Requests a full OS restart or power-off through the privileged device broker. */
export async function powerSystem(
  request: ShellRequest,
  action: PowerSystemAction,
  signal?: AbortSignal,
): Promise<void> {
  const response = await request("/api/v1/shell/system/power", {
    method: "POST",
    credentials: "same-origin",
    cache: "no-store",
    headers: { "Content-Type": "application/json", Accept: "application/json" },
    body: JSON.stringify({ action }),
    ...(signal ? { signal } : {}),
  });
  if (!response.ok) {
    throw new PowerSystemError(response.status === 403
      ? "forbidden"
      : response.status === 502 || response.status === 503 || response.status === 504
        ? "unavailable"
        : "failed");
  }
  const value = await response.json().catch(() => null) as { ok?: unknown } | null;
  if (value?.ok !== true) throw new PowerSystemError("failed");
}

/** Active server-side connectivity check: gateway, DNS, name resolution, internet. */
export async function runSystemNetworkTest(request: ShellRequest, signal?: AbortSignal): Promise<NetworkTestResult> {
  const response = await request("/api/v1/shell/system/network-test", {
    method: "POST",
    credentials: "same-origin",
    cache: "no-store",
    headers: { Accept: "application/json" },
    ...(signal ? { signal } : {})
  });
  if (!response.ok) throw new Error(`network test failed: ${response.status}`);
  const value = (await response.json()) as Partial<NetworkTestResult>;
  if (!Array.isArray(value.checks)) throw new Error("invalid network test response");
  return {
    ok: value.ok === true,
    at: typeof value.at === "number" ? value.at : 0,
    checks: value.checks.filter((check): check is NetworkCheck =>
      Boolean(check) && typeof check.id === "string" && typeof check.ok === "boolean" &&
      (check.target === null || typeof check.target === "string"))
  };
}


export interface WiredNetworkSetting {
  interface: string;
  mode: "auto" | "static";
  address: string | null;
  prefix: number | null;
  gateway: string | null;
  dns: string[];
}

export interface WifiProfile {
  ssid: string;
  security: "psk" | "open";
  hidden: boolean;
}

export interface NetworkSettings {
  available: boolean;
  wired: WiredNetworkSetting[];
  wifi: WifiProfile[];
}

export interface WiredNetworkInput {
  interface: string;
  mode: "auto" | "static";
  address?: string;
  prefix?: number;
  gateway?: string;
  dns?: string[];
}

export interface WifiNetworkInput {
  ssid: string;
  security: "psk" | "open";
  password?: string;
  hidden?: boolean;
}

export class NetworkSettingsError extends Error {
  constructor(readonly code: string, readonly status: number) {
    super(code);
    this.name = "NetworkSettingsError";
  }
}

export async function fetchNetworkSettings(request: ShellRequest, signal?: AbortSignal): Promise<NetworkSettings> {
  const value = await getJson<Partial<NetworkSettings>>(request, "/api/v1/shell/system/network-settings", signal);
  return {
    available: value.available === true,
    wired: Array.isArray(value.wired) ? value.wired : [],
    wifi: Array.isArray(value.wifi) ? value.wifi : []
  };
}

async function postNetworkSetting<T>(request: ShellRequest, path: string, body: unknown, signal?: AbortSignal): Promise<T> {
  const response = await request(path, {
    method: "POST",
    credentials: "same-origin",
    cache: "no-store",
    headers: { "Content-Type": "application/json", Accept: "application/json" },
    body: JSON.stringify(body),
    ...(signal ? { signal } : {})
  });
  const value = await response.json().catch(() => null) as { error?: unknown } | null;
  if (!response.ok) {
    const code = value && typeof value.error === "string" ? value.error : "network-config-failed";
    throw new NetworkSettingsError(code, response.status);
  }
  return value as T;
}

export function applyWiredNetwork(request: ShellRequest, input: WiredNetworkInput, signal?: AbortSignal): Promise<{ ok: boolean }> {
  return postNetworkSetting(request, "/api/v1/shell/system/network/wired", input, signal);
}

export function applyWifiNetwork(request: ShellRequest, input: WifiNetworkInput, signal?: AbortSignal): Promise<{ ok: boolean }> {
  return postNetworkSetting(request, "/api/v1/shell/system/network/wifi", input, signal);
}

export function forgetWifiNetwork(request: ShellRequest, ssid: string, signal?: AbortSignal): Promise<{ ok: boolean }> {
  return postNetworkSetting(request, "/api/v1/shell/system/network/wifi/forget", { ssid }, signal);
}

export interface WebSettings {
  available: boolean;
  redirectHttpToHttps: boolean;
}

export async function fetchWebSettings(request: ShellRequest, signal?: AbortSignal): Promise<WebSettings> {
  const value = await getJson<Partial<WebSettings>>(request, "/api/v1/shell/system/web-settings", signal);
  return {
    available: value.available === true,
    redirectHttpToHttps: value.redirectHttpToHttps === true
  };
}

export async function applyWebSettings(
  request: ShellRequest,
  redirectHttpToHttps: boolean,
  signal?: AbortSignal
): Promise<WebSettings> {
  const value = await postNetworkSetting<{ ok: boolean; redirectHttpToHttps?: unknown }>(
    request,
    "/api/v1/shell/system/web-settings",
    { redirectHttpToHttps },
    signal
  );
  return { available: true, redirectHttpToHttps: value.redirectHttpToHttps === true };
}

export interface SystemInfoState {
  data: SystemInfoData | null;
  error: boolean;
  loading: boolean;
  refresh: () => void;
}

/** Polls the OS Settings system endpoint while the Settings view is open. */
export function useSystemInfo(request: ShellRequest | undefined, intervalMs = 15_000): SystemInfoState {
  const [data, setData] = useState<SystemInfoData | null>(null);
  const [error, setError] = useState(false);
  const [loading, setLoading] = useState(Boolean(request));
  const [revision, setRevision] = useState(0);
  useEffect(() => {
    if (!request) {
      setData(null);
      setError(false);
      setLoading(false);
      return;
    }
    let canceled = false;
    const controller = new AbortController();
    const load = () => {
      fetchSystemInfo(request, controller.signal).then((value) => {
        if (canceled) return;
        setData(value);
        setError(false);
        setLoading(false);
      }).catch((failure: unknown) => {
        if (canceled || (failure instanceof DOMException && failure.name === "AbortError")) return;
        setError(true);
        setLoading(false);
      });
    };
    load();
    const timer = window.setInterval(load, Math.max(2_000, intervalMs));
    return () => {
      canceled = true;
      controller.abort();
      window.clearInterval(timer);
    };
  }, [request, intervalMs, revision]);
  return { data, error, loading, refresh: () => {
    if (!request) return;
    setLoading(true);
    setRevision((value) => value + 1);
  } };
}

export interface StorageDetailState {
  data: StorageDetail | null;
  error: boolean;
  loading: boolean;
  refresh: () => void;
}

/** Loads the detailed storage breakdown while the Storage page is open. */
export function useStorageDetail(request: ShellRequest | undefined, intervalMs = 20_000): StorageDetailState {
  const [data, setData] = useState<StorageDetail | null>(null);
  const [error, setError] = useState(false);
  const [loading, setLoading] = useState(Boolean(request));
  const [revision, setRevision] = useState(0);
  useEffect(() => {
    if (!request) {
      setData(null);
      setError(false);
      setLoading(false);
      return;
    }
    let canceled = false;
    const controller = new AbortController();
    const load = () => {
      fetchStorageDetail(request, controller.signal).then((value) => {
        if (canceled) return;
        setData(value);
        setError(false);
        setLoading(false);
      }).catch((failure: unknown) => {
        if (canceled || (failure instanceof DOMException && failure.name === "AbortError")) return;
        setError(true);
        setLoading(false);
      });
    };
    load();
    const timer = window.setInterval(load, Math.max(3_000, intervalMs));
    const onVisible = () => { if (document.visibilityState === "visible") load(); };
    const onFocus = () => load();
    document.addEventListener("visibilitychange", onVisible);
    window.addEventListener("focus", onFocus);
    return () => {
      canceled = true;
      controller.abort();
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", onVisible);
      window.removeEventListener("focus", onFocus);
    };
  }, [request, intervalMs, revision]);
  return { data, error, loading, refresh: () => {
    if (!request) return;
    setLoading(true);
    setRevision((value) => value + 1);
  } };
}
