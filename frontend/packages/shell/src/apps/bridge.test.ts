import { describe, expect, test, vi } from "vitest";
import { BRIDGE_CAPABILITIES, BRIDGE_CAPABILITY_LIST, parseBridgeMessage, RUMAHL_BRIDGE } from "@rumahl/contracts/bridge";
import { decodeBridgeBase64, encodeBridgeBase64, handleBridgeRequest, handleBridgeRequestAsync, type AppBridgeHandlers } from "./bridge";

const FILE_APP_CAPABILITIES = [
  ...BRIDGE_CAPABILITY_LIST,
  BRIDGE_CAPABILITIES.filesRead,
  BRIDGE_CAPABILITIES.filesWrite
] as const;
const FILE_KEY = "0123456789abcdef0123456789abcdef";

function handlers(overrides: Partial<AppBridgeHandlers> = {}): AppBridgeHandlers {
  return {
    appId: "com.example.notes", appTitle: "Notes", version: "1.2.3", accountName: "Kaim", mode: "desktop",
    capabilities: BRIDGE_CAPABILITY_LIST,
    theme: () => ({ scheme: "light", accent: "#28694c", reducedMotion: false, palette: { background: "#ffffff", surface: "#f1f5f9", text: "#0f172a", textMuted: "#64748b", border: "#cbd5e1", accent: "#28694c", onAccent: "#ffffff" } }),
    notify: vi.fn(), windowControl: vi.fn(),
    invokeCapability: vi.fn(async (capability: string) => ({ capability, outcome: "invoked" as const })),
    ...overrides
  };
}
const request = (id: string, method: string, params?: unknown) => ({ bridge: RUMAHL_BRIDGE, kind: "request" as const, id, method, ...(params === undefined ? {} : { params }) });

describe("bridge contract", () => {
  test("parses valid messages and rejects junk", () => {
    expect(parseBridgeMessage({ bridge: RUMAHL_BRIDGE, kind: "hello" })).toEqual({ bridge: RUMAHL_BRIDGE, kind: "hello" });
    expect(parseBridgeMessage({ bridge: RUMAHL_BRIDGE, kind: "request", id: "1", method: "os.info" })).toMatchObject({ kind: "request", id: "1", method: "os.info" });
    expect(parseBridgeMessage(null)).toBeNull();
    expect(parseBridgeMessage({ kind: "hello" })).toBeNull();
    expect(parseBridgeMessage({ bridge: RUMAHL_BRIDGE, kind: "request", id: "", method: "os.info" })).toBeNull();
    expect(parseBridgeMessage({ bridge: RUMAHL_BRIDGE, kind: "request", id: "1", method: "x".repeat(100) })).toBeNull();
    expect(parseBridgeMessage({ bridge: RUMAHL_BRIDGE, kind: "nope" })).toBeNull();
  });
});

