import type { ShellRequest } from "../snapshot-client";
import { useCallback, useEffect, useMemo, useState } from "react";

export interface StoreSource {
  /** Stable identity: the canonical index URL. */
  id: string;
  /** "github" sources derive their index URL from a repository spec. */
  kind: "website" | "github";
  name: string;
  url: string;
  enabled: boolean;
}

const STORAGE_KEY = "rumahl.store.sources.v1";
const STORE_CHANGED = "rumahl:store-sources";
const MAX_SOURCES = 16;

function normalizeSourceUrl(value: string): string {
  let url: URL;
  try { url = new URL(value.trim()); } catch { throw new Error("invalid source URL"); }
  if (url.protocol !== "https:" || !url.hostname || url.username || url.password || url.hash)
    throw new Error("source URL must be HTTPS without credentials or fragments");
  if (url.href.length > 2048) throw new Error("source URL is too long");
  return url.href;
}

function normalizeName(value: string, url: string): string {
  const name = value.trim();
  if (name.length > 64) throw new Error("source name is too long");
  return name || new URL(url).hostname;
}

const DEFAULT_GITHUB_RAW_BASE = "https://raw.githubusercontent.com";
const GITHUB_OWNER = /^[A-Za-z0-9](?:[A-Za-z0-9_.-]{0,62})$/;
const GITHUB_REPO = /^[A-Za-z0-9_.-]{1,100}$/;
const GITHUB_REF = /^[A-Za-z0-9._-]{1,100}$/;

/** Raw host for GitHub sources. A developer shell may set
 * `globalThis.__RUMAHL_GITHUB_RAW_BASE__` (HTTPS) to point the resolution at a
 * local example-store mirror instead of raw.githubusercontent.com. */
function githubRawBase(): string {
  const override = (globalThis as { __RUMAHL_GITHUB_RAW_BASE__?: unknown }).__RUMAHL_GITHUB_RAW_BASE__;
  if (typeof override === "string" && override.trim()) {
    try {
      const url = new URL(override.trim());
      if (url.protocol === "https:" && !url.username && !url.password && !url.search && !url.hash)
        return url.href.replace(/\/+$/, "");
    } catch { /* fall back to the public host */ }
  }
  return DEFAULT_GITHUB_RAW_BASE;
}

export interface GithubSourceSpec {
  owner: string;
  repo: string;
  /** Branch or tag; path separators are not supported in refs here. */
  ref: string;
  /** Optional directory inside the repository that holds the store. */
  path: string;
  /** Derived raw index URL (`<dir>/store.json`). */
  indexUrl: string;
}

/** Accepts `github:owner/repo[@ref][/path]` and
 * `https://github.com/owner/repo[/tree/ref/path]`. */
export function parseGithubSource(input: string): GithubSourceSpec | null {
  const value = input.trim();
  let owner: string;
  let repo: string;
  let ref = "main";
  let path = "";
  if (value.startsWith("github:")) {
    let spec = value.slice("github:".length).replace(/^\/+|\/+$/g, "");
    const at = spec.indexOf("@");
    if (at >= 0) {
      const refAndPath = spec.slice(at + 1).split("/");
      ref = refAndPath[0] ?? "";
      path = refAndPath.slice(1).join("/");
      spec = spec.slice(0, at);
    }
    const segments = spec.split("/");
    if (segments.length < 2) return null;
    owner = segments[0] ?? "";
    repo = (segments[1] ?? "").replace(/\.git$/, "");
    if (segments.length > 2) path = segments.slice(2).join("/");
  } else if (/^https?:\/\//i.test(value)) {
    let url: URL;
    try { url = new URL(value); } catch { return null; }
    if (url.protocol !== "https:" || !["github.com", "www.github.com"].includes(url.hostname)) return null;
    const segments = url.pathname.split("/").filter(Boolean);
    if (segments.length < 2) return null;
    owner = segments[0] ?? "";
    repo = (segments[1] ?? "").replace(/\.git$/, "");
    const tree = segments[2];
    if (tree === "tree" && segments[3]) {
      ref = segments[3];
      path = segments.slice(4).join("/");
    } else if (segments.length > 2) {
      path = segments.slice(2).join("/");
    }
  } else {
    return null;
  }
  if (!GITHUB_OWNER.test(owner) || !GITHUB_REPO.test(repo) || !GITHUB_REF.test(ref)) return null;
  if (path.split("/").some((segment) => segment === "." || segment === "..")) return null;
  path = path.replace(/^\/+|\/+$/g, "");
  const segments = [owner, repo, ref, ...path.split("/").filter(Boolean), "store.json"];
  const indexUrl = `${githubRawBase()}/${segments.map((segment) => encodeURIComponent(segment)).join("/")}`;
  return { owner, repo, ref, path, indexUrl };
}

