import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeAll, beforeEach, expect, test, vi } from "vitest";

const state = vi.hoisted(() => ({
  location: "/app/editor?id=notes&name=notes.txt",
  host: null as HTMLElement | null,
  live: { request: vi.fn() }, open: vi.fn()
}));
vi.mock("../../i18n", () => ({ useI18n: () => ({ t: (key: string) => key }) }));
vi.mock("../../shell/ShellContext", () => ({ useShell: () => ({ live: state.live, open: state.open }) }));
vi.mock("../../routing/window-location", () => ({ useWindowLocation: () => state.location, useWindowId: () => null }));
vi.mock("../../preferences/storage", () => ({ browserProfile: () => ({ id: "test-device" }) }));
vi.mock("../../components/ProtectedWindow", () => ({ useAppTopbarHost: () => state.host }));
import { EditorApp } from "./EditorApp";

beforeAll(() => {
  Object.defineProperty(HTMLDialogElement.prototype, "showModal", { configurable: true, value(this: HTMLDialogElement) { this.open = true; } });
  Object.defineProperty(HTMLDialogElement.prototype, "close", { configurable: true, value(this: HTMLDialogElement) { this.open = false; } });
});
beforeEach(() => {
  localStorage.removeItem("rumahl.editor.options");
  Object.defineProperty(document, "execCommand", { configurable: true, value: vi.fn().mockReturnValue(true) });
  Object.defineProperty(document, "queryCommandState", { configurable: true, value: () => false });
  Object.defineProperty(document, "queryCommandValue", { configurable: true, value: () => "p" });
  state.open.mockClear();
  state.host?.remove(); state.host = null;
  state.location = "/app/editor?id=notes&name=notes.txt";
  state.live.request.mockReset().mockImplementation(async () => ({ ok: true, status: 200, arrayBuffer: async () => new TextEncoder().encode("Original text").buffer }));
});

test("plain text keeps its editable surface and truthful save feedback", async () => {
  render(<EditorApp />);
  const area = await screen.findByRole("textbox", { name: "editor.textArea" });
  expect(area).toHaveValue("Original text");
  fireEvent.change(area, { target: { value: "Draft" } });
  let finish!: (value: unknown) => void;
  state.live.request.mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
  fireEvent.click(screen.getByRole("button", { name: "editor.save" }));
  expect(screen.getByText("editor.saving")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "editor.save" })).toBeDisabled();
  await act(async () => finish({ ok: true }));
  expect(screen.getByText("editor.saved")).toBeInTheDocument();
  expect(state.live.request).toHaveBeenLastCalledWith(expect.any(String), expect.objectContaining({ method: "PUT", body: "Draft" }));
});

test("canceling reload preserves the unsaved draft", async () => {
  render(<EditorApp />);
  const area = await screen.findByRole("textbox");
  fireEvent.change(area, { target: { value: "Keep this draft" } });
  fireEvent.click(screen.getByRole("button", { name: "editor.reload" }));
  const dialog = await screen.findByRole("alertdialog");
  fireEvent.click(within(dialog).getByRole("button", { name: "editor.keepEditing" }));
  expect(area).toHaveValue("Keep this draft");
  expect(state.live.request).toHaveBeenCalledTimes(1);
});

test("Markdown uses shared format groups and a native hosted header", async () => {
  state.location = "/app/editor?id=notes&name=notes.md";
  state.live.request.mockImplementation(async () => ({ ok: true, status: 200, arrayBuffer: async () => new TextEncoder().encode("# Notes\n\nHello").buffer }));
  state.host = document.createElement("div"); document.body.append(state.host);
  const view = render(<EditorApp />);
  await screen.findByRole("heading", { name: "Notes" });
  expect(state.host.querySelector(".editor__bar--hosted")).not.toBeNull();
  expect(view.container.querySelector(".editor__bar")).toBeNull();
  expect(screen.getByRole("group", { name: "editor.format.textGroup" })).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "editor.modeLabel" }));
  fireEvent.click(await screen.findByRole("option", { name: "editor.mode.preview" }));
  await waitFor(() => expect(view.container.querySelector(".editor__sheet")).not.toBeNull());
});

test("host Markdown remains read-only, including every formatting action", async () => {
  state.location = "/app/editor?source=host&area=apps&path=notes.md&name=notes.md";
  render(<EditorApp />);
  const area = await screen.findByRole("textbox", { name: "editor.textArea" });
  expect(area).toHaveAttribute("aria-readonly", "true");
  for (const button of within(screen.getByRole("toolbar")).getAllByRole("button")) expect(button).toBeDisabled();
  expect(screen.getByRole("button", { name: "editor.save" })).toBeDisabled();
});

