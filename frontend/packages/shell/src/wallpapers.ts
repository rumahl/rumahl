import ashimDSilva from "./assets/wallpaper-ashim-dsilva.jpg";
import johnRoden from "./assets/wallpaper-john-rodenn.jpg";
import johnTowner from "./assets/wallpaper-john-towner.jpg";
import jonnyJames from "./assets/wallpaper-jonny-james.jpg";

interface Photo { url: string; tone: string }

/**
 * Bundled photographic wallpapers. `default` and the photo sentinels are
 * resolved to real URLs at runtime; `tone` approximates the picture's dominant
 * colour for palette extraction and tinting (photographs have no declarative
 * colours to sample synchronously).
 */
const PHOTOS: { [key: string]: Photo } = {
  default: { url: ashimDSilva, tone: "#2a1822" },
  "photo:rodenn": { url: johnRoden, tone: "#202225" },
  "photo:towner": { url: johnTowner, tone: "#202225" },
  "photo:jonny": { url: jonnyJames, tone: "#202225" }
};

/** Legacy single-picture token; kept so existing preferences keep working. */
export const CUSTOM_WALLPAPER = "custom";
/** New persisted custom-picture tokens: `custom:<id>`. */
export const CUSTOM_WALLPAPER_PREFIX = "custom:";
const CUSTOM_KEY = "rumahl.wallpaper.custom.v1";
const VIDEO_DB = "rumahl.wallpaper.videos.v1";
const VIDEO_STORE = "videos";
const MEDIA_DB = "rumahl.wallpaper.media.v1";
const ORIGINAL_STORE = "originals";
const VARIANT_STORE = "variants";
const META_STORE = "meta";
const MAX_CUSTOM_BYTES = 4_500_000;
const MAX_CUSTOM_WALLPAPERS = 24;
const WALLPAPER_EVENT = "rumahl:wallpaper-custom";
const WALLPAPER_VARIANTS_EVENT = "rumahl:wallpaper-variants";

/** Optimised copies saved per picture (long-edge pixels, never upscaled). */
export const WALLPAPER_VARIANT_LONG_EDGES = [960, 1280, 1600, 1920, 2560, 3840] as const;
const WALLPAPER_VARIANT_QUALITY = 0.82;
const MAX_CACHED_VARIANT_URLS = 16;

export type WallpaperKind = "image" | "video";
export const IMAGE_WALLPAPER_NAME = /\.(png|jpe?g|webp)$/i;
export const VIDEO_WALLPAPER_NAME = /\.(mp4|m4v|webm|mov|ogv)$/i;

export function isWallpaperVideoName(name: string): boolean {
  return VIDEO_WALLPAPER_NAME.test(name);
}

export interface CustomWallpaper {
  id: string;
  /** Original filename from Files, shown below the tile. */
  name: string;
  /** Image data URL, or the generated poster frame for a video wallpaper. */
  image: string;
  tone: string | null;
  kind: WallpaperKind;
}

function bundledToken(value: string): string | null {
  if (Object.hasOwn(PHOTOS, value)) return value;
  for (const [token, photo] of Object.entries(PHOTOS)) {
    if (value === `url(${photo.url})` || value === `url("${photo.url}")`) return token;
  }
  return null;
}

function find(value: string): Photo | undefined {
  const direct = PHOTOS[value];
  if (direct) return direct;
  return Object.values(PHOTOS).find((photo) => value === `url(${photo.url})` || value === `url("${photo.url}")`);
}

/** Source identity for a bundled photo wallpaper, used for its variant cache. */
export function bundledWallpaperSource(value: string): { token: string; mediaKey: string; url: string } | null {
  const token = bundledToken(value);
  const photo = token ? PHOTOS[token] : undefined;
  if (!token || !photo) return null;
  return { token, mediaKey: `bundled:${token}`, url: photo.url };
}

export function customWallpaperMediaKey(id: string): string {
  return `custom:${id}`;
}

/** Pixel long edge the background needs for this viewport and pixel density. */
export function wallpaperTargetLongEdge(width: number, height: number, devicePixelRatio = 1): number {
  const longest = Math.max(Number.isFinite(width) ? width : 1, Number.isFinite(height) ? height : 1, 1);
  const ratio = Number.isFinite(devicePixelRatio) ? Math.min(3, Math.max(1, devicePixelRatio)) : 1;
  return Math.max(1, Math.round(longest * ratio));
}

