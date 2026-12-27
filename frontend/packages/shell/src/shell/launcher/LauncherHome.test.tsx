import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, test } from "vitest";
import { App } from "../../App";
import { demoSnapshot } from "../../demo/snapshot";

beforeEach(() => localStorage.setItem("rumahl.demo.shell-mode", "launcher"));

describe("launcher shell", () => {
  test("one click selects apps and folders, Escape clears the selection", async () => {
    localStorage.setItem("rumahl.demo.workspace", JSON.stringify({ version: 1, windows: [], folders: [{ id: "work", name: "Work", apps: [] }] }));
    render(<App snapshot={demoSnapshot} initialLocation="/" />);
    const files = await screen.findByRole("link", { name: "Files" });
    const work = await screen.findByRole("button", { name: "Work" });
    fireEvent.click(files, { detail: 1 });
    fireEvent.click(work, { detail: 1, ctrlKey: true });
    expect(files.closest("[data-grid-id]")).toHaveClass("is-selected");
    expect(work.closest("[data-grid-id]")).toHaveClass("is-selected");
    fireEvent.keyDown(work, { key: "Escape" });
    expect(document.querySelector(".springboard-cell.is-selected")).toBeNull();
  });

  test("a single mouse click selects an app and a double click opens it", async () => {
    render(<App snapshot={demoSnapshot} initialLocation="/" />);
    const files = await screen.findByRole("link", { name: "Files" });
    fireEvent.click(files, { detail: 1 });
    expect(files.closest("[data-grid-id]")).toHaveClass("is-selected");
    expect(screen.queryByRole("region", { name: "Files" })).toBeNull();
    fireEvent.click(files, { detail: 2 });
    expect(await screen.findByRole("region", { name: "Files" })).toBeInTheDocument();
  });

  test("moves an app into a folder from its launcher context menu", async () => {
    localStorage.setItem("rumahl.demo.workspace", JSON.stringify({ version: 1, windows: [], folders: [{ id: "work", name: "Work", apps: [] }] }));
    render(<App snapshot={demoSnapshot} initialLocation="/" />);
    const files = await screen.findByRole("link", { name: "Files" });
    fireEvent.contextMenu(files);
    fireEvent.click(screen.getByRole("menuitem", { name: /Move to .*Work/ }));
    await waitFor(() => expect(JSON.parse(localStorage.getItem("rumahl.demo.workspace")!).folders[0].apps).toContain("files"));
    expect(screen.queryByRole("link", { name: "Files" })).toBeNull();
  });

  test("shows a greeting and the app grid", async () => {
    render(<App snapshot={demoSnapshot} initialLocation="/" />);
    expect(await screen.findByRole("searchbox")).toBeInTheDocument();
    expect(await screen.findByRole("link", { name: /Files/ })).toBeInTheDocument();
  });

  test("shows workspace folders and opens them on a double click", async () => {
    localStorage.setItem("rumahl.demo.workspace", JSON.stringify({ version: 1, windows: [], folders: [{ id: "tools", name: "Tools", apps: ["files"] }] }));
    render(<App snapshot={demoSnapshot} initialLocation="/" />);
    const tools = await screen.findByRole("button", { name: "Tools" });
    expect(screen.queryByRole("link", { name: "Files" })).toBeNull();
    fireEvent.click(tools, { detail: 1 });
    expect(tools.closest("[data-grid-id]")).toHaveClass("is-selected");
    expect(screen.queryByRole("dialog", { name: "Tools" })).toBeNull();
    fireEvent.click(tools, { detail: 2 });
    const dialog = await screen.findByRole("dialog", { name: "Tools" });
    expect(within(dialog).getByRole("link", { name: "Files" })).toBeInTheDocument();
  });

  test("clears a search with Escape and keeps focus for a new query", async () => {
    render(<App snapshot={demoSnapshot} initialLocation="/" />);
    const search = await screen.findByRole("searchbox");
    search.focus();
    fireEvent.change(search, { target: { value: "store" } });
    expect(screen.queryByRole("link", { name: "Files" })).toBeNull();
    fireEvent.keyDown(search, { key: "Escape" });
    expect(search).toHaveValue("");
    expect(search).toHaveFocus();
    expect(screen.getByRole("link", { name: "Files" })).toBeInTheDocument();
  });

  test("Enter opens a unique result only after composition ends", async () => {
    render(<App snapshot={demoSnapshot} initialLocation="/" />);
    const search = await screen.findByRole("searchbox");
    fireEvent.change(search, { target: { value: "Text Editor" } });
    fireEvent.keyDown(search, { key: "Enter", isComposing: true });
    expect(search).toBeInTheDocument();
    fireEvent.keyDown(search, { key: "Enter" });
    expect(await screen.findByRole("textbox", { name: "Text of Untitled" })).toHaveValue("");
  });

  test("pages the springboard and switches pages with the dots", async () => {
    const width = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientWidth");
    const height = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientHeight");
    Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, value: 60 });
    Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, value: 50 });
    try {
      render(<App snapshot={demoSnapshot} initialLocation="/" />);
      const pages = await screen.findByRole("navigation", { name: "Launcher pages" });
      const dots = within(pages).getAllByRole("button");
      expect(dots.length).toBeGreaterThan(1);
      expect(await screen.findByRole("link", { name: /Files/ })).toBeInTheDocument();
      fireEvent.click(dots[1]!);
      expect(dots[1]).toHaveAttribute("aria-current", "page");
      expect(screen.queryByRole("link", { name: /Files/ })).toBeNull();
    } finally {
      if (width) Object.defineProperty(HTMLElement.prototype, "clientWidth", width);
      else Reflect.deleteProperty(HTMLElement.prototype, "clientWidth");
      if (height) Object.defineProperty(HTMLElement.prototype, "clientHeight", height);
      else Reflect.deleteProperty(HTMLElement.prototype, "clientHeight");
    }
  });
});
