import { act, renderHook, waitFor } from "@testing-library/react";
import { beforeEach, expect, test, vi } from "vitest";
import type * as desktopFiles from "../../shell/desktop-files";

const state = vi.hoisted(() => ({
  ensureDesktopFolder: vi.fn(async () => "desktop-folder"),
  fetchHostList: vi.fn(async (): Promise<{ name: string; directory: boolean; size: number; modified: number }[]> => []),
  request: vi.fn()
}));

vi.mock("../../shell/desktop-files", async importOriginal => ({
  ...await importOriginal<typeof desktopFiles>(),
  ensureDesktopFolder: state.ensureDesktopFolder
}));
const fs = vi.hoisted(() => ({
  createHostEntry: vi.fn(async () => {}),
  moveHostEntry: vi.fn(async () => {}),
  removeHostEntry: vi.fn(async () => {}),
  renameHostEntry: vi.fn(async () => {}),
  setHostPermissions: vi.fn(async () => {}),
  writeHostFile: vi.fn(async () => {})
}));
vi.mock("../fsClient", () => ({
  fetchHostList: state.fetchHostList,
  hostContentUrl: () => "/content",
  createHostEntry: fs.createHostEntry,
  moveHostEntry: fs.moveHostEntry,
  removeHostEntry: fs.removeHostEntry,
  renameHostEntry: fs.renameHostEntry,
  setHostPermissions: fs.setHostPermissions,
  writeHostFile: fs.writeHostFile
}));

import { useExplorer } from "./useExplorer";
import { freshDesktop, freshHost } from "./types";
import type { ShellRequest } from "../../snapshot-client";

const file = (id: string, name: string) => ({ id, name, directory: false, size: 1, modified: 0 });

beforeEach(() => {
  state.ensureDesktopFolder.mockClear();
  state.fetchHostList.mockReset();
  state.fetchHostList.mockResolvedValue([]);
  state.request.mockReset();
  fs.createHostEntry.mockClear();
  fs.moveHostEntry.mockClear();
  fs.removeHostEntry.mockClear();
  fs.renameHostEntry.mockClear();
  fs.writeHostFile.mockClear();
});

test("refreshes the desktop listing without clearing it or showing the loader", async () => {
  let resolveRefresh: (value: unknown) => void = () => {};
  const refreshResponse = new Promise((resolve) => { resolveRefresh = resolve; });
  let listing = 0;
  state.request.mockImplementation(async (url: string) => {
    if (url.startsWith("/api/v1/files?parent=desktop-folder")) {
      listing += 1;
      return {
        ok: true,
        json: async () => (listing === 1 ? [file("one", "one.txt")] : refreshResponse)
      };
    }
    return { ok: true, json: async () => [] };
  });

  const { result } = renderHook(() => useExplorer(state.request as unknown as ShellRequest, "device", false));
  act(() => result.current.navigate(freshDesktop()));
  await waitFor(() => expect(result.current.entries).toHaveLength(1));
  expect(result.current.loading).toBe(false);

  act(() => result.current.refresh());
  expect(result.current.loading).toBe(false);
  expect(result.current.entries.map((entry) => entry.name)).toEqual(["one.txt"]);

  await act(async () => { resolveRefresh([file("one", "one.txt"), file("two", "two.txt")]); });
  await waitFor(() => expect(result.current.entries).toHaveLength(2));
  expect(result.current.loading).toBe(false);
});


test("desktop shows app folders and writes real files into the desktop folder", async () => {
  state.request.mockImplementation(async (url: string, init?: { method?: string }) => {
    if (url.startsWith("/api/v1/files?parent=desktop-folder")) return { ok: true, json: async () => [] };
    if (init?.method === "POST") return { ok: true, json: async () => ({}) };
    return { ok: true, json: async () => [] };
  });
  const apps = [{
    id: "files", title: "Files", path: "/app/files", launchable: true, system: true, kind: "app" as const
  }];
  const folders = [{ id: "tools", name: "Tools", apps: ["files"] }];
  const desktopSources = { apps, folders };
  const { result } = renderHook(() => useExplorer(
    state.request as unknown as ShellRequest,
    "device",
    false,
    { desktop: desktopSources }
  ));
  act(() => result.current.navigate(freshDesktop()));
  await waitFor(() => expect(result.current.isWritable).toBe(true));
  await waitFor(() => expect(result.current.entries.some((entry) => entry.appFolder && entry.name === "Tools")).toBe(true));

  await act(async () => { await result.current.createFolder("New Folder"); });
  expect(state.request).toHaveBeenCalledWith(
    expect.stringContaining("parent=desktop-folder"),
    expect.objectContaining({ method: "POST" })
  );
});

