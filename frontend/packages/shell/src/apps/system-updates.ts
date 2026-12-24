import type { ShellRequest } from "../snapshot-client";

export type SystemUpdateChannel = "stable" | "beta";

export interface SystemUpdateRelease {
  version: string;
  channel: string;
  kind: "patch" | "minor" | "major";
  title: string;
  notes: string;
  page: string;
  url: string;
  size: number;
}

export interface SystemUpdateDownload {
  version: string;
  bytes: number;
  total: number;
  ready: boolean;
  finalizing: boolean;
}

const installPhases = ["verifying", "backing-up", "writing", "finalizing"] as const;
export type SystemInstallPhase = typeof installPhases[number];
export interface SystemInstallProgress {
  phase: SystemInstallPhase;
  written: number;
  total: number;
}

function parseInstallProgress(value: unknown): SystemInstallProgress | null {
  if (!value || typeof value !== "object") return null;
  const { phase, written, total } = value as Record<string, unknown>;
  if (!installPhases.some((candidate) => candidate === phase) ||
      typeof written !== "number" || !Number.isSafeInteger(written) || written < 0 ||
      typeof total !== "number" || !Number.isSafeInteger(total) || total < written) return null;
  return { phase: phase as SystemInstallPhase, written, total };
}

export interface SystemSlotStatus {
  ok: boolean;
  activeSlot: string | null;
  nextSlot: string | null;
  bootOk: boolean;
  bootCount: number;
  rollbackArmed: boolean;
  rollbackAvailable: boolean;
  updatedVersion: string | null;
  installProgress?: SystemInstallProgress | null;
}

export interface SystemUpdateStatus {
  disabled: string | null;
  repository: string;
  installedVersion: string;
  channel: SystemUpdateChannel;
  autoDownload: boolean;
  sequential: boolean;
  chainTarget: string | null;
  checking: boolean;
  checkedAt: number;
  error: string | null;
  errorDetail: string | null;
  installing: boolean;
  selectedVersion: string | null;
  update: SystemUpdateRelease | null;
  updates: SystemUpdateRelease[];
  download: SystemUpdateDownload | null;
  system: SystemSlotStatus | null;
}

function parseStatus(value: unknown): SystemUpdateStatus | null {
  if (!value || typeof value !== "object") return null;
  const raw = value as Record<string, unknown>;
  if (raw.systemUpdateVersion !== 1) return null;
  const channel: SystemUpdateChannel = raw.channel === "beta" ? "beta" : "stable";
  const parseRelease = (value: unknown): SystemUpdateRelease | null => {
    if (!value || typeof value !== "object") return null;
    const item = value as Record<string, unknown>;
    if (typeof item.version !== "string" || typeof item.url !== "string") return null;
    const kind = item.kind === "major" ? "major" : item.kind === "minor" ? "minor" : "patch";
    return {
      version: item.version,
      channel: typeof item.channel === "string" ? item.channel : "stable",
      kind,
      title: typeof item.title === "string" ? item.title : item.version,
      notes: typeof item.notes === "string" ? item.notes : "",
      page: typeof item.page === "string" ? item.page : "",
      url: item.url,
      size: typeof item.size === "number" ? item.size : 0
    } satisfies SystemUpdateRelease;
  };
  const update = parseRelease(raw.update);
  const updates = Array.isArray(raw.updates)
    ? raw.updates.map(parseRelease).filter((item): item is SystemUpdateRelease => item !== null)
    : update ? [update] : [];
  const download = raw.download && typeof raw.download === "object"
    ? (() => {
      const item = raw.download as Record<string, unknown>;
      if (typeof item.version !== "string") return null;
      return {
        version: item.version,
        bytes: typeof item.bytes === "number" ? item.bytes : 0,
        total: typeof item.total === "number" ? item.total : 0,
        ready: item.ready === true,
        finalizing: item.finalizing === true
      } satisfies SystemUpdateDownload;
    })()
    : null;
  const system = raw.system && typeof raw.system === "object"
    ? (() => {
      const item = raw.system as Record<string, unknown>;
      if (item.ok !== true) return { ok: false, activeSlot: null, nextSlot: null, bootOk: false, bootCount: 0, rollbackArmed: false, rollbackAvailable: false, updatedVersion: null } satisfies SystemSlotStatus;
      return {
        ok: true,
        activeSlot: typeof item.activeSlot === "string" ? item.activeSlot : null,
        nextSlot: typeof item.nextSlot === "string" ? item.nextSlot : null,
        bootOk: item.bootOk === true,
        bootCount: typeof item.bootCount === "number" ? item.bootCount : 0,
        rollbackArmed: item.rollbackArmed === true,
        rollbackAvailable: item.rollbackAvailable === true,
        updatedVersion: typeof item.updatedVersion === "string" ? item.updatedVersion : null,
        installProgress: parseInstallProgress(item.installProgress)
      } satisfies SystemSlotStatus;
    })()
    : null;
  return {
    disabled: typeof raw.disabled === "string" ? raw.disabled : null,
    repository: typeof raw.repository === "string" ? raw.repository : "https://github.com/rumahl/rumahl",
    installedVersion: typeof raw.installedVersion === "string" ? raw.installedVersion : "",
    channel,
    autoDownload: raw.autoDownload === true,
    sequential: raw.sequential !== false,
    chainTarget: typeof raw.chainTarget === "string" ? raw.chainTarget : null,
    checking: raw.checking === true,
    checkedAt: typeof raw.checkedAt === "number" ? raw.checkedAt : 0,
    error: typeof raw.error === "string" ? raw.error : null,
    errorDetail: typeof raw.errorDetail === "string" ? raw.errorDetail : null,
    installing: raw.installing === true,
    selectedVersion: typeof raw.selectedVersion === "string" ? raw.selectedVersion : update?.version ?? null,
    update,
    updates,
    download,
    system
  };
}

