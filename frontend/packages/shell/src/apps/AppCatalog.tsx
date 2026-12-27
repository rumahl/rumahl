import { createContext, useContext, useEffect, useRef, useState, type PropsWithChildren } from "react";
import { fetchStoreIndex, OFFICIAL_STORE_INDEX_URL, storeImageUrl, useStoreSources, type StoreSource } from "../store/sources";
import type { ShellLiveSource } from "../live-updates";
import type { ShellRequest } from "../snapshot-client";
import { fetchAppOperations, fetchAppStatuses, fetchCatalog, type AppOperation, type AppStatus, type InstalledApp } from "./client";

/** Display-only app from the server snapshot (no launch credentials). */
export interface CatalogPreviewApp {
  id: string;
  title: string;
  launchable: boolean;
  background?: boolean;
  installationId?: string;
  runtime?: "web" | "native" | "container" | "upstream";
  system?: "app" | "service";
}

export interface ActiveAppOperation {
  operationId: string;
  appId: string | null;
  title: string | null;
  action: "install" | "update" | "uninstall" | "start" | "stop";
  state: "running" | "succeeded" | "failed";
  stage: string;
  progress: number;
  detail: string | null;
  errorCode?: string;
  errorDetail?: string | null;
}

interface CatalogState {
  apps: readonly InstalledApp[];
  preview: readonly CatalogPreviewApp[];
  status: "loading" | "ready" | "unavailable";
  operations: readonly ActiveAppOperation[];
  history: readonly AppOperation[];
  historyStatus: "loading" | "ready" | "stale" | "unavailable";
  statuses: Readonly<Record<string, AppStatus>>;
  /** Most recent finished install/update, used for the completion animation. */
  completed: { appId: string; nonce: number } | null;
}

export const CATALOG_REFRESH_EVENT = "rumahl:catalog-refresh";
const APP_ICONS_KEY = "rumahl.app-icons.v1";
const APP_ICONS_EVENT = "rumahl:app-icons-changed";
const APP_ICONS_ENDPOINT = "/api/v1/shell/app-icons";
const MAX_CACHED_ICONS = 512;
type AppIconMap = Readonly<Record<string, string>>;
const EMPTY_ICONS: AppIconMap = {};

function validIconUrl(url: string): boolean {
  if (!url || url.length > 2048) return false;
  // eslint-disable-next-line no-control-regex -- reject control characters in stored icon URLs
  if (/[\x00-\x1f\x7f]/.test(url)) return false;
  const lower = url.toLowerCase();
  return lower.startsWith("https://") || lower.startsWith("http://") ||
    lower.startsWith("/") || lower.startsWith("data:image/");
}

function sanitizeIcons(value: unknown): Record<string, string> {
  if (!value || typeof value !== "object" || Array.isArray(value)) return {};
  const result: Record<string, string> = {};
  for (const [id, url] of Object.entries(value as Record<string, unknown>)) {
    if (Object.keys(result).length >= MAX_CACHED_ICONS) break;
    // eslint-disable-next-line no-control-regex -- reject control characters in stored app ids
    if (typeof id === "string" && id.length > 0 && id.length <= 256 && !/[\x00-\x1f\x7f]/.test(id) &&
        typeof url === "string" && validIconUrl(url)) {
      result[id] = url;
    }
  }
  return result;
}

function readAppIcons(): AppIconMap {
  if (typeof localStorage === "undefined") return EMPTY_ICONS;
  try {
    const parsed: unknown = JSON.parse(localStorage.getItem(APP_ICONS_KEY) ?? "{}");
    return sanitizeIcons(parsed);
  } catch {
    return EMPTY_ICONS;
  }
}

function writeAppIcons(raw: Record<string, string>): AppIconMap {
  const boundedEntries = Object.entries(sanitizeIcons(raw));
  const bounded = Object.fromEntries(boundedEntries.slice(Math.max(0, boundedEntries.length - MAX_CACHED_ICONS)));
  if (typeof localStorage !== "undefined") {
    try { localStorage.setItem(APP_ICONS_KEY, JSON.stringify(bounded)); } catch { /* Storage can be unavailable in private mode. */ }
  }
  if (typeof window !== "undefined") window.dispatchEvent(new Event(APP_ICONS_EVENT));
  return bounded;
}

