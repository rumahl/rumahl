import type { ShellRequest } from "../snapshot-client";
import { useCallback, useEffect, useMemo, useState } from "react";
import { useOsMode } from "../preferences/OsMode";
import { browserProfile } from "../preferences/storage";
import { useShell } from "../shell/ShellContext";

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
export const PUBLIC_STORE_URL = "https://store.rumahl.com/api/catalog";
/** Local storefront used by the developer server. */
export const DEVELOPMENT_STORE_URL = "http://localhost:3000/api/catalog";

/** True when the shell is served from this machine during development. */
export function developmentMode(): boolean {
  if (typeof window === "undefined") return false;
  const host = window.location.hostname.replace(/^\[|\]$/g, "").toLowerCase();
  return host === "localhost" || host === "127.0.0.1" || host === "::1";
}

export function insecureSourceUrl(url: string): boolean {
  try { return new URL(url).protocol === "http:"; } catch { return false; }
}

export function isDefaultStoreUrl(url: string): boolean {
  return url === PUBLIC_STORE_URL || url === DEVELOPMENT_STORE_URL;
}

function defaultStoreSource(allowInsecure: boolean): StoreSource {
  const url = developmentMode() && allowInsecure ? DEVELOPMENT_STORE_URL : PUBLIC_STORE_URL;
  return { id: url, kind: "website", name: "rumahl store", url, enabled: true };
}

