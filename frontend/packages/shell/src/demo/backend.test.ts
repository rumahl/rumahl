import { beforeEach, describe, expect, test } from "vitest";
import { DemoBackend } from "./backend";
import { DemoTelemetry } from "./telemetry";
const json = (response: Response) => response.json() as Promise<Record<string, unknown>>;

beforeEach(() => localStorage.clear());

describe("demo backend", () => {
  test("keeps the profile across reloads and rejects foreign accounts and role changes", async () => {
    const backend = new DemoBackend();
    const path = "/api/v1/shell/profile";
    const initial = await json(await backend.request(path));
    const save = (changes: object) => backend.request(path, { method: "PUT", body: JSON.stringify({ ...initial, ...changes }) });
    expect((await save({ ownerId: "another" })).status).toBe(409);
    expect((await save({ role: "owner" })).status).toBe(400);
    expect((await save({ avatar: "file:///test.png" })).status).toBe(400);
    expect((await save({ displayName: "Mara", locale: "de-DE" })).status).toBe(204);
    expect(await json(await new DemoBackend().request(path))).toEqual({ ...initial, displayName: "Mara", locale: "de-DE" });
  });

  test("serves a shell snapshot without fake sample apps or contributions", async () => {
    const backend = new DemoBackend();
    const snapshot = await json(await backend.request("/api/v1/shell/snapshot"));
    expect(snapshot.snapshotVersion).toBe(1);
    expect(snapshot.apps).toEqual([]);
    expect(snapshot.contributions).toEqual([]);
    expect(snapshot.systemStatus).toMatchObject({ installedAppCount: 0 });
    const catalog = await json(await backend.request("/api/v1/shell/apps"));
    expect(catalog).toEqual({ catalogVersion: 1, apps: [] });
    const operations = await json(await backend.request("/api/v1/shell/apps/operations"));
    expect(operations).toEqual({ operationListVersion: 1, operations: [] });
    const statuses = await json(await backend.request("/api/v1/shell/apps/status"));
    expect(statuses).toEqual({ statusVersion: 1, apps: [] });
  });

  test("simulates live sensors, processes, audit events and journals", async () => {
    const backend = new DemoBackend();
    const sensors = await json(await backend.request("/api/v1/recovery/sensors"));
    expect(sensors).toMatchObject({ sensorsVersion: 1, host: "rumahl-demo", cores: 8 });
    expect(sensors.metrics as unknown[]).toHaveLength(3);
    expect(sensors.coreUsage as unknown[]).toHaveLength(8);
    expect(sensors.network).toBeTruthy();
    expect(sensors.disk).toBeTruthy();
    const info = await json(await backend.request("/api/v1/shell/system"));
    expect(info.hardware).toBeTruthy();
    expect((info.hardware as { sensors: { metrics: unknown[] } }).sensors.metrics).toHaveLength(3);
    const processes = await json(await backend.request("/api/v1/shell/processes"));
    expect(processes.processesVersion).toBe(1);
    expect(processes.count as number).toBeGreaterThan(5);
    const audit = await json(await backend.request("/api/v1/recovery/audit?limit=10"));
    expect((audit.events as unknown[]).length).toBeGreaterThan(5);
    expect(audit.nextOffset).toBe(10);
    const filtered = await json(await backend.request("/api/v1/recovery/audit?action=sign-in"));
    expect(filtered.events).toMatchObject([{ action: "sign-in", outcome: "success" }]);
    await backend.request("/api/v1/shell/report", { method: "POST", body: JSON.stringify({ action: "navigate /app/files" }) });
    const latest = await json(await backend.request("/api/v1/recovery/audit?limit=1"));
    expect(latest.events).toMatchObject([{ action: "activity", target: "navigate /app/files" }]);
    const journal = await json(await backend.request("/api/v1/shell/activity/journal?channel=system"));
    expect(journal.journalVersion).toBe(1);
    expect((journal.entries as unknown[]).length).toBeGreaterThan(5);
  });

  test("telemetry changes smoothly over time", () => {
    const telemetry = new DemoTelemetry(1_700_000_000_000);
    const first = telemetry.sensors(1_700_000_000_000);
    const second = telemetry.sensors(1_700_000_007_000);
    expect(first.metrics.map((metric) => metric.value)).not.toEqual(second.metrics.map((metric) => metric.value));
    expect(second.network!.rxBytesTotal).toBeGreaterThan(first.network!.rxBytesTotal);
    expect(second.uptime).toBeGreaterThan(first.uptime ?? 0);
  });

  test("applies process actions and blocks protected core processes", async () => {
    const backend = new DemoBackend();
    const before = await json(await backend.request("/api/v1/shell/processes"));
    const list = before.processes as { pid: number; protected: boolean; state: string }[];
    const userProcess = list.find((process) => !process.protected)!;
    const coreProcess = list.find((process) => process.protected)!;
    const suspended = await backend.request("/api/v1/shell/processes/action", {
      method: "POST",
      body: JSON.stringify({ action: "suspend", pids: [userProcess.pid, coreProcess.pid] })
    });
    expect(await json(suspended)).toEqual({ results: [
      { pid: userProcess.pid, ok: true },
      { pid: coreProcess.pid, ok: false, error: "protected" }
    ] });
    const after = await json(await backend.request("/api/v1/shell/processes"));
    expect((after.processes as { pid: number; state: string }[]).find((process) => process.pid === userProcess.pid)?.state).toBe("T");
    const terminated = await backend.request("/api/v1/shell/processes/action", {
      method: "POST",
      body: JSON.stringify({ action: "terminate", pids: [userProcess.pid] })
    });
    expect(await json(terminated)).toEqual({ results: [{ pid: userProcess.pid, ok: true }] });
    const final = await json(await backend.request("/api/v1/shell/processes"));
    expect((final.processes as { pid: number }[]).some((process) => process.pid === userProcess.pid)).toBe(false);
  });

  test("persists preferences and rejects stale revisions", async () => {
    const backend = new DemoBackend();
    const initial = await json(await backend.request("/api/v1/shell/preferences?device=test"));
    expect(initial.effective).toMatchObject({ shellMode: "desktop" });
    const updated = await json(await backend.request("/api/v1/shell/preferences?device=test", {
      method: "PUT",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ settingsVersion: 1, revision: initial.revision, scope: "device", key: "shell.mode", value: "launcher" })
    }));
    expect(updated.effective).toMatchObject({ shellMode: "launcher" });
    const stale = await backend.request("/api/v1/shell/preferences?device=test", {
      method: "PUT",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ settingsVersion: 1, revision: initial.revision, scope: "device", key: "shell.mode", value: "desktop" })
    });
    expect(stale.status).toBe(409);
  });

  test("resolves folder links into personal store IDs and reports missing paths", async () => {
    const backend = new DemoBackend();
    const folder = await json(await backend.request("/api/v1/files?parent=root&name=Projects&directory=true", { method: "POST" }));
    const path = "/api/v1/shell/fs/resolve?path=/user/demo/Projects";
    expect(await json(await backend.request(path))).toMatchObject({
      area: "home", directory: true, id: folder.id, trail: [{ name: "Projects", id: folder.id }],
      path: "/user/demo/Projects", uri: "/user/demo/Projects"
    });
    const desktop = await json(await backend.request("/api/v1/shell/fs/resolve?path=/user/demo/Desktop"));
    expect(desktop).toMatchObject({ area: "desktop", path: "/user/demo/Desktop", directory: true });
    expect((await backend.request("/api/v1/shell/fs/resolve?path=/user/bob/Projects")).status).toBe(403);
    expect((await backend.request("/api/v1/shell/fs/resolve?path=/user/demo/missing")).status).toBe(404);
  });

  test("empty documents can be found, reopened and cleared", async () => {
    const backend = new DemoBackend();
    const file = await json(await backend.request("/api/v1/files?parent=root&name=blank.txt&directory=false", { method: "POST", body: "" }));
    const result = await backend.request("/api/v1/files?parent=root&q=Blank&offset=0&limit=1");
    expect(result.headers.get("x-total-count")).toBe("1");
    expect(await result.json()).toMatchObject([{ id: file.id, name: "blank.txt", size: 0 }]);
    const url = `/api/v1/files/content?id=${file.id as string}`;
    const empty = await backend.request(url);
    expect(empty.ok).toBe(true);
    expect(await empty.text()).toBe("");
    expect((await backend.request(url, { method: "PUT", body: "" })).status).toBe(204);
  });

  test("lists, creates and downloads demo files", async () => {
    const backend = new DemoBackend();
    const root = await json(await backend.request("/api/v1/files?parent=root")) as unknown as { name: string; id: string }[];
    expect(root.map((entry) => entry.name)).toContain("Welcome.md");
    const created = await json(await backend.request("/api/v1/files?parent=root&name=notes.txt&directory=false", { method: "POST", body: "hello" }));
    expect(created).toMatchObject({ name: "notes.txt", size: 5 });
    const content = await backend.request(`/api/v1/files/content?id=${created.id as string}`);
    expect(await content.text()).toBe("hello");
    const renamed = await json(await backend.request(`/api/v1/files?id=${created.id as string}&name=renamed.txt`, { method: "PUT" }));
    expect(renamed).toMatchObject({ name: "renamed.txt" });
    const written = await backend.request(`/api/v1/files/content?id=${created.id as string}`, {
      method: "PUT",
      headers: { "Content-Type": "application/octet-stream" },
      body: "edited in the text editor"
    });
    expect(written.status).toBe(204);
    const edited = await backend.request(`/api/v1/files/content?id=${created.id as string}`);
    expect(await edited.text()).toBe("edited in the text editor");
    const listed = await json(await backend.request("/api/v1/files?parent=root")) as unknown as { name: string; size: number }[];
    expect(listed.find((entry) => entry.name === "renamed.txt")?.size).toBe(25);
    expect((await backend.request("/api/v1/files/content?id=missing", { method: "PUT", body: "x" })).status).toBe(404);
  });

  test("keeps created files and preferences in browser storage across reloads", async () => {
    const first = new DemoBackend();
    await first.request("/api/v1/files?parent=root&name=persisted.txt&directory=false", { method: "POST", body: "cached" });
    const preferences = await json(await first.request("/api/v1/shell/preferences?device=test"));
    await first.request("/api/v1/shell/preferences?device=test", {
      method: "PUT",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ settingsVersion: 1, revision: preferences.revision, scope: "device", key: "shell.mode", value: "launcher" })
    });

    const second = new DemoBackend();
    const root = await json(await second.request("/api/v1/files?parent=root")) as unknown as { name: string }[];
    expect(root.map((entry) => entry.name)).toContain("persisted.txt");
    const restored = await json(await second.request("/api/v1/shell/preferences?device=test"));
    expect(restored.effective).toMatchObject({ shellMode: "launcher" });
  });

  test("stores the workspace and no longer launches removed sample apps", async () => {
    const backend = new DemoBackend();
    const workspace = await json(await backend.request("/api/v1/shell/workspace?device=test"));
    expect(workspace.device).toMatchObject({ version: 1, folders: [] });
    expect((await backend.request("/api/v1/shell/apps/com.rumahl.demo.weather/launch", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ installationId: "01990000-0000-7000-8000-000000000102" })
    })).status).toBe(404);
    expect((await backend.request("/api/v1/shell/widgets/com.example.home.dashboard/frame")).status).toBe(404);
  });
});