function mergeAppIcons(current: Record<string, string>, incoming: Record<string, string>): Record<string, string> {
  const next: Record<string, string> = { ...current };
  for (const [id, url] of Object.entries(incoming)) {
    if (validIconUrl(url)) next[id] = url;
  }
  return next;
}

let pendingServerIcons: Record<string, string> | null = null;
let pendingServerTimer: number | null = null;
function flushPendingServerIcons(): void {
  pendingServerTimer = null;
  const icons = pendingServerIcons;
  pendingServerIcons = null;
  if (!icons || Object.keys(icons).length === 0 || typeof fetch === "undefined") return;
  void fetch(APP_ICONS_ENDPOINT, {
    method: "PUT",
    credentials: "same-origin",
    cache: "no-store",
    headers: { "Content-Type": "application/json", Accept: "application/json" },
    body: JSON.stringify({ icons }),
  }).catch(() => { /* The local cache remains the offline fallback. */ });
}

/** Persist icon artwork on the device so a reboot or new browser origin keeps it. */
function rememberServerIcons(icons: Record<string, string>): void {
  if (typeof window === "undefined" || Object.keys(icons).length === 0) return;
  pendingServerIcons = mergeAppIcons(pendingServerIcons ?? {}, icons);
  if (pendingServerTimer !== null) return;
  pendingServerTimer = window.setTimeout(flushPendingServerIcons, 120);
}

/** Remember a Store entry's artwork so installed apps keep their real icon. */
export function rememberStoreAppIcon(id: string, iconUrl: string | null | undefined): void {
  if (!id || !iconUrl || id.length > 256 || !validIconUrl(iconUrl)) return;
  const current = readAppIcons();
  if (current[id] !== iconUrl) {
    writeAppIcons({ ...current, [id]: iconUrl });
  }
  // Always mirror to the persistent device cache, even when localStorage is
  // unavailable (private mode or a fresh browser origin).
  rememberServerIcons({ [id]: iconUrl });
}

/** Merge the device-persisted icon cache with this browser's offline cache. */
export async function syncStoreAppIcons(request: ShellRequest, signal?: AbortSignal): Promise<void> {
  try {
    const response = await request(APP_ICONS_ENDPOINT, {
      cache: "no-store",
      credentials: "same-origin",
      headers: { Accept: "application/json" },
      ...(signal ? { signal } : {}),
    });
    if (!response.ok) return;
    const text = await response.text();
    if (text.length > 512 * 1024) return;
    const value: unknown = JSON.parse(text);
    const record = value && typeof value === "object" && !Array.isArray(value) ? value as Record<string, unknown> : null;
    if (!record || record.appIconsVersion !== 1) return;
    const serverIcons = sanitizeIcons(record.icons);
    const localIcons = readAppIcons();
    const merged = mergeAppIcons(localIcons, serverIcons);
    const seed: Record<string, string> = {};
    for (const [id, url] of Object.entries(localIcons)) {
      if (!(id in serverIcons)) seed[id] = url;
    }
    if (Object.keys(merged).length !== Object.keys(localIcons).length ||
        Object.entries(merged).some(([id, url]) => localIcons[id] !== url)) {
      writeAppIcons(merged);
    }
    if (Object.keys(seed).length > 0) rememberServerIcons(seed);
  } catch {
    /* Offline or unavailable device cache: keep the local fallback. */
  }
}

export function useStoreAppIcons(): AppIconMap {
  const [icons, setIcons] = useState<AppIconMap>(EMPTY_ICONS);
  useEffect(() => {
    const refresh = () => setIcons((current) => {
      const next = readAppIcons();
      const keys = Object.keys(next);
      return keys.length === Object.keys(current).length && keys.every((key) => current[key] === next[key])
        ? current
        : next;
    });
    refresh();
    window.addEventListener(APP_ICONS_EVENT, refresh);
    window.addEventListener("storage", refresh);
    return () => {
      window.removeEventListener(APP_ICONS_EVENT, refresh);
      window.removeEventListener("storage", refresh);
    };
  }, []);
  return icons;
}

