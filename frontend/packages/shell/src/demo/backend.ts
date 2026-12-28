import { parseRumahlPath } from "../apps/fsClient";
import type { ShellSnapshotV1 } from "@rumahl/contracts";
import { parseShellSnapshot } from "@rumahl/contracts/parse";
import { SHELL_EVENT_VERSION } from "@rumahl/contracts/events";
import { SHELL_EVENTS_ENDPOINT, type EventSocket, type OpenEvents } from "../live-updates";
import { SHELL_VERSION } from "../version";
import { SHELL_SNAPSHOT_ENDPOINT, type ShellRequest } from "../snapshot-client";
import { parseWorkspace } from "../preferences/Workspace";
import { validProfile } from "../preferences/AccountProfile";
import type { Preferences, OsModeSettings } from "../preferences/client";
import type { AuditEvent, ProcessInfo } from "../apps/recovery-client";
import { demoSnapshot } from "./snapshot";
import { DEMO_OWNER_ID, loadDemoState, saveDemoState, type DemoFile, type DemoFileContent, type DemoState } from "./state";
import { DemoTelemetry, seedAuditEvents } from "./telemetry";

const DEFAULT_THEME = "com.rumahl.default";

function json(value: unknown, status = 200): Response {
  return new Response(JSON.stringify(value), {
    status,
    headers: { "Content-Type": "application/json; charset=utf-8", "Cache-Control": "no-store" }
  });
}

function noContent(): Response {
  return new Response(null, { status: 204, headers: { "Cache-Control": "no-store" } });
}

function contentBytes(file: DemoFile): Uint8Array<ArrayBuffer> | null {
  if (!file.content) return null;
  if (file.content.kind === "text") return new TextEncoder().encode(file.content.value);
  try {
    const binary = atob(file.content.value);
    const bytes = new Uint8Array(binary.length);
    for (let index = 0; index < binary.length; index += 1) bytes[index] = binary.charCodeAt(index);
    return bytes;
  } catch {
    return null;
  }
}

function base64Of(bytes: Uint8Array): string {
  let binary = "";
  const chunk = 0x8000;
  for (let index = 0; index < bytes.length; index += chunk) binary += String.fromCharCode(...bytes.subarray(index, index + chunk));
  return btoa(binary);
}

function contentType(name: string): string {
  const extension = name.split(".").pop()?.toLowerCase() ?? "";
  return ({
    md: "text/markdown; charset=utf-8",
    txt: "text/plain; charset=utf-8",
    json: "application/json; charset=utf-8",
    sh: "text/x-shellscript; charset=utf-8",
    svg: "image/svg+xml",
    png: "image/png",
    jpg: "image/jpeg",
    jpeg: "image/jpeg",
    webp: "image/webp",
    gif: "image/gif"
  } as Record<string, string>)[extension] ?? "application/octet-stream";
}

function validName(name: string): boolean {
  return name.length > 0 && name.length <= 255 && name !== "." && name !== ".." && !/[/\\\0]/.test(name);
}

export class DemoBackend {
  private snapshot: ShellSnapshotV1;
  private state: DemoState;
  private readonly telemetry = new DemoTelemetry();
  private readonly auditEvents: AuditEvent[];
  private nextAuditSequence: number;
  private readonly processStates = new Map<number, string>();
  private readonly terminatedPids = new Set<number>();
  private readonly sockets = new Set<DemoEventSocket>();
  private webSettings = { redirectHttpToHttps: false };
  private systemUpdateSettings = { channel: "stable" as "stable" | "beta", autoDownload: false, sequential: true, checkedAt: Math.floor(Date.now() / 1000) - 600 };
  private networkSettings = {
    available: true,
    wired: [{ interface: "eth0", mode: "auto" as "auto" | "static", address: null as string | null, prefix: null as number | null, gateway: null as string | null, dns: [] as string[] }],
    wifi: [{ ssid: "Home Network", security: "psk" as "psk" | "open", hidden: false }]
  };

  constructor(options: { widgetOrigin?: string } = {}) {
    void options;
    this.state = loadDemoState();
    this.auditEvents = seedAuditEvents();
    this.nextAuditSequence = this.auditEvents.reduce((highest, event) => Math.max(highest, event.sequence), 0) + 1;
    const profile = this.state.profile;
    const observed = Date.now();
    this.snapshot = parseShellSnapshot({
      ...demoSnapshot,
      user: validProfile(profile) && profile.ownerId === DEMO_OWNER_ID
        ? { ...demoSnapshot.user, displayName: profile.displayName, locale: profile.locale }
        : demoSnapshot.user,
      revision: "demo-only-revision-001",
      apps: [],
      systemStatus: {
        ...demoSnapshot.systemStatus,
        installedAppCount: 0,
        observedAtUnixMs: observed,
        lastActivityAtUnixMs: observed
      },
      contributions: []
    });
  }