function defaultSourceName(url: string, github: GithubSourceSpec | null): string {
  return github ? `${github.owner}/${github.repo}` : new URL(url).hostname;
}

function parseSources(value: unknown): StoreSource[] {
  if (!Array.isArray(value)) return [];
  const sources: StoreSource[] = [];
  for (const item of value.slice(0, MAX_SOURCES)) {
    if (!item || typeof item !== "object") continue;
    const record = item as Record<string, unknown>;
    if (typeof record.url !== "string" || typeof record.name !== "string" || typeof record.enabled !== "boolean") continue;
    try {
      const url = normalizeSourceUrl(record.url);
      const kind = record.kind === "github" ? "github" as const : "website" as const;
      sources.push({ id: url, kind, name: normalizeName(record.name, url), url, enabled: record.enabled });
    } catch { /* ignore invalid persisted entries */ }
  }
  return sources;
}

function read(): StoreSource[] {
  if (typeof localStorage === "undefined") return [];
  try { return parseSources(JSON.parse(localStorage.getItem(STORAGE_KEY) ?? "[]")); } catch { return []; }
}

function write(sources: StoreSource[]): void {
  try { localStorage.setItem(STORAGE_KEY, JSON.stringify(sources)); } catch { /* private mode */ }
  if (typeof window !== "undefined") window.dispatchEvent(new Event(STORE_CHANGED));
}

export function useStoreSources() {
  const [sources, setSources] = useState<StoreSource[]>(read);
  useEffect(() => {
    const sync = () => setSources(read());
    window.addEventListener(STORE_CHANGED, sync);
    window.addEventListener("storage", sync);
    return () => { window.removeEventListener(STORE_CHANGED, sync); window.removeEventListener("storage", sync); };
  }, []);
  const add = useCallback((name: string, rawUrl: string) => {
    const github = parseGithubSource(rawUrl);
    const url = github ? normalizeSourceUrl(github.indexUrl) : normalizeSourceUrl(rawUrl);
    const kind = github ? "github" as const : "website" as const;
    const trimmed = name.trim();
    if (trimmed.length > 64) throw new Error("source name is too long");
    const current = read();
    if (current.some((source) => source.url === url)) throw new Error("source already exists");
    if (current.length >= MAX_SOURCES) throw new Error("too many sources");
    const next: StoreSource[] = [...current, {
      id: url,
      kind,
      name: trimmed || defaultSourceName(url, github),
      url,
      enabled: true
    }];
    write(next);
    setSources(next);
    return next.at(-1)!;
  }, []);
  const remove = useCallback((id: string) => {
    const next = read().filter((source) => source.id !== id);
    write(next);
    setSources(next);
  }, []);
  const setEnabled = useCallback((id: string, enabled: boolean) => {
    const next = read().map((source) => source.id === id ? { ...source, enabled } : source);
    write(next);
    setSources(next);
  }, []);
  return useMemo(() => ({ sources, add, remove, setEnabled }), [sources, add, remove, setEnabled]);
}

export interface StoreAppSecurity {
  advisory?: string;
  severity?: "critical" | "high" | "medium" | "low";
  summary?: string;
}

export interface StoreAppAdvisory {
  id: string;
  severity?: "critical" | "high" | "medium" | "low";
  summary?: string;
  url?: string;
  fixed?: string;
}

export interface StoreAppRelease {
  version: string;
  releaseNotes: string;
  publishedAt?: string;
  packageUrl?: string;
  releaseNotesUrl?: string;
  signed?: boolean;
  security?: StoreAppSecurity;
  vulnerable?: boolean;
  advisories?: StoreAppAdvisory[];
  line?: string;
  channel?: string;
}