test("a failed save keeps the draft dirty and reports the failure", async () => {
  render(<EditorApp />);
  const area = await screen.findByRole("textbox", { name: "editor.textArea" });
  fireEvent.change(area, { target: { value: "Draft" } });
  state.live.request.mockImplementationOnce(async () => ({ ok: false, status: 500 }));
  fireEvent.click(screen.getByRole("button", { name: "editor.save" }));
  expect(await screen.findByText("editor.saveFailed")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "editor.save" })).toBeEnabled();
  expect(area).toHaveValue("Draft");
});

test("confirming reload discards the draft and re-reads the file", async () => {
  render(<EditorApp />);
  const area = await screen.findByRole("textbox");
  fireEvent.change(area, { target: { value: "Draft" } });
  fireEvent.click(screen.getByRole("button", { name: "editor.reload" }));
  const dialog = await screen.findByRole("alertdialog");
  fireEvent.click(within(dialog).getByRole("button", { name: "editor.reload" }));
  await waitFor(() => expect(screen.getByRole("textbox")).toHaveValue("Original text"));
  expect(state.live.request).toHaveBeenCalledTimes(2);
});

test("missing files explain the state and retry after reload", async () => {
  state.live.request.mockImplementationOnce(async () => ({ ok: false, status: 404 }));
  render(<EditorApp />);
  expect(await screen.findByText("editor.error.missing")).toBeInTheDocument();
  state.live.request.mockImplementationOnce(async () => ({ ok: true, status: 200, arrayBuffer: async () => new TextEncoder().encode("Back again").buffer }));
  const reload = screen.getAllByRole("button", { name: "editor.reload" }).at(-1)!;
  fireEvent.click(reload);
  expect(await screen.findByRole("textbox")).toHaveValue("Back again");
});

test("Ctrl+S saves the current plain-text draft", async () => {
  render(<EditorApp />);
  const area = await screen.findByRole("textbox");
  fireEvent.change(area, { target: { value: "Shortcut" } });
  fireEvent.keyDown(area, { key: "s", ctrlKey: true });
  await waitFor(() => expect(state.live.request).toHaveBeenLastCalledWith(expect.any(String), expect.objectContaining({ method: "PUT", body: "Shortcut" })));
});

test("Markdown links and inline code are inserted as nodes with the editor command", async () => {
  state.location = "/app/editor?id=notes&name=notes.md";
  state.live.request.mockImplementation(async () => ({ ok: true, status: 200, arrayBuffer: async () => new TextEncoder().encode("# Notes").buffer }));
  const exec = vi.fn().mockReturnValue(true);
  Object.defineProperty(document, "execCommand", { configurable: true, value: exec });
  Object.defineProperty(document, "queryCommandState", { configurable: true, value: () => false });
  Object.defineProperty(document, "queryCommandValue", { configurable: true, value: () => "p" });
  const view = render(<EditorApp />);
  await screen.findByRole("heading", { name: "Notes" });
  const rich = screen.getByRole("textbox", { name: "editor.textArea" });
  const selectAll = () => {
    const range = document.createRange();
    range.selectNodeContents(rich);
    const selection = window.getSelection()!;
    selection.removeAllRanges();
    selection.addRange(range);
  };
  selectAll();
  fireEvent.click(screen.getByRole("button", { name: "editor.format.code" }));
  expect(rich.querySelector("code")?.textContent).toBe("Notes");
  expect(rich.innerHTML).not.toContain("insertHTML");
  // Link without a selection: the address is inserted as text and linked by the
  // editor command, so no href attribute is ever written from user input.
  const range = document.createRange();
  range.selectNodeContents(rich);
  range.collapse(false);
  const selection = window.getSelection()!;
  selection.removeAllRanges();
  selection.addRange(range);
  fireEvent.click(screen.getByRole("button", { name: "editor.format.link" }));
  const field = screen.getByLabelText("editor.linkUrl");
  fireEvent.change(field, { target: { value: "https://example.com/docs" } });
  fireEvent.submit(field.closest("form")!);
  expect(exec).toHaveBeenCalledWith("createLink", false, "https://example.com/docs");
  expect(view.container.querySelector("a[href]")).toBeNull();
  expect(rich.textContent).toContain("https://example.com/docs");
});

