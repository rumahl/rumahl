import type { ShellRequest } from "../snapshot-client";

/** Typed access to the recovery / audit API (see platform-web/src/server.rs). */
export interface AuditEvent {
  sequence: number;
  at: number;
  actor: string;
  action: string;
  outcome: "success" | "denied" | "failure";
  target: string | null;
}
export interface AuditPage {
  events: AuditEvent[];
  nextOffset: number | null;
}
export interface AuditFilter {
  includeApi?: boolean;
  action?: string | undefined;
  actor?: string | undefined;
  outcome?: string | undefined;
  target?: string | undefined;
  since?: number | undefined;
  limit?: number | undefined;
  offset?: number | undefined;
}
export interface RecoveryComponent {
  id: string;
  kind: string;
  state: string;
  restartable: boolean;
  core?: boolean;
  usage?: { cpuPercent?: number | null; memoryBytes?: number | null };
}
export interface RecoveryStatus {
  ok: boolean;
  level: "information" | "warning" | "error";
  now: number;
  lastAuditSequence: number;
  checks: { id: string; state: string }[];
}
export interface SensorMetric {
  id: string;
  label: string;
  value: number;
  unit: string;
  level: "information" | "warning" | "error";
}
export interface NetworkRates {
  rxBytesPerSec: number;
  txBytesPerSec: number;
  rxBytesTotal: number;
  txBytesTotal: number;
}
export interface DiskRates {
  readBytesPerSec: number;
  writeBytesPerSec: number;
  activePercent: number | null;
}
export interface Sensors {
  sensorsVersion: number;
  host: string | null;
  uptime: number | null;
  cores: number;
  level: "information" | "warning" | "error";
  at: number;
  metrics: SensorMetric[];
  coreUsage?: number[];
  network?: NetworkRates | null;
  disk?: DiskRates | null;
}

export interface ProcessInfo {
  pid: number;
  ppid: number;
  name: string;
  displayName: string;
  command: string;
  user: string;
  state: string;
  cpuPercent: number | null;
  memoryBytes: number;
  threads: number;
  networkBytesPerSec: number | null;
  protected: boolean;
}
export interface ProcessActionResult {
  pid: number;
  ok: boolean;
  error?: string;
}
export interface ProcessSnapshot {
  processesVersion: number;
  at: number;
  count: number;
  processes: ProcessInfo[];
}

async function getJson<T>(request: ShellRequest, path: string, signal?: AbortSignal): Promise<T> {
  const response = await request(path, { credentials: "same-origin", cache: "no-store", ...(signal ? { signal } : {}) });
  if (!response.ok) throw new Error(`recovery ${response.status}`);
  return (await response.json()) as T;
}

export function fetchAudit(request: ShellRequest, filter: AuditFilter, signal?: AbortSignal): Promise<AuditPage> {
  const query = new URLSearchParams();
  if (filter.action) query.set("action", filter.action);
  if (filter.actor) query.set("actor", filter.actor);
  if (filter.outcome) query.set("outcome", filter.outcome);
  if (filter.target) query.set("target", filter.target);
  if (filter.since) query.set("since", String(filter.since));
  if (filter.includeApi) query.set("includeApi", "true");
  query.set("limit", String(filter.limit ?? 100));
  query.set("offset", String(filter.offset ?? 0));
  return getJson(request, `/api/v1/recovery/audit?${query.toString()}`, signal);
}

export function fetchRecoveryStatus(request: ShellRequest): Promise<RecoveryStatus> {
  return getJson(request, "/api/v1/shell/health");
}

export function fetchComponents(request: ShellRequest): Promise<{ components: RecoveryComponent[] }> {
  return getJson(request, "/api/v1/recovery/components");
}

export function fetchSensors(request: ShellRequest): Promise<Sensors> {
  return getJson(request, "/api/v1/recovery/sensors");
}

export function fetchProcesses(request: ShellRequest): Promise<ProcessSnapshot> {
  return getJson(request, "/api/v1/shell/processes");
}

export async function processAction(
  request: ShellRequest,
  action: "terminate" | "kill" | "suspend" | "resume",
  pids: readonly number[],
  signal: AbortSignal,
): Promise<ProcessActionResult[]> {
  const response = await request("/api/v1/shell/processes/action", {
    method: "POST",
    cache: "no-store",
    credentials: "same-origin",
    signal,
    headers: { Accept: "application/json", "Content-Type": "application/json" },
    body: JSON.stringify({ action, pids }),
  });
  if (!response.ok) throw new Error(`process action ${response.status}`);
  const value = await response.json() as { results?: unknown };
  if (!Array.isArray(value.results)) throw new Error("invalid process action result");
  return value.results.filter((entry): entry is ProcessActionResult =>
    Boolean(entry) && typeof entry === "object" &&
    typeof (entry as ProcessActionResult).pid === "number" &&
    typeof (entry as ProcessActionResult).ok === "boolean"
  );
}

export function runSelfHeal(request: ShellRequest): Promise<Response> {
  return request("/api/v1/recovery/self-heal", { method: "POST", credentials: "same-origin" });
}

export function restartComponent(request: ShellRequest, target: "shell" | "app", ids?: { appId: string; installationId: string }): Promise<Response> {
  return request("/api/v1/recovery/restart", {
    method: "POST",
    credentials: "same-origin",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ target, ...(ids ?? {}) }),
  });
}

/** Reports a shell activity (navigation, mode, window) to the central log. */
export function reportActivity(request: ShellRequest, action: string): void {
  void request("/api/v1/shell/report", {
    method: "POST",
    credentials: "same-origin",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ action: action.slice(0, 200) }),
  }).catch(() => undefined);
}

/** The known audit actions, for the event monitor's filter. */
export const AUDIT_ACTIONS = [
  "sign-in", "sign-in-failed", "sign-out", "reauthenticate", "reauthenticate-failed",
  "os-mode-changed", "app-launched", "app-launch-failed", "app-runtime-started",
  "app-runtime-stopped", "app-operation-started", "app-installed", "app-uninstalled", "app-imported",
  "capability-invoked", "capability-denied", "grant-issued", "grant-revoked",
  "app-file-access", "host-file-changed", "app-crashed", "app-background-error", "app-unresponsive",
  "service-started", "service-stopped", "service-stale", "service-recovered",
  "self-heal", "maintenance", "system-started", "system-stopped", "activity"
] as const;
