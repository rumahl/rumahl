import { beforeEach, describe, expect, test } from "vitest";
import {
  addDockApp,
  getDockUserApps,
  insertDockApp,
  moveDockApp,
  readDockDrag,
  removeDockAppFrom,
  resetDockApps,
  setOpenAppsDisplay,
  setDockEditShowOpenApps,
  setDockEditing,
  isDockEditShowOpenApps,
  isDockEditing,
  writeDockDrag
} from "./dock-layout";

beforeEach(() => {
  localStorage.removeItem("rumahl.dock.v1");
  resetDockApps();
});

describe("dock layout helpers", () => {
  test("defaults to Activity Manager and Settings", () => {
    expect(getDockUserApps()).toEqual(["tasks", "settings"]);
    addDockApp("settings");
    expect(getDockUserApps()).toEqual(["tasks", "settings"]);
  });

  test("inserts, moves and removes apps without duplicates", () => {
    expect(insertDockApp(["tasks"], "files", 0)).toEqual(["files", "tasks"]);
    expect(insertDockApp(["tasks", "files"], "store", 1)).toEqual(["tasks", "store", "files"]);
    expect(moveDockApp(["a", "b", "c"], "a", 2)).toEqual(["b", "a", "c"]);
    expect(moveDockApp(["a", "b", "c"], "c", 1)).toEqual(["a", "c", "b"]);
    expect(moveDockApp(["a", "b", "c"], "b", 0)).toEqual(["b", "a", "c"]);
    expect(insertDockApp(["a", "b"], "b", 0)).toEqual(["b", "a"]);
    expect(removeDockAppFrom(["tasks", "files", "settings"], "settings")).toEqual(["tasks", "files"]);
  });

  test("ignores unsafe ids and keeps storage roundtrips", () => {
    expect(insertDockApp(["tasks"], "../bad", 0)).toEqual(["tasks"]);
    addDockApp("files", 0);
    expect(JSON.parse(localStorage.getItem("rumahl.dock.v1") ?? "{}")).toEqual({
      version: 2,
      apps: ["files", "tasks", "settings"],
      openAppsDisplay: "grouped"
    });
  });

  test("persists how open apps are displayed and migrates old settings", () => {
    setOpenAppsDisplay("inline");
    expect(JSON.parse(localStorage.getItem("rumahl.dock.v1") ?? "{}")).toMatchObject({ openAppsDisplay: "inline" });
    setOpenAppsDisplay("hidden");
    expect(JSON.parse(localStorage.getItem("rumahl.dock.v1") ?? "{}")).toMatchObject({ openAppsDisplay: "hidden" });

    localStorage.setItem("rumahl.dock.v1", JSON.stringify({ version: 1, apps: ["tasks", "files"] }));
    expect(getDockUserApps()).toEqual(["tasks", "files", "settings"]);
  });
});

test("edit mode open-app preview toggles and resets when editing ends", () => {
  expect(isDockEditing()).toBe(false);
  expect(isDockEditShowOpenApps()).toBe(false);
  setDockEditing(true);
  setDockEditShowOpenApps(true);
  expect(isDockEditing()).toBe(true);
  expect(isDockEditShowOpenApps()).toBe(true);
  setDockEditing(false);
  expect(isDockEditing()).toBe(false);
  expect(isDockEditShowOpenApps()).toBe(false);
});

describe("dock drag payloads", () => {
  function dataTransfer() {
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

  test("roundtrips dock and library sources", () => {
    const dockTransfer = dataTransfer();
    writeDockDrag(dockTransfer, "files", "dock");
    expect(dockTransfer.effectAllowed).toBe("move");
    expect(readDockDrag(dockTransfer)).toEqual({ appId: "files", source: "dock" });

    const libraryTransfer = dataTransfer();
    writeDockDrag(libraryTransfer, "store", "library");
    expect(libraryTransfer.effectAllowed).toBe("copy");
    expect(readDockDrag(libraryTransfer)).toEqual({ appId: "store", source: "library" });
  });

  test("rejects malformed payloads", () => {
    const transfer = dataTransfer();
    expect(readDockDrag(transfer)).toBeNull();
    writeDockDrag(transfer, "bad id", "dock");
    expect(readDockDrag(transfer)).toBeNull();
  });
});
