import { useCallback, useEffect, useState } from "react";
import type { ShellRequest } from "../snapshot-client";

/**
 * The OS desktop is backed by the real `/user/<username>/Desktop` folder. Files
 * placed on the desktop live in `/api/v1/files`, so the Files app and the shell
 * desktop always show the same contents.
 */
export const DESKTOP_FOLDER_NAME = "Desktop";
export const PERSONAL_FILES_CHANGED = "rumahl:personal-files-changed";

export interface DesktopFile { id: string; name: string; directory: boolean; size: number; children: number }

interface StoreEntry { id: string; name: string; directory: boolean; size: number; children?: number }

function call(request: ShellRequest, path: string, init?: RequestInit): Promise<Response> {
  return request(path, { credentials: "same-origin", cache: "no-store", ...init });
}

async function list(request: ShellRequest, parent: string): Promise<StoreEntry[]> {
  // The desktop is a personal-store folder; ask for the full account page so
  // adding pagination to the Files app does not silently truncate desktop files.
  const response = await call(request, `/api/v1/files?parent=${encodeURIComponent(parent)}&limit=1000&offset=0`);
  if (!response.ok) throw new Error("unavailable");
  const value: unknown = await response.json();
  return Array.isArray(value) ? value as StoreEntry[] : [];
}

let desktopFolder: Promise<string | null> | null = null;

/**
 * Finds the desktop folder, creating it on first use. Returns its id (or null).
 * The result is cached so concurrent callers (e.g. React StrictMode's double
 * effect) share one lookup and never race into a duplicate-create conflict.
 */
export function ensureDesktopFolder(request: ShellRequest | null | undefined): Promise<string | null> {
  if (!request) return Promise.resolve(null);
  desktopFolder ??= resolveDesktopFolder(request).then(
    (id) => { if (!id) desktopFolder = null; return id; },
    () => { desktopFolder = null; return null; }
  );
  return desktopFolder;
}

async function resolveDesktopFolder(request: ShellRequest): Promise<string | null> {
  const existing = (await list(request, "root")).find((entry) => entry.directory && entry.name === DESKTOP_FOLDER_NAME);
  if (existing) return existing.id;
  await call(request, `/api/v1/files?parent=root&name=${encodeURIComponent(DESKTOP_FOLDER_NAME)}&directory=true`, { method: "POST", headers: { "Content-Type": "application/octet-stream" } });
  return (await list(request, "root")).find((entry) => entry.directory && entry.name === DESKTOP_FOLDER_NAME)?.id ?? null;
}

/** Lists (and stays in sync with) the files placed on the OS desktop. */
export function useDesktopFiles(request: ShellRequest | null | undefined) {
  const [folderId, setFolderId] = useState<string | null>(null);
  const [files, setFiles] = useState<DesktopFile[]>([]);
  const [revision, setRevision] = useState(0);

  useEffect(() => {
    let cancelled = false;
    if (!request) { setFiles([]); return; }
    (async () => {
      const id = await ensureDesktopFolder(request);
      if (cancelled || !id) return;
      setFolderId(id);
      try {
        const entries = await list(request, id);
        if (!cancelled) setFiles(entries.map((entry) => ({ id: entry.id, name: entry.name, directory: entry.directory, size: entry.size, children: entry.children ?? 0 })));
      } catch { if (!cancelled) setFiles([]); }
    })();
    return () => { cancelled = true; };
  }, [request, revision]);

  const refresh = useCallback(() => setRevision((value) => value + 1), []);
  useEffect(() => {
    if (!request) return;
    let timer: number | undefined;
    const schedule = () => {
      window.clearTimeout(timer);
      timer = window.setTimeout(refresh, 120);
    };
    window.addEventListener(PERSONAL_FILES_CHANGED, schedule);
    return () => {
      window.removeEventListener(PERSONAL_FILES_CHANGED, schedule);
      window.clearTimeout(timer);
    };
  }, [refresh, request]);
  const upload = useCallback(async (file: File): Promise<boolean> => {
    if (!request || !folderId) return false;
    const response = await call(request, `/api/v1/files?parent=${folderId}&name=${encodeURIComponent(file.name)}&directory=false`, { method: "POST", headers: { "Content-Type": "application/octet-stream" }, body: file });
    if (response.ok) {
      window.dispatchEvent(new Event(PERSONAL_FILES_CHANGED));
      refresh();
    }
    return response.ok;
  }, [request, folderId, refresh]);
  const remove = useCallback(async (id: string): Promise<void> => {
    if (!request) return;
    await call(request, `/api/v1/files?id=${encodeURIComponent(id)}`, { method: "DELETE" });
    refresh();
  }, [request, refresh]);
  const create = useCallback(async (name: string, directory: boolean): Promise<boolean> => {
    if (!request || !folderId) return false;
    const response = await call(request, `/api/v1/files?parent=${folderId}&name=${encodeURIComponent(name)}&directory=${directory}`, {
      method: "POST",
      headers: { "Content-Type": "application/octet-stream" }
    });
    if (response.ok) refresh();
    return response.ok;
  }, [request, folderId, refresh]);
  const createFolder = useCallback((name: string) => create(name, true), [create]);
  const createFile = useCallback((name: string) => create(name, false), [create]);

  return { folderId, files, upload, createFolder, createFile, remove, refresh };
}