/** Resolution copies appropriate to a source image, smallest first, never upscaled. */
export function wallpaperVariantLongEdges(sourceLongEdge: number): number[] {
  const source = Math.max(1, Math.round(sourceLongEdge));
  const tiers = new Set<number>();
  for (const edge of WALLPAPER_VARIANT_LONG_EDGES) tiers.add(Math.min(edge, source));
  return [...tiers].sort((a, b) => a - b);
}

/** Pick the smallest stored copy that covers the target, or the largest available. */
export function pickWallpaperVariant(tiers: readonly number[], targetLongEdge: number): number | null {
  if (!tiers.length) return null;
  const sorted = [...tiers].sort((a, b) => a - b);
  const target = Math.max(1, targetLongEdge);
  return sorted.find((tier) => tier >= target) ?? sorted[sorted.length - 1] ?? null;
}

export function isCustomWallpaperValue(value: string | undefined): boolean {
  return value === CUSTOM_WALLPAPER || value?.startsWith(CUSTOM_WALLPAPER_PREFIX) === true;
}

export function customWallpaperValue(id: string): string {
  return `${CUSTOM_WALLPAPER_PREFIX}${id}`;
}

function validEntry(raw: unknown): CustomWallpaper | null {
  if (!raw || typeof raw !== "object") return null;
  const record = raw as Record<string, unknown>;
  if (typeof record.image !== "string" || !record.image.startsWith("data:image/") || record.image.length > MAX_CUSTOM_BYTES) return null;
  const id = typeof record.id === "string" && /^[A-Za-z0-9._-]{1,128}$/.test(record.id)
    ? record.id
    : "legacy";
  const name = typeof record.name === "string" && record.name.trim()
    ? record.name.trim().slice(0, 128)
    : "Custom";
  const tone = typeof record.tone === "string" && /^#[0-9a-fA-F]{6}$/.test(record.tone) ? record.tone : null;
  const kind: WallpaperKind = record.kind === "video" ? "video" : "image";
  return { id, name, image: record.image, tone, kind };
}

/** All custom pictures chosen from Files, newest last. */
export function readCustomWallpapers(): CustomWallpaper[] {
  if (typeof localStorage === "undefined") return [];
  try {
    const parsed: unknown = JSON.parse(localStorage.getItem(CUSTOM_KEY) ?? "null");
    const items = Array.isArray(parsed) ? parsed : parsed ? [parsed] : [];
    const seen = new Set<string>();
    const entries: CustomWallpaper[] = [];
    for (const item of items) {
      const entry = validEntry(item);
      if (!entry || seen.has(entry.id)) continue;
      seen.add(entry.id);
      entries.push(entry);
    }
    return entries.slice(-MAX_CUSTOM_WALLPAPERS);
  } catch {
    return [];
  }
}

function writeGallery(entries: CustomWallpaper[]): void {
  if (typeof localStorage === "undefined") return;
  try {
    if (entries.length) localStorage.setItem(CUSTOM_KEY, JSON.stringify(entries));
    else localStorage.removeItem(CUSTOM_KEY);
  } catch {
    throw new Error("storage");
  }
  if (typeof window !== "undefined") window.dispatchEvent(new Event(WALLPAPER_EVENT));
}

export function addCustomWallpaper(entry: CustomWallpaper): CustomWallpaper[] {
  const next = [...readCustomWallpapers().filter((item) => item.id !== entry.id), entry].slice(-MAX_CUSTOM_WALLPAPERS);
  writeGallery(next);
  return next;
}

export function removeCustomWallpaper(id: string): CustomWallpaper[] {
  const next = readCustomWallpapers().filter((item) => item.id !== id);
  writeGallery(next);
  void removeCustomWallpaperVideo(id).catch(() => undefined);
  void removeCustomWallpaperAssets(id).catch(() => undefined);
  return next;
}

function videoDatabase(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    if (typeof indexedDB === "undefined") {
      reject(new Error("unavailable"));
      return;
    }
    const request = indexedDB.open(VIDEO_DB, 1);
    request.onupgradeneeded = () => {
      const db = request.result;
      if (!db.objectStoreNames.contains(VIDEO_STORE)) db.createObjectStore(VIDEO_STORE);
    };
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(new Error("unavailable"));
  });
}