function normalizeSourceUrl(value: string, allowInsecure: boolean): string {
  const trimmed = value.trim();
  if (!trimmed) throw new Error("invalid source URL");
  let raw = trimmed;
  if (!/^[a-z][a-z0-9+.-]*:\/\//i.test(raw)) {
    const host = raw.split(/[/?#]/, 1)[0] ?? "";
    const loopback = /^(localhost|127\.0\.0\.1|\[::1\])(:\d+)?$/i.test(host);
    raw = `${loopback && allowInsecure ? "http" : "https"}://${raw}`;
  }
  let url: URL;
  try { url = new URL(raw); } catch { throw new Error("invalid source URL"); }
  if (url.protocol === "http:" && !allowInsecure)
    throw new Error("HTTP store addresses are only available in the OS Developer mode");
  if ((url.protocol !== "https:" && url.protocol !== "http:") || !url.hostname || url.username || url.password || url.hash)
    throw new Error("source URL must use HTTP or HTTPS without credentials or fragments");
  if (!url.search && (url.pathname === "/" || url.pathname === "")) url.pathname = "/store.json";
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

function parseSources(value: unknown, allowInsecure: boolean): StoreSource[] {
  if (!Array.isArray(value)) return [];
  const sources: StoreSource[] = [];
  for (const item of value.slice(0, MAX_SOURCES)) {
    if (!item || typeof item !== "object") continue;
    const record = item as Record<string, unknown>;
    if (typeof record.url !== "string" || typeof record.name !== "string" || typeof record.enabled !== "boolean") continue;
    try {
      const url = normalizeSourceUrl(record.url, allowInsecure);
      const kind = record.kind === "github" ? "github" as const : "website" as const;
      sources.push({ id: url, kind, name: normalizeName(record.name, url), url, enabled: record.enabled });
    } catch { /* ignore invalid persisted entries */ }
  }
  return sources;
}

function read(allowInsecure: boolean): StoreSource[] {
  if (typeof localStorage === "undefined") return [];
  try {
    const stored = localStorage.getItem(STORAGE_KEY);
    if (stored === null) return [defaultStoreSource(allowInsecure)];
    const sources = parseSources(JSON.parse(stored), allowInsecure);
    if (!developmentMode() || !allowInsecure) return sources;
    // The local storefront replaces a stored public or old local default.
    const legacyLocal = "http://localhost:3000/store.json";
    return sources.map((source) => source.url === PUBLIC_STORE_URL || source.url === legacyLocal
      ? { ...defaultStoreSource(true), enabled: source.enabled }
      : source);
  } catch { return [defaultStoreSource(allowInsecure)]; }
}

function write(sources: StoreSource[]): void {
  try { localStorage.setItem(STORAGE_KEY, JSON.stringify(sources)); } catch { /* private mode */ }
  if (typeof window !== "undefined") window.dispatchEvent(new Event(STORE_CHANGED));
}

function parseRemoteSources(value: unknown): StoreSource[] {
  if (!value || typeof value !== "object") return [];
  const list = (value as { sources?: unknown }).sources;
  if (!Array.isArray(list)) return [];
  const parsed: StoreSource[] = [];
  for (const item of list) {
    if (!item || typeof item !== "object") continue;
    const raw = item as Record<string, unknown>;
    if (typeof raw.url !== "string" || typeof raw.name !== "string" || typeof raw.enabled !== "boolean") continue;
    if (raw.kind !== "website" && raw.kind !== "github") continue;
    parsed.push({
      id: raw.url,
      url: raw.url,
      name: raw.name.slice(0, 64),
      kind: raw.kind,
      enabled: raw.enabled
    });
  }
  return parsed;
}

function sourceListBody(sources: readonly StoreSource[]) {
  return JSON.stringify({
    sources: sources.map(({ url, name, kind, enabled }) => ({ url, name: name.slice(0, 64), kind, enabled }))
  });
}

async function saveRemoteSources(request: ShellRequest, sources: readonly StoreSource[]): Promise<StoreSource[]> {
  const response = await request(`/api/v1/shell/store/sources?device=${encodeURIComponent(browserProfile().id)}`, {
    method: "PUT",
    cache: "no-store",
    credentials: "same-origin",
    headers: { Accept: "application/json", "Content-Type": "application/json" },
    body: sourceListBody(sources)
  });
  if (!response.ok) throw new Error("store sources unavailable");
  return parseRemoteSources(await response.json());
}

/**
 * Store sources live in the OS. The local cache only keeps the last known list
 * for the first paint and for offline starts; the platform list wins.
 */
/** Development servers keep the local storefront even if the OS stored the public default. */
function normalizeDefaults(sources: StoreSource[], allowInsecure: boolean): StoreSource[] {
  if (!developmentMode() || !allowInsecure) return sources;
  return sources.map((source) =>
    source.url === PUBLIC_STORE_URL || source.url === "http://localhost:3000/store.json"
      ? { ...defaultStoreSource(true), enabled: source.enabled }
      : source
  );
}

export function useStoreSources() {
  const { mode, ready } = useOsMode();
  const allowInsecure = mode === "developer";
  const { live } = useShell();
  const [sources, setSources] = useState<StoreSource[]>(() => read(allowInsecure));

  useEffect(() => {
    const sync = () => setSources(read(allowInsecure));
    window.addEventListener(STORE_CHANGED, sync);
    window.addEventListener("storage", sync);
    return () => { window.removeEventListener(STORE_CHANGED, sync); window.removeEventListener("storage", sync); };
  }, [allowInsecure]);

  // Adopt the OS list; on first contact migrate the local one.
  useEffect(() => {
    if (!live || !ready) return;
    let cancelled = false;
    const adopt = (list: StoreSource[], request: ShellRequest) => {
      const normalized = normalizeDefaults(list, allowInsecure);
      write(normalized);
      setSources(normalized);
      if (normalized.length !== list.length
        || normalized.some((source, index) => source.url !== list[index]?.url)) {
        void saveRemoteSources(request, normalized).catch(() => { /* next start retries */ });
      }
    };
    void (async () => {
      try {
        const response = await live.request(`/api/v1/shell/store/sources?device=${encodeURIComponent(browserProfile().id)}`, {
          cache: "no-store",
          credentials: "same-origin",
          headers: { Accept: "application/json" }
        });
        if (!response.ok) return;
        const remote = parseRemoteSources(await response.json());
        if (cancelled) return;
        if (remote.length > 0) {
          adopt(remote, live.request);
          return;
        }
        const saved = await saveRemoteSources(live.request, normalizeDefaults(read(allowInsecure), allowInsecure));
        if (!cancelled) {
          write(saved);
          setSources(saved);
        }
      } catch {
        // Keep the cached list; the next start retries.
      }
    })();
    return () => { cancelled = true; };
  }, [live, allowInsecure, ready]);

  const persist = useCallback((next: StoreSource[]) => {
    write(next);
    setSources(next);
    if (!live) return;
    void saveRemoteSources(live.request, next)
      .then((saved) => { write(saved); setSources(saved); })
      .catch(() => { /* the cache keeps the change; the next save retries */ });
  }, [live]);

  const add = useCallback((name: string, rawUrl: string) => {
    const trimmedInput = rawUrl.trim();
    const candidate = /^github\.com\//i.test(trimmedInput) ? `https://${trimmedInput}` : trimmedInput;
    const github = parseGithubSource(candidate);
    const url = github ? normalizeSourceUrl(github.indexUrl, allowInsecure) : normalizeSourceUrl(rawUrl, allowInsecure);
    const kind = github ? "github" as const : "website" as const;
    const trimmed = name.trim();
    if (trimmed.length > 64) throw new Error("source name is too long");
    if (sources.some((source) => source.url === url)) throw new Error("source already exists");
    if (sources.length >= MAX_SOURCES) throw new Error("too many sources");
    const next: StoreSource[] = [...sources, {
      id: url,
      kind,
      name: trimmed || defaultSourceName(url, github),
      url,
      enabled: true
    }];
    persist(next);
    return next.at(-1)!;
  }, [sources, allowInsecure, persist]);
  const remove = useCallback((id: string) => {
    persist(sources.filter((source) => source.id !== id));
  }, [sources, persist]);
  const setEnabled = useCallback((id: string, enabled: boolean) => {
    persist(sources.map((source) => source.id === id ? { ...source, enabled } : source));
  }, [sources, persist]);
  return useMemo(() => ({ sources, add, remove, setEnabled }), [sources, add, remove, setEnabled]);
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
  developer: string;
  /** The source declares a signed package; the OS still verifies the signature. */
  signed: boolean;
  packageUrl: string;
  sourceUrl: string | null;
  categories: readonly string[];
  iconUrl: string | null;
  screenshots: readonly string[];
  rating: number | null;
  downloads: number | null;
  featured: boolean;
  /** Human-readable permissions declared by the source metadata. */
  permissions: readonly string[];
  /** Source metadata asks for broad/full system access; show a liability notice. */
  fullAccess: boolean;
  lifecycle: string;
}

export interface StoreEditorialHero {
  eyebrow: string;
  title: string;
  summary: string;
  cta: string;
  target: string;
  image: string | null;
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
  appIds: string[];
}

export interface StoreEditorial {
  hero: StoreEditorialHero;
  featured: string[];
  popular: string[];
  recent: string[];
  feature?: StoreEditorialFeature;
  collections: StoreEditorialCollection[];
}

export interface StoreThemeEntry {
  sourceId: string;
  sourceName: string;
  id: string;
  title: string;
  version: string;
  summary: string;
  description: string;
  author: string;
  modes: readonly string[];
  categories: readonly string[];
  iconUrl: string | null;
  screenshots: readonly string[];
  /** Signed theme package (theme.json or zip) published by the store. */
  packageUrl: string | null;
  featured: boolean;
}

export interface ParsedStoreIndex {
  name: string;
  apps: StoreAppEntry[];
  themes: StoreThemeEntry[];
  editorial?: StoreEditorial | undefined;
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
    if ((url.protocol !== "https:" && url.protocol !== "http:") || url.origin !== source.origin || url.username || url.password || url.hash) return null;
    return url.href;
  } catch {
    return null;
  }
}

/** Theme packages follow the app-package rule: https anywhere, http only from an http source. */
function packageSourceUrl(value: unknown, base: string): string | null {
  if (typeof value !== "string" || !value.trim() || value.length > 2048) return null;
  try {
    const url = new URL(value.trim(), base);
    const source = new URL(base);
    const allowHttp = source.protocol === "http:";
    if ((url.protocol !== "https:" && !(allowHttp && url.protocol === "http:")) || url.username || url.password || url.hash) return null;
    return url.href;
  } catch {
    return null;
  }
}

function externalUrl(value: unknown): string | null {
  if (typeof value !== "string" || !value.trim() || value.length > 2048) return null;
  try {
    const url = new URL(value.trim());
    if (url.protocol !== "https:" || url.username || url.password || url.hash) return null;
    return url.href;
  } catch {
    return null;
  }
}

function optionalText(value: unknown, max: number): string {
  return typeof value === "string" ? value.trim().slice(0, max) : "";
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
      version: optionalText(theme.version, 64),
      summary: optionalText(theme.summary, 600),
      description: optionalText(theme.description, 4000),
      author: optionalText(theme.author, 256),
      modes: optionalNames(theme.modes, 4, 24),
      categories: optionalNames(theme.categories, 6, 48),
      iconUrl: mediaUrl(theme.iconUrl, source.url),
      screenshots: Array.isArray(theme.screenshots)
        ? theme.screenshots.slice(0, 6).map((entry) => mediaUrl(entry, source.url)).filter((entry): entry is string => entry !== null)
        : [],
      packageUrl: packageSourceUrl(theme.packageUrl, source.url),
      featured: theme.featured === true
    });
  }
  return themes;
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

