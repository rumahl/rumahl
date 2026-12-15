import { beforeEach, describe, expect, test } from "vitest";
import {
  configureToasts,
  dismissToast,
  expireToast,
  getToasts,
  showToast,
  toast,
  updateToast
} from "./toasts";

beforeEach(() => {
  dismissToast();
  configureToasts({ position: "top-right", maxVisible: 3 });
});

describe("toast store", () => {
  test("uses Ding-like default lifetimes and keeps errors actionable", () => {
    const success = toast.success("Saved");
    expect(getToasts()[0]).toMatchObject({ id: success, variant: "success", duration: 5000 });
    dismissToast();
    toast.error("Failed");
    expect(getToasts()[0]).toMatchObject({ variant: "error", duration: null });
    dismissToast();
    toast.loading("Working");
    expect(getToasts()[0]).toMatchObject({ variant: "loading", duration: null });
    dismissToast();
    toast.info("Delete?", { action: { label: "Undo" } });
    expect(getToasts()[0]?.duration).toBeNull();
  });

  test("counts repeated identical messages instead of stacking twins", () => {
    toast.info("Same");
    toast.info("Same");
    expect(getToasts()).toHaveLength(1);
    expect(getToasts()[0]?.count).toBe(2);
  });

  test("updates in place with progress and content", () => {
    const id = toast.loading("Uploading", { progress: 0 });
    updateToast(id, { title: "Halfway", message: "Halfway", progress: 0.5 });
    expect(getToasts()[0]).toMatchObject({ title: "Halfway", progress: 0.5, variant: "loading" });
    updateToast(id, { variant: "success", title: "Done", message: "Done", duration: 5000, progress: undefined });
    expect(getToasts()[0]).toMatchObject({ variant: "success", duration: 5000 });
    expect(getToasts()[0]?.progress).toBeUndefined();
  });

  test("promise morphs the loading toast into its result", async () => {
    const result = await toast.promise(Promise.resolve(7), {
      loading: "Saving",
      success: (value) => `Saved ${value}`,
      error: "Could not save"
    });
    expect(result).toBe(7);
    expect(getToasts()[0]).toMatchObject({ title: "Saved 7", message: "Saved 7", variant: "success" });
  });

  test("configures position and clamps the visible stack", () => {
    expect(configureToasts({ position: "bottom-left", maxVisible: 9 }))
      .toEqual({ position: "bottom-left", maxVisible: 5 });
    expect(configureToasts({ position: "middle" as never, maxVisible: 0 }))
      .toEqual({ position: "bottom-left", maxVisible: 1 });
  });

  test("keeps app identity and emergency notifications persistent", () => {
    const id = showToast({
      message: "Evacuate",
      emergency: true,
      source: { appId: "com.example.safety", appTitle: "Safety" }
    });
    expect(getToasts()[0]).toMatchObject({
      id,
      variant: "error",
      duration: null,
      emergency: true,
      source: { appId: "com.example.safety", appTitle: "Safety" }
    });
  });

  test("keeps app descriptions and clears them on update", () => {
    const id = showToast({
      title: "Saved",
      message: "Your changes were written.",
      description: "All files are safe.",
      source: { appId: "com.example.notes", appTitle: "Notes" }
    });
    expect(getToasts()[0]).toMatchObject({ description: "All files are safe." });
    updateToast(id, { description: undefined });
    expect(getToasts()[0]?.description).toBeUndefined();
  });

  test("groups repeated app notifications even when each has a unique id", () => {
    const source = { appId: "com.example.chat", appTitle: "Chat" };
    const first = showToast({ id: "notice-1", title: "Message", message: "Ping", source });
    const second = showToast({ id: "notice-2", title: "Message", message: "Ping", source });
    expect(second).toBe(first);
    expect(getToasts()).toHaveLength(1);
    expect(getToasts()[0]?.count).toBe(2);
    dismissToast(first);
  });

  test("expires stacked notifications one after another with fresh timers", async () => {
    const source = { appId: "com.example.chat", appTitle: "Chat" };
    const first = showToast({ id: "queue-1", title: "Message", message: "Ping", source, duration: 60_000 });
    showToast({ id: "queue-2", title: "Message", message: "Ping", source, duration: 60_000 });
    showToast({ id: "queue-3", title: "Message", message: "Ping", source, duration: 60_000 });
    const activeBefore = getToasts()[0]!.createdAt;
    await new Promise(resolve => setTimeout(resolve, 8));
    showToast({ id: "queue-4", title: "Message", message: "Ping", source, duration: 60_000 });
    expect(getToasts()[0]?.count).toBe(4);
    expect(getToasts()[0]?.createdAt).toBe(activeBefore);
    expireToast(first);
    const afterFirst = getToasts()[0]!;
    expect(afterFirst.count).toBe(3);
    expect(afterFirst.createdAt).toBeGreaterThan(activeBefore);
    const nextActive = afterFirst.createdAt;
    await new Promise(resolve => setTimeout(resolve, 8));
    expireToast(first);
    expect(getToasts()[0]?.count).toBe(2);
    expect(getToasts()[0]?.createdAt).toBeGreaterThan(nextActive);
    expireToast(first);
    expect(getToasts()[0]?.count).toBe(1);
    expireToast(first);
    expect(getToasts()).toHaveLength(0);
  });

  test("removing one merged notification occurrence keeps the group alive", () => {
    const source = { appId: "com.example.chat", appTitle: "Chat" };
    const first = showToast({ id: "notice-1", title: "Message", message: "Ping", source });
    showToast({ id: "notice-2", title: "Message", message: "Ping", source });
    showToast({ id: "notice-3", title: "Message", message: "Ping", source });
    expect(getToasts()[0]).toMatchObject({ id: first, count: 3 });
    dismissToast("notice-1");
    expect(getToasts()).toHaveLength(1);
    expect(getToasts()[0]?.count).toBe(2);
    dismissToast("notice-3");
    expect(getToasts()[0]?.count).toBe(1);
    dismissToast("notice-2");
    expect(getToasts()).toHaveLength(0);
  });

  test("keeps same-text notifications from different apps separate", () => {
    showToast({ message: "Ping", source: { appId: "com.example.one", appTitle: "One" } });
    showToast({ message: "Ping", source: { appId: "com.example.two", appTitle: "Two" } });
    expect(getToasts()).toHaveLength(2);
    expect(getToasts().map((entry) => entry.count)).toEqual([1, 1]);
  });

  test("bumps repeated notifications that reuse the same notification id", () => {
    const source = { appId: "com.google.chrome", appTitle: "Google Chrome" };
    const first = showToast({ id: "portal-notice", title: "PWA Test", message: "Same body", source });
    const second = showToast({ id: "portal-notice", title: "PWA Test", message: "Same body", source });
    expect(second).toBe(first);
    expect(getToasts()).toHaveLength(1);
    expect(getToasts()[0]?.count).toBe(2);
  });

  test("updates changed content for the same explicit id without bumping", () => {
    const id = showToast({ id: "progress", message: "Working", variant: "loading" });
    showToast({ id: "progress", message: "Done", variant: "success" });
    expect(getToasts()).toHaveLength(1);
    expect(getToasts()[0]).toMatchObject({ id, message: "Done", variant: "success", count: 1 });
  });

  test("dismisses one or all toasts", () => {
    const first = showToast({ message: "One", duration: null });
    showToast({ message: "Two", duration: null });
    dismissToast(first);
    expect(getToasts()).toHaveLength(1);
    dismissToast();
    expect(getToasts()).toHaveLength(0);
  });
});
