import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, test } from "vitest";
import { App } from "../App";
import { demoSnapshot } from "../demo/snapshot";

beforeEach(() => {
  localStorage.removeItem("rumahl.dock.v1");
  localStorage.removeItem("rumahl.start-menu.v1");
});
afterEach(() => {
  localStorage.removeItem("rumahl.dock.v1");
  localStorage.removeItem("rumahl.start-menu.v1");
});

function createDataTransfer() {
  const data = new Map<string, string>();
  const types: string[] = [];
  return {
    get types() { return types; },
    effectAllowed: "",
    dropEffect: "",
    setData(type: string, value: string) {
      data.set(type, value);
      if (!types.includes(type)) types.push(type);
    },
    getData(type: string) { return data.get(type) ?? ""; }
  } as unknown as DataTransfer;
}

async function startEditing() {
  fireEvent.click(await screen.findByRole("button", { name: "Customize dock" }));
  expect(await screen.findByRole("button", { name: "Done" })).toBeInTheDocument();
  return screen.getByRole("list", { name: "Dock preview" });
}

test("dock settings starts customization mode and hides open apps", async () => {
  render(<App snapshot={demoSnapshot} initialLocation="/settings/display/dock" />);
  expect(await screen.findByRole("heading", { level: 1, name: "Dock and Start Menu" })).toBeInTheDocument();
  const dock = document.querySelector<HTMLElement>(".os-dock:not(.dock-preview)");
  expect(dock).not.toHaveAttribute("data-dock-editing");
  const staticPreview = screen.getByRole("list", { name: "Dock preview" });
  expect(within(staticPreview).getByRole("listitem", { name: "Activity Manager" })).toBeInTheDocument();
  expect(within(staticPreview).getByRole("listitem", { name: "Settings" })).toBeInTheDocument();

  const preview = await startEditing();
  expect(dock).toHaveAttribute("data-dock-editing", "true");
  expect(within(preview).getByRole("listitem", { name: /Activity Manager/ })).toBeInTheDocument();
  expect(within(preview).getByRole("listitem", { name: /Settings/ })).toBeInTheDocument();
  expect(screen.getByRole("switch", { name: "Show open apps" })).not.toBeChecked();

  const add = screen.getByRole("button", { name: "Pin Files to dock" });
  fireEvent.click(add);
  expect(within(preview).getByRole("listitem", { name: /Files/ })).toBeInTheDocument();
  expect(JSON.parse(localStorage.getItem("rumahl.dock.v1") ?? "{}").apps).toContain("files");

  fireEvent.click(within(preview).getByRole("button", { name: "Remove Files from dock" }));
  expect(within(preview).queryByRole("listitem", { name: /Files/ })).toBeNull();

  const reset = screen.getByRole("button", { name: "Reset dock" });
  expect(reset).toBeDisabled();

  fireEvent.click(screen.getByRole("button", { name: "Done" }));
  expect(document.querySelector(".os-dock:not(.dock-preview)")).not.toHaveAttribute("data-dock-editing");
});

test("open apps display preference is saved", async () => {
  render(<App snapshot={demoSnapshot} initialLocation="/settings/display/dock" />);
  await screen.findByRole("heading", { level: 1, name: "Dock and Start Menu" });
  const grouped = screen.getByRole("button", { name: "Separate group" });
  const inline = screen.getByRole("button", { name: "Alongside pinned apps" });
  const hidden = screen.getByRole("button", { name: "Hidden" });
  expect(grouped).toHaveAttribute("aria-pressed", "true");
  fireEvent.click(inline);
  expect(JSON.parse(localStorage.getItem("rumahl.dock.v1") ?? "{}").openAppsDisplay).toBe("inline");
  expect(inline).toHaveAttribute("aria-pressed", "true");
  fireEvent.click(hidden);
  expect(JSON.parse(localStorage.getItem("rumahl.dock.v1") ?? "{}").openAppsDisplay).toBe("hidden");
  expect(hidden).toHaveAttribute("aria-pressed", "true");
});

test("real dock applies grouped, inline and hidden open apps", async () => {
  const first = render(<App snapshot={demoSnapshot} initialLocation="/app/files" />);
  await waitFor(() => expect(document.querySelector(".os-dock:not(.dock-preview) .dock-windows [data-dock-open]")).not.toBeNull());
  expect(document.querySelector(".os-dock:not(.dock-preview) > .dock-separator")).not.toBeNull();
  first.unmount();

  localStorage.setItem("rumahl.dock.v1", JSON.stringify({ version: 2, apps: ["tasks", "settings"], openAppsDisplay: "inline" }));
  const second = render(<App snapshot={demoSnapshot} initialLocation="/app/files" />);
  await waitFor(() => expect(document.querySelector(".os-dock:not(.dock-preview) > [data-dock-open]")).not.toBeNull());
  expect(document.querySelector(".os-dock:not(.dock-preview) .dock-windows")).toBeNull();
  expect(document.querySelector(".os-dock:not(.dock-preview) > .dock-separator")).toBeNull();
  second.unmount();

  localStorage.setItem("rumahl.dock.v1", JSON.stringify({ version: 2, apps: ["tasks", "settings"], openAppsDisplay: "hidden" }));
  render(<App snapshot={demoSnapshot} initialLocation="/app/files" />);
  await waitFor(() => expect(document.querySelector(".os-dock")).not.toBeNull());
  expect(document.querySelector(".os-dock:not(.dock-preview) [data-dock-open]")).toBeNull();
});

