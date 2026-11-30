import { describe, expect, it } from "vitest";
import type { ShellRequest } from "../snapshot-client";
import { controlAppRuntime, fetchAppRuntime, invokeCapability, launchApp, parseAppData, parseAppSettings, parseCapabilityInvocation, parseCatalog, parseImport, parseLaunch, parseSurfaceFrame, previewPackage, importPackage, PreviewRequiredError, requestSurfaceFrame, SafeModeError, uninstallApp } from "./client";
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
    expect(parseLaunch(launch, app, "https://localhost:8443").frameUrl).toBe(launch.frameUrl);
    for (const frameUrl of [launch.frameUrl.replace("https:", "http:"), launch.frameUrl.replace(`${app.installationId}.apps.localhost`, "localhost"), launch.frameUrl.replace(app.installationId, "01990000-0000-7000-8000-000000000002"), `${launch.frameUrl}?token=secret`, `${launch.frameUrl}#injected`, launch.frameUrl.replace(`/launch/${lease}/`, "/other/"), launch.frameUrl.replace("https://", "https://user:password@")]) expect(() => parseLaunch({ ...launch, frameUrl }, app, "https://localhost:8443")).toThrow();
    expect(() => parseLaunch({ ...launch, installationId: "other" }, app, "https://localhost:8443")).toThrow();
    expect(() => parseLaunch({ ...launch, renewAfterSeconds: 99999 }, app, "https://localhost:8443")).toThrow();
  });
  it("accepts declared capabilities and lifecycle, and rejects malformed ones", () => {
    const withMeta = { ...app, revoked: true, capabilities: ["com.rumahl.os.window", "com.rumahl.os.info"], runtime: "container", lifecycle: "always-on", connectors: ["nextcloud"] };
    expect(parseCatalog({ catalogVersion: 1, apps: [withMeta] })[0]).toMatchObject({ revoked: true, capabilities: ["com.rumahl.os.window", "com.rumahl.os.info"], runtime: "container", lifecycle: "always-on", connectors: ["nextcloud"] });
    expect(parseCatalog({ catalogVersion: 1, apps: [{ ...app }] })[0]?.capabilities).toBeUndefined();
    const cases = [
      { ...app, revoked: "yes" },
      { ...app, capabilities: "window" },
      { ...app, capabilities: [""] },
      { ...app, capabilities: ["x".repeat(300)] },
      { ...app, runtime: "docker" },
      { ...app, lifecycle: "sometimes" },
      { ...app, connectors: [1] },
      { ...app, connectors: ["x".repeat(65)] },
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

  it("parses a signed container preview and requires its consent token", async () => {
    const preview = {
      previewVersion: 1,
      token: "a".repeat(43),
      preview: {
        appId: "org.jellyfin.server",
        title: "Jellyfin",
        version: "1.0.0",
        publisherId: "org.jellyfin",
        signingKeyId: "key-1",
        manifestSha256: "b".repeat(64),
        runtime: "container",
        lifecycle: "on-demand",
        installable: true,
        validationError: null,
        permissions: [{ permission: "com.rumahl.os.window", scope: "user-own", required: true, reason: "Show a window" }],
        settings: [{ key: "server.url", title: "Server URL", description: null, kind: "text", required: true, options: [] }],
        container: {
          artifactPath: "runtime/server.oci",
          artifactBytes: 1234,
          artifactSha256: "c".repeat(64),
          endpoint: { protocol: "http", port: 8096, path: "/", health: "/health" },
        },
        native: null,
        fileCount: 2,
        totalBytes: 1234,
        warnings: ["container-network-unrestricted"],
      },
    };
    const request = (async () => new Response(JSON.stringify(preview), { status: 200, headers: { "content-type": "application/json" } })) as unknown as ShellRequest;
    const parsed = await previewPackage(request, [{ path: "package.json", content: "e30=" }], "device", new AbortController().signal, "store");
    expect(parsed.preview.runtime).toBe("container");
    expect(parsed.preview.container?.endpoint?.port).toBe(8096);
    expect(parsed.token).toHaveLength(43);

    const withoutToken = { ...preview, token: "" };
    const noToken = (async () => new Response(JSON.stringify(withoutToken), { status: 200, headers: { "content-type": "application/json" } })) as unknown as ShellRequest;
    await expect(previewPackage(noToken, [{ path: "package.json", content: "e30=" }], "device", new AbortController().signal)).rejects.toThrow();
  });
  it("parses a native preview as sandboxed artifact metadata", async () => {
    const preview = {
      previewVersion: 1,
      token: "t".repeat(43),
      preview: {
        appId: "com.rumahl.native",
        title: "Native",
        version: "1.0.0",
        publisherId: "com.rumahl",
        signingKeyId: "key-1",
        manifestSha256: "d".repeat(64),
        runtime: "native",
        lifecycle: "on-demand",
        installable: true,
        validationError: null,
        permissions: [],
        settings: [],
        container: null,
        native: {
          artifactPath: "runtime/app",
          artifactBytes: 6,
          artifactSha256: "e".repeat(64),
          abi: "x86_64-unknown-linux-gnu",
        },
        fileCount: 1,
        totalBytes: 6,
        warnings: ["native-sandboxed", "native-headless", "native-network-isolated"],
      },
    };
    const request = (async () => new Response(JSON.stringify(preview), { status: 200, headers: { "content-type": "application/json" } })) as unknown as ShellRequest;
    const parsed = await previewPackage(request, [{ path: "package.json", content: "e30=" }], "device", new AbortController().signal);
    expect(parsed.preview.runtime).toBe("native");
    expect(parsed.preview.installable).toBe(true);
    expect(parsed.preview.native?.abi).toBe("x86_64-unknown-linux-gnu");
    expect(parsed.token).toHaveLength(43);
  });
  it("sends the preview token on import and maps a stale preview to PreviewRequiredError", async () => {
    const calls: { body: unknown }[] = [];
    const request = (async (_url: string, init?: RequestInit) => {
      calls.push({ body: init?.body ? JSON.parse(String(init.body)) : null });
      return new Response(JSON.stringify({ error: "preview-required" }), { status: 409, headers: { "content-type": "application/json" } });
    }) as unknown as ShellRequest;
    await expect(importPackage(request, [{ path: "package.json", content: "e30=" }], "device", new AbortController().signal, "store", "token-1")).rejects.toBeInstanceOf(PreviewRequiredError);
    expect(calls[0]?.body).toMatchObject({ previewToken: "token-1", installOrigin: "store" });
  });
});
