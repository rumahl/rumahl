import { createHash } from "node:crypto";
import { describe, expect, test } from "vitest";
import type { ShellRequest } from "../snapshot-client";
import { fetchStoreAppDetail, fetchStoreDocument, formatCertificateFingerprint, isLocalDeveloperStore, OFFICIAL_STORE_INDEX_URL, parseStoreIndex, parseStorePackage, storeImageUrl, storeSourceKind, UntrustedCertificateError } from "./sources";

const source = { id: "https://store.example/index.json", name: "Example", url: "https://store.example/index.json", enabled: true };

describe("store source protocol", () => {
  test.each([true, false])("reports received bytes while streaming (known total: %s)", async (knownTotal) => {
    const encoder = new TextEncoder();
    const prefix = encoder.encode('{"title":"');
    const suffix = encoder.encode('Grüße"}');
    const total = prefix.length + suffix.length;
    let stream!: ReadableStreamDefaultController<Uint8Array>;
    const request: ShellRequest = async (input) => {
      expect(String(input)).toContain("&stream=true");
      return new Response(new ReadableStream({
        start(controller) { stream = controller; stream.enqueue(prefix); },
      }), { headers: knownTotal ? { "content-length": String(total) } : {} });
    };
    const seen: { received: number; total: number | null }[] = [];
    const result = fetchStoreDocument(request, "https://store.example/package.json", new AbortController().signal, 1024, (progress) => {
      seen.push(progress);
      if (progress.received === prefix.length) {
        stream.enqueue(suffix);
        stream.close();
      }
    });
    await expect(result).resolves.toEqual({ title: "Grüße" });
    expect(seen).toContainEqual({ received: prefix.length, total: knownTotal ? total : null });
    expect(seen.at(-1)).toEqual({ received: total, total: knownTotal ? total : null });
  });

  test("does not accept an incomplete package with an advertised size", async () => {
    const request: ShellRequest = async () => new Response("{}", { headers: { "content-length": "10" } });
    await expect(fetchStoreDocument(request, "https://store.example/package.json", new AbortController().signal, 1024, () => {}))
      .rejects.toThrow("store download incomplete");
  });

  test("parses and resolves a store index", () => {
    const index = parseStoreIndex({
      storeVersion: 1,
      name: "Example Store",
      apps: [{ id: "com.example.notes", title: "Notes", version: "1.0.0", summary: "Local notes", publisher: "Example", packageUrl: "./notes.package.json" }]
    }, source);
    expect(index.name).toBe("Example Store");
    expect(index.apps[0]).toMatchObject({ sourceId: source.id, sourceName: "Example", packageUrl: "https://store.example/notes.package.json" });
  });

  test("parses version history and resolves per-release package URLs", () => {
    const index = parseStoreIndex({
      storeVersion: 1,
      name: "Example Store",
      apps: [{
        id: "com.example.notes", title: "Notes", version: "2.0.0", packageUrl: "packages/2.0.0.json",
        versionHistory: [
          { version: "2.0.0", releaseNotes: "new", packageUrl: "packages/2.0.0.json", signed: true },
          { version: "1.0.0", releaseNotes: "old", packageUrl: "packages/1.0.0.json", signed: true },
          { version: "1.0.0", releaseNotes: "duplicate" },
          { version: "0.9.0", packageUrl: "http://store.example/unsafe.json" }
        ]
      }]
    }, source);
    expect(index.apps[0]?.versionHistory).toEqual([
      { version: "2.0.0", releaseNotes: "new", packageUrl: "https://store.example/packages/2.0.0.json", signed: true },
      { version: "1.0.0", releaseNotes: "old", packageUrl: "https://store.example/packages/1.0.0.json", signed: true },
      { version: "0.9.0", releaseNotes: "" }
    ]);
  });

  test("parses required apps and capabilities without trusting unbounded text", () => {
    const index = parseStoreIndex({
      storeVersion: 1,
      name: "Example Store",
      apps: [{
        id: "com.example.browser", title: "Browser", version: "1.0.0", packageUrl: "./browser.package.json",
        requires: [
          { appId: "com.rumahl.linux-runtime", role: "runtime" },
          { capability: "com.rumahl.streaming.v1", role: "service", minVersion: "1.2.0" },
          { appId: "not an app id", role: "runtime" },
          "com.rumahl.streaming",
          { appId: "com.rumahl.linux-runtime", role: "runtime" },
          { appId: "../escape" },
          { role: "runtime" }
        ]
      }]
    }, source);
    expect(index.apps[0]?.requires).toEqual([
      { appId: "com.rumahl.linux-runtime", role: "runtime" },
      { capability: "com.rumahl.streaming.v1", role: "service", minVersion: "1.2.0" },
      { appId: "com.rumahl.streaming" }
    ]);
  });

  test("parses release lines and per-release security metadata", () => {
    const index = parseStoreIndex({
      storeVersion: 1,
      name: "Example Store",
      apps: [{
        id: "com.example.notes", title: "Notes", version: "3.2.0", packageUrl: "packages/3.2.0.json",
        releaseLines: [
          { id: "3", label: "3", channel: "stable", version: "3.2.0", status: "active", maintained: true, recommended: true, publishedAt: "2026-11-18", packageUrl: "packages/3.2.0.json" },
          { id: "2", label: "2", channel: "stable", version: "2.9.1", status: "eol", maintained: false, until: "2026-06-01" },
          { id: "bad with spaces", label: "Bad", version: "1.0.0" }
        ],
        versionHistory: [{
          version: "3.2.0", line: "3", channel: "stable", releaseNotes: "Fixes", publishedAt: "2026-11-18",
          packageUrl: "packages/3.2.0.json", releaseNotesUrl: "https://example.com/notes/3.2.0",
          security: { advisory: "GHSA-xxxx", severity: "high", summary: "A fix" },
          advisories: [{ id: "GHSA-old", severity: "medium", summary: "Old issue", fixed: "3.2.0", url: "https://example.com/advisory" }]
        }]
      }]
    }, source);
    const entry = index.apps[0];
    expect(entry?.releaseLines).toEqual([
      expect.objectContaining({ id: "3", label: "3", channel: "stable", version: "3.2.0", status: "active", maintained: true, recommended: true }),
      expect.objectContaining({ id: "2", label: "2", channel: "stable", version: "2.9.1", status: "eol", maintained: false, until: "2026-06-01" })
    ]);
    expect(entry?.versionHistory[0]).toMatchObject({
      version: "3.2.0", line: "3", channel: "stable", releaseNotesUrl: "https://example.com/notes/3.2.0",
      security: { advisory: "GHSA-xxxx", severity: "high", summary: "A fix" },
      vulnerable: true,
      advisories: [{ id: "GHSA-old", severity: "medium", summary: "Old issue", fixed: "3.2.0", url: "https://example.com/advisory" }]
    });
  });

  test("parses container services and their dependencies", () => {
    const index = parseStoreIndex({
      storeVersion: 1,
      name: "Example Store",
      apps: [{
        id: "app.example.photos", title: "Photos", version: "1.0.0", packageUrl: "packages/photos.json",
        services: [
          { id: "app", image: "ghcr.io/example/photos@sha256:abc", dependsOn: ["database", "cache"] },
          { id: "database", image: "docker.io/library/postgres@sha256:def", kind: "postgresql", shareable: true, minVersion: "16" },
          { id: "cache", image: "docker.io/valkey/valkey@sha256:ghi", kind: "valkey", shareable: true },
          { id: "bad id", image: "docker.io/example/bad" }
        ]
      }]
    }, source);
    expect(index.apps[0]?.services).toEqual([
      { id: "app", image: "ghcr.io/example/photos@sha256:abc", shareable: false, dependsOn: ["database", "cache"] },
      { id: "database", image: "docker.io/library/postgres@sha256:def", kind: "postgresql", shareable: true, minVersion: "16" },
      { id: "cache", image: "docker.io/valkey/valkey@sha256:ghi", kind: "valkey", shareable: true }
    ]);
  });

  test("only the official store may show or carry system entries", () => {
    const index = {
      storeVersion: 1,
      name: "Store",
      apps: [
        { id: "com.rumahl.streaming", title: "rumahl Display Engine", version: "1.0.0", packageUrl: "https://store.rumahl.com/streaming.json", system: "service" },
        { id: "com.example.notes", title: "Notes", version: "1.0.0", packageUrl: "https://store.rumahl.com/notes.json" }
      ]
    };
    const official = { id: "https://store.rumahl.com/api/catalog", name: "Official", url: "https://store.rumahl.com/api/catalog", enabled: true };
    expect(parseStoreIndex(index, official).apps.map((entry) => entry.id)).toEqual(["com.rumahl.streaming", "com.example.notes"]);
    expect(parseStoreIndex(index, official).apps[0]?.system).toBe("service");
    const community = { ...official, id: "https://copy.example/catalog", url: "https://copy.example/catalog" };
    expect(parseStoreIndex(index, community).apps.map((entry) => entry.id)).toEqual(["com.example.notes"]);
    expect(() => parseStoreIndex({ ...index, apps: [{ ...index.apps[0], system: "daemon" }] }, official)).toThrow();
  });

  test("allows system entries from a local HTTPS developer store in development", () => {
    const local = { id: "https://127.0.0.1:8787/site/store.json", name: "Local", url: "https://127.0.0.1:8787/site/store.json", enabled: true };
    const index = {
      storeVersion: 1,
      name: "Local Store",
      apps: [{ id: "com.rumahl.streaming", title: "rumahl Display Engine", version: "1.0.0", packageUrl: "https://127.0.0.1:8787/site/packages/streaming-engine.package.json", system: "service" }]
    };
    expect(isLocalDeveloperStore(local)).toBe(true);
    expect(isLocalDeveloperStore("https://127.0.0.1:8787/other.json")).toBe(false);
    expect(parseStoreIndex(index, local).apps[0]?.system).toBe("service");
  });

  test("loads an immutable app detail file and checks its hash", async () => {
    const detail = {
      id: "com.example.notes", title: "Notes", version: "1.0.0", packageUrl: "https://store.example/packages/1.0.0.json",
      versionHistory: [{ version: "1.0.0", releaseNotes: "fixed", packageUrl: "https://store.example/packages/1.0.0.json" }],
    };
    const body = JSON.stringify(detail);
    const sha = createHash("sha256").update(body).digest("hex");
    const index = parseStoreIndex({
      storeVersion: 1, name: "Example Store", apps: [{
        id: "com.example.notes", title: "Notes", version: "1.0.0", packageUrl: "https://store.example/packages/1.0.0.json",
        detailUrl: `https://store.example/catalog/apps/com.example.notes/${sha}.json`, detailSha256: sha, detailBytes: Buffer.byteLength(body),
      }],
    }, source);
    const request = (async () => new Response(body, { status: 200 })) as ShellRequest;
    const loaded = await fetchStoreAppDetail(request, source, index.apps[0]!, new AbortController().signal);
    expect(loaded.versionHistory).toHaveLength(1);
    await expect(fetchStoreAppDetail((async () => new Response(body.replace("fixed", "tampered"), { status: 200 })) as ShellRequest, source, index.apps[0]!, new AbortController().signal)).rejects.toThrow(/hash/);
  });

  test("rejects insecure package URLs and duplicate app ids", () => {
    expect(() => parseStoreIndex({ storeVersion: 1, name: "Bad", apps: [{ id: "com.example.notes", title: "Notes", version: "1", packageUrl: "http://store.example/notes.json" }] }, source)).toThrow();
    expect(() => parseStoreIndex({ storeVersion: 1, name: "Bad", apps: [
      { id: "com.example.notes", title: "Notes", version: "1", packageUrl: "https://store.example/notes.json" },
      { id: "com.example.notes", title: "Notes 2", version: "2", packageUrl: "https://store.example/notes2.json" }
    ] }, source)).toThrow();
  });

  test("accepts a package document and rejects traversal paths", () => {
    expect(parseStorePackage({ packageVersion: 1, files: [{ path: "package.json", content: "e30=" }] })).toHaveLength(1);
    expect(() => parseStorePackage({ packageVersion: 1, files: [{ path: "../package.json", content: "e30=" }] })).toThrow();
    expect(() => parseStorePackage({ packageVersion: 1, files: [{ path: "package.json", content: "not base64!" }] })).toThrow();
  });
});