export function storeAppIconSrc(icons: AppIconMap, appId: string): string | undefined {
  const url = icons[appId];
  return url ? storeImageUrl(url) : undefined;
}

const OFFICIAL_STORE_SOURCE: StoreSource = {
  id: OFFICIAL_STORE_INDEX_URL,
  name: "rumahl Store",
  url: OFFICIAL_STORE_INDEX_URL,
  enabled: true,
  official: true,
};

/**
 * Existing installations may have been installed before the server-side icon
 * cache existed. Fill missing installed-app artwork from the official store
 * index once per app when the shell starts, even if the Store is never opened.
 */
async function hydrateInstalledIcons(
  request: ShellRequest,
  sources: readonly StoreSource[],
  appIds: readonly string[],
  attempted: Set<string>,
  signal: AbortSignal,
): Promise<void> {
  const local = readAppIcons();
  const wanted = appIds.filter((id) => id && !attempted.has(id) && !local[id]);
  if (wanted.length === 0) return;
  for (const id of wanted) attempted.add(id);
  const remaining = new Set(wanted);
  const candidates: StoreSource[] = [OFFICIAL_STORE_SOURCE];
  for (const source of sources) {
    if (source.enabled && !candidates.some((candidate) => candidate.url === source.url)) candidates.push(source);
  }
  let sourceAnswered = false;
  for (const source of candidates) {
    if (remaining.size === 0 || signal.aborted) break;
    try {
      const index = await fetchStoreIndex(request, source, signal);
      sourceAnswered = true;
      const found: Record<string, string> = {};
      const listed = new Set<string>();
      for (const entry of index.apps) {
        listed.add(entry.id);
        if (remaining.has(entry.id) && entry.iconUrl && validIconUrl(entry.iconUrl)) {
          found[entry.id] = entry.iconUrl;
        }
      }
      if (Object.keys(found).length > 0) {
        writeAppIcons({ ...readAppIcons(), ...found });
        rememberServerIcons(found);
        for (const id of Object.keys(found)) remaining.delete(id);
      }
      // Apps present in the answered index without usable artwork should not
      // be fetched again until the next reconnect.
      for (const id of [...remaining]) if (listed.has(id)) remaining.delete(id);
    } catch {
      /* Offline or untrusted store source: try the next configured source. */
    }
  }
  if (signal.aborted) return;
  // Only remember a failed lookup after a source actually answered; a
  // transient boot-time network failure must retry on the next refresh.
  if (sourceAnswered) {
    for (const id of wanted) attempted.add(id);
  } else {
    for (const id of wanted) attempted.delete(id);
  }
}

const Context = createContext<CatalogState>({ apps: [], preview: [], status: "loading", operations: [], history: [], historyStatus: "loading", statuses: {}, completed: null });

