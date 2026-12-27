import type { MessageKey } from "@rumahl/ui/i18n/locales/en";
import type { ShellRequest } from "../snapshot-client";
import type { BridgeCapabilityOutcome, BridgeCapabilityResource } from "@rumahl/contracts/bridge";
import { APP_ID } from "../routing/paths";
const INSTALLATION = /^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;
const LEASE = /^[0-9a-f]{64}$/;
const SETTING_KEY = /^[a-z0-9._-]{1,64}$/;
const SETTING_TYPES = ["text", "number", "boolean", "secret", "select"] as const;
export type AppSettingType = (typeof SETTING_TYPES)[number];
export interface AppSettingOption {
  value: string;
  label: string;
}
export interface AppSetting {
  key: string;
  title: string;
  description?: string;
  type: AppSettingType;
  required: boolean;
  options: readonly AppSettingOption[];
  /** Container environment variable this setting is injected as. */
  environment?: string;
  /** Signed default value matching the declared setting type. */
  default?: string | number | boolean;
}
export interface AppSettings {
  id: string;
  installationId: string;
  manifest: readonly AppSetting[];
  values: Readonly<Record<string, string | number | boolean>>;
  secrets: readonly string[];
  extended: null;
}
export interface AppEnvironmentVariable {
  name: string;
  value: string;
}
export interface AppEnvironment {
  entries: readonly AppEnvironmentVariable[];
  restarted: boolean;
}
export type AppLifecycle = "always-on" | "on-demand";
export interface AppLifecycleInfo {
  lifecycle: AppLifecycle;
}
export interface AppServicePort {
  key: string;
  service: string;
  containerPort: number;
  protocols: readonly ("tcp" | "udp")[];
  hostPort: number;
  automaticPort: number;
  manual: boolean;
  requestedPort: number | null;
}
export interface AppServicePorts {
  ports: readonly AppServicePort[];
  restarted?: boolean;
}
export interface AppServicePortChange {
  key: string;
  port: number | null;
}
export interface AppDataEntry {
  name: string;
  directory: boolean;
  size: number;
}
export type AppData =
  | { kind: "directory"; path: string; entries: readonly AppDataEntry[] }
  | { kind: "file"; path: string; size: number; contentType: string; text: string | null };
