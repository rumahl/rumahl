import { fireEvent, render, screen } from "@testing-library/react";
import { beforeAll, beforeEach, expect, test, vi } from "vitest";

beforeAll(() => {
  Object.defineProperty(HTMLDialogElement.prototype, "showModal", { configurable: true, value(this: HTMLDialogElement) { this.open = true; } });
  Object.defineProperty(HTMLDialogElement.prototype, "close", { configurable: true, value(this: HTMLDialogElement) { this.open = false; } });
});

vi.mock("../../i18n", () => ({ useI18n: () => ({ t: (key: string) => key }) }));
const live = { request: vi.fn() };
vi.mock("../../shell/ShellContext", () => ({ useShell: () => ({ live }) }));

import { ExplorerDialog } from "./ExplorerDialog";

const entries = [
  { id: "archive-id", name: "Archive", directory: true, size: 0 },
  { id: "image-id", name: "me.png", directory: false, size: 3 },
  { id: "text-id", name: "notes.txt", directory: false, size: 3 }
];

beforeEach(() => {
  live.request.mockReset();
  live.request.mockImplementation(async () => Response.json(entries));
});

test("folder mode lists only folders and chooses the opened folder", async () => {
  const onChoose = vi.fn();
  render(<ExplorerDialog mode="folder" title="files.moveTo" application="files.title"
    exclude="excluded-id" onClose={vi.fn()} onChoose={onChoose} />);

  expect(await screen.findByRole("button", { name: "Archive/" })).toBeInTheDocument();
  expect(screen.queryByText("notes.txt")).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Archive/" }));
  fireEvent.click(await screen.findByRole("button", { name: "files.chooseFolder" }));

  expect(onChoose).toHaveBeenCalledWith(expect.objectContaining({ id: "archive-id", name: "Archive" }));
});

test("save mode rejects invalid names and saves into the current folder", async () => {
  const onSave = vi.fn();
  render(<ExplorerDialog mode="save" title="files.save" application="files.title"
    defaultName="note.txt" onClose={vi.fn()} onSave={onSave} />);

  const save = await screen.findByRole("button", { name: "files.save" });
  expect(save).toBeEnabled();
  const name = screen.getByLabelText("files.name");
  fireEvent.change(name, { target: { value: "bad/name" } });
  expect(save).toBeDisabled();
  fireEvent.change(name, { target: { value: "  final.txt  " } });
  expect(save).toBeEnabled();
  fireEvent.click(save);

  expect(onSave).toHaveBeenCalledWith("root", "final.txt");
});

test("a program filter hides unsupported files and is shown in the footer", async () => {
  render(<ExplorerDialog mode="open" title="editor.openFile" application="editor.title"
    filter={{ label: "Images", extensions: ["png"] }} onOpen={vi.fn()} onClose={vi.fn()} />);

  expect(await screen.findByText("me.png")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Archive/" })).toBeInTheDocument();
  expect(screen.queryByText("notes.txt")).toBeNull();
  expect(screen.getByText("Images")).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "files.selectFolder" })).toBeNull();
});

test("customizes the picker filter and can disable it", async () => {
  render(<ExplorerDialog mode="open" title="editor.openFile" application="editor.title"
    filter={{ label: "Images", extensions: ["png"] }} onOpen={vi.fn()} onClose={vi.fn()} />);

  expect(await screen.findByText("me.png")).toBeInTheDocument();
  expect(screen.queryByText("notes.txt")).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: /Images/ }));
  const extensions = screen.getByLabelText("files.filter.extensions");
  fireEvent.change(extensions, { target: { value: ".txt, md" } });
  fireEvent.click(screen.getByRole("button", { name: "files.filter.apply" }));
  expect(await screen.findByText("notes.txt")).toBeInTheDocument();
  expect(screen.queryByText("me.png")).toBeNull();
  expect(screen.getByRole("button", { name: /^files\.filter: / })).toBeInTheDocument();

  fireEvent.click(screen.getByRole("button", { name: /^files\.filter: / }));
  fireEvent.click(screen.getByRole("menuitemradio", { name: "files.filter.all" }));
  expect(await screen.findByText("me.png")).toBeInTheDocument();
  expect(screen.getByText("notes.txt")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: /files\.filter\.all/ })).toBeInTheDocument();
  expect(screen.queryByText("files.pickFileOrFolder")).toBeNull();
});

