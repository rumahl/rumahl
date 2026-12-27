import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterAll, beforeAll, beforeEach, expect, test, vi } from "vitest";
import type * as FsClient from "../fsClient";

const state = vi.hoisted(() => ({
  advanced: false,
  apps: [] as { id: string; title: string; path: string; launchable: boolean; system: boolean; kind: "app" }[],
  services: [] as { id: string; title: string; path: string; launchable: boolean; system: boolean; kind: "app" }[],
  topbarHost: null as HTMLElement | null,
  live: { request: vi.fn(async (url: string, init?: RequestInit): Promise<{ ok: boolean; status?: number; headers?: Headers; json: () => Promise<unknown> }> => { void url; void init; return { ok: true, headers: new Headers(), json: async () => [] }; }) },
  open: vi.fn(),
  fetchHostList: vi.fn(async (_request: unknown, _area: string) => { void _request; void _area; return [] as { name: string; directory: boolean; size: number; modified: number }[]; }),
}));

vi.mock("../../i18n", () => ({ useI18n: () => ({ t: (key: string) => key }) }));
vi.mock("../../shell/ShellContext", () => ({
  useShell: () => ({
    live: state.live, open: state.open, mode: "desktop",
    snapshot: { user: { displayName: "Alice", username: "alice", locale: "en-US" } }
  })
}));
vi.mock("../../preferences/OsMode", () => ({ useOsModePolicy: () => ({ advancedSettings: state.advanced, browseSystemFiles: state.advanced, terminal: false, ssh: false, webConsole: false }) }));
vi.mock("../../preferences/storage", () => ({ browserProfile: () => ({ id: "01990000-0000-7000-8000-000000000001", persistence: "memory" }) }));
vi.mock("../../preferences/Workspace", () => {
  const effective = { folders: [], desktop: { hidden: [] } };
  return { useWorkspace: () => ({ effective }) };
});
vi.mock("../useShellApps", () => ({ useShellApps: () => state.apps, useShellServices: () => state.services }));
vi.mock("../fsClient", async (importOriginal) => {
  const actual = await importOriginal<typeof FsClient>();
  return { ...actual, fetchHostList: state.fetchHostList, hostContentUrl: () => "/content" };
});
vi.mock("../../components/ProtectedWindow", () => ({ useAppTopbarHost: () => state.topbarHost }));

import { FilesApp } from "./FilesApp";
import { resetFileAssociations } from "./fileTypes";

beforeAll(() => {
  if (typeof HTMLDialogElement.prototype.showModal !== "function") {
    Object.defineProperty(HTMLDialogElement.prototype, "showModal", {
      configurable: true,
      value(this: HTMLDialogElement) { this.open = true; }
    });
  }
  if (typeof HTMLDialogElement.prototype.close !== "function") {
    Object.defineProperty(HTMLDialogElement.prototype, "close", {
      configurable: true,
      value(this: HTMLDialogElement) { this.open = false; }
    });
  }
});
afterAll(() => {
  Reflect.deleteProperty(HTMLDialogElement.prototype, "showModal");
  Reflect.deleteProperty(HTMLDialogElement.prototype, "close");
});

beforeEach(() => {
  resetFileAssociations();
  state.advanced = false;
  state.apps = [];
  state.services = [];
  state.topbarHost = null;
  state.fetchHostList.mockReset();
  state.fetchHostList.mockResolvedValue([]);
  state.live.request.mockReset();
  state.open.mockReset();
  state.live.request.mockImplementation(async () => ({ ok: true, json: async () => [] }));
  document.body.querySelectorAll("[data-test-titlebar]").forEach((element) => element.remove());
});

function titlebarAt(width: number): HTMLElement {
  const titlebar = document.createElement("div");
  titlebar.dataset.testTitlebar = "";
  const host = document.createElement("div");
  titlebar.append(host);
  document.body.append(titlebar);
  titlebar.getBoundingClientRect = () => ({
    width, height: 46, top: 0, left: 0, right: width, bottom: 46, x: 0, y: 0, toJSON: () => ({})
  }) as DOMRect;
  state.topbarHost = host;
  return titlebar;
}

const listing = (files: { id: string; name: string; directory: boolean; size: number }[]) =>
  state.live.request.mockImplementation(async (url: string, init?: RequestInit) => {
    if (init?.method === "DELETE") {
      const id = new URL(String(url), "https://localhost").searchParams.get("id");
      const index = files.findIndex((file) => file.id === id);
      if (index >= 0) files.splice(index, 1);
      return { ok: true, json: async () => ({}) };
    }
    if (String(url).startsWith("/api/v1/files?")) {
      const params = new URL(String(url), "https://localhost").searchParams;
      const query = (params.get("q") ?? "").toLocaleLowerCase();
      const filtered = query ? files.filter((file) => file.name.toLocaleLowerCase().includes(query)) : files;
      const limit = Number(params.get("limit") ?? filtered.length);
      const offset = Number(params.get("offset") ?? 0);
      return {
        ok: true,
        headers: new Headers({ "x-total-count": String(filtered.length) }),
        json: async () => filtered.slice(offset, offset + limit)
      };
    }
    return { ok: true, headers: new Headers(), json: async () => [] };
  });

test("browses personal files and hides host roots below advanced mode", async () => {
  render(<FilesApp />);
  const sidebar = screen.getByRole("complementary");
  expect(within(sidebar).getByRole("button", { name: "files.folder.documents" })).toBeInTheDocument();
  expect(within(sidebar).queryByRole("button", { name: "files.root" })).toBeNull();
  expect(within(sidebar).queryByRole("button", { name: "files.applications" })).toBeNull();
  expect(screen.getByRole("heading", { level: 1, name: "files.root" })).toBeInTheDocument();
  expect(await screen.findByText("files.empty")).toBeInTheDocument();
});

