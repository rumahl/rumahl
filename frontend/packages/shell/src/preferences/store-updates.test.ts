import { beforeEach, describe, expect, test, vi } from "vitest";
import { autoUpdateEnabledFor, getStoreUpdateSettings, hasAutoUpdateOverride, setAppAutoUpdate, setAutoUpdateAll } from "./store-updates";

// The module keeps a cache; read through the same accessor the hook uses.
function read() {
  return getStoreUpdateSettings();
}

describe("store update settings", () => {
  beforeEach(() => {
    localStorage.clear();
    setAutoUpdateAll(false);
    setAppAutoUpdate("com.example.notes", null);
    setAppAutoUpdate("com.example.clock", null);
    vi.restoreAllMocks();
  });

  test("defaults to manual updates", () => {
    expect(read().all).toBe(false);
    expect(autoUpdateEnabledFor(read(), "com.example.notes")).toBe(false);
  });

  test("global switch enables every app without an override", () => {
    setAutoUpdateAll(true);
    expect(autoUpdateEnabledFor(read(), "com.example.notes")).toBe(true);
    setAppAutoUpdate("com.example.notes", false);
    expect(autoUpdateEnabledFor(read(), "com.example.notes")).toBe(false);
    expect(autoUpdateEnabledFor(read(), "com.example.clock")).toBe(true);
    expect(hasAutoUpdateOverride(read(), "com.example.clock")).toBe(false);
  });

  test("removing an override follows the global switch again", () => {
    setAutoUpdateAll(false);
    setAppAutoUpdate("com.example.notes", true);
    expect(autoUpdateEnabledFor(read(), "com.example.notes")).toBe(true);
    setAppAutoUpdate("com.example.notes", null);
    expect(autoUpdateEnabledFor(read(), "com.example.notes")).toBe(false);
    expect(hasAutoUpdateOverride(read(), "com.example.notes")).toBe(false);
  });

  test("persists the policy", () => {
    setAutoUpdateAll(true);
    setAppAutoUpdate("com.example.notes", false);
    const stored = JSON.parse(localStorage.getItem("rumahl.store.updates.v1") ?? "{}");
    expect(stored).toMatchObject({ all: true, apps: { "com.example.notes": false } });
  });
});