export function storeImageUrl(url: string): string {
  return `/api/v1/shell/store/image?url=${encodeURIComponent(url)}&device=${encodeURIComponent(browserProfile().id)}`;
}


function storeEditorial(value: unknown, base: string, known: ReadonlySet<string>): StoreEditorial | undefined {
  if (!value || typeof value !== "object" || Array.isArray(value)) return undefined;
  const raw = value as Record<string, unknown>;
  const heroValue = raw.hero;
  if (!heroValue || typeof heroValue !== "object" || Array.isArray(heroValue)) return undefined;
  const heroRecord = heroValue as Record<string, unknown>;
  const title = typeof heroRecord.title === "string" ? heroRecord.title.trim().slice(0, 120) : "";
  const summary = typeof heroRecord.summary === "string" ? heroRecord.summary.trim().slice(0, 600) : "";
  if (!title || !summary) return undefined;
  const eyebrow = typeof heroRecord.eyebrow === "string" ? heroRecord.eyebrow.trim().slice(0, 48) : "";
  const cta = typeof heroRecord.cta === "string" ? heroRecord.cta.trim().slice(0, 64) : "";
  const target = typeof heroRecord.target === "string" ? heroRecord.target.trim().slice(0, 48) : "featured";
  const hero: StoreEditorialHero = {
    eyebrow: eyebrow || "Featured",
    title,
    summary,
    cta: cta || "Explore the collection",
    target: target || "featured",
    image: mediaUrl(heroRecord.image, base),
  };
  const list = (value: unknown) => Array.isArray(value)
    ? Array.from(new Set(value.filter((id): id is string => typeof id === "string" && id.length <= 255 && known.has(id)))).slice(0, 16)
    : [];
  const featured = list(raw.featured);
  const popular = list(raw.popular);
  const recent = list(raw.recent);
  let feature: StoreEditorialFeature | undefined;
  if (raw.feature && typeof raw.feature === "object" && !Array.isArray(raw.feature)) {
    const record = raw.feature as Record<string, unknown>;
    const featureTitle = typeof record.title === "string" ? record.title.trim().slice(0, 120) : "";
    const featureSummary = typeof record.summary === "string" ? record.summary.trim().slice(0, 600) : "";
    if (featureTitle && featureSummary) {
      feature = {
        eyebrow: typeof record.eyebrow === "string" ? record.eyebrow.trim().slice(0, 48) : "",
        title: featureTitle,
        summary: featureSummary,
        cta: typeof record.cta === "string" ? record.cta.trim().slice(0, 64) : "",
        target: typeof record.target === "string" ? record.target.trim().slice(0, 48) : "All Apps",
        appIds: list(record.appIds),
      };
    }
  }
  const collections: StoreEditorialCollection[] = [];
  if (Array.isArray(raw.collections)) {
    const seen = new Set<string>();
    for (const item of raw.collections.slice(0, 6)) {
      if (!item || typeof item !== "object" || Array.isArray(item)) continue;
      const record = item as Record<string, unknown>;
      const id = typeof record.id === "string" ? record.id.trim().slice(0, 64) : "";
      const collectionTitle = typeof record.title === "string" ? record.title.trim().slice(0, 120) : "";
      const collectionSummary = typeof record.summary === "string" ? record.summary.trim().slice(0, 600) : "";
      const category = typeof record.category === "string" ? record.category.trim().slice(0, 48) : "";
      if (!id || !collectionTitle || !collectionSummary || !category || seen.has(id)) continue;
      seen.add(id);
      collections.push({
        id,
        title: collectionTitle,
        summary: collectionSummary,
        category,
        image: mediaUrl(record.image, base),
      });
    }
  }
  return {hero, featured, popular, recent, ...(feature ? {feature} : {}), collections};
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
    const allowHttp = source.url.startsWith("http://");
    if ((packageUrl.protocol !== "https:" && !(allowHttp && packageUrl.protocol === "http:")) || packageUrl.username || packageUrl.password || packageUrl.hash)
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
    return {
      sourceId: source.id,
      sourceName: source.name,
      id,
      title: text(app.title, 256),
      version: text(app.version, 128),
      summary: typeof app.summary === "string" ? app.summary.slice(0, 600) : "",
      description: typeof app.description === "string" ? app.description.slice(0, 12000).trim() : "",
      releaseNotes: typeof app.releaseNotes === "string" ? app.releaseNotes.slice(0, 6000).trim() : "",
      publisher: typeof app.publisher === "string" ? app.publisher.slice(0, 256) : "",
      developer: typeof app.developer === "string" ? app.developer.slice(0, 256) : "",
      signed: app.signed === true,
      packageUrl: packageUrl.href,
      sourceUrl: externalUrl(app.sourceUrl),
      categories: categories(app),
      iconUrl: mediaUrl(app.iconUrl, source.url),
      screenshots,
      rating,
      downloads,
      featured: app.featured === true,
      permissions,
      fullAccess: app.fullAccess === true,
      lifecycle: typeof app.lifecycle === "string" ? app.lifecycle.slice(0, 32) : "on-demand"
    };
  });
  return { name, apps, themes: parseThemes(record.themes, source), editorial: storeEditorial(record.editorial, source.url, seen) };
}