export interface StoreAppLine {
  id: string;
  label: string;
  channel: string;
  version: string;
  status: "active" | "lts" | "deprecated" | "eol";
  maintained?: boolean;
  recommended?: boolean;
  until?: string;
  publishedAt?: string;
  packageUrl?: string;
  security?: StoreAppSecurity;
}

export interface StoreAppEntry {
  sourceId: string;
  sourceName: string;
  id: string;
  title: string;
  version: string;
  summary: string;
  description?: string;
  releaseNotes?: string;
  publisher: string;
  developer?: string;
  developerVerified?: boolean;
  submittedBy?: string;
  packageUrl: string;
  sourceUrl?: string;
  runtime?: string;
  lifecycle?: string;
  screenshotAspect?: "portrait" | "landscape" | undefined;
  signed?: boolean;
  versionHistory: readonly StoreAppRelease[];
  releaseLines: readonly StoreAppLine[];
  categories: readonly string[];
  searchTags: readonly string[];
  iconUrl: string | null;
  screenshots: readonly string[];
  rating: number | null;
  downloads: number | null;
  featured: boolean;
  /** Human-readable permissions declared by the source metadata. */
  permissions: readonly string[];
  /** Source metadata asks for broad/full system access; show a liability notice. */
  fullAccess: boolean;
  /** Split catalog: immutable detail file with version history and advisories. */
  detailUrl?: string;
  detailSha256?: string;
  detailBytes?: number;
}

export interface ParsedStoreIndex {
  name: string;
  apps: StoreAppEntry[];
}

const APP_ID = /^[A-Za-z0-9][A-Za-z0-9._-]{0,254}$/;
const MAX_MEDIA_URL = 2048;

function text(value: unknown, max: number): string {
  if (typeof value !== "string" || !value.trim() || value.length > max) throw new Error("invalid store text");
  return value.trim();
}

/** Media must use the same HTTPS origin as the index so the trusted source
 * connection and the store certificate policy also cover images. */
function mediaUrl(value: unknown, base: string): string | null {
  if (typeof value !== "string" || !value.trim() || value.length > MAX_MEDIA_URL) return null;
  try {
    const url = new URL(value, base);
    const source = new URL(base);
    if (url.protocol !== "https:" || url.origin !== source.origin || url.username || url.password || url.hash) return null;
    return url.href;
  } catch {
    return null;
  }
}

function categories(app: Record<string, unknown>): string[] {
  const result: string[] = [];
  const add = (value: unknown) => {
    if (typeof value !== "string") return;
    const name = value.trim();
    if (!name || name.length > 48 || result.length >= 6 || result.includes(name)) return;
    result.push(name);
  };
  add(app.category);
  if (Array.isArray(app.categories)) app.categories.slice(0, 6).forEach(add);
  return result;
}

function optionalText(value: unknown, max: number): string {
  return typeof value === "string" ? value.trim().slice(0, max) : "";
}

function storePackageUrl(value: unknown, base: string): string | undefined {
  if (typeof value !== "string" || !value.trim() || value.length > 2048) return undefined;
  try {
    const url = new URL(value, base);
    if (url.protocol !== "https:" || url.username || url.password || url.hash) return undefined;
    return url.href;
  } catch {
    return undefined;
  }
}

function security(value: unknown): StoreAppSecurity | undefined {
  if (!value || typeof value !== "object" || Array.isArray(value)) return undefined;
  const entry = value as Record<string, unknown>;
  const advisory = optionalText(entry.advisory, 128);
  const severity = optionalText(entry.severity, 16).toLowerCase();
  const summary = optionalText(entry.summary, 500);
  const safeSeverity = severity === "critical" || severity === "high" || severity === "medium" || severity === "low"
    ? severity
    : undefined;
  if (!advisory && !safeSeverity && !summary) return undefined;
  return {
    ...(advisory ? {advisory} : {}),
    ...(safeSeverity ? {severity: safeSeverity} : {}),
    ...(summary ? {summary} : {}),
  };
}

