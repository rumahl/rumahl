import { describe, expect, test } from "vitest";
import { compareVersions, checkStoreUpdates, findUpdates } from "./updates";
import type { InstalledApp } from "./client";
import type { StoreAppEntry } from "../store/sources";
import type { ShellRequest } from "../snapshot-client";

function entry(id: string, version: string, sourceId = "https://store.example/index.json"): StoreAppEntry {
  return {
    sourceId,
    sourceName: "Example",
    id,
    title: id,
    version,
    summary: "",
    publisher: "Example",
    developer: "Example",
    signed: true,
    packageUrl: `https://store.example/${id}-${version}.json`,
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
  };
}

function installed(id: string, version: string, overrides: Partial<InstalledApp> = {}): InstalledApp {
  return { id, installationId: `installation-${id}`, title: id, version, launchable: true, runtime: "web", ...overrides };
}

describe("store updates", () => {
  test("compares numeric versions and ignores pre-release suffixes", () => {
    expect(compareVersions("1.2.0", "1.10.0")).toBe(-1);
    expect(compareVersions("2.0", "2.0.0")).toBe(0);
    expect(compareVersions("v1.3.0", "1.2.9")).toBe(1);
    expect(compareVersions("1.0.0-beta.2", "1.0.0")).toBe(0);
  });

  test("reports only newer versions and prefers the highest source", () => {
    const updates = findUpdates(
      [installed("notes", "1.0.0"), installed("clock", "2.0.0"), installed("gone", "1.0.0")],
      [entry("notes", "1.1.0"), entry("notes", "1.2.0", "https://other.example/index.json"), entry("clock", "2.0.0"), entry("tasks", "3.0.0")]
    );
    expect(updates.map((update) => [update.appId, update.version])).toEqual([["notes", "1.2.0"]]);
  });

  test("skips revoked apps", () => {
    const updates = findUpdates([installed("notes", "1.0.0", { revoked: true })], [entry("notes", "2.0.0")]);
    expect(updates).toHaveLength(0);
  });
});

describe("server-side update checks", () => {
  test("maps the OS result into store updates", async () => {
    const request = (async () => new Response(JSON.stringify({
      checkVersion: 1,
      failed: [],
      updates: [{
        appId: "com.example.notes",
        title: "Notes",
        sourceId: "https://store.example/index.json",
        sourceName: "Example",
        version: "1.2.0",
        installedVersion: "1.0.0",
        packageUrl: "https://store.example/notes-1.2.0.json"
      }]
    }), { status: 200, headers: { "content-type": "application/json" } })) as unknown as ShellRequest;
    const updates = await checkStoreUpdates(request, [], [], { force: true });
    expect(updates).toHaveLength(1);
    expect(updates[0]).toMatchObject({ appId: "com.example.notes", version: "1.2.0", installedVersion: "1.0.0" });
    expect(updates[0]?.entry.packageUrl).toBe("https://store.example/notes-1.2.0.json");
  });

  test("reports a failed check", async () => {
    const request = (async () => new Response(null, { status: 503 })) as unknown as ShellRequest;
    const updates = await checkStoreUpdates(request, [], [], { force: true });
    expect(updates).toHaveLength(0);
  });
});
