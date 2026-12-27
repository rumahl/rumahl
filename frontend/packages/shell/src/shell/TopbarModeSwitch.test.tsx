import { fireEvent, render, screen } from "@testing-library/react";
import { expect, test, vi } from "vitest";
import { I18nProvider } from "../i18n";
import { TopbarModeSwitch } from "./TopbarModeSwitch";

function pointer(type: string, x: number) {
  const event = new MouseEvent(type, { bubbles: true, cancelable: true, button: 0, clientX: x, clientY: 17 });
  Object.defineProperty(event, "pointerId", { value: 1 });
  return event;
}

test("drags the top-bar mode pill and commits the released mode", () => {
  const onSelect = vi.fn();
  render(<I18nProvider locale="en"><TopbarModeSwitch mode="desktop" onSelect={onSelect} /></I18nProvider>);
  const group = screen.getByRole("group", { name: "Shell mode" });
  const desktop = screen.getByRole("button", { name: "Desktop" });
  const launcher = screen.getByRole("button", { name: "Launcher" });
  vi.spyOn(group, "getBoundingClientRect").mockReturnValue({ left: 0, top: 0, right: 64, bottom: 34, width: 64, height: 34 } as DOMRect);
  vi.spyOn(desktop, "getBoundingClientRect").mockReturnValue({ left: 2, top: 2, right: 32, bottom: 32, width: 30, height: 30 } as DOMRect);
  vi.spyOn(launcher, "getBoundingClientRect").mockReturnValue({ left: 34, top: 2, right: 64, bottom: 32, width: 30, height: 30 } as DOMRect);
  fireEvent(group, pointer("pointerdown", 12));
  fireEvent(group, pointer("pointermove", 48));
  expect(group).toHaveAttribute("data-dragging", "true");
  expect(group).toHaveAttribute("data-drag-preview", "launcher");
  fireEvent(group, pointer("pointerup", 48));
  expect(onSelect).toHaveBeenCalledExactlyOnceWith("launcher");
});