export async function saveCustomWallpaperVideo(id: string, blob: Blob): Promise<void> {
  const db = await videoDatabase();
  try {
    await new Promise<void>((resolve, reject) => {
      const transaction = db.transaction(VIDEO_STORE, "readwrite");
      transaction.objectStore(VIDEO_STORE).put(blob, id);
      transaction.oncomplete = () => resolve();
      transaction.onerror = () => reject(new Error("storage"));
      transaction.onabort = () => reject(new Error("storage"));
    });
  } finally {
    db.close();
  }
}

export async function loadCustomWallpaperVideo(id: string): Promise<Blob | null> {
  const db = await videoDatabase();
  try {
    return await new Promise<Blob | null>((resolve, reject) => {
      const transaction = db.transaction(VIDEO_STORE, "readonly");
      const request = transaction.objectStore(VIDEO_STORE).get(id);
      request.onsuccess = () => resolve(request.result instanceof Blob ? request.result : null);
      request.onerror = () => reject(new Error("unavailable"));
    });
  } finally {
    db.close();
  }
}

export async function removeCustomWallpaperVideo(id: string): Promise<void> {
  const db = await videoDatabase();
  try {
    await new Promise<void>((resolve, reject) => {
      const transaction = db.transaction(VIDEO_STORE, "readwrite");
      transaction.objectStore(VIDEO_STORE).delete(id);
      transaction.oncomplete = () => resolve();
      transaction.onerror = () => reject(new Error("unavailable"));
    });
  } finally {
    db.close();
  }
}

/** Resolves one custom-picture token (or the legacy `custom` sentinel). */
export function readCustomWallpaper(value: string = CUSTOM_WALLPAPER): CustomWallpaper | null {
  const entries = readCustomWallpapers();
  if (!entries.length) return null;
  if (value === CUSTOM_WALLPAPER) return entries[0] ?? null;
  if (value.startsWith(CUSTOM_WALLPAPER_PREFIX)) {
    const id = value.slice(CUSTOM_WALLPAPER_PREFIX.length);
    return entries.find((entry) => entry.id === id) ?? null;
  }
  return null;
}

/** Stores one legacy-shaped custom picture; kept as a tiny compatibility shim. */
export function saveCustomWallpaper(value: { image: string; tone: string | null } | null): void {
  if (!value) {
    writeGallery([]);
    return;
  }
  const entry = validEntry({ ...value, id: "legacy", name: "Custom", kind: "image" });
  if (entry) writeGallery([entry]);
}

export interface WallpaperPreset {
  id: string;
  value: string;
  labelKey: string;
  kind: "default" | "photo" | "gradient" | "solid" | "custom" | "image" | "video";
}

/** Bundled wallpapers available in Personalization → Wallpaper. */
export const WALLPAPER_PRESETS: readonly WallpaperPreset[] = [
  { id: "default", value: "default", labelKey: "theme.wallpaper.default", kind: "default" },
  { id: "rodenn", value: "photo:rodenn", labelKey: "theme.wallpaper.photoRoden", kind: "photo" },
  { id: "towner", value: "photo:towner", labelKey: "theme.wallpaper.photoTowner", kind: "photo" },
  { id: "jonny", value: "photo:jonny", labelKey: "theme.wallpaper.photoJonny", kind: "photo" },
  { id: "deep", value: "linear-gradient(160deg, #0f2027, #203a43, #2c5364)", labelKey: "theme.wallpaper.deep", kind: "gradient" },
  { id: "sunset", value: "linear-gradient(160deg, #1a2a6c, #b21f1f, #fdbb2d)", labelKey: "theme.wallpaper.sunset", kind: "gradient" },
  { id: "forest", value: "linear-gradient(160deg, #134e5e, #71b280)", labelKey: "theme.wallpaper.forest", kind: "gradient" },
  { id: "plum", value: "linear-gradient(160deg, #42275a, #734b6d)", labelKey: "theme.wallpaper.plum", kind: "gradient" },
  { id: "none", value: "none", labelKey: "theme.wallpaper.none", kind: "solid" }
];

/** Maps a wallpaper token value ("default", "photo:…", "custom:<id>") to a CSS image value. */
export function resolveWallpaper(value: string): string {
  if (isCustomWallpaperValue(value)) {
    const custom = readCustomWallpaper(value);
    return custom ? `url("${custom.image}")` : `url(${PHOTOS.default!.url})`;
  }
  const photo = find(value);
  return photo ? `url(${photo.url})` : value;
}