export interface InstalledApp {
  id: string;
  installationId: string;
  title: string;
  version: string;
  launchable: boolean;
  /** Container app without a window-capable entrypoint (background service). */
  background?: boolean;
  /** Permission ids the app's manifest declares (used to gate the OS bridge). */
  capabilities?: readonly string[];
  /** System components the app requires, for example the rumahl Display Engine. */
  systemCapabilities?: readonly string[];
  /** Runtime kind declared by the app. Container apps can be controlled. */
  runtime?: "web" | "native" | "container" | "upstream";
  /** Runtime lifecycle declared by the app: `always-on` (service) or `on-demand`. */
  lifecycle?: "always-on" | "on-demand";
  /** External services the app ships a connector bundle for. */
  connectors?: readonly string[];
  /** Signed system app or service; services never appear in the app grid. */
  system?: "app" | "service";
}
function record(value: unknown): Record<string, unknown> {
  if (typeof value !== "object" || !value || Array.isArray(value)) throw new Error("invalid app response");
  return value as Record<string, unknown>;
}
export class AppActionError extends Error {
  readonly code: string;
  readonly detail: string | null;
  readonly retryable: boolean;
  readonly status: number | null;
  constructor(code: string, detail: string | null = null, retryable = false, status: number | null = null) {
    super(detail ? `${code}: ${detail}` : code);
    this.name = "AppActionError";
    this.code = code;
    this.detail = detail;
    this.retryable = retryable;
    this.status = status;
  }
}
const TOKEN = /^[A-Za-z0-9._-]{1,64}$/;
const OPERATION_ID = /^[A-Za-z0-9._-]{1,64}$/;
export type AppOperationAction = "install" | "update" | "uninstall" | "start" | "stop";
export interface AppOperationErrorInfo {
  code: string;
  detail: string | null;
  retryable: boolean;
}
export interface AppOperationLogEntry {
  at: number;
  stage: string;
  progress: number;
  detail: string | null;
}
export interface AppOperation {
  operationId: string;
  appId: string | null;
  title: string | null;
  action: AppOperationAction;
  state: "running" | "succeeded" | "failed";
  stage: string;
  progress: number;
  detail: string | null;
  startedAt: number;
  finishedAt: number | null;
  result: unknown;
  error: AppOperationErrorInfo | null;
  log: readonly AppOperationLogEntry[];
}
export function parseAppOperation(value: unknown): AppOperation {
  const object = record(value);
  if (object.operationVersion !== 1 ||
      typeof object.operationId !== "string" || !OPERATION_ID.test(object.operationId) ||
      (object.appId !== null && (typeof object.appId !== "string" || !APP_ID.test(object.appId))) ||
      (object.title !== null && (typeof object.title !== "string" || object.title.length > 256)) ||
      (object.action !== "install" && object.action !== "update" && object.action !== "uninstall" && object.action !== "start" && object.action !== "stop") ||
      (object.state !== "running" && object.state !== "succeeded" && object.state !== "failed") ||
      typeof object.stage !== "string" || !TOKEN.test(object.stage) ||
      typeof object.startedAt !== "number" || !Number.isFinite(object.startedAt) || object.startedAt < 0 ||
      (object.finishedAt !== null && (typeof object.finishedAt !== "number" || !Number.isFinite(object.finishedAt) || object.finishedAt < 0))) {
    throw new Error("invalid app operation");
  }
  let error: AppOperationErrorInfo | null = null;
  if (object.error !== null && object.error !== undefined) {
    const failure = record(object.error);
    if (typeof failure.code !== "string" || !TOKEN.test(failure.code) ||
        (failure.detail !== null && failure.detail !== undefined && typeof failure.detail !== "string") ||
        typeof failure.retryable !== "boolean") throw new Error("invalid app operation error");
    error = { code: failure.code, detail: typeof failure.detail === "string" ? failure.detail : null, retryable: failure.retryable };
  }
  const progress = object.progress === undefined ? 0 : object.progress;
  if (typeof progress !== "number" || !Number.isInteger(progress) || progress < 0 || progress > 100) {
    throw new Error("invalid app operation progress");
  }
  const detail = object.detail === undefined || object.detail === null ? null : object.detail;
  // eslint-disable-next-line no-control-regex -- reject terminal control characters
  if (detail !== null && (typeof detail !== "string" || detail.length > 200 || /[\x00-\x1f\x7f]/.test(detail))) {
    throw new Error("invalid app operation detail");
  }
  const rawLog = object.log === undefined || object.log === null ? [] : object.log;
  if (!Array.isArray(rawLog) || rawLog.length > 64) throw new Error("invalid app operation log");
  const log: AppOperationLogEntry[] = rawLog.map((entry: unknown) => {
    const item = record(entry);
    if (typeof item.at !== "number" || !Number.isSafeInteger(item.at) || item.at < 0 ||
        typeof item.stage !== "string" || !TOKEN.test(item.stage) ||
        typeof item.progress !== "number" || !Number.isInteger(item.progress) || item.progress < 0 || item.progress > 100) {
      throw new Error("invalid app operation log entry");
    }
    const itemDetail = item.detail === undefined || item.detail === null ? null : item.detail;
    // eslint-disable-next-line no-control-regex -- reject terminal control characters
    if (itemDetail !== null && (typeof itemDetail !== "string" || itemDetail.length > 200 || /[\x00-\x1f\x7f]/.test(itemDetail))) {
      throw new Error("invalid app operation log entry detail");
    }
    return { at: item.at, stage: item.stage, progress: item.progress, detail: itemDetail };
  });
  return {
    operationId: object.operationId,
    appId: typeof object.appId === "string" ? object.appId : null,
    title: typeof object.title === "string" ? object.title : null,
    action: object.action,
    state: object.state,
    stage: object.stage,
    progress,
    detail,
    startedAt: object.startedAt,
    finishedAt: typeof object.finishedAt === "number" ? object.finishedAt : null,
    result: object.result ?? null,
    error,
    log,
  };
}
function operationError(error: AppOperationErrorInfo | null): AppActionError {
  return new AppActionError(
    error?.code ?? "operation-failed",
    error?.detail ?? null,
    error?.retryable ?? false,
  );
}
async function responseError(response: Response): Promise<Error> {
  let text = "";
  try { text = await response.text(); } catch { /* no body */ }
  if (text.length <= 8192 && text.trim().startsWith("{")) {
    try {
      const value = JSON.parse(text) as Record<string, unknown>;
      if (value.error === "system-component-required" &&
          typeof value.capability === "string" && value.capability) {
        return new SystemComponentRequiredError(
          value.capability,
          typeof value.component === "string" ? value.component : null,
          typeof value.minVersion === "string" ? value.minVersion : null,
        );
      }
      if (value.error === "action-failed" &&
          typeof value.code === "string" && TOKEN.test(value.code)) {
        return new AppActionError(
          value.code,
          typeof value.detail === "string" ? value.detail : null,
          value.retryable === true,
          response.status,
        );
      }
      if (value.error === "denied") {
        return new AppActionError("permission-denied", null, false, response.status);
      }
    } catch { /* fall through to status mapping */ }
  }
  if (response.status === 400 || response.status === 415 || response.status === 422) {
    return new AppActionError("invalid-request", `HTTP ${response.status}`, false, response.status);
  }
  if (response.status === 401) return new AppActionError("authentication-required", null, false, 401);
  if (response.status === 403) return new AppActionError("permission-denied", null, false, 403);
  if (response.status === 404) return new AppActionError("not-found", null, false, 404);
  if (response.status === 409) return new AppActionError("conflict", null, false, 409);
  if (response.status === 413) return new AppActionError("invalid-request", "request too large", false, 413);
  if (response.status === 429) return new AppActionError("rate-limited", null, true, 429);
  if (response.status === 502 || response.status === 503 || response.status === 504) {
    return new AppActionError("service-unavailable", `HTTP ${response.status}`, true, response.status);
  }
  return new AppActionError("request-failed", `HTTP ${response.status}`, response.status >= 500, response.status);
}
async function payload(response: Response, maximum: number): Promise<unknown> {
  if (!response.ok) throw await responseError(response);
  const text = await response.text();
  if (text.length > maximum) throw new Error("app response too large");
  return JSON.parse(text);
}
async function waitForAppOperation(
  request: ShellRequest,
  initial: AppOperation,
  signal: AbortSignal,
  onUpdate?: (operation: AppOperation) => void,
): Promise<AppOperation> {
  const finish = (operation: AppOperation): AppOperation => {
    if (operation.state === "failed") throw operationError(operation.error);
    return operation;
  };
  if (initial.state !== "running") return finish(initial);
  return new Promise<AppOperation>((resolve, reject) => {
    let settled = false;
    let refreshRequested = false;
    let refreshing = false;
    // Live events trigger a read of the authoritative operation snapshot. Polling
    // also recovers missed events after reconnects or background tab throttling.
    const poll = setInterval(() => { void refresh(); }, 1200);
    const cleanup = () => {
      clearInterval(poll);
      if (typeof window !== "undefined") {
        window.removeEventListener("rumahl:app-operation", onOperation);
        window.removeEventListener("rumahl:live-connected", refresh);
        window.removeEventListener("online", refresh);
      }
      signal.removeEventListener("abort", onAbort);
    };
    const settle = (operation: AppOperation) => {
      if (settled) return;
      settled = true;
      cleanup();
      try { resolve(finish(operation)); } catch (error) { reject(error); }
    };
    const fail = (error: unknown) => {
      if (settled) return;
      settled = true;
      cleanup();
      reject(error);
    };
    async function refresh() {
      if (settled || refreshing) return;
      refreshing = true;
      try {
        const response = await request(`/api/v1/shell/apps/operations/${encodeURIComponent(initial.operationId)}`, {
          cache: "no-store", credentials: "same-origin",
          headers: { Accept: "application/json" }, signal: AbortSignal.any([signal, AbortSignal.timeout(8000)]),
        });
        if (!response.ok) throw await responseError(response);
        const text = await response.text();
        if (text.length > 96 * 1024) throw new Error("app operation response too large");
        const operation = parseAppOperation(JSON.parse(text));
        if (settled || operation.operationId !== initial.operationId) return;
        onUpdate?.(operation);
        if (operation.state !== "running") settle(operation);
      } catch (error) {
        if (signal.aborted) { fail(error); return; }
        if (error instanceof SystemComponentRequiredError) { fail(error); return; }
        if (error instanceof AppActionError && error.code === "operation-not-found") { fail(error); return; }
        // Transient transport errors are retried by the fallback poll and the
        // next live-connection event.
      } finally {
        refreshing = false;
        if (refreshRequested) {
          refreshRequested = false;
          void refresh();
        }
      }
    }
    function onOperation(event: Event) {
      const detail = (event as CustomEvent<Record<string, unknown>>).detail;
      if (!detail || detail.operationId !== initial.operationId) return;
      if (refreshing) refreshRequested = true;
      else void refresh();
    }
    function onAbort() {
      fail(new DOMException("The operation was aborted.", "AbortError"));
    }
    if (typeof window !== "undefined") {
      window.addEventListener("rumahl:app-operation", onOperation);
      window.addEventListener("rumahl:live-connected", refresh);
      window.addEventListener("online", refresh);
    }
    signal.addEventListener("abort", onAbort, { once: true });
    if (signal.aborted) onAbort();
    else void refresh();
  });
}
export async function fetchAppOperations(request: ShellRequest, signal: AbortSignal): Promise<AppOperation[]> {
  const value = record(await payload(await request("/api/v1/shell/apps/operations", {
    cache: "no-store", credentials: "same-origin", headers: { Accept: "application/json" }, signal,
  }), 6 * 1024 * 1024));
  if (value.operationListVersion !== 1 || !Array.isArray(value.operations) || value.operations.length > 64)
    throw new Error("invalid app operation list");
  return value.operations.map(parseAppOperation);
}
export function parseCatalog(value: unknown): readonly InstalledApp[] {
  const object = record(value);
  if (object.catalogVersion !== 1 || !Array.isArray(object.apps) || object.apps.length > 256) throw new Error("invalid app catalog");
  const ids = new Set<string>();
  return object.apps.map((value: unknown) => {
    const app = record(value);
    if (typeof app.id !== "string" || !APP_ID.test(app.id) || ids.has(app.id) ||
        typeof app.installationId !== "string" || !INSTALLATION.test(app.installationId) ||
        typeof app.title !== "string" || !app.title.trim() || app.title.length > 256 ||
        typeof app.version !== "string" || app.version.length > 128 || typeof app.launchable !== "boolean") throw new Error("invalid app entry");
    let background: boolean | undefined;
    if (app.background !== undefined) {
      if (typeof app.background !== "boolean") throw new Error("invalid app background flag");
      background = app.background;
    }
    let capabilities: readonly string[] | undefined;
    if (app.capabilities !== undefined) {
      if (!Array.isArray(app.capabilities) || app.capabilities.length > 64 ||
          app.capabilities.some((entry) => typeof entry !== "string" || entry.length === 0 || entry.length > 255)) throw new Error("invalid app capabilities");
      capabilities = app.capabilities as string[];
    }
    let systemCapabilities: readonly string[] | undefined;
    if (app.systemCapabilities !== undefined) {
      if (!Array.isArray(app.systemCapabilities) || app.systemCapabilities.length > 64 ||
          app.systemCapabilities.some((entry) => typeof entry !== "string" || entry.length === 0 || entry.length > 255)) throw new Error("invalid app system capabilities");
      systemCapabilities = app.systemCapabilities as string[];
    }
    let runtime: "web" | "native" | "container" | "upstream" | undefined;
    if (app.runtime !== undefined) {
      if (app.runtime !== "web" && app.runtime !== "native" && app.runtime !== "container" && app.runtime !== "upstream")
        throw new Error("invalid app runtime kind");
      runtime = app.runtime;
    }
    let lifecycle: "always-on" | "on-demand" | undefined;
    if (app.lifecycle !== undefined) {
      if (app.lifecycle !== "always-on" && app.lifecycle !== "on-demand") throw new Error("invalid app lifecycle");
      lifecycle = app.lifecycle;
    }
    let connectors: readonly string[] | undefined;
    if (app.connectors !== undefined) {
      if (!Array.isArray(app.connectors) || app.connectors.length > 64 ||
          app.connectors.some((entry) => typeof entry !== "string" || entry.length === 0 || entry.length > 64)) throw new Error("invalid app connectors");
      connectors = app.connectors as string[];
    }
    let system: "app" | "service" | undefined;
    if (app.system !== undefined && app.system !== null) {
      if (app.system !== "app" && app.system !== "service") throw new Error("invalid system kind");
      system = app.system;
    }
    ids.add(app.id);
    return { id: app.id, installationId: app.installationId, title: app.title, version: app.version, launchable: app.launchable, ...(background === true ? { background: true } : {}), ...(capabilities ? { capabilities } : {}), ...(systemCapabilities ? { systemCapabilities } : {}), ...(runtime ? { runtime } : {}), ...(lifecycle ? { lifecycle } : {}), ...(connectors ? { connectors } : {}), ...(system ? { system } : {}) };
  });
}
export async function fetchCatalog(request: ShellRequest, signal: AbortSignal): Promise<readonly InstalledApp[]> {
  return parseCatalog(await payload(await request("/api/v1/shell/apps", {
    cache: "no-store", credentials: "same-origin", headers: { Accept: "application/json" }, signal
  }), 256 * 1024));
}
export class SafeModeError extends Error {
  constructor() {
    super("safe mode blocks app launches");
    this.name = "SafeModeError";
  }
}
export type AppLaunch =
  | { kind: "web"; frameUrl: string; lease: string; renewAfterSeconds: number }
  | { kind: "stream"; sessionId: string; title: string; guestChrome: boolean; windowBridge: boolean; subappStarted?: true; renewAfterSeconds: number };