function releaseLines(app: Record<string, unknown>, source: StoreSource): StoreAppLine[] {
  if (!Array.isArray(app.releaseLines)) return [];
  const lines: StoreAppLine[] = [];
  const seen = new Set<string>();
  for (const value of app.releaseLines.slice(0, 16)) {
    if (!value || typeof value !== "object" || Array.isArray(value)) continue;
    const entry = value as Record<string, unknown>;
    const id = optionalText(entry.id, 64);
    const version = optionalText(entry.version, 128);
    const channel = optionalText(entry.channel, 32) || "stable";
    if (!/^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$/.test(id) || !version) continue;
    const key = `${id}:${channel}`;
    if (seen.has(key)) continue;
    seen.add(key);
    const status = optionalText(entry.status, 16).toLowerCase();
    const until = optionalText(entry.until, 10);
    const publishedAt = optionalText(entry.publishedAt, 10);
    const linePackageUrl = storePackageUrl(entry.packageUrl, source.url);
    const lineSecurity = security(entry.security);
    lines.push({
      id,
      label: optionalText(entry.label, 64) || id,
      channel,
      version,
      status: status === "lts" || status === "deprecated" || status === "eol" ? status : "active",
      ...(entry.maintained === true || entry.maintained === false ? {maintained: entry.maintained} : {}),
      ...(entry.recommended === true ? {recommended: true} : {}),
      ...(/^\d{4}-\d{2}-\d{2}$/.test(until) ? {until} : {}),
      ...(/^\d{4}-\d{2}-\d{2}$/.test(publishedAt) ? {publishedAt} : {}),
      ...(linePackageUrl ? {packageUrl: linePackageUrl} : {}),
      ...(lineSecurity ? {security: lineSecurity} : {}),
    });
  }
  return lines;
}

function advisories(value: unknown): StoreAppAdvisory[] {
  if (!Array.isArray(value)) return [];
  const result: StoreAppAdvisory[] = [];
  const seen = new Set<string>();
  for (const item of value.slice(0, 128)) {
    if (!item || typeof item !== "object" || Array.isArray(item)) continue;
    const entry = item as Record<string, unknown>;
    const id = optionalText(entry.id, 128);
    if (!id || seen.has(id)) continue;
    seen.add(id);
    const severity = optionalText(entry.severity, 16).toLowerCase();
    const safeSeverity = severity === "critical" || severity === "high" || severity === "medium" || severity === "low"
      ? severity
      : undefined;
    const summary = optionalText(entry.summary, 500);
    const url = storePackageUrl(entry.url, "https://store.rumahl.com/");
    const fixed = optionalText(entry.fixed, 64);
    result.push({
      id,
      ...(safeSeverity ? {severity: safeSeverity} : {}),
      ...(summary ? {summary} : {}),
      ...(url ? {url} : {}),
      ...(fixed ? {fixed} : {}),
    });
  }
  return result;
}

function versionHistory(app: Record<string, unknown>, source: StoreSource, current: StoreAppRelease): StoreAppRelease[] {
  const releases: StoreAppRelease[] = [];
  const seen = new Set<string>();
  const add = (value: unknown) => {
    if (!value || typeof value !== "object" || Array.isArray(value)) return;
    const entry = value as Record<string, unknown>;
    if (typeof entry.version !== "string" || !entry.version.trim() || entry.version.length > 128 || seen.has(entry.version.trim())) return;
    const version = entry.version.trim();
    const packageUrl = storePackageUrl(entry.packageUrl, source.url);
    const releaseNotesUrl = storePackageUrl(entry.releaseNotesUrl, source.url);
    const publishedAt = typeof entry.publishedAt === "string" && /^\d{4}-\d{2}-\d{2}$/.test(entry.publishedAt)
      && !Number.isNaN(Date.parse(entry.publishedAt)) ? entry.publishedAt : undefined;
    const entrySecurity = security(entry.security);
    const entryAdvisories = advisories(entry.advisories);
    const vulnerable = entry.vulnerable === true || entryAdvisories.length > 0;
    const line = optionalText(entry.line, 64);
    const channel = optionalText(entry.channel, 32);
    seen.add(version);
    releases.push({
      version,
      releaseNotes: typeof entry.releaseNotes === "string" ? entry.releaseNotes.slice(0, 6000) : "",
      ...(packageUrl ? {packageUrl} : {}),
      ...(releaseNotesUrl ? {releaseNotesUrl} : {}),
      ...(publishedAt ? {publishedAt} : {}),
      ...(entry.signed === true || entry.signed === false ? {signed: entry.signed} : {}),
      ...(entrySecurity ? {security: entrySecurity} : {}),
      ...(vulnerable ? {vulnerable: true} : {}),
      ...(entryAdvisories.length ? {advisories: entryAdvisories} : {}),
      ...(line ? {line} : {}),
      ...(channel ? {channel} : {}),
    });
  };
  if (Array.isArray(app.versionHistory)) app.versionHistory.slice(0, 256).forEach(add);
  if (!seen.has(current.version)) releases.unshift(current);
  return releases;
}