describe("bridge request handling", () => {
  test("os.info reports the app, account and mode", () => {
    expect(handleBridgeRequest(request("1", "os.info"), handlers())).toMatchObject({
      kind: "response", id: "1", ok: true,
      result: { app: { id: "com.example.notes", title: "Notes", version: "1.2.3" }, account: { displayName: "Kaim" }, mode: "desktop" }
    });
  });
  test("os.theme.get returns the theme", () => {
    expect(handleBridgeRequest(request("2", "os.theme.get"), handlers())).toMatchObject({ ok: true, result: { scheme: "light" } });
  });
  test("os.notification forwards a validated notification", () => {
    const notify = vi.fn();
    const response = handleBridgeRequest(request("3", "os.notification", { message: "Done", variant: "success" }), handlers({ notify }));
    expect(response.ok).toBe(true);
    expect(notify).toHaveBeenCalledWith({ message: "Done", variant: "success" });
  });
  test("os.notification rejects empty params", () => {
    const notify = vi.fn();
    expect(handleBridgeRequest(request("4", "os.notification", {}), handlers({ notify }))).toMatchObject({ ok: false, error: { code: "invalid-params" } });
    expect(notify).not.toHaveBeenCalled();
  });
  test("forwards rich app notifications with images, metadata and buttons", () => {
    const notify = vi.fn();
    const response = handleBridgeRequest(request("10", "os.notification", {
      title: "Saved",
      message: "Your changes were written.",
      description: "All files are safe.",
      variant: "success",
      image: "https://example.test/photo.png",
      meta: "now",
      progress: 0.5,
      duration: 5000,
      buttons: [{ id: "undo", label: "Undo" }, { id: "later", label: "Later" }]
    }), handlers({ notify }));
    expect(response.ok).toBe(true);
    expect(notify).toHaveBeenCalledWith({
      title: "Saved",
      message: "Your changes were written.",
      description: "All files are safe.",
      variant: "success",
      image: "https://example.test/photo.png",
      meta: "now",
      progress: 0.5,
      duration: 5000,
      buttons: [{ id: "undo", label: "Undo" }, { id: "later", label: "Later" }]
    });

    for (const params of [
      { message: "x", image: "javascript:alert(1)" },
      { message: "x", progress: 2 },
      { message: "x", buttons: [{ id: "a", label: "A" }, { id: "b", label: "B" }, { id: "c", label: "C" }] },
      { message: "x", buttons: [{ id: "../escape", label: "A" }] }
    ]) {
      expect(handleBridgeRequest(request("11", "os.notification", params), handlers({ notify })))
        .toMatchObject({ ok: false, error: { code: "invalid-params" } });
    }
  });

  test("emergency notifications require the dedicated capability", () => {
    const notify = vi.fn();
    expect(handleBridgeRequest(request("12", "os.notification", { message: "Evacuate", emergency: true }), handlers({ notify })))
      .toMatchObject({ ok: false, error: { code: "denied" } });
    const caps = [...BRIDGE_CAPABILITY_LIST, BRIDGE_CAPABILITIES.emergency];
    expect(handleBridgeRequest(request("13", "os.notification", { message: "Evacuate", emergency: true }), handlers({ notify, capabilities: caps })).ok).toBe(true);
    expect(notify).toHaveBeenCalledWith({ message: "Evacuate", emergency: true });
  });

  test("window controls dispatch the action", () => {
    const cases = [["os.window.close", "close"], ["os.window.minimize", "minimize"], ["os.window.focus", "focus"]] as const;
    for (const [method, action] of cases) {
      const windowControl = vi.fn();
      expect(handleBridgeRequest(request("5", method), handlers({ windowControl })).ok).toBe(true);
      expect(windowControl).toHaveBeenCalledWith(action);
    }
  });
  test("unknown methods fail closed", () => {
    expect(handleBridgeRequest(request("6", "os.evil"), handlers())).toMatchObject({ ok: false, error: { code: "unknown-method" } });
  });
  test("refuses methods whose capability the app did not declare", () => {
    expect(handleBridgeRequest(request("7", "os.notification", { message: "hi" }), handlers({ capabilities: [] }))).toMatchObject({ ok: false, error: { code: "denied" } });
    expect(handleBridgeRequest(request("8", "os.window.close"), handlers({ capabilities: [] }))).toMatchObject({ ok: false, error: { code: "denied" } });
    expect(handleBridgeRequest(request("9", "os.info"), handlers({ capabilities: ["com.rumahl.os.info"] })).ok).toBe(true);
  });
  test("pets.state and pets.interact require the pet capability", () => {
    const petState = vi.fn(() => ({ id: "legacy-pet", name: "Momo", quiet: false, render: "2d" as const, temperament: "calm" as const, mood: "cozy" as const, vitality: 80, hunger: 20, bond: 70, sleeping: false }));
    const petInteract = vi.fn((action: string) => action === "dance");
    const pets = [...BRIDGE_CAPABILITY_LIST, BRIDGE_CAPABILITIES.pets];
    expect(handleBridgeRequest(request("p1", "pets.state"), handlers({ capabilities: pets, petState }))).toMatchObject({
      ok: true, result: { active: { name: "Momo" } }
    });
    expect(handleBridgeRequest(request("p2", "pets.interact", { action: "dance" }), handlers({ capabilities: pets, petInteract })).ok).toBe(true);
    expect(petInteract).toHaveBeenCalledWith("dance");
    expect(handleBridgeRequest(request("p3", "pets.interact", { action: "launch-missiles" }), handlers({ capabilities: pets, petInteract })))
      .toMatchObject({ ok: false, error: { code: "invalid-params" } });
    expect(handleBridgeRequest(request("p4", "pets.state"), handlers({ capabilities: [] })))
      .toMatchObject({ ok: false, error: { code: "denied" } });
    expect(handleBridgeRequest(request("p5", "pets.interact", { action: "dance" }), handlers({ capabilities: [BRIDGE_CAPABILITIES.info], petInteract })))
      .toMatchObject({ ok: false, error: { code: "denied" } });
    expect(handleBridgeRequest(request("p5b", "pets.state"), handlers({ capabilities: BRIDGE_CAPABILITY_LIST })))
      .toMatchObject({ ok: false, error: { code: "denied" } });
  });

  test("registers and unregisters bounded pet menu actions", () => {
    const unregister = vi.fn();
    const petRegisterAction = vi.fn(() => unregister);
    const petUnregisterAction = vi.fn(() => true);
    const registered = handleBridgeRequest(
      request("p6", "pets.action.register", { id: "com.example.radio.dance", label: "  Radio dance  ", icon: "music" }),
      handlers({ capabilities: [...BRIDGE_CAPABILITY_LIST, BRIDGE_CAPABILITIES.pets], petRegisterAction, petUnregisterAction })
    );
    expect(registered).toMatchObject({ ok: true, result: { registered: true, id: "com.example.radio.dance" } });
    expect(petRegisterAction).toHaveBeenCalledWith({ id: "com.example.radio.dance", label: "Radio dance", icon: "music" });
    expect(handleBridgeRequest(request("p7", "pets.action.unregister", { id: "com.example.radio.dance" }), handlers({ capabilities: [...BRIDGE_CAPABILITY_LIST, BRIDGE_CAPABILITIES.pets], petUnregisterAction })).ok).toBe(true);
    expect(petUnregisterAction).toHaveBeenCalledWith("com.example.radio.dance");

    for (const params of [
      { id: "not-namespaced", label: "Nope" },
      { id: "com.example.radio.dance", label: "" },
      { id: "com.example.radio.dance", label: "Nope", icon: "url(javascript:alert(1))" }
    ]) {
      expect(handleBridgeRequest(request("p8", "pets.action.register", params), handlers({ capabilities: [...BRIDGE_CAPABILITY_LIST, BRIDGE_CAPABILITIES.pets], petRegisterAction })))
        .toMatchObject({ ok: false, error: { code: "invalid-params" } });
    }
  });


  test("registers, publishes and clears OS weather warnings", async () => {
    const warningRegister = vi.fn(async () => ({ source: { id: "com.example.notes", name: "Notes", registeredAt: 1 } }));
    const warningPublish = vi.fn(async (warnings) => ({ accepted: warnings.length }));
    const warningClear = vi.fn(async () => ({ cleared: 1 }));
    const warningCapabilities = [...BRIDGE_CAPABILITY_LIST, BRIDGE_CAPABILITIES.warnings];
    const expires = Date.now() + 60_000;

    const registered = await handleBridgeRequestAsync(
      request("w1", "os.warnings.register"),
      handlers({ capabilities: warningCapabilities, warningRegister })
    );
    expect(registered).toMatchObject({ ok: true, result: { source: { id: "com.example.notes" } } });

    const warning = {
      id: "storm-1",
      level: "warning",
      headline: "Severe storm",
      description: "Gusts up to 120 km/h.",
      region: "Berlin",
      expires
    };
    const published = await handleBridgeRequestAsync(
      request("w2", "os.warnings.publish", { warnings: [warning] }),
      handlers({ capabilities: warningCapabilities, warningPublish })
    );
    expect(published).toMatchObject({ ok: true, result: { accepted: 1 } });
    expect(warningPublish).toHaveBeenCalledWith([warning]);

    const testPublished = await handleBridgeRequestAsync(
      request("w3", "os.warnings.test", { warnings: [{ ...warning, id: "test-1" }] }),
      handlers({ capabilities: warningCapabilities, warningPublish })
    );
    expect(testPublished.ok).toBe(true);
    expect(warningPublish).toHaveBeenLastCalledWith([{ ...warning, id: "test-1", test: true }]);

    const cleared = await handleBridgeRequestAsync(
      request("w4", "os.warnings.clear", { ids: ["storm-1"] }),
      handlers({ capabilities: warningCapabilities, warningClear })
    );
    expect(cleared).toMatchObject({ ok: true, result: { cleared: 1 } });
    expect(warningClear).toHaveBeenCalledWith(["storm-1"]);

    expect(await handleBridgeRequestAsync(request("w5", "os.warnings.register"), handlers({ warningRegister })))
      .toMatchObject({ ok: false, error: { code: "denied" } });
    expect(await handleBridgeRequestAsync(request("w6", "os.warnings.publish", { warnings: [warning] }), handlers({ warningPublish })))
      .toMatchObject({ ok: false, error: { code: "denied" } });
    for (const params of [
      { warnings: [] },
      { warnings: Array.from({ length: 9 }, (_, index) => ({ ...warning, id: `w-${index}` })) },
      { warnings: [{ ...warning, id: "../escape" }] },
      { warnings: [{ ...warning, level: "catastrophe" }] },
      { warnings: [{ ...warning, secret: "x" }] },
      { warnings: [{ ...warning, expires: 0 }] }
    ]) {
      expect(await handleBridgeRequestAsync(request("w7", "os.warnings.publish", params), handlers({ capabilities: warningCapabilities, warningPublish })))
        .toMatchObject({ ok: false, error: { code: "invalid-params" } });
    }
  });

  test("weather warnings do not use the app emergency boundary", async () => {
    const warningPublish = vi.fn(async (warnings) => ({ accepted: warnings.length }));
    const warning = {
      id: "evacuate",
      level: "emergency",
      headline: "Evacuate now",
      expires: Date.now() + 60_000
    };
    const warningCapabilities = [...BRIDGE_CAPABILITY_LIST, BRIDGE_CAPABILITIES.warnings];
    expect(await handleBridgeRequestAsync(
      request("w8", "os.warnings.publish", { warnings: [warning] }),
      handlers({ capabilities: warningCapabilities, warningPublish })
    )).toMatchObject({ ok: true, result: { accepted: 1 } });
    expect(warningPublish).toHaveBeenCalledWith([warning]);
  });

  test("invokes a capability on the user's behalf", async () => {
    const invokeCapability = vi.fn(async (capability: string, resource?: { namespace: string; kind: string; key: string }) => ({ capability, outcome: "invoked" as const, resource }));
    const response = await handleBridgeRequestAsync(
      request("10", "os.capabilities.invoke", { capability: "rumahl.files.preview", resource: { namespace: "rumahl.files", kind: "file", key: "a" } }),
      handlers({ invokeCapability })
    );
    expect(response).toMatchObject({ ok: true, result: { capability: "rumahl.files.preview", outcome: "invoked" } });
    expect(invokeCapability).toHaveBeenCalledWith("rumahl.files.preview", { namespace: "rumahl.files", kind: "file", key: "a" });
  });
  test("capability invocation fails closed", async () => {
    expect(await handleBridgeRequestAsync(request("11", "os.capabilities.invoke", { capability: "rumahl.files.preview" }), handlers({ capabilities: [] })))
      .toMatchObject({ ok: false, error: { code: "denied" } });
    expect(await handleBridgeRequestAsync(request("12", "os.capabilities.invoke", {}), handlers()))
      .toMatchObject({ ok: false, error: { code: "invalid-params" } });
    const invokeCapability = vi.fn(async () => { throw new Error("boom"); });
    expect(await handleBridgeRequestAsync(request("13", "os.capabilities.invoke", { capability: "rumahl.files.preview" }), handlers({ invokeCapability })))
      .toMatchObject({ ok: false, error: { code: "failed" } });
  });
});