const SESSION = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
export function parseLaunch(value: unknown, app: InstalledApp, shellOrigin: string, demo?: { frameOrigin: string } | undefined): AppLaunch {
  const object = record(value);
  if (object.launchVersion !== 1 || object.id !== app.id || object.installationId !== app.installationId ||
      object.renewAfterSeconds !== 30) throw new Error("invalid app launch");
  if (object.presentation === "stream") {
    const title = object.title;
    if ("lease" in object || "frameUrl" in object ||
        typeof object.sessionId !== "string" || !SESSION.test(object.sessionId) ||
        typeof title !== "string" || !title.trim() || title.length > 128 ||
        ("guestChrome" in object && object.guestChrome !== undefined && typeof object.guestChrome !== "boolean") ||
        ("windowBridge" in object && object.windowBridge !== undefined && typeof object.windowBridge !== "boolean") ||
        ("subappStarted" in object && typeof object.subappStarted !== "boolean"))
      throw new Error("invalid stream launch");
    return {
      kind: "stream",
      sessionId: object.sessionId,
      title,
      guestChrome: object.guestChrome === true,
      windowBridge: object.windowBridge === true,
      ...(object.subappStarted === true ? { subappStarted: true as const } : {}),
      renewAfterSeconds: 30
    };
  }
  if (object.presentation !== undefined && object.presentation !== "web") throw new Error("invalid app presentation");
  if ("sessionId" in object || "title" in object) throw new Error("invalid web launch");
  if (typeof object.lease !== "string" || !LEASE.test(object.lease) || typeof object.frameUrl !== "string" || object.frameUrl.length > 2048)
    throw new Error("invalid app launch");
  const url = new URL(object.frameUrl);
  const shell = new URL(shellOrigin);
  const demoFrame = demo !== undefined && url.origin === demo.frameOrigin &&
    url.pathname === `/apps/${encodeURIComponent(app.id)}/`;
  if (demoFrame) {
    if (url.username || url.password || url.search || url.hash)
      throw new Error("invalid demo app origin");
    return { kind: "web", frameUrl: url.href, lease: object.lease, renewAfterSeconds: 30 };
  }
  const installationHost = url.hostname.startsWith(`${app.installationId}.`) && url.hostname !== shell.hostname;
  // Raw-IP shells cannot use a wildcard app subdomain; the server allocates a
  // protocol-matching port on the same device address instead.
  const deviceHost = url.hostname === shell.hostname && url.port !== "" && url.port !== shell.port;
  if (url.protocol !== shell.protocol || (!installationHost && !deviceHost) ||
      url.username || url.password || url.search || url.hash ||
      !url.pathname.startsWith(`/launch/${object.lease}/`)) throw new Error("invalid isolated app origin");
  return { kind: "web", frameUrl: url.href, lease: object.lease, renewAfterSeconds: 30 };
}
export async function launchApp(request: ShellRequest, app: InstalledApp, shellOrigin: string, signal: AbortSignal, lease?: string, demo?: { frameOrigin: string } | undefined, subapp?: string): Promise<AppLaunch> {
  const send = (target?: string) => request(`/api/v1/shell/apps/${encodeURIComponent(app.id)}/launch`, {
    method: "POST", cache: "no-store", credentials: "same-origin", signal,
    headers: { Accept: "application/json", "Content-Type": "application/json" },
    body: JSON.stringify({ installationId: app.installationId, ...(lease ? { lease } : target ? { subapp: target } : {}) })
  });
  let response = await send(subapp);
  // An older server may still be running during a rolling update. Its
  // in-session launch remains available after the parent starts.
  if (!lease && subapp && response.status === 400) response = await send();
  if (response.status === 423) throw new SafeModeError();
  return parseLaunch(await payload(response, 4096), app, shellOrigin, demo);
}
export interface SurfaceFrame {
  surfaceId: string;
  appId: string;
  installationId: string;
  frameUrl: string;
  lease: string;
  renewAfterSeconds: number;
}
export function parseSurfaceFrame(value: unknown, app: InstalledApp, surfaceId: string, shellOrigin: string): SurfaceFrame {
  const object = record(value);
  if (object.frameVersion !== 1 || object.surfaceId !== surfaceId || object.appId !== app.id ||
      object.installationId !== app.installationId || typeof object.lease !== "string" || !LEASE.test(object.lease) ||
      typeof object.frameUrl !== "string" || object.frameUrl.length > 2048 || object.renewAfterSeconds !== 30)
    throw new Error("invalid surface frame");
  const url = new URL(object.frameUrl);
  const shell = new URL(shellOrigin);
  if (url.protocol !== shell.protocol || url.hostname === shell.hostname ||
      !url.hostname.startsWith(`${app.installationId}.`) || url.username || url.password || url.search || url.hash ||
      !url.pathname.startsWith(`/launch/${object.lease}/`)) throw new Error("invalid isolated surface origin");
  return {
    surfaceId, appId: app.id, installationId: app.installationId,
    frameUrl: url.href, lease: object.lease, renewAfterSeconds: 30
  };
}
export async function requestSurfaceFrame(
  request: ShellRequest, app: InstalledApp, surfaceId: string, shellOrigin: string,
  signal: AbortSignal, lease?: string
): Promise<SurfaceFrame> {
  const response = await request(`/api/v1/shell/surfaces/${encodeURIComponent(surfaceId)}/frame`, {
    method: "POST", cache: "no-store", credentials: "same-origin", signal,
    headers: { Accept: "application/json", "Content-Type": "application/json" },
    body: JSON.stringify({ installationId: app.installationId, ...(lease ? { lease } : {}) })
  });
  if (response.status === 423) throw new SafeModeError();
  return parseSurfaceFrame(await payload(response, 4096), app, surfaceId, shellOrigin);
}
/** One file of a signed directory package, base64 encoded, path relative to the package root. */
export interface PackageFile { path: string; content: string }
export interface ImportedApp { id: string; installationId: string; title: string; version: string }
export function parseImport(value: unknown): ImportedApp {
  const object = record(value);
  if (object.importVersion !== 1 || typeof object.id !== "string" || !APP_ID.test(object.id) ||
      typeof object.installationId !== "string" || !INSTALLATION.test(object.installationId) ||
      typeof object.title !== "string" || !object.title.trim() || object.title.length > 256 ||
      typeof object.version !== "string" || object.version.length > 128) throw new Error("invalid app import");
  return { id: object.id, installationId: object.installationId, title: object.title, version: object.version };
}
export class SystemComponentRequiredError extends Error {
  readonly capability: string;
  readonly component: string | null;
  readonly minVersion: string | null;
  constructor(capability: string, component: string | null, minVersion: string | null) {
    super("system component required");
    this.name = "SystemComponentRequiredError";
    this.capability = capability;
    this.component = component;
    this.minVersion = minVersion;
  }
}
export interface ImportPackageOptions {
  action?: "install" | "update";
  onUpdate?: (operation: AppOperation) => void;
}
export async function importPackage(
  request: ShellRequest,
  files: readonly PackageFile[],
  device: string,
  signal: AbortSignal,
  origin?: "store" | "system-store" | "custom",
  allowUnsigned = false,
  options: ImportPackageOptions = {},
): Promise<ImportedApp> {
  const action = options.action ?? "install";
  const response = await request("/api/v1/shell/apps/import", {
    method: "POST", cache: "no-store", credentials: "same-origin", signal,
    headers: { Accept: "application/json", "Content-Type": "application/json" },
    body: JSON.stringify({
      importVersion: 1,
      device,
      files,
      operation: action,
      ...(origin ? { installOrigin: origin } : {}),
      ...(allowUnsigned ? { allowUnsigned: true } : {})
    })
  });
  if (!response.ok) throw await responseError(response);
  if (response.status === 202) {
    const text = await response.text();
    if (text.length > 16384) throw new Error("app operation response too large");
    const initial = parseAppOperation(JSON.parse(text));
    options.onUpdate?.(initial);
    const finished = await waitForAppOperation(request, initial, signal, options.onUpdate);
    return parseImport(finished.result);
  }
  const text = await response.text();
  if (text.length > 4096) throw new Error("app response too large");
  return parseImport(JSON.parse(text));
}
type AppTranslate = (key: MessageKey, parameters?: Readonly<Record<string, string | number>>) => string;
const ACTION_ERROR_KEYS: Readonly<Record<string, MessageKey>> = {
  "image-pull-timeout": "apps.error.imagePullTimeout",
  "image-pull-failed": "apps.error.imagePullFailed",
  "image-import-failed": "apps.error.imageImportFailed",
  "image-resolution-failed": "apps.error.imageImportFailed",
  "image-inspect-failed": "apps.error.imageImportFailed",
  "docker-unavailable": "apps.error.dockerUnavailable",
  "app-endpoint-not-ready": "apps.error.endpointNotReady",
  "app-endpoint-unavailable": "apps.error.endpointUnavailable",
  "app-endpoint-ambiguous": "apps.error.endpointUnavailable",
  "runtime-command-timeout": "apps.error.runtimeTimeout",
  "runtime-operation-timeout": "apps.error.runtimeTimeout",
  "runtime-timeout": "apps.error.runtimeTimeout",
  "runtime-rejected": "apps.error.runtimeFailed",
  "invalid-request": "apps.error.invalidRequest",
  "rate-limited": "apps.error.rateLimited",
  "operation-not-found": "apps.error.operationNotFound",
  "runtime-command-failed": "apps.error.runtimeFailed",
  "container-create-failed": "apps.error.runtimeFailed",
  "container-start-failed": "apps.error.runtimeFailed",
  "network-create-failed": "apps.error.runtimeFailed",
  "runtime-operation-failed": "apps.error.runtimeFailed",
  "runtime-operation-rejected": "apps.error.runtimeFailed",
  "runtime-supervisor-unavailable": "apps.error.runtimeUnavailable",
  "runtime-communication-failed": "apps.error.runtimeUnavailable",
  "runtime-unavailable": "apps.error.runtimeUnavailable",
  "runtime-invalid-response": "apps.error.runtimeUnavailable",
  "runtime-conflict": "apps.error.operationInProgress",
  "operation-in-progress": "apps.error.operationInProgress",
  "app-storage-quota-exceeded": "apps.error.appStorageLimit",
  "storage-full": "apps.error.storageFull",
  "storage-write-failed": "apps.error.storageWriteFailed",
  "package-staging-failed": "apps.error.storageWriteFailed",
  "invalid-package-file": "apps.error.packageInvalid",
  "app-storage-unavailable": "apps.error.storageWriteFailed",
  "package-signature-invalid": "apps.error.signatureInvalid",
  "package-manifest-invalid": "apps.error.manifestInvalid",
  "package-publish-failed": "apps.error.publishFailed",
  "package-missing-entrypoint": "apps.error.packageInvalid",
  "package-missing-container-artifact": "apps.error.packageInvalid",
  "package-tooling-unavailable": "apps.error.packageInvalid",
  "publisher-not-allowed": "apps.error.notAllowed",
  "permission-denied": "apps.error.notAllowed",
  "app-not-found": "apps.error.notAllowed",
  "not-found": "apps.error.notAllowed",
  "app-not-installed": "apps.error.notAllowed",
  "app-already-installed": "apps.error.alreadyInstalled",
  "app-update-rolled-back": "apps.error.updateRolledBack",
  "app-update-unsupported": "apps.error.updateUnsupported",
  "app-runtime-unsupported": "apps.error.runtimeUnsupported",
  "platform-state-unavailable": "apps.error.platformState",
  "platform-state-save-failed": "apps.error.platformState",
  "platform-state-recovery-failed": "apps.error.platformState",
  "operation-journal-failed": "apps.error.platformState",
  "install-configuration-missing": "apps.error.platformState",
  "install-configuration-invalid": "apps.error.platformState",
  "service-unavailable": "apps.error.serviceUnavailable",
  "app-service-unavailable": "apps.error.serviceUnavailable",
  "authentication-required": "apps.error.serviceUnavailable",
  "request-failed": "apps.error.serviceUnavailable",
  "app-database-setup-failed": "apps.error.setupFailed",
  "app-login-setup-failed": "apps.error.setupFailed",
  "app-secret-delivery-failed": "apps.error.setupFailed",
  "invalid-app-runtime": "apps.error.runtimeUnsupported",
  "app-port-invalid": "apps.error.portInvalid",
  "app-port-reserved": "apps.error.portReserved",
  "app-port-in-use": "apps.error.portInUse",
  "app-port-container-only": "apps.error.portNotSupported",
  "app-port-unknown": "apps.error.portInvalid",
  "app-port-allocation-failed": "apps.error.portUnavailable",
  "app-port-save-failed": "apps.error.portSaveFailed",
};
const STAGE_KEYS: Readonly<Record<string, MessageKey>> = {
  queued: "apps.stage.queued",
  staging: "apps.stage.staging",
  verifying: "apps.stage.verifying",
  preparing: "apps.stage.preparing",
  starting: "apps.stage.starting",
  finalizing: "apps.stage.finalizing",
  removing: "apps.stage.removing",
  stopping: "apps.stage.stopping",
  completed: "apps.stage.completed",
  failed: "apps.stage.failed",
};
const ACTION_KEYS: Readonly<Record<string, MessageKey>> = {
  install: "apps.action.install",
  update: "apps.action.update",
  uninstall: "apps.action.uninstall",
  start: "apps.action.start",
  stop: "apps.action.stop",
};
export function appActionErrorKey(code: string): MessageKey {
  return ACTION_ERROR_KEYS[code] ?? "apps.error.generic";
}
export function formatAppActionError(t: AppTranslate, failure: unknown): string {
  if (failure instanceof SystemComponentRequiredError) {
    return t("apps.error.systemComponentRequired", { capability: failure.capability });
  }
  const error = failure instanceof AppActionError
    ? failure
    : new AppActionError("request-failed", failure instanceof Error ? failure.message : null, true);
  const base = t(appActionErrorKey(error.code));
  if (error.code === "system-component-required") {
    const capability = error.detail?.split(":")[0]?.trim();
    return capability ? t("apps.error.systemComponentRequired", { capability }) : base;
  }
  if (error.code === "app-storage-quota-exceeded") return base;
  return error.detail && !isTechnicalDetail(error.detail)
    ? `${base} ${t("apps.error.detail", { detail: error.detail })}`
    : base;
}
export function operationStageLabel(t: AppTranslate, stage: string): string {
  return t(STAGE_KEYS[stage] ?? "apps.stage.queued");
}
/** Short status shown around an app icon during an install or update. */
export function operationStatusLabel(t: AppTranslate, stage: string, action = "install"): string {
  switch (stage) {
    case "queued": return t("apps.status.waiting");
    case "starting": return t("apps.status.loading");
    case "removing":
    case "stopping": return t("apps.status.removing");
    case "completed": return t("apps.status.completed");
    case "failed": return t("apps.status.failed");
    default:
      return action === "update" ? t("apps.status.updating") : action === "uninstall" ? t("apps.status.removing") : t("apps.status.installing");
  }
}
/** Low-level transport/OS errors belong in the install log, not the main status. */
export function isTechnicalDetail(detail: string | null | undefined): boolean {
  if (!detail) return false;
  return /(os error\s*\d+|connection refused|connection reset|broken pipe|timed out|i\/o error|econn|eai_again|no route to host|unexpected eof)/i.test(detail);
}
export function appOperationActionLabel(t: AppTranslate, action: string): string {
  return t(ACTION_KEYS[action] ?? "apps.action.install");
}
export type AppRuntimeAction = "start" | "stop";
export interface AppRuntimeUsage {
  cpuPercent: number;
  memoryBytes: number;
}
export interface AppRuntime {
  id: string;
  installationId: string;
  state: "running" | "stopped";
  usage?: AppRuntimeUsage;
}
export interface AppRuntimeTarget {
  id: string;
  installationId: string;
}
export function parseAppRuntime(value: unknown, app: AppRuntimeTarget): AppRuntime {
  const object = record(value);
  if (object.runtimeVersion !== 1 || object.id !== app.id ||
      object.installationId !== app.installationId ||
      (object.state !== "running" && object.state !== "stopped"))
    throw new Error("invalid app runtime");
  const usage = object.usage && typeof object.usage === "object" ? record(object.usage) : null;
  const cpu = usage?.cpuPercent;
  const memory = usage?.memoryBytes;
  return {
    id: app.id, installationId: app.installationId, state: object.state,
    ...(typeof cpu === "number" && Number.isFinite(cpu) && cpu >= 0 &&
      typeof memory === "number" && Number.isSafeInteger(memory) && memory >= 0
      ? { usage: { cpuPercent: cpu, memoryBytes: memory } } : {}),
  };
}
export async function fetchAppRuntime(request: ShellRequest, app: AppRuntimeTarget, signal: AbortSignal, includeUsage = false): Promise<AppRuntime> {
  return parseAppRuntime(await payload(await request(
    `/api/v1/shell/apps/${encodeURIComponent(app.id)}/runtime?installationId=${encodeURIComponent(app.installationId)}${includeUsage ? "&usage=true" : ""}`,
    { cache: "no-store", credentials: "same-origin", headers: { Accept: "application/json" }, signal }
  ), 4096), app);
}
export async function controlAppRuntime(
  request: ShellRequest,
  app: AppRuntimeTarget,
  action: AppRuntimeAction,
  signal: AbortSignal,
  onUpdate?: (operation: AppOperation) => void,
): Promise<AppRuntime> {
  const response = await request(`/api/v1/shell/apps/${encodeURIComponent(app.id)}/runtime`, {
    method: "POST", cache: "no-store", credentials: "same-origin", signal,
    headers: { Accept: "application/json", "Content-Type": "application/json" },
    body: JSON.stringify({ installationId: app.installationId, action })
  });
  if (!response.ok) throw await responseError(response);
  if (response.status === 202) {
    const text = await response.text();
    if (text.length > 16384) throw new Error("app operation response too large");
    const initial = parseAppOperation(JSON.parse(text));
    onUpdate?.(initial);
    const finished = await waitForAppOperation(request, initial, signal, onUpdate);
    return parseAppRuntime(finished.result, app);
  }
  return parseAppRuntime(await payload(response, 4096), app);
}
export interface AppStatus {
  id: string;
  installationId: string;
  runtime: string;
  state: "running" | "stopped" | "unknown" | "ready";
  usage?: { cpuPercent: number; memoryBytes: number };
}