test("shows the drop target for external files and uploads them in order", async () => {
  render(<FilesApp />);
  const surface = await screen.findByText("files.empty");
  const files = [new File(["one"], "one.txt"), new File(["two"], "two.txt")];
  const dataTransfer = { types: ["Files"], files, dropEffect: "none" };
  fireEvent.dragEnter(surface, { dataTransfer: { types: ["text/plain"] } });
  expect(screen.queryByText("files.dropHere")).toBeNull();
  fireEvent.dragEnter(surface, { dataTransfer });
  expect(screen.getByText("files.dropHere")).toBeInTheDocument();
  fireEvent.dragLeave(surface, { dataTransfer });
  expect(screen.queryByText("files.dropHere")).toBeNull();
  fireEvent.dragEnter(surface, { dataTransfer });
  fireEvent.dragOver(surface, { dataTransfer });
  expect(dataTransfer.dropEffect).toBe("copy");
  fireEvent.drop(surface, { dataTransfer });
  expect(screen.queryByText("files.dropHere")).toBeNull();
  await waitFor(() => {
    const uploads = state.live.request.mock.calls.filter(([, init]) => init?.method === "POST");
    expect(uploads.map(([, init]) => init?.body)).toEqual(files);
    expect(uploads[0]?.[0]).toContain("parent=root&name=one.txt");
  });
});

test("does not accept files in a read-only host directory", async () => {
  state.advanced = true;
  render(<FilesApp />);
  fireEvent.click(screen.getByRole("button", { name: "files.applications" }));
  const surface = await screen.findByText("files.empty");
  const dataTransfer = { types: ["Files"], files: [new File(["hello"], "note.txt")] };
  fireEvent.dragEnter(surface, { dataTransfer });
  expect(screen.queryByText("files.dropHere")).toBeNull();
  fireEvent.drop(surface, { dataTransfer });
  expect(state.live.request.mock.calls.some(([, init]) => init?.method === "POST")).toBe(false);
});

test("browses host roots in advanced mode", async () => {
  state.advanced = true;
  render(<FilesApp />);
  const sidebar = screen.getByRole("complementary");
  fireEvent.click(within(sidebar).getByRole("button", { name: "files.applications" }));
  await waitFor(() => expect(state.fetchHostList).toHaveBeenCalled());
  expect(await screen.findByText("files.empty")).toBeInTheDocument();
});

test.each([861, 1006, 1050, 1060])("keeps the titlebar command visible at %ipx", async (width) => {
  titlebarAt(width);
  render(<FilesApp />);
  await waitFor(() => expect(document.querySelector(".files-topbar__command")).toBeInTheDocument());
  expect(document.querySelector(".files-topbar--compact")).toBeNull();
  expect(document.querySelector(".files-toolbar")).toBeNull();
});

test("falls back to the toolbar exactly when the titlebar command is compact", async () => {
  titlebarAt(860);
  render(<FilesApp />);
  await waitFor(() => expect(document.querySelector(".files-toolbar")).toBeInTheDocument());
  expect(document.querySelector(".files-topbar--compact")).toBeInTheDocument();
});

test("creates a new file and immediately renames it inline", async () => {
  let created = false;
  state.live.request.mockImplementation(async (url: string, init?: RequestInit) => {
    if (String(url).startsWith("/api/v1/files?")) {
      if (init?.method === "POST") { created = true; return { ok: true, json: async () => ({}) }; }
      return { ok: true, json: async () => created ? [{ id: "new-file", name: "files.newFile.txt", directory: false, size: 0 }] : [] };
    }
    return { ok: true, json: async () => [] };
  });
  render(<FilesApp />);
  await screen.findByText("files.empty");
  const surface = document.querySelector(".files-surface") as HTMLElement;
  fireEvent.contextMenu(surface, { clientX: 12, clientY: 12 });
  const menu = await screen.findByRole("menu");
  expect(menu).toHaveStyle({ left: "12px", top: "12px" });
  expect(within(menu).getByRole("menuitem", { name: "files.newFolder" })).toHaveFocus();
  fireEvent.click(within(menu).getByRole("menuitem", { name: "files.newFile" }));
  await waitFor(() => expect(state.live.request.mock.calls.some(([url, init]) => String(url).includes("directory=false") && (init as RequestInit | undefined)?.method === "POST")).toBe(true));
  const input = (await screen.findByRole("textbox", { name: "files.rename" })) as HTMLInputElement;
  expect(input).toHaveValue("files.newFile.txt");
  fireEvent.change(input, { target: { value: "notes.txt" } });
  fireEvent.blur(input);
  await waitFor(() => expect(state.live.request.mock.calls.some(([url, init]) => String(url).includes("name=notes.txt") && (init as RequestInit | undefined)?.method === "PUT")).toBe(true));
});

test("does not download a file without a registered program", async () => {
  state.live.request.mockImplementation(async (url: string) => {
    if (String(url).startsWith("/api/v1/files?")) {
      return { ok: true, json: async () => [{ id: "file-1", name: "mystery.xyz", directory: false, size: 12 }] };
    }
    return { ok: true, json: async () => [] };
  });
  render(<FilesApp />);
  const file = await screen.findByText("mystery.xyz");
  fireEvent.doubleClick(file);
  expect(await screen.findByText("files.noAssociation")).toBeInTheDocument();
});

test("does not download a file whose program is not installed", async () => {
  state.live.request.mockImplementation(async (url: string) => {
    if (String(url).startsWith("/api/v1/files?")) {
      return { ok: true, json: async () => [{ id: "file-2", name: "manual.pdf", directory: false, size: 12 }] };
    }
    return { ok: true, json: async () => [] };
  });
  render(<FilesApp />);
  const file = await screen.findByText("manual.pdf");
  fireEvent.doubleClick(file);
  expect(await screen.findByText("files.programMissing")).toBeInTheDocument();
});

test("opens a text file in the native text editor", async () => {
  state.live.request.mockImplementation(async (url: string) => {
    if (String(url).startsWith("/api/v1/files?")) {
      return { ok: true, json: async () => [{ id: "file-3", name: "notes.txt", directory: false, size: 12 }] };
    }
    return { ok: true, json: async () => [] };
  });
  render(<FilesApp />);
  const file = await screen.findByText("notes.txt");
  fireEvent.doubleClick(file);
  await waitFor(() => expect(state.open).toHaveBeenCalledWith("/app/editor?name=notes.txt&id=file-3"));
});

