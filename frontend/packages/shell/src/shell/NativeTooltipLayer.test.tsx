import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { NativeTooltipLayer } from "./NativeTooltipLayer";

function pointer(type: string, pointerType = "mouse", relatedTarget: EventTarget | null = null) {
  const event = new Event(type, { bubbles: true });
  Object.defineProperty(event, "pointerType", { value: pointerType });
  Object.defineProperty(event, "relatedTarget", { value: relatedTarget });
  return event;
}

afterEach(() => {
  vi.useRealTimers();
});

test("migrates native titles to the rumahl tooltip and never leaves a browser title", () => {
  vi.useFakeTimers();
  render(<><NativeTooltipLayer /><button type="button" title="Open settings">Settings</button></>);
  const button = screen.getByRole("button", { name: "Settings" });
  expect(button).not.toHaveAttribute("title");
  expect(button).toHaveAttribute("data-rumahl-title", "Open settings");
  fireEvent(button, pointer("pointerover"));
  act(() => { vi.advanceTimersByTime(400); });
  expect(screen.getByRole("tooltip")).toHaveTextContent("Open settings");
  expect(screen.getByRole("tooltip")).toHaveClass("rumahl-tooltip");
  fireEvent(button, pointer("pointerout"));
  expect(screen.queryByRole("tooltip")).toBeNull();
  expect(button).not.toHaveAttribute("title");
  expect(button).toHaveAttribute("data-rumahl-title", "Open settings");
});
