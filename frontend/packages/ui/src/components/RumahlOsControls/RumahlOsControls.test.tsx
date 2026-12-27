import { fireEvent, render, screen } from "@testing-library/react";
import { useState } from "react";
import { expect, it, vi } from "vitest";
import { RumahlSearch, RumahlStepper, RumahlTabs } from "./RumahlOsControls";

it("clears search and returns focus to the field", () => {
  function Search() { const [value, setValue] = useState("files"); return <RumahlSearch label="Search" clearLabel="Clear" value={value} onChange={setValue} />; }
  render(<Search />);
  fireEvent.click(screen.getByRole("button", { name: "Clear" }));
  expect(screen.getByRole("searchbox")).toHaveValue("");
  expect(screen.getByRole("searchbox")).toHaveFocus();
});
it("clamps fractional steps at the boundary", () => {
  const change = vi.fn();
  render(<RumahlStepper label="Value" decreaseLabel="Less" increaseLabel="More" min={0} max={1} step={0.2} value={0.9} onChange={change} />);
  fireEvent.click(screen.getByRole("button", { name: "More" }));
  expect(change).toHaveBeenLastCalledWith(1);
  fireEvent.change(screen.getByRole("spinbutton"), { target: { value: "-3" } });
  expect(change).toHaveBeenLastCalledWith(0);
});
it("switches tab panels with arrow keys and skips disabled tabs", () => {
  function Tabs() {
    const [value, setValue] = useState("a");
    return <RumahlTabs label="Settings" value={value} onChange={setValue} tabs={[
      { id: "a", label: "General", content: "General panel" },
      { id: "b", label: "Disabled", content: "Disabled panel", disabled: true },
      { id: "c", label: "Network", content: "Network panel" },
    ]} />;
  }
  render(<Tabs />);
  fireEvent.keyDown(screen.getByRole("tab", { name: "General" }), { key: "ArrowRight" });
  expect(screen.getByRole("tab", { name: "Network" })).toHaveFocus();
  expect(screen.getByRole("tab", { name: "Network" })).toHaveAttribute("aria-selected", "true");
  expect(screen.getByRole("tabpanel")).toHaveTextContent("Network panel");
});
it("drags the shared tab pill and commits once on release", () => {
  const change = vi.fn();
  render(<RumahlTabs label="Settings" value="a" onChange={change} tabs={[
    { id: "a", label: "General", content: "General panel" },
    { id: "b", label: "Network", content: "Network panel" },
  ]} />);
  const list = screen.getByRole("tablist", { name: "Settings" });
  const general = screen.getByRole("tab", { name: "General" });
  const network = screen.getByRole("tab", { name: "Network" });
  vi.spyOn(list, "getBoundingClientRect").mockReturnValue({ left: 0, top: 0, right: 160, bottom: 36, width: 160, height: 36 } as DOMRect);
  vi.spyOn(general, "getBoundingClientRect").mockReturnValue({ left: 3, top: 3, right: 80, bottom: 33, width: 77, height: 30 } as DOMRect);
  vi.spyOn(network, "getBoundingClientRect").mockReturnValue({ left: 83, top: 3, right: 157, bottom: 33, width: 74, height: 30 } as DOMRect);
  Object.defineProperty(general, "offsetLeft", { configurable: true, value: 3 });
  Object.defineProperty(general, "offsetWidth", { configurable: true, value: 77 });
  Object.defineProperty(network, "offsetLeft", { configurable: true, value: 83 });
  Object.defineProperty(network, "offsetWidth", { configurable: true, value: 74 });
  function pointer(type: string, x: number) {
    const event = new MouseEvent(type, { bubbles: true, cancelable: true, button: 0, clientX: x, clientY: 18 });
    Object.defineProperty(event, "pointerId", { value: 1 });
    fireEvent(list, event);
  }
  pointer("pointerdown", 25);
  pointer("pointermove", 120);
  expect(list).toHaveAttribute("data-dragging", "true");
  expect(network).toHaveAttribute("data-drag-preview", "true");
  expect(change).not.toHaveBeenCalled();
  pointer("pointerup", 120);
  expect(change).toHaveBeenCalledExactlyOnceWith("b");
});