test("folder selection is offered and returnable only when the program allows it", async () => {
  const onOpen = vi.fn();
  const { unmount } = render(<ExplorerDialog mode="open" title="editor.openFile" application="editor.title"
    allowFolders filter={{ label: "All files", extensions: [] }} onOpen={onOpen} onClose={vi.fn()} />);

  const selectFolder = await screen.findByRole("button", { name: "files.selectFolder" });
  fireEvent.click(await screen.findByRole("button", { name: "Archive/" }));
  fireEvent.click(selectFolder);
  expect(onOpen).toHaveBeenCalledWith(expect.objectContaining({ name: "Archive", directory: true }));
  unmount();

  render(<ExplorerDialog mode="open" title="editor.openFile" application="editor.title"
    onOpen={vi.fn()} onClose={vi.fn()} />);
  expect(await screen.findByText("me.png")).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "files.selectFolder" })).toBeNull();
});

test("picture mode hides other files and reports invalid uploads", async () => {
  const pictureUpload = vi.fn();
  const { container } = render(<ExplorerDialog mode="open" title="profile.changeAvatar" application="settings.account"
    pictureUpload={pictureUpload} onOpen={vi.fn()} onClose={vi.fn()} />);

  expect(await screen.findByText("me.png")).toBeInTheDocument();
  expect(screen.queryByText("notes.txt")).toBeNull();
  const input = container.querySelector<HTMLInputElement>('input[type="file"]')!;
  expect(input.accept).toBe("image/png,image/jpeg,image/webp");

  fireEvent.change(input, { target: { files: [new File(["x"], "notes.txt", { type: "text/plain" })] } });
  expect(screen.getByRole("alert")).toHaveTextContent("profile.imageError");
  expect(pictureUpload).not.toHaveBeenCalled();

  const image = new File(["x"], "me.png", { type: "image/png" });
  fireEvent.change(input, { target: { files: [image] } });
  expect(pictureUpload).toHaveBeenCalledWith(image, expect.any(Function));
});

test("many filter extensions render as a compact summary and wrapped chips", async () => {
  const extensions = ["heic", "heif", "jpg", "jpeg", "png", "webp", "gif", "avif", "bmp", "tif", "tiff", "svg"];
  render(<ExplorerDialog mode="open" title="filesBridge.appPick" application="Photo"
    filter={{ label: extensions.map(extension => `.${extension}`).join(", "), extensions }} onOpen={vi.fn()} onClose={vi.fn()} />);
  expect(await screen.findByText("me.png")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: /files\.filter\.manyTypes/ })).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: /files\.filter\.manyTypes/ }));
  expect(document.querySelectorAll(".picker-filter-chip")).toHaveLength(extensions.length);
  expect(screen.getByLabelText("files.filter.extensions")).toHaveClass("picker-filter-textarea");
  expect(screen.getByRole("button", { name: "files.uploadAction" })).toBeVisible();
});

test("Escape closes the filter panel first and then the dialog", async () => {
  const onClose = vi.fn();
  render(<ExplorerDialog mode="open" title="editor.openFile" application="editor.title"
    filter={{ label: "Images", extensions: ["png"] }} onOpen={vi.fn()} onClose={onClose} />);
  await screen.findByText("me.png");
  fireEvent.click(screen.getByRole("button", { name: /Images/ }));
  expect(screen.getByLabelText("files.filter.extensions")).toBeInTheDocument();
  fireEvent.keyDown(window, { key: "Escape" });
  expect(screen.queryByLabelText("files.filter.extensions")).toBeNull();
  expect(onClose).not.toHaveBeenCalled();
  fireEvent.keyDown(window, { key: "Escape" });
  expect(onClose).toHaveBeenCalledTimes(1);
});
