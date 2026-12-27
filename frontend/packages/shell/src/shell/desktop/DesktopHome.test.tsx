import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test, vi } from "vitest";
import type * as DesktopFiles from "../desktop-files";
import { App } from "../../App";
import { demoSnapshot } from "../../demo/snapshot";

const desktopActions = vi.hoisted(() => ({
  createFolder: vi.fn(async (_name: string) => { void _name; return true; }),
  createFile: vi.fn(async (_name: string) => { void _name; return true; }),
  upload: vi.fn(async (_file: File) => { void _file; return true; }),
}));

vi.mock("../desktop-files", async importOriginal => ({
  ...await importOriginal<typeof DesktopFiles>(),
  useDesktopFiles: () => ({ folderId: "desktop", files: [
    { id: "test", name: "Meeting.txt", directory: false, size: 10, children: 0 },
    { id: "other", name: "Unknown.xyz", directory: false, size: 10, children: 0 }
  ], createFolder: desktopActions.createFolder, createFile: desktopActions.createFile, upload: desktopActions.upload, remove: vi.fn(), refresh: vi.fn() })
}));

describe("desktop shell", () => {
  test("selects files and folders together and keeps Home out of the dock", async () => {
    localStorage.setItem("rumahl.demo.workspace", JSON.stringify({ version: 1, windows: [], folders: [{ id: "work", name: "Work", apps: [] }] }));
    render(<App snapshot={demoSnapshot} initialLocation="/" />);
    const file = screen.getByRole("button", { name: "Meeting.txt" });
    const folder = await screen.findByRole("button", { name: "Work" });
    fireEvent.click(file, { detail: 1 });
    fireEvent.click(folder, { detail: 1, ctrlKey: true });
    expect(file).toHaveAttribute("aria-pressed", "true");
    expect(folder).toHaveAttribute("aria-pressed", "true");
    expect(screen.queryByRole("dialog", { name: "Work" })).toBeNull();
    expect(document.querySelector('.os-dock :is([href="/"], [data-dock-app="home"])')).toBeNull();
    fireEvent.keyDown(folder, { key: "Escape" });
    expect(file).toHaveAttribute("aria-pressed", "false");
    expect(folder).toHaveAttribute("aria-pressed", "false");
  });

  test.each(["double click", "keyboard", "context menu"])("opens text via %s in the editor with its own dock icon", async method => {
    render(<App snapshot={demoSnapshot} initialLocation="/" />);
    const file = screen.getByRole("button", { name: "Meeting.txt" });
    if (method === "double click") fireEvent.doubleClick(file);
    else if (method === "keyboard") fireEvent.click(file, { detail: 0 });
    else {
      fireEvent.contextMenu(file);
      fireEvent.click(screen.getByRole("menuitem", { name: "Open" }));
    }
    const dock = await screen.findByRole("button", { name: "Text Editor" });
    expect(dock.querySelector('img.app-icon-editor')).toBeInTheDocument();
  });

  test("an unknown desktop file reports a missing app without downloading it", async () => {
    const download = vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(() => {});
    try {
      render(<App snapshot={demoSnapshot} initialLocation="/" />);
      fireEvent.doubleClick(screen.getByRole("button", { name: "Unknown.xyz" }));
      expect(await screen.findByText(/No program is registered/)).toBeInTheDocument();
      expect(download).not.toHaveBeenCalled();
    } finally { download.mockRestore(); }
  });
  test("keeps the built-in app glyphs distinct in desktop shortcuts", () => {
    render(<App snapshot={demoSnapshot} initialLocation="/" />);
    const shortcuts = screen.getByRole("group", { name: "Desktop shortcuts" });
    for (const id of ["editor", "store", "settings"]) {
      const image = shortcuts.querySelector<HTMLImageElement>(`[data-app-id="${id}"] img.app-icon-${id}`);
      expect(image).toBeInTheDocument();
      expect(image?.getAttribute("src")).toContain(`${id}-icon.svg`);
    }
  });

  test("opens the background context menu on right click", () => {
    render(<App snapshot={demoSnapshot} initialLocation="/" />);
    fireEvent.contextMenu(document.querySelector(".desktop-shortcuts")!);
    const menu = screen.getByRole("menu", { name: "Desktop menu" });
    expect(within(menu).getByRole("menuitem", { name: "Save arrangement" })).toBeInTheDocument();
    expect(within(menu).getByRole("menuitem", { name: "Settings" })).toBeInTheDocument();
  });

  test("opens an app's settings from its desktop context menu", async () => {
    render(<App snapshot={demoSnapshot} initialLocation="/" />);
    fireEvent.contextMenu(screen.getByRole("link", { name: "Store" }));
    const menu = screen.getByRole("menu", { name: "Desktop menu" });
    fireEvent.click(within(menu).getByRole("menuitem", { name: "App settings" }));
    expect(await screen.findByRole("heading", { level: 1, name: "Store" })).toBeInTheDocument();
  });

  test("removes a shortcut from the desktop and keeps it recoverable", () => {
    render(<App snapshot={demoSnapshot} initialLocation="/" />);
    fireEvent.contextMenu(screen.getByRole("link", { name: "Files" }));
    fireEvent.click(screen.getByRole("menuitem", { name: "Remove from desktop" }));
    expect(screen.queryByRole("link", { name: "Files" })).toBeNull();
    expect(JSON.parse(localStorage.getItem("rumahl.demo.workspace")!).desktop.hidden).toContain("files");
  });

  test("renders installed apps from the snapshot without a catalog fetch", () => {
    render(<App snapshot={{ ...demoSnapshot, apps: [{ id: "com.example.notes", title: "Notes", launchable: true }] }} initialLocation="/" />);
    expect(screen.getByRole("link", { name: "Notes" })).toBeInTheDocument();
  });

  test("disambiguates installed apps with the same title", () => {
    render(<App snapshot={{ ...demoSnapshot, apps: [
      { id: "com.example.notes", title: "Notes", launchable: true },
      { id: "com.rumahl.examples.notes", title: "Notes", launchable: true }
    ] }} initialLocation="/" />);
    expect(screen.getByRole("link", { name: "Notes · example" })).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Notes · examples" })).toBeInTheDocument();
  });

  test("exposes desktop selection without invalid link ARIA", () => {
    render(<App snapshot={demoSnapshot} initialLocation="/" />);
    const files = screen.getByRole("link", { name: "Files" });
    expect(files).not.toHaveAttribute("aria-pressed");
    fireEvent.click(files, { metaKey: true });
    expect(files).toHaveAttribute("aria-current", "true");
  });

  test("opens a workspace folder from the desktop", async () => {
    localStorage.setItem("rumahl.demo.workspace", JSON.stringify({ version: 1, windows: [], folders: [{ id: "tools", name: "Tools", apps: ["files"] }] }));
    render(<App snapshot={demoSnapshot} initialLocation="/" />);
    fireEvent.click(await screen.findByRole("button", { name: "Tools" }));
    const dialog = await screen.findByRole("dialog", { name: "Tools" });
    expect(within(dialog).getByRole("link", { name: "Files" })).toBeInTheDocument();
  });

  test("drags an app out of an opened folder back onto the desktop", async () => {
    localStorage.setItem("rumahl.demo.workspace", JSON.stringify({ version: 1, windows: [], folders: [{ id: "work", name: "Work", apps: ["files"] }] }));
    render(<App snapshot={demoSnapshot} initialLocation="/" />);
    fireEvent.click(await screen.findByRole("button", { name: "Work" }));
    const dialog = await screen.findByRole("dialog", { name: "Work" });
    const tile = within(dialog).getByRole("link", { name: "Files" });
    const wrapper = tile.closest(".app-grid > div")!;
    fireEvent.pointerDown(wrapper, { button: 0, pointerId: 1, pointerType: "mouse", clientX: 10, clientY: 10 });
    fireEvent.pointerMove(wrapper, { pointerId: 1, pointerType: "mouse", clientX: 160, clientY: 160 });
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Work" })).toBeNull());
    fireEvent.pointerUp(window, { pointerId: 1, pointerType: "mouse", clientX: 160, clientY: 160 });
    await waitFor(() => expect(JSON.parse(localStorage.getItem("rumahl.demo.workspace")!).folders[0].apps).toEqual([]));
    expect(screen.queryByRole("dialog", { name: "Work" })).toBeNull();
    expect(await screen.findByRole("link", { name: "Files" })).toBeInTheDocument();
  });

  test("creates file-system folders and files from the desktop context menu", async () => {
    desktopActions.createFolder.mockClear();
    desktopActions.createFile.mockClear();
    render(<App snapshot={demoSnapshot} initialLocation="/" />);
    const shortcuts = document.querySelector(".desktop-shortcuts")!;
    fireEvent.contextMenu(shortcuts);
    fireEvent.click(screen.getByRole("menuitem", { name: "New folder" }));
    await waitFor(() => expect(desktopActions.createFolder).toHaveBeenCalledWith("New folder"));
    fireEvent.contextMenu(shortcuts);
    fireEvent.click(screen.getByRole("menuitem", { name: "New file" }));
    await waitFor(() => expect(desktopActions.createFile).toHaveBeenCalledWith("New file.txt"));
  });

  test("creates, renames and removes app folders on the desktop", async () => {
    render(<App snapshot={demoSnapshot} initialLocation="/" />);
    fireEvent.contextMenu(document.querySelector(".desktop-shortcuts")!);
    fireEvent.click(screen.getByRole("menuitem", { name: "New app folder" }));
    const rename = await screen.findByDisplayValue("New folder");
    fireEvent.change(rename, { target: { value: "Projects" } });
    fireEvent.blur(rename);
    await waitFor(() => expect(JSON.parse(localStorage.getItem("rumahl.demo.workspace")!).folders[0].name).toBe("Projects"));
    const folder = await screen.findByRole("button", { name: "Projects" });
    fireEvent.contextMenu(folder);
    fireEvent.click(screen.getByRole("menuitem", { name: "Remove folder" }));
    await waitFor(() => expect(JSON.parse(localStorage.getItem("rumahl.demo.workspace")!).folders).toEqual([]));
  });

  test("moves an app into a folder from the desktop context menu", async () => {
    localStorage.setItem("rumahl.demo.workspace", JSON.stringify({ version: 1, windows: [], folders: [{ id: "work", name: "Work", apps: [] }] }));
    render(<App snapshot={demoSnapshot} initialLocation="/" />);
    const files = await screen.findByRole("link", { name: "Files" });
    fireEvent.contextMenu(files);
    expect(screen.getByText("Move to app folder")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("menuitem", { name: "Work" }));
    await waitFor(() => expect(JSON.parse(localStorage.getItem("rumahl.demo.workspace")!).folders[0].apps).toContain("files"));
    expect(screen.queryByRole("link", { name: "Files" })).toBeNull();
    expect(await screen.findByRole("button", { name: "Work" })).toBeInTheDocument();
  });

  test("shows the app status dot on desktop icons when enabled", () => {
    localStorage.setItem("rumahl.app.statusIndicators", "true");
    try {
      render(<App snapshot={{ ...demoSnapshot, apps: [{
        id: "com.example.server", title: "Server", launchable: true, runtime: "container",
        installationId: "01990000-0000-7000-8000-000000000201"
      }] } as unknown as typeof demoSnapshot} initialLocation="/" />);
      const link = screen.getByRole("link", { name: "Server" });
      expect(link.querySelector(".desktop-icon__status")).toBeInTheDocument();
    } finally { localStorage.removeItem("rumahl.app.statusIndicators"); }
  });

  test("starts a server app from its desktop context menu without opening it", async () => {
    render(<App snapshot={{ ...demoSnapshot, apps: [{
      id: "io.home-assistant.app", title: "Home Assistant", launchable: true, runtime: "container",
      installationId: "01990000-0000-7000-8000-000000000202"
    }] } as unknown as typeof demoSnapshot} initialLocation="/" />);
    const app = await screen.findByRole("link", { name: "Home Assistant" });
    fireEvent.contextMenu(app);
    fireEvent.click(screen.getByRole("menuitem", { name: "Start" }));
    expect(screen.queryByRole("region", { name: "Home Assistant" })).toBeNull();
    expect(window.location.pathname).toBe("/");
  });
});
