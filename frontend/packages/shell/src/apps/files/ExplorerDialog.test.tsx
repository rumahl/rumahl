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
