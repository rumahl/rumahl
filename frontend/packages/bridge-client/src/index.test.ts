import { afterEach, describe, expect, test, vi } from "vitest";
import { RUMAHL_BRIDGE } from "@rumahl/contracts/bridge";
import { applyRumahlTheme, connectRumahlBridge, RumahlBridgeError, type RumahlBridge } from "./index";

function fakeParent(): { target: Window; posted: Record<string, unknown>[] } {
  const posted: Record<string, unknown>[] = [];
  const target = { postMessage: (message: Record<string, unknown>) => { posted.push(message); } } as unknown as Window;
  return { target, posted };
}
function deliver(target: Window, data: unknown): void {
  window.dispatchEvent(new MessageEvent("message", { data, source: target as unknown as MessageEventSource }));
}
const welcome = (appId = "com.example.notes") => ({ bridge: RUMAHL_BRIDGE, kind: "welcome", version: 1, appId, methods: [] as string[] });
const response = (id: string, result: unknown) => ({ bridge: RUMAHL_BRIDGE, kind: "response", id, ok: true, result });
const fullTheme = {
  scheme: "dark", accent: "#28694c", reducedMotion: false,
  palette: { background: "#0f172a", surface: "#1e293b", text: "#e2e8f0", textMuted: "#94a3b8", border: "#334155", accent: "#28694c", onAccent: "#ffffff" }
};

let active: RumahlBridge | null = null;
afterEach(() => { active?.dispose(); active = null; });