/** Dominant-colour approximation for a bundled or custom photograph. */
export function photoTone(value: string): string | null {
  if (isCustomWallpaperValue(value)) return readCustomWallpaper(value)?.tone ?? null;
  return find(value)?.tone ?? null;
}

interface WallpaperMediaMeta {
  width: number;
  height: number;
  tiers: number[];
  complete: boolean;
}

interface VariantTaskState {
  cancelled: boolean;
  promise: Promise<void>;
}

const variantTasks = new Map<string, VariantTaskState>();
const variantUrls = new Map<string, string>();

function mediaDatabase(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    if (typeof indexedDB === "undefined") {
      reject(new Error("unavailable"));
      return;
    }
    const request = indexedDB.open(MEDIA_DB, 1);
    request.onupgradeneeded = () => {
      const db = request.result;
      if (!db.objectStoreNames.contains(ORIGINAL_STORE)) db.createObjectStore(ORIGINAL_STORE);
      if (!db.objectStoreNames.contains(VARIANT_STORE)) db.createObjectStore(VARIANT_STORE);
      if (!db.objectStoreNames.contains(META_STORE)) db.createObjectStore(META_STORE);
    };
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(new Error("unavailable"));
  });
}

function variantKey(mediaKey: string, tier: number): string {
  return `${mediaKey}:${tier}`;
}

function dataUrlToBlob(dataUrl: string): Blob {
  const match = /^data:([^;,]+)?(;base64)?,([\s\S]*)$/.exec(dataUrl);
  if (!match) throw new Error("invalid");
  const type = match[1] || "application/octet-stream";
  const encoded = match[3] || "";
  if (match[2]) {
    const binary = atob(encoded);
    const bytes = new Uint8Array(binary.length);
    for (let index = 0; index < binary.length; index += 1) bytes[index] = binary.charCodeAt(index);
    return new Blob([bytes], { type });
  }
  return new Blob([decodeURIComponent(encoded)], { type });
}

function emitWallpaperVariants(): void {
  if (typeof window !== "undefined") window.dispatchEvent(new Event(WALLPAPER_VARIANTS_EVENT));
}

async function readMediaMeta(mediaKey: string): Promise<WallpaperMediaMeta | null> {
  const db = await mediaDatabase();
  try {
    return await new Promise<WallpaperMediaMeta | null>((resolve, reject) => {
      const request = db.transaction(META_STORE, "readonly").objectStore(META_STORE).get(mediaKey);
      request.onsuccess = () => {
        const raw = request.result as Partial<WallpaperMediaMeta> | undefined;
        if (!raw || typeof raw.width !== "number" || typeof raw.height !== "number" || !Array.isArray(raw.tiers)) {
          resolve(null);
          return;
        }
        resolve({
          width: raw.width,
          height: raw.height,
          tiers: raw.tiers.filter((tier): tier is number => typeof tier === "number" && Number.isFinite(tier)),
          complete: raw.complete === true
        });
      };
      request.onerror = () => reject(new Error("unavailable"));
    });
  } finally {
    db.close();
  }
}

async function writeMediaMeta(mediaKey: string, meta: WallpaperMediaMeta): Promise<void> {
  const db = await mediaDatabase();
  try {
    await new Promise<void>((resolve, reject) => {
      const transaction = db.transaction(META_STORE, "readwrite");
      transaction.objectStore(META_STORE).put(meta, mediaKey);
      transaction.oncomplete = () => resolve();
      transaction.onerror = () => reject(new Error("storage"));
      transaction.onabort = () => reject(new Error("storage"));
    });
  } finally {
    db.close();
  }
}

async function listVariantTiers(mediaKey: string): Promise<number[]> {
  const db = await mediaDatabase();
  try {
    const keys = await new Promise<IDBValidKey[]>((resolve, reject) => {
      const request = db.transaction(VARIANT_STORE, "readonly").objectStore(VARIANT_STORE).getAllKeys();
      request.onsuccess = () => resolve(request.result);
      request.onerror = () => reject(new Error("unavailable"));
    });
    const prefix = `${mediaKey}:`;
    return keys
      .filter((key): key is string => typeof key === "string" && key.startsWith(prefix))
      .map((key) => Number(key.slice(prefix.length)))
      .filter((tier) => Number.isFinite(tier) && tier > 0)
      .sort((a, b) => a - b);
  } finally {
    db.close();
  }
}

