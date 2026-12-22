import { beforeEach, describe, expect, test } from "vitest";
import { parseLaunch } from "../apps/client";
import { DemoBackend } from "./backend";
import { demoApps } from "./state";

const widgetOrigin = "https://demo-widget.rumahl.com";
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

  test("serves a shell snapshot and the sample app catalog", async () => {
    const backend = new DemoBackend({ widgetOrigin });
    const snapshot = await json(await backend.request("/api/v1/shell/snapshot"));
    expect(snapshot.snapshotVersion).toBe(1);
    expect(snapshot.apps).toHaveLength(demoApps.length);
    const catalog = await json(await backend.request("/api/v1/shell/apps"));
    expect(catalog.catalogVersion).toBe(1);
    expect((catalog.apps as unknown[]).length).toBe(demoApps.length);
  });

  test("exposes widget sizes in the snapshot", async () => {
    const backend = new DemoBackend({ widgetOrigin });
    const snapshot = await json(await backend.request("/api/v1/shell/snapshot"));
    const widgets = snapshot.contributions as { id: string; size?: string }[];
    expect(widgets.find((widget) => widget.id === "com.example.home.dashboard")?.size).toBe("large");
    expect(widgets.find((widget) => widget.id === "com.example.weather.current")?.size).toBe("medium");
    expect(widgets.find((widget) => widget.id === "com.example.energy.today")?.size).toBe("small");
  });

  test("persists preferences and rejects stale revisions", async () => {
    const backend = new DemoBackend({ widgetOrigin });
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
    const backend = new DemoBackend({ widgetOrigin });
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
    const backend = new DemoBackend({ widgetOrigin });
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
    const backend = new DemoBackend({ widgetOrigin });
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
    const first = new DemoBackend({ widgetOrigin });
    await first.request("/api/v1/files?parent=root&name=persisted.txt&directory=false", { method: "POST", body: "cached" });
    const preferences = await json(await first.request("/api/v1/shell/preferences?device=test"));
    await first.request("/api/v1/shell/preferences?device=test", {
      method: "PUT",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ settingsVersion: 1, revision: preferences.revision, scope: "device", key: "shell.mode", value: "launcher" })
    });

    const second = new DemoBackend({ widgetOrigin });
    const root = await json(await second.request("/api/v1/files?parent=root")) as unknown as { name: string }[];
    expect(root.map((entry) => entry.name)).toContain("persisted.txt");
    const restored = await json(await second.request("/api/v1/shell/preferences?device=test"));
    expect(restored.effective).toMatchObject({ shellMode: "launcher" });
  });

  test("stores the workspace and accepts demo app launches on the widget origin", async () => {
    const backend = new DemoBackend({ widgetOrigin });
    const workspace = await json(await backend.request("/api/v1/shell/workspace?device=test"));
    expect(workspace.device).toMatchObject({ version: 1 });
    const launch = await json(await backend.request(`/api/v1/shell/apps/${encodeURIComponent(demoApps[0]!.id)}/launch`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ installationId: demoApps[0]!.installationId })
    }));
    const parsed = parseLaunch(launch, demoApps[0]!, "https://demo.rumahl.com", { frameOrigin: widgetOrigin });
    expect(parsed).toMatchObject({ kind: "web", frameUrl: `${widgetOrigin}/apps/${encodeURIComponent(demoApps[0]!.id)}/` });
    expect(() => parseLaunch(launch, demoApps[0]!, "https://demo.rumahl.com")).toThrow();
    const sameOrigin = "https://demo.rumahl.com";
    const sameOriginLaunch = { ...launch, frameUrl: `${sameOrigin}/apps/${encodeURIComponent(demoApps[0]!.id)}/` };
    expect(parseLaunch(sameOriginLaunch, demoApps[0]!, sameOrigin, { frameOrigin: sameOrigin }))
      .toMatchObject({ kind: "web", frameUrl: `${sameOrigin}/apps/${encodeURIComponent(demoApps[0]!.id)}/` });
    const widget = await json(await backend.request("/api/v1/shell/widgets/com.example.home.dashboard/frame"));
    expect(widget.frameUrl).toBe(`${widgetOrigin}/widgets/home/`);
  });
});