test("groups personal and device locations and marks device roots read-only", async () => {
  state.advanced = true;
  state.fetchHostList.mockResolvedValue([]);
  render(<FilesApp />);
  const sidebar = screen.getByRole("complementary");
  expect(within(sidebar).getByRole("heading", { name: "files.personalGroup" })).toBeInTheDocument();
  expect(within(sidebar).getByText("files.deviceGroup")).toBeInTheDocument();
  expect(within(sidebar).queryByText("files.readOnly")).toBeNull();
});

test("shows application packages with their app identity", async () => {
  state.advanced = true;
  state.apps = [{ id: "com.example.notes", title: "Notes", path: "/apps/com.example.notes", launchable: true, system: false, kind: "app" }];
  state.services = [{ id: "service.postgresql", title: "PostgreSQL", path: "/apps/service.postgresql", launchable: false, system: true, kind: "app" }];
  state.fetchHostList.mockResolvedValue([
    { name: "com.example.notes", directory: true, size: 0, modified: 0 },
    { name: "service.postgresql", directory: true, size: 0, modified: 0 },
    { name: "com.tailscale.server", directory: true, size: 0, modified: 0 }
  ]);
  render(<FilesApp />);
  const sidebar = screen.getByRole("complementary");
  fireEvent.click(within(sidebar).getByRole("button", { name: "files.applications" }));
  expect(await screen.findByText("Notes")).toBeInTheDocument();
  expect(screen.getByText("PostgreSQL")).toBeInTheDocument();
  expect(document.querySelectorAll('.files-tile[data-kind="app"]')).toHaveLength(2);
});

test("uses cached Store artwork for an /apps folder left by a failed install", async () => {
  state.advanced = true;
  localStorage.setItem("rumahl.app-icons.v1", JSON.stringify({
    "com.adguard.home.server": "https://store.example/adguard.png"
  }));
  state.fetchHostList.mockResolvedValue([
    { name: "com.adguard.home.server", directory: true, size: 0, modified: 0 }
  ]);
  render(<FilesApp />);
  const sidebar = screen.getByRole("complementary");
  fireEvent.click(within(sidebar).getByRole("button", { name: "files.applications" }));
  await waitFor(() => {
    const tile = document.querySelector('.files-tile[data-kind="app"]');
    expect(tile).toBeInTheDocument();
    expect(tile?.querySelector("img")?.getAttribute("src")).toContain("/api/v1/shell/store/image?url=");
  });
});

test("paginates a large folder and keeps the rendered page bounded", async () => {
  const files = Array.from({ length: 205 }, (_, index) => ({ id: `file-${index}`, name: `file-${index}.txt`, directory: false, size: 1 }));
  listing(files);
  render(<FilesApp />);
  await waitFor(() => expect(document.querySelectorAll(".files-grid .files-tile")).toHaveLength(200));
  expect(screen.getByRole("button", { name: "files.nextPage" })).toBeEnabled();
  fireEvent.click(screen.getByRole("button", { name: "files.nextPage" }));
  await waitFor(() => expect(document.querySelectorAll(".files-grid .files-tile")).toHaveLength(5));
  expect(screen.getByRole("button", { name: "files.nextPage" })).toBeDisabled();
  fireEvent.click(screen.getByRole("button", { name: "files.previousPage" }));
  await waitFor(() => expect(document.querySelectorAll(".files-grid .files-tile")).toHaveLength(200));
});

test("exposes the grid as a labeled list of selectable tiles", async () => {
  listing([{ id: "one", name: "mystery.xyz", directory: false, size: 12 }]);
  render(<FilesApp />);
  const grid = await screen.findByRole("list", { name: "files.title, files.grid" });
  const tile = within(grid).getByRole("button", { name: "mystery.xyz, XYZ" });
  expect(tile).toHaveAttribute("tabindex", "0");
  expect(tile).toHaveAttribute("aria-pressed", "false");
  fireEvent.keyDown(tile, { key: "Enter" });
  expect(await screen.findByText("files.noAssociation")).toBeInTheDocument();
});

test("moves focus with arrows and deletes the whole multi-selection after confirmation", async () => {
  const files = [
    { id: "one", name: "one.xyz", directory: false, size: 1 },
    { id: "two", name: "two.xyz", directory: false, size: 1 }
  ];
  listing(files);
  render(<FilesApp />);
  const options = await waitFor(() => {
    const tiles = [...document.querySelectorAll<HTMLElement>(".files-grid .files-tile")];
    expect(tiles).toHaveLength(2);
    return tiles;
  });
  expect(options[0]).toHaveAttribute("tabindex", "0");
  expect(options[1]).toHaveAttribute("tabindex", "-1");

  fireEvent.keyDown(options[0]!, { key: "ArrowDown" });
  await waitFor(() => expect(options[1]).toHaveAttribute("aria-pressed", "true"));
  expect(options[1]).toHaveFocus();

  fireEvent.keyDown(options[1]!, { key: "Backspace" });
  expect(screen.queryByRole("alertdialog")).toBeNull();

  fireEvent.click(options[0]!, { ctrlKey: true });
  await waitFor(() => expect(options[0]).toHaveAttribute("aria-pressed", "true"));
  expect(await screen.findByText("files.selectedCount")).toBeInTheDocument();
  expect(screen.getByRole("status")).toHaveTextContent(/files\.items\s*·\s*files\.selectedCount/);

  fireEvent.keyDown(options[1]!, { key: "Delete" });
  const dialog = await screen.findByRole("alertdialog");
  expect(dialog).toHaveAccessibleName("files.delete");
  fireEvent.click(within(dialog).getByRole("button", { name: "files.delete" }));

  await waitFor(() => {
    const deletes = state.live.request.mock.calls.filter(([url, init]) => String(url).includes("id=") && (init as RequestInit | undefined)?.method === "DELETE");
    expect(deletes).toHaveLength(2);
  });
  await waitFor(() => expect(screen.queryByText("files.selectedCount")).toBeNull());
});