  private async storeFetch(requestUrl: URL): Promise<Response> {
    const raw = requestUrl.searchParams.get("url") ?? "";
    let target: URL;
    try { target = new URL(raw); } catch { return json({ error: "invalid store URL" }, 400); }
    if (target.protocol !== "https:" || target.hostname !== "store.rumahl.com" ||
        target.pathname !== "/store.json" || target.username || target.password || target.hash) {
      return json({ error: "store source is not available in the demo" }, 403);
    }
    try {
      const response = await fetch(target, {
        headers: { accept: "application/json" },
        signal: AbortSignal.timeout(10_000)
      });
      if (!response.ok) return json({ error: "store source unavailable" }, 503);
      const body = await response.text();
      return new Response(body, {
        status: 200,
        headers: {
          "Content-Type": "application/json; charset=utf-8",
          "Cache-Control": "no-store"
        }
      });
    } catch {
      return json({ error: "store source unavailable" }, 503);
    }
  }

  private storeImage(requestUrl: URL): Response {
    const raw = requestUrl.searchParams.get("url") ?? "";
    let target: URL;
    try { target = new URL(raw); } catch { return json({ error: "invalid image URL" }, 400); }
    // Redirect rather than proxy: store.rumahl.com images are public but do not
    // send CORS headers. The browser can still load them in an <img>.
    if (target.protocol !== "https:" || target.hostname !== "store.rumahl.com" ||
        target.pathname !== "/media" || target.username || target.password || target.hash) {
      return json({ error: "image source is not available in the demo" }, 403);
    }
    return Response.redirect(target.href, 302);
  }

