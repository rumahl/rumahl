import { useCallback, useEffect, useRef, useState } from "react";
import type { ShellRequest } from "../../snapshot-client";
import type { ShellApp } from "../../apps/useShellApps";
import { AppIcon } from "../../apps/AppTile";
import { storeAppIconSrc, useStoreAppIcons } from "../../apps/AppCatalog";
import type { AppFolder } from "../../preferences/Workspace";
import { ensureDesktopFolder, PERSONAL_FILES_CHANGED } from "../../shell/desktop-files";
import {
  createHostEntry, fetchHostList, hostContentUrl, moveHostEntry, removeHostEntry, renameHostEntry, setHostPermissions, writeHostFile
} from "../fsClient";
import { useFileOpener, type OpenError } from "./openFile";
import { freshHost, freshRoot, freshStore, freshUsers, ROOT, type Item, type Nav } from "./types";

export type ExplorerError = "conflict" | "folderNotEmpty" | "limit" | "missing" | "unavailable";
export type FileOperationKind = "createFolder" | "createFile" | "upload" | "rename" | "move" | "remove";
export interface FileOperation {
  kind: FileOperationKind;
  name: string;
  count: number;
  phase: "pending" | "complete";
}

export interface DesktopSources {
  apps: readonly ShellApp[];
  /** Every installed app (including background apps and system services) for app data folders under /apps. */
  installedApps?: readonly ShellApp[];
  folders: readonly AppFolder[];
  hidden?: readonly string[];
}
export interface ExplorerOptions {
  desktop?: DesktopSources;
  /** Stable identity of the desktop sources; progress updates must not refetch. */
  desktopKey?: string;
  openApp?: (path: string) => void;
  /** Zero-based page for the personal store (server-side) and local fallbacks. */
  page?: number;
  pageSize?: number;
  /** Enforce a bounded response when listing files in a modal. */
  strictPage?: boolean;
  /** Name filter; the personal store applies it server-side. */
  search?: string;
}

function metadata(source: { created?: number | undefined; accessed?: number | undefined; mode?: number | undefined }) {
  return {
    ...(source.created !== undefined ? { created: source.created } : {}),
    ...(source.accessed !== undefined ? { accessed: source.accessed } : {}),
    ...(source.mode !== undefined ? { mode: source.mode } : {}),
  };
}

function fail(status: number): ExplorerError {
  return status === 409 ? "conflict" : status === 413 ? "limit" : status === 404 ? "missing" : "unavailable";
}
function mapError(cause: unknown): ExplorerError {
  const message = cause instanceof Error ? cause.message : "";
  return message === "conflict" || message === "folderNotEmpty" || message === "limit" || message === "missing" ? message : "unavailable";
}

function appShortcut(app: ShellApp): Item {
  return { key: `app:${app.id}`, name: app.title, directory: false, size: 0, modified: 0,
    host: false, appPath: app.path, icon: <AppIcon app={app} /> };
}

/**
 * Navigation, listing and personal-store mutations for the file explorer.
 * Host roots are read-only; all writes go to the personal store. The virtual
 * "desktop" place mirrors the OS desktop: app shortcuts, app-collection folders
 * and the real files in the desktop store folder.
 */
