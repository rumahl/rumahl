import type { ShellRequest } from "../snapshot-client";

export interface HostEntry {
  name: string;
  directory: boolean;
  /** A validated OS shortcut/link that browses as its target directory. */
  link?: boolean;
  size: number;
  modified: number;
  created?: number;
  accessed?: number;
  mode?: number;
}
export type HostArea = "root" | "users" | "apps" | "system" | "home" | "shared";

function record(value: unknown): Record<string, unknown> {
  if (typeof value !== "object" || !value || Array.isArray(value)) throw new Error("invalid host response");
  return value as Record<string, unknown>;
}
export function parseHostList(value: unknown): readonly HostEntry[] {
  const object = record(value);
  if (object.fsVersion !== 1 ||
      (object.area !== "root" && object.area !== "users" && object.area !== "apps" && object.area !== "system" && object.area !== "home" && object.area !== "shared") ||
      typeof object.path !== "string" || object.path.length > 4096 ||
      !Array.isArray(object.entries) || object.entries.length > 2000)
    throw new Error("invalid host listing");
  return object.entries.map((value: unknown) => {
    const entry = record(value);
    if (typeof entry.name !== "string" || !entry.name || entry.name.length > 255 ||
        entry.name === "." || entry.name === ".." || entry.name.includes("/") || entry.name.includes("\0") ||
        typeof entry.directory !== "boolean" ||
        typeof entry.size !== "number" || !Number.isInteger(entry.size) || entry.size < 0 ||
        typeof entry.modified !== "number" || !Number.isInteger(entry.modified) || entry.modified < 0)
      throw new Error("invalid host entry");
    if (entry.link !== undefined && typeof entry.link !== "boolean")
      throw new Error("invalid host entry");
    for (const field of ["created", "accessed", "mode"] as const) {
      if (entry[field] !== undefined && (typeof entry[field] !== "number" || !Number.isInteger(entry[field]) || (entry[field] as number) < 0))
        throw new Error("invalid host entry metadata");
    }
    return {
      name: entry.name, directory: entry.directory, size: entry.size, modified: entry.modified,
      ...(entry.link === true ? { link: true } : {}),
      ...(entry.created !== undefined ? { created: entry.created as number } : {}),
      ...(entry.accessed !== undefined ? { accessed: entry.accessed as number } : {}),
      ...(entry.mode !== undefined ? { mode: entry.mode as number } : {}),
    };
  });
}
export async function fetchHostList(
  request: ShellRequest,
  area: HostArea,
  path: string,
  device: string,
  signal: AbortSignal,
): Promise<readonly HostEntry[]> {
  const query = new URLSearchParams({ area, path, device });
  const response = await request(`/api/v1/shell/fs?${query.toString()}`, {
    cache: "no-store",
    credentials: "same-origin",
    headers: { Accept: "application/json" },
    signal,
  });
  if (!response.ok) throw new Error("host listing unavailable");
  const text = await response.text();
  if (text.length > 512 * 1024) throw new Error("host response too large");
  return parseHostList(JSON.parse(text));
}
export function hostContentUrl(area: HostArea, path: string, device: string): string {
  const query = new URLSearchParams({ area, path, device });
  return `/api/v1/shell/fs/content?${query.toString()}`;
}

function fsFailure(status: number): Error {
  return new Error(status === 404 ? "missing" : status === 413 ? "limit" : status === 409 ? "conflict" : "unavailable");
}

/** Replaces or creates one file in the user's home area. */
export async function writeHostFile(
  request: ShellRequest,
  path: string,
  bytes: BlobPart,
  device: string,
  signal: AbortSignal,
  area: HostArea = "home",
): Promise<void> {
  const query = new URLSearchParams({ area, path, device });
  const response = await request(`/api/v1/shell/fs/content?${query.toString()}`, {
    method: "PUT",
    cache: "no-store",
    credentials: "same-origin",
    headers: { "Content-Type": "application/octet-stream" },
    body: new Blob([bytes]),
    signal,
  });
  if (!response.ok) throw fsFailure(response.status);
}