test("opens personal and host text files in the editor route", async () => {
  state.request.mockImplementation(async (url: string) => {
    if (url.startsWith("/api/v1/files?parent=root")) return { ok: true, json: async () => [file("abc", "notes.txt")] };
    return { ok: true, json: async () => [] };
  });
  const openApp = vi.fn();
  const { result } = renderHook(() => useExplorer(
    state.request as unknown as ShellRequest,
    "device",
    true,
    { openApp }
  ));
  await waitFor(() => expect(result.current.entries).toHaveLength(1));
  act(() => result.current.open(result.current.entries[0]!));
  expect(openApp).toHaveBeenCalledWith("/app/editor?name=notes.txt&id=abc");

  act(() => result.current.navigate(freshHost("system")));
  await waitFor(() => expect(result.current.nav.place.kind).toBe("host"));
  act(() => result.current.open({ key: "etc/rumahl.conf", name: "rumahl.conf", directory: false, size: 1, modified: 0, host: true }));
  expect(openApp).toHaveBeenLastCalledWith("/app/editor?name=rumahl.conf&source=host&area=system&path=etc%2Frumahl.conf");
});

test("returns a very large listing for client-side pagination", async () => {
  const files = Array.from({ length: 1005 }, (_, index) => file(`id-${index}`, `file-${index}.txt`));
  state.request.mockImplementation(async (url: string) => {
    if (url.startsWith("/api/v1/files?parent=root")) return { ok: true, json: async () => files };
    return { ok: true, json: async () => [] };
  });
  const { result } = renderHook(() => useExplorer(state.request as unknown as ShellRequest, "device", false));
  await waitFor(() => expect(result.current.entries).toHaveLength(1005));
});

test("leaves a host location when advanced mode is demoted", async () => {
  state.request.mockImplementation(async () => ({ ok: true, json: async () => [] }));
  const { result, rerender } = renderHook(
    ({ advanced }: { advanced: boolean }) => useExplorer(state.request as unknown as ShellRequest, "device", advanced),
    { initialProps: { advanced: true } }
  );
  act(() => result.current.navigate(freshHost("apps")));
  await waitFor(() => expect(result.current.nav.place.kind).toBe("host"));
  await waitFor(() => expect(result.current.loading).toBe(false));

  rerender({ advanced: false });
  await waitFor(() => expect(result.current.nav.place.kind).toBe("store"));
  expect(result.current.entries).toEqual([]);
});

test("exposes real pending/completed feedback and rejects same-tick duplicate writes", async () => {
  let finish: (value: unknown) => void = () => {};
  const pending = new Promise(resolve => { finish = resolve; });
  state.request.mockImplementation(async (_url: string, init?: RequestInit) => init?.method === "POST"
    ? pending : { ok: true, json: async () => [] });
  const { result } = renderHook(() => useExplorer(state.request as unknown as ShellRequest, "device", false));
  await waitFor(() => expect(result.current.loading).toBe(false));
  let first: Promise<boolean>;
  let duplicate: Promise<boolean>;
  await act(async () => {
    first = result.current.createFolder("Documents");
    duplicate = result.current.createFolder("Documents");
    await duplicate;
  });
  expect(result.current.busy).toBe(true);
  expect(result.current.operation).toMatchObject({ kind: "createFolder", name: "Documents", phase: "pending" });
  act(() => result.current.refresh());
  expect(result.current.operation?.phase).toBe("pending");
  expect(state.request.mock.calls.filter(([, init]) => init?.method === "POST")).toHaveLength(1);
  await act(async () => { finish({ ok: true }); await first!; });
  expect(result.current.operation).toMatchObject({ kind: "createFolder", name: "Documents", phase: "complete" });
  expect(result.current.busy).toBe(false);
});

