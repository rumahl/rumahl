import { describe, expect, it } from "vitest";
import type { ShellRequest } from "../snapshot-client";
import type { AppActionError } from "./client";
import { controlAppRuntime, fetchAppLogs, fetchAppRuntime, fetchAppServicePorts, importPackage, invokeCapability, launchApp, parseAppData, parseAppLogs, parseAppServicePorts, parseAppSettings, parseCapabilityInvocation, parseCatalog, parseImport, parseLaunch, parseSurfaceFrame, requestSurfaceFrame, SafeModeError, uninstallApp, updateAppServicePorts } from "./client";
import { CustomPackageError, readCustomPackageZip } from "./customPackage";
const app = { id: "com.rumahl.notes", installationId: "01990000-0000-7000-8000-000000000001", title: "Notes", version: "1.0.0", launchable: true };
const lease = "a".repeat(64);
const launch = { launchVersion: 1, id: app.id, installationId: app.installationId, lease, frameUrl: `https://${app.installationId}.apps.localhost:8443/launch/${lease}/web/index.html`, renewAfterSeconds: 30 };
const surfaceFrame = { frameVersion: 1, surfaceId: "com.rumahl.notes.desktop", appId: app.id, installationId: app.installationId, lease, frameUrl: `https://${app.installationId}.apps.localhost:8443/launch/${lease}/web/surface.html`, renewAfterSeconds: 30 };
const settings = {
  settingsVersion: 1,
  id: app.id,
  installationId: app.installationId,
  manifest: [
    { key: "server.url", title: "Server URL", description: "Backend endpoint", type: "text", required: true, options: [] },
    { key: "mode", title: "Mode", description: null, type: "select", required: false, options: [{ value: "fast", label: "Fast" }] },
    { key: "ha.token", title: "Access token", description: null, type: "secret", required: false, options: [] },
  ],
  values: { "server.url": "http://ha.local:8123", mode: "fast" },
  secrets: ["ha.token"],
  extended: null,
};
describe("installed app contracts", () => {
  it("projects only public metadata and rejects duplicate identities or incompatible schemas", () => {
    expect(parseCatalog({ catalogVersion: 1, apps: [{ ...app, internalPath: "/secret" }] })).toEqual([app]);
    for (const value of [{ catalogVersion: 2, apps: [] }, { catalogVersion: 1, apps: [app, app] }, { catalogVersion: 1, apps: [{ ...app, id: "../escape" }] }, { catalogVersion: 1, apps: [{ ...app, installationId: "legacy-install" }] }]) expect(() => parseCatalog(value)).toThrow();
  });
  it("accepts the platform's full 255-character app ID range", () => {
    const id = Array(4).fill("a".repeat(63)).join(".");
    expect(id.length).toBe(255);
    expect(parseCatalog({ catalogVersion: 1, apps: [{ ...app, id }] })[0]?.id).toBe(id);
    expect(() => parseCatalog({ catalogVersion: 1, apps: [{ ...app, id: `${id}a` }] })).toThrow();
  });
  it("binds a launch to the requested installation and a separate HTTPS app host", () => {
    expect(parseLaunch(launch, app, "https://localhost:8443")).toEqual({ kind: "web", frameUrl: launch.frameUrl, lease, renewAfterSeconds: 30 });
    for (const frameUrl of [launch.frameUrl.replace("https:", "http:"), launch.frameUrl.replace(`${app.installationId}.apps.localhost`, "localhost"), launch.frameUrl.replace(app.installationId, "01990000-0000-7000-8000-000000000002"), `${launch.frameUrl}?token=secret`, `${launch.frameUrl}#injected`, launch.frameUrl.replace(`/launch/${lease}/`, "/other/"), launch.frameUrl.replace("https://", "https://user:password@")]) expect(() => parseLaunch({ ...launch, frameUrl }, app, "https://localhost:8443")).toThrow();
    expect(() => parseLaunch({ ...launch, installationId: "other" }, app, "https://localhost:8443")).toThrow();
    expect(() => parseLaunch({ ...launch, renewAfterSeconds: 99999 }, app, "https://localhost:8443")).toThrow();
    const deviceFrame = { ...launch, frameUrl: `https://127.0.0.1:30443/launch/${lease}/` };
    expect(parseLaunch(deviceFrame, app, "https://127.0.0.1:8443")).toEqual({ kind: "web", frameUrl: deviceFrame.frameUrl, lease, renewAfterSeconds: 30 });
    expect(() => parseLaunch(deviceFrame, app, "https://localhost:8443")).toThrow();
    expect(() => parseLaunch({ ...deviceFrame, frameUrl: `https://127.0.0.1:8443/launch/${lease}/` }, app, "https://127.0.0.1:8443")).toThrow();
    const httpDeviceFrame = { ...launch, frameUrl: `http://127.0.0.1:30444/launch/${lease}/` };
    expect(parseLaunch(httpDeviceFrame, app, "http://127.0.0.1")).toEqual({ kind: "web", frameUrl: httpDeviceFrame.frameUrl, lease, renewAfterSeconds: 30 });
    expect(() => parseLaunch(httpDeviceFrame, app, "https://127.0.0.1")).toThrow();
  });
  it("parses a tagged stream launch without inventing a frame origin", () => {
    const session = "4485f47e-a1cd-4b7b-a7c2-203086be13f5";
    const stream = { launchVersion: 1, presentation: "stream", id: app.id, installationId: app.installationId, sessionId: session, title: "Desktop", guestChrome: true, windowBridge: true, renewAfterSeconds: 30 };
    expect(parseLaunch(stream, app, "https://localhost:8443")).toEqual({ kind: "stream", sessionId: session, title: "Desktop", guestChrome: true, windowBridge: true, renewAfterSeconds: 30 });
    expect(parseLaunch({ ...stream, subappStarted: true }, app, "https://localhost:8443")).toMatchObject({
      kind: "stream", subappStarted: true
    });
    expect(parseLaunch({ ...stream, guestChrome: undefined, windowBridge: undefined }, app, "https://localhost:8443")).toEqual({ kind: "stream", sessionId: session, title: "Desktop", guestChrome: false, windowBridge: false, renewAfterSeconds: 30 });
    for (const value of [{ ...stream, sessionId: "not-a-session" }, { ...stream, title: "" }, { ...stream, title: "x".repeat(129) }, { ...stream, presentation: "other" }, { ...stream, lease, frameUrl: launch.frameUrl }])
      expect(() => parseLaunch(value, app, "https://localhost:8443")).toThrow();
  });
  it("accepts declared capabilities and lifecycle, and rejects malformed ones", () => {
    const withMeta = { ...app, capabilities: ["com.rumahl.os.window", "com.rumahl.os.info"], systemCapabilities: ["com.rumahl.streaming.v1"], runtime: "container", lifecycle: "always-on", connectors: ["nextcloud"], system: "service" };
    expect(parseCatalog({ catalogVersion: 1, apps: [withMeta] })[0]).toMatchObject({ capabilities: ["com.rumahl.os.window", "com.rumahl.os.info"], systemCapabilities: ["com.rumahl.streaming.v1"], runtime: "container", lifecycle: "always-on", connectors: ["nextcloud"], system: "service" });
    expect(parseCatalog({ catalogVersion: 1, apps: [{ ...app }] })[0]?.capabilities).toBeUndefined();
    const cases = [
      { ...app, capabilities: "window" },
      { ...app, capabilities: [""] },
      { ...app, capabilities: ["x".repeat(300)] },
      { ...app, runtime: "docker" },
      { ...app, lifecycle: "sometimes" },
      { ...app, connectors: [1] },
      { ...app, connectors: ["x".repeat(65)] },
      { ...app, systemCapabilities: "com.rumahl.streaming.v1" },
      { ...app, systemCapabilities: [""] },
      { ...app, systemCapabilities: ["x".repeat(300)] },
      { ...app, system: "daemon" },
    ];
    for (const value of cases) expect(() => parseCatalog({ catalogVersion: 1, apps: [value] })).toThrow();
  });
  it("renders only typed manifest settings and rejects malformed declarations", () => {
    const parsed = parseAppSettings(settings);
    expect(parsed.manifest).toHaveLength(3);
    expect(parsed.manifest[0]).toMatchObject({ key: "server.url", type: "text", required: true, options: [] });
    expect(parsed.manifest[1]).toMatchObject({ type: "select", options: [{ value: "fast", label: "Fast" }] });
    expect(parsed.values).toEqual({ "server.url": "http://ha.local:8123", mode: "fast" });
    expect(parsed.secrets).toEqual(["ha.token"]);
    expect(parsed.extended).toBeNull();

    const cases = [
      { ...settings, settingsVersion: 2 },
      { ...settings, extended: [{ key: "x", value: "y" }] },
      { ...settings, manifest: [{ ...settings.manifest[0], type: "date" }] },
      { ...settings, values: { "ha.token": "leak" } },
      { ...settings, secrets: ["server.url"] },
      { ...settings, values: { "server.url": 5 } },
      { ...settings, manifest: [{ ...settings.manifest[0], key: "Bad Key" }] },
      { ...settings, manifest: [{ ...settings.manifest[0], required: "yes" }] },
      { ...settings, manifest: [settings.manifest[0], settings.manifest[0]] },
      { ...settings, manifest: [{ ...settings.manifest[0], type: "select", options: [] }] },
      { ...settings, manifest: [{ ...settings.manifest[0], options: [{ value: "a", label: "A" }] }] },
    ];
    for (const value of cases) expect(() => parseAppSettings(value)).toThrow();
  });
  it("reads and controls on-demand runtime state", async () => {
    const calls: { url: string; method: string; body: unknown }[] = [];
    const request = (async (url: string, init?: RequestInit) => {
      calls.push({ url, method: init?.method ?? "GET", body: init?.body ? JSON.parse(String(init.body)) : null });
      return new Response(JSON.stringify({ runtimeVersion: 1, id: app.id, installationId: app.installationId, state: "running" }), { status: 200, headers: { "content-type": "application/json" } });
    }) as unknown as ShellRequest;
    const signal = new AbortController().signal;
    expect((await fetchAppRuntime(request, app, signal)).state).toBe("running");
    expect((await controlAppRuntime(request, app, "start", signal)).state).toBe("running");
    await controlAppRuntime(request, app, "stop", signal);
    expect(calls.map((call) => call.url)).toEqual([
      `/api/v1/shell/apps/${app.id}/runtime?installationId=${app.installationId}`,
      `/api/v1/shell/apps/${app.id}/runtime`,
      `/api/v1/shell/apps/${app.id}/runtime`,
    ]);
    expect(calls[1]?.body).toMatchObject({ installationId: app.installationId, action: "start" });
    expect(calls[2]?.body).toMatchObject({ installationId: app.installationId, action: "stop" });
  });
  it("parses bounded container log pages and rejects malformed lines", async () => {
    const page = {
      logsVersion: 1,
      id: app.id,
      installationId: app.installationId,
      truncated: true,
      lines: [{ timestamp: "2026-12-15T18:20:01.274446869Z", stream: "stdout", service: "main", message: "ready" }],
    };
    expect(parseAppLogs(page, app)).toEqual({
      truncated: true,
      lines: [{ timestamp: "2026-12-15T18:20:01.274446869Z", stream: "stdout", service: "main", message: "ready" }],
    });
    for (const value of [
      { ...page, logsVersion: 2 },
      { ...page, installationId: "00000000-0000-7000-8000-000000000000" },
      { ...page, truncated: "yes" },
      { ...page, lines: [{ ...page.lines[0], stream: "stderr " }] },
      { ...page, lines: [{ ...page.lines[0], service: "" }] },
      { ...page, lines: [{ ...page.lines[0], message: "x".repeat(5001) }] },
    ]) expect(() => parseAppLogs(value, app)).toThrow();
    const calls: string[] = [];
    const request = (async (url: string) => {
      calls.push(url);
      return new Response(JSON.stringify(page), { status: 200, headers: { "content-type": "application/json" } });
    }) as unknown as ShellRequest;
    const result = await fetchAppLogs(request, app, { tail: 300, since: "2026-12-15T18:20:00Z", until: "2026-12-15T18:21:00Z" }, new AbortController().signal);
    expect(result.lines).toHaveLength(1);
    expect(calls[0]).toContain(`/api/v1/shell/apps/${app.id}/logs?`);
    expect(calls[0]).toContain("installationId=");
    expect(calls[0]).toContain("tail=300");
    expect(calls[0]).toContain("since=2026-12-15T18%3A20%3A00Z");
    expect(calls[0]).toContain("until=2026-12-15T18%3A21%3A00Z");
  });
  it("uninstalls through the app installation route", async () => {
    const calls: { url: string; method: string; body: unknown }[] = [];
    const request = (async (url: string, init?: RequestInit) => {
      calls.push({ url, method: init?.method ?? "GET", body: init?.body ? JSON.parse(String(init.body)) : null });
      return new Response(null, { status: 204 });
    }) as unknown as ShellRequest;
    await uninstallApp(request, app, new AbortController().signal);
    expect(calls).toEqual([{
      url: `/api/v1/shell/apps/${app.id}`,
      method: "DELETE",
      body: { installationId: app.installationId },
    }]);
  });
  it("posts a capability invocation and parses the outcome", async () => {
    const calls: { url: string; body: unknown }[] = [];
    const request = (async (url: string, init?: RequestInit) => {
      calls.push({ url, body: init?.body ? JSON.parse(String(init.body)) : null });
      return new Response(JSON.stringify({ capabilityVersion: 1, outcome: "invoked", result: { answer: 42 } }), { status: 200, headers: { "content-type": "application/json" } });
    }) as unknown as ShellRequest;
    const signal = new AbortController().signal;
    const result = await invokeCapability(request, "rumahl.files.preview", { namespace: "rumahl.files", kind: "file", key: "a" }, signal);
    expect(result).toEqual({ capability: "rumahl.files.preview", outcome: "invoked", result: { answer: 42 } });
    expect(calls[0]?.url).toBe("/api/v1/shell/capabilities/invoke");
    expect(calls[0]?.body).toMatchObject({ capability: "rumahl.files.preview", resource: { namespace: "rumahl.files", kind: "file", key: "a" } });
    expect(() => parseCapabilityInvocation({ capabilityVersion: 1, outcome: "maybe" }, "x")).toThrow();
    expect(parseCapabilityInvocation({ capabilityVersion: 1, outcome: "invoked", browser: { appId: app.id, installationId: app.installationId } }, "cap"))
      .toEqual({ capability: "cap", outcome: "invoked", browser: { appId: app.id, installationId: app.installationId } });
    expect(() => parseCapabilityInvocation({ capabilityVersion: 1, outcome: "invoked", browser: { appId: "../escape", installationId: app.installationId } }, "cap")).toThrow();
    expect(() => parseCapabilityInvocation({ capabilityVersion: 1, outcome: "invoked", browser: { appId: app.id } }, "cap")).toThrow();
  });
  it("binds a surface frame to the app origin, surface and lease", () => {
    expect(parseSurfaceFrame(surfaceFrame, app, surfaceFrame.surfaceId, "https://localhost:8443").frameUrl).toBe(surfaceFrame.frameUrl);
    const httpSurface = { ...surfaceFrame, frameUrl: surfaceFrame.frameUrl.replace("https:", "http:") };
    expect(parseSurfaceFrame(httpSurface, app, surfaceFrame.surfaceId, "http://localhost:8443").frameUrl).toBe(httpSurface.frameUrl);
    const cases = [
      { ...surfaceFrame, frameVersion: 2 },
      { ...surfaceFrame, surfaceId: "com.rumahl.notes.other" },
      { ...surfaceFrame, appId: "com.rumahl.other" },
      { ...surfaceFrame, lease: "short" },
      { ...surfaceFrame, frameUrl: surfaceFrame.frameUrl.replace("https:", "http:") },
      { ...surfaceFrame, frameUrl: surfaceFrame.frameUrl.replace(`${app.installationId}.apps.localhost`, "localhost") },
      { ...surfaceFrame, frameUrl: `${surfaceFrame.frameUrl}?token=secret` },
      { ...surfaceFrame, renewAfterSeconds: 60 },
    ];
    for (const value of cases) expect(() => parseSurfaceFrame(value, app, surfaceFrame.surfaceId, "https://localhost:8443")).toThrow();
  });
  it("requests a per-surface frame without a bridge or same-origin access", async () => {
    const calls: { url: string; body: unknown }[] = [];
    const request = (async (url: string, init?: RequestInit) => {
      calls.push({ url, body: init?.body ? JSON.parse(String(init.body)) : null });
      return new Response(JSON.stringify(surfaceFrame), { status: 200, headers: { "content-type": "application/json" } });
    }) as unknown as ShellRequest;
    const parsed = await requestSurfaceFrame(request, app, surfaceFrame.surfaceId, "https://localhost:8443", new AbortController().signal);
    expect(parsed.lease).toBe(lease);
    expect(calls).toEqual([{
      url: `/api/v1/shell/surfaces/${encodeURIComponent(surfaceFrame.surfaceId)}/frame`,
      body: { installationId: app.installationId },
    }]);
    const safe = (async () => new Response(JSON.stringify({ surfaceError: "safe-mode" }), { status: 423 })) as unknown as ShellRequest;
    await expect(requestSurfaceFrame(safe, app, surfaceFrame.surfaceId, "https://localhost:8443", new AbortController().signal)).rejects.toBeInstanceOf(SafeModeError);
  });
  it("identifies safe-mode launch blocks", async () => {
    const request = (async () => new Response(JSON.stringify({ launchError: "safe-mode" }), {
      status: 423, headers: { "content-type": "application/json" }
    })) as unknown as ShellRequest;
    await expect(launchApp(request, app, "https://localhost:8443", new AbortController().signal))
      .rejects.toBeInstanceOf(SafeModeError);
  });
  it("parses a successful import and rejects malformed responses", () => {
    const imported = { importVersion: 1, id: app.id, installationId: app.installationId, title: "Notes", version: "1.0.0" };
    expect(parseImport(imported)).toMatchObject({ id: app.id, installationId: app.installationId });
    for (const value of [{ ...imported, importVersion: 2 }, { ...imported, id: "not an id" }, { ...imported, installationId: "legacy" }, { ...imported, title: "" }, { ...imported, version: "x".repeat(200) }]) expect(() => parseImport(value)).toThrow();
  });
  it("validates app data listings and file previews", () => {    const directory = { dataVersion: 1, kind: "directory", path: "docs", entries: [{ name: "readme.md", directory: false, size: 8 }, { name: "sub", directory: true, size: 0 }] };
    expect(parseAppData(directory)).toEqual({ kind: "directory", path: "docs", entries: directory.entries });
    const file = { dataVersion: 1, kind: "file", path: "readme.md", size: 8, contentType: "text/plain; charset=utf-8", text: "# readme" };
    expect(parseAppData(file)).toEqual({ kind: "file", path: "readme.md", size: 8, contentType: "text/plain; charset=utf-8", text: "# readme" });
    expect(parseAppData({ ...file, text: null }).kind).toBe("file");

    const cases = [
      { ...directory, dataVersion: 2 },
      { ...directory, kind: "socket" },
      { ...directory, path: "../etc" },
      { ...directory, entries: [{ name: "../escape", directory: false, size: 1 }] },
      { ...directory, entries: [{ name: "x", directory: false, size: -1 }] },
      { ...file, size: 99 * 1024 * 1024 },
      { ...file, text: 42 },
    ];
    for (const value of cases) expect(() => parseAppData(value)).toThrow();
  });
});