async function readVariantBlob(mediaKey: string, tier: number): Promise<Blob | null> {
  const db = await mediaDatabase();
  try {
    return await new Promise<Blob | null>((resolve, reject) => {
      const request = db.transaction(VARIANT_STORE, "readonly").objectStore(VARIANT_STORE).get(variantKey(mediaKey, tier));
      request.onsuccess = () => resolve(request.result instanceof Blob ? request.result : null);
      request.onerror = () => reject(new Error("unavailable"));
    });
  } finally {
    db.close();
  }
}

async function writeVariantBlob(mediaKey: string, tier: number, blob: Blob): Promise<void> {
  const db = await mediaDatabase();
  try {
    await new Promise<void>((resolve, reject) => {
      const transaction = db.transaction(VARIANT_STORE, "readwrite");
      transaction.objectStore(VARIANT_STORE).put(blob, variantKey(mediaKey, tier));
      transaction.oncomplete = () => resolve();
      transaction.onerror = () => reject(new Error("storage"));
      transaction.onabort = () => reject(new Error("storage"));
    });
  } finally {
    db.close();
  }
}

async function deleteVariantBlob(mediaKey: string, tier: number): Promise<void> {
  const db = await mediaDatabase();
  try {
    await new Promise<void>((resolve, reject) => {
      const transaction = db.transaction(VARIANT_STORE, "readwrite");
      transaction.objectStore(VARIANT_STORE).delete(variantKey(mediaKey, tier));
      transaction.oncomplete = () => resolve();
      transaction.onerror = () => reject(new Error("storage"));
      transaction.onabort = () => reject(new Error("storage"));
    });
  } finally {
    db.close();
  }
}

/** Keep the original picture untouched in IndexedDB, separate from optimised copies. */
export async function saveCustomWallpaperOriginal(id: string, blob: Blob): Promise<void> {
  const mediaKey = customWallpaperMediaKey(id);
  const db = await mediaDatabase();
  try {
    await new Promise<void>((resolve, reject) => {
      const transaction = db.transaction(ORIGINAL_STORE, "readwrite");
      transaction.objectStore(ORIGINAL_STORE).put(blob, mediaKey);
      transaction.oncomplete = () => resolve();
      transaction.onerror = () => reject(new Error("storage"));
      transaction.onabort = () => reject(new Error("storage"));
    });
  } finally {
    db.close();
  }
}

async function readCustomWallpaperOriginal(id: string): Promise<Blob | null> {
  const mediaKey = customWallpaperMediaKey(id);
  const db = await mediaDatabase();
  try {
    return await new Promise<Blob | null>((resolve, reject) => {
      const request = db.transaction(ORIGINAL_STORE, "readonly").objectStore(ORIGINAL_STORE).get(mediaKey);
      request.onsuccess = () => resolve(request.result instanceof Blob ? request.result : null);
      request.onerror = () => reject(new Error("unavailable"));
    });
  } finally {
    db.close();
  }
}

function cancelVariantTask(mediaKey: string): void {
  const task = variantTasks.get(mediaKey);
  if (task) task.cancelled = true;
}

function revokeWallpaperMediaUrls(mediaKey: string): void {
  const prefix = `${mediaKey}:`;
  for (const [key, url] of variantUrls) {
    if (!key.startsWith(prefix)) continue;
    if (typeof URL !== "undefined" && typeof URL.revokeObjectURL === "function") URL.revokeObjectURL(url);
    variantUrls.delete(key);
  }
}

async function deleteWallpaperMedia(mediaKey: string): Promise<void> {
  const db = await mediaDatabase();
  try {
    await new Promise<void>((resolve, reject) => {
      const transaction = db.transaction([ORIGINAL_STORE, VARIANT_STORE, META_STORE], "readwrite");
      transaction.objectStore(ORIGINAL_STORE).delete(mediaKey);
      transaction.objectStore(META_STORE).delete(mediaKey);
      const variants = transaction.objectStore(VARIANT_STORE);
      const keys = variants.getAllKeys();
      keys.onsuccess = () => {
        const prefix = `${mediaKey}:`;
        for (const key of keys.result) {
          if (typeof key === "string" && key.startsWith(prefix)) variants.delete(key);
        }
      };
      transaction.oncomplete = () => resolve();
      transaction.onerror = () => reject(new Error("storage"));
      transaction.onabort = () => reject(new Error("storage"));
    });
  } finally {
    db.close();
  }
}

