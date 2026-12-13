import { act, fireEvent, render, screen } from "@testing-library/react";
import { expect, test, vi } from "vitest";
import { useFileDrop } from "./useFileDrop";

function Harness({ enabled, receive, picture = false }: {
  enabled: boolean;
  receive: (files: File[]) => void;
  picture?: boolean;
}) {
  const { handlers, overlay } = useFileDrop(enabled, receive, picture);
  return <div data-testid="drop" {...handlers}>{overlay}</div>;
}

function transfer(types: string[], files: File[] = []) {
  return { dataTransfer: { types, files, dropEffect: "" } };
}

const file = new File(["hello"], "notes.txt", { type: "text/plain" });

test("shows the upload overlay for external drags and forwards dropped files", () => {
  const receive = vi.fn();
  render(<Harness enabled receive={receive} />);
  const zone = screen.getByTestId("drop");

  // Internal moves carry no browser files and stay with the file views.
  expect(fireEvent.dragEnter(zone, transfer(["text/plain"]))).toBe(true);
  expect(screen.queryByRole("status")).toBeNull();
  expect(fireEvent.dragOver(zone, transfer(["text/plain"]))).toBe(true);

  expect(fireEvent.dragEnter(zone, transfer(["Files"], [file]))).toBe(false);
  expect(screen.getByRole("status")).toHaveTextContent("Drop files here");
  const external = transfer(["Files"], [file]);
  fireEvent.dragOver(zone, external);
  expect(external.dataTransfer.dropEffect).toBe("copy");

  fireEvent.drop(zone, external);
  expect(receive).toHaveBeenCalledWith([file]);
  expect(screen.queryByRole("status")).toBeNull();
});

test("nested enters only clear after the matching leaves", () => {
  render(<Harness enabled receive={vi.fn()} />);
  const zone = screen.getByTestId("drop");

  fireEvent.dragEnter(zone, transfer(["Files"]));
  fireEvent.dragEnter(zone, transfer(["Files"]));
  fireEvent.dragLeave(zone, transfer(["Files"]));
  expect(screen.getByRole("status")).toBeInTheDocument();
  fireEvent.dragLeave(zone, transfer(["Files"]));
  expect(screen.queryByRole("status")).toBeNull();
});

test("a disabled drop zone refuses copy and ignores files", () => {
  const receive = vi.fn();
  render(<Harness enabled={false} receive={receive} />);
  const zone = screen.getByTestId("drop");

  const external = transfer(["Files"], [file]);
  fireEvent.dragOver(zone, external);
  expect(external.dataTransfer.dropEffect).toBe("none");
  fireEvent.drop(zone, external);
  expect(receive).not.toHaveBeenCalled();
  expect(screen.queryByRole("status")).toBeNull();
});

test("a browser-wide drop or blur clears a stale overlay", () => {
  render(<Harness enabled receive={vi.fn()} />);
  const zone = screen.getByTestId("drop");
  fireEvent.dragEnter(zone, transfer(["Files"]));
  expect(screen.getByRole("status")).toBeInTheDocument();
  act(() => { window.dispatchEvent(new Event("blur")); });
  expect(screen.queryByRole("status")).toBeNull();

  fireEvent.dragEnter(zone, transfer(["Files"]));
  expect(screen.getByRole("status")).toBeInTheDocument();
  act(() => { window.dispatchEvent(new Event("drop")); });
  expect(screen.queryByRole("status")).toBeNull();
});

test("the picture variant explains the accepted image formats", () => {
  render(<Harness enabled receive={vi.fn()} picture />);
  fireEvent.dragEnter(screen.getByTestId("drop"), transfer(["Files"]));
  expect(screen.getByRole("status")).toHaveTextContent("Drop a picture here");
  expect(screen.getByRole("status")).toHaveTextContent("PNG, JPEG or WebP");
});
