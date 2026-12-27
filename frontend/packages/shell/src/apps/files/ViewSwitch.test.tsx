import { fireEvent, render, screen } from "@testing-library/react";
import { expect, test, vi } from "vitest";
import { I18nProvider } from "../../i18n";
import { ViewSwitch } from "./ViewSwitch";

function pointer(type: string, x: number, y = 18) {
  const event = new MouseEvent(type, { bubbles: true, cancelable: true, button: 0, clientX: x, clientY: y });
  Object.defineProperty(event, "pointerId", { value: 1 });
  return event;
}

test("drags the view pill and commits the released view once", () => {
  const onView = vi.fn();
  render(<I18nProvider locale="en"><ViewSwitch view="grid" onView={onView} /></I18nProvider>);
  const group = screen.getByRole("radiogroup", { name: "View" });
  const icons = group.querySelectorAll<HTMLElement>(".files-view-switch__icon");
  vi.spyOn(group, "getBoundingClientRect").mockReturnValue({ left: 0, top: 0, right: 66, bottom: 36, width: 66, height: 36 } as DOMRect);
  vi.spyOn(icons[0]!, "getBoundingClientRect").mockReturnValue({ left: 3, top: 3, right: 33, bottom: 31, width: 30, height: 28 } as DOMRect);
  vi.spyOn(icons[1]!, "getBoundingClientRect").mockReturnValue({ left: 33, top: 3, right: 63, bottom: 31, width: 30, height: 28 } as DOMRect);
  fireEvent(group, pointer("pointerdown", 12));
  fireEvent(group, pointer("pointermove", 48));
  expect(group).toHaveAttribute("data-dragging", "true");
  expect(group).toHaveAttribute("data-drag-preview", "list");
  expect(onView).not.toHaveBeenCalled();
  fireEvent(group, pointer("pointerup", 48));
  expect(group).not.toHaveAttribute("data-dragging");
  expect(onView).toHaveBeenCalledExactlyOnceWith("list");
});

test("drags from table/list back to grid even with vertical drift", () => {
  const onView = vi.fn();
  render(<I18nProvider locale="en"><ViewSwitch view="list" onView={onView} /></I18nProvider>);
  const group = screen.getByRole("radiogroup", { name: "View" });
  const icons = group.querySelectorAll<HTMLElement>(".files-view-switch__icon");
  vi.spyOn(group, "getBoundingClientRect").mockReturnValue({ left: 0, top: 0, right: 66, bottom: 36, width: 66, height: 36 } as DOMRect);
  vi.spyOn(icons[0]!, "getBoundingClientRect").mockReturnValue({ left: 3, top: 3, right: 33, bottom: 31, width: 30, height: 28 } as DOMRect);
  vi.spyOn(icons[1]!, "getBoundingClientRect").mockReturnValue({ left: 33, top: 3, right: 63, bottom: 31, width: 30, height: 28 } as DOMRect);
  fireEvent(group, pointer("pointerdown", 48));
  fireEvent(group, pointer("pointermove", 12, 80));
  expect(group).toHaveAttribute("data-drag-preview", "grid");
  fireEvent(group, pointer("pointerup", 12, 80));
  expect(onView).toHaveBeenCalledExactlyOnceWith("grid");
});

test("keeps native click selection when there is no drag", () => {
  const onView = vi.fn();
  render(<I18nProvider locale="en"><ViewSwitch view="grid" onView={onView} /></I18nProvider>);
  const list = screen.getByRole("radio", { name: "List view" });
  fireEvent.click(list);
  expect(onView).toHaveBeenCalledWith("list");
});