describe("app files bridge", () => {
  test("the picker accepts apps that declared either files permission", async () => {
    const filesRequest = vi.fn(async () => ({ files: [{ id: FILE_KEY, name: "notes.txt", size: 3 }] }));
    for (const capabilities of [[BRIDGE_CAPABILITIES.filesRead], [BRIDGE_CAPABILITIES.filesWrite]] as const) {
      const response = await handleBridgeRequestAsync(request("f1", "os.files.request", { access: "read" }), handlers({ capabilities: [...capabilities], filesRequest }));
      expect(response).toMatchObject({ ok: true, result: { files: [{ id: FILE_KEY }] } });
    }
    expect(await handleBridgeRequestAsync(request("f2", "os.files.request", { access: "save" }), handlers({ capabilities: [...FILE_APP_CAPABILITIES], filesRequest })))
      .toMatchObject({ ok: false, error: { code: "invalid-params" } });
    expect(await handleBridgeRequestAsync(request("f3", "os.files.request", { access: "read" }), handlers({ capabilities: [] })))
      .toMatchObject({ ok: false, error: { code: "denied" } });
    expect(await handleBridgeRequestAsync(request("f4", "os.files.request", { access: "read" }), handlers({ capabilities: [...FILE_APP_CAPABILITIES] })))
      .toMatchObject({ ok: false, error: { code: "denied" } });
  });

  test("a declined picker resolves as a denial, never as empty access", async () => {
    const filesRequest = vi.fn(async () => null);
    const response = await handleBridgeRequestAsync(request("f5", "os.files.request", { access: "write" }), handlers({ capabilities: [...FILE_APP_CAPABILITIES], filesRequest }));
    expect(response).toMatchObject({ ok: false, error: { code: "denied" } });
  });

  test("file reads and writes require their own permission", async () => {
    const filesRead = vi.fn(async () => ({ name: "notes.txt", size: 3, contentBase64: "aGVs" }));
    const filesWrite = vi.fn(async () => ({ name: "notes.txt", size: 5 }));
    const read = request("f6", "os.files.read", { key: FILE_KEY });
    const write = request("f7", "os.files.write", { key: FILE_KEY, contentBase64: "aGVsbG8=" });
    expect(await handleBridgeRequestAsync(read, handlers({ capabilities: [...FILE_APP_CAPABILITIES], filesRead, filesWrite })))
      .toMatchObject({ ok: true, result: { name: "notes.txt", contentBase64: "aGVs" } });
    expect(await handleBridgeRequestAsync(write, handlers({ capabilities: [...FILE_APP_CAPABILITIES], filesRead, filesWrite })))
      .toMatchObject({ ok: true, result: { name: "notes.txt", size: 5 } });
    // Declaring read only does not unlock write, and vice versa.
    expect(await handleBridgeRequestAsync(write, handlers({ capabilities: [...BRIDGE_CAPABILITY_LIST, BRIDGE_CAPABILITIES.filesRead], filesWrite })))
      .toMatchObject({ ok: false, error: { code: "denied" } });
    expect(await handleBridgeRequestAsync(read, handlers({ capabilities: [...BRIDGE_CAPABILITY_LIST, BRIDGE_CAPABILITIES.filesWrite], filesRead })))
      .toMatchObject({ ok: false, error: { code: "denied" } });
  });

  test("file keys and contents are validated before any call", async () => {
    const filesRead = vi.fn(async () => ({ name: "x", size: 0, contentBase64: "" }));
    const filesWrite = vi.fn(async () => ({ name: "x", size: 0 }));
    for (const params of [{ key: "../etc/passwd" }, { key: "" }, { key: FILE_KEY, extra: 1 }, "junk"]) {
      expect(await handleBridgeRequestAsync(request("f8", "os.files.read", params), handlers({ capabilities: [...FILE_APP_CAPABILITIES], filesRead })))
        .toMatchObject({ ok: false, error: { code: "invalid-params" } });
    }
    expect(filesRead).not.toHaveBeenCalled();
    for (const params of [{ key: FILE_KEY }, { key: FILE_KEY, contentBase64: "not base64!" }, { key: FILE_KEY, contentBase64: "a".repeat(16 * 1024 * 1024 + 8) }]) {
      expect(await handleBridgeRequestAsync(request("f9", "os.files.write", params), handlers({ capabilities: [...FILE_APP_CAPABILITIES], filesWrite })))
        .toMatchObject({ ok: false, error: { code: "invalid-params" } });
    }
    expect(filesWrite).not.toHaveBeenCalled();
  });

  test("bridge base64 roundtrips bounded content", () => {
    const bytes = new Uint8Array([104, 101, 108, 108, 111]);
    const encoded = encodeBridgeBase64(bytes);
    expect(encoded).toBe("aGVsbG8=");
    expect(decodeBridgeBase64(encoded!)).toEqual(bytes);
    expect(decodeBridgeBase64("!!!")).toBeNull();
    expect(decodeBridgeBase64("a".repeat(16 * 1024 * 1024 * 2))).toBeNull();
    expect(encodeBridgeBase64(new Uint8Array(13 * 1024 * 1024))).toBeNull();
  });
});

