import type { ShellRequest } from "../snapshot-client";
import { useCallback, useEffect, useMemo, useState } from "react";

export interface StoreSource {
  /** Stable identity: the canonical index URL. */
  id: string;
  name: string;
  url: string;
  enabled: boolean;
  /** The built-in official store: always listed, can be disabled, never removed. */
  official?: boolean;
}

function officialSource(): StoreSource {
  return {
    id: OFFICIAL_STORE_INDEX_URL,
    name: "rumahl Store",
    url: OFFICIAL_STORE_INDEX_URL,
    enabled: true,
    official: true
  };
}

export const OFFICIAL_STORE_HOST = "store.rumahl.com";
/** Canonical index of the official store. */
export const OFFICIAL_STORE_INDEX_URL = `https://${OFFICIAL_STORE_HOST}/store.json`;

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

/** A local HTTPS developer store is trusted for system-entry previews only in
 * development builds. A copied public store is still a community source. */
export function isLocalDeveloperStore(source: Pick<StoreSource, "url"> | string | null | undefined): boolean {
  if (!import.meta.env.DEV) return false;
  const raw = typeof source === "string" ? source : source?.url;
  if (!raw) return false;
  try {
    const url = new URL(raw);
    const host = url.hostname.replace(/\.$/, "").toLocaleLowerCase();
    return url.protocol === "https:" && Boolean(url.port) && !url.username && !url.password
      && (host === "127.0.0.1" || host === "localhost") && url.pathname === "/site/store.json";
  } catch {
    return false;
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
      const official = storeSourceKind(url) === "official";
      sources.push({ id: url, name: official ? "rumahl Store" : normalizeName(record.name, url), url, enabled: record.enabled, ...(official ? { official: true } : {}) });
    } catch { /* ignore invalid persisted entries */ }
  }
  return sources;
}