/** Changes the POSIX permission bits (0..=0o777) of one host entry. */
export async function setHostPermissions(
  request: ShellRequest,
  area: HostArea,
  path: string,
  mode: number,
  device: string,
  signal: AbortSignal,
): Promise<void> {
  if (!Number.isInteger(mode) || mode < 0 || mode > 0o777) throw new Error("invalid mode");
  const query = new URLSearchParams({ area, path, mode: String(mode), device });
  const response = await request(`/api/v1/shell/fs/permissions?${query.toString()}`, {
    method: "PUT",
    cache: "no-store",
    credentials: "same-origin",
    signal,
  });
  if (!response.ok) throw fsFailure(response.status === 400 ? 409 : response.status);
}

/** Creates one file or directory in the user's home area. */
export async function createHostEntry(
  request: ShellRequest,
  parent: string,
  name: string,
  directory: boolean,
  device: string,
  signal: AbortSignal,
  area: HostArea = "home",
): Promise<void> {
  const query = new URLSearchParams({ area, path: parent, name, directory: String(directory), device });
  const response = await request(`/api/v1/shell/fs?${query.toString()}`, {
    method: "POST",
    cache: "no-store",
    credentials: "same-origin",
    signal,
  });
  if (!response.ok) throw fsFailure(response.status);
}

/** Renames one entry inside the user's home area. */
export async function renameHostEntry(
  request: ShellRequest,
  path: string,
  name: string,
  device: string,
  signal: AbortSignal,
  area: HostArea = "home",
): Promise<void> {
  const query = new URLSearchParams({ area, path, name, device });
  const response = await request(`/api/v1/shell/fs?${query.toString()}`, {
    method: "PUT",
    cache: "no-store",
    credentials: "same-origin",
    signal,
  });
  if (!response.ok) throw fsFailure(response.status === 400 ? 409 : response.status);
}

/** Moves one entry inside the user's writable home or shared tree. */
export async function moveHostEntry(
  request: ShellRequest,
  area: HostArea,
  path: string,
  parent: string,
  name: string,
  device: string,
  signal: AbortSignal,
): Promise<void> {
  const query = new URLSearchParams({ area, path, parent, name, device });
  const response = await request(`/api/v1/shell/fs/move?${query.toString()}`, {
    method: "PUT",
    cache: "no-store",
    credentials: "same-origin",
    signal,
  });
  if (!response.ok) throw fsFailure(response.status === 400 ? 409 : response.status);
}

/** Removes one file or empty directory from the user's home area. */
export async function removeHostEntry(
  request: ShellRequest,
  path: string,
  device: string,
  signal: AbortSignal,
  area: HostArea = "home",
): Promise<void> {
  const query = new URLSearchParams({ area, path, device });
  const response = await request(`/api/v1/shell/fs?${query.toString()}`, {
    method: "DELETE",
    cache: "no-store",
    credentials: "same-origin",
    signal,
  });
  if (!response.ok) throw fsFailure(response.status === 400 ? 409 : response.status);
}

/** Areas the OS path syntax addresses. */
export type RumahlArea = "root" | "users" | "home" | "apps" | "system" | "shared" | "desktop";

export interface RumahlPath {
  /** Canonical OS path sent to the service. */
  canonical: string;
  area: RumahlArea;
  /** Path relative to the area root, without a leading slash. */
  relative: string;
  /** True when the input already used an absolute OS path. */
  internal: boolean;
}

/** The real absolute path of a user's home (or one of its entries). */
export function userHomePath(username: string, relative = ""): string {
  return relative ? `/user/${username}/${relative}` : `/user/${username}`;
}

/** The real absolute path of a user's desktop. */
export function userDesktopPath(username: string): string {
  return `/user/${username}/Desktop`;
}

function normalizeHomeRelative(relative: string): string {
  if (!relative) return relative;
  const [first, ...rest] = relative.split("/");
  if (first?.toLowerCase() !== "desktop") return relative;
  return ["Desktop", ...rest].join("/");
}

function hasControlCharacter(value: string): boolean {
  for (const character of value) {
    const code = character.charCodeAt(0);
    if (code < 0x20 || code === 0x7f) return true;
  }
  return false;
}