function searchTagList(app: Record<string, unknown>): string[] {
  if (!Array.isArray(app.searchTags)) return [];
  return Array.from(new Set(app.searchTags
    .filter((value): value is string => typeof value === "string")
    .map((value) => value.trim())
    .filter((value) => value.length > 0 && value.length <= 48)))
    .slice(0, 16);
}

export function storeImageUrl(url: string): string {
  return `/api/v1/shell/store/image?url=${encodeURIComponent(url)}`;
}

export function parseStoreIndex(value: unknown, source: StoreSource): ParsedStoreIndex {
  if (!value || typeof value !== "object" || Array.isArray(value)) throw new Error("invalid store index");
  const record = value as Record<string, unknown>;
  if (record.storeVersion !== 1 || !Array.isArray(record.apps) || record.apps.length > 256)
    throw new Error("invalid store index");
  const name = text(record.name, 96);
  const seen = new Set<string>();
  const apps = record.apps.map((item): StoreAppEntry => {
    if (!item || typeof item !== "object" || Array.isArray(item)) throw new Error("invalid store app");
    const app = item as Record<string, unknown>;
    const id = text(app.id, 255);
    if (!APP_ID.test(id) || seen.has(id)) throw new Error("invalid store app id");
    seen.add(id);
    const rawPackage = text(app.packageUrl, 2048);
    let packageUrl: URL;
    try { packageUrl = new URL(rawPackage, source.url); } catch { throw new Error("invalid package URL"); }
    if (packageUrl.protocol !== "https:" || packageUrl.username || packageUrl.password || packageUrl.hash)
      throw new Error("invalid package URL");
    const screenshots = Array.isArray(app.screenshots)
      ? app.screenshots.slice(0, 6).map((value) => mediaUrl(value, source.url)).filter((value): value is string => value !== null)
      : [];
    const rating = typeof app.rating === "number" && Number.isFinite(app.rating) && app.rating >= 0 && app.rating <= 5
      ? Math.round(app.rating * 10) / 10
      : null;
    const downloads = typeof app.downloads === "number" && Number.isSafeInteger(app.downloads) && app.downloads >= 0
      ? app.downloads
      : null;
    const permissions = Array.isArray(app.permissions)
      ? Array.from(new Set(app.permissions
          .filter((value): value is string => typeof value === "string")
          .map((value) => value.trim())
          .filter((value) => value.length > 0 && value.length <= 120)))
          .slice(0, 16)
      : [];
    const version = text(app.version, 128);
    const releaseNotes = typeof app.releaseNotes === "string" ? app.releaseNotes.slice(0, 6000).trim() : "";
    const signed = app.signed === true;
    const detailUrl = storePackageUrl(app.detailUrl, source.url);
    const detailSha256 = typeof app.detailSha256 === "string" && /^[0-9a-f]{64}$/.test(app.detailSha256)
      ? app.detailSha256
      : undefined;
    const detailBytes = typeof app.detailBytes === "number" && Number.isSafeInteger(app.detailBytes) && app.detailBytes > 0
      ? app.detailBytes
      : undefined;
    return {
      sourceId: source.id,
      sourceName: source.name,
      id,
      title: text(app.title, 256),
      version,
      summary: typeof app.summary === "string" ? app.summary.slice(0, 600) : "",
      description: typeof app.description === "string" ? app.description.slice(0, 12000).trim() : "",
      releaseNotes,
      publisher: typeof app.publisher === "string" ? app.publisher.slice(0, 256) : "",
      ...(optionalText(app.developer, 256) ? {developer: optionalText(app.developer, 256)} : {}),
      ...(app.developerVerified === true ? {developerVerified: true} : {}),
      ...(optionalText(app.submittedBy, 64) ? {submittedBy: optionalText(app.submittedBy, 64)} : {}),
      packageUrl: packageUrl.href,
      ...(storePackageUrl(app.sourceUrl, source.url) ? {sourceUrl: storePackageUrl(app.sourceUrl, source.url)!} : {}),
      ...(optionalText(app.runtime, 32) ? {runtime: optionalText(app.runtime, 32)} : {}),
      ...(optionalText(app.lifecycle, 32) ? {lifecycle: optionalText(app.lifecycle, 32)} : {}),
      ...(app.screenshotAspect === "portrait" || app.screenshotAspect === "landscape"
        ? {screenshotAspect: app.screenshotAspect}
        : {}),
      signed,
      versionHistory: versionHistory(app, source, {version, releaseNotes, packageUrl: packageUrl.href, signed}),
      releaseLines: releaseLines(app, source),
      categories: categories(app),
      searchTags: searchTagList(app),
      iconUrl: mediaUrl(app.iconUrl, source.url),
      screenshots,
      rating,
      downloads,
      featured: app.featured === true,
      permissions,
      fullAccess: app.fullAccess === true,
      ...(detailUrl && detailSha256 && detailBytes ? {detailUrl, detailSha256, detailBytes} : {})
    };
  });
  return { name, apps };
}