  readonly request: ShellRequest = async (input, init) => {
    const url = new URL(typeof input === "string" ? input : input.toString(), location.href);
    const method = init?.method ?? "GET";
    const path = url.pathname;

    if (path === "/api/v1/shell/store/fetch" && method === "GET") return this.storeFetch(url);
    if (path === "/api/v1/shell/store/image" && method === "GET") return this.storeImage(url);
    if (path === SHELL_SNAPSHOT_ENDPOINT && method === "GET") return json(this.snapshot);
    if (path === "/api/v1/shell/apps" && method === "GET") return json({ catalogVersion: 1, apps: [] });
    if (path === "/api/v1/shell/apps/operations" && method === "GET") return json({ operationListVersion: 1, operations: [] });
    if (path === "/api/v1/shell/apps/status" && method === "GET") return json({ statusVersion: 1, apps: [] });
    if (path === "/api/v1/shell/streams" && method === "GET") return json({ sessions: [] });
    if (path === "/api/v1/shell/theme-policy" && method === "GET") return json({ allowFullAccessThemes: true });
    if (path === "/api/v1/shell/app-icons" && method === "GET") return json({ appIconsVersion: 1, icons: {} });
    if (path === "/api/v1/shell/app-icons" && method === "PUT") return noContent();
    if (path === "/api/v1/shell/warnings" && method === "GET") return json({
      warningsVersion: 1, revision: "demo-1", observedAt: Math.floor(Date.now() / 1000), warnings: []
    });
    if (path === "/api/v1/shell/report" && method === "POST") {
      const body = await this.body(init);
      if (typeof body.action === "string" && body.action.trim()) {
        this.recordAudit("user:demo", "activity", "success", body.action.trim().slice(0, 200));
      }
      return noContent();
    }
    if (path === "/api/v1/shell/health" && method === "GET") {
      return json(this.telemetry.health(Date.now(), this.auditEvents[0]?.sequence ?? 0));
    }
    if (path === "/api/v1/recovery/settings" && method === "GET") return json({ autoRepair: true, safeMode: false, disabledApps: [] });
    if (path === "/api/v1/recovery/settings" && method === "PUT") return noContent();
    if (path === "/api/v1/recovery/sensors" && method === "GET") return json(this.telemetry.sensors());
    if (path === "/api/v1/recovery/components" && method === "GET") return json({ recoveryVersion: 1, components: this.telemetry.components() });
    if (path === "/api/v1/recovery/audit" && method === "GET") return json(this.audit(url));
    if (path === "/api/v1/recovery/restart" && method === "POST") return noContent();
    if (path === "/api/v1/shell/processes" && method === "GET") return json(this.processSnapshot());
    if (path === "/api/v1/shell/processes/action" && method === "POST") return this.processAction(init);
    if (path === "/api/v1/shell/activity/journal" && method === "GET") return json(this.telemetry.journal(url));
    if (path === "/api/v1/shell/system-updates" && method === "GET") return json(this.systemUpdateStatus());
    if (path === "/api/v1/shell/system-updates" && method === "PUT") {
      return this.body(init).then((body) => {
        if (body.channel === "stable" || body.channel === "beta") this.systemUpdateSettings.channel = body.channel;
        if (typeof body.autoDownload === "boolean") this.systemUpdateSettings.autoDownload = body.autoDownload;
        if (typeof body.sequential === "boolean") this.systemUpdateSettings.sequential = body.sequential;
        return json(this.systemUpdateStatus());
      });
    }
    if (path === "/api/v1/shell/system-updates/check" && method === "POST") {
      this.systemUpdateSettings.checkedAt = Math.floor(Date.now() / 1000);
      return json(this.systemUpdateStatus());
    }
    if (path.startsWith("/api/v1/shell/system-updates/") && method === "POST") {
      return json({ error: "updates are read-only in the demo" }, 501);
    }
    if (path === "/api/v1/shell/system" && method === "GET") return json(this.systemInfo());
    if (path === "/api/v1/shell/system/storage" && method === "GET") return json(this.telemetry.storageDetail(this.state.files));
    if (path === "/api/v1/shell/system/network-settings" && method === "GET") return json(this.networkSettings);
    if (path === "/api/v1/shell/system/web-settings" && method === "GET") return json({ available: true, redirectHttpToHttps: this.webSettings.redirectHttpToHttps });
    if (path === "/api/v1/shell/system/web-settings" && method === "POST") {
      const raw = init?.body;
      const body = raw ? JSON.parse(String(raw)) as { redirectHttpToHttps?: unknown } : null;
      this.webSettings.redirectHttpToHttps = body?.redirectHttpToHttps === true;
      return json({ ok: true, redirectHttpToHttps: this.webSettings.redirectHttpToHttps });
    }
    if (path === "/api/v1/shell/system/network/wired" && method === "POST") return this.applyDemoWired(init);
    if (path === "/api/v1/shell/system/network/wifi" && method === "POST") return this.applyDemoWifi(init);
    if (path === "/api/v1/shell/system/network/wifi/forget" && method === "POST") return this.forgetDemoWifi(init);
    if (path === "/api/v1/shell/system/network-test" && method === "POST") return json({
      ok: true,
      at: Math.floor(Date.now() / 1000),
      checks: [
        { id: "gateway", target: "192.168.1.1", ok: true },
        { id: "dns-server", target: "1.1.1.1", ok: true },
        { id: "resolver", target: "one.one.one.one", ok: true },
        { id: "internet", target: "1.1.1.1:53", ok: true }
      ]
    });
    if (path === "/api/v1/device/addresses" && method === "GET") {
      const wired = this.networkSettings.wired.find((entry) => entry.interface === "eth0");
      return json({ addresses: wired?.mode === "static" && wired.address ? [wired.address] : ["192.168.1.20"] });
    }
    if (path === "/api/v1/shell/sessions" && method === "GET") {
      const now = Math.floor(Date.now() / 1000);
      return json({ sessions: [{
        sessionId: "00000000-0000-4000-8000-000000000001", userId: DEMO_OWNER_ID,
        username: this.snapshot.user.username ?? (this.snapshot.user.displayName.toLowerCase() || "demo"),
        displayName: this.snapshot.user.displayName, authenticatedAt: now - 3600,
        lastSeenAt: now, expiresAt: now + 86400, revokedAt: null, active: true, current: true
      }] });
    }
    if (path.startsWith("/api/v1/shell/sessions/") && method === "DELETE") return noContent();
    if (path === "/api/v1/shell/preferences") return this.preferences(init, method);
    if (path === "/api/v1/shell/profile") return this.profile(init, method);
    if (path === "/api/v1/shell/os-mode") return this.osMode(init, method);
    if (path === "/api/v1/shell/workspace") return this.workspace(init, method);
    if (path === "/api/v1/files") return this.files(url, init, method);
    if (path === "/api/v1/files/content" && method === "GET") return this.fileContent(url);
    if (path === "/api/v1/files/content" && method === "PUT") return this.writeContent(url, init);
    if (path === "/api/v1/shell/fs" && method === "GET") return this.hostFiles(url);
    if (path === "/api/v1/shell/fs/resolve" && method === "GET") {
      const username = this.snapshot.user.username ?? (this.snapshot.user.displayName.toLowerCase() || "demo");
      const parsed = parseRumahlPath(url.searchParams.get("path") ?? "", username);
      if (!parsed) return json({ error: "invalid" }, 400);
      if (parsed.area === "root") {
        return json({ fsVersion: 1, area: "root", uri: "/", path: "/",
          relative: "", name: "Root", directory: true, writable: false, id: null, trail: null });
      }
      if (parsed.area === "users") {
        return json({ fsVersion: 1, area: "users", uri: "/user/", path: "/user/",
          relative: "", name: "user", directory: true, writable: false, id: null, trail: null });
      }
      if (parsed.area === "shared") {
        return json({ fsVersion: 1, area: "shared", uri: parsed.canonical, path: parsed.canonical,
          relative: parsed.relative, name: parsed.relative ? parsed.relative.split("/").at(-1) : "Shared", directory: true, writable: true, id: null, trail: null });
      }
      if (parsed.area === "desktop") {
        return json({ fsVersion: 1, area: "desktop", uri: parsed.canonical, path: parsed.canonical,
          relative: "", name: "Desktop", directory: true, writable: true, id: null, trail: null });
      }
      if (parsed.area !== "home") return json({ error: "denied" }, 403);
      const home = `/user/${username}`;
      if (parsed.canonical !== home && !parsed.canonical.startsWith(`${home}/`)) {
        return json({ error: "denied" }, 403);
      }
      const trail: { id: string; name: string; directory: boolean }[] = [];
      let current = { id: "root", name: "", directory: true };
      for (const name of parsed.relative.split("/").filter(Boolean)) {
        const file = this.state.files.find(entry => entry.parent === current.id && entry.name === name);
        if (!current.directory || !file) return json({ error: "missing" }, 404);
        current = { id: file.id, name, directory: file.directory };
        trail.push(current);
      }
      return json({ fsVersion: 1, area: "home", uri: parsed.canonical, path: parsed.canonical,
        relative: parsed.relative, writable: true, trail, ...current });
    }
    if (path === "/api/v1/shell/fs/content" && method === "GET") return this.hostContent(url);
    if (path === "/api/v1/shell/capabilities/invoke" && method === "POST") {
      const body = await this.body(init);
      const capability = typeof body.capability === "string" ? body.capability : "";
      return json({ capabilityVersion: 1, capability, outcome: "denied" });
    }

    return json({ error: "demo route not found" }, 404);
  };