test("Markdown images normalize their source and never execute unsafe URLs", async () => {
  state.location = "/app/editor?id=notes&name=notes.md";
  state.live.request.mockImplementation(async () => ({ ok: true, status: 200, arrayBuffer: async () => new TextEncoder().encode("# Notes").buffer }));
  render(<EditorApp />);
  await screen.findByRole("heading", { name: "Notes" });
  const rich = screen.getByRole("textbox", { name: "editor.textArea" });
  const range = document.createRange();
  range.selectNodeContents(rich);
  range.collapse(false);
  const selection = window.getSelection()!;
  selection.removeAllRanges();
  selection.addRange(range);
  fireEvent.click(screen.getByRole("button", { name: "editor.format.more" }));
  fireEvent.click(screen.getByRole("menuitem", { name: "editor.format.image" }));
  const field = screen.getByLabelText("editor.imageUrl");
  fireEvent.change(field, { target: { value: "javascript:alert(1)" } });
  fireEvent.submit(field.closest("form")!);
  expect(rich.querySelector("img")).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "editor.format.more" }));
  fireEvent.click(screen.getByRole("menuitem", { name: "editor.format.image" }));
  fireEvent.change(screen.getByLabelText("editor.imageUrl"), { target: { value: "https://example.com/a b.png" } });
  fireEvent.submit(screen.getByLabelText("editor.imageUrl").closest("form")!);
  expect(rich.querySelector("img")?.getAttribute("src")).toBe("https://example.com/a%20b.png");
});

test("Markdown format commands go through the editor command API", async () => {
  state.location = "/app/editor?id=notes&name=notes.md";
  state.live.request.mockImplementation(async () => ({ ok: true, status: 200, arrayBuffer: async () => new TextEncoder().encode("# Notes\n\nHello").buffer }));
  const exec = vi.fn().mockReturnValue(true);
  Object.defineProperty(document, "execCommand", { configurable: true, value: exec });
  Object.defineProperty(document, "queryCommandState", { configurable: true, value: () => false });
  Object.defineProperty(document, "queryCommandValue", { configurable: true, value: () => "p" });
  render(<EditorApp />);
  await screen.findByRole("heading", { name: "Notes" });
  fireEvent.click(screen.getByRole("button", { name: "editor.format.bold" }));
  expect(exec).toHaveBeenCalledWith("bold", false, undefined);
  fireEvent.click(screen.getByRole("button", { name: "editor.format.list" }));
  expect(exec).toHaveBeenCalledWith("insertUnorderedList", false, undefined);
  fireEvent.click(screen.getByRole("button", { name: "editor.format.more" }));
  fireEvent.click(screen.getByRole("menuitem", { name: "editor.format.rule" }));
  expect(exec).toHaveBeenCalledWith("insertHorizontalRule", false, undefined);
});

test("opening the editor starts with an editable draft and first save creates the file in the chosen folder", async () => {
  state.location = "/app/editor";
  render(<EditorApp />);
  const area = screen.getByRole("textbox");
  expect(area).toHaveFocus();
  expect(area).toHaveValue("");
  expect(state.live.request).not.toHaveBeenCalled();
  fireEvent.change(area, { target: { value: "Hello" } });
  state.live.request.mockResolvedValueOnce(Response.json([{ id: "docs", name: "Documents", directory: true, size: 0 }]))
    .mockResolvedValueOnce(Response.json([]))
    .mockResolvedValueOnce(new Response(null, { status: 204 }))
    .mockResolvedValueOnce(Response.json([{ id: "file-1", name: "Draft.txt", directory: false, size: 5 }]));
  fireEvent.keyDown(area, { ctrlKey: true, key: "s" });
  const dialog = await screen.findByRole("dialog");
  fireEvent.doubleClick(await within(dialog).findByRole("row", { name: /files\.folder\.documents/ }));
  await within(dialog).findByText("files.empty");
  fireEvent.change(within(dialog).getByLabelText("files.name"), { target: { value: "Draft.txt" } });
  fireEvent.click(within(dialog).getByRole("button", { name: "files.save" }));
  await waitFor(() => expect(dialog).not.toBeInTheDocument());
  expect(state.live.request).toHaveBeenCalledWith("/api/v1/files?parent=docs&name=Draft.txt&directory=false",
    expect.objectContaining({ method: "POST", body: "Hello" }));
  expect(area).toHaveValue("Hello");
  fireEvent.change(area, { target: { value: "Updated" } });
  fireEvent.keyDown(area, { metaKey: true, key: "s" });
  await screen.findByText("editor.saved");
  expect(state.live.request).toHaveBeenLastCalledWith("/api/v1/files/content?id=file-1", expect.objectContaining({ method: "PUT", body: "Updated" }));
});