function buildStoredZip(entries: Record<string, Uint8Array | string>): ArrayBuffer {
  const encoder = new TextEncoder();
  const localParts: Uint8Array[] = [];
  const centralParts: Uint8Array[] = [];
  let offset = 0;
  for (const [name, content] of Object.entries(entries)) {
    const nameBytes = encoder.encode(name);
    const data = typeof content === "string" ? encoder.encode(content) : content;
    const local = new Uint8Array(30 + nameBytes.length + data.length);
    const localView = new DataView(local.buffer);
    localView.setUint32(0, 0x04034b50, true);
    localView.setUint16(4, 20, true);
    localView.setUint16(26, nameBytes.length, true);
    localView.setUint32(18, data.length, true);
    localView.setUint32(22, data.length, true);
    local.set(nameBytes, 30);
    local.set(data, 30 + nameBytes.length);
    const central = new Uint8Array(46 + nameBytes.length);
    const centralView = new DataView(central.buffer);
    centralView.setUint32(0, 0x02014b50, true);
    centralView.setUint16(4, 20, true);
    centralView.setUint16(6, 20, true);
    centralView.setUint32(20, data.length, true);
    centralView.setUint32(24, data.length, true);
    centralView.setUint16(28, nameBytes.length, true);
    centralView.setUint32(42, offset, true);
    central.set(nameBytes, 46);
    centralParts.push(central);
    localParts.push(local);
    offset += local.length;
  }
  const centralSize = centralParts.reduce((sum, part) => sum + part.length, 0);
  const end = new Uint8Array(22);
  const endView = new DataView(end.buffer);
  endView.setUint32(0, 0x06054b50, true);
  endView.setUint16(8, centralParts.length, true);
  endView.setUint16(10, centralParts.length, true);
  endView.setUint32(12, centralSize, true);
  endView.setUint32(16, offset, true);
  const total = new Uint8Array(offset + centralSize + end.length);
  let cursor = 0;
  for (const part of [...localParts, ...centralParts, end]) {
    total.set(part, cursor);
    cursor += part.length;
  }
  return total.buffer;
}