  readonly openEvents: OpenEvents = (url) => {
    if (new URL(url).pathname !== SHELL_EVENTS_ENDPOINT) throw new Error("demo event route not found");
    const socket = new DemoEventSocket(() => this.sockets.delete(socket));
    this.sockets.add(socket);
    queueMicrotask(() => socket.open());
    return socket;
  };

  publishSnapshot(value: unknown): void {
    this.snapshot = parseShellSnapshot(value);
    const event = JSON.stringify({ eventVersion: SHELL_EVENT_VERSION, kind: "snapshot_changed", revision: this.snapshot.revision });
    for (const socket of this.sockets) socket.send(event);
  }

  private async body(init: RequestInit | undefined): Promise<Record<string, unknown>> {
    try {
      const value = typeof init?.body === "string" ? JSON.parse(init.body) : null;
      return value && typeof value === "object" && !Array.isArray(value) ? value as Record<string, unknown> : {};
    } catch {
      return {};
    }
  }

  private systemInfo() {
    const value = this.telemetry.systemInfo();
    const wired = this.networkSettings.wired.find((entry) => entry.interface === "eth0");
    if (wired?.mode === "static" && wired.address && wired.prefix) {
      const adapter = value.system.network.interfaces[0];
      if (adapter) adapter.addresses = [`${wired.address}/${wired.prefix}`];
      value.system.network.gateway = wired.gateway || null;
      value.system.network.dns = [...wired.dns];
    }
    return value;
  }

  private systemUpdateStatus() {
    return {
      systemUpdateVersion: 1,
      disabled: null,
      repository: "https://github.com/rumahl/rumahl",
      installedVersion: SHELL_VERSION,
      channel: this.systemUpdateSettings.channel,
      autoDownload: this.systemUpdateSettings.autoDownload,
      sequential: this.systemUpdateSettings.sequential,
      chainTarget: null,
      checking: false,
      checkedAt: this.systemUpdateSettings.checkedAt,
      error: null,
      errorDetail: null,
      installing: false,
      selectedVersion: null,
      update: null,
      updates: [],
      download: null,
      system: {
        ok: true,
        activeSlot: "A",
        nextSlot: "B",
        bootOk: true,
        bootCount: 1,
        rollbackArmed: false,
        rollbackAvailable: true,
        updatedVersion: null,
        installProgress: null
      }
    };
  }

  private recordAudit(actor: string, action: string, outcome: AuditEvent["outcome"], target: string | null) {
    this.auditEvents.unshift({
      sequence: this.nextAuditSequence++,
      at: Math.floor(Date.now() / 1000),
      actor,
      action,
      outcome,
      target
    });
    if (this.auditEvents.length > 500) this.auditEvents.length = 500;
  }