describe("connectRumahlBridge", () => {
  test("performs the handshake and becomes available", async () => {
    const { target, posted } = fakeParent();
    const bridge = active = connectRumahlBridge({ target, timeoutMs: 100 });
    expect(bridge.available).toBe(true);
    expect(posted.some((message) => message.kind === "hello")).toBe(true);
    deliver(target, welcome("com.example.notes"));
    await expect(bridge.ready()).resolves.toMatchObject({ appId: "com.example.notes" });
    expect(bridge.appId).toBe("com.example.notes");
  });

  test("sends typed requests and resolves responses", async () => {
    const { target, posted } = fakeParent();
    const bridge = active = connectRumahlBridge({ target, timeoutMs: 100 });
    const promise = bridge.info();
    const request = posted.find((message) => message.method === "os.info")!;
    deliver(target, response(request.id as string, { app: { id: "com.example.notes", title: "Notes", version: "1" }, account: { displayName: "Kaim" }, mode: "desktop" }));
    await expect(promise).resolves.toMatchObject({ mode: "desktop" });
  });

  test("rejects when the shell reports an error", async () => {
    const { target, posted } = fakeParent();
    const bridge = active = connectRumahlBridge({ target, timeoutMs: 100 });
    const promise = bridge.notify({ message: "hi" });
    const request = posted.find((message) => message.method === "os.notification")!;
    deliver(target, { bridge: RUMAHL_BRIDGE, kind: "response", id: request.id, ok: false, error: { code: "unknown-method", message: "nope" } });
    await expect(promise).rejects.toBeInstanceOf(RumahlBridgeError);
  });

  test("exposes clipboard, app list and storage helpers", async () => {
    const { target, posted } = fakeParent();
    const bridge = active = connectRumahlBridge({ target, timeoutMs: 100 });

    const appsPromise = bridge.apps();
    const appsRequest = posted.find((message) => message.method === "os.apps.list")!;
    deliver(target, response(appsRequest.id as string, { apps: [] }));
    await expect(appsPromise).resolves.toEqual({ apps: [] });

    const storagePromise = bridge.storage();
    const storageRequest = posted.find((message) => message.method === "os.storage.usage")!;
    deliver(target, response(storageRequest.id as string, { usedBytes: 1, quotaBytes: 2 }));
    await expect(storagePromise).resolves.toEqual({ usedBytes: 1, quotaBytes: 2 });

    const writePromise = bridge.clipboard.write("copied");
    const writeRequest = posted.find((message) => message.method === "os.clipboard.write")!;
    expect(writeRequest.params).toEqual({ text: "copied" });
    deliver(target, response(writeRequest.id as string, { written: true }));
    await expect(writePromise).resolves.toBeUndefined();
  });

  test("invokes a capability and carries the resource", async () => {
    const { target, posted } = fakeParent();
    const bridge = active = connectRumahlBridge({ target, timeoutMs: 100 });
    const promise = bridge.invokeCapability("rumahl.files.preview", { namespace: "rumahl.files", kind: "file", key: "a" });
    const request = posted.find((message) => message.method === "os.capabilities.invoke")!;
    expect(request.params).toMatchObject({ capability: "rumahl.files.preview", resource: { namespace: "rumahl.files", kind: "file", key: "a" } });
    deliver(target, response(request.id as string, { capability: "rumahl.files.preview", outcome: "invoked" }));
    await expect(promise).resolves.toEqual({ capability: "rumahl.files.preview", outcome: "invoked" });
  });

  test("answers capability invocations when it provides them", async () => {
    const { target, posted } = fakeParent();
    const bridge = active = connectRumahlBridge({ target, timeoutMs: 100 });
    bridge.provide("com.example.notes.search", async (invocation) => ({ echo: invocation.capability, resource: invocation.resource }));
    deliver(target, { bridge: RUMAHL_BRIDGE, kind: "request", id: "r1", method: "provider.invoke", params: { capability: "com.example.notes.search", resource: { namespace: "rumahl.files", kind: "file", key: "a" } } });
    await vi.waitFor(() => expect(posted.some((message) => message.kind === "response" && message.id === "r1")).toBe(true));
    expect(posted.find((message) => message.kind === "response" && message.id === "r1")).toMatchObject({ ok: true, result: { echo: "com.example.notes.search" } });

    deliver(target, { bridge: RUMAHL_BRIDGE, kind: "request", id: "r2", method: "provider.invoke", params: { capability: "com.example.unknown" } });
    await vi.waitFor(() => expect(posted.some((message) => message.kind === "response" && message.id === "r2")).toBe(true));
    expect(posted.find((message) => message.kind === "response" && message.id === "r2")).toMatchObject({ ok: false, error: { code: "no-provider" } });
  });

  test("times out unanswered requests", async () => {
    const { target } = fakeParent();
    const bridge = active = connectRumahlBridge({ target, timeoutMs: 20 });
    await expect(bridge.theme()).rejects.toMatchObject({ code: "timeout" });
  });

  test("dispatches OS events to subscribers", async () => {
    const { target } = fakeParent();
    const bridge = active = connectRumahlBridge({ target, timeoutMs: 100 });
    const listener = vi.fn();
    const off = bridge.on("os.theme.changed", listener);
    deliver(target, { bridge: RUMAHL_BRIDGE, kind: "event", topic: "os.theme.changed", payload: { scheme: "dark" } });
    expect(listener).toHaveBeenCalledWith({ scheme: "dark" });
    off();
    deliver(target, { bridge: RUMAHL_BRIDGE, kind: "event", topic: "os.theme.changed", payload: { scheme: "light" } });
    expect(listener).toHaveBeenCalledTimes(1);
  });

  test("applyRumahlTheme projects the palette as CSS variables", () => {
    const root = document.createElement("div");
    applyRumahlTheme(fullTheme as never, root);
    expect(root.dataset.rumahlTheme).toBe("dark");
    expect(root.style.colorScheme).toBe("dark");
    expect(root.style.getPropertyValue("--rumahl-accent")).toBe("#28694c");
    expect(root.style.getPropertyValue("--rumahl-background")).toBe("#0f172a");
  });

  test("watchTheme applies the current theme and follows changes", async () => {
    const { target, posted } = fakeParent();
    const bridge = active = connectRumahlBridge({ target, timeoutMs: 100 });
    const seen: string[] = [];
    bridge.watchTheme((theme) => seen.push(theme.scheme));
    const request = posted.find((message) => message.method === "os.theme.get")!;
    deliver(target, response(request.id as string, fullTheme));
    await vi.waitFor(() => expect(seen).toContain("dark"));
    deliver(target, { bridge: RUMAHL_BRIDGE, kind: "event", topic: "os.theme.changed", payload: { ...fullTheme, scheme: "light" } });
    await vi.waitFor(() => expect(seen).toContain("light"));
  });

  test("ignores other sources and reports unavailability outside the shell", async () => {
    const { target } = fakeParent();
    const bridge = active = connectRumahlBridge({ target, timeoutMs: 100 });
    const other = { postMessage: vi.fn() } as unknown as Window;
    deliver(other, welcome());
    await Promise.resolve();
    expect(bridge.appId).toBeNull();
    const standalone = connectRumahlBridge({ target: window });
    expect(standalone.available).toBe(false);
    await expect(standalone.info()).rejects.toMatchObject({ code: "not-embedded" });
    standalone.dispose();
  });
});