test("a failed mutation never reports success and can be retried", async () => {
  state.request.mockImplementation(async (_url: string, init?: RequestInit) => init?.method === "PUT"
    ? { ok: false, status: 409 } : { ok: true, json: async () => [] });
  const { result } = renderHook(() => useExplorer(state.request as unknown as ShellRequest, "device", false));
  await waitFor(() => expect(result.current.loading).toBe(false));
  await act(async () => { await result.current.move("one", "notes.txt"); });
  expect(result.current.operation).toBeNull();
  expect(result.current.error).toBe("conflict");
  expect(result.current.busy).toBe(false);
  state.request.mockImplementation(async () => ({ ok: true, json: async () => [] }));
  await act(async () => { await result.current.move("one", "notes.txt"); });
  expect(result.current.operation).toMatchObject({ kind: "move", phase: "complete" });
});

test("refresh failure retains files and reports an error instead of silently failing", async () => {
  state.request.mockResolvedValue({ ok: true, json: async () => [file("one", "notes.txt")] });
  const { result } = renderHook(() => useExplorer(state.request as unknown as ShellRequest, "device", false));
  await waitFor(() => expect(result.current.entries).toHaveLength(1));
  state.request.mockRejectedValue(new Error("network"));
  act(() => result.current.refresh());
  await waitFor(() => expect(result.current.error).toBe("unavailable"));
  expect(result.current.entries[0]?.name).toBe("notes.txt");
  expect(result.current.refreshing).toBe(false);
});

test("read-only host views cannot mutate even through direct hook calls", async () => {
  state.request.mockResolvedValue({ ok: true, json: async () => [] });
  const { result } = renderHook(() => useExplorer(state.request as unknown as ShellRequest, "device", true));
  act(() => result.current.navigate(freshHost("system")));
  await waitFor(() => expect(result.current.loading).toBe(false));
  state.request.mockClear();
  await act(async () => { await result.current.removeMany(["one"]); await result.current.relocate("one", "notes.txt", "target"); });
  expect(state.request).not.toHaveBeenCalled();
  expect(result.current.operation).toBeNull();
});

test("the home area is writable while apps and system stay read-only", async () => {
  state.request.mockImplementation(async () => ({ ok: true, json: async () => [] }));
  // Host areas only exist from advanced mode upwards; the hook enforces it.
  const { result } = renderHook(() => useExplorer(state.request as unknown as ShellRequest, "device", true));

  act(() => result.current.navigate(freshHost("home")));
  await waitFor(() => expect(result.current.isWritable).toBe(true));
  expect(result.current.canMove).toBe(true);
  await act(async () => { await result.current.createFolder("Projects"); });
  expect(fs.createHostEntry).toHaveBeenCalledWith(
    expect.anything(), "", "Projects", true, "device", expect.anything(), "home"
  );

  act(() => result.current.navigate(freshHost("apps")));
  await waitFor(() => expect(result.current.isWritable).toBe(false));
  act(() => result.current.navigate(freshHost("system")));
  await waitFor(() => expect(result.current.isWritable).toBe(false));
});

test("home uploads create the file before writing its content", async () => {
  state.request.mockImplementation(async () => ({ ok: true, json: async () => [] }));
  const { result } = renderHook(() => useExplorer(state.request as unknown as ShellRequest, "device", true));
  act(() => result.current.navigate(freshHost("home")));
  await waitFor(() => expect(result.current.isWritable).toBe(true));
  const file = new File([new Uint8Array([1, 2, 3])], "note.txt", { type: "text/plain" });

  await act(async () => { await result.current.upload(file); });

  expect(fs.createHostEntry).toHaveBeenCalledWith(
    expect.anything(), "", "note.txt", false, "device", expect.anything(), "home"
  );
  expect(fs.writeHostFile).toHaveBeenCalledWith(
    expect.anything(), "note.txt", file, "device", expect.anything(), "home"
  );
});


test("host home folders move entries through the host move API", async () => {
  state.request.mockImplementation(async () => ({ ok: true, json: async () => [] }));
  const { result } = renderHook(() => useExplorer(state.request as unknown as ShellRequest, "device", true));
  act(() => result.current.navigate({ ...freshHost("home"), segments: ["Documents"] }));
  await waitFor(() => expect(result.current.isWritable).toBe(true));
  await act(async () => {
    await result.current.relocate("Documents/notes.txt", "notes.txt", "Documents/Archive");
  });
  expect(fs.moveHostEntry).toHaveBeenCalledWith(
    expect.anything(), "home", "Documents/notes.txt", "Documents/Archive", "notes.txt", "device", expect.anything()
  );
});