function read(): StoreSource[] {
  let stored: StoreSource[] = [];
  if (typeof localStorage !== "undefined") {
    try { stored = parseSources(JSON.parse(localStorage.getItem(STORAGE_KEY) ?? "[]")); } catch { stored = []; }
  }
  const storedOfficial = stored.find((source) => storeSourceKind(source) === "official");
  const official = {
    ...officialSource(),
    enabled: storedOfficial?.enabled ?? true
  };
  return [
    official,
    ...stored.filter((source) => storeSourceKind(source) !== "official")
  ];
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
    const next = read().filter((source) => source.id !== id || storeSourceKind(source) === "official");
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

export type StoreSecuritySeverity = "critical" | "high" | "medium" | "low";

export interface StoreAppSecurity {
  advisory?: string;
  severity?: StoreSecuritySeverity;
  summary?: string;
}

export interface StoreAppAdvisory {
  id: string;
  severity?: StoreSecuritySeverity;
  summary?: string;
  url?: string;
  /** First release that fixes this advisory. */
  fixed?: string;
}

export interface StoreAppRelease {
  version: string;
  releaseNotes: string;
  publishedAt?: string;
  packageUrl?: string;
  releaseNotesUrl?: string;
  signed?: boolean;
  /** Maintenance line, such as "3" or "2026.12". */
  line?: string;
  /** Release channel, such as stable or beta. */
  channel?: string;
  security?: StoreAppSecurity;
  /** This release is affected by a public advisory. */
  vulnerable?: boolean;
  advisories?: readonly StoreAppAdvisory[];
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

/**
 * How the Store obtains the software itself. `bundled` ships the package from
 * the source, `upstream` downloads it from the vendor at install time, and
 * `external` only points at the vendor's own download or installation page.
 */
export type StoreDistributionType = "bundled" | "upstream" | "external";

export interface StoreDistribution {
  type: StoreDistributionType;
  /** Whether the source may redistribute the package itself. */
  redistribution: boolean;
  /** Vendors download/terms origin, when the source names one. */
  source?: string;
  /** Vendor package name (for example `google-chrome-stable`). */
  package?: string;
  /** The vendor's licence or terms page. */
  terms?: string;
}

/** A Store app or system component that an app needs in order to run. */
export interface StoreAppRequirement {
  /** App id when the requirement is a Store listing. */
  appId?: string;
  /** Reserved system capability when the provider is resolved by capability. */
  capability?: string;
  /** Presentation role only; the signed package remains authoritative. */
  role?: "runtime" | "service" | "component";
  /** Minimum provider version, when the source declares one. */
  minVersion?: string;
}

export type StoreAppInfoBoxTone = "info" | "warning";

/** Developer-authored callout shown on an app's detail page. */
export interface StoreAppInfoBox {
  title?: string;
  body: string;
  tone?: StoreAppInfoBoxTone;
}

export interface StoreAppService {
  id: string;
  /** Pinned container image reference; the digest is authoritative. */
  image: string;
  /** Stable service kind used to match a shared provider. */
  kind?: string;
  /** Whether apps may share one provider instance instead of a private copy. */
  shareable?: boolean;
  /** Minimum provider version this service accepts. */
  minVersion?: string;
  /** Exact provider version this service requires. */
  fixedVersion?: string;
  /** Service ids this container starts after. */
  dependsOn?: readonly string[];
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
  maintainer?: string;
  license?: string;
  /** The app was created entirely with AI and is marked as such in the Store. */
  ai?: boolean;
  /** Optional notice the developer attaches to the app detail page. */
  infoBox?: StoreAppInfoBox;
  distribution?: StoreDistribution;
  /** First-party alpha catalog entry: visible, but installation is staged. */
  alpha?: boolean;
  packageUrl: string;
  sourceUrl?: string;
  runtime?: string;
  lifecycle?: string;
  screenshotAspect?: "portrait" | "landscape" | undefined;
  signed?: boolean;
  versionHistory: readonly StoreAppRelease[];
  /** Maintained release lines, when the source publishes more than one. */
  releaseLines?: readonly StoreAppLine[];
  /** Container services installed by the app, including its main container. */
  services?: readonly StoreAppService[];
  /** Plain-text technical metadata mirrored from the public storefront. */
  systemRequirements?: readonly string[];
  supportedArchitectures?: readonly string[];
  dependencies?: readonly string[];
  integrations?: readonly string[];
  categories: readonly string[];
  /** Optional curation/search tags declared by the listing. */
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
  /** Apps and system components the app uses when it runs. */
  requires?: readonly StoreAppRequirement[];
  /**
   * Signed system app or service. Only the official store may show these;
   * a copied store on another host is a community source and drops them.
   */
  system?: "app" | "service";
}

export interface StoreThemeEntry {
  sourceId: string;
  sourceName: string;
  id: string;
  title: string;
  version?: string;
  packageUrl?: string;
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

function parseInfoBox(value: unknown): StoreAppInfoBox | undefined {
  if (typeof value === "string") {
    const body = value.trim().slice(0, 6000);
    return body ? { body } : undefined;
  }
  if (!value || typeof value !== "object" || Array.isArray(value)) return undefined;
  const record = value as Record<string, unknown>;
  const title = optionalText(record.title, 120);
  const rawBody = typeof record.body === "string" ? record.body
    : typeof record.text === "string" ? record.text
      : typeof record.message === "string" ? record.message
        : "";
  const body = rawBody.trim().slice(0, 6000);
  if (!body) return undefined;
  const tone = record.tone === "warning" || record.tone === "notice" ? "warning" : "info";
  return {
    ...(title ? { title } : {}),
    body,
    ...(tone === "warning" ? { tone } : {}),
  };
}

const REQUIREMENT_ROLES: ReadonlySet<string> = new Set(["runtime", "service", "component"]);

function parseRequirements(value: unknown): StoreAppRequirement[] {
  if (!Array.isArray(value)) return [];
  const requirements: StoreAppRequirement[] = [];
  const seen = new Set<string>();
  for (const item of value.slice(0, 16)) {
    let appId = "";
    let capability = "";
    let role: StoreAppRequirement["role"];
    let minVersion = "";
    if (typeof item === "string") {
      appId = item.trim().slice(0, 255);
    } else if (item && typeof item === "object" && !Array.isArray(item)) {
      const record = item as Record<string, unknown>;
      appId = optionalText(record.appId, 255);
      capability = optionalText(record.capability, 255);
      if (typeof record.role === "string" && REQUIREMENT_ROLES.has(record.role)) {
        role = record.role as StoreAppRequirement["role"];
      }
      minVersion = optionalText(record.minVersion, 64);
    }
    if (appId && !APP_ID.test(appId)) appId = "";
    if (!appId && !capability) continue;
    const key = `${appId}\u0000${capability}`;
    if (seen.has(key)) continue;
    seen.add(key);
    requirements.push({
      ...(appId ? { appId } : {}),
      ...(capability ? { capability } : {}),
      ...(role ? { role } : {}),
      ...(minVersion ? { minVersion } : {})
    });
  }
  return requirements;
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
    const version = optionalText(theme.version, 64);
    const packageUrl = storePackageUrl(theme.packageUrl, source.url);
    if (!id || !title || seen.has(id)) continue;
    seen.add(id);
    themes.push({
      sourceId: source.id,
      sourceName: source.name,
      id,
      title,
      ...(version ? { version } : {}),
      ...(packageUrl ? { packageUrl } : {}),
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

const DISTRIBUTION_TYPES: ReadonlySet<string> = new Set(["bundled", "upstream", "external"]);

function parseDistribution(value: unknown): StoreDistribution | undefined {
  if (!value || typeof value !== "object" || Array.isArray(value)) return undefined;
  const raw = value as Record<string, unknown>;
  if (typeof raw.type !== "string" || !DISTRIBUTION_TYPES.has(raw.type)) return undefined;
  const type = raw.type as StoreDistributionType;
  const source = optionalLink(raw.source);
  const terms = optionalLink(raw.terms);
  const vendorPackage = optionalText(raw.package, 128);
  return {
    type,
    redistribution: typeof raw.redistribution === "boolean" ? raw.redistribution : type === "bundled",
    ...(source ? { source } : {}),
    ...(vendorPackage ? { package: vendorPackage } : {}),
    ...(terms ? { terms } : {})
  };
}

const SECURITY_SEVERITIES: ReadonlySet<string> = new Set(["critical", "high", "medium", "low"]);

function parseSecurity(value: unknown): StoreAppSecurity | undefined {
  if (!value || typeof value !== "object" || Array.isArray(value)) return undefined;
  const record = value as Record<string, unknown>;
  const advisory = optionalText(record.advisory, 128);
  const severity = optionalText(record.severity, 16).toLocaleLowerCase();
  const summary = optionalText(record.summary, 500);
  if (!advisory && !summary && !SECURITY_SEVERITIES.has(severity)) return undefined;
  return {
    ...(advisory ? { advisory } : {}),
    ...(SECURITY_SEVERITIES.has(severity) ? { severity: severity as StoreSecuritySeverity } : {}),
    ...(summary ? { summary } : {})
  };
}

function parseAdvisories(value: unknown): StoreAppAdvisory[] {
  if (!Array.isArray(value)) return [];
  const advisories: StoreAppAdvisory[] = [];
  const seen = new Set<string>();
  for (const item of value.slice(0, 128)) {
    if (!item || typeof item !== "object" || Array.isArray(item)) continue;
    const record = item as Record<string, unknown>;
    const id = optionalText(record.id, 128);
    if (!id || seen.has(id)) continue;
    seen.add(id);
    const severity = optionalText(record.severity, 16).toLocaleLowerCase();
    const summary = optionalText(record.summary, 500);
    const fixed = optionalText(record.fixed, 64);
    const url = optionalLink(record.url);
    advisories.push({
      id,
      ...(SECURITY_SEVERITIES.has(severity) ? { severity: severity as StoreSecuritySeverity } : {}),
      ...(summary ? { summary } : {}),
      ...(url ? { url } : {}),
      ...(fixed ? { fixed } : {})
    });
  }
  return advisories;
}

function releaseDate(value: unknown): string | undefined {
  return typeof value === "string" && /^\d{4}-\d{2}-\d{2}$/.test(value)
    && !Number.isNaN(Date.parse(value)) ? value : undefined;
}

const LINE_STATUSES: ReadonlySet<string> = new Set(["active", "lts", "deprecated", "eol"]);
const LINE_ID = /^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$/;

function parseReleaseLines(value: unknown, source: StoreSource): StoreAppLine[] {
  if (!Array.isArray(value)) return [];
  const lines: StoreAppLine[] = [];
  const seen = new Set<string>();
  for (const item of value.slice(0, 32)) {
    if (!item || typeof item !== "object" || Array.isArray(item)) continue;
    const record = item as Record<string, unknown>;
    const id = optionalText(record.id, 64);
    const label = optionalText(record.label, 128);
    const version = optionalText(record.version, 128);
    if (!id || !LINE_ID.test(id) || !label || !version || seen.has(`${id}:${optionalText(record.channel, 32)}`)) continue;
    const channel = optionalText(record.channel, 32) || "stable";
    const status = optionalText(record.status, 16);
    const packageUrl = storePackageUrl(record.packageUrl, source.url);
    const security = parseSecurity(record.security);
    const until = releaseDate(record.until);
    const publishedAt = releaseDate(record.publishedAt);
    seen.add(`${id}:${channel}`);
    lines.push({
      id,
      label,
      channel,
      version,
      status: (LINE_STATUSES.has(status) ? status : "active") as StoreAppLine["status"],
      maintained: record.maintained !== false,
      recommended: record.recommended === true,
      ...(until ? { until } : {}),
      ...(publishedAt ? { publishedAt } : {}),
      ...(packageUrl ? { packageUrl } : {}),
      ...(security ? { security } : {})
    });
  }
  return lines;
}

function parseServices(value: unknown): StoreAppService[] {
  if (!Array.isArray(value)) return [];
  const services: StoreAppService[] = [];
  const seen = new Set<string>();
  for (const item of value.slice(0, 32)) {
    if (!item || typeof item !== "object" || Array.isArray(item)) continue;
    const record = item as Record<string, unknown>;
    const id = optionalText(record.id, 64);
    const image = optionalText(record.image, 512);
    if (!id || !LINE_ID.test(id) || !image || seen.has(id)) continue;
    seen.add(id);
    const kind = optionalText(record.kind, 64);
    const minVersion = optionalText(record.minVersion, 64);
    const fixedVersion = optionalText(record.fixedVersion, 64);
    const dependsOn = Array.isArray(record.dependsOn)
      ? record.dependsOn
          .slice(0, 16)
          .filter((entry): entry is string => typeof entry === "string" && LINE_ID.test(entry.trim()))
          .map((entry) => entry.trim())
      : [];
    services.push({
      id,
      image,
      ...(kind ? { kind } : {}),
      shareable: record.shareable === true,
      ...(minVersion ? { minVersion } : {}),
      ...(fixedVersion ? { fixedVersion } : {}),
      ...(dependsOn.length ? { dependsOn } : {})
    });
  }
  return services;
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
    const publishedAt = releaseDate(entry.publishedAt);
    const releaseNotesUrl = optionalLink(entry.releaseNotesUrl);
    const line = optionalText(entry.line, 64);
    const channel = optionalText(entry.channel, 32);
    const security = parseSecurity(entry.security);
    const advisories = parseAdvisories(entry.advisories);
    seen.add(version);
    releases.push({
      version,
      releaseNotes: typeof entry.releaseNotes === "string" ? entry.releaseNotes.slice(0, 6000) : "",
      ...(packageUrl ? {packageUrl} : {}),
      ...(publishedAt ? {publishedAt} : {}),
      ...(releaseNotesUrl ? {releaseNotesUrl} : {}),
      ...(entry.signed === true || entry.signed === false ? {signed: entry.signed} : {}),
      ...(line ? {line} : {}),
      ...(channel ? {channel} : {}),
      ...(security ? {security} : {}),
      ...(entry.vulnerable === true || advisories.length ? {vulnerable: true} : {}),
      ...(advisories.length ? {advisories} : {}),
    });
  };
  if (Array.isArray(app.versionHistory)) app.versionHistory.slice(0, 64).forEach(add);
  if (!seen.has(current.version)) releases.unshift(current);
  return releases;
}

let directStoreImages = false;

/** Demo-only: the static build has no store image bridge, so use the source URL directly. */
export function setStoreImageDemoMode(enabled: boolean): void {
  directStoreImages = enabled;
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
  // Built-in catalogue artwork is a Vite asset URL (same origin); only source
  // metadata is fetched through the image bridge. A same-origin source (the
  // development example store) serves its media directly as well.
  if (url.startsWith("/") || url.startsWith("data:") || url.startsWith("blob:")) return url;
  if (typeof location !== "undefined") {
    try {
      const absolute = new URL(url, location.origin);
      if (absolute.origin === location.origin) return absolute.href;
    } catch { /* fall through to the image bridge */ }
  }
  return directStoreImages ? url : `/api/v1/shell/store/image?url=${encodeURIComponent(url)}`;
}

export function parseStoreIndex(value: unknown, source: StoreSource): ParsedStoreIndex {
  if (!value || typeof value !== "object" || Array.isArray(value)) throw new Error("invalid store index");
  const record = value as Record<string, unknown>;
  if (record.storeVersion !== 1 || !Array.isArray(record.apps) || record.apps.length > 256)
    throw new Error("invalid store index");
  const name = text(record.name, 96);
  const seen = new Set<string>();
  const apps = record.apps.flatMap((item): StoreAppEntry[] => {
    if (!item || typeof item !== "object" || Array.isArray(item)) throw new Error("invalid store app");
    const app = item as Record<string, unknown>;
    const id = text(app.id, 255);
    if (!APP_ID.test(id) || seen.has(id)) throw new Error("invalid store app id");
    seen.add(id);
    const distribution = parseDistribution(app.distribution);
    const rawPackage = typeof app.packageUrl === "string" ? app.packageUrl.trim() : "";
    let packageUrl: URL;
    if (rawPackage) {
      if (rawPackage.length > 2048) throw new Error("invalid package URL");
      try { packageUrl = new URL(rawPackage, source.url); } catch { throw new Error("invalid package URL"); }
    } else if (distribution?.type === "external" && (distribution.source || distribution.terms)) {
      // An external listing needs no signed package: the vendor page is the
      // only destination, and the Store never hands it to the installer.
      packageUrl = new URL((distribution.source ?? distribution.terms)!);
    } else {
      throw new Error("invalid package URL");
    }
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
    const requires = parseRequirements(app.requires);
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
    if (app.system !== undefined && app.system !== "app" && app.system !== "service")
      throw new Error("invalid system kind");
    const system = app.system as "app" | "service" | undefined;
    // A copied store on a non-official host never sees system entries at all.
    // The local HTTPS example store is the one development-only exception.
    if (system && storeSourceKind(source) !== "official" && !isLocalDeveloperStore(source)) return [];
    const history = versionHistory(app, source, {
      version,
      releaseNotes,
      packageUrl: packageUrl.href,
      signed,
    });
    const releaseLines = parseReleaseLines(app.releaseLines, source);
    const services = parseServices(app.services);
    const systemRequirements = optionalNames(app.systemRequirements, 24, 256);
    const supportedArchitectures = optionalNames(app.supportedArchitectures, 16, 64);
    const dependencyNames = optionalNames(app.dependencies, 24, 256);
    const integrations = optionalNames(app.integrations, 16, 256);
    const ai = app.ai === true || app.aiGenerated === true || app.aiCreated === true;
    const infoBox = parseInfoBox(app.infoBox ?? app.developerInfo ?? app.developerNotice);
    return [{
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
      maintainer: optionalText(app.maintainer, 256),
      license: optionalText(app.license, 120),
      ...(ai ? { ai: true } : {}),
      ...(infoBox ? { infoBox } : {}),
      ...(distribution ? { distribution } : {}),
      alpha: app.alpha === true,
      packageUrl: packageUrl.href,
      sourceUrl: optionalLink(app.sourceUrl),
      runtime: optionalText(app.runtime, 32),
      lifecycle: optionalText(app.lifecycle, 32),
      screenshotAspect: app.screenshotAspect === "portrait" ? "portrait" : app.screenshotAspect === "landscape" ? "landscape" : undefined,
      signed,
      versionHistory: history,
      ...(releaseLines.length ? { releaseLines } : {}),
      ...(services.length ? { services } : {}),
      ...(systemRequirements.length ? { systemRequirements } : {}),
      ...(supportedArchitectures.length ? { supportedArchitectures } : {}),
      ...(dependencyNames.length ? { dependencies: dependencyNames } : {}),
      ...(integrations.length ? { integrations } : {}),
      categories: categories(app),
      searchTags: searchTagList(app),
      iconUrl: mediaUrl(app.iconUrl, source.url),
      screenshots,
      rating,
      downloads,
      featured: app.featured === true,
      permissions,
      fullAccess: app.fullAccess === true,
      ...(detailUrl && detailSha256 && detailBytes ? { detailUrl, detailSha256, detailBytes } : {}),
      ...(requires.length ? { requires } : {}),
      ...(system ? { system } : {})
    }];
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

export interface StoreDownloadProgress {
  received: number;
  total: number | null;
}

async function readStoreDownload(response: Response, maximum: number, onProgress: (progress: StoreDownloadProgress) => void): Promise<string> {
  const size = Number(response.headers.get("content-length"));
  const encoding = response.headers.get("content-encoding");
  const total = Number.isSafeInteger(size) && size > 0 && (!encoding || encoding === "identity") ? size : null;
  if (total !== null && total > maximum) {
    await response.body?.cancel();
    throw new Error("store response too large");
  }
  onProgress({ received: 0, total });
  if (!response.body) return response.text();
  const reader = response.body.getReader();
  const decoder = new TextDecoder();
  const chunks: string[] = [];
  let received = 0;
  let lastReported = 0;
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      received += value.byteLength;
      if (received > maximum) {
        await reader.cancel();
        throw new Error("store response too large");
      }
      chunks.push(decoder.decode(value, { stream: true }));
      const now = Date.now();
      if (now - lastReported >= 200) {
        onProgress({ received, total: total !== null && received <= total ? total : null });
        lastReported = now;
      }
    }
    if (total !== null && received !== total) throw new Error("store download incomplete");
    onProgress({ received, total });
    chunks.push(decoder.decode());
    return chunks.join("");
  } finally {
    reader.releaseLock();
  }
}

export async function fetchStoreDocument(
  request: ShellRequest, url: string, signal: AbortSignal, maximum = 4 * 1024 * 1024,
  onProgress?: (progress: StoreDownloadProgress) => void,
  expectedSha256 = "",
): Promise<unknown> {
  const absolute = typeof location === "undefined" ? url : new URL(url, location.origin).href;
  const sameOrigin = typeof location !== "undefined" && new URL(absolute).origin === location.origin;
  const options = {
    cache: "no-store",
    credentials: "same-origin",
    headers: { Accept: "application/json" },
    signal,
  } as const;
  const response = sameOrigin
    ? await fetch(absolute, options)
    : await request(`/api/v1/shell/store/fetch?url=${encodeURIComponent(url)}${onProgress ? "&stream=true" : ""}`, options);
  const body = response.ok && onProgress
    ? await readStoreDownload(response, maximum, onProgress)
    : await response.text();
  if (!sameOrigin && response.status === 428) {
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
  const value = await fetchStoreDocument(request, entry.detailUrl, signal, 8 * 1024 * 1024, undefined, entry.detailSha256);
  const detail = parseStoreIndex({storeVersion: 1, name: source.name, apps: [value]}, source).apps[0];
  if (!detail || detail.id !== entry.id) throw new Error("store detail does not match the app");
  return {...detail, detailUrl: entry.detailUrl, detailSha256: entry.detailSha256, ...(entry.detailBytes !== undefined ? {detailBytes: entry.detailBytes} : {})};
}

export async function fetchStoreIndex(request: ShellRequest, source: StoreSource, signal: AbortSignal): Promise<ParsedStoreIndex> {
  // The official index carries release history for every listing and is
  // already above 1 MiB; keep headroom without accepting unbounded documents.
  return parseStoreIndex(await fetchStoreDocument(request, source.url, signal, 4 * 1024 * 1024), source);
}

export async function fetchStorePackage(request: ShellRequest, entry: StoreAppEntry, signal: AbortSignal, onProgress?: (progress: StoreDownloadProgress) => void): Promise<StorePackageFile[]> {
  return parseStorePackage(await fetchStoreDocument(request, entry.packageUrl, signal, 44 * 1024 * 1024, onProgress));
}