export async function fetchAppStatuses(
  request: ShellRequest,
  signal: AbortSignal,
  includeUsage = false,
): Promise<readonly AppStatus[]> {
  const response = await request(`/api/v1/shell/apps/status${includeUsage ? "?usage=true" : ""}`, {
    cache: "no-store", credentials: "same-origin", headers: { Accept: "application/json" }, signal
  });
  if (!response.ok) throw new AppActionError("status-unavailable", null, true);
  const text = await response.text();
  if (text.length > 256 * 1024) throw new Error("app status response too large");
  const value = record(JSON.parse(text));
  if (value.statusVersion !== 1 || !Array.isArray(value.apps) || value.apps.length > 256) throw new Error("invalid app status list");
  const result: AppStatus[] = [];
  for (const raw of value.apps) {
    const entry = record(raw);
    if (typeof entry.id !== "string" || !APP_ID.test(entry.id) ||
        typeof entry.installationId !== "string" || !INSTALLATION.test(entry.installationId) ||
        typeof entry.runtime !== "string" || ["web", "native", "container", "upstream"].indexOf(entry.runtime) < 0 ||
        !["running", "stopped", "unknown", "ready"].includes(entry.state as string)) throw new Error("invalid app status");
    const usage = entry.usage !== undefined && entry.usage !== null ? record(entry.usage) : null;
    result.push({
      id: entry.id,
      installationId: entry.installationId,
      runtime: entry.runtime,
      state: entry.state as AppStatus["state"],
      ...(usage && typeof usage.cpuPercent === "number" && Number.isFinite(usage.cpuPercent) && usage.cpuPercent >= 0 &&
        typeof usage.memoryBytes === "number" && Number.isSafeInteger(usage.memoryBytes) && usage.memoryBytes >= 0
        ? { usage: { cpuPercent: usage.cpuPercent, memoryBytes: usage.memoryBytes } } : {}),
    });
  }
  return result;
}

export interface AppMemory {
  memoryVersion: 1;
  id: string;
  installationId: string;
  limitBytes: number;
  configuredBytes: number | null;
  automaticBytes: number;
  minimumBytes: number;
  maximumBytes: number;
  totalMemoryBytes: number;
  reservedBytes: number;
  usedBytes: number | null;
  state: string | null;
}

export function parseAppMemory(value: unknown, app: AppRuntimeTarget): AppMemory {
  const object = record(value);
  const integer = (field: string, minimum = 0) => {
    const number = object[field];
    if (typeof number !== "number" || !Number.isSafeInteger(number) || number < minimum)
      throw new Error("invalid app memory limit");
    return number;
  };
  const configured = object.configuredBytes;
  if (object.memoryVersion !== 1 || object.id !== app.id || object.installationId !== app.installationId ||
      (configured !== null && (typeof configured !== "number" || !Number.isSafeInteger(configured) || configured < 0)) ||
      (object.usedBytes !== null && object.usedBytes !== undefined &&
        (typeof object.usedBytes !== "number" || !Number.isSafeInteger(object.usedBytes) || object.usedBytes < 0)) ||
      (object.state !== null && object.state !== undefined && typeof object.state !== "string"))
    throw new Error("invalid app memory limit");
  const limitBytes = integer("limitBytes", 1);
  const automaticBytes = integer("automaticBytes", 1);
  const minimumBytes = integer("minimumBytes", 1);
  const maximumBytes = integer("maximumBytes", 1);
  const totalMemoryBytes = integer("totalMemoryBytes", 1);
  const reservedBytes = integer("reservedBytes", 0);
  if (limitBytes < minimumBytes || limitBytes > maximumBytes || minimumBytes > maximumBytes ||
      maximumBytes > totalMemoryBytes || reservedBytes > totalMemoryBytes ||
      (configured !== null && (configured < minimumBytes || configured > maximumBytes)))
    throw new Error("invalid app memory limit");
  return {
    memoryVersion: 1,
    id: app.id,
    installationId: app.installationId,
    limitBytes,
    configuredBytes: configured as number | null,
    automaticBytes,
    minimumBytes,
    maximumBytes,
    totalMemoryBytes,
    reservedBytes,
    usedBytes: typeof object.usedBytes === "number" ? object.usedBytes : null,
    state: typeof object.state === "string" ? object.state : null,
  };
}