/** Remove the preserved original and all optimised copies for one custom picture. */
export async function removeCustomWallpaperAssets(id: string): Promise<void> {
  const mediaKey = customWallpaperMediaKey(id);
  cancelVariantTask(mediaKey);
  revokeWallpaperMediaUrls(mediaKey);
  await deleteWallpaperMedia(mediaKey);
}

function cacheVariantUrl(key: string, url: string): void {
  if (variantUrls.size >= MAX_CACHED_VARIANT_URLS) {
    const oldest = variantUrls.keys().next().value as string | undefined;
    if (oldest) {
      const oldUrl = variantUrls.get(oldest);
      if (oldUrl && typeof URL !== "undefined" && typeof URL.revokeObjectURL === "function") URL.revokeObjectURL(oldUrl);
      variantUrls.delete(oldest);
    }
  }
  variantUrls.set(key, url);
}

/**
 * Object URL for the smallest saved copy covering the viewport, or the largest
 * copy available if the picture is smaller. Returns null until copies exist.
 */
export async function loadBestWallpaperVariant(
  mediaKey: string,
  targetLongEdge: number
): Promise<{ tier: number; url: string } | null> {
  let tiers: number[];
  try {
    tiers = await listVariantTiers(mediaKey);
  } catch {
    return null;
  }
  const tier = pickWallpaperVariant(tiers, targetLongEdge);
  if (tier === null) return null;
  const cacheKey = variantKey(mediaKey, tier);
  const cached = variantUrls.get(cacheKey);
  if (cached) return { tier, url: cached };
  try {
    const blob = await readVariantBlob(mediaKey, tier);
    if (!blob) return null;
    const url = URL.createObjectURL(blob);
    cacheVariantUrl(cacheKey, url);
    return { tier, url };
  } catch {
    return null;
  }
}

function waitForIdleBackground(): Promise<void> {
  return new Promise((resolve) => {
    if (typeof requestIdleCallback === "function") {
      requestIdleCallback(() => resolve(), { timeout: 600 });
    } else {
      setTimeout(resolve, 0);
    }
  });
}

async function encodeWallpaperVariant(bitmap: ImageBitmap, width: number, height: number): Promise<Blob | null> {
  try {
    const canvas = typeof OffscreenCanvas !== "undefined"
      ? new OffscreenCanvas(width, height)
      : Object.assign(document.createElement("canvas"), { width, height });
    const context = canvas.getContext("2d") as CanvasRenderingContext2D | OffscreenCanvasRenderingContext2D | null;
    if (!context) return null;
    context.imageSmoothingEnabled = true;
    context.imageSmoothingQuality = "high";
    context.fillStyle = "#0b1115";
    context.fillRect(0, 0, width, height);
    context.drawImage(bitmap, 0, 0, width, height);
    if (typeof OffscreenCanvas !== "undefined" && canvas instanceof OffscreenCanvas) {
      return await canvas.convertToBlob({ type: "image/jpeg", quality: WALLPAPER_VARIANT_QUALITY });
    }
    const htmlCanvas = canvas as HTMLCanvasElement;
    if (typeof htmlCanvas.toBlob === "function") {
      return await new Promise<Blob | null>((resolve) => htmlCanvas.toBlob(resolve, "image/jpeg", WALLPAPER_VARIANT_QUALITY));
    }
    return dataUrlToBlob(htmlCanvas.toDataURL("image/jpeg", WALLPAPER_VARIANT_QUALITY));
  } catch {
    return null;
  }
}

