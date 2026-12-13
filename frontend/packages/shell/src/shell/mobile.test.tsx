import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, test } from "vitest";
import { App } from "../App";
import { demoSnapshot } from "../demo/snapshot";

const iPhone = "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15 Mobile/15E148";

function setViewport(width: number, height: number) {
  Object.defineProperty(window, "innerWidth", { configurable: true, writable: true, value: width });
  Object.defineProperty(window, "innerHeight", { configurable: true, writable: true, value: height });
}

describe("mobile shell", () => {
  let userAgent: PropertyDescriptor | undefined;
  let width: PropertyDescriptor | undefined;
  let height: PropertyDescriptor | undefined;
  beforeEach(() => {
    userAgent = Object.getOwnPropertyDescriptor(window.navigator, "userAgent");
    width = Object.getOwnPropertyDescriptor(window, "innerWidth");
    height = Object.getOwnPropertyDescriptor(window, "innerHeight");
    Object.defineProperty(window.navigator, "userAgent", { configurable: true, value: iPhone });
    localStorage.setItem("rumahl.demo.shell-mode", "desktop");
  });
  afterEach(() => {
    localStorage.removeItem("rumahl.mobile.tour.v1");
    localStorage.removeItem("rumahl.demo.workspace");
    if (userAgent) Object.defineProperty(window.navigator, "userAgent", userAgent);
    else Reflect.deleteProperty(window.navigator, "userAgent");
    if (width) Object.defineProperty(window, "innerWidth", width);
    else Reflect.deleteProperty(window, "innerWidth");
    if (height) Object.defineProperty(window, "innerHeight", height);
    else Reflect.deleteProperty(window, "innerHeight");
  });

  test("keeps a single system bar and preserves the editor draft when switching apps", async () => {
    setViewport(360, 740);
    localStorage.setItem("rumahl.mobile.tour.v1", "done");
    render(<App snapshot={demoSnapshot} initialLocation="/" />);
    fireEvent.click(await screen.findByRole("link", { name: "Text Editor" }));
    const active = ".window-position:not(.is-hidden)";
    const home = () => document.querySelector<HTMLButtonElement>(".phone-home")!;
    await waitFor(() => expect(document.querySelector(".editor textarea")).toBeInTheDocument());
    const draft = document.querySelector<HTMLTextAreaElement>(".editor textarea")!;
    fireEvent.change(draft, { target: { value: "draft" } });
    fireEvent.click(home());
    await waitFor(() => expect(document.querySelector(".phone-controls")).toBeNull());
    expect(document.querySelector(".os-dock .phone-recent")).toBeInTheDocument();
    fireEvent.click(document.querySelector('[data-grid-id="files"] .app-tile')!);
    await waitFor(() => expect(document.querySelector(`${active} .files-app`)).toBeInTheDocument());
    expect(document.querySelectorAll(".phone-controls")).toHaveLength(1);
    expect(document.querySelector(".files-address--mobile")).toBeNull();
    fireEvent.pointerDown(home(), { isPrimary: true, pointerId: 1, button: 0, clientX: 180, clientY: 710 });
    fireEvent.pointerUp(home(), { pointerId: 1, clientX: 80, clientY: 708 });
    await waitFor(() => expect(document.querySelector(`${active} .editor textarea`)).toHaveValue("draft"));
    fireEvent.pointerDown(home(), { isPrimary: true, pointerId: 2, button: 0, clientX: 175, clientY: 710 });
    fireEvent.pointerUp(home(), { pointerId: 2, clientX: 175, clientY: 640 });
    await waitFor(() => expect(document.querySelector(".phone-controls")).toBeNull());
    expect(document.querySelector(".menubar__quick")).toBeNull();
  });

  test("edits a folder name without a second input stealing focus on the grid", async () => {
    setViewport(390, 844);
    localStorage.setItem("rumahl.mobile.tour.v1", "done");
    localStorage.setItem("rumahl.demo.workspace", JSON.stringify({ version: 1, windows: [], folders: [{ id: "work", name: "Work", apps: [] }] }));
    render(<App snapshot={demoSnapshot} initialLocation="/" />);
    fireEvent.click(await screen.findByRole("button", { name: "Work" }));
    fireEvent.click(document.querySelector(".launcher-folder .launcher-edit")!);
    fireEvent.click(document.querySelector(".phone-folder-name")!);
    expect(document.querySelectorAll(".launcher-rename")).toHaveLength(1);
    const field = document.querySelector(".launcher-folder .launcher-rename")!;
    expect(field).toHaveFocus();
    fireEvent.change(field, { target: { value: "Tools" } });
    fireEvent.blur(field);
    expect(await screen.findByRole("dialog", { name: "Tools" })).toBeInTheDocument();
  });

  test("starts in the mobile shell, hints in portrait and allows the desktop in landscape", async () => {
    setViewport(390, 844);
    render(<App snapshot={demoSnapshot} initialLocation="/" />);
    const shell = document.querySelector(".shell");
    await waitFor(() => expect(shell).toHaveAttribute("data-shell-mode", "mobile"));
    expect(shell).toHaveAttribute("data-orientation", "portrait");

    fireEvent.click(screen.getByRole("button", { name: "Desktop" }));
    expect(await screen.findByText("Desktop in landscape")).toBeInTheDocument();
    expect(shell).toHaveAttribute("data-shell-mode", "mobile");

    setViewport(844, 390);
    fireEvent(window, new Event("resize"));
    await waitFor(() => expect(shell).toHaveAttribute("data-shell-mode", "desktop"));
    expect(shell).toHaveAttribute("data-orientation", "landscape");
    expect(screen.queryByText("Desktop in landscape")).not.toBeInTheDocument();
  });
});