export async function fetchAppMemory(request: ShellRequest, app: AppRuntimeTarget, signal: AbortSignal): Promise<AppMemory> {
  const query = new URLSearchParams({ installationId: app.installationId });
  return parseAppMemory(await payload(await request(
    `/api/v1/shell/apps/${encodeURIComponent(app.id)}/memory?${query.toString()}`,
    { cache: "no-store", credentials: "same-origin", headers: { Accept: "application/json" }, signal }
  ), 4096), app);
}

export async function updateAppMemory(
  request: ShellRequest,
  app: AppRuntimeTarget,
  limitBytes: number | null,
  signal: AbortSignal,
): Promise<AppMemory> {
  if (limitBytes !== null && (!Number.isSafeInteger(limitBytes) || limitBytes <= 0))
    throw new AppActionError("invalid-request");
  return parseAppMemory(await payload(await request(
    `/api/v1/shell/apps/${encodeURIComponent(app.id)}/memory`,
    {
      method: "PUT", cache: "no-store", credentials: "same-origin", signal,
      headers: { Accept: "application/json", "Content-Type": "application/json" },
      body: JSON.stringify({ installationId: app.installationId, limitBytes }),
    }
  ), 4096), app);
}
export interface AppLogLine {
  timestamp: string;
  stream: "stdout" | "stderr";
  service: string;
  message: string;
}
export interface AppLogPage {
  lines: readonly AppLogLine[];
  truncated: boolean;
}
export interface AppLogRequest {
  tail?: number;
  since?: string;
  until?: string;
}
export function parseAppLogs(value: unknown, app: AppRuntimeTarget): AppLogPage {
  const object = record(value);
  if (object.logsVersion !== 1 || object.id !== app.id ||
      object.installationId !== app.installationId || typeof object.truncated !== "boolean" ||
      !Array.isArray(object.lines) || object.lines.length > 2000)
    throw new Error("invalid app logs");
  const lines: AppLogLine[] = [];
  for (const value of object.lines) {
    const entry = record(value);
    if (typeof entry.timestamp !== "string" || entry.timestamp.length > 64 ||
        (entry.stream !== "stdout" && entry.stream !== "stderr") ||
        typeof entry.service !== "string" || !entry.service || entry.service.length > 128 ||
        typeof entry.message !== "string" || entry.message.length > 5000)
      throw new Error("invalid app log line");
    lines.push({ timestamp: entry.timestamp, stream: entry.stream, service: entry.service, message: entry.message });
  }
  return { lines, truncated: object.truncated };
}
export async function fetchAppLogs(
  request: ShellRequest,
  app: AppRuntimeTarget,
  options: AppLogRequest,
  signal: AbortSignal
): Promise<AppLogPage> {
  const query = new URLSearchParams({ installationId: app.installationId });
  if (options.tail !== undefined) query.set("tail", String(options.tail));
  if (options.since) query.set("since", options.since);
  if (options.until) query.set("until", options.until);
  return parseAppLogs(await payload(await request(
    `/api/v1/shell/apps/${encodeURIComponent(app.id)}/logs?${query.toString()}`,
    { cache: "no-store", credentials: "same-origin", headers: { Accept: "application/json" }, signal }
  ), 4 * 1024 * 1024), app);
}
export async function uninstallApp(
  request: ShellRequest,
  app: AppRuntimeTarget,
  signal: AbortSignal,
  cascade = false,
  onUpdate?: (operation: AppOperation) => void,
): Promise<void> {
  const response = await request(`/api/v1/shell/apps/${encodeURIComponent(app.id)}`, {
    method: "DELETE", cache: "no-store", credentials: "same-origin", signal,
    headers: { Accept: "application/json", "Content-Type": "application/json" },
    body: JSON.stringify({ installationId: app.installationId, ...(cascade ? { cascade: true } : {}) })
  });
  if (!response.ok) throw await responseError(response);
  if (response.status === 202) {
    const text = await response.text();
    if (text.length > 16384) throw new Error("app operation response too large");
    const initial = parseAppOperation(JSON.parse(text));
    onUpdate?.(initial);
    await waitForAppOperation(request, initial, signal, onUpdate);
  }
}
export interface AppDependency {
  id: string;
  title: string;
  installationId: string;
}
export function parseAppDependencies(value: unknown): AppDependency[] {
  const object = record(value);
  if (!Array.isArray(object.dependents) || object.dependents.length > 256)
    throw new Error("invalid app dependencies");
  return object.dependents.map((value: unknown) => {
    const entry = record(value);
    if (typeof entry.id !== "string" || !APP_ID.test(entry.id) ||
        typeof entry.title !== "string" || !entry.title || entry.title.length > 256 ||
        typeof entry.installationId !== "string" || !INSTALLATION.test(entry.installationId))
      throw new Error("invalid app dependency");
    return { id: entry.id, title: entry.title, installationId: entry.installationId };
  });
}
export async function fetchAppDependents(
  request: ShellRequest,
  app: AppRuntimeTarget,
  signal: AbortSignal
): Promise<AppDependency[]> {
  return parseAppDependencies(await payload(await request(
    `/api/v1/shell/apps/${encodeURIComponent(app.id)}/dependents?installationId=${encodeURIComponent(app.installationId)}`,
    { cache: "no-store", credentials: "same-origin", headers: { Accept: "application/json" }, signal }
  ), 64 * 1024));
}
export interface CapabilityBrowserDelivery {
  appId: string;
  installationId: string;
}
export interface CapabilityInvocation {
  capability: string;
  outcome: BridgeCapabilityOutcome;
  result?: unknown;
  /** Set when a web provider must be reached through the shell (its iframe). */
  browser?: CapabilityBrowserDelivery;
}
export function parseCapabilityInvocation(value: unknown, capability: string): CapabilityInvocation {
  const object = record(value);
  if (object.capabilityVersion !== 1 || (object.outcome !== "invoked" && object.outcome !== "denied"))
    throw new Error("invalid capability invocation");
  const result = object.result;
  let browser: CapabilityBrowserDelivery | undefined;
  if (object.browser !== undefined && object.browser !== null) {
    const delivery = record(object.browser);
    if (typeof delivery.appId !== "string" || !APP_ID.test(delivery.appId) ||
        typeof delivery.installationId !== "string" || !INSTALLATION.test(delivery.installationId))
      throw new Error("invalid capability delivery");
    browser = { appId: delivery.appId, installationId: delivery.installationId };
  }
  return {
    capability,
    outcome: object.outcome,
    ...(result === undefined || result === null ? {} : { result }),
    ...(browser ? { browser } : {})
  };
}
export async function invokeCapability(request: ShellRequest, capability: string, resource: BridgeCapabilityResource | undefined, signal: AbortSignal): Promise<CapabilityInvocation> {
  return parseCapabilityInvocation(await payload(await request("/api/v1/shell/capabilities/invoke", {
    method: "POST", cache: "no-store", credentials: "same-origin", signal,
    headers: { Accept: "application/json", "Content-Type": "application/json" },
    body: JSON.stringify({ capability, ...(resource ? { resource } : {}) })
  }), 4096), capability);
}
/** Reads selected package files into base64 payloads, stripping the chosen folder prefix. */
export async function readPackageFiles(selected: readonly File[]): Promise<PackageFile[]> {
  const files: PackageFile[] = [];
  for (const file of selected) {
    const relative = (file.webkitRelativePath || file.name).split("/").slice(1).join("/") || file.name;
    if (!relative || relative.split("/").some((segment) => segment === ".." || segment === "")) continue;
    const bytes = new Uint8Array(await file.arrayBuffer());
    let binary = "";
    for (const byte of bytes) binary += String.fromCharCode(byte);
    files.push({ path: relative, content: btoa(binary) });
  }
  return files;
}
export function parseAppSettings(value: unknown): AppSettings {
  const object = record(value);
  if (object.settingsVersion !== 1 || typeof object.id !== "string" || !APP_ID.test(object.id) ||
      typeof object.installationId !== "string" || !INSTALLATION.test(object.installationId) ||
      !Array.isArray(object.manifest) || object.manifest.length > 64 || object.extended !== null)
    throw new Error("invalid app settings");
  const keys = new Set<string>();
  const manifest = object.manifest.map((value: unknown) => {
    const setting = record(value);
    const type = setting.type;
    const description = setting.description;
    if (typeof setting.key !== "string" || !SETTING_KEY.test(setting.key) || keys.has(setting.key) ||
        typeof setting.title !== "string" || !setting.title.trim() || setting.title.length > 120 ||
        !(description === null || description === undefined || (typeof description === "string" && description.length <= 500)) ||
        typeof type !== "string" || !(SETTING_TYPES as readonly string[]).includes(type) ||
        typeof setting.required !== "boolean" || !Array.isArray(setting.options) || setting.options.length > 64)
      throw new Error("invalid app setting");
    keys.add(setting.key);
    const options = setting.options.map((value: unknown) => {
      const option = record(value);
      if (typeof option.value !== "string" || !option.value || option.value.length > 128 ||
          typeof option.label !== "string" || !option.label.trim() || option.label.length > 120)
        throw new Error("invalid app setting option");
      return { value: option.value, label: option.label };
    });
    if (type === "select" && !options.length) throw new Error("select setting without options");
    if (type !== "select" && options.length) throw new Error("options on a non-select setting");
    const environment = setting.environment;
    if (!(environment === null || environment === undefined ||
          (typeof environment === "string" && /^[A-Za-z_][A-Za-z0-9_]{0,127}$/.test(environment))))
      throw new Error("invalid app setting environment");
    const rawDefault = setting.default;
    let defaultValue: string | number | boolean | undefined;
    if (rawDefault !== null && rawDefault !== undefined) {
      if (type === "boolean") {
        if (typeof rawDefault !== "boolean") throw new Error("invalid app setting default");
        defaultValue = rawDefault;
      } else if (type === "number") {
        if (typeof rawDefault !== "number" || !Number.isFinite(rawDefault)) throw new Error("invalid app setting default");
        defaultValue = rawDefault;
      } else if (type === "text" || type === "select") {
        if (typeof rawDefault !== "string") throw new Error("invalid app setting default");
        if (type === "select" && !options.some((option) => option.value === rawDefault))
          throw new Error("invalid app setting default");
        defaultValue = rawDefault;
      } else {
        throw new Error("secret setting cannot declare a default");
      }
    }
    return {
      key: setting.key,
      title: setting.title,
      ...(typeof description === "string" ? { description } : {}),
      ...(typeof environment === "string" ? { environment } : {}),
      ...(defaultValue !== undefined ? { default: defaultValue } : {}),
      type: type as AppSettingType,
      required: setting.required,
      options,
    };
  });
  const declared = new Map(manifest.map((setting) => [setting.key, setting]));
  const rawValues = object.values ?? {};
  if (typeof rawValues !== "object" || rawValues === null || Array.isArray(rawValues))
    throw new Error("invalid app setting values");
  const values: Record<string, string | number | boolean> = {};
  for (const [key, value] of Object.entries(rawValues)) {
    const setting = declared.get(key);
    if (!setting || setting.type === "secret") throw new Error("invalid app setting value");
    if (setting.type === "boolean") {
      if (typeof value !== "boolean") throw new Error("invalid app setting value");
    } else if (setting.type === "number") {
      if (typeof value !== "number" || !Number.isFinite(value)) throw new Error("invalid app setting value");
    } else if (typeof value !== "string") {
      throw new Error("invalid app setting value");
    }
    values[key] = value as string | number | boolean;
  }
  const rawSecrets = object.secrets ?? [];
  if (!Array.isArray(rawSecrets) || rawSecrets.length > 64)
    throw new Error("invalid app setting secrets");
  const secrets: string[] = [];
  for (const key of rawSecrets) {
    const setting = typeof key === "string" ? declared.get(key) : undefined;
    if (!setting || setting.type !== "secret" || secrets.includes(key as string))
      throw new Error("invalid app setting secret");
    secrets.push(key as string);
  }
  return { id: object.id, installationId: object.installationId, manifest, values, secrets, extended: null };
}
export async function updateAppSettings(
  request: ShellRequest,
  app: InstalledApp,
  values: Readonly<Record<string, string | number | boolean | null>>,
  signal: AbortSignal
): Promise<AppSettings> {
  return parseAppSettings(await payload(await request(
    `/api/v1/shell/apps/${encodeURIComponent(app.id)}/settings?installationId=${encodeURIComponent(app.installationId)}`,
    {
      method: "PUT", cache: "no-store", credentials: "same-origin", signal,
      headers: { Accept: "application/json", "Content-Type": "application/json" },
      body: JSON.stringify({ values }),
    }
  ), 256 * 1024));
}
const ENVIRONMENT_NAME = /^[A-Za-z_][A-Za-z0-9_]{0,127}$/;
export function parseAppEnvironment(value: unknown, app: AppRuntimeTarget): AppEnvironment {
  const object = record(value);
  if (object.environmentVersion !== 1 || object.id !== app.id ||
      object.installationId !== app.installationId || !Array.isArray(object.environment) ||
      object.environment.length > 64 ||
      (object.restarted !== undefined && typeof object.restarted !== "boolean"))
    throw new Error("invalid app environment");
  const entries: AppEnvironmentVariable[] = [];
  const names = new Set<string>();
  for (const entry of object.environment) {
    const item = record(entry);
    if (typeof item.name !== "string" || !ENVIRONMENT_NAME.test(item.name) || names.has(item.name) ||
        typeof item.value !== "string" || item.value.length > 4096 ||
        // eslint-disable-next-line no-control-regex -- environment values cannot contain NUL or newlines
        /[\u0000\r\n]/.test(item.value))
      throw new Error("invalid app environment entry");
    names.add(item.name);
    entries.push({ name: item.name, value: item.value });
  }
  return { entries, restarted: object.restarted === true };
}
export async function fetchAppEnvironment(
  request: ShellRequest,
  app: AppRuntimeTarget,
  signal: AbortSignal
): Promise<AppEnvironment> {
  return parseAppEnvironment(await payload(await request(
    `/api/v1/shell/apps/${encodeURIComponent(app.id)}/environment?installationId=${encodeURIComponent(app.installationId)}`,
    { cache: "no-store", credentials: "same-origin", headers: { Accept: "application/json" }, signal }
  ), 64 * 1024), app);
}
export async function updateAppEnvironment(
  request: ShellRequest,
  app: AppRuntimeTarget,
  entries: readonly AppEnvironmentVariable[],
  signal: AbortSignal
): Promise<AppEnvironment> {
  return parseAppEnvironment(await payload(await request(
    `/api/v1/shell/apps/${encodeURIComponent(app.id)}/environment?installationId=${encodeURIComponent(app.installationId)}`,
    {
      method: "PUT", cache: "no-store", credentials: "same-origin", signal,
      headers: { Accept: "application/json", "Content-Type": "application/json" },
      body: JSON.stringify({ environment: entries }),
    }
  ), 64 * 1024), app);
}
export function parseAppLifecycle(value: unknown, app: AppRuntimeTarget): AppLifecycleInfo {
  const object = record(value);
  if (object.lifecycleVersion !== 1 || object.id !== app.id ||
      object.installationId !== app.installationId ||
      (object.lifecycle !== "always-on" && object.lifecycle !== "on-demand"))
    throw new Error("invalid app lifecycle");
  return { lifecycle: object.lifecycle };
}
export async function fetchAppLifecycle(
  request: ShellRequest,
  app: AppRuntimeTarget,
  signal: AbortSignal
): Promise<AppLifecycleInfo> {
  return parseAppLifecycle(await payload(await request(
    `/api/v1/shell/apps/${encodeURIComponent(app.id)}/lifecycle?installationId=${encodeURIComponent(app.installationId)}`,
    { cache: "no-store", credentials: "same-origin", headers: { Accept: "application/json" }, signal }
  ), 16 * 1024), app);
}
export async function updateAppLifecycle(
  request: ShellRequest,
  app: AppRuntimeTarget,
  lifecycle: AppLifecycle,
  signal: AbortSignal
): Promise<AppLifecycleInfo> {
  return parseAppLifecycle(await payload(await request(
    `/api/v1/shell/apps/${encodeURIComponent(app.id)}/lifecycle?installationId=${encodeURIComponent(app.installationId)}`,
    {
      method: "PUT", cache: "no-store", credentials: "same-origin", signal,
      headers: { Accept: "application/json", "Content-Type": "application/json" },
      body: JSON.stringify({ lifecycle }),
    }
  ), 16 * 1024), app);
}
const PORT_KEY = /^[A-Za-z0-9._:-]{1,160}$/;
const SERVICE_ID = /^[A-Za-z0-9._-]{1,80}$/;
function portNumber(value: unknown): number | null {
  return typeof value === "number" && Number.isInteger(value) && value >= 1 && value <= 65535
    ? value
    : null;
}
export function parseAppServicePorts(value: unknown, app: AppRuntimeTarget): AppServicePorts {
  const object = record(value);
  if (object.portsVersion !== 1 || object.id !== app.id ||
      object.installationId !== app.installationId || !Array.isArray(object.ports) ||
      object.ports.length > 64 ||
      (object.restarted !== undefined && typeof object.restarted !== "boolean"))
    throw new Error("invalid app ports");
  const keys = new Set<string>();
  const ports: AppServicePort[] = [];
  for (const entry of object.ports) {
    const item = record(entry);
    const hostPort = portNumber(item.hostPort);
    const automaticPort = portNumber(item.automaticPort);
    const requestedPort = item.requestedPort === null ? null : portNumber(item.requestedPort);
    const containerPort = portNumber(item.containerPort);
    if (typeof item.key !== "string" || !PORT_KEY.test(item.key) || keys.has(item.key) ||
        typeof item.service !== "string" || !SERVICE_ID.test(item.service) ||
        containerPort === null || hostPort === null || automaticPort === null ||
        automaticPort <= 1023 ||
        (item.requestedPort !== null && requestedPort === null) ||
        typeof item.manual !== "boolean" || !Array.isArray(item.protocols) ||
        item.protocols.length === 0 || item.protocols.length > 2 ||
        item.protocols.some((protocol) => protocol !== "tcp" && protocol !== "udp") ||
        new Set(item.protocols).size !== item.protocols.length)
      throw new Error("invalid app port");
    keys.add(item.key);
    ports.push({
      key: item.key,
      service: item.service,
      containerPort,
      protocols: item.protocols as ("tcp" | "udp")[],
      hostPort,
      automaticPort,
      manual: item.manual,
      requestedPort,
    });
  }
  return { ports, ...(object.restarted === true ? { restarted: true } : {}) };
}
export async function fetchAppServicePorts(
  request: ShellRequest,
  app: AppRuntimeTarget,
  signal: AbortSignal,
): Promise<AppServicePorts> {
  return parseAppServicePorts(await payload(await request(
    `/api/v1/shell/apps/${encodeURIComponent(app.id)}/ports?installationId=${encodeURIComponent(app.installationId)}`,
    { cache: "no-store", credentials: "same-origin", headers: { Accept: "application/json" }, signal }
  ), 64 * 1024), app);
}
export async function updateAppServicePorts(
  request: ShellRequest,
  app: AppRuntimeTarget,
  ports: readonly AppServicePortChange[],
  signal: AbortSignal,
): Promise<AppServicePorts> {
  return parseAppServicePorts(await payload(await request(
    `/api/v1/shell/apps/${encodeURIComponent(app.id)}/ports?installationId=${encodeURIComponent(app.installationId)}`,
    {
      method: "PUT", cache: "no-store", credentials: "same-origin", signal,
      headers: { Accept: "application/json", "Content-Type": "application/json" },
      body: JSON.stringify({ ports }),
    }
  ), 64 * 1024), app);
}
export interface AppNetworkOrigin {
  origin: string;
  validity: "session" | "durable";
  expiresAt: number | null;
  allowPrivate: boolean;
}
export class NetworkConsentRequiredError extends Error {
  constructor(readonly origin: string) {
    super("network consent required");
    this.name = "NetworkConsentRequiredError";
  }
}
export class NetworkPrivateConsentRequiredError extends Error {
  constructor(readonly origin: string) {
    super("private network consent required");
    this.name = "NetworkPrivateConsentRequiredError";
  }
}
export class NetworkDeniedError extends Error {
  constructor(readonly reason: string) {
    super(reason);
    this.name = "NetworkDeniedError";
  }
}
export interface AppNetworkRequest {
  url: string;
  method?: "GET" | "POST" | "PUT" | "PATCH" | "DELETE" | "HEAD";
  headers?: Record<string, string>;
  body?: string;
  secret?: string;
  maxBytes?: number;
}
export interface AppNetworkResponse {
  status: number;
  headers: Record<string, string>;
  body: string;
  truncated: boolean;
}
function networkError(value: unknown): Error {
  const object = typeof value === "object" && value !== null ? value as Record<string, unknown> : {};
  if (object.reason === "approval-required" && typeof object.origin === "string")
    return new NetworkConsentRequiredError(object.origin);
  if (object.reason === "private-approval-required" && typeof object.origin === "string")
    return new NetworkPrivateConsentRequiredError(object.origin);
  return new NetworkDeniedError(typeof object.reason === "string" ? object.reason : "network-denied");
}
export async function requestAppNetwork(
  request: ShellRequest,
  app: InstalledApp,
  input: AppNetworkRequest,
  signal: AbortSignal
): Promise<AppNetworkResponse> {
  const response = await request(
    `/api/v1/shell/apps/${encodeURIComponent(app.id)}/network/request?installationId=${encodeURIComponent(app.installationId)}`,
    {
      method: "POST", cache: "no-store", credentials: "same-origin", signal,
      headers: { Accept: "application/json", "Content-Type": "application/json" },
      body: JSON.stringify(input),
    }
  );
  const value = await response.json().catch(() => null);
  if (!response.ok) throw networkError(value);
  const object = record(value);
  if (object.networkVersion !== 1 || typeof object.status !== "number" ||
      !Number.isInteger(object.status) || object.status < 100 || object.status > 599 ||
      typeof object.body !== "string" || object.body.length > 3 * 1024 * 1024 ||
      typeof object.truncated !== "boolean")
    throw new Error("invalid network response");
  const headers = record(object.headers ?? {});
  const parsedHeaders: Record<string, string> = {};
  for (const [key, entry] of Object.entries(headers)) {
    if (typeof entry !== "string") throw new Error("invalid network response header");
    parsedHeaders[key] = entry;
  }
  return { status: object.status, headers: parsedHeaders, body: object.body, truncated: object.truncated };
}
export async function fetchNetworkOrigins(
  request: ShellRequest,
  app: InstalledApp,
  signal: AbortSignal
): Promise<readonly AppNetworkOrigin[]> {
  const value = record(await payload(await request(
    `/api/v1/shell/apps/${encodeURIComponent(app.id)}/network/consent?installationId=${encodeURIComponent(app.installationId)}`,
    { cache: "no-store", credentials: "same-origin", headers: { Accept: "application/json" }, signal }
  ), 64 * 1024));
  if (!Array.isArray(value.origins) || value.origins.length > 64) throw new Error("invalid network origins");
  return value.origins.map((entry: unknown) => {
    const origin = record(entry);
    if (typeof origin.origin !== "string" || !origin.origin ||
        (origin.validity !== "session" && origin.validity !== "durable") ||
        !(origin.expiresAt === null || (typeof origin.expiresAt === "number" && Number.isInteger(origin.expiresAt))))
      throw new Error("invalid network origin");
    return { origin: origin.origin, validity: origin.validity, expiresAt: origin.expiresAt } as AppNetworkOrigin;
  });
}
export async function grantNetworkOrigin(
  request: ShellRequest,
  app: InstalledApp,
  origin: string,
  validity: "session" | "durable",
  allowPrivate: boolean,
  signal: AbortSignal
): Promise<AppNetworkOrigin> {
  const value = record(await payload(await request(
    `/api/v1/shell/apps/${encodeURIComponent(app.id)}/network/consent?installationId=${encodeURIComponent(app.installationId)}`,
    {
      method: "PUT", cache: "no-store", credentials: "same-origin", signal,
      headers: { Accept: "application/json", "Content-Type": "application/json" },
      body: JSON.stringify({ origin, validity, allowPrivate }),
    }
  ), 64 * 1024));
  if (typeof value.origin !== "string" || (value.validity !== "session" && value.validity !== "durable") ||
      !(value.expiresAt === null || typeof value.expiresAt === "number") ||
      typeof value.allowPrivate !== "boolean")
    throw new Error("invalid network origin");
  return { origin: value.origin, validity: value.validity, expiresAt: value.expiresAt, allowPrivate: value.allowPrivate };
}
export async function revokeNetworkOrigin(
  request: ShellRequest,
  app: InstalledApp,
  origin: string,
  signal: AbortSignal
): Promise<void> {
  const response = await request(
    `/api/v1/shell/apps/${encodeURIComponent(app.id)}/network/consent?installationId=${encodeURIComponent(app.installationId)}&origin=${encodeURIComponent(origin)}`,
    { method: "DELETE", cache: "no-store", credentials: "same-origin", signal,
      headers: { Accept: "application/json" } }
  );
  if (!response.ok) throw new Error("network consent could not be revoked");
}
export async function fetchAppSettings(request: ShellRequest, app: InstalledApp, signal: AbortSignal): Promise<AppSettings> {
  return parseAppSettings(await payload(await request(
    `/api/v1/shell/apps/${encodeURIComponent(app.id)}/settings?installationId=${encodeURIComponent(app.installationId)}`,
    { cache: "no-store", credentials: "same-origin", headers: { Accept: "application/json" }, signal }
  ), 256 * 1024));
}
export interface StreamFolders {
  downloads: string;
}
export function parseStreamFolders(value: unknown): StreamFolders {
  const object = record(value);
  if (object.foldersVersion !== 1 || typeof object.downloads !== "string" ||
      !object.downloads || object.downloads.length > 512)
    throw new Error("invalid stream folders");
  return { downloads: object.downloads };
}
export async function fetchStreamFolders(
  request: ShellRequest,
  app: InstalledApp,
  signal: AbortSignal,
): Promise<StreamFolders> {
  return parseStreamFolders(await payload(await request(
    `/api/v1/shell/apps/${encodeURIComponent(app.id)}/folders?installationId=${encodeURIComponent(app.installationId)}`,
    { cache: "no-store", credentials: "same-origin", headers: { Accept: "application/json" }, signal }
  ), 64 * 1024));
}
export async function saveStreamFolders(
  request: ShellRequest,
  app: InstalledApp,
  downloads: string,
  signal: AbortSignal,
): Promise<string> {
  const value = record(await payload(await request(
    `/api/v1/shell/apps/${encodeURIComponent(app.id)}/folders?installationId=${encodeURIComponent(app.installationId)}`,
    {
      method: "PUT",
      credentials: "same-origin",
      headers: { Accept: "application/json", "Content-Type": "application/json" },
      body: JSON.stringify({ downloads }),
      signal
    }
  ), 16 * 1024));
  if (typeof value.downloads !== "string" || !value.downloads) throw new Error("invalid stream folders");
  return value.downloads;
}