describe("store source kind", () => {
  test("marks the canonical store host as official", () => {
    expect(storeSourceKind("https://store.rumahl.com/api/catalog")).toBe("official");
    expect(storeSourceKind("https://STORE.RUMAHL.COM/index.json")).toBe("official");
    expect(storeSourceKind("https://store.rumahl.com./index.json")).toBe("official");
    expect(storeSourceKind(OFFICIAL_STORE_INDEX_URL)).toBe("official");
  });

  test("treats every other source as a community store", () => {
    expect(storeSourceKind("https://community.example/index.json")).toBe("community");
    expect(storeSourceKind("https://store.rumahl.com.evil.example/index.json")).toBe("community");
    expect(storeSourceKind("https://www.store.rumahl.com/index.json")).toBe("community");
    expect(storeSourceKind("https://store.rumahl.com:8443/index.json")).toBe("community");
    expect(storeSourceKind("https://user@store.rumahl.com/index.json")).toBe("community");
    expect(storeSourceKind(undefined)).toBe("community");
  });
});

describe("store discovery metadata", () => {
  test("parses optional themes and editorial content", () => {
    const index = parseStoreIndex({
      storeVersion: 1,
      name: "Example Store",
      apps: [{ id: "com.example.notes", title: "Notes", version: "1.0.0", packageUrl: "https://store.example/notes.package.json" }],
      themes: [{
        id: "com.example.paper", title: "Paper", summary: "Warm paper", modes: ["light", "dark"], categories: ["Warm"],
        iconUrl: "https://store.example/paper.png", screenshots: ["https://store.example/paper-shot.png"], featured: true
      }],
      editorial: {
        featured: ["com.example.notes", "missing.app"],
        popular: ["com.example.notes"],
        recent: ["com.example.notes"],
        feature: { eyebrow: "Your cloud", title: "Make it yours", summary: "Tools for home", cta: "Browse apps", target: "All Apps", appIds: ["com.example.notes"] },
        collections: [{ id: "home", title: "A better home", summary: "Core apps", category: "Productivity", image: "https://store.example/cover.png" }]
      }
    }, source);
    expect(index.themes[0]).toMatchObject({ sourceId: source.id, sourceName: "Example", title: "Paper", modes: ["light", "dark"], featured: true });
    expect(index.editorial).toMatchObject({
      featured: ["com.example.notes"],
      popular: ["com.example.notes"],
      recent: ["com.example.notes"]
    });
    expect(index.editorial?.feature?.appIds).toEqual(["com.example.notes"]);
    expect(index.editorial?.collections[0]).toMatchObject({ id: "home", title: "A better home", category: "Productivity", image: "https://store.example/cover.png" });
  });
});