export interface StorePackageFile {
  path: string;
  content: string;
}

/** A source fetch failed for a reason the shell can show to the user. */
export class StoreSourceError extends Error {
  readonly code: "unavailable" | "invalid" | "too-large";
  readonly status: number | null;
  constructor(code: "unavailable" | "invalid" | "too-large", status: number | null = null) {
    super(`store source ${code}`);
    this.name = "StoreSourceError";
    this.code = code;
    this.status = status;
  }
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

export async function fetchStoreDocument(request: ShellRequest, url: string, signal: AbortSignal, maximum = 2 * 1024 * 1024): Promise<unknown> {
  const response = await request(`/api/v1/shell/store/fetch?url=${encodeURIComponent(url)}&device=${encodeURIComponent(browserProfile().id)}`, {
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
    throw new StoreSourceError("unavailable", response.status);
  }
  if (response.status === 404) {
    try {
      const value = JSON.parse(body) as Record<string, unknown>;
      if (value.storeError === "not-found") throw new StoreSourceNotFoundError();
    } catch (failure) {
      if (failure instanceof StoreSourceNotFoundError) throw failure;
    }
    throw new StoreSourceError("unavailable", response.status);
  }
  if (!response.ok) throw new StoreSourceError("unavailable", response.status);
  if (body.length > maximum) throw new StoreSourceError("too-large");
  try { return JSON.parse(body); } catch { throw new StoreSourceError("invalid"); }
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
    themes: [],
    apps: [{
      sourceId: source.id,
      sourceName: source.name,
      id,
      title: title.trim(),
      version: version.trim(),
      summary: "",
      publisher: typeof manifest.publisherId === "string" ? manifest.publisherId.slice(0, 256) : "",
      developer: "",
      signed: true,
      packageUrl: `${directory}store-package.json`,
      sourceUrl: null,
      categories: [],
      iconUrl: null,
      screenshots: [],
      rating: null,
      downloads: null,
      featured: false,
      permissions: [],
      fullAccess: false,
      lifecycle: "on-demand"
    }]
  };
}

export async function fetchStorePackage(request: ShellRequest, entry: StoreAppEntry, signal: AbortSignal): Promise<StorePackageFile[]> {
  return parseStorePackage(await fetchStoreDocument(request, entry.packageUrl, signal, 44 * 1024 * 1024));
}