test("does not open the selected file when Enter is pressed on a toolbar button", async () => {
  listing([{ id: "one", name: "mystery.xyz", directory: false, size: 12 }]);
  render(<FilesApp />);
  const tile = await screen.findByRole("button", { name: "mystery.xyz, XYZ" });
  fireEvent.click(tile);
  const newFolder = screen.getByRole("button", { name: "files.newFolder" });
  newFolder.focus();
  fireEvent.keyDown(newFolder, { key: "Enter" });
  expect(screen.queryByText("files.noAssociation")).toBeNull();
  expect(tile).toHaveAttribute("aria-pressed", "true");
});

test("opens the per-item overflow menu and restores focus on Escape", async () => {
  listing([{ id: "one", name: "mystery.xyz", directory: false, size: 12 }]);
  render(<FilesApp />);
  const more = await screen.findByRole("button", { name: "files.actions: mystery.xyz" });
  more.focus();
  fireEvent.click(more);
  const menu = await screen.findByRole("menu");
  expect(within(menu).getByRole("menuitem", { name: "files.open" })).toHaveFocus();
  fireEvent.keyDown(menu, { key: "Escape" });
  await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
  expect(more).toHaveFocus();
});

test("traps drawer focus and restores it to the locations toggle", async () => {
  render(<FilesApp />);
  const toggle = screen.getByRole("button", { name: "files.locations" });
  toggle.focus();
  fireEvent.click(toggle);
  const drawer = await screen.findByRole("dialog", { name: "files.locations" });
  expect(toggle).toHaveAttribute("aria-expanded", "true");
  expect(toggle).toHaveAttribute("aria-controls", "files-locations-drawer");
  expect(document.querySelector(".files-app__main")).toHaveAttribute("inert");
  await waitFor(() => expect(within(drawer).getByRole("button", { name: "files.dismiss" })).toHaveFocus());
  fireEvent.keyDown(drawer, { key: "Escape" });
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(toggle).toHaveFocus();
});

test("announces loading instead of zero items and marks the surface busy", async () => {
  let release: (value: unknown) => void = () => {};
  const pending = new Promise<unknown>((resolve) => { release = resolve; });
  state.live.request.mockImplementation(async (url: string) => {
    if (String(url).startsWith("/api/v1/files?")) return { ok: true, json: () => pending };
    return { ok: true, json: async () => [] };
  });
  render(<FilesApp />);
  const status = screen.getByRole("status");
  expect(status).toHaveTextContent("files.loading");
  expect(status).not.toHaveTextContent("files.items");
  const surface = document.querySelector(".files-surface");
  expect(surface).toHaveAttribute("aria-busy", "true");
  expect(document.querySelectorAll(".files-skeleton--grid .files-skeleton__tile")).toHaveLength(12);
  fireEvent.click(screen.getByRole("radio", { name: "files.listView" }));
  expect(document.querySelectorAll(".files-skeleton--list .files-skeleton__row")).toHaveLength(8);

  await act(async () => { release([{ id: "one", name: "one.txt", directory: false, size: 1 }]); });
  await waitFor(() => expect(status).toHaveTextContent("files.oneItem"));
  expect(surface).toHaveAttribute("aria-busy", "false");
});

test("exposes explicit grid and list view radios", async () => {
  listing([{ id: "one", name: "mystery.xyz", directory: false, size: 12 }]);
  render(<FilesApp />);
  const grid = screen.getByRole("radio", { name: "files.gridView" });
  const list = screen.getByRole("radio", { name: "files.listView" });
  expect(grid).toBeChecked();

  fireEvent.click(list);
  expect(list).toBeChecked();
  expect(await screen.findByRole("table", { name: "files.title, files.list" })).toBeInTheDocument();

  fireEvent.click(grid);
  expect(grid).toBeChecked();
  expect(await screen.findByRole("list", { name: "files.title, files.grid" })).toBeInTheDocument();
});

test("shows the modified column only for host listings", async () => {
  state.advanced = true;
  state.fetchHostList.mockResolvedValue([{ name: "demo.bin", directory: false, size: 4, modified: 1_700_000_000 }]);
  render(<FilesApp />);
  await screen.findByText("files.empty");
  fireEvent.click(screen.getByRole("radio", { name: "files.listView" }));
  expect(screen.queryByRole("columnheader", { name: "files.modified" })).toBeNull();

  const sidebar = screen.getByRole("complementary");
  fireEvent.click(within(sidebar).getByRole("button", { name: "files.applications" }));
  expect(await screen.findByText("demo.bin")).toBeInTheDocument();
  expect(screen.getByRole("columnheader", { name: "files.modified" })).toBeInTheDocument();
});

test("native detail rows retain modifier selection without adding admin controls", async () => {
  listing([{ id: "one", name: "notes.txt", directory: false, size: 12 }, { id: "two", name: "photo.png", directory: false, size: 24 }]);
  render(<FilesApp />);
  await screen.findByText("notes.txt");
  fireEvent.click(screen.getByRole("radio", { name: "files.listView" }));
  const table = screen.getByRole("table");
  const rows = within(table).getAllByRole("row").slice(1);
  fireEvent.click(within(rows[0]!).getByText("notes.txt"));
  expect(rows[0]).toHaveAttribute("aria-selected", "true");
  expect(rows[1]).toHaveAttribute("aria-selected", "false");
  expect(state.open).not.toHaveBeenCalled();
  fireEvent.click(within(rows[1]!).getByText("photo.png"), { ctrlKey: true });
  expect(rows.every(row => row.getAttribute("aria-selected") === "true")).toBe(true);
  expect(within(table).queryByRole("checkbox")).toBeNull();
  expect(table.querySelector(".files-row__quick-action")).toBeNull();
});

test("detail rows open on double click and retain inline keyboard rename", async () => {
  listing([{ id: "one", name: "notes.txt", directory: false, size: 12 }, { id: "two", name: "other.txt", directory: false, size: 24 }]);
  render(<FilesApp />);
  await screen.findByText("notes.txt");
  fireEvent.click(screen.getByRole("radio", { name: "files.listView" }));
  const rows = within(screen.getByRole("table")).getAllByRole("row").slice(1);
  fireEvent.click(within(rows[0]!).getByText("notes.txt"));
  fireEvent.doubleClick(within(rows[1]!).getByText("other.txt"));
  expect(state.open).toHaveBeenCalledWith("/app/editor?name=other.txt&id=two");
  const nameCell = rows[1]!.querySelector("[data-file-focus]")!;
  fireEvent.keyDown(nameCell, { key: "F2" });
  expect(screen.getByRole("textbox", { name: "files.rename" })).toHaveValue("other.txt");
});