function validSegments(value: string): string[] | null {
  const segments = value.split("/").filter((segment) => segment.length > 0 && segment !== ".");
  if (segments.some((segment) => segment === ".." || segment.length > 255 || hasControlCharacter(segment))) return null;
  return segments;
}

const AREA_ALIASES: Record<string, RumahlArea> = {
  "~": "home",
  home: "home",
  user: "home",
  files: "home",
  store: "home",
  apps: "apps",
  "app-data": "apps",
  system: "system",
  shared: "shared",
  desktop: "desktop"
};

function userPath(username: string | undefined, area: "home" | "desktop", relative: string, internal: boolean): RumahlPath {
  if (area === "desktop") {
    return {
      canonical: username ? userDesktopPath(username) : "rumahl://desktop",
      area,
      relative: "",
      internal
    };
  }
  return {
    canonical: username ? userHomePath(username, relative) : (relative ? `rumahl://home/${relative}` : "rumahl://home"),
    area,
    relative,
    internal
  };
}

/**
 * Parses what a user typed into the Files address bar into a canonical path.
 *
 * The canonical form is the real absolute OS path:
 * * `/` — the OS root (its user, apps and system trees).
 * * `/user/` — the user tree; `/user/<username>` is one home;
 *   `/user/shared/` is the shared directory linked as `Shared`.
 * * `/user/<username>/Desktop` — the desktop.
 * * `/user/<username>/Documents` — the user's home.
 * * `/apps/...`, `/system/...` — device roots.
 *
 * `rumahl://` URIs, `~`, `home`/`files`/`desktop` aliases and legacy
 * `/home/<username>/...` paths remain accepted as input and resolve to the
 * same real locations. The service still checks that the account name is the
 * caller's; the client never guesses another home.
 *
 * This is deliberately not a POSIX interpreter: there is no arbitrary host
 * path, no drive letter and no `..`. Backslashes are treated as separators so
 * a path pasted from Windows still lands where it points.
 */
export function parseRumahlPath(input: string, username?: string): RumahlPath | null {
  let value = input.trim();
  if (value.length >= 2 && ((value.startsWith('"') && value.endsWith('"')) || (value.startsWith("'") && value.endsWith("'")))) {
    value = value.slice(1, -1).trim();
  }
  value = value.replace(/\\/g, "/");
  if (!value) return null;
  const lower = value.toLowerCase();
  if (/^\/+$/.test(value)) return { canonical: "/", area: "root", relative: "", internal: true };
  if (value.startsWith("/")) {
    const segments = validSegments(value);
    if (!segments || segments.length === 0) return null;
    const area = segments[0]?.toLowerCase();
    if (area === "user" || area === "home") {
      if (area === "user" && segments[1]?.toLowerCase() === "shared") {
        const rest = segments.slice(2);
        const relative = rest.join("/");
        return { canonical: relative ? `/user/shared/${relative}` : "/user/shared/", area: "shared", relative, internal: true };
      }
      if (area === "user" && segments.length === 1) {
        return { canonical: "/user/", area: "users", relative: "", internal: true };
      }
      const account = segments[1];
      if (!account) return null;
      const rest = segments.slice(2);
      if (rest.length === 1 && rest[0]?.toLowerCase() === "desktop") {
        return { canonical: userDesktopPath(account), area: "desktop", relative: "", internal: true };
      }
      if (rest[0]?.toLowerCase() === "desktop") {
        const normalized = ["Desktop", ...rest.slice(1)].join("/");
        return { canonical: userHomePath(account, normalized), area: "home", relative: normalized, internal: true };
      }
      const relative = rest.join("/");
      return { canonical: userHomePath(account, relative), area: "home", relative, internal: true };
    }
    if (area === "apps" || area === "system") {
      const relative = segments.slice(1).join("/");
      const canonical = `/${area}${relative ? `/${relative}` : ""}`;
      return { canonical, area, relative, internal: true };
    }
    return null;
  }
  if (lower.startsWith("rumahl://")) value = value.slice("rumahl://".length);
  else if (lower.startsWith("rumahl:")) value = value.slice("rumahl:".length);
  if (!value || value.startsWith("/")) return null;
  const segments = validSegments(value);
  if (!segments || segments.length === 0) return null;
  const area = AREA_ALIASES[segments[0]?.toLowerCase() ?? ""];
  if (!area) return null;
  const relative = segments.slice(1).join("/");
  if (area === "desktop" && relative) return null;
  if (relative.length > 4096) return null;
  if (area === "apps" || area === "system") {
    return { canonical: `/${area}${relative ? `/${relative}` : ""}`, area, relative, internal: false };
  }
  if (area === "shared") {
    return { canonical: relative ? `/user/shared/${relative}` : "/user/shared/", area, relative, internal: false };
  }
  if (area === "root" || area === "users") return null;
  if (area === "home") {
    const normalized = normalizeHomeRelative(relative);
    return userPath(username, area, normalized, false);
  }
  return userPath(username, area, relative, false);
}