test("canceling a name conflict leaves the untitled draft intact", async () => {
  state.location = "/app/editor";
  state.live.request.mockResolvedValueOnce(Response.json([])).mockResolvedValueOnce(new Response(null, { status: 409 }));
  render(<EditorApp />);
  const area = screen.getByRole("textbox");
  fireEvent.change(area, { target: { value: "Preserve me" } });
  fireEvent.click(screen.getByRole("button", { name: "editor.save" }));
  await screen.findByText("files.empty");
  fireEvent.click(screen.getByRole("button", { name: "files.save" }));
  await screen.findByText("editor.nameTaken");
  fireEvent.click(screen.getByRole("button", { name: "files.cancel" }));
  expect(area).toHaveValue("Preserve me");
  expect(state.live.request).toHaveBeenCalledTimes(2);
});

test("opening from the picker keeps an unsaved draft in its tab", async () => {
  state.location = "/app/editor";
  state.live.request.mockResolvedValueOnce(Response.json([{ id: "one", name: "notes.txt", directory: false, size: 9 }]));
  render(<EditorApp />);
  const area = screen.getByRole("textbox");
  fireEvent.change(area, { target: { value: "Work in progress" } });
  fireEvent.keyDown(area, { ctrlKey: true, key: "o" });
  const dialog = await screen.findByRole("dialog");
  expect(within(dialog).getByRole("button", { name: "files.open" })).toBeDisabled();
  fireEvent.doubleClick(await within(dialog).findByRole("row", { name: /notes.txt/ }));
  await waitFor(() => expect(screen.getByRole("textbox")).toHaveValue("Original text"));
  fireEvent.click(screen.getByRole("tab", { name: /editor.untitled/ }));
  expect(screen.getByRole("textbox")).toHaveValue("Work in progress");
});

test("opening an existing file in the blank editor loads that document and keeps save bound to its id", async () => {
  state.location = "/app/editor";
  state.live.request.mockResolvedValueOnce(Response.json([{ id: "two", name: "notes.txt", directory: false, size: 13 }]));
  render(<EditorApp />);
  fireEvent.click(screen.getByRole("button", { name: "editor.openFile" }));
  fireEvent.doubleClick(await screen.findByRole("row", { name: /notes.txt/ }));
  const area = await screen.findByDisplayValue("Original text");
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(screen.getByRole("tab", { name: "notes.txt" })).toHaveAttribute("aria-selected", "true");
  expect(state.live.request).toHaveBeenLastCalledWith("/api/v1/files/content?id=two", expect.any(Object));
  fireEvent.change(area, { target: { value: "Hello" } });
  fireEvent.click(screen.getByRole("button", { name: "editor.save" }));
  await screen.findByText("editor.saved");
  expect(state.live.request).toHaveBeenLastCalledWith("/api/v1/files/content?id=two", expect.objectContaining({ method: "PUT", body: "Hello" }));
});

test("opening another file from the shell adds a tab and reuses it on repeat opens", async () => {
  state.location = "/app/editor";
  const view = render(<EditorApp />);
  fireEvent.change(screen.getByRole("textbox"), { target: { value: "Keep me" } });
  state.location = "/app/editor?name=main.ts&id=main";
  view.rerender(<EditorApp />);
  await waitFor(() => expect(screen.getByRole("textbox")).toHaveValue("Original text"));
  fireEvent.click(screen.getByRole("tab", { name: /editor.untitled/ }));
  expect(screen.getByRole("textbox")).toHaveValue("Keep me");
  state.location = "/app/editor";
  view.rerender(<EditorApp />);
  state.location = "/app/editor?name=main.ts&id=main";
  view.rerender(<EditorApp />);
  expect(screen.getAllByRole("tab")).toHaveLength(2);
  expect(screen.getByRole("tab", { name: "main.ts" })).toHaveAttribute("aria-selected", "true");
});

test("the open dialog keeps unsupported files in the explorer and explains why", async () => {
  state.location = "/app/editor";
  state.live.request.mockResolvedValueOnce(Response.json([{ id: "x", name: "unknown.xyz", directory: false, size: 2 }]));
  render(<EditorApp />);
  fireEvent.click(screen.getByRole("button", { name: "editor.openFile" }));
  fireEvent.doubleClick(await screen.findByRole("row", { name: /unknown.xyz/ }));
  expect(within(screen.getByRole("dialog")).getByText("files.noAssociation")).toBeVisible();
  expect(state.open).not.toHaveBeenCalled();
  expect(state.live.request).toHaveBeenCalledTimes(1);
});