test("reports a non-empty folder separately from a name conflict", async () => {
  const files = [{ id: "folder-1", name: "Projects", directory: true, size: 0 }];
  state.live.request.mockImplementation(async (url: string, init?: RequestInit) => {
    if (String(url).startsWith("/api/v1/files?")) {
      if (init?.method === "DELETE") return { ok: false, status: 409, json: async () => ({}) };
      return { ok: true, json: async () => files };
    }
    return { ok: true, json: async () => [] };
  });
  render(<FilesApp />);
  const folder = await screen.findByRole("button", { name: "Projects, files.folder" });
  fireEvent.click(folder);
  fireEvent.keyDown(folder, { key: "Delete" });
  const dialog = await screen.findByRole("alertdialog");
  fireEvent.click(within(dialog).getByRole("button", { name: "files.delete" }));
  expect(await screen.findByText("files.folderNotEmpty")).toBeInTheDocument();
});

test("shows friendly folder names and follows navigation", async () => {
  listing([{ id: "folder-1", name: "Projects", directory: true, size: 0 }]);
  render(<FilesApp />);
  const address = screen.getByRole("textbox", { name: "files.address" });
  expect(address).toHaveValue("alice");

  fireEvent.doubleClick(await screen.findByText("Projects"));
  await waitFor(() => expect(address).toHaveValue("Projects"));
});

test("marks the Shared folder as a link and opens the shared area", async () => {
  listing([
    { id: "desktop", name: "Desktop", directory: true, size: 0 },
    { id: "docs", name: "Documents", directory: true, size: 0 },
    { id: "downloads", name: "Downloads", directory: true, size: 0 }
  ]);
  state.fetchHostList.mockImplementation(async (_request: unknown, area: string) =>
    area === "shared" ? [{ name: "team", directory: true, size: 0, modified: 0 }] : []);
  render(<FilesApp />);
  const sidebar = screen.getByRole("complementary");
  expect(within(sidebar).getByRole("button", { name: "files.folder.shared" }).querySelector(".files-nav__link-badge")).not.toBeNull();
  const shared = await screen.findByRole("button", { name: "files.folder.shared, files.link" });
  expect(shared).toHaveAttribute("data-kind", "link");
  expect(shared).toHaveAttribute("data-link", "true");
  expect(shared.querySelector(".files-link-badge")).not.toBeNull();

  fireEvent.click(screen.getByRole("radio", { name: "files.listView" }));
  const table = screen.getByRole("table");
  const rowLabel = within(table).getByText("files.folder.shared");
  const row = rowLabel.closest(".files-row") as HTMLElement;
  expect(row).toHaveAttribute("data-kind", "link");
  expect(within(row).getAllByText("files.link").length).toBeGreaterThan(0);

  fireEvent.doubleClick(rowLabel);
  await waitFor(() => expect(state.fetchHostList).toHaveBeenCalledWith(
    expect.anything(), "shared", "", expect.anything(), expect.anything()
  ));
  expect(await screen.findByText("team")).toBeInTheDocument();
});

test("opens a typed rumahl folder and file through the service", async () => {
  state.advanced = true;
  const seen: string[] = [];
  state.live.request.mockImplementation(async (url: string) => {
    seen.push(String(url));
    if (String(url).startsWith("/api/v1/shell/fs/resolve?")) {
      const target = new URL(String(url), "https://localhost").searchParams.get("path") ?? "";
      const file = target.endsWith("/notes.txt");
      return {
        ok: true,
        json: async () => file
          ? {
              fsVersion: 1, path: "/user/alice/Documents/notes.txt", uri: "/user/alice/Documents/notes.txt",
              area: "home", relative: "Documents/notes.txt", name: "notes.txt", directory: false, writable: true,
              id: "file-id", trail: [
                { id: "documents-id", name: "Documents", directory: true },
                { id: "file-id", name: "notes.txt", directory: false }
              ]
            }
          : {
              fsVersion: 1, path: "/user/alice/Documents", uri: "/user/alice/Documents",
              area: "home", relative: "Documents", name: "Documents", directory: true, writable: true,
              id: "documents-id", trail: [{ id: "documents-id", name: "Documents", directory: true }]
            }
      };
    }
    return { ok: true, headers: new Headers({ "x-total-count": "0" }), json: async () => [] };
  });
  render(<FilesApp />);
  // Advanced mode shows the Windows-style crumbs; the edit toggle opens the
  // raw address input.
  fireEvent.click(screen.getByRole("button", { name: "files.editPath" }));
  const address = screen.getByRole("textbox", { name: "files.address" });

  fireEvent.change(address, { target: { value: "/user/alice/Documents" } });
  fireEvent.submit(address.closest("form")!);
  // The internal path lands in the one personal store view, addressed by the
  // stable id of the folder; the bar returns to crumbs with that folder as
  // the current page.
  await waitFor(() => expect(seen.some((url) => url.startsWith("/api/v1/files?parent=documents-id"))).toBe(true));
  await waitFor(() => expect(within(document.querySelector(".files-path") as HTMLElement).getByRole("button", { name: "files.folder.documents" })).toHaveAttribute("aria-current", "page"));

  fireEvent.click(screen.getByRole("button", { name: "files.editPath" }));
  const typed = screen.getByRole("textbox", { name: "files.address" });
  fireEvent.change(typed, { target: { value: "/user/alice/Documents/notes.txt" } });
  fireEvent.submit(typed.closest("form")!);
  await waitFor(() => expect(state.open).toHaveBeenCalledTimes(1));
  const opened = state.open.mock.calls[0]![0] as string;
  expect(opened).toContain("/app/editor?");
  expect(opened).toContain("id=file-id");
  expect(opened).not.toContain("source=host");
});