describe("store certificate trust", () => {
  test("surfaces an explicit certificate decision instead of a generic error", async () => {
    const request = (async () => new Response(JSON.stringify({
      storeError: "untrusted-certificate",
      host: "127.0.0.1",
      fingerprint: "ab".repeat(32),
      algorithm: "sha256"
    }), { status: 428, headers: { "content-type": "application/json" } })) as unknown as ShellRequest;
    await expect(fetchStoreDocument(request, "https://127.0.0.1:8787/store.json", new AbortController().signal))
      .rejects.toBeInstanceOf(UntrustedCertificateError);
    expect(formatCertificateFingerprint("ab".repeat(32))).toMatch(/^AB(:AB){31}$/);
  });
});

describe("store metadata", () => {
  test("parses optional discovery metadata and same-origin artwork", () => {
    const index = parseStoreIndex({
      storeVersion: 1,
      name: "Example Store",
      apps: [{
        id: "com.example.notes", title: "Notes", version: "1.0.0", packageUrl: "notes.package.json",
        category: "Productivity", categories: ["Utilities", "Productivity"],
        rating: 4.76, downloads: 18400, featured: true,
        permissions: ["Read personal files", "Show notifications"],
        iconUrl: "./media/tones-icon.png",
        screenshots: ["/media/notes.png", "https://cdn.example/shot.png", "http://store.example/plain.png"]
      }]
    }, source);
    expect(index.apps[0]).toMatchObject({
      categories: ["Productivity", "Utilities"], rating: 4.8, downloads: 18400, featured: true,
      permissions: ["Read personal files", "Show notifications"],
      iconUrl: "https://store.example/media/tones-icon.png",
      screenshots: ["https://store.example/media/notes.png"]
    });
    expect(storeImageUrl("https://store.example/media/notes.png"))
      .toBe("/api/v1/shell/store/image?url=https%3A%2F%2Fstore.example%2Fmedia%2Fnotes.png");
  });

  test("parses AI provenance and the developer info box for app details", () => {
    const index = parseStoreIndex({
      storeVersion: 1,
      name: "Example Store",
      apps: [
        {
          id: "com.example.ai", title: "AI App", version: "1.0.0", packageUrl: "ai.json",
          ai: true,
          infoBox: { title: "Beta notice", body: "Please **read** this first.", tone: "warning" }
        },
        {
          id: "com.example.plain", title: "Plain App", version: "1.0.0", packageUrl: "plain.json",
          developerInfo: "A plain developer note."
        },
        {
          id: "com.example.empty", title: "Empty", version: "1.0.0", packageUrl: "empty.json",
          infoBox: { title: "Nothing", body: "   " }
        }
      ]
    }, source);
    expect(index.apps[0]).toMatchObject({
      ai: true,
      infoBox: { title: "Beta notice", body: "Please **read** this first.", tone: "warning" }
    });
    expect(index.apps[1]?.infoBox).toEqual({ body: "A plain developer note." });
    expect(index.apps[1]?.ai).toBeUndefined();
    expect(index.apps[2]?.infoBox).toBeUndefined();
  });

  test("parses browser distribution, provenance and alpha metadata", () => {
    const index = parseStoreIndex({
      storeVersion: 1,
      name: "Example Store",
      apps: [{
        id: "com.google.chrome",
        title: "Google Chrome",
        version: "Alpha 1",
        packageUrl: "https://dl.google.com/linux/chrome/deb/",
        developer: "Google LLC",
        maintainer: "rumahl Community",
        license: "Proprietary",
        alpha: true,
        distribution: {
          type: "upstream",
          redistribution: false,
          source: "https://dl.google.com/linux/chrome/deb/",
          package: "google-chrome-stable",
          terms: "https://www.google.com/chrome/terms/"
        }
      }]
    }, source);
    expect(index.apps[0]).toMatchObject({
      developer: "Google LLC",
      maintainer: "rumahl Community",
      license: "Proprietary",
      alpha: true,
      distribution: {
        type: "upstream",
        redistribution: false,
        source: "https://dl.google.com/linux/chrome/deb/",
        package: "google-chrome-stable",
        terms: "https://www.google.com/chrome/terms/"
      }
    });
  });

  test("accepts an external listing without a signed package", () => {
    const index = parseStoreIndex({
      storeVersion: 1,
      name: "Example Store",
      apps: [{
        id: "com.example.browser",
        title: "Vendor Browser",
        version: "1",
        distribution: {
          type: "external",
          redistribution: false,
          source: "https://vendor.example/download",
          terms: "https://vendor.example/terms"
        }
      }]
    }, source);
    expect(index.apps[0]).toMatchObject({
      packageUrl: "https://vendor.example/download",
      distribution: { type: "external", redistribution: false }
    });
  });

  test("ignores an unknown distribution type without rejecting the app", () => {
    const index = parseStoreIndex({
      storeVersion: 1,
      name: "Example Store",
      apps: [{
        id: "com.example.notes", title: "Notes", version: "1", packageUrl: "./notes.json",
        distribution: { type: "mystery", redistribution: true }
      }]
    }, source);
    expect(index.apps[0]?.distribution).toBeUndefined();
  });

  test("ignores invalid optional metadata without rejecting the source", () => {
    const index = parseStoreIndex({
      storeVersion: 1,
      name: "Example Store",
      apps: [{
        id: "com.example.notes", title: "Notes", version: "1.0.0", packageUrl: "notes.package.json",
        rating: 8, downloads: -1, featured: "yes", categories: ["Valid", 42, ""],
        iconUrl: "https://cdn.example/icon.png", screenshots: "not-a-list"
      }]
    }, source);
    expect(index.apps[0]).toMatchObject({
      categories: ["Valid"], rating: null, downloads: null, featured: false,
      permissions: [], iconUrl: null, screenshots: []
    });
  });
});

 test("bounds optional product descriptions and ignores non-text release notes", () => {
   const app = { id: "com.example.notes", title: "Notes", version: "1", packageUrl: "./notes.json" };
   const index = parseStoreIndex({ storeVersion: 1, name: "Example", apps: [{ ...app, description: "a".repeat(13000), releaseNotes: { html: "untrusted" } }] }, source);
   expect(index.apps[0]?.description).toHaveLength(12000);
   expect(index.apps[0]?.releaseNotes).toBe("");
   const legacy = parseStoreIndex({ storeVersion: 1, name: "Example", apps: [app] }, source);
   expect(legacy.apps[0]?.description).toBe("");
 });