export function parseAppData(value: unknown): AppData {
  const object = record(value);
  if (object.dataVersion !== 1 || typeof object.path !== "string" || object.path.length > 2048 ||
      object.path.includes("\0") ||
      object.path.split("/").some((segment) => segment === "." || segment === ".." || segment.includes("\\")))
    throw new Error("invalid app data");
  if (object.kind === "directory") {
    if (!Array.isArray(object.entries) || object.entries.length > 1024) throw new Error("invalid app data");
    const entries = object.entries.map((value: unknown) => {
      const entry = record(value);
      if (typeof entry.name !== "string" || !entry.name || entry.name.length > 255 ||
          entry.name === "." || entry.name === ".." || entry.name.includes("/") || entry.name.includes("\0") ||
          typeof entry.directory !== "boolean" ||
          typeof entry.size !== "number" || !Number.isInteger(entry.size) || entry.size < 0 || entry.size > 64 * 1024 * 1024)
        throw new Error("invalid app data entry");
      return { name: entry.name, directory: entry.directory, size: entry.size };
    });
    return { kind: "directory", path: object.path, entries };
  }
  if (object.kind === "file") {
    if (typeof object.contentType !== "string" || object.contentType.length > 128 ||
        typeof object.size !== "number" || !Number.isInteger(object.size) || object.size < 0 || object.size > 2 * 1024 * 1024 ||
        !(object.text === null || typeof object.text === "string"))
      throw new Error("invalid app data file");
    return { kind: "file", path: object.path, size: object.size, contentType: object.contentType, text: object.text };
  }
  throw new Error("invalid app data kind");
}
export interface AppImageEntry { name: string; value: string }
export interface AppImageEnvironment {
  runtime: "web" | "native" | "container";
  image: string | null;
  entries: AppImageEntry[];
}
export function parseAppImageEnvironment(value: unknown, app: AppRuntimeTarget): AppImageEnvironment {
  const object = record(value);
  if (typeof object.id !== "string" || typeof object.installationId !== "string" ||
      object.id !== app.id || object.installationId !== app.installationId ||
      (object.runtime !== "web" && object.runtime !== "native" && object.runtime !== "container") ||
      (object.image !== null && typeof object.image !== "string") ||
      (object.image !== null && object.image.length > 512) || !Array.isArray(object.entries))
    throw new Error("invalid app image environment");
  const entries: AppImageEntry[] = [];
  for (const entry of object.entries) {
    const item = record(entry);
    if (entries.length >= 64 || typeof item.name !== "string" || typeof item.value !== "string" ||
        !/^[A-Za-z0-9_.-]{1,128}$/.test(item.name) || item.value.length > 512)
      throw new Error("invalid app image environment entry");
    entries.push({ name: item.name, value: item.value });
  }
  return { runtime: object.runtime, image: object.image, entries };
}
export async function fetchAppImageEnvironment(request: ShellRequest, app: AppRuntimeTarget, device: string, signal: AbortSignal): Promise<AppImageEnvironment> {
  const query = new URLSearchParams({ installationId: app.installationId, device });
  return parseAppImageEnvironment(await payload(await request(
    `/api/v1/shell/apps/${encodeURIComponent(app.id)}/image?${query.toString()}`,
    { cache: "no-store", credentials: "same-origin", headers: { Accept: "application/json" }, signal }
  ), 16 * 1024), app);
}
/** One manifest permission request, for the consent view. */
export interface AppPermissionRequestInfo {
  permission: string;
  scope: string;
  required: boolean;
  reason?: string;
}
/** One active grant issued by the calling user. */
export interface AppGrantInfo {
  id: string;
  permission: string;
  scope: string;
  resources: string[];
  validity: "session" | "durable";
  expiresAt: number | null;
}
export interface AppGrantState {
  requests: AppPermissionRequestInfo[];
  grants: AppGrantInfo[];
}
export function parseAppGrantState(value: unknown, app: AppRuntimeTarget): AppGrantState {
  const object = record(value);
  if (object.id !== app.id || object.installationId !== app.installationId ||
      !Array.isArray(object.requests) || !Array.isArray(object.grants))
    throw new Error("invalid app grant state");
  const requests: AppPermissionRequestInfo[] = [];
  for (const entry of object.requests) {
    const item = record(entry);
    if (requests.length >= 64 || typeof item.permission !== "string" || item.permission.length > 255 ||
        typeof item.scope !== "string" || item.scope.length > 32 || typeof item.required !== "boolean" ||
        (item.reason !== undefined && typeof item.reason !== "string") || (item.reason as string).length > 512)
      throw new Error("invalid app permission request");
    requests.push({
      permission: item.permission, scope: item.scope, required: item.required,
      ...(item.reason === undefined ? {} : { reason: item.reason })
    });
  }
  const grants: AppGrantInfo[] = [];
  for (const entry of object.grants) {
    const item = record(entry);
    if (grants.length >= 64 || typeof item.id !== "string" || !/^[0-9a-f-]{36}$/.test(item.id) ||
        typeof item.permission !== "string" || item.permission.length > 255 ||
        typeof item.scope !== "string" || item.scope.length > 32 ||
        (item.validity !== "session" && item.validity !== "durable") ||
        (item.expiresAt !== null && typeof item.expiresAt !== "number") ||
        !Array.isArray(item.resources) || item.resources.length > 64 ||
        item.resources.some((resource: unknown) => typeof resource !== "string" || resource.length > 320))
      throw new Error("invalid app grant");
    grants.push({
      id: item.id, permission: item.permission, scope: item.scope, resources: item.resources,
      validity: item.validity, expiresAt: item.expiresAt
    });
  }
  return { requests, grants };
}
export async function fetchAppGrantState(request: ShellRequest, app: AppRuntimeTarget, signal: AbortSignal): Promise<AppGrantState> {
  return parseAppGrantState(await payload(await request(
    `/api/v1/shell/apps/${encodeURIComponent(app.id)}/grants?installationId=${encodeURIComponent(app.installationId)}`,
    { cache: "no-store", credentials: "same-origin", headers: { Accept: "application/json" }, signal }
  ), 4096), app);
}
export interface GrantIssueInput {
  permission: string;
  /** Personal-file resources for filesystem permissions; empty for app-wide OS permissions. */
  resources: string[];
  validity: "session" | "durable";
  /** Seconds from now; only valid with `durable`. */
  expiresInSeconds?: number;
  /** Required for a durable `rumahl.files.write` consent. */
  password?: string;
}
export async function issueAppGrant(request: ShellRequest, app: AppRuntimeTarget, issue: GrantIssueInput, signal: AbortSignal): Promise<AppGrantInfo> {
  const body: Record<string, unknown> = {
    permission: issue.permission,
    resources: issue.resources,
    validity: issue.validity,
    ...(issue.expiresInSeconds === undefined ? {} : { expiresIn: issue.expiresInSeconds }),
    ...(issue.password === undefined ? {} : { password: issue.password })
  };
  return parseAppGrant(await payload(await request(
    `/api/v1/shell/apps/${encodeURIComponent(app.id)}/grants?installationId=${encodeURIComponent(app.installationId)}`,
    { method: "PUT", cache: "no-store", credentials: "same-origin", signal,
      headers: { Accept: "application/json", "Content-Type": "application/json" },
      body: JSON.stringify(body) }
  ), 4096), app);
}
function parseAppGrant(value: unknown, app: AppRuntimeTarget): AppGrantInfo {
  const object = record(value);
  if (object.id !== app.id || object.installationId !== app.installationId ||
      typeof object.grantId !== "string" || !/^[0-9a-f-]{36}$/.test(object.grantId) ||
      typeof object.permission !== "string" || (object.validity !== "session" && object.validity !== "durable") ||
      !Array.isArray(object.resources) || object.resources.length > 64 ||
      object.resources.some((resource: unknown) => typeof resource !== "string" || resource.length > 320))
    throw new Error("invalid app grant");
  return {
    id: object.grantId, permission: object.permission, scope: "explicit",
    resources: object.resources, validity: object.validity, expiresAt: null
  };
}
export async function revokeAppGrant(request: ShellRequest, app: AppRuntimeTarget, grantId: string, signal: AbortSignal): Promise<void> {
  if (!/^[0-9a-f-]{36}$/.test(grantId)) throw new Error("invalid grant id");
  const response = await request(
    `/api/v1/shell/apps/${encodeURIComponent(app.id)}/grants/${encodeURIComponent(grantId)}?installationId=${encodeURIComponent(app.installationId)}`,
    { method: "DELETE", cache: "no-store", credentials: "same-origin", signal,
      headers: { Accept: "application/json" } }
  );
  if (!response.ok && response.status !== 204) throw new Error(response.status === 403 ? "denied" : "unavailable");
}
export interface AppStorage {
  usedBytes: number;
  quotaBytes: number;
  dynamic: boolean;
}
export function parseAppStorage(value: unknown, app: AppRuntimeTarget): AppStorage {
  const object = record(value);
  if (object.id !== app.id || object.installationId !== app.installationId ||
      typeof object.usedBytes !== "number" || !Number.isSafeInteger(object.usedBytes) || object.usedBytes < 0 ||
      typeof object.quotaBytes !== "number" || !Number.isSafeInteger(object.quotaBytes) || object.quotaBytes <= 0 ||
      typeof object.dynamic !== "boolean" ||
      object.usedBytes > object.quotaBytes * 1024)
    throw new Error("invalid app storage");
  return { usedBytes: object.usedBytes, quotaBytes: object.quotaBytes, dynamic: object.dynamic };
}
export async function fetchAppStorage(request: ShellRequest, app: AppRuntimeTarget, device: string, signal: AbortSignal): Promise<AppStorage> {
  const query = new URLSearchParams({ installationId: app.installationId, device });
  return parseAppStorage(await payload(await request(
    `/api/v1/shell/apps/${encodeURIComponent(app.id)}/storage?${query.toString()}`,
    { cache: "no-store", credentials: "same-origin", headers: { Accept: "application/json" }, signal }
  ), 4096), app);
}
/** Reads one personal file through the app's grants. */
export async function readAppFileContent(request: ShellRequest, app: AppRuntimeTarget, key: string, signal: AbortSignal): Promise<{ name: string; bytes: Uint8Array }> {
  const response = await request(
    `/api/v1/shell/apps/${encodeURIComponent(app.id)}/files/content?installationId=${encodeURIComponent(app.installationId)}&key=${encodeURIComponent(key)}`,
    { cache: "no-store", credentials: "same-origin", signal, headers: { Accept: "application/octet-stream" } }
  );
  if (!response.ok) throw new Error(response.status === 403 ? "denied" : "unavailable");
  const buffer = new Uint8Array(await response.arrayBuffer());
  if (buffer.length > 16 * 1024 * 1024) throw new Error("unavailable");
  const name = dispositionFilename(response.headers.get("content-disposition")) ?? "file";
  return { name, bytes: buffer };
}
/** Writes one personal file through the app's grants. */
export async function writeAppFileContent(
  request: ShellRequest, app: AppRuntimeTarget, key: string, bytes: Uint8Array, signal: AbortSignal
): Promise<{ name: string; size: number }> {
  const response = await request(
    `/api/v1/shell/apps/${encodeURIComponent(app.id)}/files/content?installationId=${encodeURIComponent(app.installationId)}&key=${encodeURIComponent(key)}`,
    { method: "PUT", cache: "no-store", credentials: "same-origin", signal,
      headers: { Accept: "application/json", "Content-Type": "application/octet-stream" },
      body: new Blob([bytes as BlobPart]) }
  );
  if (!response.ok) throw new Error(response.status === 403 ? "denied" : "unavailable");
  const object = record(await payload(response, 4096));
  if (object.outcome !== "allowed" || typeof object.name !== "string" || typeof object.size !== "number")
    throw new Error("invalid app file write");
  return { name: object.name, size: object.size };
}
function dispositionFilename(disposition: string | null): string | null {
  if (!disposition) return null;
  const match = /filename="((?:[^"\\]|\\.)*)"/.exec(disposition);
  return match?.[1] ?? null;
}
export async function fetchAppData(request: ShellRequest, app: InstalledApp, path: string, device: string, signal: AbortSignal): Promise<AppData> {
  const query = new URLSearchParams({ installationId: app.installationId, device, path });
  return parseAppData(await payload(await request(
    `/api/v1/shell/apps/${encodeURIComponent(app.id)}/data?${query.toString()}`,
    { cache: "no-store", credentials: "same-origin", headers: { Accept: "application/json" }, signal }
  ), 512 * 1024));
}