test("keeps existing entry positions across background collection changes and host rename", async () => {
  let renamed = false;
  const hostEntries = () => renamed
    ? [
        { name: "a.txt", directory: false, size: 1, modified: 0 },
        { name: "c.txt", directory: false, size: 1, modified: 0 },
        { name: "z.txt", directory: false, size: 1, modified: 0 },
      ]
    : [
        { name: "a.txt", directory: false, size: 1, modified: 0 },
        { name: "b.txt", directory: false, size: 1, modified: 0 },
        { name: "c.txt", directory: false, size: 1, modified: 0 },
      ];
  state.fetchHostList.mockImplementation(async () => hostEntries());
  fs.renameHostEntry.mockImplementation(async () => { renamed = true; });
  state.request.mockImplementation(async () => ({ ok: true, json: async () => [] }));
  const { result } = renderHook(() => useExplorer(state.request as unknown as ShellRequest, "device", true));
  act(() => result.current.navigate({ ...freshHost("home"), segments: ["Documents"] }));
  await waitFor(() => expect(result.current.entries.map((entry) => entry.name)).toEqual(["a.txt", "b.txt", "c.txt"]));

  await act(async () => { await result.current.rename("Documents/b.txt", "z.txt"); });
  await waitFor(() => expect(result.current.entries.map((entry) => entry.name)).toEqual(["a.txt", "z.txt", "c.txt"]));

});


test("launches runtime sub-app shortcuts from the host apps view", async () => {
  state.request.mockImplementation(async () => ({ ok: true, json: async () => [] }));
  const openApp = vi.fn();
  const subappId = "c3c0d812442e40dc9a6fd6b0928b51f4";
  const apps = [
    {
      id: "com.google.chrome", title: "Google Chrome", path: "/app/com.google.chrome",
      launchable: true, system: false, kind: "app" as const
    },
    {
      id: `com.google.chrome.subapp.${subappId}`, title: "VS Code PWA",
      path: `/app/com.google.chrome?subapp=${subappId}`,
      launchable: true, system: false, kind: "app" as const,
      subapp: { parent: "com.google.chrome", id: subappId }
    }
  ];
  const desktop = { apps, folders: [] };
  const { result } = renderHook(() => useExplorer(
    state.request as unknown as ShellRequest, "device", true,
    { desktop, openApp }
  ));
  act(() => result.current.navigate(freshHost("apps")));
  await waitFor(() => expect(result.current.entries.some((entry) => entry.name === "VS Code PWA")).toBe(true));
  const shortcut = result.current.entries.find((entry) => entry.name === "VS Code PWA")!;
  expect(shortcut.appPath).toBe(`/app/com.google.chrome?subapp=${subappId}`);
  act(() => result.current.open(shortcut));
  expect(openApp).toHaveBeenCalledWith(`/app/com.google.chrome?subapp=${subappId}`);
});

test("shows installed app icons for folders under /apps", async () => {
  state.request.mockResolvedValue({ ok: true, json: async () => [] });
  state.fetchHostList.mockResolvedValue([
    { name: "io.home-assistant.app", directory: true, size: 0, modified: 1 },
    { name: "unknown.app", directory: true, size: 0, modified: 1 }
  ]);
  const apps = [{
    id: "io.home-assistant.app", title: "Home Assistant", path: "/app/io.home-assistant.app",
    launchable: true, system: false, kind: "app" as const
  }];
  const { result } = renderHook(() => useExplorer(
    state.request as unknown as ShellRequest,
    "device",
    true,
    { desktop: { apps, folders: [] } }
  ));
  act(() => result.current.navigate(freshHost("apps")));
  await waitFor(() => expect(result.current.entries).toHaveLength(2));
  const appFolder = result.current.entries.find((entry) => entry.name === "io.home-assistant.app")!;
  expect(appFolder.app).toBe(true);
  expect(appFolder.label).toBe("Home Assistant");
  expect(appFolder.icon).toBeTruthy();
  const plain = result.current.entries.find((entry) => entry.name === "unknown.app")!;
  expect(plain.icon).toBeUndefined();
});