test("rejects invalid and forbidden paths without guessing", async () => {
  state.live.request.mockImplementation(async (url: string) => {
    if (String(url).startsWith("/api/v1/shell/fs/resolve?")) return { ok: false, status: 403, json: async () => ({}) };
    return { ok: true, headers: new Headers(), json: async () => [] };
  });
  render(<FilesApp />);
  const address = screen.getByRole("textbox", { name: "files.address" });

  fireEvent.change(address, { target: { value: "rumahl://apps" } });
  fireEvent.submit(address.closest("form")!);
  expect(await screen.findByText("files.pathDenied")).toBeInTheDocument();

  // An arbitrary host path is not part of the rumahl namespace and never
  // reaches the service.
  fireEvent.change(address, { target: { value: "/etc/passwd" } });
  fireEvent.submit(address.closest("form")!);
  expect(await screen.findByText("files.pathInvalid")).toBeInTheDocument();
});

test("expands the search button, submits, clears and collapses when empty", async () => {
  listing([
    { id: "one", name: "notes.txt", directory: false, size: 1 },
    { id: "two", name: "photo.png", directory: false, size: 2 }
  ]);
  render(<FilesApp />);
  expect(await screen.findByText("photo.png")).toBeInTheDocument();
  expect(screen.queryByRole("searchbox", { name: "files.search" })).toBeNull();

  fireEvent.click(screen.getByRole("button", { name: "files.search" }));
  const input = await screen.findByRole("searchbox", { name: "files.search" });
  expect(screen.getByRole("button", { name: "files.searchSubmit" })).toBeInTheDocument();

  fireEvent.change(input, { target: { value: "notes" } });
  await waitFor(() => expect(screen.queryByText("photo.png")).toBeNull());
  fireEvent.click(screen.getByRole("button", { name: "files.clearSearch" }));
  expect(screen.queryByRole("searchbox", { name: "files.search" })).toBeNull();
  expect(await screen.findByText("photo.png")).toBeInTheDocument();

  fireEvent.click(screen.getByRole("button", { name: "files.search" }));
  const again = await screen.findByRole("searchbox", { name: "files.search" });
  fireEvent.change(again, { target: { value: "notes" } });
  fireEvent.keyDown(again, { key: "Escape" });
  expect(screen.queryByRole("searchbox", { name: "files.search" })).toBeNull();
  expect(await screen.findByText("photo.png")).toBeInTheDocument();
});

test("advanced mode shows a Windows-style crumb path", async () => {
  state.advanced = true;
  listing([{ id: "folder-1", name: "Projects", directory: true, size: 0 }]);
  render(<FilesApp />);
  const bar = () => document.querySelector(".files-path") as HTMLElement;
  // The user home is the root crumb until a folder is opened.
  const root = within(bar()).getByRole("button", { name: "alice" });
  expect(root).toHaveAttribute("aria-current", "page");
  fireEvent.doubleClick(await screen.findByText("Projects"));
  // One crumb per folder; the last is the current page and the root is hidden.
  const projects = await within(bar()).findByRole("button", { name: "Projects" });
  expect(projects).toHaveAttribute("aria-current", "page");
  expect(within(bar()).queryByRole("button", { name: "alice" })).toBeNull();

  // Navigating back rewinds the trail.
  fireEvent.click(screen.getByRole("button", { name: "files.back" }));
  await waitFor(() => expect(within(bar()).queryByRole("button", { name: "Projects" })).toBeNull());
});

test("crumb chevrons open the subfolders of that folder", async () => {
  state.advanced = true;
  listing([{ id: "folder-1", name: "Projects", directory: true, size: 0 }]);
  render(<FilesApp />);
  const bar = () => document.querySelector(".files-path") as HTMLElement;
  const chevrons = await within(bar()).findAllByRole("button", { name: "files.subfolders" });
  // The root crumb's chevron lists the root's folders from the store.
  fireEvent.click(chevrons[0]!);
  const menu = await screen.findByRole("menu", { name: "files.subfoldersLabel" });
  expect(within(menu).getByRole("menuitem", { name: "Projects" })).toBeInTheDocument();
  fireEvent.click(within(menu).getByRole("menuitem", { name: "Projects" }));
  await waitFor(() => expect(within(bar()).getByRole("button", { name: "Projects" })).toHaveAttribute("aria-current", "page"));
});

test("clicking the current path crumb opens the path for editing", async () => {
  state.advanced = true;
  listing([{ id: "folder-1", name: "Projects", directory: true, size: 0 }]);
  render(<FilesApp />);
  const bar = document.querySelector(".files-path") as HTMLElement;
  fireEvent.click(within(bar).getByRole("button", { name: "alice" }));
  const address = await screen.findByRole("textbox", { name: "files.address" });
  expect(address).toHaveValue("/user/alice");
});

test("opens Details with metadata, timestamps and permissions", async () => {
  state.live.request.mockImplementation(async (url: string) => {
    if (String(url).startsWith("/api/v1/files?")) {
      return {
        ok: true,
        headers: new Headers({ "x-total-count": "1" }),
        json: async () => [{
          id: "file-1", name: "notes.txt", directory: false, size: 42, children: 0,
          modified: 1_700_000_300, created: 1_700_000_100, accessed: 1_700_000_200, mode: 0o640
        }]
      };
    }
    return { ok: true, json: async () => [] };
  });
  render(<FilesApp />);
  const file = await screen.findByText("notes.txt");
  fireEvent.contextMenu(file);
  const menu = await screen.findByRole("menu");
  fireEvent.click(within(menu).getByRole("menuitem", { name: "files.details" }));
  const dialog = await screen.findByRole("dialog");
  expect(within(dialog).getByText("files.details.created")).toBeInTheDocument();
  expect(within(dialog).getByText("files.details.opened")).toBeInTheDocument();
  expect(within(dialog).getByText("files.details.modified")).toBeInTheDocument();
  expect(within(dialog).getByText("files.details.permissions")).toBeInTheDocument();
  expect(within(dialog).getByText(/rw-r-----/)).toBeInTheDocument();
  expect(within(dialog).getByText("42 B")).toBeInTheDocument();
});