export interface PathTrailEntry {
  id: string;
  name: string;
  directory: boolean;
}

export interface ResolvedRumahlPath extends RumahlPath {
  /** Absolute OS path (`/user/alice/Documents` or `/user/alice/Desktop`). */
  path: string;
  /** Canonical OS path shown in the address bar. */
  uri: string;
  name: string;
  directory: boolean;
  writable: boolean;
  /** Personal-store id of the target when the area is home. */
  id: string | null;
  /** Personal-store trail from the home root to the target, when available. */
  trail: readonly PathTrailEntry[] | null;
}

export type PathResolutionReason = "invalid" | "denied" | "missing" | "unavailable";

export class PathResolutionError extends Error {
  readonly reason: PathResolutionReason;

  constructor(reason: PathResolutionReason) {
    super(reason);
    this.name = "PathResolutionError";
    this.reason = reason;
  }
}

/**
 * Asks the service to resolve a canonical OS path. The service applies the
 * same area gates as browsing (root, users and home always; apps and system
 * in advanced mode), so the client never decides whether a path is reachable.
 */
export async function resolveRumahlPath(
  request: ShellRequest,
  path: RumahlPath,
  device: string,
  signal: AbortSignal,
): Promise<ResolvedRumahlPath> {
  const query = new URLSearchParams({ path: path.canonical, device });
  const response = await request(`/api/v1/shell/fs/resolve?${query.toString()}`, {
    cache: "no-store",
    credentials: "same-origin",
    headers: { Accept: "application/json" },
    signal,
  });
  if (!response.ok) {
    throw new PathResolutionError(
      response.status === 400 ? "invalid" : response.status === 403 ? "denied" : response.status === 404 ? "missing" : "unavailable",
    );
  }
  const value = record(await response.json());
  if (value.fsVersion !== 1 ||
      (value.area !== "root" && value.area !== "users" && value.area !== "home" && value.area !== "apps" && value.area !== "system" && value.area !== "shared" && value.area !== "desktop") ||
      typeof value.path !== "string" || value.path.length > 4096 ||
      typeof value.uri !== "string" || value.uri.length > 4096 ||
      typeof value.relative !== "string" || value.relative.length > 4096 ||
      typeof value.name !== "string" || value.name.length > 255 ||
      typeof value.directory !== "boolean" ||
      typeof value.writable !== "boolean" ||
      (value.id !== null && (typeof value.id !== "string" || value.id.length > 255)) ||
      !validTrail(value.trail))
    throw new PathResolutionError("unavailable");
  return {
    canonical: value.uri,
    area: value.area,
    relative: value.relative,
    internal: false,
    path: value.path,
    uri: value.uri,
    name: value.name,
    directory: value.directory,
    writable: value.writable,
    id: value.id,
    trail: value.trail,
  };
}

function validTrail(value: unknown): value is readonly PathTrailEntry[] | null {
  if (value === null) return true;
  if (!Array.isArray(value) || value.length > 256) return false;
  return value.every((entry) => {
    if (typeof entry !== "object" || !entry || Array.isArray(entry)) return false;
    const candidate = entry as Record<string, unknown>;
    return typeof candidate.id === "string" && candidate.id.length > 0 && candidate.id.length <= 255 &&
      typeof candidate.name === "string" && candidate.name.length <= 255 &&
      typeof candidate.directory === "boolean";
  });
}
