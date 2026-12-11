import type { ShellRequest } from "../snapshot-client";
import { useCallback, useEffect, useMemo, useState } from "react";

export interface StoreSource {
  /** Stable identity: the canonical index URL. */
  id: string;
  name: string;
  url: string;
  enabled: boolean;
}

export const OFFICIAL_STORE_HOST = "store.rumahl.com";
/** Canonical index of the official store. */
export const OFFICIAL_STORE_INDEX_URL = `https://${OFFICIAL_STORE_HOST}/api/catalog`;

export type StoreSourceKind = "official" | "community";

/**
 * The official store is identified by the canonical HTTPS host in the source
 * URL, never by a display name or by metadata from the index.
 */
export function storeSourceKind(source: Pick<StoreSource, "url"> | string | null | undefined): StoreSourceKind {
  const raw = typeof source === "string" ? source : source?.url;
  if (!raw) return "community";
  try {
    const url = new URL(raw);
    if (url.protocol !== "https:" || url.port || url.username || url.password) return "community";
    return url.hostname.replace(/\.$/, "").toLocaleLowerCase() === OFFICIAL_STORE_HOST ? "official" : "community";
  } catch {
    return "community";
  }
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

function parseSources(value: unknown): StoreSource[] {
  if (!Array.isArray(value)) return [];
  const sources: StoreSource[] = [];
  for (const item of value.slice(0, MAX_SOURCES)) {
    if (!item || typeof item !== "object") continue;
    const record = item as Record<string, unknown>;
    if (typeof record.url !== "string" || typeof record.name !== "string" || typeof record.enabled !== "boolean") continue;
    try {
      const url = normalizeSourceUrl(record.url);
      sources.push({ id: url, name: normalizeName(record.name, url), url, enabled: record.enabled });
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
    const url = normalizeSourceUrl(rawUrl);
    const current = read();
    if (current.some((source) => source.url === url)) throw new Error("source already exists");
    if (current.length >= MAX_SOURCES) throw new Error("too many sources");
    const next = [...current, { id: url, name: normalizeName(name, url), url, enabled: true }];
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

export interface StoreAppRelease {
  version: string;
  releaseNotes: string;
  publishedAt?: string;
  packageUrl?: string;
  releaseNotesUrl?: string;
  signed?: boolean;
  security?: StoreAppSecurity;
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
}

export interface StoreThemeEntry {
  sourceId: string;
  sourceName: string;
  id: string;
  title: string;
  summary: string;
  modes: readonly string[];
  categories: readonly string[];
  iconUrl: string | null;
  screenshots: readonly string[];
  featured: boolean;
}

export interface StoreEditorialCollection {
  id: string;
  title: string;
  summary: string;
  category: string;
  image: string | null;
}

export interface StoreEditorialFeature {
  eyebrow: string;
  title: string;
  summary: string;
  cta: string;
  target: string;
  appIds: readonly string[];
}

export interface StoreEditorial {
  featured: readonly string[];
  popular: readonly string[];
  recent: readonly string[];
  feature: StoreEditorialFeature | null;
  collections: readonly StoreEditorialCollection[];
}

export interface ParsedStoreIndex {
  name: string;
  apps: StoreAppEntry[];
  themes: StoreThemeEntry[];
  editorial: StoreEditorial | null;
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

function optionalText(value: unknown, max: number): string {
  return typeof value === "string" ? value.trim().slice(0, max) : "";
}

/** An external project link. Only HTTPS, without credentials or fragments. */
function optionalLink(value: unknown): string {
  if (typeof value !== "string" || !value.trim() || value.length > 2048) return "";
  try {
    const url = new URL(value);
    if (url.protocol !== "https:" || url.username || url.password || url.hash) return "";
    return url.href;
  } catch {
    return "";
  }
}

function optionalNames(value: unknown, limit: number, max: number): string[] {
  if (!Array.isArray(value)) return [];
  const names: string[] = [];
  for (const item of value.slice(0, limit)) {
    if (typeof item !== "string") continue;
    const name = item.trim().slice(0, max);
    if (name && !names.includes(name)) names.push(name);
  }
  return names;
}

function optionalIds(value: unknown, known: ReadonlySet<string>, limit: number): string[] {
  if (!Array.isArray(value)) return [];
  const ids: string[] = [];
  for (const item of value.slice(0, limit)) {
    if (typeof item !== "string") continue;
    const id = item.trim().slice(0, 255);
    if (known.has(id) && !ids.includes(id)) ids.push(id);
  }
  return ids;
}

function parseThemes(value: unknown, source: StoreSource): StoreThemeEntry[] {
  if (!Array.isArray(value)) return [];
  const themes: StoreThemeEntry[] = [];
  const seen = new Set<string>();
  for (const item of value.slice(0, 64)) {
    if (!item || typeof item !== "object" || Array.isArray(item)) continue;
    const theme = item as Record<string, unknown>;
    const id = optionalText(theme.id, 255);
    const title = optionalText(theme.title, 256);
    if (!id || !title || seen.has(id)) continue;
    seen.add(id);
    themes.push({
      sourceId: source.id,
      sourceName: source.name,
      id,
      title,
      summary: optionalText(theme.summary, 600),
      modes: optionalNames(theme.modes, 4, 24),
      categories: optionalNames(theme.categories, 6, 48),
      iconUrl: mediaUrl(theme.iconUrl, source.url),
      screenshots: Array.isArray(theme.screenshots)
        ? theme.screenshots.slice(0, 6).map((entry) => mediaUrl(entry, source.url)).filter((entry): entry is string => entry !== null)
        : [],
      featured: theme.featured === true
    });
  }
  return themes;
}

function parseEditorial(value: unknown, source: StoreSource, known: ReadonlySet<string>): StoreEditorial | null {
  if (!value || typeof value !== "object" || Array.isArray(value)) return null;
  const raw = value as Record<string, unknown>;
  const collections: StoreEditorialCollection[] = [];
  if (Array.isArray(raw.collections)) {
    for (const item of raw.collections.slice(0, 6)) {
      if (!item || typeof item !== "object" || Array.isArray(item)) continue;
      const collection = item as Record<string, unknown>;
      const id = optionalText(collection.id, 64);
      const title = optionalText(collection.title, 120);
      if (!id || !title) continue;
      collections.push({
        id,
        title,
        summary: optionalText(collection.summary, 600),
        category: optionalText(collection.category, 48),
        image: mediaUrl(collection.image, source.url)
      });
    }
  }
  let feature: StoreEditorialFeature | null = null;
  if (raw.feature && typeof raw.feature === "object" && !Array.isArray(raw.feature)) {
    const entry = raw.feature as Record<string, unknown>;
    const title = optionalText(entry.title, 120);
    const summary = optionalText(entry.summary, 600);
    if (title && summary) {
      feature = {
        eyebrow: optionalText(entry.eyebrow, 48) || "Editorial",
        title,
        summary,
        cta: optionalText(entry.cta, 64) || "Browse apps",
        target: optionalText(entry.target, 48) || "All Apps",
        appIds: optionalIds(entry.appIds, known, 8)
      };
    }
  }
  const featured = optionalIds(raw.featured, known, 24);
  const popular = optionalIds(raw.popular, known, 24);
  const recent = optionalIds(raw.recent, known, 24);
  if (!feature && !featured.length && !popular.length && !recent.length && !collections.length) return null;
  return {featured, popular, recent, feature, collections};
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
      ...(line ? {line} : {}),
      ...(channel ? {channel} : {}),
    });
  };
  if (Array.isArray(app.versionHistory)) app.versionHistory.slice(0, 256).forEach(add);
  if (!seen.has(current.version)) releases.unshift(current);
  return releases;
}

let directStoreImages = false;

/** Demo-only: the static build has no store image bridge, so use the source URL directly. */
export function setStoreImageDemoMode(enabled: boolean): void {
  directStoreImages = enabled;
}

export function storeImageUrl(url: string): string {
  return directStoreImages ? url : `/api/v1/shell/store/image?url=${encodeURIComponent(url)}`;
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
    const searchTags = Array.isArray(app.searchTags)
      ? Array.from(new Set(app.searchTags
          .filter((value): value is string => typeof value === "string")
          .map((value) => value.trim())
          .filter((value) => value.length > 0 && value.length <= 48)))
          .slice(0, 16)
      : [];
    const version = text(app.version, 128);
    const releaseNotes = typeof app.releaseNotes === "string" ? app.releaseNotes.slice(0, 6000).trim() : "";
    const signed = app.signed === true;
    const history = versionHistory(app, source, {
      version,
      releaseNotes,
      packageUrl: packageUrl.href,
      signed,
    });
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
      developer: optionalText(app.developer, 256),
      developerVerified: app.developerVerified === true,
      submittedBy: optionalText(app.submittedBy, 64),
      packageUrl: packageUrl.href,
      sourceUrl: optionalLink(app.sourceUrl),
      runtime: optionalText(app.runtime, 32),
      lifecycle: optionalText(app.lifecycle, 32),
      screenshotAspect: app.screenshotAspect === "portrait" ? "portrait" : app.screenshotAspect === "landscape" ? "landscape" : undefined,
      signed,
      versionHistory: history,
      releaseLines: releaseLines(app, source),
      categories: categories(app),
      searchTags,
      iconUrl: mediaUrl(app.iconUrl, source.url),
      screenshots,
      rating,
      downloads,
      featured: app.featured === true,
      permissions
    };
  });
  const known = new Set(apps.map((entry) => entry.id));
  return {
    name,
    apps,
    themes: parseThemes(record.themes, source),
    editorial: parseEditorial(record.editorial, source, known)
  };
}

export interface StorePackageFile {
  path: string;
  content: string;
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

export async function fetchStoreDocument(request: ShellRequest, url: string, signal: AbortSignal, maximum = 2 * 1024 * 1024): Promise<unknown> {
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
  if (!response.ok) throw new Error("store source unavailable");
  if (body.length > maximum) throw new Error("store response too large");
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

export async function fetchStoreIndex(request: ShellRequest, source: StoreSource, signal: AbortSignal): Promise<ParsedStoreIndex> {
  return parseStoreIndex(await fetchStoreDocument(request, source.url, signal), source);
}

export async function fetchStorePackage(request: ShellRequest, entry: StoreAppEntry, signal: AbortSignal): Promise<StorePackageFile[]> {
  return parseStorePackage(await fetchStoreDocument(request, entry.packageUrl, signal, 44 * 1024 * 1024));
}