  private audit(url: URL) {
    const action = url.searchParams.get("action") ?? "";
    const actor = url.searchParams.get("actor") ?? "";
    const outcome = url.searchParams.get("outcome") ?? "";
    const target = url.searchParams.get("target") ?? "";
    const sinceValue = url.searchParams.get("since");
    const since = sinceValue !== null && sinceValue.trim() !== "" ? Number(sinceValue) : Number.NaN;
    const limitValue = url.searchParams.get("limit");
    const requestedLimit = limitValue !== null && limitValue.trim() !== "" ? Number(limitValue) : Number.NaN;
    const limit = Number.isFinite(requestedLimit) ? Math.min(500, Math.max(0, Math.trunc(requestedLimit))) : 100;
    const offsetValue = url.searchParams.get("offset");
    const requestedOffset = offsetValue !== null && offsetValue.trim() !== "" ? Number(offsetValue) : Number.NaN;
    const offset = Number.isFinite(requestedOffset) ? Math.max(0, Math.trunc(requestedOffset)) : 0;
    const events = this.auditEvents.filter((event) =>
      (!action || event.action === action) &&
      (!actor || event.actor === actor) &&
      (!outcome || event.outcome === outcome) &&
      (!target || (event.target ?? "").includes(target)) &&
      (!Number.isFinite(since) || event.at >= since)
    );
    const page = events.slice(offset, offset + limit);
    const nextOffset = limit > 0 && page.length === limit && offset + page.length < events.length
      ? offset + page.length
      : null;
    return { recoveryVersion: 1, events: page, nextOffset };
  }

  private processSnapshot() {
    const processes: ProcessInfo[] = this.telemetry.processes()
      .filter((process) => !this.terminatedPids.has(process.pid))
      .map((process) => {
        const state = this.processStates.get(process.pid);
        return state ? { ...process, state } : process;
      });
    return {
      processesVersion: 1,
      at: Math.floor(Date.now() / 1000),
      count: processes.length,
      processes
    };
  }

  private processAction(init: RequestInit | undefined): Promise<Response> {
    return this.body(init).then((body) => {
      const action = body.action;
      const pids = Array.isArray(body.pids)
        ? body.pids.filter((pid): pid is number => typeof pid === "number" && Number.isSafeInteger(pid) && pid > 0)
        : [];
      if ((action !== "terminate" && action !== "kill" && action !== "suspend" && action !== "resume") || pids.length === 0) {
        return json({ error: "invalid-request" }, 400);
      }
      const current = this.telemetry.processes();
      const results = pids.map((pid) => {
        const process = current.find((entry) => entry.pid === pid);
        if (!process || this.terminatedPids.has(pid)) return { pid, ok: false, error: "not-found" };
        if (process.protected) return { pid, ok: false, error: "protected" };
        if (action === "suspend") this.processStates.set(pid, "T");
        else if (action === "resume") this.processStates.set(pid, "S");
        else {
          this.processStates.delete(pid);
          this.terminatedPids.add(pid);
        }
        return { pid, ok: true };
      });
      this.recordAudit(
        "user:demo",
        "maintenance",
        results.some((result) => !result.ok) ? "denied" : "success",
        "process-action"
      );
      return json({ results });
    });
  }

  private applyDemoWired(init: RequestInit | undefined): Promise<Response> {
    return this.body(init).then((input) => {
      const iface = typeof input.interface === "string" ? input.interface : "";
      const mode: "auto" | "static" | null = input.mode === "static" ? "static" : input.mode === "auto" ? "auto" : null;
      if (!iface || !mode) return json({ error: "invalid-network-setting" }, 400);
      if (mode === "static") {
        const address = typeof input.address === "string" ? input.address.trim() : "";
        const prefix = typeof input.prefix === "number" ? input.prefix : Number.NaN;
        if (!/^\d{1,3}(\.\d{1,3}){3}$/.test(address) || !(prefix >= 1 && prefix <= 32)) return json({ error: "invalid-network-setting" }, 400);
        const gateway = typeof input.gateway === "string" && input.gateway.trim() ? input.gateway.trim() : null;
        if (gateway && !/^\d{1,3}(\.\d{1,3}){3}$/.test(gateway)) return json({ error: "invalid-network-setting" }, 400);
        const dns = Array.isArray(input.dns) ? input.dns.filter((entry): entry is string => typeof entry === "string" && entry.trim().length > 0).map((entry) => entry.trim()) : [];
        const entry = { interface: iface, mode, address, prefix, gateway, dns };
        const index = this.networkSettings.wired.findIndex((item) => item.interface === iface);
        if (index >= 0) this.networkSettings.wired[index] = entry;
        else this.networkSettings.wired.push(entry);
      } else {
        const entry = { interface: iface, mode, address: null, prefix: null, gateway: null, dns: [] };
        const index = this.networkSettings.wired.findIndex((item) => item.interface === iface);
        if (index >= 0) this.networkSettings.wired[index] = entry;
        else this.networkSettings.wired.push(entry);
      }
      return json({ ok: true });
    });
  }