async function generateWallpaperVariants(
  mediaKey: string,
  loadSource: () => Promise<Blob | null>,
  isActive: () => boolean,
  preferredLongEdge: number | undefined,
  cancelled: () => boolean
): Promise<void> {
  const meta = await readMediaMeta(mediaKey).catch(() => null);
  if (meta?.complete) return;
  if (!isActive() || cancelled()) return;
  const existing = new Set(await listVariantTiers(mediaKey).catch(() => [] as number[]));
  const source = await loadSource().catch(() => null);
  if (!source || !isActive() || cancelled()) return;
  let bitmap: ImageBitmap;
  try {
    bitmap = await createImageBitmap(source);
  } catch {
    return;
  }
  try {
    if (!isActive() || cancelled()) return;
    const sourceLongEdge = Math.max(bitmap.width, bitmap.height);
    const expected = wallpaperVariantLongEdges(sourceLongEdge);
    const missing = expected.filter((tier) => !existing.has(tier));
    if (!missing.length) {
      await writeMediaMeta(mediaKey, { width: bitmap.width, height: bitmap.height, tiers: expected, complete: true }).catch(() => undefined);
      return;
    }
    const preferred = pickWallpaperVariant(expected, preferredLongEdge ?? 1920);
    const ordered = [...missing].sort((a, b) => {
      if (a === preferred) return -1;
      if (b === preferred) return 1;
      return a - b;
    });
    let processed = 0;
    for (const tier of ordered) {
      if (!isActive() || cancelled()) return;
      if (processed > 0) await waitForIdleBackground();
      if (!isActive() || cancelled()) return;
      const scale = Math.min(1, tier / sourceLongEdge);
      const width = Math.max(1, Math.round(bitmap.width * scale));
      const height = Math.max(1, Math.round(bitmap.height * scale));
      const blob = await encodeWallpaperVariant(bitmap, width, height);
      if (!blob) continue;
      if (!isActive() || cancelled()) return;
      await writeVariantBlob(mediaKey, tier, blob);
      if (!isActive() || cancelled()) {
        await deleteVariantBlob(mediaKey, tier).catch(() => undefined);
        return;
      }
      existing.add(tier);
      processed += 1;
      emitWallpaperVariants();
    }
    if (!isActive() || cancelled()) return;
    const tiers = expected.filter((tier) => existing.has(tier));
    const complete = tiers.length === expected.length;
    await writeMediaMeta(mediaKey, { width: bitmap.width, height: bitmap.height, tiers, complete }).catch(() => undefined);
    if (!isActive() || cancelled()) {
      await deleteWallpaperMedia(mediaKey).catch(() => undefined);
      return;
    }
    emitWallpaperVariants();
  } finally {
    bitmap.close();
  }
}

function runVariantTask(
  mediaKey: string,
  work: (cancelled: () => boolean) => Promise<void>
): Promise<void> {
  const existing = variantTasks.get(mediaKey);
  if (existing) return existing.promise;
  const state: VariantTaskState = { cancelled: false, promise: Promise.resolve() };
  variantTasks.set(mediaKey, state);
  state.promise = (async () => {
    try {
      await waitForIdleBackground();
      if (!state.cancelled) await work(() => state.cancelled);
    } catch {
      // Optimising copies is best effort; the preserved original and preview remain usable.
    } finally {
      if (variantTasks.get(mediaKey) === state) variantTasks.delete(mediaKey);
    }
  })();
  return state.promise;
}

async function variantsAlreadyComplete(mediaKey: string): Promise<boolean> {
  try {
    return (await readMediaMeta(mediaKey))?.complete === true;
  } catch {
    return false;
  }
}

/** Build missing resolution copies for a custom picture in the background. */
export async function ensureCustomWallpaperVariants(id: string, preferredLongEdge?: number): Promise<void> {
  const mediaKey = customWallpaperMediaKey(id);
  if (await variantsAlreadyComplete(mediaKey)) return;
  await runVariantTask(mediaKey, async (cancelled) => {
    const entry = readCustomWallpaper(customWallpaperValue(id));
    if (!entry || entry.kind !== "image" || cancelled()) return;
    await generateWallpaperVariants(
      mediaKey,
      async () => {
        if (cancelled()) return null;
        const original = await readCustomWallpaperOriginal(id).catch(() => null);
        if (original) return original;
        if (!entry.image.startsWith("data:image/")) return null;
        const source = dataUrlToBlob(entry.image);
        await saveCustomWallpaperOriginal(id, source).catch(() => undefined);
        return source;
      },
      () => Boolean(readCustomWallpaper(customWallpaperValue(id))),
      preferredLongEdge,
      cancelled
    );
  });
}

/** Build missing resolution copies for a bundled photo in the background. */
export async function ensureBundledWallpaperVariants(value: string, preferredLongEdge?: number): Promise<void> {
  const source = bundledWallpaperSource(value);
  if (!source) return;
  const mediaKey = source.mediaKey;
  if (await variantsAlreadyComplete(mediaKey)) return;
  await runVariantTask(mediaKey, async (cancelled) => {
    await generateWallpaperVariants(
      mediaKey,
      async () => {
        if (cancelled()) return null;
        const response = await fetch(source.url, { cache: "force-cache", credentials: "same-origin" });
        if (!response.ok) return null;
        return response.blob();
      },
      () => Boolean(bundledWallpaperSource(value)),
      preferredLongEdge,
      cancelled
    );
  });
}