export interface StorePackageFile {
  path: string;
  content: string;
}

/** The source returned 404; a GitHub source falls back to a single app. */
export class StoreSourceNotFoundError extends Error {
  constructor(message = "store source not found") {
    super(message);
    this.name = "StoreSourceNotFoundError";
  }
}

export class UntrustedCertificateError extends Error {
  readonly host: string;
  readonly fingerprint: string;
  constructor(host: string, fingerprint: string) {
    super("store certificate is not trusted");
    this.name = "UntrustedCertificateError";
    this.host = host;
    this.fingerprint = fingerprint;
  }
}

export function formatCertificateFingerprint(value: string): string {
  return value.toUpperCase().match(/.{1,2}/g)?.join(":") ?? value.toUpperCase();
}

export function parseStorePackage(value: unknown): StorePackageFile[] {
  if (!value || typeof value !== "object" || Array.isArray(value)) throw new Error("invalid store package");
  const record = value as Record<string, unknown>;
  if (record.packageVersion !== 1 || !Array.isArray(record.files) || record.files.length === 0 || record.files.length > 2048)
    throw new Error("invalid store package");
  const seen = new Set<string>();
  return record.files.map((item): StorePackageFile => {
    if (!item || typeof item !== "object" || Array.isArray(item)) throw new Error("invalid store package file");
    const file = item as Record<string, unknown>;
    if (typeof file.path !== "string" || !file.path || file.path.length > 1024 ||
        file.path.split("/").some((segment) => !segment || segment === "." || segment === "..") ||
        seen.has(file.path)) throw new Error("invalid store package path");
    if (typeof file.content !== "string" || file.content.length > 44 * 1024 * 1024 ||
        !/^[A-Za-z0-9+/]*={0,2}$/.test(file.content)) throw new Error("invalid store package content");
    seen.add(file.path);
    return { path: file.path, content: file.content };
  });
}

export async function fetchStoreDocument(request: ShellRequest, url: string, signal: AbortSignal, maximum = 4 * 1024 * 1024, expectedSha256 = ""): Promise<unknown> {
  const response = await request(`/api/v1/shell/store/fetch?url=${encodeURIComponent(url)}`, {
    cache: "no-store",
    credentials: "same-origin",
    headers: { Accept: "application/json" },
    signal
  });
  const body = await response.text();
  if (response.status === 428) {
    try {
      const value = JSON.parse(body) as Record<string, unknown>;
      if (value.storeError === "untrusted-certificate" &&
          typeof value.host === "string" && value.host.length > 0 && value.host.length <= 253 &&
          typeof value.fingerprint === "string" && /^[0-9a-f]{64}$/.test(value.fingerprint)) {
        throw new UntrustedCertificateError(value.host, value.fingerprint);
      }
    } catch (failure) {
      if (failure instanceof UntrustedCertificateError) throw failure;
    }
    throw new Error("store source unavailable");
  }
  if (response.status === 404) {
    try {
      const value = JSON.parse(body) as Record<string, unknown>;
      if (value.storeError === "not-found") throw new StoreSourceNotFoundError();
    } catch (failure) {
      if (failure instanceof StoreSourceNotFoundError) throw failure;
    }
    throw new Error("store source unavailable");
  }
  if (!response.ok) throw new Error("store source unavailable");
  if (body.length > maximum) throw new Error("store response too large");
  if (expectedSha256) {
    const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(body));
    const hex = Array.from(new Uint8Array(digest), (byte) => byte.toString(16).padStart(2, "0")).join("");
    if (hex !== expectedSha256) throw new Error("store document hash mismatch");
  }
  try { return JSON.parse(body); } catch { throw new Error("store returned invalid JSON"); }
}