  private applyDemoWifi(init: RequestInit | undefined): Promise<Response> {
    return this.body(init).then((input) => {
      const ssid = typeof input.ssid === "string" ? input.ssid : "";
      const security = input.security === "psk" || input.security === "open" ? input.security : null;
      if (!ssid || !security) return json({ error: "invalid-wifi-setting" }, 400);
      if (security === "psk") {
        const password = typeof input.password === "string" ? input.password : "";
        if (password.length < 8 || password.length > 63) return json({ error: "invalid-wifi-setting" }, 400);
      }
      const hidden = input.hidden === true;
      const index = this.networkSettings.wifi.findIndex((item) => item.ssid === ssid);
      if (index >= 0) this.networkSettings.wifi[index] = { ssid, security, hidden };
      else this.networkSettings.wifi.push({ ssid, security, hidden });
      this.networkSettings.wifi.sort((left, right) => left.ssid.localeCompare(right.ssid));
      return json({ ok: true });
    });
  }

  private forgetDemoWifi(init: RequestInit | undefined): Promise<Response> {
    return this.body(init).then((input) => {
      const ssid = typeof input.ssid === "string" ? input.ssid : "";
      if (!ssid) return json({ error: "invalid-wifi-setting" }, 400);
      this.networkSettings.wifi = this.networkSettings.wifi.filter((entry) => entry.ssid !== ssid);
      return json({ ok: true });
    });
  }

  private async profile(init: RequestInit | undefined, method: string): Promise<Response> {
    if (method === "GET") {
      const saved = this.state.profile;
      const { displayName, locale } = this.snapshot.user;
      return json({ ownerId: DEMO_OWNER_ID, displayName, locale,
        avatar: validProfile(saved) && saved.ownerId === DEMO_OWNER_ID ? saved.avatar : "" });
    }
    if (method !== "PUT") return json({ error: "method not allowed" }, 405);
    const input = await this.body(init);
    if (!validProfile(input) || Object.keys(input).length !== 4) return json({ error: "invalid profile" }, 400);
    if (input.ownerId !== DEMO_OWNER_ID) return json({ error: "conflict" }, 409);
    const { ownerId, locale, avatar } = input;
    const displayName = input.displayName.trim();
    this.state.profile = { ownerId, displayName, locale, avatar };
    this.snapshot = { ...this.snapshot, user: { ...this.snapshot.user, displayName, locale } };
    saveDemoState(this.state);
    return noContent();
  }

  private async preferences(init: RequestInit | undefined, method: string): Promise<Response> {
    if (method === "GET") return json(this.preferencesValue());
    if (method !== "PUT") return json({ error: "method not allowed" }, 405);
    return this.body(init).then((body) => {
      const revision = body.revision;
      const scope = body.scope === "device" ? "device" : body.scope === "user" ? "user" : null;
      const key = body.key;
      if (revision !== this.state.preferences.revision || scope === null || (key !== "shell.mode" && key !== "shell.theme"))
        return json({ error: "conflict" }, 409);
      const value = body.value;
      if (key === "shell.mode") {
        if (value !== null && value !== "desktop" && value !== "launcher" && value !== "mobile") return json({ error: "invalid value" }, 400);
        if (scope === "user") this.state.preferences.user.shellMode = (value as "desktop" | "launcher" | "mobile" | null) ?? "desktop";
        else this.state.preferences.device.shellMode = value as "desktop" | "launcher" | "mobile" | null;
      } else {
        if (value !== null && (typeof value !== "string" || value.length > 128)) return json({ error: "invalid value" }, 400);
        if (scope === "user") this.state.preferences.user.shellTheme = (value as string | null) ?? DEFAULT_THEME;
        else this.state.preferences.device.shellTheme = value as string | null;
      }
      this.state.preferences.revision += 1;
      saveDemoState(this.state);
      return json(this.preferencesValue());
    });
  }

  private preferencesValue(): Preferences {
    const { revision, user, device } = this.state.preferences;
    return {
      settingsVersion: 1, ownerId: DEMO_OWNER_ID, revision, user, device,
      effective: { shellMode: device.shellMode ?? user.shellMode, shellTheme: device.shellTheme ?? user.shellTheme }
    };
  }

  private async osMode(init: RequestInit | undefined, method: string): Promise<Response> {
    if (method === "GET") return json(this.osModeValue());
    if (method !== "PUT") return json({ error: "method not allowed" }, 405);
    return this.body(init).then((body) => {
      const revision = body.revision;
      const scope = body.scope === "device" ? "device" : body.scope === "user" ? "user" : null;
      const mode = body.mode;
      if (revision !== this.state.osMode.revision || scope === null ||
          (mode !== null && mode !== "guided" && mode !== "advanced" && mode !== "developer"))
        return json({ error: "conflict" }, 409);
      if (scope === "user") this.state.osMode.user.osMode = mode === null ? "guided" : mode;
      else this.state.osMode.device.osMode = mode;
      this.state.osMode.revision += 1;
      saveDemoState(this.state);
      return json(this.osModeValue());
    });
  }