test("edits permissions and can grant read access to other users", async () => {
  state.live.request.mockImplementation(async (url: string) => {
    if (String(url).startsWith("/api/v1/files/permissions?")) {
      return { ok: true, json: async () => [] };
    }
    if (String(url).startsWith("/api/v1/files?")) {
      return {
        ok: true,
        headers: new Headers({ "x-total-count": "1" }),
        json: async () => [{
          id: "file-1", name: "notes.txt", directory: false, size: 42, children: 0,
          modified: 1_700_000_300, created: 1_700_000_100, accessed: 1_700_000_200, mode: 0o640
        }]
      };
    }
    return { ok: true, json: async () => [] };
  });
  render(<FilesApp />);
  const file = await screen.findByText("notes.txt");
  fireEvent.contextMenu(file);
  fireEvent.click(within(await screen.findByRole("menu")).getByRole("menuitem", { name: "files.details" }));
  const dialog = await screen.findByRole("dialog");
  fireEvent.click(within(dialog).getByRole("button", { name: "files.permissions.edit" }));
  expect(within(dialog).getByRole("checkbox", { name: "files.permissions.owner files.permissions.read" })).toBeChecked();
  const otherRead = within(dialog).getByRole("checkbox", { name: "files.permissions.others files.permissions.read" });
  expect(otherRead).not.toBeChecked();
  fireEvent.click(otherRead);
  fireEvent.click(within(dialog).getByRole("button", { name: "files.permissions.save" }));
  await waitFor(() => expect(state.live.request).toHaveBeenCalledWith(
    expect.stringContaining("/api/v1/files/permissions?"), expect.objectContaining({ method: "PUT" })
  ));
  const call = state.live.request.mock.calls.find(([url]) => String(url).includes("/api/v1/files/permissions"))!;
  const params = new URL(String(call[0]), "https://localhost").searchParams;
  expect(params.get("id")).toBe("file-1");
  expect(params.get("mode")).toBe(String(0o644));
  expect(await within(dialog).findByText(/rw-r--r--/)).toBeInTheDocument();
});

test("opens the real /, /user/ and /user/<username> tree", async () => {
  listing([]);
  state.fetchHostList.mockImplementation(async (_request, area) => {
    if (area === "root") return [{ name: "user", directory: true, size: 0, modified: 0 }];
    if (area === "users") return [{ name: "alice", directory: true, size: 0, modified: 0 }];
    return [];
  });
  state.live.request.mockImplementation(async (url: string) => {
    if (String(url).startsWith("/api/v1/shell/fs/resolve?")) {
      const path = new URL(String(url), "https://localhost").searchParams.get("path");
      const users = path === "/user" || path === "/user/";
      return {
        ok: true,
        json: async () => users
          ? {
              fsVersion: 1, path: "/user/", uri: "/user/", area: "users", relative: "", name: "user",
              directory: true, writable: false, id: null, trail: null
            }
          : {
              fsVersion: 1, path: "/", uri: "/", area: "root", relative: "", name: "Root",
              directory: true, writable: false, id: null, trail: null
            }
      };
    }
    return { ok: true, headers: new Headers({ "x-total-count": "0" }), json: async () => [] };
  });
  render(<FilesApp />);
  const address = screen.getByRole("textbox", { name: "files.address" });
  fireEvent.change(address, { target: { value: "/" } });
  fireEvent.submit(address.closest("form")!);
  expect(await screen.findByText("user")).toBeInTheDocument();
  expect(address).toHaveValue("/");
  fireEvent.doubleClick(screen.getByText("user"));
  expect(await screen.findByText("alice")).toBeInTheDocument();
  expect(address).toHaveValue("/user/");
  fireEvent.doubleClick(screen.getByText("alice"));
  await waitFor(() => expect(address).toHaveValue("alice"));
});

test("offers Open With on right click and opens with the chosen program", async () => {
  listing([{ id: "file-1", name: "mystery.xyz", directory: false, size: 12 }]);
  render(<FilesApp />);
  const file = await screen.findByText("mystery.xyz");
  fireEvent.contextMenu(file);
  const menu = await screen.findByRole("menu");
  fireEvent.click(within(menu).getByRole("menuitem", { name: "files.openWith" }));
  const dialog = await screen.findByRole("dialog");
  expect(within(dialog).getByRole("button", { name: /files.program.image/ })).toBeDisabled();
  fireEvent.click(within(dialog).getByRole("button", { name: /files.program.text/ }));
  await waitFor(() => expect(state.open).toHaveBeenCalledWith("/app/editor?name=mystery.xyz&id=file-1"));
  // The choice is remembered for that file type.
  fireEvent.doubleClick(screen.getByText("mystery.xyz"));
  await waitFor(() => expect(state.open).toHaveBeenCalledTimes(2));
});

test("guided mode keeps the plain address input", async () => {
  listing([{ id: "folder-1", name: "Projects", directory: true, size: 0 }]);
  render(<FilesApp />);
  expect(screen.getByRole("textbox", { name: "files.address" })).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "files.editPath" })).toBeNull();
});

test("moving an entry offers only other folders and waits for confirmation", async () => {
  listing([
    { id: "docs", name: "Documents", directory: true, size: 0 },
    { id: "target", name: "Projects", directory: true, size: 0 },
    { id: "note", name: "Notes.txt", directory: false, size: 4 }
  ]);
  render(<FilesApp />);
  await screen.findByRole("list");
  const grid = document.querySelector(".files-grid") as HTMLElement;
  fireEvent.contextMenu(within(grid).getByText("files.folder.documents"));
  fireEvent.click(await screen.findByRole("menuitem", { name: "files.move" }));
  const dialog = within(await screen.findByRole("dialog"));
  fireEvent.click(await dialog.findByRole("row", { name: /Projects/ }));
  expect(dialog.queryByText("Notes.txt")).toBeNull();
  expect(dialog.queryByText("files.folder.documents")).toBeNull();
  expect(state.live.request.mock.calls.some(([, init]) => init?.method === "PUT")).toBe(false);
  fireEvent.click(dialog.getByRole("button", { name: "files.chooseFolder" }));
  await waitFor(() => expect(state.live.request).toHaveBeenCalledWith(
    "/api/v1/files?id=docs&parent=target&name=Documents", expect.objectContaining({ method: "PUT" })
  ));
});