async function payload(request: ShellRequest, path: string, init: RequestInit = {}): Promise<unknown> {
  const response = await request(path, {
    cache: "no-store",
    credentials: "same-origin",
    headers: { Accept: "application/json", "Content-Type": "application/json" },
    ...init
  });
  if (!response.ok) throw new Error(`system update: ${response.status}`);
  return response.json();
}

export async function fetchSystemUpdates(request: ShellRequest, signal: AbortSignal): Promise<SystemUpdateStatus | null> {
  return parseStatus(await payload(request, "/api/v1/shell/system-updates", { signal }));
}

export async function saveSystemUpdateSettings(
  request: ShellRequest,
  settings: { channel: SystemUpdateChannel; autoDownload: boolean; sequential: boolean },
  signal: AbortSignal
): Promise<SystemUpdateStatus | null> {
  return parseStatus(await payload(request, "/api/v1/shell/system-updates", {
    method: "PUT",
    body: JSON.stringify(settings),
    signal
  }));
}

export async function checkSystemUpdates(request: ShellRequest, signal: AbortSignal): Promise<SystemUpdateStatus | null> {
  return parseStatus(await payload(request, "/api/v1/shell/system-updates/check", { method: "POST", body: "{}", signal }));
}

export async function downloadSystemUpdate(request: ShellRequest, signal: AbortSignal): Promise<SystemUpdateStatus | null> {
  return parseStatus(await payload(request, "/api/v1/shell/system-updates/download", { method: "POST", body: "{}", signal }));
}

export async function discardSystemUpdate(request: ShellRequest, signal: AbortSignal): Promise<SystemUpdateStatus | null> {
  return parseStatus(await payload(request, "/api/v1/shell/system-updates/discard", { method: "POST", body: "{}", signal }));
}

export async function installSystemUpdate(request: ShellRequest, signal: AbortSignal): Promise<SystemUpdateStatus | null> {
  return parseStatus(await payload(request, "/api/v1/shell/system-updates/install", { method: "POST", body: "{}", signal }));
}

export async function selectSystemUpdate(request: ShellRequest, version: string, signal: AbortSignal): Promise<SystemUpdateStatus | null> {
  return parseStatus(await payload(request, "/api/v1/shell/system-updates/select", {
    method: "POST",
    body: JSON.stringify({ version }),
    signal
  }));
}

export async function rollbackSystemUpdate(request: ShellRequest, signal: AbortSignal): Promise<SystemUpdateStatus | null> {
  return parseStatus(await payload(request, "/api/v1/shell/system-updates/rollback", { method: "POST", body: "{}", signal }));
}