  private osModeValue(): OsModeSettings {
    const { revision, user, device } = this.state.osMode;
    return { settingsVersion: 1, ownerId: DEMO_OWNER_ID, revision, user, device, effective: { osMode: device.osMode ?? user.osMode } };
  }

  private async workspace(init: RequestInit | undefined, method: string): Promise<Response> {
    if (method === "GET") return json(this.workspaceValue());
    if (method !== "PUT") return json({ error: "method not allowed" }, 405);
    return this.body(init).then((body) => {
      if (body.revision !== this.state.workspace.revision) return json({ error: "conflict" }, 409);
      const scope = body.scope === "device" ? "device" : body.scope === "user" ? "user" : null;
      if (scope === null) return json({ error: "invalid scope" }, 400);
      let value = body.value;
      if (value !== null) {
        try { value = parseWorkspace(value); } catch { return json({ error: "invalid workspace" }, 400); }
      }
      this.state.workspace[scope] = value as DemoState["workspace"]["device"];
      this.state.workspace.revision += 1;
      saveDemoState(this.state);
      return json(this.workspaceValue());
    });
  }

  private workspaceValue() {
    return { ownerId: DEMO_OWNER_ID, revision: this.state.workspace.revision, user: this.state.workspace.user, device: this.state.workspace.device };
  }

  private files(url: URL, init: RequestInit | undefined, method: string): Response | Promise<Response> {
    if (method === "GET") {
      const parent = url.searchParams.get("parent") ?? "root";
      if (parent !== "root" && !this.state.files.some((file) => file.id === parent && file.directory)) return json({ error: "not found" }, 404);
      const query = url.searchParams.get("q")?.trim().toLowerCase() ?? "";
      const offset = Math.max(0, Number(url.searchParams.get("offset")) || 0);
      const limit = Math.min(1000, Math.max(1, Number(url.searchParams.get("limit")) || 200));
      const counts = new Map<string, number>();
      for (const file of this.state.files) counts.set(file.parent, (counts.get(file.parent) ?? 0) + 1);
      const entries = this.state.files.filter((file) => file.parent === parent && file.name.toLowerCase().includes(query))
        .sort((left, right) => Number(right.directory) - Number(left.directory) || left.name.localeCompare(right.name))
        .map(({ id, name, directory, size }) => ({ id, name, directory, size,
          ...(directory ? { children: counts.get(id) ?? 0 } : {}) }));
      const result = json(entries.slice(offset, offset + limit));
      result.headers.set("x-total-count", String(entries.length));
      return result;
    }
    if (method === "POST") {
      const parent = url.searchParams.get("parent") ?? "root";
      const name = url.searchParams.get("name") ?? "";
      const directory = url.searchParams.get("directory") === "true";
      if (!validName(name)) return json({ error: "invalid name" }, 400);
      if (this.state.files.some((file) => file.parent === parent && file.name === name)) return json({ error: "conflict" }, 409);
      return (async () => {
        const content = directory ? undefined : await this.uploadedContent(init);
        const size = content?.size ?? 0;
        const file: DemoFile = { id: `file-${this.state.nextFileId++}`, parent, name, directory, size, ...(content ? { contentType: contentType(name), content: content.value } : {}) };
        this.state.files.push(file);
        saveDemoState(this.state);
        return json({ id: file.id, name: file.name, directory: file.directory, size: file.size });
      })();
    }
    if (method === "PUT") {
      const id = url.searchParams.get("id");
      const file = this.state.files.find((entry) => entry.id === id);
      if (!file) return json({ error: "not found" }, 404);
      const name = url.searchParams.get("name") ?? file.name;
      const parent = url.searchParams.get("parent") ?? file.parent;
      if (!validName(name)) return json({ error: "invalid name" }, 400);
      if (this.state.files.some((entry) => entry.id !== id && entry.parent === parent && entry.name === name)) return json({ error: "conflict" }, 409);
      file.name = name;
      file.parent = parent;
      saveDemoState(this.state);
      return json({ id: file.id, name: file.name, directory: file.directory, size: file.size });
    }
    if (method === "DELETE") {
      const id = url.searchParams.get("id");
      if (!id || !this.state.files.some((entry) => entry.id === id)) return json({ error: "not found" }, 404);
      this.removeFile(id);
      saveDemoState(this.state);
      return noContent();
    }
    return json({ error: "method not allowed" }, 405);
  }

  private async uploadedContent(init: RequestInit | undefined): Promise<{ value: DemoFileContent; size: number } | undefined> {
    if (init?.body == null) return { size: 0, value: { kind: "text", value: "" } };
    try {
      const buffer = await new Response(init.body as BodyInit).arrayBuffer();
      const bytes = new Uint8Array(buffer);
      let binary = "";
      const chunk = 0x8000;
      for (let index = 0; index < bytes.length; index += chunk)
        binary += String.fromCharCode(...bytes.subarray(index, index + chunk));
      return { value: { kind: "base64", value: btoa(binary) }, size: bytes.length };
    } catch {
      return undefined;
    }
  }