test("creating a new file keeps the other files visible and in their existing order", async () => {
  let created = false;
  const initial = [
    { id: "one", name: "one.txt", directory: false, size: 1 },
    { id: "two", name: "two.txt", directory: false, size: 1 }
  ];
  state.live.request.mockImplementation(async (url: string, init?: RequestInit) => {
    if (String(url).startsWith("/api/v1/files?")) {
      if (init?.method === "POST") {
        created = true;
        return { ok: true, json: async () => ({}) };
      }
      const value = created
        ? [{ id: "new-file", name: "files.newFile.txt", directory: false, size: 0 }, ...initial]
        : initial;
      return { ok: true, headers: new Headers({ "x-total-count": String(value.length) }), json: async () => value };
    }
    return { ok: true, json: async () => [] };
  });
  render(<FilesApp />);
  expect(await screen.findByText("one.txt")).toBeInTheDocument();
  expect(screen.getByText("two.txt")).toBeInTheDocument();
  const surface = document.querySelector(".files-surface") as HTMLElement;
  fireEvent.contextMenu(surface, { clientX: 12, clientY: 12 });
  fireEvent.click(within(await screen.findByRole("menu")).getByRole("menuitem", { name: "files.newFile" }));
  expect(await screen.findByRole("textbox", { name: "files.rename" })).toHaveValue("files.newFile.txt");
  expect(screen.getByText("one.txt")).toBeInTheDocument();
  expect(screen.getByText("two.txt")).toBeInTheDocument();
  const tiles = [...document.querySelectorAll(".files-grid .files-tile")];
  expect(tiles).toHaveLength(3);
  const names = tiles.map((tile) => tile.querySelector(".files-tile__name")?.textContent ?? null);
  expect(names).toEqual(["one.txt", "two.txt", null]);
  expect(tiles[2]?.querySelector("input")).not.toBeNull();
});

test("drags a file onto a folder to move it in the personal view", async () => {
  const files = [
    { id: "docs", name: "Documents", directory: true, size: 0 },
    { id: "note", name: "notes.txt", directory: false, size: 4 }
  ];
  state.live.request.mockImplementation(async (url: string, init?: RequestInit) => {
    if (String(url).startsWith("/api/v1/files?")) {
      if (init?.method === "PUT") return { ok: true, json: async () => ({}) };
      return { ok: true, headers: new Headers({ "x-total-count": String(files.length) }), json: async () => files };
    }
    return { ok: true, json: async () => [] };
  });
  render(<FilesApp />);
  const note = await screen.findByText("notes.txt");
  const folder = screen.getByRole("button", { name: "files.folder.documents, files.folder" });
  const values = new Map<string, string>();
  const dataTransfer = {
    types: [] as string[],
    effectAllowed: "",
    dropEffect: "",
    setData(type: string, value: string) { this.types.push(type); values.set(type, value); },
    getData(type: string) { return values.get(type) ?? ""; }
  };
  fireEvent.dragStart(note.closest(".files-tile")!, { dataTransfer });
  fireEvent.dragOver(folder, { dataTransfer });
  fireEvent.drop(folder, { dataTransfer });
  await waitFor(() => expect(state.live.request).toHaveBeenCalledWith(
    "/api/v1/files?id=note&parent=docs&name=notes.txt", expect.objectContaining({ method: "PUT" })
  ));
});

test("sidebar Documents opens the personal view with drag-and-drop enabled", async () => {
  const seen: string[] = [];
  state.live.request.mockImplementation(async (url: string) => {
    seen.push(String(url));
    if (String(url).startsWith("/api/v1/shell/fs/resolve?")) {
      return {
        ok: true,
        json: async () => ({
          fsVersion: 1, path: "/user/alice/Documents", uri: "/user/alice/Documents",
          area: "home", relative: "Documents", name: "Documents", directory: true, writable: true,
          id: "docs-id", trail: [{ id: "docs-id", name: "Documents", directory: true }]
        })
      };
    }
    if (String(url).startsWith("/api/v1/files?parent=docs-id")) {
      return {
        ok: true,
        headers: new Headers({ "x-total-count": "2" }),
        json: async () => [
          { id: "docs", name: "Subfolder", directory: true, size: 0 },
          { id: "note", name: "notes.txt", directory: false, size: 4 }
        ]
      };
    }
    return { ok: true, headers: new Headers(), json: async () => [] };
  });
  render(<FilesApp />);
  fireEvent.click(within(screen.getByRole("complementary")).getByRole("button", { name: "files.folder.documents" }));
  await waitFor(() => expect(seen.some((url) => url.startsWith("/api/v1/files?parent=docs-id"))).toBe(true));
  const note = await screen.findByText("notes.txt");
  expect(note.closest(".files-tile")).toHaveAttribute("draggable", "true");
  expect(screen.getByRole("button", { name: "Subfolder, files.folder" })).toBeInTheDocument();
});


test("drops an internal OS file from another window into the current folder", async () => {
  listing([{ id: "docs", name: "Documents", directory: true, size: 0 }]);
  render(<FilesApp />);
  await screen.findByText("files.folder.documents");
  const surface = document.querySelector(".files-surface") as HTMLElement;
  const payload = JSON.stringify({ kind: "file", id: "outside", name: "outside.txt", directory: false });
  const dataTransfer = {
    types: ["application/x-rumahl-file"],
    effectAllowed: "copyMove",
    dropEffect: "none",
    setData() {},
    getData() { return payload; }
  };
  fireEvent.dragOver(surface, { dataTransfer });
  expect(dataTransfer.dropEffect).toBe("move");
  fireEvent.drop(surface, { dataTransfer });
  await waitFor(() => expect(state.live.request).toHaveBeenCalledWith(
    "/api/v1/files?id=outside&parent=root&name=outside.txt", expect.objectContaining({ method: "PUT" })
  ));
});