describe("app settings and network bridge", () => {
  const capabilities = [...BRIDGE_CAPABILITY_LIST, BRIDGE_CAPABILITIES.settings, BRIDGE_CAPABILITIES.network] as const;
  test("requires the declared settings and network capabilities", async () => {
    const base = handlers();
    expect(await handleBridgeRequestAsync(request("s1", "os.settings.get"), base)).toMatchObject({
      ok: false, error: { code: "denied" }
    });
    expect(await handleBridgeRequestAsync(request("n1", "os.net.request", { url: "http://ha.local" }), base)).toMatchObject({
      ok: false, error: { code: "denied" }
    });
  });
  test("reads and writes the app's own settings", async () => {
    const settings = vi.fn(async () => ({ values: { url: "http://ha.local" }, secrets: ["token"] }));
    const setSettings = vi.fn(async (input: { values: Record<string, string | number | boolean | null> }) => ({
      values: Object.fromEntries(Object.entries(input.values).filter((entry): entry is [string, string | number | boolean] => entry[1] !== null)),
      secrets: []
    }));
    const withSettings = handlers({ capabilities, settings, setSettings });
    expect(await handleBridgeRequestAsync(request("s2", "os.settings.get"), withSettings)).toMatchObject({
      ok: true, result: { values: { url: "http://ha.local" }, secrets: ["token"] }
    });
    expect(await handleBridgeRequestAsync(request("s3", "os.settings.set", { values: { interval: 5, remember: true } }), withSettings)).toMatchObject({
      ok: true
    });
    expect(setSettings).toHaveBeenCalledWith({ values: { interval: 5, remember: true } });
  });
  test("clipboard, apps and storage require their own capabilities", async () => {
    expect(handleBridgeRequest(request("x1", "os.apps.list"), handlers())).toMatchObject({ ok: false, error: { code: "denied" } });
    expect(await handleBridgeRequestAsync(request("x2", "os.clipboard.read"), handlers())).toMatchObject({ ok: false, error: { code: "denied" } });
    expect(await handleBridgeRequestAsync(request("x3", "os.clipboard.write", { text: "x" }), handlers())).toMatchObject({ ok: false, error: { code: "denied" } });
    expect(await handleBridgeRequestAsync(request("x4", "os.storage.usage"), handlers())).toMatchObject({ ok: false, error: { code: "denied" } });
  });

  test("os.apps.list returns only the public launch metadata", () => {
    const listApps = vi.fn(() => [{
      id: "com.example.notes", title: "Notes", version: "1.2.3",
      installationId: "01990000-0000-7000-8000-000000000001",
      runtime: "web" as const, launchable: true, secret: "hidden"
    }]);
    const scoped = handlers({ capabilities: [...capabilities, BRIDGE_CAPABILITIES.apps] as const, listApps });
    const response = handleBridgeRequest(request("a1", "os.apps.list"), scoped);
    expect(response).toMatchObject({
      ok: true,
      result: { apps: [{
        id: "com.example.notes", title: "Notes", version: "1.2.3",
        installationId: "01990000-0000-7000-8000-000000000001",
        runtime: "web", launchable: true
      }] }
    });
    const entry = (response.result as { apps: { secret?: string }[] }).apps[0];
    expect(entry).not.toHaveProperty("secret");
  });

  test("clipboard round-trips text and storage reports the own usage", async () => {
    const clipboardRead = vi.fn(async () => ({ text: "copied" }));
    const clipboardWrite = vi.fn(async () => undefined);
    const storageUsage = vi.fn(async () => ({ usedBytes: 1024, quotaBytes: 4096 }));
    const scoped = handlers({
      capabilities: [
        ...capabilities,
        BRIDGE_CAPABILITIES.clipboard,
        BRIDGE_CAPABILITIES.storage
      ] as const,
      clipboardRead, clipboardWrite, storageUsage
    });
    expect(await handleBridgeRequestAsync(request("c1", "os.clipboard.read"), scoped))
      .toMatchObject({ ok: true, result: { text: "copied" } });
    expect(await handleBridgeRequestAsync(request("c2", "os.clipboard.write", { text: "paste me" }), scoped))
      .toMatchObject({ ok: true, result: { written: true } });
    expect(clipboardWrite).toHaveBeenCalledWith("paste me");
    expect(await handleBridgeRequestAsync(request("c3", "os.storage.usage"), scoped))
      .toMatchObject({ ok: true, result: { usedBytes: 1024, quotaBytes: 4096 } });

    for (const invalid of [{}, { text: 7 }, { text: "x".repeat(65 * 1024) }, { text: "ok", extra: true }]) {
      expect(await handleBridgeRequestAsync(request("c4", "os.clipboard.write", invalid), scoped))
        .toMatchObject({ ok: false, error: { code: "invalid-params" } });
    }
  });

  test("only forwards a well-formed network request", async () => {
    const netRequest = vi.fn(async () => ({ status: 200, headers: {}, body: "{}", truncated: false }));
    const withNetwork = handlers({ capabilities, netRequest });
    expect(await handleBridgeRequestAsync(request("n2", "os.net.request", {
      url: "http://ha.local:8123/api/states",
      method: "POST",
      headers: { Accept: "application/json" },
      body: "{}",
      secret: "ha.token",
      maxBytes: 4096
    }), withNetwork)).toMatchObject({ ok: true, result: { status: 200 } });
    expect(netRequest).toHaveBeenCalledWith({
      url: "http://ha.local:8123/api/states",
      method: "POST",
      headers: { Accept: "application/json" },
      body: "{}",
      secret: "ha.token",
      maxBytes: 4096
    });

    for (const invalid of [
      { url: "http://ha.local", method: "TRACE" },
      { url: "", },
      { url: "http://ha.local", headers: { Authorization: "Bearer x" } },
      { url: "http://ha.local", secret: "Bad Key" },
      { url: "http://ha.local", maxBytes: 1 },
      { url: "http://ha.local", extra: true }
    ]) {
      expect(await handleBridgeRequestAsync(request("n3", "os.net.request", invalid), withNetwork)).toMatchObject({
        ok: false, error: { code: "invalid-params" }
      });
    }
  });
});