  private removeFile(id: string): void {
    for (const child of this.state.files.filter((file) => file.parent === id)) this.removeFile(child.id);
    this.state.files = this.state.files.filter((file) => file.id !== id);
  }

  private async writeContent(url: URL, init: RequestInit | undefined): Promise<Response> {
    const file = this.state.files.find((entry) => entry.id === url.searchParams.get("id") && !entry.directory);
    if (!file) return json({ error: "not found" }, 404);
    if (init?.body == null) return json({ error: "invalid" }, 400);
    let bytes: Uint8Array;
    try {
      bytes = new Uint8Array(await new Response(init.body as BodyInit).arrayBuffer());
    } catch {
      return json({ error: "invalid" }, 400);
    }
    if (bytes.byteLength > 512 * 1024 * 1024) return json({ error: "limit" }, 413);
    let text: string | null;
    try {
      text = new TextDecoder("utf-8", { fatal: true }).decode(bytes);
    } catch {
      text = null;
    }
    file.content = text !== null && !text.includes("\u0000") ? { kind: "text", value: text } : { kind: "base64", value: base64Of(bytes) };
    file.size = bytes.byteLength;
    file.contentType = contentType(file.name);
    saveDemoState(this.state);
    return noContent();
  }

  private fileContent(url: URL): Response {
    const file = this.state.files.find((entry) => entry.id === url.searchParams.get("id") && !entry.directory);
    if (!file) return json({ error: "not found" }, 404);
    const bytes = contentBytes(file);
    if (!bytes) return json({ error: "not found" }, 404);
    return new Response(bytes, {
      headers: {
        "Content-Type": file.contentType ?? contentType(file.name),
        "Content-Disposition": `attachment; filename="${file.name.replace(/["\\]/g, "_")}"`,
        "Cache-Control": "no-store"
      }
    });
  }

  private hostFiles(url: URL): Response {
    const requested = url.searchParams.get("path") ?? "";
    const areaParam = url.searchParams.get("area");
    if (areaParam === "root") {
      return json({ fsVersion: 1, area: "root", path: requested, entries: [
        { name: "user", directory: true, size: 0, modified: 0 },
        { name: "apps", directory: true, size: 0, modified: 0 },
        { name: "system", directory: true, size: 0, modified: 0 }
      ] });
    }
    if (areaParam === "users" || areaParam === "user") {
      const username = this.snapshot.user.username ?? (this.snapshot.user.displayName.toLowerCase() || "demo");
      return json({ fsVersion: 1, area: "users", path: requested, entries: [
        { name: "shared", directory: true, size: 0, modified: 0 },
        { name: username, directory: true, size: 0, modified: 0 }
      ] });
    }
    if (areaParam === "shared") {
      return json({ fsVersion: 1, area: "shared", path: requested, entries: [] });
    }
    const area = areaParam === "system" ? "system" : "apps";
    const entries = area === "apps"
      ? requested === "" ? []
        : [{ name: "manifest.json", directory: false, size: 128, modified: 1_790_000_000 }]
      : requested === "" ? [
          { name: "etc", directory: true, size: 0, modified: 1_790_000_000 },
          { name: "var", directory: true, size: 0, modified: 1_790_000_000 }
        ] : [{ name: "rumahl.conf", directory: false, size: 64, modified: 1_790_000_000 }];
    return json({ fsVersion: 1, area, path: requested, entries });
  }

  private hostContent(url: URL): Response {
    const path = url.searchParams.get("path") ?? "";
    const text = path.endsWith("manifest.json")
      ? '{"demo":true,"signed":false}'
      : path.endsWith("rumahl.conf") ? "mode=advanced\nsync=local\n" : "Demo host file\n";
    return new Response(text, { headers: { "Content-Type": "text/plain; charset=utf-8", "Cache-Control": "no-store" } });
  }
}

class DemoEventSocket implements EventSocket {
  onclose: ((event: CloseEvent) => void) | null = null;
  onerror: ((event: Event) => void) | null = null;
  onmessage: ((event: MessageEvent) => void) | null = null;
  onopen: ((event: Event) => void) | null = null;
  private closed = false;

  constructor(private readonly remove: () => void) {}

  open(): void {
    if (!this.closed) this.onopen?.(new Event("open"));
  }

  send(data: string): void {
    if (!this.closed) this.onmessage?.(new MessageEvent("message", { data }));
  }

  close(): void {
    if (this.closed) return;
    this.closed = true;
    this.remove();
    this.onclose?.(new CloseEvent("close"));
  }
}