export function useExplorer(request: ShellRequest | null, device: string, advanced: boolean, options: ExplorerOptions = {}) {
  const { desktop, desktopKey = "", openApp } = options;
  const storeIcons = useStoreAppIcons();
  const desktopRef = useRef(desktop);
  desktopRef.current = desktop;
  const resolveFile = useFileOpener();
  const page = options.page ?? 0;
  const pageSize = options.pageSize ?? 200;
  const search = options.search ?? "";
  const strictPage = options.strictPage;
  const [history, setHistory] = useState<Nav[]>(() => [freshStore()]);
  const [index, setIndex] = useState(0);
  const nav = history[Math.min(index, history.length - 1)]!;
  const [entries, setEntries] = useState<Item[]>([]);
  const [total, setTotal] = useState(0);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<ExplorerError | null>(null);
  const [openError, setOpenError] = useState<OpenError | null>(null);
  const [busy, setBusy] = useState(false);
  const [operation, setOperation] = useState<FileOperation | null>(null);
  const [refreshing, setRefreshing] = useState(false);
  const mutationLock = useRef(false);
  const [revision, setRevision] = useState(0);
  const [desktopFolderId, setDesktopFolderId] = useState<string | null>(null);
  const loadedView = useRef("");
  const orderRef = useRef<{ view: string; keys: string[] }>({ view: "", keys: [] });
  const pendingReplacement = useRef<{ from: string; to: string } | null>(null);

  const isStore = nav.place.kind === "store";
  const isDesktopRoot = nav.place.kind === "desktop" && nav.trail.length === 0;
  // The user's own home is the only writable host area: installed apps and the
  // system tree stay read-only for the shell.
  const hostArea = nav.place.kind === "host" ? nav.place.area : null;
  const hostWritable = hostArea === "home" || hostArea === "shared";
  const isWritable = isStore || isDesktopRoot || hostWritable;
  // Home and shared are real writable trees too, so folder drag-and-drop
  // moves work consistently there instead of only in the personal store view.
  const canMove = isStore || isDesktopRoot || hostWritable;
  const storeParent = nav.trail.at(-1)?.id ?? "root";

  const applyOrder = useCallback((next: Item[], view: string, background: boolean): Item[] => {
    if (!background) {
      pendingReplacement.current = null;
      orderRef.current = { view, keys: next.map((item) => item.key) };
      return next;
    }
    let keys = orderRef.current.view === view ? orderRef.current.keys : [];
    const replacement = pendingReplacement.current;
    if (replacement && orderRef.current.view === view) {
      keys = keys.map((key) => key === replacement.from ? replacement.to : key);
      pendingReplacement.current = null;
    }
    const remaining = new Map(next.map((item) => [item.key, item]));
    const ordered: Item[] = [];
    for (const key of keys) {
      const item = remaining.get(key);
      if (item) {
        ordered.push(item);
        remaining.delete(key);
      }
    }
    for (const item of next) {
      if (remaining.delete(item.key)) ordered.push(item);
    }
    orderRef.current = { view, keys: ordered.map((item) => item.key) };
    return ordered;
  }, []);

  const go = useCallback((next: Nav) => {
    setHistory((current) => [...current.slice(0, index + 1), next]);
    setIndex((current) => current + 1);
    setError(null);
    setOpenError(null);
    setOperation(current => current?.phase === "pending" ? current : null);
  }, [index]);
  const back = useCallback(() => setIndex((current) => Math.max(0, current - 1)), []);
  const forward = useCallback(() => setIndex((current) => Math.min(history.length - 1, current + 1)), [history.length]);
  const up = useCallback(() => {
    if (nav.place.kind === "root") {
      return;
    } else if (nav.place.kind === "users") {
      go(freshRoot());
    } else if (nav.place.kind === "store") {
      if (nav.trail.length > 1) go({ ...nav, trail: nav.trail.slice(0, -1) });
    } else if (nav.place.kind === "host") {
      if (nav.segments.length) go({ ...nav, segments: nav.segments.slice(0, -1) });
    } else if (nav.trail.length) {
      go({ ...nav, trail: nav.trail.slice(0, -1) });
    }
  }, [nav, go]);

  useEffect(() => {
    if (nav.place.kind === "host" && nav.place.area !== "home" && nav.place.area !== "shared" && !advanced) {
      // Demoting out of advanced mode must never leave privileged host entries
      // on screen. Rewind to the personal store root without adding history.
      setEntries([]);
      setTotal(0);
      setError(null);
      setOpenError(null);
      setLoading(true);
      loadedView.current = "";
      setHistory([freshStore()]);
      setIndex(0);
      return;
    }
    const view = `${JSON.stringify(nav)}|${advanced}|${device}|${page}|${pageSize}|${search}`;
    const background = loadedView.current === view;
    if (nav.place.kind === "root" || nav.place.kind === "users") {
      if (!request) {
        setEntries([]);
        setTotal(0);
        setLoading(false);
        setRefreshing(false);
        return;
      }
      const area = nav.place.kind;
      const controller = new AbortController();
      setLoading(true);
      setRefreshing(false);
      setError(null);
      void fetchHostList(request, area, "", device, controller.signal)
        .then((list) => {
          if (controller.signal.aborted) return;
          const visible = area === "root" && !advanced
            ? list.filter((entry) => entry.name === "user")
            : list;
          const entries: Item[] = visible.map((entry) => ({
            key: `${area === "root" ? "root" : "user"}:${entry.name}`,
            name: entry.name,
            directory: entry.directory,
            ...(entry.link ? { link: true } : {}),
            size: entry.size,
            modified: entry.modified,
            ...metadata(entry),
            host: false,
          }));
          loadedView.current = view;
          const ordered = applyOrder(entries, view, background);
          setTotal(ordered.length);
          setEntries(ordered);
          setLoading(false);
        })
        .catch((cause) => {
          if (controller.signal.aborted) return;
          setError(mapError(cause));
          setLoading(false);
        });
      return () => controller.abort();
    }
    if (!request) {
      setLoading(false);
      return;
    }
    const controller = new AbortController();
    // A revision bump is an automatic background refresh (desktop polling or
    // a completed mutation). Keep the current listing visible and only swap it
    // once the fresh data arrives; only real view changes show the loader.
    setRefreshing(background);
    if (!background) {
      setLoading(true);
      setError(null);
      setEntries([]);
      setTotal(0);
    }
    if (nav.place.kind === "store") {
      const parent = nav.trail.at(-1)?.id ?? "root";
      const params = new URLSearchParams({
        parent,
        limit: String(pageSize),
        offset: String(page * pageSize),
      });
      const query = search.trim();
      if (query) params.set("q", query);
      void request(`/api/v1/files?${params}`, { signal: controller.signal, credentials: "same-origin", cache: "no-store" })
        .then(async (response) => {
          if (!response.ok) throw new Error(fail(response.status));
          const value = (await response.json()) as { id: string; name: string; directory: boolean; size: number; children?: number; modified?: number; created?: number; accessed?: number; mode?: number }[];
          if (!Array.isArray(value) || (strictPage && value.length > pageSize) || value.some(file =>
            !file || typeof file.id !== "string" || !file.id || typeof file.name !== "string" ||
            file.name.length > 512 || typeof file.directory !== "boolean" ||
            !Number.isSafeInteger(file.size) || file.size < 0 ||
            (file.children != null && !Number.isSafeInteger(file.children)) ||
            ["modified", "created", "accessed", "mode"].some((field) => {
              const metadata = (file as Record<string, unknown>)[field];
              return metadata !== undefined && (typeof metadata !== "number" || !Number.isSafeInteger(metadata) || metadata < 0);
            })
          )) throw new Error("unavailable");
          if (!controller.signal.aborted) {
            loadedView.current = view;
            const header = response.headers?.get("x-total-count") ?? null;
            const parsed = header === null ? Number.NaN : Number(header);
            const mapped: Item[] = value.map((file) => ({ key: file.id, name: file.name, directory: file.directory, size: file.size, ...(file.children == null ? {} : { children: file.children }), modified: file.modified ?? 0, ...metadata(file), host: false }));
            const homeRoot = nav.trail.length === 1;
            const standardHome = value.some((file) => file.directory && ["Desktop", "Documents", "Downloads"].includes(file.name));
            if (homeRoot && standardHome && !value.some((file) => file.name === "Shared")) {
              mapped.push({ key: "shared-folder", name: "Shared", directory: true, link: true, size: 0, modified: 0, host: false });
            }
            const total = Number.isFinite(parsed) ? parsed : page * pageSize + value.length;
            setTotal(total + (mapped.length - value.length));
            setEntries(applyOrder(mapped, view, background));
          }
        })
        .catch((cause) => { if (!controller.signal.aborted) setError(mapError(cause)); })
        .finally(() => { if (!controller.signal.aborted) { setLoading(false); setRefreshing(false); } });
    } else if (nav.place.kind === "host") {
      const area = nav.place.area;
      const base = nav.segments.join("/");
      const desktopApps = desktopRef.current?.apps ?? [];
      const appById = new Map(desktopApps.map((app) => [app.id, app]));
      const installedById = new Map((desktopRef.current?.installedApps ?? desktopApps).map((app) => [app.id, app]));
      void fetchHostList(request, area, base, device, controller.signal)
        .then((list) => {
          if (controller.signal.aborted) return;
          const entries: Item[] = list.map((entry) => {
            const installedApp = area === "apps" && !base && entry.directory ? installedById.get(entry.name) : undefined;
            // A directory left behind by a failed or removed installation still
            // carries its app identity. If the Store icon is cached, show the
            // real artwork instead of a generic folder.
            const app = installedApp ?? (area === "apps" && !base && entry.directory && storeAppIconSrc(storeIcons, entry.name)
              ? {
                  id: entry.name, title: entry.name, path: `/apps/${entry.name}`,
                  launchable: false, system: false, kind: "app" as const
                }
              : undefined);
            return {
              key: [base, entry.name].filter(Boolean).join("/"),
              name: entry.name,
              ...(app ? { label: app.title, app: true, icon: <AppIcon app={app} /> } : {}),
              directory: entry.directory,
              ...(entry.link ? { link: true } : {}),
              size: entry.size,
              modified: entry.modified,
              ...metadata(entry),
              host: true,
            };
          });
          if (area === "apps" && !base) {
            entries.push(...[...appById.values()].filter(app => app.subapp).map(appShortcut));
          }
          const needle = search.trim().toLowerCase();
          const filtered = needle ? entries.filter(entry => (entry.label ?? entry.name).toLowerCase().includes(needle)) : entries;
          loadedView.current = view;
          setTotal(filtered.length);
          setEntries(applyOrder(filtered.slice(page * pageSize, (page + 1) * pageSize), view, background));
        })
        .catch((cause) => { if (!controller.signal.aborted) setError(mapError(cause)); })
        .finally(() => { if (!controller.signal.aborted) { setLoading(false); setRefreshing(false); } });
    } else {
      // Virtual desktop: app shortcuts + app folders + the real desktop files.
      const sources = desktopRef.current;
      const drilled = nav.trail.at(-1)?.id;
      const virtual: Item[] = [];
      if (drilled) {
        const folderItem = sources?.folders.find((item) => item.id === drilled);
        for (const id of folderItem?.apps ?? []) {
          const app = sources?.apps.find((entry) => entry.id === id);
          if (app) virtual.push(appShortcut(app));
        }
        const needle = search.trim().toLowerCase();
        const filtered = needle ? virtual.filter((entry) => entry.name.toLowerCase().includes(needle)) : virtual;
        loadedView.current = view;
        setTotal(filtered.length);
        setEntries(applyOrder(filtered.slice(page * pageSize, (page + 1) * pageSize), view, background));
        setLoading(false);
        setRefreshing(false);
      } else {
        const filed = new Set((sources?.folders ?? []).flatMap((folderItem) => folderItem.apps));
        for (const folderItem of sources?.folders ?? []) virtual.push({ key: `folder:${folderItem.id}`, name: folderItem.name, directory: true, size: 0, children: folderItem.apps.length, modified: 0, host: false, appFolder: true });
        for (const app of sources?.apps ?? []) {
          if (!filed.has(app.id) && !app.desktopHidden && !sources?.hidden?.includes(app.id)) virtual.push(appShortcut(app));
        }
        void ensureDesktopFolder(request).then(async (id) => {
          if (id) setDesktopFolderId(id);
          let files: Item[] = [];
          if (id) {
            const response = await request(`/api/v1/files?parent=${id}&limit=1000&offset=0`, { signal: controller.signal, credentials: "same-origin", cache: "no-store" });
            if (response.ok) {
              const value = (await response.json()) as { id: string; name: string; directory: boolean; size: number; children?: number; modified?: number; created?: number; accessed?: number; mode?: number }[];
              if (Array.isArray(value)) files = value.map((file) => ({ key: file.id, name: file.name, directory: file.directory, size: file.size, children: file.children ?? 0, modified: file.modified ?? 0, ...metadata(file), host: false }));
            }
          }
          if (!controller.signal.aborted) {
            const needle = search.trim().toLowerCase();
            const combined = [...virtual, ...files];
            const filtered = needle ? combined.filter((entry) => entry.name.toLowerCase().includes(needle)) : combined;
            loadedView.current = view;
            setTotal(filtered.length);
            setEntries(applyOrder(filtered.slice(page * pageSize, (page + 1) * pageSize), view, background));
            setLoading(false);
            setRefreshing(false);
          }
        }).catch(() => {
          if (!controller.signal.aborted) {
            const needle = search.trim().toLowerCase();
            const filtered = needle ? virtual.filter((entry) => entry.name.toLowerCase().includes(needle)) : virtual;
            loadedView.current = view;
            setTotal(filtered.length);
            setEntries(applyOrder(filtered.slice(page * pageSize, (page + 1) * pageSize), view, background));
            setLoading(false);
            setRefreshing(false);
          }
        });
      }
    }
    return () => controller.abort();
  }, [request, nav, advanced, device, revision, desktopKey, storeIcons, page, pageSize, search, strictPage, applyOrder]);

  // Keep the real desktop files in sync while the desktop place is open.
  useEffect(() => {
    if (nav.place.kind !== "desktop") return;
    const refresh = () => setRevision((value) => value + 1);
    window.addEventListener("rumahl:state-changed", refresh);
    window.addEventListener("rumahl:live-connected", refresh);
    return () => {
      window.removeEventListener("rumahl:state-changed", refresh);
      window.removeEventListener("rumahl:live-connected", refresh);
    };
  }, [nav.place.kind]);

  const writeParent = useCallback(async (): Promise<string | null> => {
    if (isStore) return storeParent;
    if (!isDesktopRoot || !request) return null;
    if (desktopFolderId) return desktopFolderId;
    const id = await ensureDesktopFolder(request);
    if (id) setDesktopFolderId(id);
    return id;
  }, [isStore, storeParent, isDesktopRoot, request, desktopFolderId]);

  /** The user's home or shared tree, relative to it; `null` elsewhere. */
  const homePath = hostWritable ? nav.segments.join("/") : null;

  const mutateHome = useCallback(async (
    action: { kind: FileOperationKind; name: string; count: number },
    run: (signal: AbortSignal) => Promise<void>,
  ): Promise<boolean> => {
    if (!request || mutationLock.current || !hostWritable) return false;
    mutationLock.current = true;
    setBusy(true);
    setError(null);
    setOperation({ ...action, phase: "pending" });
    const controller = new AbortController();
    try {
      await run(controller.signal);
      setRevision((value) => value + 1);
      setOperation({ ...action, phase: "complete" });
      return true;
    } catch (cause) {
      setError(mapError(cause));
      setOperation(null);
      return false;
    } finally {
      setBusy(false);
      mutationLock.current = false;
    }
  }, [request, hostWritable]);

  const mutate = useCallback(async (method: string, query: Record<string, string>, body?: File, kind: FileOperationKind = "rename"): Promise<boolean> => {
    if (!request || mutationLock.current || !isWritable) return false;
    mutationLock.current = true;
    setBusy(true);
    setError(null);
    const action = { kind, name: query.name ?? "", count: 1 };
    setOperation({ ...action, phase: "pending" });
    try {
      const response = await request(`/api/v1/files?${new URLSearchParams(query)}`, { method, credentials: "same-origin", headers: { "Content-Type": "application/octet-stream" }, ...(body ? { body } : {}) });
      if (!response.ok) throw new Error(fail(response.status));
      window.dispatchEvent(new Event(PERSONAL_FILES_CHANGED));
      setRevision((value) => value + 1);
      setOperation({ ...action, phase: "complete" });
      return true;
    } catch (cause) {
      setError(mapError(cause));
      setOperation(null);
      return false;
    } finally {
      setBusy(false);
      mutationLock.current = false;
    }
  }, [request, isWritable]);

  const open = useCallback((item: Item) => {
    setOpenError(null);
    // App shortcuts (including running-runtime sub-apps such as Chrome PWAs)
    // carry their own shell route and must open it from any Files location.
    if (item.appPath) { openApp?.(item.appPath); return; }
    if (nav.place.kind === "root") {
      if (item.name === "user") go(freshUsers());
      else if (item.name === "apps") go(freshHost("apps"));
      else if (item.name === "system") go(freshHost("system"));
      return;
    }
    if (nav.place.kind === "users") {
      if (item.directory) {
        if (item.name === "shared") go(freshHost("shared"));
        else go(freshStore());
      }
      return;
    }
    if (nav.place.kind === "host" && nav.place.area === "home" && nav.segments.length === 0 && item.name === "Shared") {
      go(freshHost("shared"));
      return;
    }
    if (nav.place.kind === "store" && item.key === "shared-folder") {
      go(freshHost("shared"));
      return;
    }
    if (nav.place.kind === "desktop") {
      if (item.appFolder) { go({ ...nav, trail: [...nav.trail, { id: item.key.slice("folder:".length), name: item.name }] }); return; }
      if (item.directory) {
        const desktopTrail = desktopFolderId ? [{ id: desktopFolderId, name: "Desktop" }] : [];
        go({ place: { kind: "store" }, trail: [{ id: ROOT.id, name: "" }, ...desktopTrail, { id: item.key, name: item.name }], segments: [] });
        return;
      }
    } else if (item.directory) {
      if (nav.place.kind === "store") go({ ...nav, trail: [...nav.trail, { id: item.key, name: item.name }] });
      else go({ ...nav, segments: [...nav.segments, item.name] });
      return;
    }
    const result = resolveFile(item.host && nav.place.kind === "host"
      ? { name: item.name, area: nav.place.area, path: item.key }
      : { name: item.name, id: item.key });
    if ("error" in result) setOpenError(result.error);
    else openApp?.(result.path);
  }, [nav, go, openApp, resolveFile, desktopFolderId]);

  const download = useCallback((item: Item) => {
    const link = document.createElement("a");
    link.href = item.host && nav.place.kind === "host" ? hostContentUrl(nav.place.area, item.key, device) : `/api/v1/files/content?id=${encodeURIComponent(item.key)}`;
    link.download = item.name;
    link.click();
  }, [nav, device]);

  const removeMany = useCallback(async (ids: readonly string[]): Promise<boolean> => {
    if (!request || ids.length === 0 || mutationLock.current || !isWritable) return false;
    if (hostWritable) {
      const action = { kind: "remove" as const, name: entries.find((entry) => entry.key === ids[0])?.name ?? "", count: ids.length };
      return mutateHome(action, async (signal) => {
        for (const path of ids) await removeHostEntry(request, path, device, signal, hostArea ?? "home");
      });
    }
    mutationLock.current = true;
    setBusy(true);
    setError(null);
    const action = { kind: "remove" as const, name: entries.find(entry => entry.key === ids[0])?.name ?? "", count: ids.length };
    setOperation({ ...action, phase: "pending" });
    let removed = 0;
    try {
      // Serialized rather than fire-and-forget: every delete settles before the
      // next request, so a mid-batch failure leaves a predictable partial state.
      for (const id of ids) {
        const response = await request(`/api/v1/files?${new URLSearchParams({ id })}`, {
          method: "DELETE",
          credentials: "same-origin",
          headers: { "Content-Type": "application/octet-stream" }
        });
        if (!response.ok) {
          // Deleting by id has no name conflict: a 409 on a directory means the
          // folder still has children. Keep the generic conflict copy for files.
          const directory = entries.some((entry) => entry.key === id && entry.directory);
          throw new Error(response.status === 409 && directory ? "folderNotEmpty" : fail(response.status));
        }
        removed += 1;
      }
      setOperation({ ...action, phase: "complete" });
      return true;
    } catch (cause) {
      setError(mapError(cause));
      setOperation(null);
      return false;
    } finally {
      if (removed > 0) {
        window.dispatchEvent(new Event(PERSONAL_FILES_CHANGED));
        setRevision((value) => value + 1);
      }
      setBusy(false);
      mutationLock.current = false;
    }
  }, [request, entries, isWritable, hostWritable, hostArea]);

  async function upload(file: File) {
    // Matches the server-side transport safety ceiling; policy defaults are
    // unlimited, so ordinary photos and videos are no longer rejected at 16 MiB.
    if (file.size > 512 * 1024 * 1024) { setError("limit"); return false; }
    if (hostWritable) {
      const target = [homePath, file.name].filter(Boolean).join("/");
      const area = hostArea ?? "home";
      return mutateHome({ kind: "upload", name: file.name, count: 1 }, async (signal) => {
        await createHostEntry(request!, homePath ?? "", file.name, false, device, signal, area);
        await writeHostFile(request!, target, file, device, signal, area);
      });
    }
    const parent = await writeParent();
    if (!parent) { setError("unavailable"); return false; }
    return mutate("POST", { parent, name: file.name, directory: "false" }, file, "upload");
  }

  const setPermissions = useCallback(async (item: Item, mode: number): Promise<boolean> => {
    if (!request || mutationLock.current || !isWritable || item.link || item.appPath || item.appFolder
      || item.mode === undefined || !Number.isInteger(mode) || mode < 0 || mode > 0o777) return false;
    mutationLock.current = true;
    setBusy(true);
    setError(null);
    const controller = new AbortController();
    try {
      if (item.host && nav.place.kind === "host") {
        await setHostPermissions(request, nav.place.area, item.key, mode, device, controller.signal);
      } else {
        const query = new URLSearchParams({ id: item.key, mode: String(mode) });
        const response = await request(`/api/v1/files/permissions?${query.toString()}`, {
          method: "PUT", cache: "no-store", credentials: "same-origin", signal: controller.signal
        });
        if (!response.ok) throw new Error(fail(response.status));
      }
      setEntries(current => current.map(entry => entry.key === item.key ? { ...entry, mode } : entry));
      setRevision(value => value + 1);
      return true;
    } catch (cause) {
      setError(mapError(cause));
      return false;
    } finally {
      setBusy(false);
      mutationLock.current = false;
    }
  }, [request, isWritable, nav, device]);

  return {
    nav,
    entries,
    total,
    loading,
    error,
    openError,
    clearOpenError: () => setOpenError(null),
    reportOpenError: (error: OpenError | null) => setOpenError(error),
    busy,
    operation,
    refreshing,
    isStore,
    storeParent,
    canBack: index > 0,
    canForward: index < history.length - 1,
    canUp: nav.place.kind === "store" ? nav.trail.length > 1
      : nav.place.kind === "host" ? nav.segments.length > 0
        : nav.place.kind === "users" ? true
          : nav.place.kind === "desktop" ? nav.trail.length > 0
            : false,
    navigate: go,
    open,
    download,
    back,
    forward,
    up,
    clearError: () => setError(null),
    refresh: () => { setError(null); setOperation(current => current?.phase === "pending" ? current : null); setRevision((value) => value + 1); },
    isWritable,
    canMove,
    createFolder: async (name: string) => {
      if (hostWritable) {
        return mutateHome({ kind: "createFolder", name, count: 1 }, (signal) =>
          createHostEntry(request!, homePath ?? "", name, true, device, signal, hostArea ?? "home"));
      }
      const parent = await writeParent();
      if (!parent) { setError("unavailable"); return false; }
      return mutate("POST", { parent, name, directory: "true" }, undefined, "createFolder");
    },
    createFile: async (name: string) => {
      if (hostWritable) {
        return mutateHome({ kind: "createFile", name, count: 1 }, (signal) =>
          createHostEntry(request!, homePath ?? "", name, false, device, signal, hostArea ?? "home"));
      }
      const parent = await writeParent();
      if (!parent) { setError("unavailable"); return false; }
      return mutate("POST", { parent, name, directory: "false" }, undefined, "createFile");
    },
    upload,
    uploadMany: async (files: readonly File[]) => {
      for (const file of files) {
        if (!await upload(file)) break;
      }
    },
    setPermissions,
    rename: async (id: string, name: string) => {
      if (hostWritable) {
        const newKey = [nav.segments.join("/"), name].filter(Boolean).join("/");
        pendingReplacement.current = { from: id, to: newKey };
        const saved = await mutateHome({ kind: "rename", name, count: 1 }, (signal) =>
          renameHostEntry(request!, id, name, device, signal, hostArea ?? "home"));
        if (!saved) pendingReplacement.current = null;
        return;
      }
      const parent = await writeParent();
      if (!parent) return setError("unavailable");
      await mutate("PUT", { id, parent, name }, undefined, "rename");
    },
    remove: (id: string) => removeMany([id]),
    removeMany,
    move: async (id: string, name: string) => {
      if (hostWritable) {
        const parent = nav.segments.join("/");
        const target = [parent, name].filter(Boolean).join("/");
        if (target === id) return true;
        return mutateHome({ kind: "move", name, count: 1 }, (signal) =>
          moveHostEntry(request!, hostArea ?? "home", id, parent, name, device, signal));
      }
      if (!canMove) { setError("unavailable"); return false; }
      const parent = await writeParent();
      if (!parent) { setError("unavailable"); return false; }
      return mutate("PUT", { id, parent, name }, undefined, "move");
    },
    relocate: (id: string, name: string, parent: string) => {
      if (hostWritable) {
        return mutateHome({ kind: "move", name, count: 1 }, (signal) =>
          moveHostEntry(request!, hostArea ?? "home", id, parent, name, device, signal));
      }
      if (!canMove) { setError("unavailable"); return false; }
      return mutate("PUT", { id, parent, name }, undefined, "move");
    },
  };
}
