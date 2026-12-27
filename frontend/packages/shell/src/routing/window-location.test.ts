import { describe, expect, test } from "vitest";
import { closedWindowLocation, primaryWindowLocation } from "./window-location";

describe("primaryWindowLocation", () => {
  test("keeps a normal app window location", () => {
    expect(primaryWindowLocation("/app/files")).toBe("/app/files");
    expect(primaryWindowLocation("/app/files?tab=home")).toBe("/app/files?tab=home");
  });

  test("strips a companion display from the focused route", () => {
    expect(primaryWindowLocation("/app/stream?display=2")).toBe("/app/stream");
    expect(primaryWindowLocation("/app/stream?display=3&tab=x")).toBe("/app/stream?tab=x");
  });

  test("passes undefined through", () => {
    expect(primaryWindowLocation(undefined)).toBeUndefined();
  });
});

describe("closedWindowLocation", () => {
  test("returns a companion's primary location", () => {
    expect(closedWindowLocation("app:com.rumahl.streamdemo#display2", [
      { id: "app:com.rumahl.streamdemo", location: "/app/com.rumahl.streamdemo" }
    ])).toBe("/app/com.rumahl.streamdemo");
  });

  test("falls back home when the primary is gone", () => {
    expect(closedWindowLocation("app:com.rumahl.streamdemo#display2", [])).toBe("/");
    expect(closedWindowLocation("app:files", [
      { id: "app:files", location: "/app/files" }
    ])).toBe("/");
  });
});
