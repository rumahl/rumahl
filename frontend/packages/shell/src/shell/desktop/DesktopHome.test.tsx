import { fireEvent, render, screen, within } from "@testing-library/react";
import { describe, expect, test, vi } from "vitest";
import type * as DesktopFiles from "../desktop-files";
import { App } from "../../App";
import { demoSnapshot } from "../../demo/snapshot";

vi.mock("../desktop-files", async importOriginal => ({
  ...await importOriginal<typeof DesktopFiles>(),
  useDesktopFiles: () => ({ files: [
    { id: "test", name: "Meeting.txt", directory: false, size: 10, children: 0 },
    { id: "other", name: "Unknown.xyz", directory: false, size: 10, children: 0 }
  ] })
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
    expect(dock.querySelector('[data-glyph="editor"] svg')).toBeInTheDocument();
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
      expect(shortcuts.querySelector(`[data-app-id="${id}"] [data-glyph="${id}"] svg`)).toBeInTheDocument();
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
    expect(await screen.findByRole("heading", { name: "Store sources" })).toBeInTheDocument();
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
});
