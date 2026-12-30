import { fireEvent, render, screen } from "@testing-library/react";
import { expect, test } from "vitest";
import { useGridSelection } from "./useGridSelection";

function Grid() {
  const { begin, move, end, marquee } = useGridSelection();
  return <div data-testid="grid" onPointerDown={begin} onPointerMove={move} onPointerUp={end}
    onLostPointerCapture={event => { if (event.target === event.currentTarget) end(); }}>{marquee}</div>;
}

function pointer(target: Element, type: string, buttons: number, x: number) {
  const event = new MouseEvent(type, { bubbles: true, button: 0, buttons, clientX: x, clientY: x });
  Object.defineProperties(event, { pointerId: { value: 1 }, pointerType: { value: "mouse" } });
  fireEvent(target, event);
}

test("draws a marquee only while the primary mouse button is held", () => {
  const { container } = render(<Grid />);
  const grid = screen.getByTestId("grid");
  pointer(grid, "pointerdown", 1, 0);
  pointer(grid, "pointermove", 1, 20);
  expect(container.querySelector(".desktop-marquee")).not.toBeNull();
  pointer(grid, "pointermove", 0, 30);
  expect(container.querySelector(".desktop-marquee")).toBeNull();
  pointer(grid, "pointermove", 0, 40);
  expect(container.querySelector(".desktop-marquee")).toBeNull();
});

test("clears the marquee when pointer capture is lost", () => {
  const { container } = render(<Grid />);
  const grid = screen.getByTestId("grid");
  pointer(grid, "pointerdown", 1, 0);
  pointer(grid, "pointermove", 1, 20);
  fireEvent(grid, new Event("lostpointercapture", { bubbles: true }));
  expect(container.querySelector(".desktop-marquee")).toBeNull();
  pointer(grid, "pointermove", 1, 40);
  expect(container.querySelector(".desktop-marquee")).toBeNull();
});
