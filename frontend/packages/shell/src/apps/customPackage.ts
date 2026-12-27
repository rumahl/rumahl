import type { PackageFile } from "./client";

const MAX_ZIP_BYTES = 64 * 1024 * 1024;
const MAX_PACKAGE_FILES = 2048;
const MAX_PACKAGE_BYTES = 32 * 1024 * 1024;

export type CustomPackageErrorCode = "invalid" | "too-large";

export class CustomPackageError extends Error {
  readonly code: CustomPackageErrorCode;

  constructor(code: CustomPackageErrorCode) {
    super(code === "too-large" ? "custom app package is too large" : "invalid custom app package");
    this.name = "CustomPackageError";
    this.code = code;
  }
}

export interface CustomPackageZip {
  files: PackageFile[];
  appId: string;
  title: string;
  version: string;
  signed: boolean;
  fileCount: number;
  totalBytes: number;
}

const decoder = new TextDecoder();

function invalid(): never {
  throw new CustomPackageError("invalid");
}

function normalizeEntryName(name: string): string {
  const normalized = name.replace(/\\/g, "/");
  if (!normalized || normalized.startsWith("/")) invalid();
  const segments = normalized.split("/");
  if (segments.some((segment) => segment === "" || segment === "." || segment === "..")) invalid();
  return normalized;
}

function ignoredEntry(name: string): boolean {
  const segments = name.split("/");
  return segments.includes("__MACOSX") || segments[segments.length - 1] === ".DS_Store";
}

async function readLimited(stream: ReadableStream<Uint8Array>, maxBytes: number): Promise<Uint8Array> {
  const reader = stream.getReader();
  const chunks: Uint8Array[] = [];
  let total = 0;
  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      total += value.byteLength;
      if (total > maxBytes) {
        await reader.cancel();
        throw new CustomPackageError("too-large");
      }
      chunks.push(value);
    }
  } finally {
    reader.releaseLock();
  }
  const out = new Uint8Array(total);
  let offset = 0;
  for (const chunk of chunks) {
    out.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return out;
}

async function readZipEntries(buffer: ArrayBuffer): Promise<Map<string, Uint8Array>> {
  if (buffer.byteLength < 22 || buffer.byteLength > MAX_ZIP_BYTES) {
    if (buffer.byteLength > MAX_ZIP_BYTES) throw new CustomPackageError("too-large");
    invalid();
  }
  const view = new DataView(buffer);
  let end = -1;
  for (let offset = buffer.byteLength - 22; offset >= Math.max(0, buffer.byteLength - 65557); offset -= 1) {
    if (view.getUint32(offset, true) === 0x06054b50) {
      end = offset;
      break;
    }
  }
  if (end < 0) invalid();
  const disk = view.getUint16(end + 4, true);
  const centralDisk = view.getUint16(end + 6, true);
  const count = view.getUint16(end + 10, true);
  const centralSize = view.getUint32(end + 12, true);
  const centralOffset = view.getUint32(end + 16, true);
  if (disk !== 0 || centralDisk !== 0 || count === 0xffff || centralSize === 0xffffffff || centralOffset === 0xffffffff) {
    invalid();
  }
  if (count === 0 || count > MAX_PACKAGE_FILES + 32) invalid();
  if (centralOffset + centralSize > buffer.byteLength) invalid();

  const files = new Map<string, Uint8Array>();
  let total = 0;
  let cursor = centralOffset;
  for (let index = 0; index < count; index += 1) {
    if (cursor + 46 > buffer.byteLength || view.getUint32(cursor, true) !== 0x02014b50) invalid();
    const flags = view.getUint16(cursor + 8, true);
    const method = view.getUint16(cursor + 10, true);
    const compressed = view.getUint32(cursor + 20, true);
    const uncompressed = view.getUint32(cursor + 24, true);
    const nameLength = view.getUint16(cursor + 28, true);
    const extraLength = view.getUint16(cursor + 30, true);
    const commentLength = view.getUint16(cursor + 32, true);
    const local = view.getUint32(cursor + 42, true);
    if (cursor + 46 + nameLength + extraLength + commentLength > buffer.byteLength) invalid();
    if (flags & 0x1) invalid();
    if (method !== 0 && method !== 8) invalid();
    const name = normalizeEntryName(decoder.decode(new Uint8Array(buffer, cursor + 46, nameLength)));
    cursor += 46 + nameLength + extraLength + commentLength;
    if (name.endsWith("/")) continue;
    if (ignoredEntry(name)) continue;
    if (files.has(name)) invalid();
    if (files.size >= MAX_PACKAGE_FILES) throw new CustomPackageError("too-large");
    if (local + 30 > buffer.byteLength || view.getUint32(local, true) !== 0x04034b50) invalid();
    const localNameLength = view.getUint16(local + 26, true);
    const localExtraLength = view.getUint16(local + 28, true);
    const start = local + 30 + localNameLength + localExtraLength;
    if (start + compressed > buffer.byteLength) invalid();
    if (uncompressed > MAX_PACKAGE_BYTES || total + uncompressed > MAX_PACKAGE_BYTES) {
      throw new CustomPackageError("too-large");
    }
    const raw = new Uint8Array(buffer, start, compressed);
    let bytes: Uint8Array;
    if (method === 0) {
      bytes = raw.slice();
    } else {
      try {
        const stream = new Blob([raw]).stream().pipeThrough(new DecompressionStream("deflate-raw"));
        bytes = await readLimited(stream, MAX_PACKAGE_BYTES - total);
      } catch (error) {
        if (error instanceof CustomPackageError) throw error;
        invalid();
      }
    }
    total += bytes.byteLength;
    if (total > MAX_PACKAGE_BYTES) throw new CustomPackageError("too-large");
    files.set(name, bytes);
  }
  return files;
}