describe("custom app ZIP packages", () => {
  it("reads a package inside one top-level folder and reports its manifest", async () => {
    const manifest = JSON.stringify({
      formatVersion: 1,
      publisherId: "com.example",
      app: {
        appId: "com.example.notes",
        version: "1.2.3",
        displayName: "Notes",
        runtime: { kind: "web", entrypoints: [{ id: "main", kind: "web-asset", path: "frontend/index.html" }] },
      },
      files: [{ path: "frontend/index.html", size: 20, sha256: "a".repeat(64) }],
    });
    const zip = buildStoredZip({
      "notes/package.json": manifest,
      "notes/frontend/index.html": "<html>notes</html>",
      "notes/__MACOSX/._package.json": "junk",
    });
    const file = new File([zip], "notes.zip", { type: "application/zip" });
    const prepared = await readCustomPackageZip(file);
    expect(prepared).toMatchObject({ appId: "com.example.notes", title: "Notes", version: "1.2.3", signed: false, fileCount: 2 });
    expect(prepared.files.map((entry) => entry.path)).toEqual(["frontend/index.html", "package.json"]);
  });

  it("rejects malformed and unsafe archives", async () => {
    for (const zip of [
      buildStoredZip({ "package.json": "{}" }),
      buildStoredZip({ "package.json": JSON.stringify({ app: { appId: "com.example.notes", displayName: "Notes", version: "1.0.0" } }), "../escape.txt": "x" }),
      buildStoredZip({ "readme.txt": "no package" }),
    ]) {
      await expect(readCustomPackageZip(new File([zip], "bad.zip"))).rejects.toBeInstanceOf(CustomPackageError);
    }
  });


  it("uses event-driven app operations and exposes structured operation errors", async () => {
    const operation = (action: "install" | "uninstall" | "start", state: "succeeded" | "failed", result: unknown = null, error: unknown = null) => ({
      operationVersion: 1,
      operationId: "11111111-1111-4111-8111-111111111111",
      appId: app.id,
      title: "Notes",
      action,
      state,
      stage: state === "succeeded" ? "completed" : "failed",
      startedAt: 1,
      finishedAt: 2,
      result,
      error,
    });
    const calls: string[] = [];
    let mode: "ok" | "failed" = "ok";
    const request = (async (url: string) => {
      calls.push(url);
      if (url.endsWith("/runtime")) return new Response(JSON.stringify(operation("start", "succeeded", { runtimeVersion: 1, id: app.id, installationId: app.installationId, state: "running" })), { status: 202, headers: { "content-type": "application/json" } });
      if (url === "/api/v1/shell/apps/import") {
        if (mode === "failed") return new Response(JSON.stringify({ error: "action-failed", code: "image-pull-failed", detail: "registry rejected the request", retryable: true }), { status: 503, headers: { "content-type": "application/json" } });
        return new Response(JSON.stringify(operation("install", "succeeded", { importVersion: 1, id: app.id, installationId: app.installationId, title: "Notes", version: "1.0.0" })), { status: 202, headers: { "content-type": "application/json" } });
      }
      if (url === `/api/v1/shell/apps/${app.id}`) return new Response(JSON.stringify(operation("uninstall", "succeeded")), { status: 202, headers: { "content-type": "application/json" } });
      throw new Error(`unexpected ${url}`);
    }) as unknown as ShellRequest;
    const signal = new AbortController().signal;
    await expect(importPackage(request, [{ path: "package.json", content: "e30=" }], "test-device", signal, "store")).resolves.toMatchObject({ id: app.id });
    await expect(controlAppRuntime(request, app, "start", signal)).resolves.toMatchObject({ state: "running" });
    await expect(uninstallApp(request, app, signal)).resolves.toBeUndefined();
    mode = "failed";
    await expect(importPackage(request, [{ path: "package.json", content: "e30=" }], "test-device", signal, "store")).rejects.toMatchObject({
      name: "AppActionError",
      code: "image-pull-failed",
      detail: "registry rejected the request",
      retryable: true,
    } satisfies Partial<AppActionError>);
    expect(calls).toContain(`/api/v1/shell/apps/${app.id}/runtime`);
    expect(calls).toContain(`/api/v1/shell/apps/${app.id}`);
  });
  it("keeps polling after a missed event and waits for the server to confirm completion", async () => {
    const operation = {
      operationVersion: 1, operationId: "install-test", appId: app.id, title: app.title,
      action: "install", state: "running", stage: "verifying", startedAt: 1, finishedAt: null, result: null,
    };
    const result = { importVersion: 1, id: app.id, installationId: app.installationId, title: app.title, version: app.version };
    let reads = 0;
    const request: ShellRequest = async (input) => {
      if (input === "/api/v1/shell/apps/import") return Response.json(operation, { status: 202 });
      if (++reads === 1) throw new TypeError("disconnected");
      return Response.json({ ...operation, state: "succeeded", stage: "completed", finishedAt: 2, result });
    };
    const stages: string[] = [];
    await expect(importPackage(request, [{ path: "package.json", content: "e30=" }], "test-device", new AbortController().signal, "store", false, {
      onUpdate: (status) => stages.push(status.stage),
    })).resolves.toMatchObject({ id: app.id });
    expect(stages).toEqual(["verifying", "completed"]);
    expect(reads).toBe(2);
  });

  it("parses stable service ports and sends manual or automatic port changes", async () => {
    const ports = {
      portsVersion: 1,
      id: app.id,
      installationId: app.installationId,
      ports: [
        { key: "main:53", service: "main", containerPort: 53, protocols: ["tcp", "udp"], hostPort: 20000, automaticPort: 20000, manual: false, requestedPort: 53 },
        { key: "main:3000", service: "main", containerPort: 3000, protocols: ["tcp"], hostPort: 20001, automaticPort: 20001, manual: false, requestedPort: 3000 },
      ],
    };
    expect(parseAppServicePorts(ports, app).ports[0]).toMatchObject({ key: "main:53", protocols: ["tcp", "udp"], hostPort: 20000 });
    for (const invalid of [
      { ...ports, portsVersion: 2 },
      { ...ports, ports: [{ ...ports.ports[0], automaticPort: 80 }] },
      { ...ports, ports: [{ ...ports.ports[0], hostPort: 0 }] },
      { ...ports, ports: [{ ...ports.ports[0], protocols: [] }] },
      { ...ports, ports: [{ ...ports.ports[0], key: "../escape" }] },
      { ...ports, ports: [ports.ports[0], ports.ports[0]] },
    ]) expect(() => parseAppServicePorts(invalid, app)).toThrow();
    const calls: { url: string; method: string; body: unknown }[] = [];
    const request = (async (url: string, init?: RequestInit) => {
      calls.push({ url, method: init?.method ?? "GET", body: init?.body ? JSON.parse(String(init.body)) : null });
      return new Response(JSON.stringify(ports), { status: 200, headers: { "content-type": "application/json" } });
    }) as unknown as ShellRequest;
    const signal = new AbortController().signal;
    await expect(fetchAppServicePorts(request, app, signal)).resolves.toMatchObject({ ports: ports.ports });
    await expect(updateAppServicePorts(request, app, [{ key: "main:53", port: 53 }, { key: "main:3000", port: null }], signal)).resolves.toMatchObject({ ports: ports.ports });
    expect(calls[0]).toMatchObject({ url: `/api/v1/shell/apps/${app.id}/ports?installationId=${app.installationId}`, method: "GET" });
    expect(calls[1]).toMatchObject({
      url: `/api/v1/shell/apps/${app.id}/ports?installationId=${app.installationId}`,
      method: "PUT",
      body: { ports: [{ key: "main:53", port: 53 }, { key: "main:3000", port: null }] },
    });
  });

  it("sends custom origin and explicit unsigned consent", async () => {
    const calls: { url: string; body: unknown }[] = [];
    const request = (async (url: string, init?: RequestInit) => {
      calls.push({ url, body: init?.body ? JSON.parse(String(init.body)) : null });
      return new Response(JSON.stringify({ importVersion: 1, id: app.id, installationId: app.installationId, title: "Notes", version: "1.0.0" }), { status: 200 });
    }) as unknown as ShellRequest;
    await importPackage(request, [{ path: "package.json", content: "e30=" }], "test-device", new AbortController().signal, "custom", true);
    expect(calls[0]?.url).toBe("/api/v1/shell/apps/import");
    expect(calls[0]?.body).toMatchObject({ installOrigin: "custom", allowUnsigned: true, device: "test-device" });
  });
});
