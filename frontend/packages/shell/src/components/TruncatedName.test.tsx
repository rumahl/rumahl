import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, test, vi } from "vitest";
import { TruncatedName } from "./TruncatedName";

function truncate(element: HTMLElement) {
  Object.defineProperty(element, "scrollWidth", { configurable: true, value: 220 });
  Object.defineProperty(element, "clientWidth", { configurable: true, value: 90 });
}

describe("TruncatedName", () => {
  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  test("shows the full name as a delayed hover tooltip and pins it on click", () => {
    vi.useFakeTimers();
    render(<button className="desktop-icon" type="button"><TruncatedName className="desktop-icon__label" text="Sehr langer App-Name" /></button>);
    const item = screen.getByRole("button");
    const label = screen.getByText("Sehr langer App-Name");
    truncate(label);

    fireEvent.pointerEnter(item);
    expect(screen.queryByRole("tooltip")).toBeNull();
    act(() => { vi.advanceTimersByTime(430); });
    expect(screen.getByRole("tooltip")).toHaveTextContent("Sehr langer App-Name");

    fireEvent.pointerLeave(item);
    expect(screen.queryByRole("tooltip")).toBeNull();

    fireEvent.pointerDown(label, { clientX: 10, clientY: 10 });
    fireEvent.click(label, { clientX: 10, clientY: 10 });
    expect(screen.getByRole("tooltip")).toHaveTextContent("Sehr langer App-Name");
    fireEvent.pointerDown(document.body, { clientX: 300, clientY: 300 });
    expect(screen.queryByRole("tooltip")).toBeNull();
  });

  test("stays quiet when the whole name already fits", () => {
    vi.useFakeTimers();
    render(<button className="desktop-icon" type="button"><TruncatedName className="desktop-icon__label" text="Kurz" /></button>);
    const item = screen.getByRole("button");
    const label = screen.getByText("Kurz");
    Object.defineProperty(label, "scrollWidth", { configurable: true, value: 80 });
    Object.defineProperty(label, "clientWidth", { configurable: true, value: 90 });
    fireEvent.pointerEnter(item);
    act(() => { vi.advanceTimersByTime(600); });
    fireEvent.pointerDown(label, { clientX: 10, clientY: 10 });
    fireEvent.click(label, { clientX: 10, clientY: 10 });
    expect(screen.queryByRole("tooltip")).toBeNull();
  });
});