function encodeBase64(bytes: Uint8Array): string {
  let binary = "";
  const chunk = 0x8000;
  for (let offset = 0; offset < bytes.byteLength; offset += chunk) {
    const part = bytes.subarray(offset, Math.min(bytes.byteLength, offset + chunk));
    binary += String.fromCharCode(...part);
  }
  return btoa(binary);
}

function validateRelativePath(path: string): string {
  if (!path || path.length > 1024) invalid();
  if (path.split("/").some((segment) => segment === "" || segment === "." || segment === "..")) invalid();
  return path;
}

/**
 * Reads a custom app ZIP into the package upload representation. The archive
 * contains `package.json` at its root (or inside one top-level folder) together
 * with the payload files it lists. A signature is optional; the caller shows
 * an explicit unverified-custom-app warning before uploading.
 */
export async function readCustomPackageZip(file: File): Promise<CustomPackageZip> {
  if (file.size > MAX_ZIP_BYTES) throw new CustomPackageError("too-large");
  let entries: Map<string, Uint8Array>;
  try {
    entries = await readZipEntries(await file.arrayBuffer());
  } catch (error) {
    if (error instanceof CustomPackageError) throw error;
    invalid();
  }
  const manifests = [...entries.keys()].filter((name) => name === "package.json" || name.endsWith("/package.json"));
  if (manifests.length !== 1) invalid();
  const manifestPath = manifests[0]!;
  const prefix = manifestPath.slice(0, -"package.json".length);
  if (prefix && prefix.split("/").filter(Boolean).length > 1) invalid();

  const files = new Map<string, Uint8Array>();
  for (const [name, bytes] of entries) {
    if (prefix && !name.startsWith(prefix)) invalid();
    const relative = validateRelativePath(prefix ? name.slice(prefix.length) : name);
    if (files.has(relative)) invalid();
    files.set(relative, bytes);
  }
  const manifestBytes = files.get("package.json");
  if (!manifestBytes) invalid();
  let manifest: unknown;
  try {
    manifest = JSON.parse(decoder.decode(manifestBytes));
  } catch {
    invalid();
  }
  if (!manifest || typeof manifest !== "object" || Array.isArray(manifest)) invalid();
  const app = (manifest as Record<string, unknown>).app;
  if (!app || typeof app !== "object" || Array.isArray(app)) invalid();
  const appObject = app as Record<string, unknown>;
  const appId = appObject.appId;
  const title = appObject.displayName;
  const version = appObject.version;
  if (typeof appId !== "string" || !appId.trim() || appId.length > 255 ||
      typeof title !== "string" || !title.trim() || title.length > 256 ||
      typeof version !== "string" || !version.trim() || version.length > 128) {
    invalid();
  }
  const totalBytes = [...files.values()].reduce((sum, bytes) => sum + bytes.byteLength, 0);
  const uploaded: PackageFile[] = [...files.entries()]
    .sort(([left], [right]) => left.localeCompare(right))
    .map(([path, bytes]) => ({ path, content: encodeBase64(bytes) }));
  return {
    files: uploaded,
    appId,
    title: title.trim(),
    version,
    signed: files.has("package.sig.json"),
    fileCount: uploaded.length,
    totalBytes,
  };
}