test("dragging from the app library into the dock and back removes apps", async () => {
  render(<App snapshot={demoSnapshot} initialLocation="/settings/display/dock" />);
  const preview = await startEditing();
  const card = document.querySelector<HTMLElement>('.dock-editor__app[data-app-id="files"]');
  expect(card).not.toBeNull();
  const intoDock = createDataTransfer();
  fireEvent.dragStart(card!, { dataTransfer: intoDock });
  fireEvent.dragOver(preview, { dataTransfer: intoDock, clientX: 0 });
  fireEvent.drop(preview, { dataTransfer: intoDock, clientX: 0 });
  expect(await within(preview).findByRole("listitem", { name: /Files/ })).toBeInTheDocument();

  const slot = preview.querySelector<HTMLElement>('[data-dock-slot="files"]');
  expect(slot).not.toBeNull();
  const backToSettings = createDataTransfer();
  fireEvent.dragStart(slot!, { dataTransfer: backToSettings });
  fireEvent.dragOver(screen.getByRole("heading", { level: 1, name: "Dock and Start Menu" }), { dataTransfer: backToSettings });
  fireEvent.drop(screen.getByRole("heading", { level: 1, name: "Dock and Start Menu" }), { dataTransfer: backToSettings });
  await waitFor(() => expect(within(preview).queryByRole("listitem", { name: /Files/ })).toBeNull());
});

test("keyboard can reorder and remove pinned apps", async () => {
  render(<App snapshot={demoSnapshot} initialLocation="/settings/display/dock" />);
  const preview = await startEditing();
  fireEvent.click(screen.getByRole("button", { name: "Pin Files to dock" }));
  const files = within(preview).getByRole("listitem", { name: /Files/ });
  fireEvent.keyDown(files, { key: "ArrowLeft" });
  const slots = [...preview.querySelectorAll<HTMLElement>("[data-dock-slot]")].map((slot) => slot.dataset.dockSlot);
  expect(slots).toEqual(["tasks", "files", "settings"]);
  fireEvent.keyDown(within(preview).getByRole("listitem", { name: /Files/ }), { key: "Delete" });
  expect(within(preview).queryByRole("listitem", { name: /Files/ })).toBeNull();
});

test("Settings is a normal app and can be removed from and re-added to the dock", async () => {
  render(<App snapshot={demoSnapshot} initialLocation="/settings/display/dock" />);
  const preview = await startEditing();
  fireEvent.click(within(preview).getByRole("button", { name: "Remove Settings from dock" }));
  expect(JSON.parse(localStorage.getItem("rumahl.dock.v1") ?? "{}").apps).not.toContain("settings");
  expect(within(preview).queryByRole("listitem", { name: /Settings/ })).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Pin Settings to dock" }));
  expect(JSON.parse(localStorage.getItem("rumahl.dock.v1") ?? "{}").apps).toContain("settings");
  expect(within(preview).getByRole("listitem", { name: /Settings/ })).toBeInTheDocument();
});

test("start menu preferences live in the same settings page and remove tile gears", async () => {
  render(<App snapshot={demoSnapshot} initialLocation="/settings/display/dock" />);
  await screen.findByRole("heading", { level: 1, name: "Dock and Start Menu" });
  const folders = screen.getByRole("switch", { name: "Folders" });
  expect(folders).toBeChecked();
  fireEvent.click(folders);
  expect(folders).not.toBeChecked();
  expect(JSON.parse(localStorage.getItem("rumahl.start-menu.v1") ?? "{}")).toMatchObject({ showFolders: false });

  fireEvent.click(screen.getByRole("button", { name: "Open launcher" }));
  const menu = await screen.findByRole("dialog", { name: "Open launcher" });
  expect(menu.querySelector(".start-menu__folder")).toBeNull();
  expect(menu.querySelector(".app-tile__settings")).toBeNull();

  fireEvent.click(screen.getByRole("button", { name: "Reset start menu" }));
  expect(folders).toBeChecked();
  expect(JSON.parse(localStorage.getItem("rumahl.start-menu.v1") ?? "{}")).toMatchObject({ showFolders: true, showRecent: true });
});