export function AppCatalog({ children, live, revision, initial }: PropsWithChildren<{
  live: ShellLiveSource | undefined;
  revision: string;
  initial?: readonly CatalogPreviewApp[] | undefined;
}>) {
  const { sources } = useStoreSources();
  const preview = useRef(initial ?? []);
  const refreshRef = useRef<() => void>(() => {});
  const iconHydrationAttempted = useRef(new Set<string>());
  const seenTerminal = useRef<Set<string> | null>(null);
  const celebrated = useRef(new Set<string>());
  const [state, setState] = useState<CatalogState>({ apps: [], preview: preview.current, status: "loading", operations: [], history: [], historyStatus: "loading", statuses: {}, completed: null });
  useEffect(() => {
    if (!state.completed) return;
    const nonce = state.completed.nonce;
    const timer = window.setTimeout(() => {
      setState((previous) => previous.completed?.nonce === nonce ? { ...previous, completed: null } : previous);
    }, 1500);
    return () => window.clearTimeout(timer);
  }, [state.completed]);
  useEffect(() => {
    if (!live) { setState({ apps: [], preview: preview.current, status: "unavailable", operations: [], history: [], historyStatus: "unavailable", statuses: {}, completed: null }); return; }
    const controller = new AbortController();
    let catalogEpoch = 0;
    let operationsReading = false;
    let operationsRefreshQueued = false;
    let lastOperationRead = 0;
    let hasActiveOperations = false;
    async function refresh() {
      const epoch = ++catalogEpoch;
      try {
        const apps = await fetchCatalog(live!.request, controller.signal);
        if (controller.signal.aborted || epoch !== catalogEpoch) return;
        setState((previous) => previous.status === "ready" &&
          previous.apps.length === apps.length &&
          previous.apps.every((app, index) => app.id === apps[index]?.id && app.version === apps[index]?.version)
          ? previous
          : { ...previous, apps, preview: preview.current, status: "ready" });
      } catch (error) {
        if (controller.signal.aborted || epoch !== catalogEpoch) return;
        if (error instanceof Error && error.name === "AbortError") return;
        setState((previous) => ({ ...previous, status: previous.status === "ready" ? "ready" : "unavailable" }));
      }
    }
    async function refreshOperations() {
      if (controller.signal.aborted) return;
      if (operationsReading) {
        operationsRefreshQueued = true;
        return;
      }
      operationsReading = true;
      lastOperationRead = Date.now();
      try {
        const operations = await fetchAppOperations(live!.request, AbortSignal.any([controller.signal, AbortSignal.timeout(8000)]));
        if (controller.signal.aborted) return;
        hasActiveOperations = operations.some((operation) => operation.state === "running");
        const refreshQueued = operationsRefreshQueued;
        setState((previous) => {
          const active = operations
            .filter((operation) => operation.state === "running")
            .map((operation): ActiveAppOperation => ({
              operationId: operation.operationId,
              appId: operation.appId,
              title: operation.title,
              action: operation.action,
              state: operation.state,
              stage: operation.stage,
              progress: operation.progress,
              detail: operation.detail,
              ...(operation.error ? { errorCode: operation.error.code } : {}),
              errorDetail: operation.error?.detail ?? null,
            }));
          let completed = previous.completed;
          if (seenTerminal.current === null) {
            seenTerminal.current = new Set(operations.filter((operation) => operation.state !== "running").map((operation) => operation.operationId));
          } else {
            for (const operation of operations) {
              if (operation.state !== "succeeded") continue;
              if (!seenTerminal.current.has(operation.operationId)) {
                seenTerminal.current.add(operation.operationId);
                if ((operation.action === "install" || operation.action === "update") && operation.appId && !celebrated.current.has(operation.operationId)) {
                  celebrated.current.add(operation.operationId);
                  completed = { appId: operation.appId, nonce: Date.now() };
                }
              }
            }
          }
          return { ...previous, operations: refreshQueued ? previous.operations : active, history: operations, historyStatus: "ready", completed };
        });
      } catch {
        if (!controller.signal.aborted) setState((previous) => {
          const historyStatus = previous.historyStatus === "ready" || previous.historyStatus === "stale" ? "stale" : "unavailable";
          return historyStatus === previous.historyStatus ? previous : { ...previous, historyStatus };
        });
      } finally {
        operationsReading = false;
        if (operationsRefreshQueued) {
          operationsRefreshQueued = false;
          void refreshOperations();
        }
      }
    }
    async function refreshStatuses() {
      try {
        const statuses = await fetchAppStatuses(live!.request, controller.signal);
        if (controller.signal.aborted) return;
        setState((previous) => ({
          ...previous,
          statuses: Object.fromEntries(statuses.map((status) => [status.installationId, status])),
        }));
      } catch (error) {
        if (controller.signal.aborted || (error instanceof Error && error.name === "AbortError")) return;
      }
    }
    refreshRef.current = () => { void refresh(); void refreshOperations(); void refreshStatuses(); };
    const onCatalog = () => { void refresh(); void refreshOperations(); void refreshStatuses(); };
    const onStatus = () => { void refreshStatuses(); };
    const onOperation = (event: Event) => {
      const detail = (event as CustomEvent<Record<string, unknown>>).detail;
      if (detail && typeof detail.operationId === "string" && typeof detail.state === "string") {
        setState((previous) => {
          if (detail.state !== "running") {
            return { ...previous, operations: previous.operations.filter((operation) => operation.operationId !== detail.operationId) };
          }
          const existing = previous.operations.find((operation) => operation.operationId === detail.operationId);
          const next: ActiveAppOperation = {
            operationId: detail.operationId as string,
            appId: typeof detail.appId === "string" ? detail.appId : existing?.appId ?? null,
            title: existing?.title ?? null,
            action: (typeof detail.action === "string" ? detail.action : existing?.action ?? "install") as ActiveAppOperation["action"],
            state: "running",
            stage: typeof detail.stage === "string" ? detail.stage : existing?.stage ?? "queued",
            progress: typeof detail.progress === "number" && Number.isInteger(detail.progress)
              ? Math.max(0, Math.min(100, detail.progress))
              : existing?.progress ?? 0,
            detail: typeof detail.detail === "string" ? detail.detail : existing?.detail ?? null,
            ...(typeof detail.errorCode === "string" ? { errorCode: detail.errorCode } : {}),
            errorDetail: typeof detail.errorDetail === "string" ? detail.errorDetail : null,
          };
          return {
            ...previous,
            operations: existing
              ? previous.operations.map((operation) => operation.operationId === next.operationId ? next : operation)
              : [...previous.operations, next],
          };
        });
      }
      if (detail && detail.state === "succeeded" &&
          (detail.action === "install" || detail.action === "update") &&
          typeof detail.appId === "string" && !celebrated.current.has(detail.operationId as string)) {
        celebrated.current.add(detail.operationId as string);
        seenTerminal.current?.add(detail.operationId as string);
        setState((previous) => ({ ...previous, completed: { appId: detail.appId as string, nonce: Date.now() } }));
      }
      void refreshOperations();
      if (detail && (detail.state === "succeeded" || detail.state === "failed")) { void refresh(); void refreshStatuses(); }
    };
    const onReconnect = () => { void refresh(); void refreshOperations(); void refreshStatuses(); void syncStoreAppIcons(live!.request, controller.signal); };
    window.addEventListener(CATALOG_REFRESH_EVENT, onCatalog);
    window.addEventListener("rumahl:app-catalog-changed", onCatalog);
    window.addEventListener("rumahl:app-status-changed", onStatus);
    window.addEventListener("rumahl:app-operation", onOperation);
    window.addEventListener("rumahl:live-connected", onReconnect);
    window.addEventListener("online", onReconnect);
    void refresh();
    void refreshOperations();
    void refreshStatuses();
    void syncStoreAppIcons(live!.request, controller.signal);
    const operationPoll = window.setInterval(() => {
      if (!document.hidden && !operationsReading && Date.now() - lastOperationRead >= (hasActiveOperations ? 3000 : 15000)) {
        void refreshOperations();
      }
    }, 3000);
    return () => {
      window.clearInterval(operationPoll);
      controller.abort();
      window.removeEventListener(CATALOG_REFRESH_EVENT, onCatalog);
      window.removeEventListener("rumahl:app-catalog-changed", onCatalog);
      window.removeEventListener("rumahl:app-status-changed", onStatus);
      window.removeEventListener("rumahl:app-operation", onOperation);
      window.removeEventListener("rumahl:live-connected", onReconnect);
      window.removeEventListener("online", onReconnect);
      refreshRef.current = () => {};
    };
  }, [live, revision]);
  useEffect(() => {
    if (!live || live.demo) return;
    const appIds = Array.from(new Set([
      ...(state.status === "ready" ? state.apps : state.preview).map((app) => app.id),
      ...state.operations.flatMap((operation) => operation.appId ? [operation.appId] : []),
      ...state.history.flatMap((operation) => operation.appId ? [operation.appId] : []),
    ]));
    if (appIds.length === 0) return;
    const controller = new AbortController();
    void syncStoreAppIcons(live.request, controller.signal)
      .then(() => hydrateInstalledIcons(live.request, sources, appIds, iconHydrationAttempted.current, controller.signal));
    return () => controller.abort();
  }, [live, state.status, state.apps, state.preview, state.operations, state.history, sources]);
  return <Context value={state}>{children}</Context>;
}
export function useAppCatalog() { return useContext(Context); }
/** True briefly after an install/update of this app has completed. */
export function useAppInstallCompletion(appId: string | undefined): boolean {
  const catalog = useAppCatalog();
  return !!appId && catalog.completed?.appId === appId;
}