export async function trustStoreCertificate(request: ShellRequest, host: string, fingerprint: string, signal: AbortSignal): Promise<void> {
  const response = await request("/api/v1/shell/store/trust", {
    method: "POST",
    cache: "no-store",
    credentials: "same-origin",
    headers: { Accept: "application/json", "Content-Type": "application/json" },
    body: JSON.stringify({ host, fingerprint }),
    signal
  });
  if (!response.ok) throw new Error("store certificate could not be trusted");
}

/** Loads the immutable per-app detail file that carries history and advisories. */
export async function fetchStoreAppDetail(request: ShellRequest, source: StoreSource, entry: StoreAppEntry, signal: AbortSignal): Promise<StoreAppEntry> {
  if (!entry.detailUrl || !entry.detailSha256) return entry;
  const value = await fetchStoreDocument(request, entry.detailUrl, signal, 8 * 1024 * 1024, entry.detailSha256);
  const detail = parseStoreIndex({storeVersion: 1, name: source.name, apps: [value]}, source).apps[0];
  if (!detail || detail.id !== entry.id) throw new Error("store detail does not match the app");
  return {...detail, detailUrl: entry.detailUrl, detailSha256: entry.detailSha256, ...(entry.detailBytes !== undefined ? {detailBytes: entry.detailBytes} : {})};
}

export async function fetchStoreIndex(request: ShellRequest, source: StoreSource, signal: AbortSignal): Promise<ParsedStoreIndex> {
  try {
    return parseStoreIndex(await fetchStoreDocument(request, source.url, signal), source);
  } catch (failure) {
    if (source.kind !== "github" || !(failure instanceof StoreSourceNotFoundError)) throw failure;
    return fetchSingleAppIndex(request, source, signal);
  }
}

/** A GitHub repository without `store.json` may be one signed app: its
 * `manifest.json` names it, `store-package.json` is the installable bundle. */
async function fetchSingleAppIndex(request: ShellRequest, source: StoreSource, signal: AbortSignal): Promise<ParsedStoreIndex> {
  const directory = source.url.slice(0, source.url.lastIndexOf("/") + 1);
  const manifest = await fetchStoreDocument(request, `${directory}manifest.json`, signal) as Record<string, unknown>;
  if (!manifest || typeof manifest !== "object" || manifest.formatVersion !== 1) throw new Error("invalid store source");
  const app = manifest.app as Record<string, unknown> | undefined;
  if (!app || typeof app !== "object") throw new Error("invalid store source");
  const id = app.appId;
  const version = app.version;
  const title = app.displayName;
  if (typeof id !== "string" || !APP_ID.test(id) ||
      typeof version !== "string" || !version.trim() ||
      typeof title !== "string" || !title.trim()) throw new Error("invalid store source");
  return {
    name: source.name,
    apps: [{
      sourceId: source.id,
      sourceName: source.name,
      id,
      title: title.trim(),
      version: version.trim(),
      summary: "",
      publisher: typeof manifest.publisherId === "string" ? manifest.publisherId.slice(0, 256) : "",
      packageUrl: `${directory}store-package.json`,
      versionHistory: [],
      releaseLines: [],
      categories: [],
      searchTags: [],
      iconUrl: null,
      screenshots: [],
      rating: null,
      downloads: null,
      featured: false,
      permissions: [],
      fullAccess: false
    }]
  };
}

export async function fetchStorePackage(request: ShellRequest, entry: StoreAppEntry, signal: AbortSignal): Promise<StorePackageFile[]> {
  return parseStorePackage(await fetchStoreDocument(request, entry.packageUrl, signal, 44 * 1024 * 1024));
}
